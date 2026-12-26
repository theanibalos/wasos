use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use wasos_protocol::{
    FETCH_MAX_BODY_BYTES, FETCH_MAX_HEADER_NAME_BYTES, FETCH_MAX_HEADER_VALUE_BYTES,
    FETCH_MAX_HEADERS, FETCH_MAX_INFLIGHT_PER_SESSION, FETCH_MAX_INFLIGHT_TOTAL,
    FETCH_MAX_TIMEOUT_MS, FETCH_MAX_URL_BYTES, FetchBridge, FetchError, FetchHeader, FetchLimits,
    FetchMethod, FetchOriginPolicy, FetchPoll, FetchRequest, FetchRequestId, FetchResponseMeta,
    FetchStats, NetUrl, SessionId, VerifiedOrigin,
};

struct MockFetchBridge {
    next_id: u64,
    cancelled: Vec<(SessionId, FetchRequestId)>,
}

impl FetchBridge for MockFetchBridge {
    fn start_fetch(
        &mut self,
        _session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        req.validate(&FetchLimits::default())?;
        let id = self.next_id;
        self.next_id += 1;
        Ok(FetchRequestId(id))
    }

    fn poll_fetch(
        &mut self,
        _session: SessionId,
        request: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        if !request.is_valid() {
            return Err(FetchError::NotFound);
        }
        let payload = b"ok".to_vec();
        if payload.len() > max_len {
            return Err(FetchError::ResponseTooLarge);
        }
        Ok(FetchPoll::Ready {
            status: 200,
            content_type: Some("text/plain".to_owned()),
            body: payload,
        })
    }

    fn cancel_fetch(
        &mut self,
        session: SessionId,
        request: FetchRequestId,
    ) -> Result<bool, FetchError> {
        if !request.is_valid() {
            return Ok(false);
        }
        self.cancelled.push((session, request));
        Ok(true)
    }
}

