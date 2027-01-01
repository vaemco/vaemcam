//! Minimalist dark studio desktop interface for vaemCam built with GPUI 0.3.0.

use std::array;
use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, ElementId, FontWeight, Image, ImageFormat, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, QuitMode, RenderImage, SharedString, Task,
    TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle, WindowOptions, canvas,
    div, img, prelude::*, px, relative, rgb, rgba, size,
};
use gpui_platform::application;
use image::{Frame, RgbaImage};
use serde_json::{Value, json};
use smallvec::smallvec;

use crate::Status;
use crate::config::{self, AppConfig};
use crate::transform::{
    DenoiseLevel, DenoiseState, GradeState, ImageGrade, PreviewHub, Rotation, TransformState,
    VideoTransform,
};
use crate::tray::{self, TrayAction, TrayHandle};

const LOGO_BYTES: &[u8] = include_bytes!("../assets/logo.png");

const BG_APP: u32 = 0x0B0C0E;
const BG_STAGE: u32 = 0x07080A;
const BG_CARD: u32 = 0x111317;
const BG_RAIL: u32 = 0x14171C;
const BG_CONTROL: u32 = 0x181B20;
const BG_CONTROL_HOVER: u32 = 0x20242B;
const BG_ACTIVE: u32 = 0x252A33;
const BG_TRACK: u32 = 0x232730;

const BORDER_CARD: u32 = 0xFFFFFF0F;
const BORDER_CONTROL: u32 = 0xFFFFFF12;
const BORDER_ACTIVE: u32 = 0xFFFFFF24;
const BORDER_DIVIDER: u32 = 0xFFFFFF0A;

const TEXT_PRIMARY: u32 = 0xF3F4F6;
const TEXT_SECONDARY: u32 = 0x9CA3AF;
const TEXT_MUTED: u32 = 0x6B7280;

const PRIMARY_BG: u32 = 0xE5E7EB;
const PRIMARY_BG_HOVER: u32 = 0xF3F4F6;
const PRIMARY_TEXT: u32 = 0x0B0C0E;

const SLIDER_FILL: u32 = 0xD1D5DB;
const SLIDER_FILL_ACTIVE: u32 = 0xF3F4F6;
const SLIDER_THUMB: u32 = 0xF9FAFB;
const SLIDER_THUMB_DISABLED: u32 = 0x4B5563;
const SLIDER_DISABLED: u32 = 0x374151;

const DOT_LIVE: u32 = 0x34D399;
const DOT_AMBER: u32 = 0xFBBF24;
const DOT_OFFLINE: u32 = 0x525866;

const DANGER_TEXT: u32 = 0xFCA5A5;
const DANGER_BG: u32 = 0xEF44441A;
const DANGER_BG_HOVER: u32 = 0xEF444429;
const DANGER_BORDER: u32 = 0xEF444438;

const OVERLAY_BG: u32 = 0x0B0C0ECC;

const WB_TEMP_MIN: f64 = 2500.0;
const WB_TEMP_MAX: f64 = 8000.0;
const WB_TEMP_DEFAULT: f64 = 5000.0;
const WB_TINT_MIN: f64 = -50.0;
const WB_TINT_MAX: f64 = 50.0;
const WB_TINT_DEFAULT: f64 = 0.0;

const ROTATIONS: [Rotation; 4] = [
    Rotation::Deg0,
    Rotation::Deg90,
    Rotation::Deg180,
    Rotation::Deg270,
];

const DENOISE_LEVELS: [DenoiseLevel; 4] = [
    DenoiseLevel::Off,
    DenoiseLevel::Low,
    DenoiseLevel::Medium,
    DenoiseLevel::High,
];

const FORMATS: [(&str, &str, &str); 4] = [
    ("Size", "resolution", "resolutions"),
    ("FPS", "fps", "frameRates"),
    ("Codec", "codec", "codecs"),
    ("Quality", "quality", ""),
];

const SLIDER_COUNT: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SliderKind {
    Zoom,
    ExposureBias,
    Focus,
    WbTemp,
    WbTint,
    Brightness,
    Contrast,
    Saturation,
    Warmth,
    Gamma,
}

impl SliderKind {
    const fn index(self) -> usize {
        match self {
            Self::Zoom => 0,
            Self::ExposureBias => 1,
            Self::Focus => 2,
            Self::WbTemp => 3,
            Self::WbTint => 4,
            Self::Brightness => 5,
            Self::Contrast => 6,
            Self::Saturation => 7,
            Self::Warmth => 8,
            Self::Gamma => 9,
        }
    }

