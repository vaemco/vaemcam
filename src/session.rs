use crate::decoder::{Decoder, DecoderSpec};
use crate::transform::{DenoiseState, GradeState, PreviewHub, TransformState};
use crate::video_pipe::{ClientTargetState, VideoFormat, VideoPipe};
use crate::wire::{self, Packet};
use crate::{Shared, mux};
use serde_json::Value;
use std::io;
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

fn value_as_fps_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite() && *f > 0.0 && f.fract() == 0.0)
            .map(|f| f as u64)
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedStreamSettings {
    pub resolution: Option<String>,
    pub fps: Option<u64>,
    pub quality: Option<String>,
}

impl SavedStreamSettings {
    pub fn from_state(state: &Value) -> Self {
        Self {
            resolution: state["resolution"].as_str().map(str::to_owned),
            fps: value_as_fps_u64(&state["fps"]),
            quality: state["quality"].as_str().map(str::to_owned),
        }
    }

    pub fn restore_commands(&self, current_state: &Value) -> Vec<Value> {
        let mut commands = Vec::new();
        let mut format = serde_json::Map::new();

        if let Some(res) = &self.resolution
            && current_state["resolution"].as_str() != Some(res.as_str())
        {
            format.insert("resolution".into(), Value::String(res.clone()));
        }
        if let Some(fps) = self.fps
            && value_as_fps_u64(&current_state["fps"]) != Some(fps)
        {
            format.insert("fps".into(), Value::from(fps));
        }
        if !format.is_empty() {
            format.insert("cmd".into(), Value::String("set_format".into()));
            commands.push(Value::Object(format));
        }

        if let Some(quality) = &self.quality
            && current_state["quality"].is_string()
            && current_state["quality"].as_str() != Some(quality.as_str())
        {
            commands.push(serde_json::json!({
                "cmd": "set_quality",
                "quality": quality,
            }));
        }
        commands
    }
}

pub fn low_power_commands(state: &Value) -> Vec<Value> {
    if !state.is_object() {
        return Vec::new();
    }
    let mut commands = Vec::new();
    let mut format = serde_json::Map::new();

    if let Some(resolutions) = state["resolutions"].as_array() {
        let target_res = if resolutions
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("720p")))
        {
            resolutions
                .iter()
                .filter_map(Value::as_str)
                .find(|s| s.eq_ignore_ascii_case("720p"))
        } else {
            resolutions.iter().find_map(Value::as_str)
        };
        if let Some(res) = target_res
            && state["resolution"].as_str() != Some(res)
        {
            format.insert("resolution".into(), Value::String(res.to_owned()));
        }
    }

    if let Some(rates) = state["frameRates"].as_array() {
        let target_fps = if rates.iter().any(|v| value_as_fps_u64(v) == Some(30)) {
            Some(30)
        } else {
            rates.iter().filter_map(value_as_fps_u64).min()
        };
        if let Some(fps) = target_fps
            && value_as_fps_u64(&state["fps"]) != Some(fps)
        {
            format.insert("fps".into(), Value::from(fps));
        }
    }

    if !format.is_empty() {
        format.insert("cmd".into(), Value::String("set_format".into()));
        commands.push(Value::Object(format));
    }

    if state["quality"].is_string() && state["quality"].as_str() != Some("balanced") {
        commands.push(serde_json::json!({
            "cmd": "set_quality",
            "quality": "balanced",
        }));
    }

    commands
}

pub struct SessionOutcome {
    pub user_disconnected: bool,
    pub was_streaming: bool,
    pub error: Option<io::Error>,
}

// Matches `supportedFormats[defaultFormatIndex]` in `native/vcam/camera.h` so idle
// preview uses the same landscape framing (and pillarbox padding) as Frame Server.
const DEFAULT_OUTPUT_WIDTH: u32 = 1920;
const DEFAULT_OUTPUT_HEIGHT: u32 = 1080;
const DEFAULT_OUTPUT_MAX_FPS: u32 = 60;

