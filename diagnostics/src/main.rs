mod auth;
mod http;

use auth::Pairing;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::error::Error;
use std::io::{self, IsTerminal};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

struct Endpoint {
    addr: SocketAddrV4,
    prefix: u8,
    mode: String,
    index: u32,
    authority: String,
}

impl Endpoint {
    fn allows(&self, peer: Ipv4Addr) -> bool {
        let local = *self.addr.ip();
        (peer.is_private() || peer.is_loopback())
            && (local.to_bits() ^ peer.to_bits()).leading_zeros() >= self.prefix.into()
    }

    fn parse(args: &[String]) -> Result<Self, Box<dyn Error>> {
        let [mode, bind, prefix, index, host, _, _] = args else {
            return Err("Usage: vaemcam <Usb|Lan|Loopback> <IPv4:port> <prefix> <ifIndex> <certificate-host> <chain.pem> <key.pem>".into());
        };
        let addr: SocketAddrV4 = bind.parse()?;
        let prefix: u8 = prefix.parse()?;
        let index: u32 = index.parse()?;
        let valid = match mode.as_str() {
            "Loopback" => addr.ip().is_loopback() && prefix == 32 && index == 0,
            "Usb" | "Lan" => addr.ip().is_private() && (8..=32).contains(&prefix) && index != 0,
            _ => false,
        };
        if !valid
            || addr.port() == 0
            || host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        {
            return Err("Invalid endpoint. Use scripts/start.ps1 with a private IPv4 interface and certificate hostname.".into());
        }
        let authority = if addr.port() == 443 {
            host.clone()
        } else {
            format!("{host}:{}", addr.port())
        };
        Ok(Self {
            addr,
            prefix,
            mode: mode.clone(),
            index,
            authority,
        })
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let endpoint = Arc::new(Endpoint::parse(&args)?);
    let chain = CertificateDer::pem_file_iter(&args[5])?.collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(&args[6])?;
    let tls = Arc::new(
        ServerConfig::builder_with_provider(
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, key)?,
    );
    let listener = TcpListener::bind(endpoint.addr)?;
    let pairing = Pairing::new().map_err(|_| "OS random number generator unavailable")?;
    if !io::stdout().is_terminal() {
        return Err(
            "Run in a private terminal without output redirection to display the one-time code."
                .into(),
        );
    }
    println!(
        "{} selection, interface {} at {}. Physical path unverified.",
        endpoint.mode, endpoint.index, endpoint.addr
    );
    println!(
        "Open https://{}/ and enter the private code within three minutes. Stop with Ctrl+C.",
        endpoint.authority
    );
    println!("One-time code: {}", pairing.code());
    let pairing = Arc::new(Mutex::new(pairing));
    // Fixed workers bound memory and simultaneous TLS handshakes. No idle polling.
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Ok((socket, peer)) = listener.accept() {
                    let std::net::IpAddr::V4(ip) = peer.ip() else {
                        continue;
                    };
                    if !endpoint.allows(ip) {
                        continue;
                    }
                    let timeout = Some(Duration::from_secs(5));
                    if socket.set_read_timeout(timeout).is_err()
                        || socket.set_write_timeout(timeout).is_err()
                    {
                        continue;
                    }
                    let Ok(conn) = ServerConnection::new(tls.clone()) else {
                        continue;
                    };
                    let mut stream = StreamOwned::new(conn, socket);
                    let _ = http::serve(&mut stream, &endpoint, ip, &pairing);
                    stream.conn.send_close_notify();
                    let _ = io::Write::flush(&mut stream);
                }
            });
        }
    });
    Err("Listener stopped. Check the selected adapter and restart.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_bind_and_peer() {
        let mut args = [
            "Usb",
            "172.20.10.2:8443",
            "28",
            "53",
            "cam.test",
            "cert",
            "key",
        ]
        .map(String::from);
        let endpoint = Endpoint::parse(&args).unwrap();
        assert!(endpoint.allows(Ipv4Addr::new(172, 20, 10, 1)));
        assert!(!endpoint.allows(Ipv4Addr::new(172, 20, 10, 17)));
        for bind in ["0.0.0.0:8443", "8.8.8.8:443", "127.0.0.1:8443"] {
            args[1] = bind.into();
            assert!(Endpoint::parse(&args).is_err());
        }
    }
}

#[cfg(test)]
mod https_tests;
