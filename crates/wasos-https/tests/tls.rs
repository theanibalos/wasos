use wasos_https::HttpsClient;
use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
use wasos_protocol::{HttpsError, HttpsLimits, NetUrl};

#[test]
fn https_tls_download() {
    let pki = TestPki::generate("app.example");
    let payload = b"\0asm\x01\x00\x00\x00hello-tls".to_vec();
    let server = TestTlsServer::start(
        &pki,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: payload.clone(),
        }],
    );

    let client = HttpsClient::new(&[&pki.ca_der], HttpsLimits::default()).unwrap();
    let url = NetUrl::parse_https(&format!(
        "https://app.example:{}/mod.wasm",
        server.addr().port()
    ))
    .unwrap();
    let res = client.download(server.addr(), &url).unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(res.content_type.as_deref(), Some("application/wasm"));
    assert_eq!(res.body, payload);
    assert_eq!(server.request_count(), 1);
}

#[test]
fn https_tls_reject() {
    let pki_trusted = TestPki::generate("app.example");
    let pki_untrusted = TestPki::generate("app.example");
    let pki_wrong_name = TestPki::generate("wrong.example");

    // 1. CA no confiable.
    let srv_untrusted = TestTlsServer::start(
        &pki_untrusted,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"\0asm".to_vec(),
        }],
    );
    let client = HttpsClient::new(&[&pki_trusted.ca_der], HttpsLimits::default()).unwrap();
    let url = NetUrl::parse_https(&format!(
        "https://app.example:{}/mod.wasm",
        srv_untrusted.addr().port()
    ))
    .unwrap();
    assert_eq!(
        client.download(srv_untrusted.addr(), &url),
        Err(HttpsError::InvalidCertificate)
    );

    // 2. SAN / SNI equivocado aunque la CA sea confiable.
    let srv_wrong_name = TestTlsServer::start(
        &pki_wrong_name,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: b"\0asm".to_vec(),
        }],
    );
    let client_wrong = HttpsClient::new(&[&pki_wrong_name.ca_der], HttpsLimits::default()).unwrap();
    let url_wrong = NetUrl::parse_https(&format!(
        "https://app.example:{}/mod.wasm",
        srv_wrong_name.addr().port()
    ))
    .unwrap();
    assert_eq!(
        client_wrong.download(srv_wrong_name.addr(), &url_wrong),
        Err(HttpsError::InvalidCertificate)
    );

    // 3. Tamaño declarado excesivo rechazado antes de reservar cuerpo.
    let srv_oversized = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::OversizedDeclared { declared_len: 1024 }],
    );
    let tiny_client = HttpsClient::new(
        &[&pki_trusted.ca_der],
        HttpsLimits::new(64, 4096, 5_000).unwrap(),
    )
    .unwrap();
    let url_oversized = NetUrl::parse_https(&format!(
        "https://app.example:{}/big.wasm",
        srv_oversized.addr().port()
    ))
    .unwrap();
    assert_eq!(
        tiny_client.download(srv_oversized.addr(), &url_oversized),
        Err(HttpsError::TooLarge)
    );

    // 4. Descarga truncada (EOF prematuro sin close_notify ni completar Content-Length).
    let srv_trunc = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::Truncated {
            declared_len: 512,
            partial_body: vec![0xAB; 64],
        }],
    );
    let url_trunc = NetUrl::parse_https(&format!(
        "https://app.example:{}/trunc.wasm",
        srv_trunc.addr().port()
    ))
    .unwrap();
    assert_eq!(
        client.download(srv_trunc.addr(), &url_trunc),
        Err(HttpsError::IncompleteDownload)
    );

    // 5. Estado HTTP != 200.
    let srv_404 = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::Status {
            status: 404,
            location: None,
            body: b"not found".to_vec(),
        }],
    );
    let url_404 = NetUrl::parse_https(&format!(
        "https://app.example:{}/missing.wasm",
        srv_404.addr().port()
    ))
    .unwrap();
    assert_eq!(
        client.download(srv_404.addr(), &url_404),
        Err(HttpsError::HttpStatus(404))
    );
}
