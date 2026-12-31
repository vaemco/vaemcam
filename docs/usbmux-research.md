# USBMux, Web Inspector, and iPhone video capture research

## Scope

This note evaluates three distinct USB paths for a Windows host and a stock iPhone on iOS 18+: usbmuxd service forwarding, Safari Web Inspector, and QuickTime-style screen mirroring. The goal is to determine whether any path exposes Safari camera frames to this project without installing an iOS app. For Windows USB descriptor diagnostics see [USB diagnostics](usb-networking.md).

## Findings

| Path | What it provides | Direction and constraints | Relevance to vaemCam |
| --- | --- | --- | --- |
| usbmuxd and iproxy | TCP connections to services listening on the iPhone | `iproxy` binds a host-local TCP port and forwards it to a selected device port. It is not a general reverse listener that makes a Windows-hosted server reachable from Safari on the phone. | Does not transport Safari camera frames or replace USB Personal Hotspot networking. A purpose-built iOS service would be needed to send camera frames through it. |
| Safari Web Inspector | Remote inspection and debugging of Safari web content | Apple's documented workflow connects the iPhone to Safari on macOS. It exposes developer inspection, not a media capture interface. | Not a Windows video receiver and not a way to extract camera tracks from a Safari page. |
| QuickTime-style USB mirroring | The iOS device's screen and audio as a USB AV stream | Community implementations use a special device configuration and a reverse engineered protocol. Windows projects report capture support, but their setup may replace or conflict with Apple's USB driver. | Could capture the displayed Safari preview as screen video, but is a separate screen-mirroring capture path, not direct access to the page's camera stream. It needs target-specific validation and has driver/product integration costs. |

## usbmuxd and iproxy directionality

The upstream usbmuxd project describes itself as a daemon that multiplexes USB connections to iOS device services. It explicitly distinguishes this from tethering, which uses a dedicated USB interface as a virtual network device. Its description of `iproxy` is explicit: the syntax is `LOCAL_PORT:DEVICE_PORT`, and the tool binds a local TCP port and forwards it to a port on the usbmux device. The default local bind address is loopback. This is host-initiated access to a service that is already listening on the device.

That direction does not make an arbitrary Windows TCP listener available to a Safari page on iOS. The device would need an active client/service arrangement supported by iOS, or the host and phone would need an actual IP network path such as USB tethering or LAN. No standard browser API turns the USBMux service channel into a reverse network interface. `iproxy` therefore cannot be treated as a mechanism for forwarding `getUserMedia()` frames from an unmodified Safari instance to a Windows receiver.

The distinction matters because a successful pairing record or successful service tunnel only proves that a particular device service can be reached over USB. It does not show that the phone has an IP route to the PC, or that Safari camera data is available through that service. Keep USB tethering diagnostics separate from usbmuxd service diagnostics.

## Safari Web Inspector

Apple's current Web Inspector documentation describes inspection of web content on iOS/iPadOS from Safari developer tools and calls out a Mac connection for wired inspection. Web Inspector can inspect resources, JavaScript, rendering and network activity. It is a debugging surface, not a supported API for exporting a page's live camera track to a Windows application.

The Apple-documented path is Mac-centric. Although open source implementations of portions of Apple's device protocols exist for Windows, that does not make Apple's Safari developer tooling available on Windows or add a camera-stream export feature. Even on a Mac, Web Inspector visibility of a page does not itself supply its `MediaStream` to another host process.

## QuickTime-style USB AV mirroring

Daniel Paulus's `quicktime_video_hack` technical note explains that the ordinary iOS USB configuration exposes USBMux endpoints, while AV mirroring uses an additional configuration and a distinct AV protocol. The author labels this work reverse engineered and notes that its assumptions may be inaccurate. The project includes a Go reference implementation and protocol fixtures. This is not a public Apple API contract.

The Windows port `chotgpt/quicktime_video_hack_windows` reports real-time iOS screen video and audio capture with C++ callbacks and a Qt preview. Its documented setup asks for an unlocked, trusted device, installs either a libusb driver or filter layer, and warns that the libusb driver conflicts with Apple's official driver. It also includes a modified usbmuxd build to enter the capture mode. These project claims establish that a community implementation exists; they do not establish compatibility with any given Windows installation, driver stack, iPhone model, or iOS build.

This path captures the device display. If Safari is foregrounded and showing a camera preview, its pixels may appear in the screen capture, but that is not direct access to the browser's camera frames. Screen capture can include UI and display transformations, and screen lock/background behavior remains governed by iOS. It should not be represented as a native camera source without measuring its frame format, timing, resolution, latency, and lifecycle on the target.

## Windows and stock-device conclusion

There is no Apple-documented Windows API in these sources that exposes a stock iPhone's Safari `MediaStream` as a camera feed over USB. The known supported choices remain: use a real IP route (USB tethering if the iPhone and Windows adapter expose it, otherwise LAN), or add an iOS app that explicitly captures and sends camera frames. The QuickTime-style reverse engineered mirroring path is a research candidate for capturing the screen, but driver conflicts make it unsuitable as a default.

No device or driver was changed as part of this research. Treat any exploration of the Windows mirroring project as an isolated compatibility evaluation because its documented libusb driver may conflict with Apple's driver. Do not infer success from the existence of source code or a repository README.

## Sources

- [libimobiledevice usbmuxd README](https://github.com/libimobiledevice/usbmuxd): states USBMux purpose and separates it from tethering.
- [libusbmuxd iproxy source](https://github.com/libimobiledevice/libusbmuxd/blob/master/tools/iproxy.c): usage defines local-to-device port pairs and default loopback bind.
- [Apple: Inspecting iOS and iPadOS](https://developer.apple.com/documentation/safari-developer-tools/inspecting-ios): documents wired and network inspection, with connection to Mac.
- [Apple: Web Inspector](https://developer.apple.com/documentation/safari-developer-tools/web-inspector): describes inspection and debugging capabilities.
- [Daniel Paulus: QuickTime screen sharing technical documentation](https://github.com/danielpaulus/quicktime_video_hack/blob/main/doc/technical_documentation.md): reverse engineered USB configuration and AV protocol notes.
- [Daniel Paulus: quicktime_video_hack](https://github.com/danielpaulus/quicktime_video_hack): open source reference project and release information.
- [chotgpt: quicktime_video_hack_windows](https://github.com/chotgpt/quicktime_video_hack_windows): Windows port, documented prerequisites, and driver conflict note.


## OBS-free receiver option (selected approach)

Using the LensLink iOS app, a Windows-only replacement for the OBS receiver connects directly over Apple's local USBMux service. The [LensLink wire protocol](https://github.com/MyNamesEMurray/LensLink/blob/main/docs/PROTOCOL.md) specifies that the phone listens on TCP 9979 and the desktop initiates the connection. This direction fits standard USBMux client forwarding without driver replacement. The [development notes](https://github.com/MyNamesEMurray/LensLink/blob/main/docs/DEVELOPMENT.md) describe AVFoundation and VideoToolbox on iOS, with decoding in the desktop receiver. `vaemCam` implements protocol v1 independently and delivers decoded frames to its native Media Foundation virtual camera source.
