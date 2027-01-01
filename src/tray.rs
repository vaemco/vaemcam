//! Win32 system tray icon, status badge rendering, context menu, and autostart helper.
#![allow(unsafe_code)]

use image::imageops::FilterType;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError, HWND, LPARAM,
    LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, HICON, ICONINFO, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetMenuDefaultItem, SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_NCDESTROY, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW,
};
use windows_sys::core::{PCWSTR, w};

const LOGO_BYTES: &[u8] = include_bytes!("../assets/logo.png");
const ICON_SIZE: u32 = 32;
const TRAY_ICON_ID: u32 = 1;
const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_REFRESH: u32 = WM_APP + 2;

const MENU_OPEN: usize = 1;
const MENU_TOGGLE_CONNECT: usize = 2;
const MENU_TOGGLE_STREAM: usize = 3;
const MENU_QUIT: usize = 4;

const CLASS_NAME: PCWSTR = w!("vaemCamTrayWindowClass");
const WINDOW_TITLE: PCWSTR = w!("vaemCam Tray");
const TASKBAR_CREATED_NAME: PCWSTR = w!("TaskbarCreated");
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const AUTOSTART_VALUE: PCWSTR = w!("vaemCam");

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TrayIconKind {
    Off,
    Standby,
    Live,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TrayAction {
    OpenWindow,
    ToggleConnect,
    ToggleStream,
    Quit,
}

pub struct TrayHandle {
    hwnd: Arc<AtomicIsize>,
    thread: Mutex<Option<JoinHandle<()>>>,
    closed: AtomicBool,
}

impl TrayHandle {
    pub fn spawn(
        actions: SyncSender<TrayAction>,
        status: Arc<Mutex<crate::Status>>,
    ) -> io::Result<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<io::Result<Arc<AtomicIsize>>>(1);
        let thread = thread::Builder::new()
            .name("vaemcam-tray".into())
            .spawn(move || run_tray_thread(actions, status, ready_tx))?;
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                thread: Mutex::new(Some(thread)),
                closed: AtomicBool::new(false),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(io::Error::other("tray thread exited before initialization"))
            }
        }
    }

    pub fn notify_status(&self) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw == 0 {
            return;
        }
        // SAFETY: `raw` holds the tray window handle while the tray thread is alive
        // and is cleared to 0 during WM_DESTROY before exit.
        unsafe {
            let _ = PostMessageW(raw as HWND, WM_APP_REFRESH, 0, 0);
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: `raw` is a valid HWND owned by the tray thread; WM_CLOSE triggers
            // icon removal, DestroyWindow, and PostQuitMessage on that thread.
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
            }
        }
        let handle = self.thread.lock().ok().and_then(|mut slot| slot.take());
        if let Some(thread) = handle {
            let _ = thread.join();
        }
        self.hwnd.store(0, Ordering::Release);
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.close();
    }
}

struct OwnedIcon(HICON);

impl OwnedIcon {
    fn as_raw(&self) -> HICON {
        self.0
    }

    fn destroy(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned HICON returned by CreateIconIndirect and
            // is nulled immediately after destruction to prevent double-destroy.
            unsafe {
                let _ = DestroyIcon(self.0);
            }
            self.0 = null_mut();
        }
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct OwnedBitmap(HBITMAP);

impl OwnedBitmap {
    fn as_raw(&self) -> HBITMAP {
        self.0
    }
}

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned HBITMAP created by GDI and is not selected
            // into any device context when dropped.
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

struct OwnedHkey(HKEY);

impl Drop for OwnedHkey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an open registry key returned by RegOpenKeyExW or
            // RegCreateKeyExW.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

struct TrayIcons {
    off: OwnedIcon,
    standby: OwnedIcon,
    live: OwnedIcon,
}

impl TrayIcons {
    fn create() -> io::Result<Self> {
        let (w, h, off_rgba) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Off);
        let off = create_hicon_from_rgba(w, h, &off_rgba)?;
        let (w, h, standby_rgba) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Standby);
        let standby = create_hicon_from_rgba(w, h, &standby_rgba)?;
        let (w, h, live_rgba) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Live);
        let live = create_hicon_from_rgba(w, h, &live_rgba)?;
        Ok(Self { off, standby, live })
    }

    fn get(&self, kind: TrayIconKind) -> HICON {
        match kind {
            TrayIconKind::Off => self.off.as_raw(),
            TrayIconKind::Standby => self.standby.as_raw(),
            TrayIconKind::Live => self.live.as_raw(),
        }
    }

    fn destroy(&mut self) {
        self.off.destroy();
        self.standby.destroy();
        self.live.destroy();
    }
}