struct Stream {
    codec: String,
    src_w: u32,
    src_h: u32,
    src_fps: u32,
    format: String,
    decoder: Option<Decoder>,
    pipe: Option<VideoPipe>,
    shared_target: Arc<ClientTargetState>,
    idle_since: Option<Instant>,
    software: bool,
    frames: u64,
}

impl Stream {
    fn new(shared_target: Arc<ClientTargetState>, pipe: Option<VideoPipe>) -> Self {
        Self {
            codec: String::new(),
            src_w: 0,
            src_h: 0,
            src_fps: 30,
            format: String::new(),
            decoder: None,
            pipe,
            shared_target,
            idle_since: None,
            software: false,
            frames: 0,
        }
    }

    fn reclaim_pipe(&mut self) {
        if let Some(decoder) = self.decoder.take() {
            self.pipe = decoder.into_pipe();
        }
    }

    fn reset_stream(&mut self) {
        self.reclaim_pipe();
        self.codec.clear();
        self.src_w = 0;
        self.src_h = 0;
        self.src_fps = 30;
        self.format.clear();
        self.idle_since = None;
        self.software = false;
        self.frames = 0;
    }

    fn poll_idle_pipe(&mut self) {
        if self.decoder.is_none()
            && let Some(pipe) = self.pipe.as_mut()
        {
            let _ = pipe.poll_target();
        }
    }

