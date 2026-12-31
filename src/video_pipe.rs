//! Single local producer for framed duplex NV12 transport (protocol v2).
//! Only Windows Camera Frame Server may connect and receive camera pixels.
#![allow(unsafe_code)]

use std::io;
use std::mem;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows_sys::core::w;

pub const HEADER_LEN: usize = 24;
pub const MAX_DIMENSION: u32 = 4096;
pub const MAX_FPS: u32 = 120;
const PIPE_OUT_BUFFER_BYTES: u32 = 4 * 1024 * 1024;
const PIPE_IN_BUFFER_BYTES: u32 = 4096;
const FRAME_MAGIC: [u8; 4] = *b"VF02";
const TARGET_MAGIC: [u8; 4] = *b"VT02";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
}

impl VideoFormat {
    pub fn is_valid(self) -> bool {
        self.payload_len().is_some()
            && self.width <= u32::from(u16::MAX)
            && self.height <= u32::from(u16::MAX)
            && self.fps_num > 0
            && self.fps_den > 0
            && self.fps_num <= u32::from(u16::MAX)
            && self.fps_den <= u32::from(u16::MAX)
            && u64::from(self.fps_num) <= u64::from(self.fps_den) * u64::from(MAX_FPS)
    }

    pub fn payload_len(self) -> Option<usize> {
        if self.width < 2
            || self.height < 2
            || self.width > MAX_DIMENSION
            || self.height > MAX_DIMENSION
            || !self.width.is_multiple_of(2)
            || !self.height.is_multiple_of(2)
        {
            return None;
        }
        let pixels = (self.width as usize).checked_mul(self.height as usize)?;
        pixels.checked_add(pixels / 2)
    }

    pub fn fps_rounded(self) -> u32 {
        if self.fps_den == 0 {
            return 0;
        }
        ((u64::from(self.fps_num) + u64::from(self.fps_den) / 2) / u64::from(self.fps_den)).max(1)
            as u32
    }

    pub fn pack(self) -> u64 {
        u64::from(self.width as u16)
            | (u64::from(self.height as u16) << 16)
            | (u64::from(self.fps_num as u16) << 32)
            | (u64::from(self.fps_den as u16) << 48)
    }

    pub fn unpack(bits: u64) -> Option<Self> {
        if bits == 0 {
            return None;
        }
        let fmt = Self {
            width: u32::from(bits as u16),
            height: u32::from((bits >> 16) as u16),
            fps_num: u32::from((bits >> 32) as u16),
            fps_den: u32::from((bits >> 48) as u16),
        };
        fmt.is_valid().then_some(fmt)
    }
}

pub fn encode_frame_header(dst: &mut [u8], fmt: VideoFormat) -> bool {
    let Some(payload_len) = fmt.payload_len() else {
        return false;
    };
    let Ok(payload_u32) = u32::try_from(payload_len) else {
        return false;
    };
    if !fmt.is_valid() || dst.len() < HEADER_LEN {
        return false;
    }
    dst[0..4].copy_from_slice(&FRAME_MAGIC);
    dst[4..8].copy_from_slice(&fmt.width.to_le_bytes());
    dst[8..12].copy_from_slice(&fmt.height.to_le_bytes());
    dst[12..16].copy_from_slice(&fmt.fps_num.to_le_bytes());
    dst[16..20].copy_from_slice(&fmt.fps_den.to_le_bytes());
    dst[20..24].copy_from_slice(&payload_u32.to_le_bytes());
    true
}

pub fn decode_target_request(src: &[u8; HEADER_LEN]) -> Option<VideoFormat> {
    if src[0..4] != TARGET_MAGIC {
        return None;
    }
    let width = u32::from_le_bytes(src[4..8].try_into().expect("fixed slice"));
    let height = u32::from_le_bytes(src[8..12].try_into().expect("fixed slice"));
    let fps_num = u32::from_le_bytes(src[12..16].try_into().expect("fixed slice"));
    let fps_den = u32::from_le_bytes(src[16..20].try_into().expect("fixed slice"));
    let reserved = u32::from_le_bytes(src[20..24].try_into().expect("fixed slice"));
    if reserved != 0 {
        return None;
    }
    let fmt = VideoFormat {
        width,
        height,
        fps_num,
        fps_den,
    };
    fmt.is_valid().then_some(fmt)
}

