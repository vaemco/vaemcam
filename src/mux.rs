use plist::Value;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::Duration;

const USBMUX_ADDR: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
const LENSLINK_PORT: u16 = 9979;
const MAX_PLIST_FRAME: usize = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(3);

/// Connects to the LensLink service on the single attached USB iPhone.
///
/// The returned stream is the USBMux tunnel after its Connect response. Device
/// identifiers are used only for the request and are never logged or returned.
pub fn connect() -> io::Result<TcpStream> {
    let (mut mux, devices) = list_devices()?;
    let device_id = select_usb_device(&devices)?;

    let mut request = plist_dictionary();
    request.insert("MessageType".into(), Value::String("Connect".into()));
    request.insert("DeviceID".into(), Value::Integer(device_id.into()));
    // USBMux expects the service port in network byte order inside the plist
    // integer, even though the outer plist framing is little endian.
    request.insert(
        "PortNumber".into(),
        Value::Integer(u16::from_be(LENSLINK_PORT).into()),
    );
    send_plist(&mut mux, &Value::Dictionary(request), 2)?;

    let response = read_plist(&mut mux, 2)?;
    ensure_result_ok(&response)?;
    Ok(mux)
}

/// Returns the number of attached USB devices reported by the local USBMux.
#[cfg(test)]
pub fn count() -> io::Result<usize> {
    let (_, devices) = list_devices()?;
    Ok(devices
        .iter()
        .filter(|device| is_usb_device(device))
        .count())
}

fn list_devices() -> io::Result<(TcpStream, Vec<Value>)> {
    let mut stream = TcpStream::connect_timeout(&USBMUX_ADDR.into(), IO_TIMEOUT)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;

    let mut request = plist_dictionary();
    request.insert("MessageType".into(), Value::String("ListDevices".into()));
    request.insert(
        "ClientVersionString".into(),
        Value::String("vaemcam/0.1".into()),
    );
    request.insert("ProgName".into(), Value::String("vaemcam".into()));
    request.insert("kLibUSBMuxVersion".into(), Value::Integer(3.into()));
    send_plist(&mut stream, &Value::Dictionary(request), 1)?;

    let response = read_plist(&mut stream, 1)?;
    let dictionary = response.as_dictionary().ok_or_else(protocol_error)?;
    if dictionary
        .get("MessageType")
        .is_some_and(|v| v.as_string() != Some("DeviceList"))
    {
        return Err(protocol_error());
    }
    let devices = dictionary
        .get("DeviceList")
        .and_then(Value::as_array)
        .ok_or_else(protocol_error)?
        .clone();
    Ok((stream, devices))
}

fn select_usb_device(devices: &[Value]) -> io::Result<u64> {
    let mut selected = None;
    for device in devices.iter().filter(|device| is_usb_device(device)) {
        let id = device
            .as_dictionary()
            .and_then(|properties| properties.get("DeviceID"))
            .and_then(Value::as_unsigned_integer)
            .ok_or_else(protocol_error)?;
        if selected.replace(id).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "multiple USB devices are attached",
            ));
        }
    }
    selected.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no USB device is attached"))
}

fn is_usb_device(device: &Value) -> bool {
    device
        .as_dictionary()
        .and_then(|properties| properties.get("Properties"))
        .and_then(Value::as_dictionary)
        .and_then(|properties| properties.get("ConnectionType"))
        .and_then(Value::as_string)
        == Some("USB")
}

fn ensure_result_ok(value: &Value) -> io::Result<()> {
    let dictionary = value.as_dictionary().ok_or_else(protocol_error)?;
    if dictionary.get("MessageType").and_then(Value::as_string) != Some("Result") {
        return Err(protocol_error());
    }
    match dictionary
        .get("Number")
        .and_then(Value::as_unsigned_integer)
    {
        Some(0) => Ok(()),
        Some(_) => Err(io::Error::other("USBMux request failed")),
        None => Err(protocol_error()),
    }
}

fn plist_dictionary() -> plist::Dictionary {
    plist::Dictionary::new()
}

fn send_plist(stream: &mut TcpStream, value: &Value, tag: u32) -> io::Result<()> {
    let mut payload = Vec::new();
    value.to_writer_xml(&mut payload).map_err(invalid_data)?;
    let length = 16usize
        .checked_add(payload.len())
        .filter(|length| *length <= MAX_PLIST_FRAME)
        .ok_or_else(protocol_error)?;
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&(length as u32).to_le_bytes());
    header[4..8].copy_from_slice(&1u32.to_le_bytes());
    header[8..12].copy_from_slice(&8u32.to_le_bytes());
    header[12..16].copy_from_slice(&tag.to_le_bytes());
    stream.write_all(&header)?;
    stream.write_all(&payload)
}

fn read_plist(stream: &mut TcpStream, expected_tag: u32) -> io::Result<Value> {
    let mut header = [0u8; 16];
    stream.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header[0..4].try_into().expect("fixed header")) as usize;
    let version = u32::from_le_bytes(header[4..8].try_into().expect("fixed header"));
    let message_type = u32::from_le_bytes(header[8..12].try_into().expect("fixed header"));
    let tag = u32::from_le_bytes(header[12..16].try_into().expect("fixed header"));
    if !(16..=MAX_PLIST_FRAME).contains(&length)
        || version != 1
        || message_type != 8
        || tag != expected_tag
    {
        return Err(protocol_error());
    }
    let mut payload = vec![0; length - 16];
    stream.read_exact(&mut payload)?;
    Value::from_reader_xml(payload.as_slice()).map_err(invalid_data)
}

fn protocol_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid USBMux response")
}

fn invalid_data(error: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: u64, connection: &str) -> Value {
        let mut properties = plist_dictionary();

        properties.insert(
            "ConnectionType".into(),
            Value::String(connection.to_string()),
        );
        let mut device = plist_dictionary();
        device.insert("DeviceID".into(), Value::Integer(id.into()));
        device.insert("Properties".into(), Value::Dictionary(properties));
        Value::Dictionary(device)
    }

    #[test]
    fn selects_only_usb_device() {
        assert_eq!(
            select_usb_device(&[device(7, "Network"), device(9, "USB")]).unwrap(),
            9
        );
    }

    #[test]
    fn rejects_no_usb_device() {
        assert_eq!(
            select_usb_device(&[device(7, "Network")])
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn rejects_multiple_usb_devices() {
        assert_eq!(
            select_usb_device(&[device(7, "USB"), device(9, "USB")])
                .unwrap_err()
                .kind(),
            io::ErrorKind::AddrNotAvailable
        );
    }

    #[test]
    fn counts_only_usb_devices() {
        assert_eq!(
            [device(1, "USB"), device(2, "Network"), device(3, "USB")]
                .iter()
                .filter(|device| is_usb_device(device))
                .count(),
            2
        );
    }

    #[test]
    fn connect_port_uses_network_byte_order() {
        assert_eq!(
            u16::from_be(LENSLINK_PORT).to_ne_bytes(),
            LENSLINK_PORT.to_be_bytes()
        );
    }
}
