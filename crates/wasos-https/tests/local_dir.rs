use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use wasos_https::local_server::LocalDirTlsServer;
use wasos_https::{HttpsClient, HttpsService};
use wasos_protocol::{HttpsError, HttpsLimits, NetUrl, SessionId};

struct TempDir(PathBuf);

impl TempDir {
    fn create(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("wasos-{tag}-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn local_dir_serve_wasm() {
    let dir = TempDir::create("serve");
    let app_path = dir.0.join("app.wasm");
    let v1 = b"\0asm\x01\0\0\0v1".to_vec();
    fs::write(&app_path, &v1).unwrap();

    let server =
        LocalDirTlsServer::start(dir.0.clone(), "wasos.local", &["apps.wasos.local"], 0, true)
            .unwrap();

    let ca_file = dir.0.join(".wasos-ca.der");
    assert!(ca_file.is_file());
    assert_eq!(fs::read(&ca_file).unwrap(), server.ca_der());
    assert_eq!(server.root_dir(), fs::canonicalize(&dir.0).unwrap());

    let client = HttpsClient::new(&[server.ca_der()], HttpsLimits::default()).unwrap();
    let port = server.addr().port();

    let url1 = NetUrl::parse_https(&format!("https://wasos.local:{port}/app.wasm")).unwrap();
    let res1 = client.download(server.addr(), &url1).unwrap();
    assert_eq!(res1.body, v1);

    let url2 = NetUrl::parse_https(&format!(
        "https://apps.wasos.local:{port}/app.wasm?reload=1"
    ))
    .unwrap();
    let res2 = client.download(server.addr(), &url2).unwrap();
    assert_eq!(res2.body, v1);

    // Recarga en vivo tras actualizar el archivo en disco.
    let v2 = b"\0asm\x01\0\0\0v2-live".to_vec();
    fs::write(&app_path, &v2).unwrap();
    let res3 = client.download(server.addr(), &url1).unwrap();
    assert_eq!(res3.body, v2);
    assert!(server.request_count() >= 3);
}

#[test]
fn local_dir_traversal_reject() {
    let root = TempDir::create("serve-guard");
    let outside = TempDir::create("serve-outside");
    let secret = outside.0.join("secret.wasm");
    fs::write(&secret, b"\0asm\x01\0\0\0secret").unwrap();
    fs::write(root.0.join("notes.txt"), b"plain-text").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, root.0.join("escape.wasm")).unwrap();

    let server = LocalDirTlsServer::start(root.0.clone(), "wasos.local", &[], 0, true).unwrap();
    let client = HttpsClient::new(&[server.ca_der()], HttpsLimits::default()).unwrap();
    let port = server.addr().port();

    for path in [
        "/../secret.wasm",
        "/.wasos-ca.der",
        "/notes.txt",
        "/escape.wasm",
        "/missing.wasm",
    ] {
        let url = NetUrl::parse_https(&format!("https://wasos.local:{port}{path}")).unwrap();
        let err = client.download(server.addr(), &url).unwrap_err();
        assert!(
            matches!(
                err,
                HttpsError::HttpStatus(403) | HttpsError::HttpStatus(404)
            ),
            "{path} devolvió {err:?}"
        );
    }
}

#[test]
fn loopback_http_download() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let payload = b"\0asm\x01\0\0\0loopback".to_vec();
    let expected = payload.clone();
    let handle = std::thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        let mut buf = [0u8; 512];
        let _ = tcp.read(&mut buf);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            expected.len()
        );
        tcp.write_all(head.as_bytes()).unwrap();
        tcp.write_all(&expected).unwrap();
    });

    let mut svc = HttpsService::default();
    let url =
        NetUrl::parse_https_or_loopback_http(&format!("http://localhost:{}/app.wasm", addr.port()))
            .unwrap();
    let dl = svc.download(SessionId(1), addr, &url).unwrap();
    assert_eq!(dl.body, payload);
    assert_eq!(svc.total_ok(), 1);

    let public_addr: std::net::SocketAddr = "93.184.216.34:80".parse().unwrap();
    assert_eq!(
        svc.download(SessionId(1), public_addr, &url),
        Err(HttpsError::TransportFailed)
    );
    handle.join().unwrap();
}
