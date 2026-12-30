use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use wasos_https::{
    HttpsClient, HttpsService,
    test_support::{TestHttpResponse, TestPki, TestTlsServer},
};
use wasos_protocol::{BlockError, ByteRange, HttpsLimits, NetUrl, RangeTransport};

fn local(response: String) -> (NetUrl, std::net::SocketAddr, thread::JoinHandle<()>) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    let url = NetUrl::parse_https_or_loopback_http(&format!("http://{addr}/pack?rev=1")).unwrap();
    let task = thread::spawn(move || {
        let (mut stream, _) = socket.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 1024);
        }
        let text = String::from_utf8(request).unwrap();
        assert!(text.starts_with("GET /pack?rev=1 HTTP/1.1\r\n"));
        assert!(text.contains(&format!("\r\nHost: {addr}\r\n")));
        assert!(text.contains("\r\nRange: bytes=3-5\r\n"));
        assert!(text.contains("\r\nAccept-Encoding: identity\r\n"));
        stream.write_all(response.as_bytes()).unwrap();
    });
    (url, addr, task)
}

#[test]
fn http_range_exact() {
    let pki = TestPki::generate("localhost");
    let server = TestTlsServer::start(
        &pki,
        vec![TestHttpResponse::Partial {
            content_range: "bytes 3-5/9".into(),
            body: b"def".to_vec(),
        }],
    );
    let client = HttpsClient::new(&[&pki.ca_der], HttpsLimits::new(3, 512, 2000).unwrap()).unwrap();
    let tls =
        NetUrl::parse_https(&format!("https://localhost:{}/pack", server.addr().port())).unwrap();
    let (plain, addr, task) = local("HTTP/1.1 206 Partial Content\r\ncOntent-rAnge: bytes 3-5/9\r\nContent-Length: 3\r\n\r\ndef".into());
    for (url, addr) in [(&tls, server.addr()), (&plain, addr)] {
        let transport = client.range_transport(addr, url, 9).unwrap();
        let response = transport
            .fetch_range(url, ByteRange::new(3, 5).unwrap())
            .unwrap();
        assert_eq!(response.status, 206);
        assert_eq!(response.content_range, "bytes 3-5/9");
        assert_eq!(response.body, b"def");
    }
    task.join().unwrap();
    assert_eq!(server.request_count(), 1);
}