struct TrayState {
    actions: SyncSender<TrayAction>,
    status: Arc<Mutex<crate::Status>>,
    shared_hwnd: Arc<AtomicIsize>,
    taskbar_created_msg: u32,
    icons: RefCell<TrayIcons>,
    hwnd: Cell<HWND>,
    current_kind: Cell<TrayIconKind>,
    current_tip: RefCell<String>,
}

impl TrayState {
    fn read_status(&self) -> crate::Status {
        self.status
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    fn build_notify_data(&self, hwnd: HWND, kind: TrayIconKind, tip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icons.borrow().get(kind),
            ..NOTIFYICONDATAW::default()
        };
        write_tooltip(&mut nid.szTip, tip);
        nid
    }
}

fn run_tray_thread(
    actions: SyncSender<TrayAction>,
    status: Arc<Mutex<crate::Status>>,
    ready_tx: SyncSender<io::Result<Arc<AtomicIsize>>>,
) {
    let icons = match TrayIcons::create() {
        Ok(icons) => icons,
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };

    // SAFETY: Passing null returns the HMODULE for the current executable image.
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() {
        let _ = ready_tx.send(Err(io::Error::last_os_error()));
        return;
    }

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        lpszClassName: CLASS_NAME,
        ..WNDCLASSW::default()
    };

    // SAFETY: `wc` is initialized with a valid static class name and wnd_proc.
    let atom = unsafe { RegisterClassW(&wc) };
    let registered_class = if atom != 0 {
        true
    } else {
        // SAFETY: Called immediately after RegisterClassW failed on this thread.
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            let _ = ready_tx.send(Err(io::Error::from_raw_os_error(err as i32)));
            return;
        }
        false
    };

    // SAFETY: TASKBAR_CREATED_NAME is a valid static NUL-terminated UTF-16 string.
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(TASKBAR_CREATED_NAME) };

    let initial = status.lock().map(|guard| guard.clone()).unwrap_or_default();
    let initial_kind = icon_kind_for_status(&initial);
    let initial_tip = tooltip_for_status(&initial);
    let shared_hwnd = Arc::new(AtomicIsize::new(0));

    let mut state = Box::new(TrayState {
        actions,
        status,
        shared_hwnd: Arc::clone(&shared_hwnd),
        taskbar_created_msg,
        icons: RefCell::new(icons),
        hwnd: Cell::new(null_mut()),
        current_kind: Cell::new(initial_kind),
        current_tip: RefCell::new(initial_tip.clone()),
    });

    // Top-level hidden window (not HWND_MESSAGE) so Explorer broadcasts TaskbarCreated to it.
    // SAFETY: `CLASS_NAME` and `WINDOW_TITLE` are valid static UTF-16 strings; `state`
    // stays heap-pinned and outlives the window and entire message loop on this thread.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            CLASS_NAME,
            WINDOW_TITLE,
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            (&raw mut *state).cast(),
        )
    };

    if hwnd.is_null() {
        let err = io::Error::last_os_error();
        if registered_class {
            // SAFETY: Class was registered by this call and no window was created.
            unsafe {
                let _ = UnregisterClassW(CLASS_NAME, instance);
            }
        }
        let _ = ready_tx.send(Err(err));
        return;
    }

    state.hwnd.set(hwnd);
    shared_hwnd.store(hwnd as isize, Ordering::Release);

    let nid = state.build_notify_data(hwnd, initial_kind, &initial_tip);
    // SAFETY: `nid` has valid cbSize, hWnd, uID, hIcon, and NUL-terminated szTip.
    if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } == 0 {
        // Never start hidden if the user has no tray icon to reopen the app.
        let _ = ready_tx.send(Err(io::Error::other("Could not register the tray icon.")));
        // SAFETY: This thread owns the new window. WM_DESTROY posts WM_QUIT.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    } else {
        let _ = ready_tx.send(Ok(shared_hwnd));
    }

    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is valid writable memory; null hwnd retrieves all messages for
        // this thread's message queue.
        let ret = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        // SAFETY: `msg` was just populated by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Handle the rare case where WM_QUIT terminated the loop before WM_DESTROY ran.
    let remaining_hwnd = state.hwnd.get();
    if !remaining_hwnd.is_null() {
        // SAFETY: `remaining_hwnd` belongs to this thread and has not been destroyed yet.
        unsafe {
            let _ = DestroyWindow(remaining_hwnd);
        }
    }

    if registered_class {
        // SAFETY: Class was registered on this thread and all windows using it are destroyed.
        unsafe {
            let _ = UnregisterClassW(CLASS_NAME, instance);
        }
    }

    drop(state);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam as *const CREATESTRUCTW;
        if !cs.is_null() {
            // SAFETY: During WM_NCCREATE, lparam points to a valid CREATESTRUCTW whose
            // lpCreateParams is the boxed TrayState address owned by run_tray_thread.
            let state_ptr = unsafe { (*cs).lpCreateParams };
            // SAFETY: Stores the state pointer in this window's user data slot.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            }
            if !state_ptr.is_null() {
                // SAFETY: `state_ptr` points to the live TrayState for this window.
                let state = unsafe { &*state_ptr.cast::<TrayState>() };
                state.hwnd.set(hwnd);
            }
        }
        // SAFETY: Forward WM_NCCREATE to default handler so window creation proceeds.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: Reading GWLP_USERDATA is always valid for a live window handle.
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const TrayState;
    if state_ptr.is_null() {
        // SAFETY: No associated TrayState; delegate to default window procedure.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: While GWLP_USERDATA is non-null (between WM_NCCREATE and WM_NCDESTROY),
    // it points to the live TrayState owned by run_tray_thread on this same thread.
    // All mutable fields use interior mutability so no aliasing &mut is ever created.
    let state = unsafe { &*state_ptr };

    if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
        let kind = state.current_kind.get();
        let tip = state.current_tip.borrow().clone();
        let nid = state.build_notify_data(hwnd, kind, &tip);
        // SAFETY: Explorer restarted and discarded the taskbar; re-add the tray icon.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        return 0;
    }

    match msg {
        WM_APP_TRAY => {
            let event = (lparam as usize & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let _ = state.actions.try_send(TrayAction::OpenWindow);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let snapshot = state.read_status();
                    let actions = state.actions.clone();
                    show_context_menu(hwnd, &snapshot, &actions);
                }
                _ => {}
            }
            0
        }
        WM_APP_REFRESH => {
            let snapshot = state.read_status();
            let next_kind = icon_kind_for_status(&snapshot);
            let next_tip = tooltip_for_status(&snapshot);
            let changed =
                next_kind != state.current_kind.get() || *state.current_tip.borrow() != next_tip;
            if changed {
                state.current_kind.set(next_kind);
                *state.current_tip.borrow_mut() = next_tip.clone();
                let nid = state.build_notify_data(hwnd, next_kind, &next_tip);
                // SAFETY: `nid` is fully initialized with valid live icon handle and tip.
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }
            0
        }
        WM_CLOSE => {
            // SAFETY: Initiates window destruction on this thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_ID,
                ..NOTIFYICONDATAW::default()
            };
            // SAFETY: Removes our tray icon from the notification area if present.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            state.shared_hwnd.store(0, Ordering::Release);
            state.hwnd.set(null_mut());
            state.icons.borrow_mut().destroy();
            // SAFETY: Signals this thread's GetMessageW loop to terminate cleanly.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            // SAFETY: Clear user data slot before the window handle becomes invalid.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            // SAFETY: Forward final non-client destroy message to default procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Unhandled messages are delegated to the default window procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn show_context_menu(hwnd: HWND, status: &crate::Status, actions: &SyncSender<TrayAction>) {
    let mut pt = POINT::default();
    // SAFETY: `pt` is valid writable memory receiving the cursor screen coordinates.
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return;
    }

    // SAFETY: Creates a fresh popup menu handle owned by this function until DestroyMenu.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }

    let connect_label = if status.connected {
        w!("Disconnect")
    } else if status.reconnecting {
        w!("Cancel reconnect")
    } else if status.connecting {
        w!("Cancel connect")
    } else {
        w!("Connect")
    };

    let live = status.connected && !status.standby;
    let can_toggle_stream = live || (status.connected && status.standby && status.armed);
    let stream_label = if live {
        w!("Stop camera")
    } else {
        w!("Start camera")
    };
    let stream_flags = if can_toggle_stream {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };

    // SAFETY: `menu` is valid and all label pointers are static NUL-terminated UTF-16 strings.
    let selected = unsafe {
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN, w!("Open vaemCam"));
        let _ = SetMenuDefaultItem(menu, MENU_OPEN as u32, 0);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE_CONNECT, connect_label);
        let _ = AppendMenuW(menu, stream_flags, MENU_TOGGLE_STREAM, stream_label);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit"));

        // Per Win32 guidance, focus the owner window before TrackPopupMenu and post
        // WM_NULL afterward so the menu dismisses reliably when clicking outside.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        let _ = DestroyMenu(menu);
        cmd
    };

    let action = match selected as usize {
        MENU_OPEN => Some(TrayAction::OpenWindow),
        MENU_TOGGLE_CONNECT => Some(TrayAction::ToggleConnect),
        MENU_TOGGLE_STREAM => Some(TrayAction::ToggleStream),
        MENU_QUIT => Some(TrayAction::Quit),
        _ => None,
    };

    if let Some(action) = action {
        let _ = actions.try_send(action);
    }
}