#[derive(Default)]
pub struct ClientTargetState {
    target: AtomicU64,
    connected: AtomicBool,
}

impl ClientTargetState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self) -> Option<VideoFormat> {
        VideoFormat::unpack(self.target.load(Ordering::Acquire))
    }

    pub fn set(&self, fmt: Option<VideoFormat>) {
        let bits = fmt.filter(|f| f.is_valid()).map_or(0, VideoFormat::pack);
        self.target.store(bits, Ordering::Release);
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    pub fn set_connected(&self, connected: bool) {
        self.connected.store(connected, Ordering::Release);
    }
}

struct OwnedEvent(HANDLE);

impl OwnedEvent {
    fn new() -> io::Result<Self> {
        // SAFETY: Creates an unnamed manual-reset unsignaled event owned by this wrapper.
        let handle = unsafe { CreateEventW(null(), 1, 0, null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Unique owner of the event handle; pending overlapped I/O using this
            // event is canceled and awaited in VideoPipe::drop before OwnedEvent drops.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct VideoPipe {
    handle: HANDLE,
    connected: bool,
    connect_pending: bool,
    read_pending: bool,
    write_pending: bool,
    // Heap-pinned OVERLAPPED and read buffer so moving VideoPipe across threads
    // never invalidates kernel pointers while an overlapped call is in flight.
    connect_ov: Box<OVERLAPPED>,
    read_ov: Box<OVERLAPPED>,
    write_ov: Box<OVERLAPPED>,
    connect_event: OwnedEvent,
    read_event: OwnedEvent,
    write_event: OwnedEvent,
    read_buf: Box<[u8; HEADER_LEN]>,
    read_offset: usize,
    write_buf: Vec<u8>,
    client_target: Option<VideoFormat>,
    shared_target: Arc<ClientTargetState>,
}

// SAFETY: Windows named pipe and event handles have no thread affinity, and all
// overlapped operations are canceled via CancelIoEx (thread-independent) before
// teardown. Exclusive access is enforced by &mut self on every operation.
unsafe impl Send for VideoPipe {}

fn frame_server() -> Option<u32> {
    // SAFETY: local SCM, valid NUL-terminated service name, fixed-size status buffer.
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return None;
        }
        let service = OpenServiceW(scm, w!("FrameServer"), SERVICE_QUERY_STATUS);
        CloseServiceHandle(scm);
        if service.is_null() {
            return None;
        }
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0;
        let ok = QueryServiceStatusEx(
            service,
            SC_STATUS_PROCESS_INFO,
            (&raw mut status).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        );
        CloseServiceHandle(service);
        (ok != 0 && status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0)
            .then_some(status.dwProcessId)
    }
}

impl VideoPipe {
    pub fn new(shared_target: Arc<ClientTargetState>) -> io::Result<Self> {
        let connect_event = OwnedEvent::new()?;
        let read_event = OwnedEvent::new()?;
        let write_event = OwnedEvent::new()?;

        // SAFETY: Windows copies the security descriptor at creation. The descriptor
        // is allocated by the conversion API and freed exactly once, including on error.
        let handle = unsafe {
            let mut sd = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;GRGW;;;LS)(A;;GA;;;SY)(A;;GA;;;OW)"),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let handle = CreateNamedPipeW(
                w!("\\\\.\\pipe\\vaemcam-video-v2"),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_OUT_BUFFER_BYTES,
                PIPE_IN_BUFFER_BYTES,
                0,
                &sa,
            );
            let error = io::Error::last_os_error();
            LocalFree(sd);
            if handle == INVALID_HANDLE_VALUE {
                return Err(error);
            }
            handle
        };

        let mut connect_ov = Box::new(OVERLAPPED::default());
        connect_ov.hEvent = connect_event.raw();
        let mut read_ov = Box::new(OVERLAPPED::default());
        read_ov.hEvent = read_event.raw();
        let mut write_ov = Box::new(OVERLAPPED::default());
        write_ov.hEvent = write_event.raw();