#[test]
fn fetch_contract_valid() {
    assert!(!FetchRequestId(0).is_valid());
    assert!(FetchRequestId(1).is_valid());

    for (raw, expected, allows_body, text) in [
        (1, FetchMethod::Get, false, "GET"),
        (2, FetchMethod::Head, false, "HEAD"),
        (3, FetchMethod::Post, true, "POST"),
        (4, FetchMethod::Put, true, "PUT"),
        (5, FetchMethod::Delete, true, "DELETE"),
    ] {
        assert_eq!(FetchMethod::from_u32(raw), Some(expected));
        assert_eq!(expected.to_u32(), raw);
        assert_eq!(expected.allows_body(), allows_body);
        assert_eq!(expected.as_http_str(), text);
    }

    let limits = FetchLimits::default();
    assert_eq!(
        FetchLimits::new(
            limits.max_url_bytes,
            limits.max_headers,
            limits.max_header_name_bytes,
            limits.max_header_value_bytes,
            limits.max_request_body_bytes,
            limits.max_response_body_bytes,
            limits.max_inflight_per_session,
            limits.max_inflight_total,
            limits.timeout_ms,
        ),
        Ok(limits)
    );

    let accept = FetchHeader::new("Accept", "application/json", &limits).unwrap();
    let content_type =
        FetchHeader::new("Content-Type", "application/json; charset=utf-8", &limits).unwrap();
    let custom = FetchHeader::new("X-App-Request", "abc-123", &limits).unwrap();
    assert_eq!(accept.name(), "Accept");
    assert_eq!(accept.value(), "application/json");
    assert_eq!(custom.name(), "X-App-Request");

    let https_origin = VerifiedOrigin::https("app.example", None).unwrap();
    let resolved_rel = FetchOriginPolicy::resolve_url("/api/items?page=2", &https_origin).unwrap();
    assert_eq!(resolved_rel.host(), "app.example");
    assert_eq!(resolved_rel.port(), 443);
    assert_eq!(resolved_rel.path_and_query(), "/api/items?page=2");

    let explicit_default_port = NetUrl::parse_https("https://app.example:443/v1").unwrap();
    let grants = BTreeSet::new();
    assert!(FetchOriginPolicy::authorize(&https_origin, &grants, &resolved_rel).is_ok());
    assert!(FetchOriginPolicy::authorize(&https_origin, &grants, &explicit_default_port).is_ok());
    assert!(FetchOriginPolicy::is_same_origin(
        &https_origin,
        &resolved_rel
    ));
    assert!(FetchOriginPolicy::is_same_origin(
        &https_origin,
        &explicit_default_port
    ));

    let custom_port_origin = VerifiedOrigin::https("app.example", Some(8443)).unwrap();
    let custom_port_url = NetUrl::parse_https("https://app.example:8443/stream").unwrap();
    assert!(FetchOriginPolicy::authorize(&custom_port_origin, &grants, &custom_port_url).is_ok());

    let loopback_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).unwrap();
    let loopback_rel = FetchOriginPolicy::resolve_url("/status", &loopback_origin).unwrap();
    assert!(loopback_rel.is_plain_loopback());
    assert!(FetchOriginPolicy::authorize(&loopback_origin, &grants, &loopback_rel).is_ok());
    assert!(
        FetchOriginPolicy::validate_resolved_ips(
            &loopback_origin,
            &loopback_rel,
            &[IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
        )
        .is_ok()
    );

    let mut granted = BTreeSet::new();
    granted.insert(("api.example".to_owned(), 443u16));
    let cross_origin = NetUrl::parse_https("https://api.example/v2/data").unwrap();
    assert!(!FetchOriginPolicy::is_same_origin(
        &https_origin,
        &cross_origin
    ));
    assert!(FetchOriginPolicy::authorize(&https_origin, &granted, &cross_origin).is_ok());
    assert!(
        FetchOriginPolicy::validate_resolved_ips(
            &https_origin,
            &cross_origin,
            &[
                IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                IpAddr::V6(
                    "2606:2800:220:1:248:1893:25c8:1946"
                        .parse::<Ipv6Addr>()
                        .unwrap()
                ),
            ],
        )
        .is_ok()
    );

    let get_req = FetchRequest::new(resolved_rel, FetchMethod::Get, vec![accept], Vec::new());
    assert!(get_req.validate(&limits).is_ok());

    let post_req = FetchRequest::new(
        cross_origin,
        FetchMethod::Post,
        vec![content_type, custom],
        br#"{"hello":"world"}"#.to_vec(),
    );
    assert!(post_req.validate(&limits).is_ok());

    let meta =
        FetchResponseMeta::new(201, Some("application/json".to_owned()), 17, &limits).unwrap();
    let encoded = meta.encode().unwrap();
    let decoded = FetchResponseMeta::decode(&encoded, &limits).unwrap();
    assert_eq!(decoded, meta);

    let meta_no_ct = FetchResponseMeta::new(204, None, 0, &limits).unwrap();
    let enc_no_ct = meta_no_ct.encode().unwrap();
    assert_eq!(
        FetchResponseMeta::decode(&enc_no_ct, &limits).unwrap(),
        meta_no_ct
    );

    let stats = FetchStats::default();
    assert_eq!(stats.inflight_requests, 0);
    assert_eq!(stats.reserved_bytes, 0);
    assert_eq!(stats.total_completed, 0);
    assert_eq!(stats.total_failed, 0);

    let mut bridge = MockFetchBridge {
        next_id: 1,
        cancelled: Vec::new(),
    };
    let req_id = bridge.start_fetch(SessionId(7), post_req).unwrap();
    assert_eq!(req_id, FetchRequestId(1));
    assert_eq!(
        bridge.poll_fetch(SessionId(7), req_id, 64),
        Ok(FetchPoll::Ready {
            status: 200,
            content_type: Some("text/plain".to_owned()),
            body: b"ok".to_vec(),
        })
    );
    assert_eq!(bridge.cancel_fetch(SessionId(7), req_id), Ok(true));
    assert_eq!(bridge.cancelled, vec![(SessionId(7), req_id)]);
}

