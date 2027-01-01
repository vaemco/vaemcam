# vaemCam

> **Pre-Alpha Notice:** vaemCam is currently in pre-alpha (`0.2.0-pre-alpha`). Windows binaries are unsigned, and installing the virtual camera requires one-time Administrator approval to register the Media Foundation COM source under `Program Files\vaemCam`.

A lightweight Windows 11 x64 receiver for the [LensLink iOS camera app](https://lenslink.cam/). Select **vaemCam (Windows Virtual Camera)** in OBS, Discord, Microsoft Teams, Zoom, browsers, and other webcam apps. No OBS plugin, desktop browser bridge, SIM card, Personal Hotspot, or cloud relay is required: `vaemCam` connects over Apple's local USB service (`127.0.0.1:27015`).

![vaemCam Studio Dashboard with all five grading sliders and expandable camera and orientation controls](docs/studio.png)

*The dashboard at its default 1140 × 720 size.*

![Changing grading presets and dragging Saturation in the vaemCam preview](docs/grading.gif)

*Live grading controls on a synthetic test feed.*

## Features

- **Single-page Studio Dashboard** built with Rust [GPUI 0.3.0](https://gpui.rs/) (`1140x720` default window, dark studio theme, flat geometric `vaemCam` icon).
- **True WYSIWYG viewer-output preview** converting BT.709 limited-range NV12 directly to BGRA up to `960px` on the longest edge using the exact frame buffer sent to Windows Camera Frame Server, with a live indicator showing whether remote viewers receive un-mirrored or mirrored/flipped video.
- **Multi-format BT.709 limited-range NV12 virtual camera** (`native/vcam`, protocol v2) advertising `1920x1080@60` (default), `1920x1080@30`, `3840x2160@60`, and `3840x2160@30`.
- **Hardware-accelerated decode** via FFmpeg NVIDIA CUVID (`hevc_cuvid` / `h264_cuvid`) with `transpose_cuda`, `scale_cuda` (Lanczos), conditional `pad_cuda`, and automatic fallback to Direct3D 11 video decoding (D3D11VA) on compatible Windows GPUs. D3D11VA uses CPU filters for rotation, resizing and padding. If neither hardware path produces a frame before exiting, vaemCam retries in software at the next keyframe.
- **Demand-driven pipeline**: stops FFmpeg after 1.5 s idle when neither a webcam client nor the in-app preview is active.
- **Camera controls, orientation, grading, and presets**: live lens, zoom, torch, exposure, focus, and white balance controls; rotation (`0°`, `90°`, `180°`, `270°`), mirror, flip, and orientation lock; optional chroma-focused `hqdn3d` denoise; real-time BT.709 limited-range NV12 LUT grading (brightness, contrast, saturation, warmth, gamma) with persistent look presets (`Natural`, `Discord`, `Bright Studio`) and `Save to <Preset>`.
- **Power & tray integration**: Low Power Mode (`720p30` balanced with previous format save/restore), auto-reconnect with backoff, tray-first startup (`--show` opens the window immediately), close-to-tray or quit behavior, optional per-user **Start with Windows**, and persistent settings in `%APPDATA%\vaemCam\settings.json`.

## Installation (Pre-Alpha Releases)

Download the latest release from [GitHub Releases](https://github.com/vaemco/vaemcam/releases):

- **Installer (recommended):** `vaemCam-<version>-windows-x64-setup.exe`
  Installs `vaemcam.exe`, `vaemcam-camera.exe`, and `vaemcam-source.dll` under `Program Files\vaemCam`, registers the COM virtual camera source (`HKLM`), registers the per-user virtual camera, and creates Start Menu shortcuts.
- **Portable archive:** `vaemCam-<version>-windows-x64-portable.zip`
  Contains the binaries, `register.ps1`, license files, and notices. Run `.\register.ps1 install` from an elevated 64-bit PowerShell window inside the extracted folder, then run `.\vaemcam-camera.exe install` from a normal PowerShell window.

Verify downloaded release artifacts against `SHA256SUMS.txt` on the release page.

### Runtime prerequisites

1. **Windows 11 x64** (build `22000` or later, required for `MFCreateVirtualCamera`).
2. **Apple Mobile Device Service**, installed via Apple Devices or iTunes for Windows. Connect one trusted, unlocked iPhone by USB at a time.
3. **LensLink iOS app** ([lenslink.cam](https://lenslink.cam/)) implementing [protocol v1](https://github.com/MyNamesEMurray/LensLink/blob/main/docs/PROTOCOL.md). Keep LensLink in the foreground with H.264 or HEVC and SDR enabled. Audio and screen broadcasts are rejected or discarded.
4. **FFmpeg (`ffmpeg.exe`)** (not bundled). Install FFmpeg on `PATH` (for example with `winget install Gyan.FFmpeg.Essentials`) or place a trusted `ffmpeg.exe` in the same folder as `vaemcam.exe`.

Open the dashboard before connecting. **Camera setup** checks for `ffmpeg.exe` and asks Apple Mobile Device Service how many USB devices are attached. Follow the prompts and choose **Check again** after making changes. Restart vaemCam if you changed `PATH`. The check does not start the camera or test codec support.

## Everyday use

1. Connect your unlocked iPhone over USB, trust the PC, and open LensLink (start the camera or enable remote start). Close any other app claiming the USB camera stream.
2. Launch **vaemCam** from the Start Menu (which passes `--show`) or run `vaemcam.exe`. Without `--show`, vaemCam starts quietly in the Windows taskbar tray when **Start in tray** is enabled.
3. Drag the dark header to move the dashboard. With **On close (X)** set to **Tray**, clicking **X** or pressing **Alt+F4** closes the dashboard and keeps the receiver running for webcam clients. Click the tray icon to reopen it. Choose **Quit** in the tray menu to exit, or set **On close (X)** to **Quit** to exit when closing the window.
4. Open **Camera Controls** or **Orientation & Denoise** to adjust those settings. All five **Color & Light** sliders are visible when the dashboard opens.
5. Right-click the tray icon to **Connect**, **Start camera**, **Stop camera**, **Open vaemCam**, or **Quit**. The tray badge shows green when live, amber when in standby/connecting/reconnecting, and a dimmed off icon when disconnected.
6. Select **vaemCam (Windows Virtual Camera)** in OBS, Discord, Teams, Zoom, or a browser.
7. Check the preview's **Viewer output** badge before enabling **Mirror**: apps like Teams and Discord horizontally mirror only your local self-preview, so turning on **Mirror** in vaemCam sends backwards text to viewers while making self-preview appear double-mirrored.

## USB-to-virtual-camera latency

End-to-end latency has yet to be measured. See the [latency measurement procedure](docs/status.md#latency-measurement) for a repeatable test through a Windows webcam client.

## Build and validate from source

Requirements:

- Windows 11 x64
- PowerShell 7.2+ (or Windows PowerShell 5.1 for basic builds)
- Stable Rust (`x86_64-pc-windows-msvc`) with `rustfmt` and `clippy`
- Visual Studio 2022 C++ Build Tools (`cl.exe`) or LLVM (`clang-cl.exe`), and Windows 11 SDK (`10.0.22000.0` or newer, providing `mfvirtualcamera.h`)
- Optional: [Inno Setup 6](https://jrsoftware.org/isinfo.php) to compile the Windows setup installer locally

```powershell
.\scripts\build.ps1
.\scripts\package-release.ps1 -Version 0.2.0-pre-alpha -SkipBuild
.\tests\usb.ps1
.\scripts\probe-usb-paths.ps1
```

`scripts\build.ps1` runs `cargo fmt --all --check`, `cargo clippy --workspace --locked --all-targets -- -D warnings`, `cargo test --workspace --locked`, release builds, and `scripts\build-vcam.ps1` (which compiles `vaemcam-camera.exe` with embedded icon and version resources, `vaemcam-source.dll`, and runs `selftest.exe` without registering the camera).

To verify the installed virtual camera readback:

```powershell
.\target\release\vaemcam-camera.exe test
```

See [native/vcam/README.md](native/vcam/README.md) for manual COM registration and removal instructions.

An optional hardware integration test opens a live camera for about 12 seconds. Close `vaemcam.exe`, arm LensLink, and run:

```powershell
cargo test --locked -p vaemcam live_usb -- --ignored --nocapture
```

Setting `VAEMCAM_TEST_ZOOM=1` additionally tests a temporary zoom step from `1.0x` to `1.1x` and back on supported lenses.

## Credits, upstream projects, drivers, and licenses

`vaemCam` itself is licensed under the [MIT License](LICENSE). It interacts with or builds on the following upstream projects, specifications, drivers, and tools:

| Component | Upstream / Repository | Role | License |
| --- | --- | --- | --- |
| **LensLink** | [lenslink.cam](https://lenslink.cam/), [MyNamesEMurray/LensLink](https://github.com/MyNamesEMurray/LensLink), [protocol v1](https://github.com/MyNamesEMurray/LensLink/blob/main/docs/PROTOCOL.md) | Companion iOS camera app and wire protocol (`vaemCam` is an independent clean-room Windows receiver implementing protocol v1; no upstream LensLink code is included) | GPL-3.0 (upstream app) |
| **Microsoft Windows-Camera** | [microsoft/Windows-Camera](https://github.com/microsoft/Windows-Camera) | API reference for `IMFVirtualCamera` and Frame Server custom media sources | MIT |
| **Microsoft windows-rs** | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) | Rust bindings for Win32 APIs (`windows-sys`, `windows`) | MIT OR Apache-2.0 |
| **Zed GPUI** | [gpui.rs](https://gpui.rs/), [zed-industries/zed](https://github.com/zed-industries/zed) | GPU-accelerated desktop UI framework (`gpui` 0.3.0) | Apache-2.0 |
| **FFmpeg** | [ffmpeg.org](https://ffmpeg.org/), [FFmpeg/FFmpeg](https://github.com/FFmpeg/FFmpeg) | External runtime H.264/HEVC decoder (not bundled; user-provided) | LGPL-2.1+ or GPL (depends on build) |
| **Apple Mobile Device Service / USBMux** | [Apple Support](https://support.apple.com/), [libimobiledevice/usbmuxd](https://github.com/libimobiledevice/usbmuxd) | Local USB multiplexing daemon required on Windows (Apple software, not bundled); protocol documented by libimobiledevice | Apple proprietary / GPL-2.0+ (usbmuxd docs/impl) |
| **Inno Setup** | [jrsoftware.org/isinfo.php](https://jrsoftware.org/isinfo.php) | Windows installer compiler used by CI release packaging | Inno Setup License |

Full Rust workspace dependency licenses are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). See also [SECURITY.md](SECURITY.md) and [docs/status.md](docs/status.md).
