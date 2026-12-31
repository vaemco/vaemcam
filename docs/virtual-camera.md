# Windows virtual camera feasibility

## Result on the test environment

The read-only probe ran on Windows 11 x64 using the Windows 11 SDK (`10.0.22000.0` or newer). `mfsensorgroup.dll` exports `MFCreateVirtualCamera`.

An NVIDIA D3D11/NVDEC-capable GPU exposes these D3D11 decode profiles to the probe:

| Codec profile | NV12 | P010 |
| --- | --- | --- |
| H.264 VLD | Yes | No |
| HEVC Main | Yes | No |
| HEVC Main10 | No | Yes |
| VP9 Profile 0 | Yes | No |
| VP9 Profile 2, 10-bit | No | Yes |

The Microsoft Basic Render Driver could not create a D3D11 video device. It is not a hardware decoder. `MFTEnumEx` returned zero hardware video-decoder MFT registrations for H.264, HEVC, VP9, and AV1. That result does not contradict the GPU profile results: D3D11/DXVA decode capability can be used through a Media Foundation decoder pipeline without a separately enumerated vendor hardware MFT. The probe confirms advertised adapter profiles, not that a specific stream was decoded on the GPU. An end-to-end decode measurement remains necessary.

## API and implementation findings

Microsoft documents `MFCreateVirtualCamera` for Windows build 22000 and later. It creates an `IMFVirtualCamera` using a custom media source identified by its CLSID. It does not create the source implementation itself. The application must provide a COM media source and register its activation class so the Windows Camera Frame Server can load it. Microsoft's [Windows-Camera virtual camera sample](https://github.com/microsoft/Windows-Camera/tree/master/Samples/VirtualCamera) demonstrates the synthetic source, source registration and MSI packaging path. The sample targets Windows 11 and SDK 10.0.22000.0 or later.

The API offers session lifetime and system lifetime. Session cameras disappear when the object is shut down or disposed. System lifetime is documented to persist across sessions and reboots. Current-user access is available without the all-users administrative scope; all-users registration requires administrator permission. Registration is subject to the Windows camera privacy control. `MFCreateVirtualCamera` may wait for camera access consent, so an application should not call it on a UI thread that must remain responsive.

The API registers a software camera source, not a kernel camera driver. Its default device interface categories are `KSCATEGORY_VIDEO_CAMERA`, `KSCATEGORY_VIDEO`, and `KSCATEGORY_CAPTURE`. Microsoft appends “Windows Virtual Camera” to the friendly name. A legacy DirectShow-only component is therefore not the preferred baseline. Whether an optional DirectShow compatibility component is needed depends on testing the target legacy clients.

The official sample separates the COM media source from the installer/registration application. Inspection of `VirtualCameraRegistrar.cpp` shows it calls `MFCreateVirtualCamera` and then starts the returned object to register the instance. The sample MSI handles deploying the media-source binary and registering its COM activation class. The sample README calls out recovery of system-lifetime cameras by reopening the same configuration after reboot. It also documents a Frame Server associated-source mechanism for camera wrappers on build 22621 and later. vaemCam's generated-frame source does not need to wrap a physical source, so that wrapper path is not a prerequisite. The synthetic source implements Media Foundation source and stream behavior, including start/stop and sample requests, rather than relying on a kernel driver.

## Client compatibility status

`MFCreateVirtualCamera` and the source export are available on this PC. Client compatibility is not yet verified: the machine currently exposes no camera sources, and no virtual camera was registered as part of this investigation. Discord desktop and web, Firefox, Chrome, Edge, Teams, Windows Camera, Zoom, OBS, and legacy DirectShow applications must be checked against an installed test build before claiming support. Apps may enumerate different camera categories or hold a camera exclusively. The Microsoft sample notes that concurrent consumers depend on sharing behavior and the source implementation; simultaneous access should not be assumed.

The next integration validation should install a signed/packaged user-mode source through the project installer, register it with current-user scope, and check enumeration and frame delivery in each client. Test persistence, camera privacy denial, requested media types, frame pacing, exclusive and shared use, and removal. Do not register a camera from this probe.

## Hardware decoding interpretation

The native probe performs two distinct read-only checks:

1. `MFTEnumEx` queries registered Media Foundation hardware decoder MFTs by compressed input subtype.
2. D3D11 enumerates video decoder profiles per DXGI adapter and asks whether NV12 and P010 output formats are supported.

On the test system the second check reports the hardware decode profiles above. This establishes that the adapter advertises decode support for the listed profile/format pairs. It does not test profile limits such as resolution, bit depth beyond the named profile, throughput, driver stability, DXGI shared texture interop, or whether the eventual receive pipeline selects hardware acceleration. A decoder prototype should create a D3D11 device, use a D3D11-aware Media Foundation decoder, and verify actual output surfaces and GPU engine activity with representative H.264 and HEVC streams.

## Reproducible read-only probe

Run from the repository root in PowerShell:

```powershell
.\scripts\probe-mf.ps1
```

The script compiles `native/probe-mf.cpp` with `clang-cl.exe` and the newest installed x64 Windows SDK, runs it from a temporary directory, then removes that directory. It only initializes Media Foundation, enumerates decoder registrations, queries D3D11 adapter profiles, enumerates camera sources and checks for the `MFCreateVirtualCamera` DLL export. It does not call `MFCreateVirtualCamera`, change registry state, install software, or alter camera settings.

## References

- [MFCreateVirtualCamera](https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/nf-mfvirtualcamera-mfcreatevirtualcamera)
- [MFVirtualCameraAccess](https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/ne-mfvirtualcamera-mfvirtualcameraaccess)
- [MFVirtualCameraLifetime](https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/ne-mfvirtualcamera-mfvirtualcameralifetime)
- [MFTEnumEx](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mftenumex)
- [Supporting Direct3D 11 video decoding in Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)
- [Microsoft Windows-Camera sample repository](https://github.com/microsoft/Windows-Camera)
