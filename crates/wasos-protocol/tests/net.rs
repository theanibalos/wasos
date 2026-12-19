use wasos_protocol::{
    DnsResolver, NetError, NetLimits, NetMethod, NetRequest, NetResponse, NetTransport, NetUrl,
    RequestKind, ShellError, VerifiedOrigin,
};

#[test]
fn net_types() {
    let u1 = NetUrl::parse_https("https://example.com/app.wasm?v=1").unwrap();
    assert_eq!(u1.host(), "example.com");
    assert_eq!(u1.port(), 443);
    assert_eq!(u1.path_and_query(), "/app.wasm?v=1");
    assert_eq!(u1.origin_key(), ("example.com".to_owned(), 443));

    let u2 = NetUrl::parse_https("https://Example.COM:8443#sec").unwrap();
    assert_eq!(u2.host(), "example.com");
    assert_eq!(u2.port(), 8443);
    assert_eq!(u2.path_and_query(), "/");

    let u3 = NetUrl::parse_https("https://[2606:2800:220:1::1]:443/a").unwrap();
    assert_eq!(u3.host(), "2606:2800:220:1::1");
    assert_eq!(u3.port(), 443);
    assert_eq!(u3.path_and_query(), "/a");

    let req = NetRequest {
        url: u1,
        method: NetMethod::Get,
        kind: RequestKind::HostNavigation,
    };
    assert_eq!(req.kind, RequestKind::HostNavigation);

    let resp = NetResponse {
        status: 200,
        location: None,
        body: vec![1, 2, 3],
    };
    assert_eq!(resp.status, 200);

    let defaults = NetLimits::default();
    assert_eq!(defaults.max_response_bytes, 2 * 1024 * 1024);
    assert_eq!(defaults.max_redirects, 5);
    assert_eq!(defaults.max_grants_per_session, 16);

    let custom = NetLimits::new(1024, 0, 4).unwrap();
    assert_eq!(custom.max_response_bytes, 1024);
    assert_eq!(custom.max_redirects, 0);
    assert_eq!(custom.max_grants_per_session, 4);

    fn _assert_traits<R: DnsResolver, T: NetTransport>() {}
}

#[test]
fn malformed_url() {
    assert_eq!(
        NetUrl::parse_https("http://example.com/"),
        Err(NetError::UnsupportedScheme)
    );
    assert_eq!(
        NetUrl::parse_https("file:///etc/passwd"),
        Err(NetError::UnsupportedScheme)
    );
    for bad in [
        "",
        "not-a-url",
        "https://user:pass@example.com/",
        "https://example.com:0/",
        "https://example.com:99999/",
        "https://example.com/\r\nX-Inject: 1",
        "https://b\u{0430}nk.example/",
        "https:///",
        "https://example.com\\path",
    ] {
        assert_eq!(
            NetUrl::parse_https(bad),
            Err(NetError::InvalidUrl),
            "debe rechazar {bad:?}"
        );
    }

    assert_eq!(NetLimits::new(0, 5, 16), Err(NetError::InvalidLimits));
    assert_eq!(NetLimits::new(1024, 5, 0), Err(NetError::InvalidLimits));
}

#[test]
fn loopback_http_dev_types() {
    let u_loc = NetUrl::parse_https_or_loopback_http("http://localhost:8080/index.wasm").unwrap();
    assert!(u_loc.is_plain_loopback());
    assert_eq!(u_loc.host(), "localhost");
    assert_eq!(u_loc.port(), 8080);

    let u_ip = NetUrl::parse_https_or_loopback_http("http://127.0.0.1/paddle.wasm").unwrap();
    assert!(u_ip.is_plain_loopback());
    assert_eq!(u_ip.port(), 80);

    let o1 = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let o2 = VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).unwrap();
    assert_ne!(o1, o2);
    assert_eq!(o1.as_str(), "http://localhost:8080");

    for bad in [
        "http://evil.com/a.wasm",
        "http://apps.wasos.local/a.wasm",
        "http://192.168.1.1/a.wasm",
        "http://10.0.0.1/a.wasm",
    ] {
        assert_eq!(
            NetUrl::parse_https_or_loopback_http(bad),
            Err(NetError::UnsupportedScheme),
            "{bad} no es loopback HTTP permitido"
        );
    }
    assert_eq!(
        VerifiedOrigin::http_loopback("evil.com", None),
        Err(ShellError::InvalidOrigin)
    );
}
