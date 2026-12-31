# USB networking diagnostics

## Stock iPhone without cellular service

When testing a USB-connected iPhone running screen mirroring, Windows may expose multiple USB composite functions. Inspecting those descriptors is read-only and requires no driver change or camera registration.

Run `./scripts/probe-usb-paths.ps1` with PowerShell 7.2 or newer. This sends only [ListDevices](https://github.com/libimobiledevice/libusbmuxd/blob/master/src/libusbmuxd.c) to the existing Apple service on loopback port 27015 and reads Windows device descriptors. The output omits device serials and pairing records. Counts cover all devices, and function IDs can repeat across identical devices. Compare a single connected phone at a time.

| Observed USB function during mirroring | Windows result | Interpretation |
| --- | --- | --- |
| MI_01, USBMux | WinUSB, code 0. | The USBMux interface exists (may report empty while another client claims the device). |
| MI_02, Valeria | Netaapl code 10, labeled Apple Mobile Device Ethernet | Screen AV descriptor. The network label is misleading here. Excluded from IP selection. |
| MI_03, NCM Control | UsbNcm code 10, no preferred IPv4 or IPv6 | No working Windows network path. |
| MI_04, NCM Data | Code 28, no driver service | Separate data function. This alone does not establish a usable tether or identify the NCM role. |

These are session-specific observations. The USB configuration may change when mirroring stops. No driver diagnosis is established by code 10 alone. Do not bind a network driver to Valeria based on the friendly name.

### Options in order of fit

1. For a one-cable **screen** experiment, QuickTime-based USB mirroring (for example [iPhoneMirror / Mirract](https://github.com/RayrenSX/iPhoneMirror/blob/main/docs/en/ARCHITECTURE.md), GPLv3) exposes the whole phone screen including notifications and other apps. Review licensing and privacy before considering it; never silently substitute screen capture for camera-only video.
2. For **camera-only** video on the existing cable, investigate [CDC-NCM reverse tethering and developer tunnels](usb-developer-tunnels.md). First compare the probe with mirroring stopped and the phone reconnected in ordinary USB mode. Third-party reverse-tethering experiments change system settings and share internet, outside the local-only goal. A separately authorized isolated test should prove Safari-to-PC HTTPS with Wi-Fi off, no default internet gateway on the USB link and no LAN fallback. Only then test media.
3. If an adapter is acceptable, [powered Lightning Ethernet](wired-alternatives.md) on the same wired LAN avoids dependence on reverse tethering. Safari would still need trusted HTTPS. This is wired LAN and should be labeled accordingly.

[USBMux and Web Inspector](usbmux-research.md) alone do not provide the required Safari network path. Developer Mode does not by itself expose the camera.

`scripts/diagnose-usb.ps1` inventories Windows network adapters, IPv4 addresses, and IPv4 routes. It only reads system state. It does not configure adapters, routes, firewall rules, DNS, or services.

## Use

Run in PowerShell on Windows:

```powershell
./scripts/diagnose-usb.ps1 -Inventory
./scripts/diagnose-usb.ps1
./scripts/diagnose-usb.ps1 -Mode Usb -InterfaceIndex 42
./scripts/diagnose-usb.ps1 -Mode Lan -InterfaceIndex 8
./scripts/diagnose-usb.ps1 -Mode Usb -InterfaceIndex 42 -PeerAddress 172.20.10.1
./scripts/diagnose-usb.ps1 -Mode Lan -InterfaceIndex 8 -Json
```

Use `-Inventory` to see Apple Plug and Play device errors and all adapter records, even with no working USB network. Without an interface index, the script selects only when exactly one active adapter matches the requested mode and has a usable IPv4 address. Adapter classification uses names and descriptions as hints, so inspect the inventory and explicitly select the intended index when needed. Invalid selections throw; they never fall back to another mode. `-Json` emits the selected `{ address, prefixLength, interfaceIndex }` object for launcher integration.

The optional peer probe reports the route Windows selects for the peer address and attempts one ICMP echo. A route to the selected interface demonstrates the operating system's current route choice. A ping reply demonstrates ICMP reachability and gives an ICMP round-trip time. Neither proves that application packets, Safari, or WebRTC used that interface. ICMP may be blocked. Packet-path proof requires observing traffic during a known peer flow with packet capture or a trustworthy before/after interface counter comparison. Adapter counters alone can include unrelated traffic.

The output includes any IPv4 default route on the selected interface. Its absence is useful evidence that the interface is not currently a default IPv4 internet path, but it does not guarantee other policy routes, IPv6 behavior, or future route changes. Windows route selection should be checked for the actual peer address.

## USB feasibility and prerequisites

Apple documents USB Personal Hotspot for Windows and says Apple Devices or iTunes for Windows is required. Apple describes Personal Hotspot as sharing the iPhone's cellular internet connection, and says it remains active while connected over USB. This does not establish that USB tethering works without an active cellular plan, with cellular data disabled, or that Safari can reach a Windows-hosted service over the tethered link. Validate those questions on the target iPhone, carrier, Windows build, and driver combination.

Use the USB mode only when the connected iPhone exposes a distinct Windows network interface with an assigned address. If no such interface appears, confirm Personal Hotspot is enabled, unlock and trust the computer if prompted, use a data-capable cable, and install/update Apple Devices or iTunes as Apple recommends. Do not infer USB networking from the iPhone appearing in Apple Devices alone.

LAN is an explicitly selected fallback. Choose the active Ethernet interface or the intended local network interface, then test the peer route. USB and LAN selections are not interchangeable, and the diagnostic does not silently report one as the other.

This diagnostic does not test TLS, browser camera permission, WebRTC negotiation, UDP reachability, secure WebSockets, or WebTransport. It also does not measure video latency. The receiver's browser RTT diagnostics are separate.

## Official references

- [Apple: Connect to the Personal Hotspot of an iPhone or iPad](https://support.apple.com/en-us/111785)
- [Apple iPhone User Guide: Share your internet connection](https://support.apple.com/guide/iphone/iph45447ca6/ios)
- [Microsoft: Get-NetAdapter](https://learn.microsoft.com/powershell/module/netadapter/get-netadapter)
- [Microsoft: Get-NetIPAddress](https://learn.microsoft.com/powershell/module/nettcpip/get-netipaddress)
- [Microsoft: Get-NetRoute](https://learn.microsoft.com/powershell/module/nettcpip/get-netroute)
- [Microsoft: Find-NetRoute](https://learn.microsoft.com/powershell/module/nettcpip/find-netroute)

