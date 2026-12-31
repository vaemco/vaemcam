use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

pub struct Pairing {
    pin: String,
    attempts: u8,
    expires: Instant,
    session: String,
    peer: Option<Ipv4Addr>,
}

impl Pairing {
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)?;
        let session = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let pin = format!("{:010}", getrandom::u64()? % 10_000_000_000);
        Ok(Self {
            pin,
            attempts: 5,
            expires: Instant::now() + Duration::from_secs(180),
            session,
            peer: None,
        })
    }

    pub fn code(&self) -> &str {
        &self.pin
    }

    pub fn redeem(&mut self, peer: Ipv4Addr, input: &[u8]) -> Option<String> {
        if self.peer.is_some() || self.attempts == 0 || Instant::now() >= self.expires {
            return None;
        }
        self.attempts -= 1;
        if !bool::from(self.pin.as_bytes().ct_eq(input)) {
            return None;
        }
        self.peer = Some(peer);
        self.expires = Instant::now() + Duration::from_secs(900);
        Some(format!(
            "__Host-vaemcam={}; Path=/; Max-Age=900; Secure; HttpOnly; SameSite=Strict",
            self.session
        ))
    }

    pub fn valid(&self, peer: Ipv4Addr, cookies: &str) -> bool {
        self.peer == Some(peer)
            && Instant::now() < self.expires
            && cookies
                .split(';')
                .filter_map(|s| s.trim().strip_prefix("__Host-vaemcam="))
                .any(|value| bool::from(self.session.as_bytes().ct_eq(value.as_bytes())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_time_and_scoped() {
        let mut p = Pairing::new().unwrap();
        let code = p.pin.clone();
        let ip = Ipv4Addr::LOCALHOST;
        let cookie = p.redeem(ip, code.as_bytes()).unwrap();
        assert!(p.redeem(ip, code.as_bytes()).is_none());
        assert!(p.valid(ip, &cookie));
        assert!(!p.valid(ip, ""));
        assert!(!p.valid(Ipv4Addr::UNSPECIFIED, &cookie));
        p.expires = Instant::now();
        assert!(!p.valid(ip, &cookie));
    }
    #[test]
    fn locks_and_expires() {
        for expired in [true, false] {
            let mut p = Pairing::new().unwrap();
            let code = p.pin.clone();
            if expired {
                p.expires = Instant::now();
            } else {
                for _ in 0..5 {
                    assert!(p.redeem(Ipv4Addr::LOCALHOST, b"wrong").is_none());
                }
            }
            assert!(p.redeem(Ipv4Addr::LOCALHOST, code.as_bytes()).is_none());
        }
    }
}