    fn desired_output(&self) -> VideoFormat {
        if let Some(client_fmt) = self.shared_target.get() {
            return client_fmt;
        }
        VideoFormat {
            width: DEFAULT_OUTPUT_WIDTH,
            height: DEFAULT_OUTPUT_HEIGHT,
            fps_num: self.src_fps.clamp(1, DEFAULT_OUTPUT_MAX_FPS),
            fps_den: 1,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn packet(
        &mut self,
        packet: Packet,
        shared: &Shared,
        transform: &Arc<TransformState>,
        grade: &Arc<GradeState>,
        denoise: &Arc<DenoiseState>,
        preview: &Arc<PreviewHub>,
        was_streaming: &mut bool,
    ) -> io::Result<()> {
        match packet.kind {
            1 => {
                let hello = packet.json()?;
                if hello["app"] != "LensLink" || hello["protocol"] != 1 {
                    return Err(wire::invalid());
                }
                let standby = hello["standby"] == true;
                let armed = hello["armed"] != false;
                if standby {
                    self.reset_stream();
                    preview.clear();
                    *was_streaming = false;
                } else {
                    *was_streaming = true;
                }
                let mut status = shared.lock().expect("status");
                status.connecting = false;
                status.connected = true;
                status.standby = standby;
                status.armed = armed;
                if standby {
                    status.stats.clear();
                    status.output.clear();
                    status.state = Value::Null;
                    status.message = if armed {
                        "USB connected. Ready to start."
                    } else {
                        "Enable remote start in LensLink on the phone."
                    }
                    .into();
                } else {
                    status.message = "LensLink camera connected by USB".into();
                }
            }
            2 => {
                let config = packet.json()?;
                let codec = config["codec"].as_str().ok_or_else(wire::invalid)?;
                if !matches!(codec, "h264" | "hevc")
                    || !matches!(config["color"].as_str(), None | Some("sdr"))
                {
                    return Err(io::Error::other(
                        "Choose H.264 or HEVC with SDR in LensLink.",
                    ));
                }
                let (w, h) = (
                    config["width"].as_u64().unwrap_or(0),
                    config["height"].as_u64().unwrap_or(0),
                );
                if w < 2
                    || h < 2
                    || w > 4096
                    || h > 4096
                    || !w.is_multiple_of(2)
                    || !h.is_multiple_of(2)
                {
                    return Err(wire::invalid());
                }
                let fps = value_as_fps_u64(&config["fps"]).unwrap_or(30).clamp(1, 120) as u32;
                self.reclaim_pipe();
                self.codec = codec.into();
                self.src_w = w as u32;
                self.src_h = h as u32;
                self.src_fps = fps;
                self.format = format!("{w}x{h} {fps} fps {codec}");
                self.idle_since = None;
                self.software = false;
                self.frames = 0;
                *was_streaming = true;
                let mut status = shared.lock().expect("status");
                status.standby = false;
                status.stats = self.format.clone();
                status.message = "Waiting for video keyframe".into();
            }
            3 => {
                if self.codec.is_empty() {
                    return Ok(());
                }
                self.frames += 1;
                let consumer_active = self.shared_target.is_connected() || preview.is_active();
                if !consumer_active {
                    if self.decoder.is_some() {
                        let started = *self.idle_since.get_or_insert_with(Instant::now);
                        if started.elapsed() >= Duration::from_millis(1500) {
                            self.reclaim_pipe();
                            self.idle_since = None;
                        }
                    }
                    return Ok(());
                }
                self.idle_since = None;

                let want_transform = transform.get();
                let want_denoise = denoise.get();
                let want_output = self.desired_output();

                if let Some(decoder) = self.decoder.as_ref() {
                    let transform_changed = if decoder.hardware {
                        decoder.transform != want_transform
                    } else {
                        decoder.transform.is_quarter_turn() != want_transform.is_quarter_turn()
                    };
                    if decoder.out_format != want_output
                        || decoder.denoise != want_denoise
                        || transform_changed
                    {
                        self.reclaim_pipe();
                        shared.lock().expect("status").message =
                            "Applying video pipeline change at next keyframe...".into();
                    }
                }

                if self.decoder.is_none() {
                    if !packet.key {
                        return Ok(());
                    }
                    let pipe = match self.pipe.take() {
                        Some(p) => p,
                        None => VideoPipe::new(self.shared_target.clone()).map_err(|_| {
                            io::Error::other(
                                "Camera output unavailable. Close other vaemCam clients.",
                            )
                        })?,
                    };
                    let spec = DecoderSpec {
                        codec: self.codec.clone(),
                        hardware: !self.software,
                        src_w: self.src_w,
                        src_h: self.src_h,
                        src_fps: self.src_fps,
                        out_format: want_output,
                        transform: want_transform,
                        denoise: want_denoise,
                    };
                    match Decoder::spawn(
                        spec,
                        pipe,
                        transform.clone(),
                        grade.clone(),
                        preview.clone(),
                    ) {
                        Ok(decoder) => self.decoder = Some(decoder),
                        Err(boxed) => {
                            let (err, returned_pipe) = *boxed;
                            self.pipe = Some(returned_pipe);
                            return Err(err);
                        }
                    }
                }

                let decoder = self.decoder.as_mut().expect("active decoder");
                if decoder.stopped() || !decoder.feed(packet.data) {
                    let crashed = decoder.stopped();
                    let failed = crashed && decoder.counts.decoded.load(Ordering::Relaxed) == 0;
                    self.reclaim_pipe();
                    if failed && self.software {
                        return Err(io::Error::other(
                            "FFmpeg could not decode video. Check the codec and FFmpeg installation.",
                        ));
                    }
                    // Fall back to software only if the hardware decoder process actually died,
                    // never because of transient input backpressure during CUDA startup.
                    if crashed {
                        self.software |= failed;
                    }
                    shared.lock().expect("status").message =
                        "Decoder restarting at next keyframe".into();
                }
            }
            8 => shared.lock().expect("status").state = packet.json()?,
            _ => {} // Audio, diagnostic logs and peer requests are intentionally discarded.
        }
        Ok(())
    }

    fn report(&self, shared: &Shared) {
        let client_label = self.shared_target.get().map(|fmt| {
            format!(
                "{}x{} @ {} fps NV12",
                fmt.width,
                fmt.height,
                fmt.fps_rounded()
            )
        });
        if let Some(decoder) = &self.decoder {
            let count = decoder.counts.decoded.load(Ordering::Relaxed);
            let sent = decoder.counts.published.load(Ordering::Relaxed);
            let mode = if decoder.hardware { "NVDEC" } else { "CPU" };
            let scale = if decoder.one_to_one { "1:1" } else { "Lanczos" };
            let out_w = decoder.out_format.width;
            let out_h = decoder.out_format.height;
            let out_fps = decoder.out_format.fps_rounded().min(self.src_fps.max(1));
            let output_desc = format!("{out_w}x{out_h} @ {out_fps} fps NV12 ({scale})");
            let mut s = shared.lock().expect("status");
            s.output = output_desc.clone();
            s.stats = format!(
                "{} | {mode} | {} received, {count} decoded, {sent} sent",
                self.format, self.frames
            );
            if count != 0 {
                s.message = if s.state["paused"] == true {
                    "Paused on iPhone".into()
                } else {
                    format!("USB streaming. Output {output_desc}")
                };
            }
        } else if !self.codec.is_empty() {
            let mut s = shared.lock().expect("status");
            if let Some(label) = client_label {
                s.output = label;
            } else {
                s.output.clear();
            }
            s.stats = format!("{} | Idle | {} received", self.format, self.frames);
            s.message = if s.state["paused"] == true {
                "Paused on iPhone".into()
            } else {
                "USB ready (idle - open a webcam app or Preview)".into()
            };
        } else if let Some(label) = client_label {
            shared.lock().expect("status").output = label;
        } else {
            shared.lock().expect("status").output.clear();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    commands: &Receiver<String>,
    shared: &Shared,
    transform: &Arc<TransformState>,
    grade: &Arc<GradeState>,
    denoise: &Arc<DenoiseState>,
    preview: &Arc<PreviewHub>,
    low_power: &Arc<AtomicBool>,
    shutdown: &Arc<AtomicBool>,
    auto_start: bool,
) -> SessionOutcome {
    if shutdown.load(Ordering::Acquire) {
        preview.clear();
        return SessionOutcome {
            user_disconnected: true,
            was_streaming: false,
            error: None,
        };
    }
    let mut socket = match mux::connect().map_err(|e| match e.kind() {
        io::ErrorKind::ConnectionRefused => {
            io::Error::other("Apple Mobile Device Service unavailable.")
        }
        io::ErrorKind::NotFound | io::ErrorKind::AddrNotAvailable => e,
        _ => io::Error::other(
            "Open LensLink on the USB phone and close any other app using the USB camera stream (such as OBS).",
        ),
    }) {
        Ok(socket) => socket,
        Err(error) => {
            preview.clear();
            return SessionOutcome {
                user_disconnected: false,
                was_streaming: false,
                error: Some(error),
            };
        }
    };
    let setup = socket
        .set_nodelay(true)
        .and_then(|()| socket.set_read_timeout(Some(Duration::from_secs(8))))
        .and_then(|()| socket.try_clone());
    let mut input = match setup {
        Ok(input) => input,
        Err(error) => {
            preview.clear();
            return SessionOutcome {
                user_disconnected: false,
                was_streaming: false,
                error: Some(error),
            };
        }
    };
    let (tx, rx) = mpsc::sync_channel(2);
    let reader = std::thread::spawn(move || {
        loop {
            let packet = Packet::read(&mut input);
            let failed = packet.is_err();
            if tx.send(packet).is_err() || failed {
                break;
            }
        }
    });
    let mut started_here = false;
    let mut was_streaming = false;
    let result = process(
        &mut socket,
        commands,
        &rx,
        shared,
        transform,
        grade,
        denoise,
        preview,
        low_power,
        shutdown,
        auto_start,
        &mut started_here,
        &mut was_streaming,
    );
    // Release only camera sessions we started, even on a decoder error.
    if started_here {
        let _ = wire::control(&mut socket, r#"{"cmd":"stop_stream"}"#);
    }
    let _ = socket.shutdown(Shutdown::Both);
    drop(rx);
    let _ = reader.join();
    preview.clear();
    match result {
        Ok(true) => SessionOutcome {
            user_disconnected: true,
            was_streaming: false,
            error: None,
        },
        Ok(false) => SessionOutcome {
            user_disconnected: false,
            was_streaming,
            error: None,
        },
        Err(error) => SessionOutcome {
            user_disconnected: false,
            was_streaming,
            error: Some(error),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn process(
    socket: &mut TcpStream,
    commands: &Receiver<String>,
    packets: &Receiver<io::Result<Packet>>,
    shared: &Shared,
    transform: &Arc<TransformState>,
    grade: &Arc<GradeState>,
    denoise: &Arc<DenoiseState>,
    preview: &Arc<PreviewHub>,
    low_power: &Arc<AtomicBool>,
    shutdown: &Arc<AtomicBool>,
    auto_start: bool,
    started_here: &mut bool,
    was_streaming: &mut bool,
) -> io::Result<bool> {
    let shared_target = Arc::new(ClientTargetState::new());
    let initial_pipe = VideoPipe::new(shared_target.clone()).ok();
    let mut stream = Stream::new(shared_target, initial_pipe);
    let mut report_at = Instant::now();
    let mut hello = false;
    let mut auto_started = false;
    let mut low_power_applied = false;
    let mut saved_before_low_power: Option<SavedStreamSettings> = None;

    loop {
        if shutdown.load(Ordering::Acquire) {
            return Ok(true);
        }
        stream.poll_idle_pipe();

        match commands.try_recv() {
            Ok(cmd) if cmd != "disconnect" && cmd != "quit" => {
                let Ok(control) = serde_json::from_str::<Value>(&cmd) else {
                    continue;
                };
                let (standby, armed) = {
                    let status = shared.lock().expect("status");
                    (status.standby, status.armed)
                };
                if !hello {
                    continue;
                }
                match control["cmd"].as_str() {
                    Some("start_stream") if standby && armed => {
                        *started_here = true;
                        *was_streaming = true;
                    }
                    Some("start_stream") | None => continue,
                    _ if standby => continue,
                    Some("stop_stream") => {
                        *started_here = false;
                        *was_streaming = false;
                    }
                    _ => {}
                }
                wire::control(socket, &cmd)?;
            }
            Ok(_) | Err(TryRecvError::Disconnected) => {
                return Ok(true);
            }
            Err(TryRecvError::Empty) => {}
        }

        if !low_power.load(Ordering::Relaxed) {
            if low_power_applied {
                low_power_applied = false;
                if let Some(saved) = saved_before_low_power.take() {
                    let state = {
                        let status = shared.lock().expect("status");
                        if status.standby {
                            None
                        } else {
                            Some(status.state.clone())
                        }
                    };
                    if let Some(state) = state
                        && state.is_object()
                    {
                        for cmd in saved.restore_commands(&state) {
                            wire::control(socket, &cmd.to_string())?;
                        }
                    }
                }
            }
        } else if !low_power_applied && hello {
            let state = {
                let status = shared.lock().expect("status");
                if status.standby {
                    None
                } else {
                    Some(status.state.clone())
                }
            };
            if let Some(state) = state
                && state.is_object()
            {
                saved_before_low_power = Some(SavedStreamSettings::from_state(&state));
                for cmd in low_power_commands(&state) {
                    wire::control(socket, &cmd.to_string())?;
                }
                low_power_applied = true;
            }
        }

        match packets.recv_timeout(Duration::from_millis(80)) {
            Ok(result) => {
                let packet = result.map_err(|_| {
                    io::Error::other("USB stream ended. Reopen LensLink and reconnect.")
                })?;
                if !hello && packet.kind != 1 {
                    return Err(wire::invalid());
                }
                let kind = packet.kind;
                stream.packet(
                    packet,
                    shared,
                    transform,
                    grade,
                    denoise,
                    preview,
                    was_streaming,
                )?;
                hello = true;
                if kind == 1 {
                    let (standby, armed) = {
                        let status = shared.lock().expect("status");
                        (status.standby, status.armed)
                    };
                    if standby {
                        *started_here = false;
                        low_power_applied = false;
                        saved_before_low_power = None;
                        if auto_start && !auto_started && armed {
                            auto_started = true;
                            *was_streaming = true;
                            wire::control(socket, r#"{"cmd":"start_stream"}"#)?;
                            *started_here = true;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("USB disconnected"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= report_at {
            stream.report(shared);
            report_at = Instant::now() + Duration::from_millis(1000);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Status;
    use std::sync::{Arc, Mutex};

    #[test]
    fn standby_and_screen_rejection() {
        let shared = Arc::new(Mutex::new(Status {
            connecting: true,
            ..Status::default()
        }));
        let transform = Arc::new(TransformState::new());
        let grade = Arc::new(GradeState::new());
        let denoise = Arc::new(DenoiseState::new());
        let preview = Arc::new(PreviewHub::new());
        preview.set_enabled(true);
        preview.publish_nv12(&vec![128; 16 * 16 * 3 / 2], 16, 16);
        assert!(preview.has_frame());
        let mut stream = Stream::new(Arc::new(ClientTargetState::new()), None);
        let mut was_streaming = false;
        let hello = |kind: &str| Packet {
            kind: 1,
            key: false,
            data: serde_json::to_vec(&serde_json::json!({"app":"LensLink","protocol":1,
                "kind":kind,"standby":true,"armed":false}))
            .unwrap(),
        };
        assert!(
            stream
                .packet(
                    hello("screen"),
                    &shared,
                    &transform,
                    &grade,
                    &denoise,
                    &preview,
                    &mut was_streaming
                )
                .is_err()
        );
        stream
            .packet(
                hello("camera"),
                &shared,
                &transform,
                &grade,
                &denoise,
                &preview,
                &mut was_streaming,
            )
            .unwrap();
        assert!(!preview.has_frame());
        assert!(!was_streaming);
        let s = shared.lock().unwrap();
        assert!(s.connected && !s.connecting && s.standby && !s.armed && s.state.is_null());
    }

    #[test]
    fn rejects_hdr_and_waits_for_a_keyframe() {
        let shared = Arc::new(Mutex::new(Status::default()));
        let transform = Arc::new(TransformState::new());
        let grade = Arc::new(GradeState::new());
        let denoise = Arc::new(DenoiseState::new());
        let preview = Arc::new(PreviewHub::new());
        let mut stream = Stream::new(Arc::new(ClientTargetState::new()), None);
        let mut was_streaming = false;
        let config = |color: &str| Packet {
            kind: 2,
            key: false,
            data: serde_json::to_vec(&serde_json::json!({"codec":"hevc","width":1920,
                "height":1080,"fps":60,"color":color}))
            .unwrap(),
        };
        assert!(
            stream
                .packet(
                    config("hlg"),
                    &shared,
                    &transform,
                    &grade,
                    &denoise,
                    &preview,
                    &mut was_streaming
                )
                .is_err()
        );
        stream
            .packet(
                config("sdr"),
                &shared,
                &transform,
                &grade,
                &denoise,
                &preview,
                &mut was_streaming,
            )
            .unwrap();
        assert!(was_streaming);
        stream
            .packet(
                Packet {
                    kind: 3,
                    key: false,
                    data: vec![0; 20],
                },
                &shared,
                &transform,
                &grade,
                &denoise,
                &preview,
                &mut was_streaming,
            )
            .unwrap();
        assert!(stream.decoder.is_none());
    }

    #[test]
    fn low_power_commands_selects_and_restores_format() {
        assert!(low_power_commands(&Value::Null).is_empty());
        assert!(low_power_commands(&serde_json::json!([])).is_empty());

        let state = serde_json::json!({
            "resolutions": ["4K", "1080p", "720p"],
            "resolution": "4K",
            "frameRates": [30, 60],
            "fps": 60,
            "quality": "maximum",
        });
        let saved = SavedStreamSettings::from_state(&state);
        assert_eq!(
            low_power_commands(&state),
            vec![
                serde_json::json!({
                    "cmd": "set_format",
                    "resolution": "720p",
                    "fps": 30,
                }),
                serde_json::json!({
                    "cmd": "set_quality",
                    "quality": "balanced",
                }),
            ]
        );

        let after_low_power = serde_json::json!({
            "resolutions": ["4K", "1080p", "720p"],
            "resolution": "720p",
            "frameRates": [30, 60],
            "fps": 30,
            "quality": "balanced",
        });
        assert!(low_power_commands(&after_low_power).is_empty());
        assert_eq!(
            saved.restore_commands(&after_low_power),
            vec![
                serde_json::json!({
                    "cmd": "set_format",
                    "resolution": "4K",
                    "fps": 60,
                }),
                serde_json::json!({
                    "cmd": "set_quality",
                    "quality": "maximum",
                }),
            ]
        );

        let fallback = serde_json::json!({
            "resolutions": ["1080p", "4K"],
            "resolution": "4K",
            "frameRates": [60, 24],
            "fps": 60,
        });
        assert_eq!(
            low_power_commands(&fallback),
            vec![serde_json::json!({
                "cmd": "set_format",
                "resolution": "1080p",
                "fps": 24,
            })]
        );
    }

    #[test]
    fn desired_output_matches_default_vcam_framing_when_idle() {
        let target = Arc::new(ClientTargetState::new());
        let mut stream = Stream::new(target.clone(), None);
        stream.src_w = 1080;
        stream.src_h = 1920;
        stream.src_fps = 30;
        assert_eq!(
            stream.desired_output(),
            VideoFormat {
                width: 1920,
                height: 1080,
                fps_num: 30,
                fps_den: 1,
            }
        );

        stream.src_w = 3840;
        stream.src_h = 2160;
        stream.src_fps = 120;
        assert_eq!(
            stream.desired_output(),
            VideoFormat {
                width: 1920,
                height: 1080,
                fps_num: 60,
                fps_den: 1,
            }
        );

        let negotiated = VideoFormat {
            width: 3840,
            height: 2160,
            fps_num: 30,
            fps_den: 1,
        };
        target.set(Some(negotiated));
        assert_eq!(stream.desired_output(), negotiated);
    }

    #[test]
    #[ignore = "requires one trusted USB iPhone with LensLink armed"]
    fn live_usb() {
        assert_eq!(mux::count().unwrap(), 1);
        let shared = Arc::new(Mutex::new(Status::default()));
        let copy = shared.clone();
        let transform = Arc::new(TransformState::new());
        let grade = Arc::new(GradeState::new());
        let denoise = Arc::new(DenoiseState::new());
        let preview = Arc::new(PreviewHub::new());
        preview.set_enabled(true);
        let low_power = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(4);
        let handle = std::thread::spawn(move || {
            run(
                &rx, &copy, &transform, &grade, &denoise, &preview, &low_power, &shutdown, false,
            )
        });
        let mut start_sent = false;
        let mut zoom = None;
        let mut changed = false;
        let mut restored = false;
        for i in 0..60 {
            std::thread::sleep(Duration::from_millis(200));
            if handle.is_finished() {
                break;
            }
            let s = shared.lock().unwrap();
            if !start_sent && s.connected && s.standby && s.armed {
                tx.send(r#"{"cmd":"start_stream"}"#.into()).unwrap();
                start_sent = true;
            }
            // Optional control round-trip. Never touch focus, flash or exposure.
            if std::env::var_os("VAEMCAM_TEST_ZOOM").is_some() && start_sent {
                let current = s.state["zoom"].as_f64();
                if i == 15
                    && current == Some(1.0)
                    && s.state["maxZoom"].as_f64().unwrap_or(1.0) >= 1.1
                {
                    zoom = current;
                    tx.send(r#"{"cmd":"zoom","value":1.1}"#.into()).unwrap();
                }
                if let Some(original) = zoom {
                    changed |= current.is_some_and(|x| (x - 1.1).abs() < 0.01);
                    if i == 25 {
                        tx.send(serde_json::json!({"cmd":"zoom","value":original}).to_string())
                            .unwrap();
                    }
                    restored |= i > 25 && current == Some(original);
                }
            }
        }
        let _ = tx.send("disconnect".into());
        let outcome = handle.join().unwrap();
        assert!(outcome.user_disconnected);
        assert!(outcome.error.is_none());
        let s = shared.lock().unwrap();
        println!("{} | {} | {}", s.message, s.output, s.stats);
        if std::env::var_os("VAEMCAM_TEST_ZOOM").is_some() {
            println!("Zoom state change observed: {changed}, restored: {restored}");
            assert!(changed && restored);
        }
        assert!(s.stats.contains("decoded") && !s.stats.contains(", 0 decoded"));
    }
}