    const fn is_grade(self) -> bool {
        matches!(
            self,
            Self::Brightness | Self::Contrast | Self::Saturation | Self::Warmth | Self::Gamma
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveDrag {
    kind: SliderKind,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
}

type TrayStatusKey = (bool, bool, bool, bool, bool);

/// Runtime handles and initial state passed into the GPUI desktop shell.
pub struct AppRuntime {
    pub commands: SyncSender<String>,
    pub status: Arc<Mutex<Status>>,
    pub transform: Arc<TransformState>,
    pub grade: Arc<GradeState>,
    pub denoise: Arc<DenoiseState>,
    pub preview: Arc<PreviewHub>,
    pub auto_reconnect: Arc<AtomicBool>,
    pub low_power: Arc<AtomicBool>,
    pub shutdown: Arc<AtomicBool>,
    pub tray: Option<Arc<TrayHandle>>,
    pub tray_rx: Receiver<TrayAction>,
    pub initial_config: AppConfig,
    pub force_show: bool,
}

struct AppControl {
    commands: SyncSender<String>,
    status: Arc<Mutex<Status>>,
    transform: Arc<TransformState>,
    grade: Arc<GradeState>,
    denoise: Arc<DenoiseState>,
    preview: Arc<PreviewHub>,
    auto_reconnect: Arc<AtomicBool>,
    low_power: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    tray: Option<Arc<TrayHandle>>,
    config: AppConfig,
    quitting: bool,
    active_window: Option<WindowHandle<StudioView>>,
    window_opening: bool,
    last_tray_status_key: TrayStatusKey,
}

fn status_tray_key(status: &Status) -> TrayStatusKey {
    (
        status.connected,
        status.connecting,
        status.reconnecting,
        status.standby,
        status.armed,
    )
}

fn send_json_command(commands: &SyncSender<String>, value: Value) {
    if let Ok(serialized) = serde_json::to_string(&value) {
        let _ = commands.try_send(serialized);
    }
}

impl AppControl {
    fn notify_tray(&self) {
        if let Some(handle) = &self.tray {
            handle.notify_status();
        }
    }

    fn sync_tray_status(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let Ok(guard) = self.status.lock() else {
            return;
        };
        let key = status_tray_key(&guard);
        drop(guard);
        if key != self.last_tray_status_key {
            self.last_tray_status_key = key;
            self.notify_tray();
        }
    }

    fn save_config(&self) {
        config::save(&self.config);
    }

    fn toggle_connect(&mut self) {
        let (connected, connecting, reconnecting) = self
            .status
            .lock()
            .map(|state| (state.connected, state.connecting, state.reconnecting))
            .unwrap_or((false, false, false));

        if connected || connecting || reconnecting {
            let _ = self.commands.try_send("disconnect".into());
            self.notify_tray();
            return;
        }

        if self.commands.try_send("connect".into()).is_ok() {
            if let Ok(mut state) = self.status.lock() {
                state.connecting = true;
                state.reconnecting = false;
                state.message = "Connecting to LensLink over USB...".into();
                self.last_tray_status_key = status_tray_key(&state);
            }
            self.notify_tray();
        }
    }

    fn toggle_stream(&self) {
        let (connected, standby, armed) = self
            .status
            .lock()
            .map(|state| (state.connected, state.standby, state.armed))
            .unwrap_or((false, false, false));

        if connected && standby && armed {
            send_json_command(&self.commands, json!({"cmd": "start_stream"}));
            self.notify_tray();
        } else if connected && !standby {
            send_json_command(&self.commands, json!({"cmd": "stop_stream"}));
            self.notify_tray();
        }
    }
}

fn show_setup(status: &Status) -> bool {
    !status.connected && !status.connecting && !status.reconnecting
}

struct SetupCheck {
    ffmpeg: bool,
    devices: Option<usize>,
}

impl SetupCheck {
    fn start() -> std::thread::JoinHandle<Self> {
        std::thread::spawn(|| Self {
            ffmpeg: crate::decoder::executable().is_ok(),
            devices: crate::mux::count().ok(),
        })
    }

    fn usb_hint(&self) -> &'static str {
        match self.devices {
            None => "Install Apple Devices or restart Apple Mobile Device Service.",
            Some(0) => "Connect an unlocked iPhone by USB and trust this PC.",
            Some(1) => "Open LensLink on your iPhone, then select Connect.",
            Some(_) => "Leave only one iPhone connected by USB.",
        }
    }
}

struct StudioView {
    control: Rc<RefCell<AppControl>>,
    commands: SyncSender<String>,
    status: Arc<Mutex<Status>>,
    transform: Arc<TransformState>,
    grade: Arc<GradeState>,
    denoise: Arc<DenoiseState>,
    preview: Arc<PreviewHub>,
    auto_reconnect: Arc<AtomicBool>,
    low_power: Arc<AtomicBool>,
    snapshot: Status,
    setup_task: Option<std::thread::JoinHandle<SetupCheck>>,
    setup: Option<SetupCheck>,
    logo: Arc<Image>,
    preview_image: Option<Arc<RenderImage>>,
    preview_seq: u64,
    quarter_turn_notice: bool,
    camera_expanded: bool,
    orientation_expanded: bool,
    preset_saved_notice: Option<String>,
    autostart_enabled: bool,
    autostart_error: Option<String>,
    slider_bounds: [Rc<Cell<Bounds<Pixels>>>; SLIDER_COUNT],
    active_drag: Option<ActiveDrag>,
    _poll_task: Task<()>,
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn number_field(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn bool_field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn normalize_zero(value: f64) -> f64 {
    if value == 0.0 || value.abs() < 1e-9 {
        0.0
    } else {
        value
    }
}

fn clamp_opt(value: f64, min: Option<f64>, max: Option<f64>) -> f64 {
    match (min, max) {
        (Some(lo), Some(hi)) if lo <= hi => value.clamp(lo, hi),
        (Some(lo), None) => value.max(lo),
        (None, Some(hi)) => value.min(hi),
        _ => value,
    }
}

fn manual_exposure_command(state: &Value) -> Option<Value> {
    if !bool_field(state, "supportsManualExposure") {
        return None;
    }
    if string_field(state, "exposureMode") == Some("manual") {
        return Some(json!({"cmd":"exposure","mode":"auto"}));
    }
    let iso = clamp_opt(
        number_field(state, "iso")?,
        number_field(state, "minISO"),
        number_field(state, "maxISO"),
    );
    let shutter = clamp_opt(
        number_field(state, "shutterSeconds")?,
        number_field(state, "minShutterSeconds"),
        number_field(state, "maxShutterSeconds"),
    );
    Some(json!({"cmd":"exposure","mode":"manual","iso":iso,"shutterSeconds":shutter}))
}

fn white_balance_command(temperature: f64, tint: f64) -> Value {
    let temp = if temperature.is_finite() {
        temperature.clamp(WB_TEMP_MIN, WB_TEMP_MAX).round()
    } else {
        WB_TEMP_DEFAULT
    };
    let ti = if tint.is_finite() {
        tint.clamp(WB_TINT_MIN, WB_TINT_MAX).round()
    } else {
        WB_TINT_DEFAULT
    };
    json!({
        "cmd": "white_balance",
        "mode": "locked",
        "temperature": normalize_zero(temp),
        "tint": normalize_zero(ti)
    })
}

fn map_slider_value(x: f32, left: f32, width: f32, min: f64, max: f64, step: f64) -> f64 {
    if !min.is_finite() {
        return 0.0;
    }
    if !width.is_finite() || width <= 0.0 || !max.is_finite() || max <= min {
        return min;
    }
    let ratio = ((x - left) / width).clamp(0.0, 1.0) as f64;
    let raw = min + ratio * (max - min);
    let snapped = if step.is_finite() && step > 0.0 {
        ((raw - min) / step).round() * step + min
    } else {
        raw
    };
    let normalized = if step >= 0.001 {
        (snapped * 10_000.0).round() / 10_000.0
    } else {
        snapped
    };
    normalize_zero(normalized.clamp(min, max))
}

fn slider_fraction(value: f64, min: f64, max: f64) -> f32 {
    if !value.is_finite() || !min.is_finite() || !max.is_finite() || max <= min {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
}

fn format_choice_label(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

fn viewer_output_badge(transform: VideoTransform) -> (&'static str, bool) {
    match (transform.mirror_h, transform.flip_v) {
        (false, false) => ("Viewer output: un-mirrored", false),
        (true, false) => ("Viewer output: mirrored (backwards text)", true),
        (false, true) => ("Viewer output: flipped vertically", true),
        (true, true) => ("Viewer output: mirrored + flipped V", true),
    }
}

fn orientation_guidance(transform: VideoTransform) -> (&'static str, bool) {
    match (transform.mirror_h, transform.flip_v) {
        (false, false) => (
            "Preview matches what OBS, Teams, and Discord viewers receive (text reads normally). Teams and Discord mirror only your local self-preview.",
            false,
        ),
        (true, false) => (
            "Mirror is on: OBS, Teams, and Discord viewers receive backwards text. Teams/Discord self-preview mirrors it again, making text look normal only to you.",
            true,
        ),
        (false, true) => (
            "Flip V is on: OBS, Teams, and Discord viewers receive upside-down vertical framing matching this preview.",
            true,
        ),
        (true, true) => (
            "Mirror and Flip V are on: OBS, Teams, and Discord viewers receive mirrored, vertically flipped video matching this preview.",
            true,
        ),
    }
}

fn format_preview_tag(
    transform: VideoTransform,
    grade: ImageGrade,
    denoise: DenoiseLevel,
    active_preset: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if transform.rotation != Rotation::Deg0 {
        parts.push(transform.rotation.label().to_owned());
    }
    if transform.mirror_h {
        parts.push("Mirror".to_owned());
    }
    if transform.flip_v {
        parts.push("Flip V".to_owned());
    }
    if !grade.is_neutral() {
        let label = active_preset.unwrap_or("Graded");
        parts.push(label.to_owned());
    }
    if denoise != DenoiseLevel::Off {
        parts.push("Denoised".to_owned());
    }
    parts.join(" | ")
}

fn status_indicator(status: &Status) -> (u32, &'static str) {
    if status.connected && !status.standby {
        (DOT_LIVE, "Live")
    } else if status.reconnecting {
        (DOT_AMBER, "Reconnecting")
    } else if status.connected && status.standby {
        (DOT_AMBER, "Standby")
    } else if status.connecting {
        (DOT_AMBER, "Connecting")
    } else {
        (DOT_OFFLINE, "Offline")
    }
}

// Let Windows handle caption clicks, snapping and accessibility shortcuts.
fn caption_button(
    id: &'static str,
    area: WindowControlArea,
    glyph: &'static str,
) -> impl IntoElement {
    let close = area == WindowControlArea::Close;
    div()
        .id(id)
        .window_control_area(area)
        .w(px(38.))
        .h(px(32.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe Fluent Icons")
        .text_size(px(11.))
        .text_color(rgb(TEXT_SECONDARY))
        .hover(move |style| {
            style
                .bg(rgb(if close { 0xC42B36 } else { BG_CONTROL_HOVER }))
                .text_color(rgb(TEXT_PRIMARY))
        })
        .child(glyph)
}

fn pill_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(10.))
        .py(px(5.))
        .rounded(px(7.))
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(enabled && selected, |el| {
            el.bg(rgb(BG_ACTIVE))
                .border_color(rgba(BORDER_ACTIVE))
                .text_color(rgb(TEXT_PRIMARY))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_CONTROL_HOVER)))
        })
        .when(enabled && !selected, |el| {
            el.bg(rgb(BG_CONTROL))
                .border_color(rgba(BORDER_CONTROL))
                .text_color(rgb(TEXT_SECONDARY))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_CONTROL_HOVER)).text_color(rgb(TEXT_PRIMARY)))
        })
        .when(!enabled && selected, |el| {
            el.bg(rgb(BG_RAIL))
                .border_color(rgba(BORDER_CONTROL))
                .text_color(rgb(TEXT_MUTED))
                .cursor_default()
        })
        .when(!enabled && !selected, |el| {
            el.bg(rgb(BG_CARD))
                .border_color(rgba(BORDER_CARD))
                .text_color(rgb(TEXT_MUTED))
                .cursor_default()
        })
        .child(label.into())
}

fn minimal_switch(enabled: bool) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(34.))
        .h(px(18.))
        .p(px(2.))
        .rounded_full()
        .border_1()
        .flex()
        .flex_row()
        .items_center()
        .when(enabled, |el| {
            el.bg(rgb(PRIMARY_BG))
                .border_color(rgb(PRIMARY_BG))
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .size(px(12.))
                        .rounded_full()
                        .bg(rgb(PRIMARY_TEXT)),
                )
        })
        .when(!enabled, |el| {
            el.bg(rgb(BG_TRACK))
                .border_color(rgba(BORDER_CONTROL))
                .child(
                    div()
                        .flex_none()
                        .size(px(12.))
                        .rounded_full()
                        .bg(rgb(TEXT_SECONDARY)),
                )
                .child(div().flex_1())
        })
}

fn hairline_divider() -> impl IntoElement {
    div().w_full().h(px(1.)).bg(rgba(BORDER_DIVIDER))
}

fn section_toggle(
    id: &'static str,
    title: &'static str,
    expanded: bool,
) -> gpui::Stateful<gpui::Div> {
    card_surface()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .py(px(9.))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|style| style.bg(rgb(BG_CONTROL_HOVER)))
        .child(title)
        .child(div().text_color(rgb(TEXT_SECONDARY)).child(if expanded {
            "Collapse"
        } else {
            "Expand"
        }))
}

fn card_surface() -> gpui::Div {
    div()
        .w_full()
        .rounded(px(10.))
        .bg(rgb(BG_CARD))
        .border_1()
        .border_color(rgba(BORDER_CARD))
        .p(px(14.))
}