fn icon_kind_for_status(status: &crate::Status) -> TrayIconKind {
    if status.connected && !status.standby {
        TrayIconKind::Live
    } else if status.connected || status.connecting || status.reconnecting {
        TrayIconKind::Standby
    } else {
        TrayIconKind::Off
    }
}

fn tooltip_for_status(status: &crate::Status) -> String {
    if status.connected && !status.standby {
        let res = status
            .state
            .get("resolution")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let fps = status.state.get("fps").and_then(|v| {
            v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|f| f.is_finite() && *f > 0.0)
                    .map(|f| f.round() as u64)
            })
        });
        match (res, fps) {
            (Some(r), Some(f)) => {
                if r.ends_with(['p', 'P', 'k', 'K']) {
                    format!("vaemCam - Live ({r}{f})")
                } else {
                    format!("vaemCam - Live ({r} {f}fps)")
                }
            }
            (Some(r), None) => format!("vaemCam - Live ({r})"),
            (None, Some(f)) => format!("vaemCam - Live ({f}fps)"),
            (None, None) => "vaemCam - Live".to_owned(),
        }
    } else if status.connected && status.standby {
        "vaemCam - Standby".to_owned()
    } else if status.reconnecting {
        "vaemCam - Reconnecting...".to_owned()
    } else if status.connecting {
        "vaemCam - Connecting...".to_owned()
    } else {
        "vaemCam - Off".to_owned()
    }
}

