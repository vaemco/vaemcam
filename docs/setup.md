# Private HTTPS setup

The host stays off until you run the launcher. These instructions describe optional changes to your own network. The scripts do not install certificates, open firewall ports, change routes or configure DNS.

## Choose a network

1. Run `./scripts/diagnose-usb.ps1 -Inventory`. For LAN, use the index of the physical Ethernet or Wi-Fi adapter connected to the same trusted private network as the phone. Avoid virtual, VPN and guest networks. Check client isolation if the phone cannot reach the PC.
2. Run `./scripts/diagnose-usb.ps1 -Mode Lan -InterfaceIndex <INDEX> -Json`, substituting your adapter index. Use the reported IPv4 address. A DHCP reservation on your router can keep that address stable. Check again after changing networks.
3. For USB use `-Mode Usb` with an active Apple Mobile Device Ethernet index instead. That mode never selects LAN. Recheck that the phone can resolve the selected hostname to the USB address. USB power and file access do not imply an IP connection.

## Choose trust

**Existing domain.** Obtain a server certificate for a hostname you control, for example `cam.home.example`, using your ACME client's [DNS-01 challenge](https://letsencrypt.org/docs/challenge-types/#dns-01-challenge). DNS-01 uses a public TXT record and requires no public web server. The hostname can appear in certificate transparency logs. Keep DNS credentials separate from the host. Configure an A record only on your private resolver pointing to the chosen Windows address. On your local network, make sure the phone and PC use that resolver. Check for DNS rebinding protection if private answers are rejected. Avoid globally disabling that protection. Do not configure public forwarding, a tunnel or public camera DNS. Check `Resolve-DnsName cam.home.example` on Windows. The launcher requires a single matching IPv4 result. Restart after certificate renewal.

**Private CA.** If you already administer a trusted private CA, issue a server certificate with a DNS or IP subject alternative name matching the URL. Keep the CA signing key offline. For an IP certificate omit the Hostname argument and use the exact IPv4 address. Trusting a new CA grants broad authority on the phone. Only install a verified CA you control after reviewing [Apple's manual trust guidance](https://support.apple.com/en-us/102390). Remove any temporary trust profile after testing. Never send a private key to the phone or bypass a certificate warning.

## Start a session

Supply the leaf certificate followed by intermediates as a PEM chain and a matching unencrypted PEM key readable only by the intended Windows account. Store both outside the repository. Example with PowerShell 7 and an existing trusted hostname:

```powershell
./scripts/start.ps1 -Mode Lan -InterfaceIndex <INDEX> -Hostname cam.home.example -Certificate "$HOME/certs/chain.pem" -PrivateKey "$HOME/certs/key.pem"
```

The default port is 8443. Use a private terminal without transcripts. If a firewall blocks access, stop and review the network policy. Any separately approved exception should be limited to this executable, selected local address, TCP port, intended peer and trusted network profile. Remove that exception when finished.

Open the printed HTTPS URL in Safari. Confirm that there is no certificate warning. Under **Windows connection**, enter the ten-digit code within three minutes. The test makes five authenticated requests. **Test connection** repeats the measurement during the session. A changed phone address, session expiry, five failed attempts or a consumed code requires restarting the host for fresh pairing. **Start camera** requests video permission separately. **Stop** releases capture. Close Safari and press Ctrl+C in Windows when finished.

The host binds a single private IPv4 address, checks the peer subnet and accepts one session. The interface label is the launch selection. It cannot certify the physical path or detect all network changes. Stop and reselect after disconnect, sleep or address changes. Compare the peer against `-PeerAddress` in the network diagnostic. Confirm the physical path separately before identifying a result as USB.
