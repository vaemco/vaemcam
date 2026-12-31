# Wired alternatives for Lightning iPhones

This compares wired ways to connect a Lightning iPhone running iOS 18+ to a Windows computer when the goal is to use its camera in a browser. Lightning Digital AV output supports up to 1080p according to [Apple's technical specifications](https://support.apple.com/en-us/111881).

## Lightning Ethernet

An Ethernet path can carry the phone and Windows computer onto the same local network without using cellular data, a hotspot, or installing an iPhone app. It requires a Lightning-to-USB host path (commonly Apple's Lightning to USB 3 Camera Adapter with power connected) and a compatible USB Ethernet adapter. Apple documents connecting supported USB accessories through Lightning camera adapters and notes that external USB devices may need external power in its [USB-A camera adapter guide](https://support.apple.com/en-us/111811). Apple does not publish a universal Lightning/iOS Ethernet-adapter compatibility matrix. Treat the combination as accessory-dependent and verify the actual adapter before relying on it.

The reliable arrangement is to connect Ethernet to a router or switch that provides DHCP, and connect the Windows computer to that same LAN. That is a wired LAN path, though the router may also provide Wi-Fi; the iPhone can keep Wi-Fi off if Ethernet is active. A direct Ethernet cable from phone to PC may work with compatible adapters, but requires both ends to establish IP addresses, often via Windows Internet Connection Sharing or manual addressing. It is not a plug-and-play assumption.

Ethernet provides network transport only. It does not expose Safari's camera as a Windows webcam by itself. Open the Windows HTTPS URL in Safari over the wired LAN and test the connection panel. The current diagnostic keeps frames on the phone. A future sender would initiate media from Safari to Windows.

## Lightning HDMI and capture card

Apple's [Lightning Digital AV Adapter](https://www.apple.com/shop/product/MW2P3AM/A/lightning-digital-av-adapter) mirrors what is displayed on the iPhone to an HDMI display, including apps and websites, up to 1080p. Connect it to an HDMI capture card attached to Windows, then select that capture card as a video input in software that supports it. This is a straightforward fully wired video path and does not need a network, SIM, hotspot, or iPhone app installation.

The key limitation is that this is a display mirror, not a clean camera output. It captures the entire visible iPhone screen, so Safari chrome, page controls, status indicators, and any notifications or overlays can appear. A web page cannot request that iOS route its camera frames directly to HDMI while suppressing the rest of the screen. The exact crop, scaling, frame rate, and latency depend on the adapter, capture card, and Windows software. Apple specifies up to 1080p output, not a guaranteed capture-card frame rate.

Protected playback can also be restricted: Apple's adapter support page notes that some video apps require an HDCP-compatible digital connection. That limitation concerns protected content and is distinct from ordinary camera preview, but capture cards can vary in how they handle protected output.

## Practical choice

- For an actual browser webcam input in Windows, HDMI capture is usually the simpler wired bridge, provided the screen-mirror presentation is acceptable.
- For an existing camera-streaming web app, Lightning Ethernet can give the phone and PC a stable local network path, but the web app must already stream camera frames and accessory compatibility needs validation.
- For a clean browser camera feed, prioritize Ethernet with a Safari WebRTC sender. HDMI carries the display including overlays.

## Sources

- [Apple Lightning Digital AV specs (reference model)](https://support.apple.com/en-us/111881)
- [Apple Lightning Digital AV Adapter](https://www.apple.com/shop/product/MW2P3AM/A/lightning-digital-av-adapter)
- [Get help with Apple Digital AV adapters](https://support.apple.com/en-us/108399)
- [Use Apple USB-A camera adapters with USB-A devices](https://support.apple.com/en-us/111811)
- [Apple AirPlay requirements](https://support.apple.com/guide/iphone/stream-video-and-audio-from-your-iphone-iphd668e80e6/ios), for comparison: AirPlay requires Wi-Fi enabled and both devices on the same network, so it does not meet a strict all-wired constraint.