fn write_tooltip(dst: &mut [u16; 128], text: &str) {
    dst.fill(0);
    let max_units = dst.len() - 1;
    let mut written = 0;
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        let encoded = ch.encode_utf16(&mut buf);
        if written + encoded.len() > max_units {
            break;
        }
        dst[written..written + encoded.len()].copy_from_slice(encoded);
        written += encoded.len();
    }
    dst[written] = 0;
}

fn create_hicon_from_rgba(width: u32, height: u32, rgba: &[u8]) -> io::Result<OwnedIcon> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "icon dimensions overflow"))?;
    if rgba.len() != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rgba buffer length mismatch",
        ));
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // Top-down DIB to match RGBA row order.
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };

    let mut bits: *mut core::ffi::c_void = null_mut();
    // SAFETY: GetDC(null_mut()) retrieves the screen DC; CreateDIBSection allocates a
    // top-down 32bpp pixel buffer of exact size `expected`; ReleaseDC always runs if acquired.
    let color_raw = unsafe {
        let hdc = GetDC(null_mut());
        let bmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hdc.is_null() {
            let _ = ReleaseDC(null_mut(), hdc);
        }
        bmp
    };
    if color_raw.is_null() || bits.is_null() {
        let err = io::Error::last_os_error();
        if !color_raw.is_null() {
            let _color_guard = OwnedBitmap(color_raw);
        }
        return Err(err);
    }
    let color_bmp = OwnedBitmap(color_raw);

    // SAFETY: CreateDIBSection succeeded with a 32bpp width x height buffer, so `bits`
    // is writable for `expected` bytes and uniquely owned by `color_bmp`.
    let dst = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), expected) };
    for (src_px, dst_px) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        if src_px[3] == 0 {
            dst_px.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            // Win32 DIB expects BGRA byte order.
            dst_px[0] = src_px[2];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[0];
            dst_px[3] = src_px[3];
        }
    }

    // All-zero monochrome mask lets Windows derive transparency from the 32-bit alpha channel.
    let mask_stride = (width as usize).div_ceil(16) * 2;
    let mask_bits = vec![0u8; mask_stride * height as usize];
    // SAFETY: `mask_bits` holds at least mask_stride * height initialized zero bytes.
    let mask_raw =
        unsafe { CreateBitmap(width as i32, height as i32, 1, 1, mask_bits.as_ptr().cast()) };
    if mask_raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mask_bmp = OwnedBitmap(mask_raw);

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp.as_raw(),
        hbmColor: color_bmp.as_raw(),
    };
    // SAFETY: CreateIconIndirect copies both bitmaps into the returned HICON; both
    // OwnedBitmap guards immediately delete the temporary GDI bitmaps on drop.
    let hicon = unsafe { CreateIconIndirect(&icon_info) };
    drop(mask_bmp);
    drop(color_bmp);
    if hicon.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(OwnedIcon(hicon))
}

