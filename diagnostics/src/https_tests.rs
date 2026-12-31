use super::*;
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;

#[test]
#[ignore = "requires openssl on PATH"]
fn verified_loopback() {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let output = Command::new("openssl")
        .args([
            "req",
            "-config",
            null,
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-noenc",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=DNS:localhost",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
            "-",
            "-out",
            "-",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let leaf = CertificateDer::from_pem_slice(&output.stdout).unwrap();
    let secret = PrivateKeyDer::from_pem_slice(&output.stdout).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    roots.add(leaf.clone()).unwrap();
    let client = Arc::new(
        ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let server = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf], secret)
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = Endpoint::parse(
        &[
            "Loopback",
            &addr.to_string(),
            "32",
            "0",
            "localhost",
            "cert",
            "key",
        ]
        .map(String::from),
    )
    .unwrap();
    let pairing = Mutex::new(Pairing::new().unwrap());
    let pin = pairing.lock().unwrap().code().to_owned();
    let request = |line: &str, headers: &str| {
        thread::scope(|scope| {
            scope.spawn(|| {
                let (socket, _) = listener.accept().unwrap();
                let mut stream =
                    StreamOwned::new(ServerConnection::new(server.clone()).unwrap(), socket);
                http::serve(&mut stream, &endpoint, Ipv4Addr::LOCALHOST, &pairing).unwrap();
                stream.conn.send_close_notify();
                stream.flush().unwrap();
            });
            let conn =
                ClientConnection::new(client.clone(), "localhost".try_into().unwrap()).unwrap();
            let mut stream = StreamOwned::new(conn, TcpStream::connect(addr).unwrap());
            write!(
                stream,
                "{line} HTTP/1.1\r\nHost: {}\r\n{headers}\r\n",
                endpoint.authority
            )
            .unwrap();
            let mut reply = String::new();
            stream.read_to_string(&mut reply).unwrap();
            reply
        })
    };
    for path in ["/", "/style.css", "/app.js", "/connection.js"] {
        assert!(request(&format!("GET {path}"), "").starts_with("HTTP/1.1 200"));
    }
    assert!(request("GET /probe", "").contains("403 Forbidden"));
    assert!(request("GET /../Cargo.toml", "").contains("404 Not Found"));
    assert!(
        request(
            "POST /pair",
            &format!("Origin: https://example.invalid\r\nX-Pair-Code: {pin}\r\n")
        )
        .contains("403 Forbidden")
    );
    let headers = format!(
        "Origin: https://{}\r\nX-Pair-Code: {pin}\r\n",
        endpoint.authority
    );
    let response = request("POST /pair", &headers);
    let cookie = response
        .lines()
        .find_map(|s| s.strip_prefix("Set-Cookie: "))
        .unwrap();
    assert!(cookie.ends_with("Secure; HttpOnly; SameSite=Strict"));
    let cookie = cookie.split(';').next().unwrap();
    assert!(request("GET /probe", &format!("Cookie: {cookie}\r\n")).contains("Peer 127.0.0.1"));
    assert!(request("POST /pair", &headers).contains("403 Forbidden"));
}