        let mut pipe = Self {
            handle,
            connected: false,
            connect_pending: false,
            read_pending: false,
            write_pending: false,
            connect_ov,
            read_ov,
            write_ov,
            connect_event,
            read_event,
            write_event,
            read_buf: Box::new([0u8; HEADER_LEN]),
            read_offset: 0,
            write_buf: Vec::new(),
            client_target: None,
            shared_target,
        };
        pipe.start_listen();
        Ok(pipe)
    }

    pub fn cancel_pending_io(&mut self) {
        // Note: copy fields out via raw split avoids double &mut borrow of self.
        if self.connect_pending {
            // SAFETY: handle is valid; connect_ov is heap-pinned and owned exclusively by self.
            unsafe {
                let _ = CancelIoEx(self.handle, &*self.connect_ov);
                let mut ignored = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.connect_ov, &mut ignored, 1);
            }
            self.connect_pending = false;
        }
        if self.read_pending {
            // SAFETY: handle is valid; read_ov and read_buf are heap-pinned and owned by self.
            unsafe {
                let _ = CancelIoEx(self.handle, &*self.read_ov);
                let mut ignored = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.read_ov, &mut ignored, 1);
            }
            self.read_pending = false;
        }
        if self.write_pending {
            // SAFETY: handle is valid; write_ov and write_buf are owned by self until completion.
            unsafe {
                let _ = CancelIoEx(self.handle, &*self.write_ov);
                let mut ignored = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.write_ov, &mut ignored, 1);
            }
            self.write_pending = false;
        }
    }

    fn disconnect_and_relisten(&mut self) {
        self.cancel_pending_io();
        // SAFETY: `self.handle` is the unique owned server pipe instance.
        unsafe {
            let _ = DisconnectNamedPipe(self.handle);
        }
        self.connected = false;
        self.read_offset = 0;
        self.client_target = None;
        self.shared_target.set(None);
        self.shared_target.set_connected(false);
        self.start_listen();
    }

    fn start_listen(&mut self) {
        if self.connected || self.connect_pending {
            return;
        }
        // SAFETY: `self.handle` is an overlapped server pipe handle; `connect_ov` is
        // heap-pinned with a valid manual-reset event handle.
        unsafe {
            let _ = ResetEvent(self.connect_event.raw());
            let ok = ConnectNamedPipe(self.handle, &mut *self.connect_ov);
            if ok != 0 {
                self.accept_client();
                return;
            }
            match GetLastError() {
                ERROR_IO_PENDING => self.connect_pending = true,
                ERROR_PIPE_CONNECTED => self.accept_client(),
                _ => {}
            }
        }
    }

    fn accept_client(&mut self) {
        let mut pid = 0u32;
        // SAFETY: Pipe is connected; verifies the peer PID matches FrameServer service.
        let authorized = unsafe {
            GetNamedPipeClientProcessId(self.handle, &mut pid) != 0 && Some(pid) == frame_server()
        };
        if !authorized {
            self.disconnect_and_relisten();
            return;
        }
        self.connected = true;
        self.read_offset = 0;
        self.client_target = None;
        self.shared_target.set(None);
        self.shared_target.set_connected(true);
    }

    pub fn poll_connected(&mut self) -> bool {
        if self.connected {
            return true;
        }
        if !self.connect_pending {
            self.start_listen();
            return self.connected;
        }
        let mut ignored = 0u32;
        // SAFETY: `connect_ov` corresponds to the pending ConnectNamedPipe on `self.handle`.
        let done = unsafe { GetOverlappedResult(self.handle, &*self.connect_ov, &mut ignored, 0) };
        if done != 0 {
            self.connect_pending = false;
            self.accept_client();
            return self.connected;
        }
        // SAFETY: Immediate GetLastError after GetOverlappedResult failure.
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_INCOMPLETE {
            return false;
        }
        self.connect_pending = false;
        self.disconnect_and_relisten();
        false
    }

    pub fn poll_target(&mut self) -> Option<VideoFormat> {
        if !self.poll_connected() {
            return None;
        }
        for _ in 0..8 {
            let mut bytes = 0u32;
            if self.read_pending {
                // SAFETY: `read_ov` is bound to the active overlapped ReadFile into `read_buf`.
                let done =
                    unsafe { GetOverlappedResult(self.handle, &*self.read_ov, &mut bytes, 0) };
                if done == 0 {
                    // SAFETY: Immediate GetLastError after GetOverlappedResult failure.
                    let err = unsafe { GetLastError() };
                    if err == ERROR_IO_INCOMPLETE {
                        return self.client_target;
                    }
                    self.read_pending = false;
                    self.disconnect_and_relisten();
                    return None;
                }
                self.read_pending = false;
            } else {
                let remaining = HEADER_LEN - self.read_offset;
                let dst = &mut self.read_buf[self.read_offset..HEADER_LEN];
                // SAFETY: `read_buf` is heap-pinned and remains alive/unaliased until the
                // overlapped ReadFile completes or is canceled via CancelIoEx.
                unsafe {
                    let _ = ResetEvent(self.read_event.raw());
                    let ok = ReadFile(
                        self.handle,
                        dst.as_mut_ptr().cast(),
                        remaining as u32,
                        &mut bytes,
                        &mut *self.read_ov,
                    );
                    if ok == 0 {
                        let err = GetLastError();
                        if err == ERROR_IO_PENDING {
                            self.read_pending = true;
                            return self.client_target;
                        }
                        self.disconnect_and_relisten();
                        return None;
                    }
                }
            }
            if bytes == 0 {
                self.disconnect_and_relisten();
                return None;
            }
            self.read_offset += bytes as usize;
            if self.read_offset == HEADER_LEN {
                let Some(fmt) = decode_target_request(&self.read_buf) else {
                    self.disconnect_and_relisten();
                    return None;
                };
                self.read_offset = 0;
                self.client_target = Some(fmt);
                self.shared_target.set(Some(fmt));
            }
        }
        self.client_target
    }

    fn poll_write(&mut self) -> bool {
        if !self.write_pending {
            return true;
        }
        let mut written = 0u32;
        // SAFETY: `write_ov` corresponds to the pending overlapped WriteFile reading `write_buf`.
        let done = unsafe { GetOverlappedResult(self.handle, &*self.write_ov, &mut written, 0) };
        if done != 0 {
            self.write_pending = false;
            if written as usize != self.write_buf.len() {
                self.disconnect_and_relisten();
                return false;
            }
            return true;
        }
        // SAFETY: Immediate GetLastError after GetOverlappedResult failure.
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_INCOMPLETE {
            return false;
        }
        self.write_pending = false;
        self.disconnect_and_relisten();
        false
    }

    /// Submits a framed NV12 buffer (24-byte `VF02` header space followed by exact payload)
    /// without blocking or copying by swapping `buf` with the internal write buffer.
    ///
    /// Returns `true` if the frame was accepted for delivery to Frame Server.
    pub fn try_submit_frame(&mut self, buf: &mut Vec<u8>, fmt: VideoFormat) -> bool {
        let Some(payload_len) = fmt.payload_len() else {
            return false;
        };
        if buf.len() != HEADER_LEN + payload_len {
            return false;
        }
        if !self.poll_connected() || !self.poll_write() {
            return false;
        }
        if !encode_frame_header(buf, fmt) {
            return false;
        }
        mem::swap(buf, &mut self.write_buf);
        let len = match u32::try_from(self.write_buf.len()) {
            Ok(v) => v,
            Err(_) => {
                mem::swap(buf, &mut self.write_buf);
                return false;
            }
        };
        let mut written = 0u32;
        // SAFETY: `self.write_buf` is not touched or resized while `self.write_pending` is true;
        // `write_ov` is heap-pinned and owned exclusively by self.
        unsafe {
            let _ = ResetEvent(self.write_event.raw());
            let ok = WriteFile(
                self.handle,
                self.write_buf.as_ptr().cast(),
                len,
                &mut written,
                &mut *self.write_ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err == ERROR_IO_PENDING {
                    self.write_pending = true;
                    return true;
                }
                self.disconnect_and_relisten();
                return false;
            }
        }
        if written != len {
            self.disconnect_and_relisten();
            return false;
        }
        true
    }

    /// Prepares the pipe to move cleanly without leaving a partial frame in the byte stream.
    pub fn flush_for_handoff(&mut self) {
        if self.write_pending {
            // Wait briefly for an in-flight frame write to finish completely. If it times out
            // or fails, disconnect and relisten rather than canceling mid-frame on a live stream.
            // SAFETY: `write_event` is valid and owned by self; `write_ov` is heap-pinned.
            let waited = unsafe { WaitForSingleObject(self.write_event.raw(), 250) };
            if waited == WAIT_OBJECT_0 {
                let mut written = 0u32;
                // SAFETY: `write_ov` corresponds to the signaled overlapped WriteFile on `self.handle`.
                let done =
                    unsafe { GetOverlappedResult(self.handle, &*self.write_ov, &mut written, 0) };
                self.write_pending = false;
                if done == 0 || written as usize != self.write_buf.len() {
                    self.disconnect_and_relisten();
                    return;
                }
            } else {
                self.disconnect_and_relisten();
                return;
            }
        }
        let _ = self.poll_target();
    }
}

