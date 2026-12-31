# vaemCam virtual camera

Windows 11 x64, Windows 11 SDK (`10.0.22000.0` or newer), `clang-cl`, and the MSVC C++ build tools are used for development. Run commands from the repository root in 64-bit PowerShell. The camera advertises progressive BT.709 limited-range NV12 capture modes:

- 1920x1080 @ 60 fps (default) and 30 fps
- 3840x2160 @ 60 fps and 30 fps

## Build and test without registration

```powershell
./scripts/build-vcam.ps1
```

This builds the DLL and helper under target/release, then runs target/vcam/selftest.exe. The test compiles the same source with an isolated pipe name (`\\.\pipe\vaemcam-video-selftest-v2`), activates the class factory directly, and checks all four advertised formats, BT.709 metadata, minimal client media type matching, `TargetRequest` negotiation, fragmented header/payload reads, mismatched-size frame skipping, 60 fps high-resolution waitable timer pacing, format switching to 4K60, disconnect fallback, stop, shutdown, and unload. It does not exercise camera enumeration or Windows Camera Frame Server activation.

## Install

Review the code and build locally first. This prototype is unsigned. The COM class is machine-wide because the camera service must load its DLL from a protected directory. The camera itself persists across reboots for the user who runs the helper. [Microsoft documents these scopes and the camera privacy requirements](https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/nf-mfvirtualcamera-mfcreatevirtualcamera).

In an elevated 64-bit PowerShell window run the following command. It stops `FrameServer` if running, copies vaemcam-source.dll into Program Files\vaemCam, writes the InprocServer32 registration under HKLM\SOFTWARE\Classes\CLSID\{92f4d485-1942-4f24-b1f3-627c6e69c421}, and restarts `FrameServer`.

```powershell
./native/vcam/register.ps1 install
```

Return to a normal PowerShell window as the intended camera user. Allow camera access if prompted.

```powershell
./target/release/vaemcam-camera.exe install
./target/release/vaemcam-camera.exe test
./target/release/vaemcam-camera.exe test 3840 2160 60
./target/release/vaemcam-camera.exe test 1920 1080 30
```

Windows appends a virtual camera suffix to the device name. The test lists all advertised modes, opens vaemCam via a Media Foundation source reader at the requested resolution and frame rate (default `1920x1080 @ 60`), counts 60 samples, reports achieved FPS, and counts those with sampled luma above 20. A successful test with zero bright samples can indicate the black fallback or a dark image. Repeat with a moving, illuminated scene and check a camera client visually. The helper does not save images. Close camera clients before replacing the DLL.

## Remove

First run as the user who installed the camera.

```powershell
./target/release/vaemcam-camera.exe remove
```

Then run in elevated 64-bit PowerShell. If another account uses the same class, remove that account's camera instance first. If the DLL is still loaded, close clients and retry after restarting Windows.

```powershell
./native/vcam/register.ps1 remove
```

## Frame transport and limits

The source uses the duplex local byte pipe `\\.\pipe\vaemcam-video-v2` with anonymous impersonation level and overlapped I/O. The client sends 24-byte `VT02` target-format requests (`width`, `height`, `fpsNum`, `fpsDen`, `reserved`) whenever the stream connects or changes resolution/rate. The producer replies with 24-byte `VF02` headers (`width`, `height`, `fpsNum`, `fpsDen`, `payloadLen`) followed immediately by tightly packed NV12 bytes. A worker drains the pipe independently of sample requests, skips frames whose dimensions do not match the active target without losing sync, and retains the most recent complete frame. It substitutes limited-range black on disconnect or after 500 ms without a fresh frame. The camera does not start the receiver or access an iPhone directly.

The producer must restrict the pipe to authorized local clients including the camera service. A predictable pipe name alone does not authenticate the producer. Another local process could create the pipe first and substitute frames. Treat this as a single-user development setup. Do not rely on the image as proof of identity.

The source implements the [Frame Server custom media source interfaces](https://learn.microsoft.com/en-us/windows-hardware/drivers/stream/frame-server-custom-media-source) and uses system-memory samples. It offers no GPU surface negotiation, audio or hardware camera controls. Client compatibility and end-to-end latency require separate measurements.