impl StudioView {
    fn new(control: Rc<RefCell<AppControl>>, cx: &mut Context<Self>) -> Self {
        let (commands, status, transform, grade, denoise, preview, auto_reconnect, low_power) = {
            let ctrl = control.borrow();
            (
                ctrl.commands.clone(),
                ctrl.status.clone(),
                ctrl.transform.clone(),
                ctrl.grade.clone(),
                ctrl.denoise.clone(),
                ctrl.preview.clone(),
                ctrl.auto_reconnect.clone(),
                ctrl.low_power.clone(),
            )
        };
        let snapshot = status.lock().map(|guard| guard.clone()).unwrap_or_default();
        let logo = Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_BYTES.to_vec()));
        let slider_bounds = array::from_fn(|_| Rc::new(Cell::new(Bounds::default())));
        let autostart_enabled = tray::autostart_enabled();

        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                let interval = this
                    .update(cx, |view, _| {
                        if view.preview.is_enabled()
                            && view.snapshot.connected
                            && !view.snapshot.standby
                        {
                            if view.low_power.load(Ordering::Relaxed) {
                                Duration::from_millis(100)
                            } else {
                                Duration::from_millis(50)
                            }
                        } else if view.snapshot.connected
                            || view.snapshot.connecting
                            || view.snapshot.reconnecting
                        {
                            Duration::from_millis(500)
                        } else {
                            Duration::from_millis(1000)
                        }
                    })
                    .unwrap_or(Duration::from_millis(1000));
                cx.background_executor().timer(interval).await;
                if this.update(cx, |view, cx| view.poll(cx)).is_err() {
                    break;
                }
            }
        });

        cx.on_release(|view, cx| {
            view.drop_preview_image(cx);
        })
        .detach();

        Self {
            control,
            commands,
            status,
            transform,
            grade,
            denoise,
            preview,
            auto_reconnect,
            low_power,
            snapshot,
            setup_task: Some(SetupCheck::start()),
            setup: None,
            logo,
            preview_image: None,
            preview_seq: 0,
            quarter_turn_notice: false,
            camera_expanded: false,
            orientation_expanded: false,
            preset_saved_notice: None,
            autostart_enabled,
            autostart_error: None,
            slider_bounds,
            active_drag: None,
            _poll_task: poll_task,
        }
    }

    fn drop_preview_image(&mut self, cx: &mut App) {
        if let Some(prev) = self.preview_image.take() {
            cx.drop_image(prev, None);
        }
    }

    fn send_json(&self, value: Value) {
        send_json_command(&self.commands, value);
    }

    fn update_config(&self, f: impl FnOnce(&mut AppConfig)) {
        let mut ctrl = self.control.borrow_mut();
        f(&mut ctrl.config);
        ctrl.save_config();
    }

    fn is_orientation_locked(&self) -> bool {
        self.control.borrow().config.orientation_locked
    }

    fn is_active_stream(&self) -> bool {
        self.snapshot.connected && !self.snapshot.standby
    }

    fn is_controls_active(&self) -> bool {
        self.is_active_stream() && self.snapshot.state.is_object()
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;

        if self
            .setup_task
            .as_ref()
            .is_some_and(|task| task.is_finished())
            && let Some(task) = self.setup_task.take()
        {
            self.setup = task.join().ok();
            changed = true;
        }

        if let Ok(guard) = self.status.lock()
            && *guard != self.snapshot
        {
            let refresh_setup = show_setup(&guard) && !show_setup(&self.snapshot);
            self.snapshot = guard.clone();
            changed = true;
            drop(guard);
            if refresh_setup && self.setup_task.is_none() {
                self.setup_task = Some(SetupCheck::start());
            }
            let mut ctrl = self.control.borrow_mut();
            let key = status_tray_key(&self.snapshot);
            ctrl.last_tray_status_key = key;
            ctrl.notify_tray();
        }

        let active_stream = self.is_active_stream();
        if !active_stream && self.quarter_turn_notice {
            self.quarter_turn_notice = false;
            changed = true;
        }

        if self.preview.is_enabled() && active_stream {
            if let Some(frame) = self.preview.take_if_newer(self.preview_seq) {
                self.preview_seq = frame.seq;
                // GPUI 0.3.0 RenderImage uploads raw bytes directly to DXGI_FORMAT_B8G8R8A8_UNORM
                // without swapping channels, so pass BGRA bytes straight through RgbaImage.
                if let Some(buffer) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) {
                    let image = Arc::new(RenderImage::new(smallvec![Frame::new(buffer)]));
                    self.drop_preview_image(cx);
                    self.preview_image = Some(image);
                    changed = true;
                }
            }
        } else if self.preview_image.is_some() {
            self.drop_preview_image(cx);
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        let next = !self.preview.is_enabled();
        self.preview.set_enabled(next);
        if !next {
            self.drop_preview_image(cx);
        }
        cx.notify();
    }

    fn toggle_connect(&mut self, cx: &mut Context<Self>) {
        self.control.borrow_mut().toggle_connect();
        if let Ok(guard) = self.status.lock()
            && *guard != self.snapshot
        {
            self.snapshot = guard.clone();
        }
        cx.notify();
    }

    fn toggle_stream(&mut self) {
        self.control.borrow().toggle_stream();
    }

    fn toggle_auto_reconnect(&mut self, cx: &mut Context<Self>) {
        let next = !self.auto_reconnect.load(Ordering::Relaxed);
        self.auto_reconnect.store(next, Ordering::Relaxed);
        self.update_config(|cfg| cfg.auto_reconnect = next);
        cx.notify();
    }

    fn toggle_low_power(&mut self, cx: &mut Context<Self>) {
        let next = !self.low_power.load(Ordering::Relaxed);
        self.low_power.store(next, Ordering::Relaxed);
        self.preview.set_low_power(next);
        self.update_config(|cfg| cfg.low_power = next);
        cx.notify();
    }

    fn toggle_orientation_lock(&mut self, cx: &mut Context<Self>) {
        self.update_config(|cfg| cfg.orientation_locked = !cfg.orientation_locked);
        cx.notify();
    }

    fn toggle_start_in_tray(&mut self, cx: &mut Context<Self>) {
        self.update_config(|cfg| cfg.start_in_tray = !cfg.start_in_tray);
        cx.notify();
    }

    fn set_close_to_tray(&mut self, minimize: bool, cx: &mut Context<Self>) {
        let changed = {
            let mut ctrl = self.control.borrow_mut();
            if ctrl.config.close_to_tray == minimize {
                false
            } else {
                ctrl.config.close_to_tray = minimize;
                ctrl.save_config();
                true
            }
        };
        if changed {
            cx.notify();
        }
    }

    fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let next = !self.autostart_enabled;
        match tray::set_autostart(next) {
            Ok(()) => {
                self.autostart_enabled = next;
                self.autostart_error = None;
            }
            Err(err) => {
                self.autostart_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    fn apply_transform(&mut self, next: VideoTransform, cx: &mut Context<Self>) {
        if self.is_orientation_locked() {
            return;
        }
        let current = self.transform.get();
        if current == next {
            return;
        }
        if self.is_active_stream() {
            self.quarter_turn_notice = true;
        }
        self.preset_saved_notice = None;
        self.transform.set(next);
        self.update_config(|cfg| cfg.transform = next);
        cx.notify();
    }

    fn reset_orientation(&mut self, cx: &mut Context<Self>) {
        if self.is_orientation_locked() {
            return;
        }
        let current = self.transform.get();
        let default_transform = VideoTransform::default();
        if current == default_transform {
            return;
        }
        if self.is_active_stream() {
            self.quarter_turn_notice = true;
        }
        self.preset_saved_notice = None;
        self.transform.set(default_transform);
        self.update_config(|cfg| cfg.transform = default_transform);
        cx.notify();
    }

    fn set_denoise(&mut self, level: DenoiseLevel, cx: &mut Context<Self>) {
        if self.denoise.get() == level {
            return;
        }
        self.preset_saved_notice = None;
        self.denoise.set(level);
        self.update_config(|cfg| cfg.denoise = level);
        cx.notify();
    }

    fn apply_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let preset = self
            .control
            .borrow()
            .config
            .presets
            .iter()
            .find(|p| p.name == name)
            .cloned();
        let Some(preset) = preset else {
            return;
        };
        self.grade.set(preset.grade);
        self.denoise.set(preset.denoise);
        let locked = self.is_orientation_locked();
        let mut next_transform = self.transform.get();
        if !locked {
            next_transform.mirror_h = preset.mirror_h;
            next_transform.flip_v = preset.flip_v;
            if next_transform != self.transform.get() && self.is_active_stream() {
                self.quarter_turn_notice = true;
            }
            self.transform.set(next_transform);
        }
        self.preset_saved_notice = None;
        self.update_config(|cfg| {
            cfg.grade = preset.grade;
            cfg.denoise = preset.denoise;
            if !locked {
                cfg.transform = next_transform;
            }
            cfg.active_preset = Some(preset.name);
        });
        cx.notify();
    }

    fn save_active_preset(&mut self, cx: &mut Context<Self>) {
        let target_name = self
            .control
            .borrow()
            .config
            .active_preset
            .clone()
            .unwrap_or_else(|| "Discord".to_owned());
        let grade = self.grade.get();
        let transform = self.transform.get();
        let denoise = self.denoise.get();
        self.update_config(|cfg| {
            cfg.grade = grade;
            cfg.denoise = denoise;
            cfg.transform = transform;
            cfg.save_preset(
                &target_name,
                grade,
                transform.mirror_h,
                transform.flip_v,
                denoise,
            );
        });
        self.preset_saved_notice = Some(format!("Saved to {target_name}"));
        cx.notify();
    }

    fn apply_grade_slider(&self, kind: SliderKind, value: f64) {
        let mut next = self.grade.get();
        match kind {
            SliderKind::Brightness => next.brightness = (value / 100.0).clamp(-0.5, 0.5) as f32,
            SliderKind::Contrast => next.contrast = (value / 100.0).clamp(0.5, 1.8) as f32,
            SliderKind::Saturation => next.saturation = (value / 100.0).clamp(0.0, 2.0) as f32,
            SliderKind::Warmth => next.warmth = (value / 100.0).clamp(-0.5, 0.5) as f32,
            SliderKind::Gamma => next.gamma = value.clamp(0.6, 1.6) as f32,
            _ => return,
        }
        self.grade.set(next);
    }

    fn reset_color(&mut self, cx: &mut Context<Self>) {
        let default_grade = ImageGrade::default();
        self.preset_saved_notice = None;
        self.grade.set(default_grade);
        self.denoise.set(DenoiseLevel::Off);
        self.update_config(|cfg| {
            cfg.grade = default_grade;
            cfg.denoise = DenoiseLevel::Off;
            cfg.active_preset = None;
        });
        cx.notify();
    }

    fn begin_drag(
        &mut self,
        kind: SliderKind,
        min: f64,
        max: f64,
        step: f64,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        let bounds = self.slider_bounds[kind.index()].get();
        let value = map_slider_value(
            f32::from(event.position.x),
            f32::from(bounds.left()),
            f32::from(bounds.size.width),
            min,
            max,
            step,
        );
        self.active_drag = Some(ActiveDrag {
            kind,
            min,
            max,
            step,
            value,
        });
        if kind.is_grade() {
            self.preset_saved_notice = None;
            self.apply_grade_slider(kind, value);
        }
        cx.notify();
    }

    fn update_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(mut drag) = self.active_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.commit_drag(cx);
            return;
        }
        let bounds = self.slider_bounds[drag.kind.index()].get();
        let next_value = map_slider_value(
            f32::from(event.position.x),
            f32::from(bounds.left()),
            f32::from(bounds.size.width),
            drag.min,
            drag.max,
            drag.step,
        );
        if (next_value - drag.value).abs() > f64::EPSILON {
            drag.value = next_value;
            self.active_drag = Some(drag);
            if drag.kind.is_grade() {
                self.apply_grade_slider(drag.kind, next_value);
            }
            cx.notify();
        }
    }

    fn commit_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.active_drag.take() else {
            return;
        };
        if drag.kind.is_grade() {
            self.apply_grade_slider(drag.kind, drag.value);
            let next_grade = self.grade.get();
            self.update_config(|cfg| cfg.grade = next_grade);
            cx.notify();
            return;
        }
        let command = match drag.kind {
            SliderKind::Zoom => json!({"cmd": "zoom", "value": drag.value}),
            SliderKind::ExposureBias => json!({"cmd": "exposure_bias", "value": drag.value}),
            SliderKind::Focus => {
                json!({"cmd": "focus", "mode": "locked", "lensPosition": drag.value})
            }
            SliderKind::WbTemp => {
                let tint = number_field(&self.snapshot.state, "whiteBalanceTint")
                    .unwrap_or(WB_TINT_DEFAULT)
                    .clamp(WB_TINT_MIN, WB_TINT_MAX);
                white_balance_command(drag.value, tint)
            }
            SliderKind::WbTint => {
                let temp = number_field(&self.snapshot.state, "whiteBalanceTemperature")
                    .unwrap_or(WB_TEMP_DEFAULT)
                    .clamp(WB_TEMP_MIN, WB_TEMP_MAX);
                white_balance_command(temp, drag.value)
            }
            SliderKind::Brightness
            | SliderKind::Contrast
            | SliderKind::Saturation
            | SliderKind::Warmth
            | SliderKind::Gamma => return,
        };
        self.send_json(command);
        cx.notify();
    }

    fn slider_value(&self, kind: SliderKind, fallback: f64) -> f64 {
        match self.active_drag {
            Some(drag) if drag.kind == kind => drag.value,
            _ => fallback,
        }
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dot_color, status_word) = status_indicator(&self.snapshot);
        let preview_on = self.preview.is_enabled();
        let connected = self.snapshot.connected;
        let connecting = self.snapshot.connecting;
        let reconnecting = self.snapshot.reconnecting;
        let standby = self.snapshot.standby;
        let armed = self.snapshot.armed;
        let stream_enabled = connected && (!standby || armed);
        let streaming = connected && !standby;

        let connect_label = if connected {
            "Disconnect"
        } else if connecting || reconnecting {
            "Cancel"
        } else {
            "Connect"
        };
        let stream_label = if streaming { "Stop" } else { "Start" };

        div()
            .flex_none()
            .w_full()
            .bg(rgb(BG_APP))
            .border_b_1()
            .border_color(rgba(BORDER_CARD))
            .pl(px(16.))
            .pr(px(10.))
            .h(px(56.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .min_w_0()
                    .child(
                        img(self.logo.clone())
                            .flex_none()
                            .size(px(24.))
                            .rounded(px(6.))
                            .object_fit(ObjectFit::Cover),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .whitespace_nowrap()
                            .child("vaemCam"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(rgb(BG_CONTROL))
                            .border_1()
                            .border_color(rgba(BORDER_CONTROL))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(rgb(dot_color)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .whitespace_nowrap()
                                    .child(status_word),
                            ),
                    )
                    .when(!self.snapshot.output.is_empty(), |el| {
                        el.child(
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(rgb(BG_RAIL))
                                .border_1()
                                .border_color(rgba(BORDER_CARD))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .whitespace_nowrap()
                                .child(self.snapshot.output.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        pill_button("btn-preview-toggle", "Preview", preview_on, true).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.toggle_preview(cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id("btn-stream-toggle")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .border_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .when(stream_enabled && !streaming, |el| {
                                el.bg(rgb(PRIMARY_BG))
                                    .border_color(rgb(PRIMARY_BG))
                                    .text_color(rgb(PRIMARY_TEXT))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgb(PRIMARY_BG_HOVER))
                                            .border_color(rgb(PRIMARY_BG_HOVER))
                                    })
                            })
                            .when(stream_enabled && streaming, |el| {
                                el.bg(rgba(DANGER_BG))
                                    .border_color(rgba(DANGER_BORDER))
                                    .text_color(rgb(DANGER_TEXT))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(DANGER_BG_HOVER)))
                            })
                            .when(!stream_enabled, |el| {
                                el.bg(rgb(BG_CONTROL))
                                    .border_color(rgba(BORDER_CARD))
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_default()
                            })
                            .child(stream_label)
                            .when(stream_enabled, |el| {
                                el.on_click(cx.listener(|view, _, _, _| {
                                    view.toggle_stream();
                                }))
                            }),
                    )
                    .child(
                        div()
                            .id("btn-connect-toggle")
                            .px(px(11.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .border_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .bg(rgb(BG_CONTROL))
                            .border_color(rgba(BORDER_CONTROL))
                            .text_color(rgb(TEXT_PRIMARY))
                            .hover(|s| s.bg(rgb(BG_CONTROL_HOVER)))
                            .child(connect_label)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.toggle_connect(cx);
                            })),
                    )
                    .child(
                        div()
                            .ml(px(4.))
                            .w(px(1.))
                            .h(px(20.))
                            .bg(rgba(BORDER_CONTROL)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .child(caption_button(
                                "minimize",
                                WindowControlArea::Min,
                                "\u{e921}",
                            ))
                            .child(caption_button(
                                "maximize",
                                WindowControlArea::Max,
                                if window.is_maximized() {
                                    "\u{e923}"
                                } else {
                                    "\u{e922}"
                                },
                            ))
                            .child(caption_button(
                                "close",
                                WindowControlArea::Close,
                                "\u{e8bb}",
                            )),
                    ),
            )
    }

    fn render_setup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let el = card_surface().py(px(20.)).px(px(14.));
        let mut panel = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .text_xs()
            .text_color(rgb(TEXT_SECONDARY));
        if self.setup_task.is_some() {
            return el.child(panel.child("Checking FFmpeg and Apple USB service..."));
        }
        if let Some(check) = &self.setup {
            let ready = check.ffmpeg && check.devices == Some(1);
            panel = panel
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if ready { DOT_LIVE } else { TEXT_PRIMARY }))
                        .child(if ready {
                            "Ready to connect"
                        } else {
                            "Camera setup"
                        }),
                )
                .child(if check.ffmpeg {
                    "FFmpeg found"
                } else {
                    "Place a trusted ffmpeg.exe beside vaemcam.exe, then check again."
                })
                .child(check.usb_hint());
        } else {
            panel = panel.child("Setup check unavailable.");
        }
        el.child(panel.child(
            pill_button("check-setup", "Check again", false, true).on_click(cx.listener(
                |view, _, _, cx| {
                    if view.setup_task.is_none() {
                        view.setup_task = Some(SetupCheck::start());
                        cx.notify();
                    }
                },
            )),
        ))
    }

    fn render_preview_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if show_setup(&self.snapshot) {
            return self.render_setup(cx).into_any_element();
        }
        if !self.preview.is_enabled() {
            return card_surface()
                .py(px(12.))
                .px(px(14.))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("Preview paused"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("Virtual camera stream continues without preview overhead."),
                        ),
                )
                .child(
                    pill_button("btn-show-preview", "Show Preview", false, true).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.toggle_preview(cx);
                        }),
                    ),
                )
                .into_any_element();
        }

        let transform = self.transform.get();
        let active_preset = self.control.borrow().config.active_preset.clone();
        let tag = format_preview_tag(
            transform,
            self.grade.get(),
            self.denoise.get(),
            active_preset.as_deref(),
        );
        let (viewer_label, viewer_warn) = viewer_output_badge(transform);
        let output_badge = self.snapshot.output.clone();
        let placeholder = if !self.snapshot.connected {
            "Preview loading"
        } else if self.snapshot.standby {
            "Standby"
        } else {
            "Waiting for keyframe"
        };

        div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(300.))
            .rounded(px(10.))
            .bg(rgb(BG_STAGE))
            .border_1()
            .border_color(rgba(BORDER_CARD))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when_some(self.preview_image.clone(), |el, frame| {
                el.child(img(frame).size_full().object_fit(ObjectFit::Contain))
            })
            .when(self.preview_image.is_none(), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(placeholder),
                )
            })
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .left(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(rgba(OVERLAY_BG))
                    .border_1()
                    .border_color(if viewer_warn {
                        rgba(0xFBBF2466)
                    } else {
                        rgba(BORDER_CONTROL)
                    })
                    .child(
                        div()
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(if viewer_warn { DOT_AMBER } else { DOT_LIVE })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if viewer_warn {
                                DOT_AMBER
                            } else {
                                TEXT_SECONDARY
                            }))
                            .whitespace_nowrap()
                            .child(viewer_label),
                    ),
            )
            .when(!output_badge.is_empty(), |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(10.))
                        .left(px(10.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(rgba(OVERLAY_BG))
                        .border_1()
                        .border_color(rgba(BORDER_CONTROL))
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(output_badge),
                )
            })
            .when(!tag.is_empty(), |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(10.))
                        .right(px(10.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(rgba(OVERLAY_BG))
                        .border_1()
                        .border_color(rgba(BORDER_CONTROL))
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(tag),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_slider(
        &self,
        kind: SliderKind,
        label: &'static str,
        value_text: String,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let frac = slider_fraction(value, min, max);
        let bounds_cell = self.slider_bounds[kind.index()].clone();
        let active = self.active_drag.is_some_and(|d| d.kind == kind);
        let fill_color = if !enabled {
            rgb(SLIDER_DISABLED)
        } else if active {
            rgb(SLIDER_FILL_ACTIVE)
        } else {
            rgb(SLIDER_FILL)
        };

        let mut left_spacer = div().h_full();
        left_spacer.style().flex_grow = Some(frac);
        left_spacer.style().flex_basis = Some(px(0.).into());

        let mut right_spacer = div().h_full();
        right_spacer.style().flex_grow = Some(1.0 - frac);
        right_spacer.style().flex_basis = Some(px(0.).into());

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(if enabled {
                                rgb(TEXT_SECONDARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if enabled {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(value_text),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .when(enabled, |el| el.cursor_pointer())
                    .when(!enabled, |el| el.cursor_default())
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(BG_TRACK))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(fill_color)
                                    .w(relative(frac)),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(left_spacer)
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(if enabled {
                                        rgb(SLIDER_THUMB)
                                    } else {
                                        rgb(SLIDER_THUMB_DISABLED)
                                    }),
                            )
                            .child(right_spacer),
                    )
                    .when(enabled, |el| {
                        el.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                                view.begin_drag(kind, min, max, step, event, cx);
                            }),
                        )
                    }),
            )
    }

    fn render_camera_card(&self, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.snapshot.state;
        let lenses: Vec<String> = state
            .get("lenses")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let active_lens = string_field(state, "lens");

        let max_zoom = number_field(state, "maxZoom")
            .unwrap_or(10.0)
            .clamp(1.0, 10.0);
        let zoom_state = number_field(state, "zoom")
            .unwrap_or(1.0)
            .clamp(1.0, max_zoom);
        let zoom = self.slider_value(SliderKind::Zoom, zoom_state);
        let zoom_enabled = active && max_zoom > 1.0;

        let has_torch = bool_field(state, "hasFlashlight");
        let torch_on = bool_field(state, "flashlight");

        let manual_supported = bool_field(state, "supportsManualExposure");
        let exposure_manual = string_field(state, "exposureMode") == Some("manual");
        let min_bias = number_field(state, "minExposureBias")
            .unwrap_or(-2.0)
            .clamp(-20.0, 20.0);
        let max_bias = number_field(state, "maxExposureBias")
            .unwrap_or(2.0)
            .clamp(min_bias, 20.0);
        let bias_opt = number_field(state, "exposureBias");
        let bias_state = bias_opt.unwrap_or(0.0).clamp(min_bias, max_bias);
        let bias = self.slider_value(SliderKind::ExposureBias, bias_state);
        let bias_enabled = active && bias_opt.is_some();
        let bias_label = if bias_opt.is_some() {
            format!("EV {:+.1}", normalize_zero(bias))
        } else {
            "EV n/a".to_owned()
        };

        let focus_supported = state["focusMode"].is_string();
        let focus_locked = string_field(state, "focusMode") == Some("locked");
        let focus_state = number_field(state, "lensPosition")
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let focus_val = self.slider_value(SliderKind::Focus, focus_state);
        let focus_enabled = active && focus_locked;

        let wb_supported = bool_field(state, "supportsWhiteBalanceLock");
        let wb_locked = string_field(state, "whiteBalanceMode") == Some("locked");
        let wb_temp_state = number_field(state, "whiteBalanceTemperature")
            .unwrap_or(WB_TEMP_DEFAULT)
            .clamp(WB_TEMP_MIN, WB_TEMP_MAX);
        let wb_temp = self.slider_value(SliderKind::WbTemp, wb_temp_state);
        let wb_tint_state = number_field(state, "whiteBalanceTint")
            .unwrap_or(WB_TINT_DEFAULT)
            .clamp(WB_TINT_MIN, WB_TINT_MAX);
        let wb_tint = self.slider_value(SliderKind::WbTint, wb_tint_state);
        let wb_enabled = active && wb_supported;

        let mut lens_row = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.));
        if lenses.is_empty() {
            lens_row = lens_row.child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child("No lenses reported"),
            );
        } else {
            for (idx, lens) in lenses.into_iter().enumerate() {
                let selected = active_lens == Some(lens.as_str());
                let label = lens.clone();
                let id = SharedString::from(format!("lens-{idx}"));
                lens_row = lens_row.child(
                    pill_button(id, SharedString::from(lens), selected, active).when(
                        active,
                        |el| {
                            el.on_click(cx.listener(move |view, _, _, _| {
                                view.send_json(json!({"cmd": "selectLens", "label": label}));
                            }))
                        },
                    ),
                );
            }
        }

        div().w_full().flex().flex_col().gap(px(12.)).child(
            card_surface()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(lens_row)
                        .child(
                            pill_button(
                                "toggle-torch",
                                if torch_on { "Torch On" } else { "Torch Off" },
                                torch_on,
                                active && has_torch,
                            )
                            .when(active && has_torch, |el| {
                                el.on_click(cx.listener(|view, _, _, _| {
                                    let on = !bool_field(&view.snapshot.state, "flashlight");
                                    view.send_json(json!({"cmd": "flashlight", "on": on}));
                                }))
                            }),
                        ),
                )
                .child(self.render_slider(
                    SliderKind::Zoom,
                    "Zoom",
                    format!("{zoom:.1}x"),
                    zoom,
                    1.0,
                    max_zoom,
                    0.1,
                    zoom_enabled,
                    cx,
                ))
                .child(hairline_divider())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Exposure"),
                                )
                                .child(
                                    pill_button(
                                        "toggle-exposure-mode",
                                        if exposure_manual { "Manual" } else { "Auto" },
                                        exposure_manual,
                                        active && manual_supported,
                                    )
                                    .when(
                                        active && manual_supported,
                                        |el| {
                                            el.on_click(cx.listener(|view, _, _, _| {
                                                if let Some(cmd) =
                                                    manual_exposure_command(&view.snapshot.state)
                                                {
                                                    view.send_json(cmd);
                                                }
                                            }))
                                        },
                                    ),
                                ),
                        )
                        .child(self.render_slider(
                            SliderKind::ExposureBias,
                            "EV Bias",
                            bias_label,
                            bias,
                            min_bias,
                            max_bias,
                            0.1,
                            bias_enabled,
                            cx,
                        )),
                )
                .child(hairline_divider())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Focus"),
                                )
                                .child(
                                    pill_button(
                                        "toggle-focus-mode",
                                        if focus_locked { "Locked" } else { "Auto" },
                                        focus_locked,
                                        active && focus_supported,
                                    )
                                    .when(
                                        active && focus_supported,
                                        |el| {
                                            el.on_click(cx.listener(|view, _, _, _| {
                                                let locked =
                                                    string_field(&view.snapshot.state, "focusMode")
                                                        != Some("locked");
                                                let mode = if locked { "locked" } else { "auto" };
                                                view.send_json(
                                                    json!({"cmd": "focus", "mode": mode}),
                                                );
                                            }))
                                        },
                                    ),
                                ),
                        )
                        .child(self.render_slider(
                            SliderKind::Focus,
                            "Position",
                            format!("{focus_val:.2}"),
                            focus_val,
                            0.0,
                            1.0,
                            0.01,
                            focus_enabled,
                            cx,
                        )),
                )
                .child(hairline_divider())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("White Balance"),
                                )
                                .child(
                                    pill_button(
                                        "toggle-wb-mode",
                                        if wb_locked { "Locked" } else { "Auto" },
                                        wb_locked,
                                        wb_enabled,
                                    )
                                    .when(wb_enabled, |el| {
                                        el.on_click(cx.listener(|view, _, _, _| {
                                            let lock = string_field(
                                                &view.snapshot.state,
                                                "whiteBalanceMode",
                                            ) != Some("locked");
                                            view.send_json(json!({
                                                "cmd": "lock",
                                                "target": "whiteBalance",
                                                "on": lock
                                            }));
                                        }))
                                    }),
                                ),
                        )
                        .child(self.render_slider(
                            SliderKind::WbTemp,
                            "Temperature",
                            format!("{wb_temp:.0}K"),
                            wb_temp,
                            WB_TEMP_MIN,
                            WB_TEMP_MAX,
                            50.0,
                            wb_enabled,
                            cx,
                        ))
                        .child(self.render_slider(
                            SliderKind::WbTint,
                            "Tint",
                            format!("{:+.0}", normalize_zero(wb_tint)),
                            wb_tint,
                            WB_TINT_MIN,
                            WB_TINT_MAX,
                            1.0,
                            wb_enabled,
                            cx,
                        )),
                ),
        )
    }

    fn render_orientation_denoise_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.transform.get();
        let orientation_locked = self.is_orientation_locked();
        let orientation_enabled = !orientation_locked;
        let show_orientation_reset = orientation_enabled && !current.is_default_orientation();
        let denoise = self.denoise.get();
        let show_keyframe_note = self.quarter_turn_notice && self.is_active_stream();

        let mut rot_group = div()
            .flex()
            .flex_row()
            .items_center()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(rgb(BG_RAIL))
            .border_1()
            .border_color(rgba(BORDER_CARD));

        for rotation in ROTATIONS {
            let selected = current.rotation == rotation;
            let id = SharedString::from(format!("rot-{}", rotation.degrees()));
            rot_group = rot_group.child(
                div()
                    .id(id)
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .when(orientation_enabled && selected, |el| {
                        el.bg(rgb(BG_ACTIVE))
                            .border_color(rgba(BORDER_ACTIVE))
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                    })
                    .when(orientation_enabled && !selected, |el| {
                        el.border_color(rgba(0x00000000))
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    })
                    .when(!orientation_enabled && selected, |el| {
                        el.bg(rgb(BG_CONTROL))
                            .border_color(rgba(BORDER_CONTROL))
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_default()
                    })
                    .when(!orientation_enabled && !selected, |el| {
                        el.border_color(rgba(0x00000000))
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_default()
                    })
                    .child(rotation.label())
                    .when(orientation_enabled, |el| {
                        el.on_click(cx.listener(move |view, _, _, cx| {
                            let mut next = view.transform.get();
                            next.rotation = rotation;
                            view.apply_transform(next, cx);
                        }))
                    }),
            );
        }

        let mut denoise_group = div()
            .flex()
            .flex_row()
            .items_center()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(rgb(BG_RAIL))
            .border_1()
            .border_color(rgba(BORDER_CARD));

        for (idx, level) in DENOISE_LEVELS.iter().copied().enumerate() {
            let selected = denoise == level;
            let id = SharedString::from(format!("denoise-{idx}"));
            denoise_group = denoise_group.child(
                div()
                    .id(id)
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(rgb(BG_ACTIVE))
                            .border_color(rgba(BORDER_ACTIVE))
                            .text_color(rgb(TEXT_PRIMARY))
                    })
                    .when(!selected, |el| {
                        el.border_color(rgba(0x00000000))
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    })
                    .child(level.label())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_denoise(level, cx);
                    })),
            );
        }

        card_surface()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("Orientation"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .when(show_orientation_reset, |el| {
                                el.child(
                                    pill_button("btn-reset-orientation", "Reset", false, true)
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.reset_orientation(cx);
                                        })),
                                )
                            })
                            .child(
                                pill_button(
                                    "toggle-orientation-lock",
                                    if orientation_locked {
                                        "Locked"
                                    } else {
                                        "Unlocked"
                                    },
                                    orientation_locked,
                                    true,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.toggle_orientation_lock(cx);
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(rot_group)
                    .child(
                        pill_button(
                            "toggle-mirror",
                            "Mirror",
                            current.mirror_h,
                            orientation_enabled,
                        )
                        .when(orientation_enabled, |el| {
                            el.on_click(cx.listener(|view, _, _, cx| {
                                let mut next = view.transform.get();
                                next.mirror_h = !next.mirror_h;
                                view.apply_transform(next, cx);
                            }))
                        }),
                    )
                    .child(
                        pill_button(
                            "toggle-flip-v",
                            "Flip V",
                            current.flip_v,
                            orientation_enabled,
                        )
                        .when(orientation_enabled, |el| {
                            el.on_click(cx.listener(|view, _, _, cx| {
                                let mut next = view.transform.get();
                                next.flip_v = !next.flip_v;
                                view.apply_transform(next, cx);
                            }))
                        }),
                    ),
            )
            .when(show_keyframe_note, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("Applies at next keyframe"),
                )
            })
            .child({
                let (guidance, warn) = orientation_guidance(current);
                div()
                    .text_xs()
                    .text_color(rgb(if warn { DOT_AMBER } else { TEXT_MUTED }))
                    .child(guidance)
            })
            .child(hairline_divider())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Denoise"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Chroma-focused (next keyframe)."),
                            ),
                    )
                    .child(denoise_group),
            )
    }

    fn render_color_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let grade = self.grade.get();
        let denoise = self.denoise.get();
        let can_reset_color = !grade.is_neutral() || denoise != DenoiseLevel::Off;
        let (preset_names, active_preset): (Vec<String>, Option<String>) = {
            let ctrl = self.control.borrow();
            (
                ctrl.config.presets.iter().map(|p| p.name.clone()).collect(),
                ctrl.config.active_preset.clone(),
            )
        };
        let save_target = active_preset.as_deref().unwrap_or("Discord");
        let save_label = format!("Save to {save_target}");
        let saved_notice = self.preset_saved_notice.clone();

        let mut preset_bar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.));
        for (idx, name) in preset_names.into_iter().enumerate() {
            let selected = active_preset.as_deref() == Some(name.as_str());
            let click_name = name.clone();
            let id = SharedString::from(format!("preset-{idx}"));
            preset_bar = preset_bar.child(
                pill_button(id, SharedString::from(name), selected, true).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.apply_preset(&click_name, cx);
                    },
                )),
            );
        }

        let brightness = self.slider_value(
            SliderKind::Brightness,
            (grade.brightness as f64 * 100.0).round(),
        );
        let contrast = self.slider_value(
            SliderKind::Contrast,
            (grade.contrast as f64 * 100.0).round(),
        );
        let saturation = self.slider_value(
            SliderKind::Saturation,
            (grade.saturation as f64 * 100.0).round(),
        );
        let warmth = self.slider_value(SliderKind::Warmth, (grade.warmth as f64 * 100.0).round());
        let gamma = self.slider_value(
            SliderKind::Gamma,
            ((grade.gamma as f64 * 100.0).round() / 100.0).clamp(0.6, 1.6),
        );

        card_surface()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("Color & Light"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                pill_button("btn-save-preset", save_label, false, true).on_click(
                                    cx.listener(|view, _, _, cx| {
                                        view.save_active_preset(cx);
                                    }),
                                ),
                            )
                            .child(
                                pill_button(
                                    "btn-reset-color",
                                    "Reset Color",
                                    false,
                                    can_reset_color,
                                )
                                .when(can_reset_color, |el| {
                                    el.on_click(cx.listener(|view, _, _, cx| {
                                        view.reset_color(cx);
                                    }))
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(preset_bar)
                    .when_some(saved_notice, |el, msg| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(DOT_LIVE))
                                .whitespace_nowrap()
                                .child(msg),
                        )
                    }),
            )
            .child(self.render_slider(
                SliderKind::Brightness,
                "Brightness",
                format!("{:+.0}", normalize_zero(brightness)),
                brightness,
                -50.0,
                50.0,
                1.0,
                true,
                cx,
            ))
            .child(self.render_slider(
                SliderKind::Contrast,
                "Contrast",
                format!("{contrast:.0}%"),
                contrast,
                50.0,
                180.0,
                1.0,
                true,
                cx,
            ))
            .child(self.render_slider(
                SliderKind::Saturation,
                "Saturation",
                format!("{saturation:.0}%"),
                saturation,
                0.0,
                200.0,
                1.0,
                true,
                cx,
            ))
            .child(self.render_slider(
                SliderKind::Warmth,
                "Warmth",
                format!("{:+.0}", normalize_zero(warmth)),
                warmth,
                -50.0,
                50.0,
                1.0,
                true,
                cx,
            ))
            .child(self.render_slider(
                SliderKind::Gamma,
                "Gamma",
                format!("{gamma:.2}"),
                gamma,
                0.60,
                1.60,
                0.05,
                true,
                cx,
            ))
    }

    fn render_stream_format_card(&self, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.snapshot.state;
        let status_message = if self.snapshot.message.is_empty() {
            if self.snapshot.connected {
                "Phone connected"
            } else {
                "Disconnected"
            }
        } else {
            self.snapshot.message.as_str()
        };
        let stats_text = if self.snapshot.stats.is_empty() {
            "No active stream telemetry"
        } else {
            self.snapshot.stats.as_str()
        };

        let mut format_rows = div().flex().flex_col().gap(px(7.));
        for (row_idx, (caption, key, choices_key)) in FORMATS.iter().copied().enumerate() {
            let values: Vec<Value> = if key == "quality" && state[key].is_string() {
                vec![Value::from("balanced"), Value::from("maximum")]
            } else {
                state[choices_key].as_array().cloned().unwrap_or_default()
            };
            let row_enabled = active && values.len() > 1;
            let mut pills = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.));

            if values.is_empty() {
                pills = pills.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("Unavailable"),
                );
            } else {
                for (opt_idx, value) in values.into_iter().enumerate() {
                    let selected = value == state[key];
                    let label = format_choice_label(&value);
                    let id = SharedString::from(format!("fmt-{row_idx}-{opt_idx}"));
                    let cmd_name = if key == "quality" {
                        "set_quality"
                    } else {
                        "set_format"
                    };
                    pills = pills.child(
                        pill_button(id, SharedString::from(label), selected, row_enabled).when(
                            row_enabled,
                            |el| {
                                el.on_click(cx.listener(move |view, _, _, _| {
                                    view.send_json(json!({"cmd": cmd_name, (key): value}));
                                }))
                            },
                        ),
                    );
                }
            }

            format_rows = format_rows.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(64.))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(caption),
                    )
                    .child(pills),
            );
        }

        card_surface()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("Stream & Format"),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(rgb(BG_RAIL))
                            .border_1()
                            .border_color(rgba(BORDER_CARD))
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .whitespace_nowrap()
                            .child(if self.snapshot.output.is_empty() {
                                "Auto up to 4K60 NV12".to_owned()
                            } else {
                                format!("Output {}", self.snapshot.output)
                            }),
                    ),
            )
            .child(format_rows)
            .child(hairline_divider())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(status_message.to_owned()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(stats_text.to_owned()),
                    ),
            )
    }

    fn render_power_app_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let auto_reconnect = self.auto_reconnect.load(Ordering::Relaxed);
        let low_power = self.low_power.load(Ordering::Relaxed);
        let (start_in_tray, close_to_tray) = {
            let ctrl = self.control.borrow();
            (ctrl.config.start_in_tray, ctrl.config.close_to_tray)
        };

        let close_behavior_group = div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(rgb(BG_RAIL))
            .border_1()
            .border_color(rgba(BORDER_CARD))
            .child(
                div()
                    .id("close-behavior-tray")
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(close_to_tray, |el| {
                        el.bg(rgb(BG_ACTIVE))
                            .border_color(rgba(BORDER_ACTIVE))
                            .text_color(rgb(TEXT_PRIMARY))
                    })
                    .when(!close_to_tray, |el| {
                        el.border_color(rgba(0x00000000))
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    })
                    .child("Tray")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.set_close_to_tray(true, cx);
                    })),
            )
            .child(
                div()
                    .id("close-behavior-quit")
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(!close_to_tray, |el| {
                        el.bg(rgb(BG_ACTIVE))
                            .border_color(rgba(BORDER_ACTIVE))
                            .text_color(rgb(TEXT_PRIMARY))
                    })
                    .when(close_to_tray, |el| {
                        el.border_color(rgba(0x00000000))
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    })
                    .child("Quit")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.set_close_to_tray(false, cx);
                    })),
            );

        card_surface()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child("Power & Application"),
            )
            .child(
                div()
                    .id("toggle-low-power")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Low Power Mode"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Switches LensLink to 720p30 balanced and restores previous format when off."),
                            ),
                    )
                    .child(minimal_switch(low_power))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle_low_power(cx);
                    })),
            )
            .child(hairline_divider())
            .child(
                div()
                    .id("toggle-auto-reconnect")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Auto-reconnect"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Reconnect and resume automatically when the phone returns."),
                            ),
                    )
                    .child(minimal_switch(auto_reconnect))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle_auto_reconnect(cx);
                    })),
            )
            .child(hairline_divider())
            .child(
                div()
                    .id("toggle-start-in-tray")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Start in tray"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Launch hidden in the system tray until opened."),
                            ),
                    )
                    .child(minimal_switch(start_in_tray))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle_start_in_tray(cx);
                    })),
            )
            .child(hairline_divider())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("toggle-autostart")
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(14.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Start with Windows"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Launch vaemCam automatically when you sign in."),
                                    ),
                            )
                            .child(minimal_switch(self.autostart_enabled))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.toggle_autostart(cx);
                            })),
                    )
                    .when_some(self.autostart_error.clone(), |el, err| {
                        el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
                    }),
            )
            .child(hairline_divider())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("On close (X)"),
                    )
                    .child(close_behavior_group),
            )
    }
}