impl Drop for VideoPipe {
    fn drop(&mut self) {
        self.shared_target.set_connected(false);
        self.cancel_pending_io();
        // SAFETY: `self` is the unique owner of `self.handle`, and all overlapped I/O
        // referencing internal buffers has been canceled and awaited above.
        unsafe {
            let _ = DisconnectNamedPipe(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_format_validation_and_packing() {
        let formats = [
            VideoFormat {
                width: 3840,
                height: 2160,
                fps_num: 60,
                fps_den: 1,
            },
            VideoFormat {
                width: 3840,
                height: 2160,
                fps_num: 30,
                fps_den: 1,
            },
            VideoFormat {
                width: 1920,
                height: 1080,
                fps_num: 60,
                fps_den: 1,
            },
            VideoFormat {
                width: 1280,
                height: 720,
                fps_num: 30,
                fps_den: 1,
            },
        ];
        for fmt in formats {
            assert!(fmt.is_valid(), "expected valid format {fmt:?}");
            assert_eq!(VideoFormat::unpack(fmt.pack()), Some(fmt));
        }
        assert_eq!(formats[0].payload_len(), Some(3840 * 2160 * 3 / 2));
        assert_eq!(formats[2].payload_len(), Some(1920 * 1080 * 3 / 2));
        assert_eq!(VideoFormat::unpack(0), None);
        assert!(
            !VideoFormat {
                width: 1921,
                height: 1080,
                fps_num: 60,
                fps_den: 1,
            }
            .is_valid()
        );
        assert!(
            !VideoFormat {
                width: 1920,
                height: 1080,
                fps_num: 240,
                fps_den: 1,
            }
            .is_valid()
        );
    }

    #[test]
    fn header_encode_and_target_decode_round_trip() {
        let fmt = VideoFormat {
            width: 3840,
            height: 2160,
            fps_num: 60,
            fps_den: 1,
        };
        let mut frame_hdr = [0u8; HEADER_LEN];
        assert!(encode_frame_header(&mut frame_hdr, fmt));
        assert_eq!(&frame_hdr[0..4], b"VF02");
        assert_eq!(
            u32::from_le_bytes(frame_hdr[20..24].try_into().unwrap()),
            3840 * 2160 * 3 / 2
        );

        let mut target_pkt = [0u8; HEADER_LEN];
        target_pkt[0..4].copy_from_slice(b"VT02");
        target_pkt[4..8].copy_from_slice(&fmt.width.to_le_bytes());
        target_pkt[8..12].copy_from_slice(&fmt.height.to_le_bytes());
        target_pkt[12..16].copy_from_slice(&fmt.fps_num.to_le_bytes());
        target_pkt[16..20].copy_from_slice(&fmt.fps_den.to_le_bytes());
        assert_eq!(decode_target_request(&target_pkt), Some(fmt));

        target_pkt[23] = 1;
        assert_eq!(decode_target_request(&target_pkt), None);
        target_pkt[23] = 0;
        target_pkt[0] = b'X';
        assert_eq!(decode_target_request(&target_pkt), None);
    }
}
