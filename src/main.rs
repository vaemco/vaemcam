#![cfg_attr(not(test), windows_subsystem = "windows")]
mod config;
mod decoder;
mod mux;
mod session;
mod transform;
mod tray;
mod ui;
mod video_pipe;
mod wire;

use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default, Clone, PartialEq)]
pub struct Status {
    pub message: String,
    pub output: String,
    pub stats: String,
    pub state: Value,
    pub connected: bool,
    pub connecting: bool,
    pub reconnecting: bool,
    pub standby: bool,
    pub armed: bool,
}

pub type Shared = Arc<Mutex<Status>>;

fn notify_tray(tray: &Option<Arc<tray::TrayHandle>>) {
    if let Some(handle) = tray {
        handle.notify_status();
    }
}

fn main() -> std::io::Result<()> {
    let force_show = std::env::args().any(|arg| arg == "--show");
    let initial_config = config::load();
    let start_visible = !initial_config.start_in_tray || force_show;

    let (tx, rx) = mpsc::sync_channel(16);
    let status = Arc::new(Mutex::new(Status::default()));

    let transform = Arc::new(transform::TransformState::new());
    transform.set(initial_config.transform);
    let grade = Arc::new(transform::GradeState::new());
    grade.set(initial_config.grade);
    let denoise = Arc::new(transform::DenoiseState::new());
    denoise.set(initial_config.denoise);
    let preview = Arc::new(transform::PreviewHub::new());
    preview.set_low_power(initial_config.low_power);
    preview.set_window_visible(start_visible);

    let auto_reconnect = Arc::new(AtomicBool::new(initial_config.auto_reconnect));
    let low_power = Arc::new(AtomicBool::new(initial_config.low_power));
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_tx = tx.clone();

    let (tray_tx, tray_rx) = mpsc::sync_channel::<tray::TrayAction>(16);
    let tray = tray::TrayHandle::spawn(tray_tx, status.clone())
        .map(Arc::new)
        .ok();

    let shared = status.clone();
    let worker_transform = transform.clone();
    let worker_grade = grade.clone();
    let worker_denoise = denoise.clone();
    let worker_preview = preview.clone();
    let worker_auto_reconnect = auto_reconnect.clone();
    let worker_low_power = low_power.clone();
    let worker_shutdown = shutdown.clone();
    let worker_tray = tray.clone();

    let worker = std::thread::spawn(move || {
        loop {
            if worker_shutdown.load(Ordering::Acquire) {
                break;
            }
            let command = match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if command == "quit" {
                break;
            }
            if command != "connect" {
                continue;
            }
            let mut want_stream = false;
            let mut backoff = Duration::from_secs(1);
            let mut is_retry = false;
            'session: loop {
                if worker_shutdown.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(mut state) = shared.lock() {
                    state.connecting = true;
                    state.reconnecting = is_retry;
                    state.message = if is_retry {
                        "Waiting for iPhone / LensLink...".into()
                    } else {
                        "Connecting to LensLink over USB...".into()
                    };
                }
                notify_tray(&worker_tray);
                let outcome = session::run(
                    &rx,
                    &shared,
                    &worker_transform,
                    &worker_grade,
                    &worker_denoise,
                    &worker_preview,
                    &worker_low_power,
                    &worker_shutdown,
                    want_stream,
                );
                if outcome.user_disconnected {
                    if let Ok(mut state) = shared.lock() {
                        *state = Status {
                            message: "Disconnected".into(),
                            ..Status::default()
                        };
                    }
                    notify_tray(&worker_tray);
                    if worker_shutdown.load(Ordering::Acquire) {
                        return;
                    }
                    break;
                }
                if !worker_auto_reconnect.load(Ordering::Relaxed) {
                    let message = outcome
                        .error
                        .map_or_else(|| "Disconnected".into(), |e| e.to_string());
                    if let Ok(mut state) = shared.lock() {
                        *state = Status {
                            message,
                            ..Status::default()
                        };
                    }
                    notify_tray(&worker_tray);
                    break;
                }
                if outcome.was_streaming {
                    want_stream = true;
                    backoff = Duration::from_secs(1);
                }
                is_retry = true;
                if let Ok(mut state) = shared.lock() {
                    *state = Status {
                        connecting: true,
                        reconnecting: true,
                        connected: false,
                        message: "Waiting for iPhone / LensLink...".into(),
                        ..Status::default()
                    };
                }
                notify_tray(&worker_tray);
                let deadline = Instant::now() + backoff;
                loop {
                    if worker_shutdown.load(Ordering::Acquire) {
                        return;
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let slice = remaining.min(Duration::from_millis(100));
                    match rx.recv_timeout(slice) {
                        Ok(cmd) if cmd == "quit" => return,
                        Ok(cmd) if cmd == "disconnect" => {
                            if let Ok(mut state) = shared.lock() {
                                *state = Status {
                                    message: "Disconnected".into(),
                                    ..Status::default()
                                };
                            }
                            notify_tray(&worker_tray);
                            break 'session;
                        }
                        Ok(_) => {}
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                backoff = (backoff * 2).min(Duration::from_secs(3));
            }
        }
    });

    let runtime = ui::AppRuntime {
        commands: tx,
        status,
        transform,
        grade,
        denoise,
        preview,
        auto_reconnect,
        low_power,
        shutdown: shutdown.clone(),
        tray: tray.clone(),
        tray_rx,
        initial_config,
        force_show,
    };

    let result = ui::run(runtime);
    shutdown.store(true, Ordering::Release);
    let _ = shutdown_tx.try_send("quit".into());
    drop(shutdown_tx);
    if let Some(handle) = &tray {
        handle.close();
    }
    let _ = worker.join();
    result
}