impl Render for StudioView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.is_controls_active();

        div()
            .id("vaemcam-root")
            .size_full()
            .bg(rgb(BG_APP))
            .text_color(rgb(TEXT_PRIMARY))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                view.update_drag(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, cx| {
                    view.commit_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, cx| {
                    view.commit_drag(cx);
                }),
            )
            .child(self.render_header(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(14.))
                    .px(px(16.))
                    .py(px(14.))
                    .child(
                        div()
                            .id("dashboard-left")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(self.render_preview_card(cx))
                            .child(self.render_stream_format_card(active, cx))
                            .child(self.render_power_app_card(cx)),
                    )
                    .child(
                        div()
                            .id("dashboard-right")
                            .w(px(420.))
                            .flex_none()
                            .h_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(self.render_color_card(cx))
                            .child(
                                section_toggle(
                                    "camera-section",
                                    "Camera Controls",
                                    self.camera_expanded,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.camera_expanded = !view.camera_expanded;
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.camera_expanded, |el| {
                                el.child(self.render_camera_card(active, cx))
                            })
                            .child(
                                section_toggle(
                                    "orientation-section",
                                    "Orientation & Denoise",
                                    self.orientation_expanded,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.orientation_expanded = !view.orientation_expanded;
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.orientation_expanded, |el| {
                                el.child(self.render_orientation_denoise_card(cx))
                            }),
                    ),
            )
    }
}

