# Development status

## Current pre-alpha snapshot (`0.2.0-pre-alpha`)

The project provides the Windows 11 x64 LensLink USB receiver (`vaemcam` v0.2.0), the native Media Foundation virtual camera source (`native/vcam`), and the separate Safari/HTTPS feasibility package (`vaemcam-diagnostics`). Live USB streaming from an iPhone running LensLink through `vaemCam (Windows Virtual Camera)` is functional.

| Component | Verified state | Remaining validation |
| --- | --- | --- |
| Receiver (`src/`) | Single-page Rust **GPUI 0.3.0** Studio Dashboard (`1140x720`, dark studio theme) with flat geometric logo (`assets/logo.png`, multi-size `assets/vaemcam.ico`), embedded version metadata, auto-reconnect/auto-resume (`1s -> 2s -> 3s` backoff), demand-driven FFmpeg spawning (stops after 1.5 s idle), WYSIWYG BT.709 limited-range NV12 preview (`<= 960px`, integer decimation for 1080p/4K -> `960x540`, live viewer-output mirror/flip indicator), rotation (`0°`/`90°`/`180°`/`270°`), mirror/flip, orientation lock, real-time NV12 LUT grading, persistent look presets (`Natural`, `Discord`, `Bright Studio`) with `Save to <Preset>`, optional chroma-focused `hqdn3d` denoise, Low Power Mode, tray integration, and persistent `%APPDATA%\vaemCam\settings.json`. | Interactive visual verification across all target webcam clients, quarter-turn rotation restart on live video, and physical cable unplug/replug recovery during streaming. |
| Virtual camera (`native/vcam`) | C++ Media Foundation custom source (`vaemcam-source.dll`) and management helper (`vaemcam-camera.exe` with embedded icon and version metadata) using duplex overlapped protocol v2 (`\\.\pipe\vaemcam-video-v2`, `VF02`/`VT02`). Advertises 4 BT.709 limited-range NV12 modes: `1920x1080@60` (default), `1920x1080@30`, `3840x2160@60`, and `3840x2160@30`. Standalone `selftest.exe` passes with `HRESULT 0x00000000` and 60 fps pacing check. | Code signing, verifying Frame Server exposure of all 4 advertised modes across Windows 11 clients (Discord, OBS, Teams, Zoom, Edge, Firefox, Windows Camera). |
| USB path | Read-only probe (`scripts/probe-usb-paths.ps1`) and `tests/usb.ps1` validate Apple Mobile Device Service enumeration and exclude the Valeria AV descriptor from IP adapter selection. | Verify recovery across physical cable unplug/replug during active streaming. |
| Diagnostics (`diagnostics/`, `web/`) | Separate Cargo package (`vaemcam-diagnostics`) with Rustls HTTPS host, pairing code/cookie auth, and embedded Safari diagnostic page. Unit tests and OpenSSL-backed loopback TLS test pass. Browser test passes using synthetic Chromium video at a 390 px viewport. | Optional only; not required for LensLink. |

## Architecture summary

- **GPUI 0.3.0 desktop shell** (`src/ui.rs`) with `unsafe_code = "deny"` in `Cargo.toml` (`unsafe` isolated strictly to `src/video_pipe.rs` and `src/tray.rs`).
- **NVDEC-first FFmpeg decode** (`src/decoder.rs`): `hevc_cuvid` / `h264_cuvid` with `transpose_cuda`, `scale_cuda` (Lanczos), conditional `pad_cuda`, `hwdownload,format=nv12`, pre-download `select` decimation when down-rating FPS, 64-packet input buffering, and automatic software fallback if hardware decode exits before producing frames.
- **1:1 WYSIWYG preview** (`src/transform.rs`, `src/session.rs`): applies `hqdn3d`, orientation, scaling/padding, and BT.709 limited-range LUT grading before sharing the identical NV12 buffer with both `PreviewHub` and `VideoPipe`. Uses `1920x1080` default landscape framing when idle so preview matches Frame Server pillarbox padding even before a client connects.
- **Duplex overlapped named pipe** (`src/video_pipe.rs`): `\\.\pipe\vaemcam-video-v2` with SDDL restricted to Local Service, SYSTEM, and owner, verified against the running `FrameServer` service PID.
- **Pre-alpha packaging**: Inno Setup 6 installer (`installer/vaemcam.iss`), portable ZIP packager (`scripts/package-release.ps1`), and GitHub Actions CI/release workflows (`.github/workflows/ci.yml`, `.github/workflows/release.yml`).

## Why LensLink over USBMux

Early feasibility testing investigated browser-only Safari capture over USB. On a stock iPhone running iOS 18 without cellular data or Personal Hotspot, Apple Mobile Device Service exposed USBMux, while `Apple Mobile Device Ethernet` bound to the Valeria AV descriptor and the NCM control interface failed to provide a usable IPv4 route.

Because no offline, local-only USB IPv4 tether was available for Safari, the active Windows client connects directly to the LensLink iOS app over Apple's local USBMux daemon (`127.0.0.1:27015`). The earlier Safari diagnostics and HTTPS host remain isolated in `vaemcam-diagnostics` and do not start with `vaemcam.exe`.

## Representative measurements

On a Windows 11 x64 test PC with an NVIDIA NVDEC-capable GPU and a USB-connected iPhone running LensLink:

- `1920x1080 60 fps HEVC` decoded smoothly via `hevc_cuvid` (single-digit NVDEC utilization, ~9 MB receiver working set in headless test mode).
- `4K60` HEVC decode benefited from Low Power Mode (`720p30` balanced), substantially lowering NVDEC usage.
- Minimizing the dashboard window to the tray drops the GPUI window and D3D11 swapchain, cutting memory usage while keeping streaming active.
- `vaemcam-camera.exe test` read 60 NV12 frames at ~60 fps with live non-black luma, and `selftest.exe` verified 60 fps waitable-timer pacing (`15` frames in `~250 ms`).

## Next validation

1. End-to-end visual side-by-side comparison across OBS, Discord, Microsoft Teams, Zoom, Edge, Firefox, and Windows Camera.
2. Investigate why Windows Camera Frame Server may advertise only the default `1920x1080 @ 60` mode in shared mode when querying `GetNativeMediaType`.
3. Measure sustained thermal behavior, glass-to-glass latency, and gaming-load stability.
4. Code signing for release binaries.
