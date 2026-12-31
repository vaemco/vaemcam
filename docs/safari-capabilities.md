# Safari camera capability diagnostic

## Scope and privacy

The page in `web/index.html` is a local, browser-side diagnostic. It requests video only after the user selects **Start camera**, shows the returned stream in a muted local preview, and does not create a peer connection, recorder, or upload request. The optional Windows connection panel sends a one-time code and times authenticated HTTPS requests. The page CSP permits same-origin connections for that module; it does not permit third-party origins.

The page records actual `MediaStreamTrack.getSettings()` output separately from the ideal constraints requested through `getUserMedia()`. Where `getCapabilities()` is exposed, the controls are generated from the active track's reported ranges and enumerated values. After `applyConstraints()`, the page checks the settings returned by the track. A resolved promise alone is not treated as proof that an advanced constraint took effect.

## Run on a device

Serve this page from HTTPS on an address reachable by the iPhone. Safari camera capture requires a secure context; `localhost` is a secure-context exception for local development, but a phone opening a Windows or LAN address needs HTTPS. No certificate bypass is supported.

1. Open the HTTPS page in iPhone Safari while the page is in the foreground.
2. Record iPhone model, iOS version, Safari version, and whether the page is a Safari tab or Home Screen web app.
3. Use **Refresh check** before granting camera permission, then tap **Start camera** and allow access.
4. Record the API results, the device list after permission, the reported track capabilities, and actual settings for each camera and request preset.
5. Try each generated control, and note both the displayed result and the changed `getSettings()` fields. Stop the stream between camera changes if Safari does not switch cleanly.
6. Repeat in a Home Screen web app and after locking, backgrounding, and relaunching the phone. These are device tests, not conclusions inferred from desktop Safari.

Do not treat the requested 4K or 60 fps presets as a guarantee. They are ideal constraints. The live track reports negotiated dimensions and frame rate. The preview separately measures frames submitted to the compositor over at least three seconds using [requestVideoFrameCallback](https://developer.mozilla.org/en-US/docs/Web/API/HTMLVideoElement/requestVideoFrameCallback). Display refresh can limit this result. Keep the page visible during sampling. A capability range, when exposed, is also not a promise that every combination of width, height, and frame rate will work.

## What the browser can establish

| Area | Evidence shown by the page | Limit |
| --- | --- | --- |
| Camera access | `getUserMedia()` presence, permission outcome, live track and actual settings | Requires HTTPS and a user gesture/permission. No physical iPhone result is asserted here. |
| Camera and physical lens choices | `enumerateDevices()` video inputs and labels after access | Safari may group or hide physical modules; device labels and IDs are not a stable lens taxonomy. |
| Resolution and frame rate | Actual `getSettings()` values; reported capability ranges when `getCapabilities()` exists | A maximum from one constraint axis does not mean the maximum dimensions and rate are available together. |
| Focus, exposure, white balance, zoom, torch | Only controls exposed by the active track's capability object; changes are checked against settings | If Safari or the camera does not expose a control, the page provides no simulated control. A successful call can still leave an advanced constraint unapplied. |
| Orientation | Device display orientation is shown separately from track settings | Camera orientation metadata and rotation behavior are not inferred from screen orientation. Test the received frames on the target device. |
| H.264 / WebRTC | H.264 codec entries advertised by `RTCRtpSender.getCapabilities("video")` | Advertisement indicates browser support for a codec, not the selected transport's negotiation result or actual encoder path. |
| WebCodecs AVC | `VideoEncoder` presence and an AVC configuration support query | The `hardwareAcceleration: "prefer-hardware"` hint is a preference. Web APIs do not reliably confirm hardware encoder use. |
| Wake lock | Screen Wake Lock API presence and live request result | Lock-screen and background behavior must be tested on-device. A lock request does not keep Safari camera capture alive in the background. |
| Permission persistence | The page can report live access and enumerate devices; browser UI controls persistence | Persistence across tab, app, or device relaunch is an iOS/Safari behavior and cannot be established by API presence. Test Safari and Home Screen modes separately. |
| Image stabilization and HDR | Shown only if the active track exposes an applicable capability | Safari has no general-purpose web API to query all hardware stabilization or HDR modes. Their absence from track capabilities is not proof the hardware lacks them. |
| Transport | Not measured by this camera-only page | Capture capabilities do not imply that a selected transport supports a resolution, codec, or frame rate. Verify these at connection negotiation and receiver output. |

Desktop image processing can simulate transformations such as crop, rotate, brightness, and contrast after frames arrive, but those are not native camera controls and are not implemented as such here. Features not exposed to Safari, including any inaccessible physical-camera controls, require a native iOS application or an alternative image-processing stage if the project later chooses to add one.

## Background and Home Screen behavior

The diagnostic does not claim background camera access. Keep Safari or the Home Screen web app visible during capture and verify that the track remains `live` after returning. iOS may pause or stop capture when the app is backgrounded or the screen locks. The wake lock request can reduce automatic display sleep while permitted, but cannot override operating-system lifecycle policy. Home Screen installation also does not imply persistent camera permission or background execution. Re-check permission after relaunch on the target iOS release.

The current page has no service worker or offline shell. This keeps camera behavior and transport code straightforward during feasibility work; the page requires its host to be reachable. Adding an install manifest or service worker later would not grant camera permission or remove background restrictions.

## Current validation status

- Implemented: responsive dark interface, local preview, start/stop, camera selection and switching, requested resolution/FPS presets, actual settings, exposed track controls, H.264/WebCodecs checks, and optional wake lock.
- Source-checked: JavaScript syntax and page structure can be checked in the repository environment.
- Awaiting physical iPhone validation: permission prompts and persistence, lens inventory, maximum negotiated formats, control behavior, orientation, background/lock lifecycle, Home Screen behavior, and hardware encoding.
- Not measured: thermal impact, battery impact, encoder hardware, end-to-end transport behavior, or whether disabling preview saves power.

## References

- [WebKit: A Closer Look Into WebRTC](https://webkit.org/blog/7763/a-closer-look-into-webrtc/)
- [Apple Safari 17.4 release notes](https://developer.apple.com/documentation/safari-release-notes/safari-17_4-release-notes)
- [Apple Safari 18 release notes](https://developer.apple.com/documentation/safari-release-notes/safari-18-release-notes)
- [Media Capture and Streams specification](https://www.w3.org/TR/mediacapture-streams/)
- [WebCodecs specification](https://www.w3.org/TR/webcodecs/)
- [Screen Wake Lock API specification](https://www.w3.org/TR/screen-wake-lock/)