fn request_quit(control: &Rc<RefCell<AppControl>>, cx: &mut App) {
    let (commands, shutdown, window_to_close) = {
        let mut ctrl = control.borrow_mut();
        if ctrl.quitting {
            return;
        }
        ctrl.quitting = true;
        ctrl.preview.set_window_visible(false);
        let window_to_close = ctrl.active_window.take();
        let commands = ctrl.commands.clone();
        let shutdown = ctrl.shutdown.clone();
        ctrl.tray = None;
        (commands, shutdown, window_to_close)
    };
    shutdown.store(true, Ordering::Release);
    let _ = commands.try_send("quit".into());
    cx.defer(move |cx| {
        if let Some(handle) = window_to_close {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.quit();
    });
}

fn open_or_activate_window(control: &Rc<RefCell<AppControl>>, cx: &mut App) {
    let existing = {
        let ctrl = control.borrow();
        if ctrl.quitting {
            return;
        }
        ctrl.active_window
    };

    if let Some(handle) = existing {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            control.borrow().preview.set_window_visible(true);
            cx.activate(true);
            return;
        }
        control.borrow_mut().active_window = None;
    }

    let should_open = {
        let mut ctrl = control.borrow_mut();
        if ctrl.quitting || ctrl.window_opening {
            false
        } else {
            ctrl.window_opening = true;
            ctrl.preview.set_window_visible(true);
            true
        }
    };
    if !should_open {
        return;
    }

    let bounds = Bounds::centered(None, size(px(1140.), px(720.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(880.), px(580.))),
        titlebar: Some(TitlebarOptions {
            title: Some("vaemCam | LensLink USB".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };

    let view_control = control.clone();
    let task = cx.open_window(options, move |_, cx| {
        cx.new(|cx| StudioView::new(view_control, cx))
    });

    let finish_control = control.clone();
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let activate = {
                let mut ctrl = finish_control.borrow_mut();
                ctrl.window_opening = false;
                match result {
                    Ok(handle) if !ctrl.quitting => {
                        ctrl.active_window = Some(handle);
                        ctrl.preview.set_window_visible(true);
                        Some(handle)
                    }
                    _ => {
                        ctrl.active_window = None;
                        ctrl.preview.set_window_visible(false);
                        None
                    }
                }
            };
            if let Some(handle) = activate {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                cx.activate(true);
            }
        });
    })
    .detach();
}

