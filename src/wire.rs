use serde_json::Value;
use std::io::{self, Read, Write};

pub struct Packet {
    pub kind: u8,
    pub key: bool,
    pub data: Vec<u8>,
}
impl Packet {
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut h = [0; 20];
        input.read_exact(&mut h)?;
        if &h[..5] != b"OBSC\x01" {
            return Err(invalid());
        }
        let size = u32::from_be_bytes(h[16..].try_into().expect("fixed header")) as usize;
        if size > 16 * 1024 * 1024 || (matches!(h[5], 1 | 2 | 8) && size > 65536) {
            return Err(invalid());
        }
        let mut data = vec![0; size];
        input.read_exact(&mut data)?;
        Ok(Self {
            kind: h[5],
            key: h[7] & 1 != 0,
            data,
        })
    }
    pub fn json(&self) -> io::Result<Value> {
        let value: Value = serde_json::from_slice(&self.data).map_err(|_| invalid())?;
        if !value.is_object() || value.get("kind").is_some_and(|k| k != "camera") {
            return Err(invalid());
        }
        Ok(value)
    }
}
pub fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid LensLink camera stream. Check camera mode and app version.",
    )
}
pub fn control(out: &mut impl Write, cmd: &str) -> io::Result<()> {
    let mut h = [0; 20];
    h[..6].copy_from_slice(b"OBSC\x01\x07");
    h[16..].copy_from_slice(&(cmd.len() as u32).to_be_bytes());
    out.write_all(&h)?;
    out.write_all(cmd.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_packets() {
        let mut bytes = Vec::new();
        control(&mut bytes, r#"{"cmd":"start_stream"}"#).unwrap();
        let packet = Packet::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(packet.kind, 7);
        assert_eq!(packet.json().unwrap()["cmd"], "start_stream");
        assert!(Packet::read(&mut &bytes[..21]).is_err());
        for offset in [0, 4, 16] {
            let mut bad = bytes.clone();
            bad[offset] = 255;
            assert!(Packet::read(&mut bad.as_slice()).is_err());
        }
        let screen = Packet {
            kind: 1,
            key: false,
            data: br#"{"kind":"screen"}"#.to_vec(),
        };
        assert!(screen.json().is_err());
    }
}