#[test]
fn http_range_rejected() {
    let pki = TestPki::generate("localhost");
    let client = HttpsClient::new(&[&pki.ca_der], HttpsLimits::new(3, 160, 2000).unwrap()).unwrap();
    let range = ByteRange::new(3, 5).unwrap();
    let impostor = TestTlsServer::start(
        &TestPki::generate("localhost"),
        vec![TestHttpResponse::Partial {
            content_range: "bytes 3-5/9".into(),
            body: b"def".to_vec(),
        }],
    );
    let tls = NetUrl::parse_https(&format!(
        "https://localhost:{}/pack",
        impostor.addr().port()
    ))
    .unwrap();
    assert!(
        client
            .range_transport(impostor.addr(), &tls, 9)
            .unwrap()
            .fetch_range(&tls, range)
            .is_err()
    );
    assert_eq!(impostor.request_count(), 0);
    let url = NetUrl::parse_https_or_loopback_http("http://localhost:8000/x").unwrap();
    let other = NetUrl::parse_https("https://assets.test:8000/x").unwrap();
    let addr = "127.0.0.1:8000".parse().unwrap();
    assert!(
        client
            .range_transport("1.1.1.1:8000".parse().unwrap(), &url, 9)
            .is_err()
    );
    assert!(
        client
            .range_transport("127.0.0.1:9000".parse().unwrap(), &url, 9)
            .is_err()
    );
    assert!(client.range_transport(addr, &other, 9).is_err());
    let transport = client.range_transport(addr, &url, 9).unwrap();
    assert_eq!(
        transport.fetch_range(&other, range),
        Err(BlockError::InvalidRange)
    );
    assert_eq!(
        transport.fetch_range(&url, ByteRange::new(0, 3).unwrap()),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(
        transport.fetch_range(&url, ByteRange::new(8, 9).unwrap()),
        Err(BlockError::InvalidRange)
    );
    let good = "Content-Range: bytes 3-5/9\r\nContent-Length: 3";
    for (status, headers, body) in [
        ("200", good, "def"),
        ("302", good, "def"),
        ("0206", good, "def"),
        ("206", "Content-Length: 3", "def"),
        (
            "206",
            "Content-Range: bytes 3-5/8\r\nContent-Length: 3",
            "def",
        ),
        (
            "206",
            "Content-Range: bytes 2-4/9\r\nContent-Length: 3",
            "def",
        ),
        (
            "206",
            "Content-Range: bytes 3-5/9\r\nContent-Length: 999999999",
            "",
        ),
        ("206", good, "de"),
        ("206", good, "defg"),
    ] {
        let (url, addr, task) = local(format!(
            "HTTP/1.1 {status} Status\r\n{headers}\r\n\r\n{body}"
        ));
        assert!(
            client
                .range_transport(addr, &url, 9)
                .unwrap()
                .fetch_range(&url, range)
                .is_err()
        );
        task.join().unwrap();
    }
    for extra in [
        "Content-Length: 3",
        "Content-Range: bytes 3-5/9",
        "Transfer-Encoding: chunked",
        "Content-Encoding: gzip",
        "Content-Type: multipart/byteranges",
        "Content-Length : 3",
        &"X".repeat(200),
    ] {
        let (url, addr, task) = local(format!(
            "HTTP/1.1 206 Partial Content\r\n{good}\r\n{extra}\r\n\r\ndef"
        ));
        assert!(
            client
                .range_transport(addr, &url, 9)
                .unwrap()
                .fetch_range(&url, range)
                .is_err()
        );
        task.join().unwrap();
    }
}

#[test]
fn http_range_owned_cancel() {
    let pki = TestPki::generate("localhost");
    let server = TestTlsServer::start_ranges(&pki, b"abcdefghi".to_vec());
    let mut svc = HttpsService::with_limits(HttpsLimits::new(16, 512, 5000).unwrap()).unwrap();
    svc.add_trusted_ca_der(pki.ca_der).unwrap();

    let tls_url =
        NetUrl::parse_https(&format!("https://localhost:{}/pack", server.addr().port())).unwrap();
    let owned_tls = svc
        .range_transport(server.addr(), tls_url.clone(), 9)
        .unwrap();
    let r = ByteRange::new(3, 5).unwrap();
    assert_eq!(owned_tls.fetch_range(&tls_url, r).unwrap().body, b"def");
    assert_eq!(server.served_ranges(), vec![(3, 5)]);

    let (plain_url, plain_addr, plain_task) = local(
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/9\r\nContent-Length: 3\r\n\r\ndef"
            .into(),
    );
    let owned_http = svc
        .range_transport(plain_addr, plain_url.clone(), 9)
        .unwrap();
    assert_eq!(owned_http.fetch_range(&plain_url, r).unwrap().body, b"def");
    plain_task.join().unwrap();

    // Cancelación cooperativa rápida frente a un servidor TCP local colgado.
    let hang = TcpListener::bind("127.0.0.1:0").unwrap();
    let hang_addr = hang.local_addr().unwrap();
    let accepted = Arc::new(AtomicBool::new(false));
    let accepted_c = Arc::clone(&accepted);
    let hang_task = thread::spawn(move || {
        let (mut sock, _) = hang.accept().unwrap();
        accepted_c.store(true, Ordering::Release);
        let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 256];
        while let Ok(n) = sock.read(&mut buf) {
            if n == 0 {
                break;
            }
        }
    });
    let hang_url =
        NetUrl::parse_https_or_loopback_http(&format!("http://{hang_addr}/hang.bao")).unwrap();
    let owned_hang = Arc::new(svc.range_transport(hang_addr, hang_url.clone(), 9).unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let owned_c = Arc::clone(&owned_hang);
    let cancel_c = Arc::clone(&cancel);
    let url_c = hang_url.clone();
    let client_task = thread::spawn(move || owned_c.fetch_range_cancellable(&url_c, r, &cancel_c));

    let deadline = Instant::now() + Duration::from_secs(2);
    while !accepted.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    let start = Instant::now();
    cancel.store(true, Ordering::Release);
    assert_eq!(client_task.join().unwrap(), Err(BlockError::Cancelled));
    assert!(start.elapsed() < Duration::from_millis(500));
    hang_task.join().unwrap();
}

fn read_http_req(stream: &mut impl Read) -> Option<String> {
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) => return None,
            Ok(_) => {
                request.push(byte[0]);
                assert!(request.len() < 1024);
            }
            Err(_) => return None,
        }
    }
    String::from_utf8(request).ok()
}