fn render_tray_rgba(base_png: &[u8], kind: TrayIconKind) -> (u32, u32, Vec<u8>) {
    let mut pixels = match image::load_from_memory(base_png) {
        Ok(img) => img
            .resize_exact(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3)
            .to_rgba8()
            .into_raw(),
        Err(_) => render_fallback_icon(ICON_SIZE, ICON_SIZE),
    };

    if kind == TrayIconKind::Off {
        for px in pixels.as_chunks_mut::<4>().0 {
            px[0] = (f32::from(px[0]) * 0.58).round() as u8;
            px[1] = (f32::from(px[1]) * 0.58).round() as u8;
            px[2] = (f32::from(px[2]) * 0.58).round() as u8;
        }
    }

    let cx = 24.5_f32;
    let cy = 24.5_f32;
    let outer_r = 7.2_f32;
    let inner_r = 5.2_f32;
    let ring_rgb = [0x0B_u8, 0x0C_u8, 0x0E_u8];

    let inner_rgb = match kind {
        TrayIconKind::Live => [0x22_u8, 0xC5_u8, 0x5E_u8],
        TrayIconKind::Standby => [0xF5_u8, 0x9E_u8, 0x0B_u8],
        TrayIconKind::Off => [0x18_u8, 0x1B_u8, 0x20_u8],
    };
    let x_rgb = [0xE1_u8, 0x1D_u8, 0x48_u8];

    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let dx = px - cx;
            let dy = py - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let outer_cov = circle_coverage(dist, outer_r);
            if outer_cov <= 0.0 {
                continue;
            }

            let idx = ((y * ICON_SIZE + x) * 4) as usize;
            let mut dst = [
                pixels[idx],
                pixels[idx + 1],
                pixels[idx + 2],
                pixels[idx + 3],
            ];

            blend_over(&mut dst, ring_rgb, outer_cov);

            let inner_cov = circle_coverage(dist, inner_r);
            if inner_cov > 0.0 {
                blend_over(&mut dst, inner_rgb, inner_cov);
                if kind == TrayIconKind::Off {
                    let s = 2.4_f32;
                    let d1 = segment_distance(dx, dy, -s, -s, s, s);
                    let d2 = segment_distance(dx, dy, -s, s, s, -s);
                    let slash_dist = d1.min(d2);
                    let slash_cov = (0.85 + 0.45 - slash_dist).clamp(0.0, 1.0) * inner_cov;
                    if slash_cov > 0.0 {
                        blend_over(&mut dst, x_rgb, slash_cov);
                    }
                }
            }

            pixels[idx..idx + 4].copy_from_slice(&dst);
        }
    }

    (ICON_SIZE, ICON_SIZE, pixels)
}

