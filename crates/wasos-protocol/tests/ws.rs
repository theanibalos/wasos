use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use wasos_protocol::{
    SessionId, VerifiedOrigin, WS_MAX_CHANNELS_PER_SESSION, WS_MAX_CHANNELS_TOTAL,
    WS_MAX_MESSAGE_BYTES, WS_MAX_QUEUE_BYTES, WS_MAX_QUEUE_MESSAGES, WS_MAX_TIMEOUT_MS,
    WS_MAX_URL_BYTES, WsBridge, WsChannelId, WsError, WsLimits, WsMessage, WsMessageKind,
    WsOriginPolicy, WsPoll, WsStats, WsUrl,
};

struct MockWsBridge {
    next_id: u64,
    last_open: Option<(SessionId, WsUrl)>,
    last_sent: Option<(SessionId, WsChannelId, WsMessage)>,
    closed: Vec<(SessionId, WsChannelId)>,
}

impl MockWsBridge {
    fn new() -> Self {
        Self {
            next_id: 1,
            last_open: None,
            last_sent: None,
            closed: Vec::new(),
        }
    }
}

impl WsBridge for MockWsBridge {
    fn open_ws(&mut self, session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        let id = WsChannelId(self.next_id);
        self.next_id += 1;
        self.last_open = Some((session, url));
        Ok(id)
    }

    fn send_ws(
        &mut self,
        session: SessionId,
        channel: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        self.last_sent = Some((session, channel, msg));
        Ok(())
    }

    fn recv_ws(
        &mut self,
        _session: SessionId,
        _channel: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let payload = b"pong".to_vec();
        if payload.len() > max_len {
            return Err(WsError::MessageTooLarge);
        }
        Ok(WsPoll::Message(WsMessage::text(payload)))
    }

    fn close_ws(&mut self, session: SessionId, channel: WsChannelId) -> Result<bool, WsError> {
        self.closed.push((session, channel));
        Ok(true)
    }
}

#[test]
fn ws_contract_valid() {
    let limits = WsLimits::new(
        WS_MAX_URL_BYTES,
        WS_MAX_MESSAGE_BYTES,
        WS_MAX_CHANNELS_PER_SESSION,
        WS_MAX_CHANNELS_TOTAL,
        WS_MAX_QUEUE_MESSAGES,
        WS_MAX_QUEUE_BYTES,
        WS_MAX_QUEUE_MESSAGES,
        WS_MAX_QUEUE_BYTES,
        WS_MAX_TIMEOUT_MS,
    )
    .expect("límites máximos válidos");
    assert_eq!(limits.max_message_bytes, WS_MAX_MESSAGE_BYTES);

    assert_eq!(WsMessageKind::from_i32(1), Ok(WsMessageKind::Text));
    assert_eq!(WsMessageKind::from_i32(2), Ok(WsMessageKind::Binary));

    let msg_txt = WsMessage::text(b"hola".to_vec());
    assert!(msg_txt.validate(&limits).is_ok());
    let msg_bin = WsMessage::binary(vec![0, 1, 2, 255]);
    assert!(msg_bin.validate(&limits).is_ok());

    let origin_https = VerifiedOrigin::https("app.example.com", None).expect("origin https");
    let rel_wss = WsOriginPolicy::resolve_url("/live?v=1", &origin_https).expect("rel wss");
    assert_eq!(rel_wss.host(), "app.example.com");
    assert_eq!(rel_wss.port(), 443);
    assert_eq!(rel_wss.path_and_query(), "/live?v=1");
    assert!(!rel_wss.is_plain_loopback());
    assert!(WsOriginPolicy::is_same_origin(&origin_https, &rel_wss));
    assert!(WsOriginPolicy::authorize(&origin_https, &BTreeSet::new(), &rel_wss).is_ok());

    let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    assert!(WsOriginPolicy::validate_resolved_ips(&origin_https, &rel_wss, &[public_ip]).is_ok());

    // Cross-origin con concesión explícita solo por wss://
    let cross = WsUrl::parse("wss://api.example.org:8443/ws").expect("cross wss");
    let mut grants = BTreeSet::new();
    grants.insert(("api.example.org".to_owned(), 8443));
    assert!(WsOriginPolicy::authorize(&origin_https, &grants, &cross).is_ok());

    // Mismo origen loopback ws://
    let origin_loop = VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).expect("loop origin");
    let rel_ws = WsOriginPolicy::resolve_url("/events", &origin_loop).expect("rel ws");
    assert!(rel_ws.is_plain_loopback());
    assert_eq!(rel_ws.port(), 8080);
    assert!(WsOriginPolicy::is_same_origin(&origin_loop, &rel_ws));
    assert!(WsOriginPolicy::authorize(&origin_loop, &BTreeSet::new(), &rel_ws).is_ok());
    let loop_ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));
    assert!(WsOriginPolicy::validate_resolved_ips(&origin_loop, &rel_ws, &[loop_ip]).is_ok());

    // Bridge roundtrip
    let mut bridge = MockWsBridge::new();
    let sid = SessionId(7);
    let ch = bridge.open_ws(sid, rel_wss.clone()).expect("open_ws");
    assert_eq!(ch, WsChannelId(1));
    bridge
        .send_ws(sid, ch, msg_txt.clone())
        .expect("send_ws ok");
    assert_eq!(
        bridge.recv_ws(sid, ch, 16),
        Ok(WsPoll::Message(WsMessage::text(b"pong".to_vec())))
    );
    assert_eq!(bridge.close_ws(sid, ch), Ok(true));
    assert_eq!(bridge.last_open, Some((sid, rel_wss)));
    assert_eq!(bridge.last_sent, Some((sid, ch, msg_txt)));
    assert_eq!(bridge.closed, vec![(sid, ch)]);
    assert_eq!(WsStats::default().active_channels, 0);
}