#[test]
fn http_range_keep_alive_reuses_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let data = b"abcdefghi".to_vec();
    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        accepts_srv.fetch_add(1, Ordering::Release);
        sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        for (start, end) in [(0usize, 2usize), (3, 5), (6, 8)] {
            let req = read_http_req(&mut sock).expect("expected request on reused socket");
            assert!(req.contains(&format!("\r\nRange: bytes={start}-{end}\r\n")));
            assert!(
                req.to_ascii_lowercase()
                    .contains("\r\nconnection: keep-alive\r\n")
            );
            let slice = &data[start..=end];
            let resp = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/9\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                slice.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.write_all(slice).unwrap();
            sock.flush().unwrap();
        }
    });

    let svc = HttpsService::with_limits(HttpsLimits::new(16, 512, 2000).unwrap()).unwrap();
    let url = NetUrl::parse_https_or_loopback_http(&format!("http://{addr}/pack.bao")).unwrap();
    let transport = svc.range_transport(addr, url.clone(), 9).unwrap();
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(0, 2).unwrap())
            .unwrap()
            .body,
        b"abc"
    );
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(3, 5).unwrap())
            .unwrap()
            .body,
        b"def"
    );
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(6, 8).unwrap())
            .unwrap()
            .body,
        b"ghi"
    );
    server.join().unwrap();
    assert_eq!(accepts.load(Ordering::Acquire), 1);
}

#[test]
fn http_range_keep_alive_retries_stale_connection_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let server = thread::spawn(move || {
        // Conexión 1: responde keep-alive pero cierra el socket inmediatamente después.
        {
            let (mut sock, _) = listener.accept().unwrap();
            accepts_srv.fetch_add(1, Ordering::Release);
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = read_http_req(&mut sock).unwrap();
            assert!(req.contains("\r\nRange: bytes=0-2\r\n"));
            sock.write_all(
                b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-2/9\r\nContent-Length: 3\r\nConnection: keep-alive\r\n\r\nabc",
            )
            .unwrap();
            sock.flush().unwrap();
            drop(sock);
        }
        // Conexión 2: el cliente debe descartar el socket muerto y reintentar una sola vez.
        {
            let (mut sock, _) = listener.accept().unwrap();
            accepts_srv.fetch_add(1, Ordering::Release);
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = read_http_req(&mut sock).unwrap();
            assert!(req.contains("\r\nRange: bytes=3-5\r\n"));
            sock.write_all(
                b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/9\r\nContent-Length: 3\r\nConnection: close\r\n\r\ndef",
            )
            .unwrap();
            sock.flush().unwrap();
        }
    });

    let svc = HttpsService::with_limits(HttpsLimits::new(16, 512, 2000).unwrap()).unwrap();
    let url = NetUrl::parse_https_or_loopback_http(&format!("http://{addr}/pack.bao")).unwrap();
    let transport = svc.range_transport(addr, url.clone(), 9).unwrap();
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(0, 2).unwrap())
            .unwrap()
            .body,
        b"abc"
    );
    // Pequeña espera para asegurar que el FIN del servidor llegue al kernel.
    thread::sleep(Duration::from_millis(20));
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(3, 5).unwrap())
            .unwrap()
            .body,
        b"def"
    );
    server.join().unwrap();
    assert_eq!(accepts.load(Ordering::Acquire), 2);
}

#[test]
fn http_range_keep_alive_honors_connection_close() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let server = thread::spawn(move || {
        for (start, end, body) in [(0usize, 2usize, b"abc"), (3, 5, b"def")] {
            let (mut sock, _) = listener.accept().unwrap();
            accepts_srv.fetch_add(1, Ordering::Release);
            sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = read_http_req(&mut sock).unwrap();
            assert!(req.contains(&format!("\r\nRange: bytes={start}-{end}\r\n")));
            let resp = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/9\r\nContent-Length: 3\r\nConnection: close\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.write_all(body).unwrap();
            sock.flush().unwrap();
        }
    });

    let svc = HttpsService::with_limits(HttpsLimits::new(16, 512, 2000).unwrap()).unwrap();
    let url = NetUrl::parse_https_or_loopback_http(&format!("http://{addr}/pack.bao")).unwrap();
    let transport = svc.range_transport(addr, url.clone(), 9).unwrap();
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(0, 2).unwrap())
            .unwrap()
            .body,
        b"abc"
    );
    assert_eq!(
        transport
            .fetch_range(&url, ByteRange::new(3, 5).unwrap())
            .unwrap()
            .body,
        b"def"
    );
    server.join().unwrap();
    assert_eq!(accepts.load(Ordering::Acquire), 2);
}