fn render_fallback_icon(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let radius = width.min(height) as f32 * 0.46;
    for y in 0..height {
        for x in 0..width {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = circle_coverage(dist, radius);
            if cov <= 0.0 {
                continue;
            }
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = 0x18;
            pixels[idx + 1] = 0x1B;
            pixels[idx + 2] = 0x20;
            pixels[idx + 3] = (cov * 255.0).round() as u8;
        }
    }
    pixels
}

fn circle_coverage(dist: f32, radius: f32) -> f32 {
    (radius + 0.5 - dist).clamp(0.0, 1.0)
}

fn segment_distance(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let apx = px - ax;
    let apy = py - ay;
    let denom = abx * abx + aby * aby;
    let t = if denom > 0.0 {
        ((apx * abx + apy * aby) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = ax + abx * t;
    let cy = ay + aby * t;
    let dx = px - cx;
    let dy = py - cy;
    (dx * dx + dy * dy).sqrt()
}

fn blend_over(dst: &mut [u8; 4], src_rgb: [u8; 3], src_a: f32) {
    let dst_a = f32::from(dst[3]) / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 0.0 {
        *dst = [0, 0, 0, 0];
        return;
    }
    for i in 0..3 {
        let s = f32::from(src_rgb[i]);
        let d = f32::from(dst[i]);
        let out_c = (s * src_a + d * dst_a * (1.0 - src_a)) / out_a;
        dst[i] = out_c.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

pub fn autostart_enabled() -> bool {
    let mut key: HKEY = null_mut();
    // SAFETY: Opens HKCU Run subkey read-only with static NUL-terminated path.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_READ, &mut key) };
    if status != ERROR_SUCCESS || key.is_null() {
        return false;
    }
    let key = OwnedHkey(key);

    let mut value_type: REG_VALUE_TYPE = 0;
    let mut byte_len: u32 = 0;
    // SAFETY: Size-query call with null data buffer against an open read-only HKEY.
    let query = unsafe {
        RegQueryValueExW(
            key.0,
            AUTOSTART_VALUE,
            null(),
            &mut value_type,
            null_mut(),
            &mut byte_len,
        )
    };
    if query != ERROR_SUCCESS || value_type != REG_SZ || byte_len < 2 {
        return false;
    }

    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    let mut read_len = byte_len;
    // SAFETY: `buf` provides at least `read_len` writable bytes for RegQueryValueExW.
    let query = unsafe {
        RegQueryValueExW(
            key.0,
            AUTOSTART_VALUE,
            null(),
            &mut value_type,
            buf.as_mut_ptr().cast(),
            &mut read_len,
        )
    };
    if query != ERROR_SUCCESS || value_type != REG_SZ {
        return false;
    }

    let code_units = (read_len as usize / 2).min(buf.len());
    let slice = &buf[..code_units];
    let trimmed_len = slice.iter().rposition(|&c| c != 0).map_or(0, |idx| idx + 1);
    let value = String::from_utf16_lossy(&slice[..trimmed_len]);
    !value.trim().is_empty()
}

pub fn set_autostart(enabled: bool) -> io::Result<()> {
    if !enabled {
        let mut key: HKEY = null_mut();
        // SAFETY: Opens HKCU Run subkey with KEY_SET_VALUE without creating it if missing.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_SET_VALUE, &mut key) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS || key.is_null() {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let key = OwnedHkey(key);

        // SAFETY: Deletes our per-user value name from the open Run key.
        let del = unsafe { RegDeleteValueW(key.0, AUTOSTART_VALUE) };
        if del == ERROR_SUCCESS || del == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        return Err(io::Error::from_raw_os_error(del as i32));
    }

    let exe = std::env::current_exe()?;
    let mut wide = Vec::with_capacity(exe.as_os_str().len() + 3);
    wide.push(u16::from(b'"'));
    wide.extend(exe.as_os_str().encode_wide());
    wide.push(u16::from(b'"'));
    wide.push(0);
    let byte_len = u32::try_from(size_of_val(wide.as_slice()))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "executable path too long"))?;

    let mut key: HKEY = null_mut();
    // SAFETY: Opens or creates HKCU Run subkey with non-volatile storage and KEY_SET_VALUE.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    };
    if status != ERROR_SUCCESS || key.is_null() {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let key = OwnedHkey(key);

    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer of exact byte length `byte_len`.
    let set = unsafe {
        RegSetValueExW(
            key.0,
            AUTOSTART_VALUE,
            0,
            REG_SZ,
            wide.as_ptr().cast(),
            byte_len,
        )
    };
    if set != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(set as i32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let idx = ((y * width + x) * 4) as usize;
        [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
    }

    fn avg_luma(rgba: &[u8]) -> f64 {
        let mut sum = 0.0_f64;
        let mut count = 0.0_f64;
        for px in rgba.as_chunks::<4>().0 {
            if px[3] > 0 {
                sum += 0.2126 * f64::from(px[0])
                    + 0.7152 * f64::from(px[1])
                    + 0.0722 * f64::from(px[2]);
                count += 1.0;
            }
        }
        if count > 0.0 { sum / count } else { 0.0 }
    }

    #[test]
    fn render_tray_rgba_draws_distinct_status_badges() {
        let (lw, lh, live) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Live);
        let (sw, sh, standby) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Standby);
        let (ow, oh, off) = render_tray_rgba(LOGO_BYTES, TrayIconKind::Off);

        assert_eq!((lw, lh), (32, 32));
        assert_eq!((sw, sh), (32, 32));
        assert_eq!((ow, oh), (32, 32));
        assert_eq!(live.len(), 4096);
        assert_eq!(standby.len(), 4096);
        assert_eq!(off.len(), 4096);

        let live_px = pixel_at(&live, lw, 24, 24);
        assert!(
            live_px[1] > live_px[0] && live_px[1] > live_px[2],
            "expected green dominant live badge pixel, got {live_px:?}"
        );

        let standby_px = pixel_at(&standby, sw, 24, 24);
        assert!(
            standby_px[0] > standby_px[2] && standby_px[1] > standby_px[2],
            "expected amber standby badge pixel, got {standby_px:?}"
        );

        let off_px = pixel_at(&off, ow, 24, 24);
        assert_ne!(off_px, live_px, "off badge must differ from live badge");
        assert!(
            avg_luma(&off) < avg_luma(&live),
            "off icon should be dimmer overall than live icon"
        );
    }
}