#[test]
fn malformed_fetch_and_origin_bypass() {
    let limits = FetchLimits::default();

    for raw in [0, 6, 99, u32::MAX] {
        assert_eq!(FetchMethod::from_u32(raw), None);
    }

    assert_eq!(
        FetchLimits::new(0, 1, 1, 1, 1, 1, 1, 1, 1),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(FETCH_MAX_URL_BYTES + 1, 1, 1, 1, 1, 1, 1, 1, 1),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, FETCH_MAX_HEADERS + 1, 16, 16, 64, 64, 1, 1, 100),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(
            128,
            1,
            FETCH_MAX_HEADER_NAME_BYTES + 1,
            16,
            64,
            64,
            1,
            1,
            100
        ),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(
            128,
            1,
            16,
            FETCH_MAX_HEADER_VALUE_BYTES + 1,
            64,
            64,
            1,
            1,
            100
        ),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, FETCH_MAX_BODY_BYTES + 1, 64, 1, 1, 100),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, 64, FETCH_MAX_BODY_BYTES + 1, 1, 1, 100),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, 64, 64, 4, 2, 100),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(
            128,
            1,
            16,
            16,
            64,
            64,
            FETCH_MAX_INFLIGHT_PER_SESSION + 1,
            FETCH_MAX_INFLIGHT_TOTAL,
            100
        ),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, 64, 64, 1, FETCH_MAX_INFLIGHT_TOTAL + 1, 100),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, 64, 64, 1, 1, 0),
        Err(FetchError::InvalidLimits)
    );
    assert_eq!(
        FetchLimits::new(128, 1, 16, 16, 64, 64, 1, 1, FETCH_MAX_TIMEOUT_MS + 1),
        Err(FetchError::InvalidLimits)
    );

    for bad_header in [
        ("", "v"),
        ("Bad Header", "v"),
        ("Bad:Name", "v"),
        ("Bad\r\nName", "v"),
        ("X-Test", "line1\r\nInjected: evil"),
        ("X-Test", "val\0nul"),
        ("X-Test", "bidi\u{202E}txt"),
    ] {
        assert_eq!(
            FetchHeader::new(bad_header.0, bad_header.1, &limits),
            Err(FetchError::InvalidHeader),
            "expected InvalidHeader for {bad_header:?}"
        );
    }

    let long_name = "X".repeat(limits.max_header_name_bytes + 1);
    let long_val = "v".repeat(limits.max_header_value_bytes + 1);
    assert_eq!(
        FetchHeader::new(&long_name, "ok", &limits),
        Err(FetchError::InvalidHeader)
    );
    assert_eq!(
        FetchHeader::new("X-Ok", &long_val, &limits),
        Err(FetchError::InvalidHeader)
    );

    for forbidden in [
        "Host",
        "host",
        "Content-Length",
        "Transfer-Encoding",
        "Connection",
        "Keep-Alive",
        "Upgrade",
        "Cookie",
        "Set-Cookie",
        "Origin",
        "Referer",
        "Proxy-Authorization",
        "Proxy-Connection",
        "Sec-Fetch-Site",
        "Sec-WebSocket-Key",
        "TE",
        "Trailer",
    ] {
        assert_eq!(
            FetchHeader::new(forbidden, "value", &limits),
            Err(FetchError::ForbiddenHeader),
            "expected ForbiddenHeader for {forbidden}"
        );
    }

    let url = NetUrl::parse_https("https://app.example/data").unwrap();
    for method in [FetchMethod::Get, FetchMethod::Head] {
        let req = FetchRequest::new(url.clone(), method, Vec::new(), b"body".to_vec());
        assert_eq!(req.validate(&limits), Err(FetchError::BodyNotAllowed));
    }

    let big_body = vec![0u8; limits.max_request_body_bytes + 1];
    let too_big = FetchRequest::new(url.clone(), FetchMethod::Post, Vec::new(), big_body);
    assert_eq!(too_big.validate(&limits), Err(FetchError::RequestTooLarge));

    let too_many_headers: Vec<FetchHeader> = (0..=limits.max_headers)
        .map(|i| FetchHeader::new(&format!("X-H-{i}"), "1", &limits).unwrap())
        .collect();
    let hdr_flood = FetchRequest::new(url.clone(), FetchMethod::Get, too_many_headers, Vec::new());
    assert_eq!(hdr_flood.validate(&limits), Err(FetchError::QuotaExceeded));

    let long_path = format!("https://app.example/{}", "a".repeat(limits.max_url_bytes));
    let long_url = NetUrl::parse_https(&long_path).unwrap();
    let long_req = FetchRequest::new(long_url, FetchMethod::Get, Vec::new(), Vec::new());
    assert_eq!(long_req.validate(&limits), Err(FetchError::InvalidUrl));

    let https_origin = VerifiedOrigin::https("app.example", None).unwrap();
    let no_grants = BTreeSet::new();
    let other_origin = NetUrl::parse_https("https://evil.example/steal").unwrap();
    assert_eq!(
        FetchOriginPolicy::authorize(&https_origin, &no_grants, &other_origin),
        Err(FetchError::UnauthorizedOrigin)
    );
    let diff_port = NetUrl::parse_https("https://app.example:8443/api").unwrap();
    assert_eq!(
        FetchOriginPolicy::authorize(&https_origin, &no_grants, &diff_port),
        Err(FetchError::UnauthorizedOrigin)
    );

    let downgrade_loopback =
        NetUrl::parse_https_or_loopback_http("http://127.0.0.1:8080/secret").unwrap();
    assert_eq!(
        FetchOriginPolicy::authorize(&https_origin, &no_grants, &downgrade_loopback),
        Err(FetchError::UnauthorizedOrigin)
    );

    let mut bad_loopback_grant = BTreeSet::new();
    bad_loopback_grant.insert(("127.0.0.1".to_owned(), 8080u16));
    assert_eq!(
        FetchOriginPolicy::authorize(&https_origin, &bad_loopback_grant, &downgrade_loopback),
        Err(FetchError::UnauthorizedOrigin)
    );

    let local_origin = VerifiedOrigin::local("tool.wasm").unwrap();
    assert_eq!(
        FetchOriginPolicy::resolve_url("/api", &local_origin),
        Err(FetchError::UnauthorizedOrigin)
    );
    assert_eq!(
        FetchOriginPolicy::authorize(&local_origin, &no_grants, &url),
        Err(FetchError::UnauthorizedOrigin)
    );
    assert_eq!(
        FetchOriginPolicy::authorize(&local_origin, &bad_loopback_grant, &downgrade_loopback),
        Err(FetchError::UnauthorizedOrigin)
    );

    for bad_ip_url in [
        "https://127.0.0.1/admin",
        "https://10.0.0.1/internal",
        "https://169.254.169.254/latest/meta-data",
        "https://192.168.1.1/router",
        "https://[::1]/admin",
        "https://[::ffff:127.0.0.1]/admin",
        "https://[fc00::1]/internal",
    ] {
        let parsed = NetUrl::parse_https(bad_ip_url).unwrap();
        let mut grants = BTreeSet::new();
        grants.insert((parsed.host().to_owned(), parsed.port()));
        assert_eq!(
            FetchOriginPolicy::authorize(&https_origin, &grants, &parsed),
            Err(FetchError::BlockedDestination),
            "expected BlockedDestination for {bad_ip_url}"
        );
    }

    assert_eq!(
        FetchOriginPolicy::validate_resolved_ips(&https_origin, &url, &[]),
        Err(FetchError::BlockedDestination)
    );
    assert_eq!(
        FetchOriginPolicy::validate_resolved_ips(
            &https_origin,
            &url,
            &[
                IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
            ],
        ),
        Err(FetchError::BlockedDestination)
    );
    assert_eq!(
        FetchOriginPolicy::validate_resolved_ips(
            &https_origin,
            &url,
            &[IpAddr::V6(
                "::ffff:169.254.169.254".parse::<Ipv6Addr>().unwrap()
            )],
        ),
        Err(FetchError::BlockedDestination)
    );

    for bad_url in [
        "https://user:pass@app.example/a",
        "http://evil.example/a",
        "file:///etc/passwd",
        "ws://app.example/live",
        "data:text/plain,hi",
        "https://app.example/a\\b",
    ] {
        assert_eq!(
            FetchOriginPolicy::resolve_url(bad_url, &https_origin),
            Err(FetchError::InvalidUrl),
            "expected InvalidUrl for {bad_url}"
        );
    }

    assert_eq!(
        FetchResponseMeta::new(99, None, 0, &limits),
        Err(FetchError::InvalidResponseMeta)
    );
    assert_eq!(
        FetchResponseMeta::new(600, None, 0, &limits),
        Err(FetchError::InvalidResponseMeta)
    );
    assert_eq!(
        FetchResponseMeta::new(
            200,
            None,
            (limits.max_response_body_bytes + 1) as u64,
            &limits
        ),
        Err(FetchError::ResponseTooLarge)
    );
    assert_eq!(
        FetchResponseMeta::new(200, Some("text/plain\r\nX: 1".to_owned()), 0, &limits),
        Err(FetchError::InvalidHeader)
    );

    let valid_meta =
        FetchResponseMeta::new(200, Some("text/plain".to_owned()), 5, &limits).unwrap();
    let mut encoded = valid_meta.encode().unwrap();
    assert!(FetchResponseMeta::decode(&encoded[..encoded.len() - 1], &limits).is_err());
    encoded.push(0);
    assert!(FetchResponseMeta::decode(&encoded, &limits).is_err());
    encoded.pop();
    encoded[0] ^= 0xFF;
    assert!(FetchResponseMeta::decode(&encoded, &limits).is_err());
}
