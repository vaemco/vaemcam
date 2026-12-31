# Security boundaries

## Active receiver (`vaemcam`) and virtual camera (`native/vcam`)

This is a single-user local setup for Windows 11 x64. No cloud relay, LAN listener, or background service is created by the receiver. Settings are stored locally in `%APPDATA%\vaemCam\settings.json`. Per-user autostart (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\vaemCam`) is disabled by default and changed only when toggled by the user under **Power & Application**.

- **USBMux transport:** Connects only to Apple Mobile Device Service on loopback (`127.0.0.1:27015`) and forwards to LensLink TCP port `9979`. Enforces exactly one attached USB iPhone and never logs or persists device serial numbers or pairing records.
- **Protocol validation:** Accepts LensLink protocol v1 camera streams only (`app == "LensLink"`, `protocol == 1`, `kind == "camera"`). Packet sizes are bounded (65,536 bytes for control/metadata packets, 16 MiB for frame packets). Screen broadcasts, audio packets, diagnostic logs, peer requests, and non-SDR color modes are rejected or discarded.
- **FFmpeg decoding:** Resolves `ffmpeg.exe` only from the receiver's executable directory or absolute `PATH` entries (never the current working directory). Invokes FFmpeg with `-protocol_whitelist pipe`, `-probesize 4096`, `-analyzeduration 0`, and `-an -sn -dn`. Video is piped directly over stdin/stdout; no media files are written to disk.
- **Named pipe (`\\.\pipe\vaemcam-video-v2`):**
  - The producer creates a duplex overlapped pipe with `PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED` and `PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS`, restricted by SDDL `D:P(A;;GRGW;;;LS)(A;;GA;;;SY)(A;;GA;;;OW)` (Local Service read/write, SYSTEM and owner full). Before accepting frames or targets, it verifies the connected client PID matches the running Windows `FrameServer` service PID.
  - Partial writes or invalid `VF02`/`VT02` headers disconnect and relisten to prevent NV12 frame misalignment.
  - The C++ Media Foundation source opens the pipe with `SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS` to prevent impersonation of the camera service.
  - **Caveat:** A predictable pipe name alone does not authenticate the producer. Another local process running before the receiver could create the pipe first and supply substituted frames. Do not rely on virtual camera imagery as proof of identity.
- **Unsigned native binary and elevated install:** `vaemcam-source.dll`, `vaemcam-camera.exe`, and `vaemcam.exe` are unsigned in pre-alpha releases. Registering the COM class (`HKLM\SOFTWARE\Classes\CLSID\{92f4d485-1942-4f24-b1f3-627c6e69c421}`) copies the DLL into `Program Files\vaemCam` and requires administrator privileges. `native/vcam/register.ps1` rejects existing conflicting CLSID owners and reparse points. Camera registration itself is per-user (`MFVirtualCameraAccess_CurrentUser`).

## Separate Safari HTTPS diagnostics (`vaemcam-diagnostics`)

The diagnostics package is an isolated local feasibility tool and is not started by `vaemcam.exe`. Use a trusted private network only.

- Any reachable same-subnet client can load the bundled static page. Capture requires that browser's own camera permission. There is no frame upload, remote start, recording, microphone capture, telemetry, or external signaling.
- A ten-digit OS-random code grants one diagnostic session. Five failures lock redemption until restart. A 256-bit random session cookie is `Secure`, `HttpOnly`, `SameSite=Strict`, host-only, and bound to the peer IPv4 address for 15 minutes. Stopping the process invalidates it. The code appears in the private terminal; do not record that terminal.
- No credentials are persisted by the host. Clear the browser's site data and camera permission to remove local access. Keep the TLS key private. Do not share raw diagnostic reports without removing IP addresses, device IDs, and labels.
- This test design has no persistent device identity, Windows approval prompt, credential rotation UI, or media authorization. Do not use the probe cookie as production video authorization.
- The four synchronous workers have bounded request headers and socket inactivity timeouts. Slow peers can still occupy workers or exhaust the attempt budget. No internet deployment is supported.

## Reporting

Report security issues privately through [GitHub Security Advisories](https://github.com/vaemco/vaemcam/security/advisories). Include a minimal reproduction and affected version without keys, session credentials, or camera frames.
