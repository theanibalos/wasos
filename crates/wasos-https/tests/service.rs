use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
use wasos_https::{HTTPS_PROVIDER_ID, HttpsClient, HttpsService};
use wasos_protocol::{
    HttpsError, HttpsLimits, NetMethod, NetRequest, NetTransport, NetUrl, Provider, RequestKind,
    SessionId,
};

#[test]
fn https_service_lifecycle() {
    assert_eq!(HTTPS_PROVIDER_ID, 11);

    let pki = TestPki::generate("svc.example");
    let server = TestTlsServer::start(
        &pki,
        vec![
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: b"\0asm-one".to_vec(),
            },
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: b"\0asm-two".to_vec(),
            },
            TestHttpResponse::Ok {
                content_type: "application/octet-stream".to_owned(),
                body: b"via-net-transport".to_vec(),
            },
        ],
    );

    let mut svc = HttpsService::new();
    assert_eq!(svc.id(), 11);
    svc.add_trusted_ca_der(pki.ca_der.clone()).unwrap();
    assert_eq!(svc.trusted_ca_count(), 1);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let url = NetUrl::parse_https(&format!(
        "https://svc.example:{}/a.wasm",
        server.addr().port()
    ))
    .unwrap();

    assert_eq!(
        svc.download(s1, server.addr(), &url).unwrap().body,
        b"\0asm-one"
    );
    assert_eq!(
        svc.download(s2, server.addr(), &url).unwrap().body,
        b"\0asm-two"
    );
    assert_eq!(svc.session_ok(s1), 1);
    assert_eq!(svc.session_ok(s2), 1);
    assert_eq!(svc.total_ok(), 2);

    svc.close_session(s1);
    svc.close_session(s1);
    assert_eq!(svc.session_ok(s1), 0);
    assert_eq!(svc.session_ok(s2), 1);
    assert_eq!(svc.total_ok(), 1);

    let client = HttpsClient::new(&[&pki.ca_der], HttpsLimits::default()).unwrap();
    let transport: &dyn NetTransport = &client;
    let net_resp = transport
        .send(
            server.addr(),
            &NetRequest {
                url,
                method: NetMethod::Get,
                kind: RequestKind::HostNavigation,
            },
        )
        .unwrap();
    assert_eq!(net_resp.status, 200);
    assert_eq!(net_resp.body, b"via-net-transport");

    svc.stop();
    assert_eq!(svc.trusted_ca_count(), 0);
    assert_eq!(svc.total_ok(), 0);
    assert_eq!(svc.total_rejected(), 0);
}

#[test]
fn https_incomplete_reject() {
    let pki_good = TestPki::generate("app.example");
    let pki_wrong = TestPki::generate("wrong.example");
    let mut svc = HttpsService::with_limits(HttpsLimits::new(128, 4096, 5_000).unwrap()).unwrap();

    assert_eq!(
        svc.add_trusted_ca_der(b"not-a-der-cert".to_vec()),
        Err(HttpsError::InvalidCertificate)
    );
    svc.add_trusted_ca_der(pki_good.ca_der.clone()).unwrap();
    svc.add_trusted_ca_der(pki_wrong.ca_der.clone()).unwrap();

    let s1 = SessionId(10);
    let s2 = SessionId(20);

    let srv_bad = TestTlsServer::start(
        &pki_good,
        vec![
            TestHttpResponse::Truncated {
                declared_len: 100,
                partial_body: vec![1, 2, 3],
            },
            TestHttpResponse::OversizedDeclared { declared_len: 512 },
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: b"\0asm-healthy".to_vec(),
            },
        ],
    );
    let url_good = NetUrl::parse_https(&format!(
        "https://app.example:{}/mod.wasm",
        srv_bad.addr().port()
    ))
    .unwrap();

    assert_eq!(
        svc.download(s1, srv_bad.addr(), &url_good),
        Err(HttpsError::IncompleteDownload)
    );
    assert_eq!(
        svc.download(s1, srv_bad.addr(), &url_good),
        Err(HttpsError::TooLarge)
    );

    let srv_wrong = TestTlsServer::start(
        &pki_wrong,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"\0asm".to_vec(),
        }],
    );
    let url_wrong = NetUrl::parse_https(&format!(
        "https://app.example:{}/mod.wasm",
        srv_wrong.addr().port()
    ))
    .unwrap();
    assert_eq!(
        svc.download(s1, srv_wrong.addr(), &url_wrong),
        Err(HttpsError::InvalidCertificate)
    );

    assert_eq!(svc.session_rejected(s1), 3);
    assert_eq!(svc.total_rejected(), 3);
    assert_eq!(svc.session_ok(s2), 0);

    // La sesión s2 descarga limpiamente tras los rechazos sufridos por s1.
    assert_eq!(
        svc.download(s2, srv_bad.addr(), &url_good).unwrap().body,
        b"\0asm-healthy"
    );
    assert_eq!(svc.session_ok(s2), 1);
    assert_eq!(svc.session_rejected(s2), 0);
}