/// Runs the tray-first GPUI desktop application until explicitly quit.
pub fn run(runtime: AppRuntime) -> io::Result<()> {
    let AppRuntime {
        commands,
        status,
        transform,
        grade,
        denoise,
        preview,
        auto_reconnect,
        low_power,
        shutdown,
        tray,
        tray_rx,
        initial_config,
        force_show,
    } = runtime;

    let initial_key = status
        .lock()
        .map(|guard| status_tray_key(&guard))
        .unwrap_or((false, false, false, false, false));
    let open_on_start = !initial_config.start_in_tray || force_show || tray.is_none();

    application().run(move |cx: &mut App| {
        // The tray owns the session even when the last dashboard closes.
        cx.set_quit_mode(QuitMode::Explicit);
        let control = Rc::new(RefCell::new(AppControl {
            commands,
            status,
            transform,
            grade,
            denoise,
            preview,
            auto_reconnect,
            low_power,
            shutdown,
            tray,
            config: initial_config,
            quitting: false,
            active_window: None,
            window_opening: false,
            last_tray_status_key: initial_key,
        }));

        let closed_control = control.clone();
        cx.on_window_closed(move |cx, closed_id| {
            let should_quit = {
                let mut ctrl = closed_control.borrow_mut();
                let was_active = ctrl
                    .active_window
                    .is_some_and(|handle| handle.window_id() == closed_id);
                if was_active || cx.windows().is_empty() {
                    ctrl.active_window = None;
                    ctrl.window_opening = false;
                    ctrl.preview.set_window_visible(false);
                }
                !ctrl.quitting
                    && (ctrl.tray.is_none() || !ctrl.config.close_to_tray)
                    && cx.windows().is_empty()
            };
            if should_quit {
                request_quit(&closed_control, cx);
            }
        })
        .detach();

        let poll_control = control.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;

                if poll_control.borrow().quitting {
                    break;
                }

                let mut actions = Vec::new();
                while let Ok(action) = tray_rx.try_recv() {
                    actions.push(action);
                }

                let mut quit_now = false;
                for action in actions {
                    match action {
                        TrayAction::OpenWindow => {
                            cx.update(|cx| open_or_activate_window(&poll_control, cx));
                        }
                        TrayAction::ToggleConnect => {
                            poll_control.borrow_mut().toggle_connect();
                        }
                        TrayAction::ToggleStream => {
                            poll_control.borrow().toggle_stream();
                        }
                        TrayAction::Quit => {
                            cx.update(|cx| request_quit(&poll_control, cx));
                            quit_now = true;
                            break;
                        }
                    }
                }

                if quit_now {
                    break;
                }

                poll_control.borrow_mut().sync_tray_status();
            }
        })
        .detach();

        if open_on_start {
            open_or_activate_window(&control, cx);
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_distinguishes_service_failure_from_device_count() {
        for (devices, hint) in [
            (None, "Apple Devices"),
            (Some(0), "trust"),
            (Some(1), "LensLink"),
            (Some(2), "only one"),
        ] {
            assert!(
                SetupCheck {
                    ffmpeg: true,
                    devices
                }
                .usb_hint()
                .contains(hint)
            );
        }
    }

    #[test]
    fn manual_exposure_clamps_bounds_and_toggles() {
        let auto_state = json!({
            "supportsManualExposure": true,
            "exposureMode": "auto",
            "iso": 3000.0,
            "minISO": 24.0,
            "maxISO": 2304.0,
            "shutterSeconds": 0.033333,
            "minShutterSeconds": 0.000046,
            "maxShutterSeconds": 0.016667
        });
        assert_eq!(
            manual_exposure_command(&auto_state),
            Some(json!({
                "cmd": "exposure",
                "mode": "manual",
                "iso": 2304.0,
                "shutterSeconds": 0.016667
            }))
        );

        let manual_state = json!({
            "supportsManualExposure": true,
            "exposureMode": "manual",
            "iso": 200.0,
            "shutterSeconds": 0.01
        });
        assert_eq!(
            manual_exposure_command(&manual_state),
            Some(json!({"cmd": "exposure", "mode": "auto"}))
        );

        let unsupported = json!({
            "supportsManualExposure": false,
            "exposureMode": "auto",
            "iso": 200.0,
            "shutterSeconds": 0.01
        });
        assert_eq!(manual_exposure_command(&unsupported), None);
    }

    #[test]
    fn white_balance_command_clamps_bounds() {
        assert_eq!(
            white_balance_command(5249.6, -12.4),
            json!({
                "cmd": "white_balance",
                "mode": "locked",
                "temperature": 5250.0,
                "tint": -12.0
            })
        );
        assert_eq!(
            white_balance_command(1200.0, -90.0),
            json!({
                "cmd": "white_balance",
                "mode": "locked",
                "temperature": 2500.0,
                "tint": -50.0
            })
        );
        assert_eq!(
            white_balance_command(12000.0, 95.0),
            json!({
                "cmd": "white_balance",
                "mode": "locked",
                "temperature": 8000.0,
                "tint": 50.0
            })
        );
        assert_eq!(
            white_balance_command(f64::NAN, -0.0),
            json!({
                "cmd": "white_balance",
                "mode": "locked",
                "temperature": 5000.0,
                "tint": 0.0
            })
        );
    }

    #[test]
    fn map_slider_value_clamps_and_snaps() {
        // Left clamp, right clamp, and midpoint on positive range.
        assert_eq!(map_slider_value(5.0, 20.0, 100.0, 1.0, 10.0, 0.1), 1.0);
        assert_eq!(map_slider_value(200.0, 20.0, 100.0, 1.0, 10.0, 0.1), 10.0);
        assert_eq!(map_slider_value(70.0, 20.0, 100.0, 1.0, 10.0, 0.1), 5.5);

        // Zero-width track guard returns min safely.
        assert_eq!(map_slider_value(50.0, 20.0, 0.0, 1.0, 10.0, 0.1), 1.0);
        assert_eq!(map_slider_value(50.0, 20.0, -5.0, -2.0, 2.0, 0.1), -2.0);

        // Negative EV bias range midpoint and step snapping.
        assert_eq!(map_slider_value(100.0, 0.0, 200.0, -2.0, 2.0, 0.1), 0.0);
        assert_eq!(map_slider_value(52.0, 0.0, 200.0, -2.0, 2.0, 0.1), -1.0);
        assert_eq!(map_slider_value(137.0, 0.0, 200.0, -2.0, 2.0, 0.1), 0.7);
    }

    #[test]
    fn viewer_output_indicators_reflect_mirror_and_flip() {
        let normal = VideoTransform {
            rotation: Rotation::Deg180,
            mirror_h: false,
            flip_v: false,
        };
        assert_eq!(
            viewer_output_badge(normal),
            ("Viewer output: un-mirrored", false)
        );
        assert!(!orientation_guidance(normal).1);

        let mirrored = VideoTransform {
            mirror_h: true,
            ..normal
        };
        assert_eq!(
            viewer_output_badge(mirrored),
            ("Viewer output: mirrored (backwards text)", true)
        );
        let (msg, warn) = orientation_guidance(mirrored);
        assert!(warn);
        assert!(msg.contains("backwards text"));

        let flipped = VideoTransform {
            flip_v: true,
            ..normal
        };
        assert_eq!(
            viewer_output_badge(flipped),
            ("Viewer output: flipped vertically", true)
        );
        assert!(orientation_guidance(flipped).1);

        let both = VideoTransform {
            mirror_h: true,
            flip_v: true,
            ..normal
        };
        assert_eq!(
            viewer_output_badge(both),
            ("Viewer output: mirrored + flipped V", true)
        );
        assert!(orientation_guidance(both).1);
    }

    #[test]
    fn preview_tag_prefers_active_preset_name_when_graded() {
        let graded = ImageGrade {
            gamma: 1.18,
            ..ImageGrade::default()
        };
        let transform = VideoTransform {
            rotation: Rotation::Deg180,
            mirror_h: true,
            flip_v: false,
        };
        assert_eq!(
            format_preview_tag(transform, graded, DenoiseLevel::Off, Some("Discord")),
            "180° | Mirror | Discord"
        );
        assert_eq!(
            format_preview_tag(transform, graded, DenoiseLevel::Low, None),
            "180° | Mirror | Graded | Denoised"
        );
        assert_eq!(
            format_preview_tag(
                transform,
                ImageGrade::default(),
                DenoiseLevel::Off,
                Some("Discord")
            ),
            "180° | Mirror"
        );
    }
}
