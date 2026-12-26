use std::collections::BTreeMap;
use wasos_https::HttpsService;
use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
use wasos_protocol::{HttpsError, NetUrl, SessionId};

#[test]
fn https_pem_roots() {
    let pki = TestPki::generate("apps.wasos.local");
    let server = TestTlsServer::start(
        &pki,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"\0asm\x01\0\0\0".to_vec(),
        }],
    );

    let mut svc = HttpsService::new();
    let count = svc.add_system_root_cas_from_pem(&pki.ca_pem).unwrap();
    assert_eq!(count, 1);
    assert_eq!(svc.trusted_ca_count(), 1);
    assert_eq!(
        svc.add_system_root_cas_from_pem(b"not-a-pem"),
        Err(HttpsError::InvalidCertificate)
    );

    let url = NetUrl::parse_https(&format!(
        "https://apps.wasos.local:{}/app.wasm",
        server.addr().port()
    ))
    .unwrap();
    let dl = svc.download(SessionId(1), server.addr(), &url).unwrap();
    assert_eq!(dl.body, b"\0asm\x01\0\0\0");
}

#[test]
fn https_router_routes() {
    let pki = TestPki::generate("apps.wasos.local");
    let mut routes = BTreeMap::new();
    routes.insert(
        "/canvas.wasm".to_owned(),
        TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"canvas".to_vec(),
        },
    );
    routes.insert(
        "/paddle.wasm".to_owned(),
        TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"paddle".to_vec(),
        },
    );
    let server = TestTlsServer::start_router(&pki, routes);

    let mut svc = HttpsService::new();
    svc.add_trusted_ca_der(pki.ca_der.clone()).unwrap();

    let port = server.addr().port();
    let canvas_url =
        NetUrl::parse_https(&format!("https://apps.wasos.local:{port}/canvas.wasm")).unwrap();
    let paddle_url =
        NetUrl::parse_https(&format!("https://apps.wasos.local:{port}/paddle.wasm")).unwrap();
    let missing_url =
        NetUrl::parse_https(&format!("https://apps.wasos.local:{port}/missing.wasm")).unwrap();

    assert_eq!(
        svc.download(SessionId(1), server.addr(), &canvas_url)
            .unwrap()
            .body,
        b"canvas"
    );
    assert_eq!(
        svc.download(SessionId(1), server.addr(), &paddle_url)
            .unwrap()
            .body,
        b"paddle"
    );
    assert_eq!(
        svc.download(SessionId(1), server.addr(), &missing_url),
        Err(HttpsError::HttpStatus(404))
    );
    assert_eq!(server.request_count(), 3);
}
