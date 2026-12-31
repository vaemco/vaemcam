use crate::{Endpoint, Pairing};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::sync::Mutex;

fn reply(
    out: &mut impl Write,
    status: &str,
    mime: &str,
    body: &str,
    cookie: Option<&str>,
) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nPermissions-Policy: camera=(self), microphone=(), geolocation=()\r\nContent-Security-Policy: default-src 'self'; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'\r\n",
        body.len()
    )?;
    if let Some(value) = cookie {
        write!(out, "Set-Cookie: {value}\r\n")?;
    }
    write!(out, "\r\n{body}")?;
    out.flush()
}

pub fn serve(
    io: &mut (impl Read + Write),
    endpoint: &Endpoint,
    ip: Ipv4Addr,
    pairing: &Mutex<Pairing>,
) -> io::Result<()> {
    let mut buffer = [0; 8192];
    let mut len = 0;
    loop {
        let n = io.read(&mut buffer[len..])?;
        if n == 0 {
            return Ok(());
        }
        len += n;
        if buffer[..len].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
        if len == buffer.len() {
            return reply(
                io,
                "431 Request Header Fields Too Large",
                "text/plain",
                "",
                None,
            );
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut req = httparse::Request::new(&mut headers);
    let deny = |out: &mut _| reply(out, "403 Forbidden", "text/plain", "Denied", None);
    if !matches!(req.parse(&buffer[..len]), Ok(httparse::Status::Complete(_))) {
        return deny(io);
    }
    let header = |name: &str| {
        let mut values = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let first = values.next()?;
        if values.next().is_some() {
            return None;
        }
        std::str::from_utf8(first.value).ok()
    };
    if !header("Host").is_some_and(|host| host.eq_ignore_ascii_case(&endpoint.authority)) {
        return deny(io);
    }
    let js = "text/javascript";
    let (mime, body) = match (req.method, req.path) {
        (Some("GET"), Some("/favicon.ico")) => {
            return reply(io, "204 No Content", "text/plain", "", None);
        }
        (Some("GET"), Some("/")) => ("text/html", include_str!("../../web/index.html")),
        (Some("GET"), Some("/style.css")) => ("text/css", include_str!("../../web/style.css")),
        (Some("GET"), Some("/app.js")) => (js, include_str!("../../web/app.js")),
        (Some("GET"), Some("/connection.js")) => (js, include_str!("../../web/connection.js")),
        (Some("POST"), Some("/pair")) => {
            let origin = format!("https://{}", endpoint.authority);
            if !header("Origin").is_some_and(|v| v.eq_ignore_ascii_case(&origin)) {
                return deny(io);
            }
            let Some(pin) = header("X-Pair-Code") else {
                return deny(io);
            };
            let cookie = pairing
                .lock()
                .expect("pairing lock")
                .redeem(ip, pin.as_bytes());
            let Some(cookie) = cookie else {
                return deny(io);
            };
            return reply(io, "204 No Content", "text/plain", "", Some(&cookie));
        }
        (Some("GET"), Some("/probe")) => {
            if !pairing
                .lock()
                .expect("pairing lock")
                .valid(ip, header("Cookie").unwrap_or(""))
            {
                return deny(io);
            }
            let details = format!(
                "{} selection, interface {}. Windows {}. Peer {ip}. Physical path unverified.",
                endpoint.mode, endpoint.index, endpoint.addr
            );
            return reply(io, "200 OK", "text/plain", &details, None);
        }
        _ => return reply(io, "404 Not Found", "text/plain", "", None),
    };
    reply(io, "200 OK", mime, body, None)
}