#[test]
fn malformed_ws_and_origin_bypass() {
    // Límites inválidos
    assert_eq!(
        WsLimits::new(0, 1024, 1, 1, 1, 1024, 1, 1024, 1000),
        Err(WsError::InvalidLimits)
    );
    assert_eq!(
        WsLimits::new(WS_MAX_URL_BYTES + 1, 1024, 1, 1, 1, 1024, 1, 1024, 1000),
        Err(WsError::InvalidLimits)
    );
    assert_eq!(
        WsLimits::new(1024, WS_MAX_MESSAGE_BYTES + 1, 1, 1, 1, 1024, 1, 1024, 1000),
        Err(WsError::InvalidLimits)
    );
    assert_eq!(
        WsLimits::new(1024, 1024, 4, 2, 1, 1024, 1, 1024, 1000),
        Err(WsError::InvalidLimits)
    );
    assert_eq!(
        WsLimits::new(1024, 1024, 1, 1, 0, 1024, 1, 1024, 1000),
        Err(WsError::InvalidLimits)
    );
    assert_eq!(
        WsLimits::new(1024, 1024, 1, 1, 1, 1024, 1, 1024, WS_MAX_TIMEOUT_MS + 1),
        Err(WsError::InvalidLimits)
    );

    // Kind inválido y mensaje UTF-8 inválido o sobredimensionado
    assert_eq!(WsMessageKind::from_i32(0), Err(WsError::InvalidMessage));
    assert_eq!(WsMessageKind::from_i32(99), Err(WsError::InvalidMessage));
    let small = WsLimits::new(128, 4, 1, 1, 2, 8, 2, 8, 1000).expect("small");
    assert_eq!(
        WsMessage::text(b"12345".to_vec()).validate(&small),
        Err(WsError::MessageTooLarge)
    );
    assert_eq!(
        WsMessage::text(vec![0xff, 0xfe]).validate(&small),
        Err(WsError::InvalidMessage)
    );

    // Esquemas y URLs malformadas
    assert_eq!(
        WsUrl::parse("http://example.com/ws"),
        Err(WsError::InvalidUrl)
    );
    assert_eq!(
        WsUrl::parse("ws://example.com/ws"),
        Err(WsError::InvalidUrl)
    );
    assert_eq!(
        WsUrl::parse("wss://user:pass@example.com/ws"),
        Err(WsError::InvalidUrl)
    );
    assert_eq!(
        WsUrl::parse("wss://example.com/ws\r\nX-Evil: 1"),
        Err(WsError::InvalidUrl)
    );
    assert_eq!(
        WsUrl::parse("wss://example.com/a\\b"),
        Err(WsError::InvalidUrl)
    );
    assert_eq!(
        WsUrl::parse("wss://example.com:0/ws"),
        Err(WsError::InvalidUrl)
    );

    // Cross-origin sin grant y downgrade wss -> ws aunque haya grant
    let origin_https = VerifiedOrigin::https("app.example.com", None).expect("https");
    let ungranted = WsUrl::parse("wss://evil.example.net/ws").expect("wss");
    assert_eq!(
        WsOriginPolicy::authorize(&origin_https, &BTreeSet::new(), &ungranted),
        Err(WsError::UnauthorizedOrigin)
    );
    let mut grants = BTreeSet::new();
    grants.insert(("127.0.0.1".to_owned(), 8080));
    let downgrade = WsUrl::parse("ws://127.0.0.1:8080/ws").expect("ws loop");
    assert_eq!(
        WsOriginPolicy::authorize(&origin_https, &grants, &downgrade),
        Err(WsError::UnauthorizedOrigin)
    );

    // Origen local sin red implícita
    let local = VerifiedOrigin::local("tool.wasm").expect("local");
    assert_eq!(
        WsOriginPolicy::resolve_url("/live", &local),
        Err(WsError::UnauthorizedOrigin)
    );
    assert_eq!(
        WsOriginPolicy::authorize(&local, &BTreeSet::new(), &ungranted),
        Err(WsError::UnauthorizedOrigin)
    );

    // Anti-SSRF literal y DNS (incluyendo ::ffff:127.0.0.1 y mixto público+privado)
    let ssrf_url = WsUrl::parse("wss://127.0.0.1/ws").expect("literal loop");
    assert_eq!(
        WsOriginPolicy::authorize(&origin_https, &grants, &ssrf_url),
        Err(WsError::UnauthorizedOrigin)
    );
    let mut pub_grant = BTreeSet::new();
    pub_grant.insert(("169.254.169.254".to_owned(), 443));
    let imds = WsUrl::parse("wss://169.254.169.254/latest").expect("imds");
    assert_eq!(
        WsOriginPolicy::authorize(&origin_https, &pub_grant, &imds),
        Err(WsError::BlockedDestination)
    );
    let mapped_loop = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 1));
    let pub_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    assert_eq!(
        WsOriginPolicy::validate_resolved_ips(&origin_https, &ungranted, &[]),
        Err(WsError::BlockedDestination)
    );
    assert_eq!(
        WsOriginPolicy::validate_resolved_ips(&origin_https, &ungranted, &[mapped_loop]),
        Err(WsError::BlockedDestination)
    );
    assert_eq!(
        WsOriginPolicy::validate_resolved_ips(
            &origin_https,
            &ungranted,
            &[pub_ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))]
        ),
        Err(WsError::BlockedDestination)
    );
}
