use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use wasos_net::{NetService, is_public_ip};
use wasos_protocol::{
    DnsResolver, NetError, NetLimits, NetMethod, NetRequest, NetResponse, NetTransport, NetUrl,
    RequestKind, SessionId,
};

struct StubNet {
    dns: RefCell<BTreeMap<String, Vec<Vec<IpAddr>>>>,
    connected: RefCell<Vec<SocketAddr>>,
    attempts: AtomicUsize,
    responses: RefCell<BTreeMap<(String, u16, String), NetResponse>>,
}

impl StubNet {
    fn new() -> Self {
        Self {
            dns: RefCell::new(BTreeMap::new()),
            connected: RefCell::new(Vec::new()),
            attempts: AtomicUsize::new(0),
            responses: RefCell::new(BTreeMap::new()),
        }
    }

    fn set_dns(&self, host: &str, ips: Vec<IpAddr>) {
        self.dns.borrow_mut().insert(host.to_owned(), vec![ips]);
    }

    fn set_dns_seq(&self, host: &str, seq: Vec<Vec<IpAddr>>) {
        self.dns.borrow_mut().insert(host.to_owned(), seq);
    }

    fn add_route(&self, host: &str, port: u16, path: &str, resp: NetResponse) {
        self.responses
            .borrow_mut()
            .insert((host.to_owned(), port, path.to_owned()), resp);
    }

    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::Acquire)
    }

    fn connected(&self) -> Vec<SocketAddr> {
        self.connected.borrow().clone()
    }
}

impl DnsResolver for StubNet {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError> {
        let mut dns = self.dns.borrow_mut();
        let Some(seq) = dns.get_mut(host) else {
            return Err(NetError::TransportFailed);
        };
        if seq.len() > 1 {
            Ok(seq.remove(0))
        } else {
            Ok(seq.first().cloned().unwrap_or_default())
        }
    }
}

impl NetTransport for StubNet {
    fn send(&self, resolved: SocketAddr, req: &NetRequest) -> Result<NetResponse, NetError> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        self.connected.borrow_mut().push(resolved);
        let key = (
            req.url.host().to_owned(),
            req.url.port(),
            req.url.path_and_query().to_owned(),
        );
        self.responses
            .borrow()
            .get(&key)
            .cloned()
            .ok_or(NetError::TransportFailed)
    }
}

#[test]
fn net_policy_allow() {
    assert!(is_public_ip(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
    assert!(is_public_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
    assert!(is_public_ip(IpAddr::V6(
        "2606:2800:220:1::1".parse::<Ipv6Addr>().unwrap()
    )));

    let stub = StubNet::new();
    let ip1: IpAddr = "93.184.216.34".parse().unwrap();
    let ip2: IpAddr = "1.1.1.1".parse().unwrap();
    let ip3: IpAddr = "2606:2800:220:1::1".parse().unwrap();
    stub.set_dns("example.com", vec![ip1]);
    stub.set_dns("cdn.example.com", vec![ip2]);
    stub.set_dns("public.example", vec![ip3]);

    stub.add_route(
        "example.com",
        443,
        "/start",
        NetResponse {
            status: 302,
            location: Some("https://cdn.example.com/data".to_owned()),
            body: Vec::new(),
        },
    );
    stub.add_route(
        "cdn.example.com",
        443,
        "/data",
        NetResponse {
            status: 200,
            location: None,
            body: b"payload-ok".to_vec(),
        },
    );
    stub.add_route(
        "public.example",
        443,
        "/app.wasm",
        NetResponse {
            status: 200,
            location: None,
            body: b"\0asm".to_vec(),
        },
    );

    let mut svc = NetService::default();
    let s1 = SessionId(1);
    svc.allow_destination(s1, "example.com", 443).unwrap();
    svc.allow_destination(s1, "cdn.example.com", 443).unwrap();
    assert_eq!(svc.grant_count(s1), 2);

    let req = NetRequest {
        url: NetUrl::parse_https("https://example.com/start").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    let resp = svc.fetch(s1, &req, &stub, &stub).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, b"payload-ok");
    assert_eq!(
        stub.connected(),
        vec![SocketAddr::new(ip1, 443), SocketAddr::new(ip2, 443)]
    );

    let nav = NetRequest {
        url: NetUrl::parse_https("https://public.example/app.wasm").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::HostNavigation,
    };
    let nav_resp = svc.fetch(s1, &nav, &stub, &stub).unwrap();
    assert_eq!(nav_resp.body, b"\0asm");
    assert_eq!(
        stub.connected().last().copied(),
        Some(SocketAddr::new(ip3, 443))
    );
}

#[test]
fn net_policy_block() {
    for blocked in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fc00::1",
        "fd12::1",
        "fe80::1",
        "fec0::1",
        "0100::1",
        "64:ff9b:1::1",
        "2001:2::1",
        "2001::1",
        "2002:7f00:1::",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "64:ff9b::7f00:1",
        "64:ff9b::a00:1",
    ] {
        let ip: IpAddr = blocked.parse().unwrap();
        assert!(!is_public_ip(ip), "debe bloquear {blocked}");
    }

    let stub = StubNet::new();
    let pub_ip: IpAddr = "93.184.216.34".parse().unwrap();
    let priv_v4: IpAddr = "10.0.0.5".parse().unwrap();
    let loop_v4: IpAddr = "127.0.0.1".parse().unwrap();
    let loop_v6: IpAddr = "::1".parse().unwrap();
    let mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
    let meta_ip: IpAddr = "169.254.169.254".parse().unwrap();

    stub.set_dns("unapproved.example", vec![pub_ip]);
    stub.set_dns("local.example", vec![loop_v4]);
    stub.set_dns("v6local.example", vec![loop_v6]);
    stub.set_dns("mapped.example", vec![mapped]);
    stub.set_dns("meta.example", vec![meta_ip]);
    stub.set_dns("mixed.example", vec![pub_ip, priv_v4]);
    stub.set_dns("internal.example", vec![priv_v4]);
    stub.set_dns_seq("flip.example", vec![vec![pub_ip], vec![loop_v4]]);
    stub.set_dns("evil-redir.example", vec![pub_ip]);
    stub.set_dns("big.example", vec![pub_ip]);
    stub.set_dns("loop.example", vec![pub_ip]);

    stub.add_route(
        "flip.example",
        443,
        "/",
        NetResponse {
            status: 200,
            location: None,
            body: b"first-ok".to_vec(),
        },
    );
    stub.add_route(
        "big.example",
        443,
        "/",
        NetResponse {
            status: 200,
            location: None,
            body: vec![7u8; 32],
        },
    );
    stub.add_route(
        "loop.example",
        443,
        "/",
        NetResponse {
            status: 302,
            location: Some("https://loop.example/".to_owned()),
            body: Vec::new(),
        },
    );

    let limits = NetLimits::new(16, 1, 16).unwrap();
    let mut svc = NetService::with_limits(limits).unwrap();
    let s1 = SessionId(1);

    let req_unauth = NetRequest {
        url: NetUrl::parse_https("https://unapproved.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    assert_eq!(
        svc.fetch(s1, &req_unauth, &stub, &stub),
        Err(NetError::UnauthorizedDestination)
    );
    assert_eq!(stub.attempts(), 0);

    for host in [
        "local.example",
        "v6local.example",
        "mapped.example",
        "meta.example",
        "mixed.example",
    ] {
        svc.allow_destination(s1, host, 443).unwrap();
        let req = NetRequest {
            url: NetUrl::parse_https(&format!("https://{host}/")).unwrap(),
            method: NetMethod::Get,
            kind: RequestKind::AppFetch,
        };
        assert_eq!(
            svc.fetch(s1, &req, &stub, &stub),
            Err(NetError::BlockedDestination)
        );
    }
    assert_eq!(stub.attempts(), 0);

    let req_literal = NetRequest {
        url: NetUrl::parse_https("https://127.0.0.1/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::HostNavigation,
    };
    assert_eq!(
        svc.fetch(s1, &req_literal, &stub, &stub),
        Err(NetError::BlockedDestination)
    );
    assert_eq!(stub.attempts(), 0);

    svc.allow_destination(s1, "flip.example", 443).unwrap();
    let req_flip = NetRequest {
        url: NetUrl::parse_https("https://flip.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    assert_eq!(svc.fetch(s1, &req_flip, &stub, &stub).unwrap().status, 200);
    assert_eq!(
        svc.fetch(s1, &req_flip, &stub, &stub),
        Err(NetError::BlockedDestination)
    );
    assert!(stub.connected().iter().all(|addr| is_public_ip(addr.ip())));

    svc.allow_destination(s1, "evil-redir.example", 443)
        .unwrap();
    svc.allow_destination(s1, "internal.example", 443).unwrap();
    for (loc, expected) in [
        ("https://127.0.0.1/secret", NetError::BlockedDestination),
        ("https://internal.example/", NetError::BlockedDestination),
        (
            "https://unapproved.example/",
            NetError::UnauthorizedDestination,
        ),
        ("http://evil-redir.example/", NetError::UnsupportedScheme),
    ] {
        stub.add_route(
            "evil-redir.example",
            443,
            "/r",
            NetResponse {
                status: 302,
                location: Some(loc.to_owned()),
                body: Vec::new(),
            },
        );
        let req_r = NetRequest {
            url: NetUrl::parse_https("https://evil-redir.example/r").unwrap(),
            method: NetMethod::Get,
            kind: RequestKind::AppFetch,
        };
        assert_eq!(svc.fetch(s1, &req_r, &stub, &stub), Err(expected));
    }
    assert!(stub.connected().iter().all(|addr| is_public_ip(addr.ip())));

    svc.allow_destination(s1, "loop.example", 443).unwrap();
    let req_loop = NetRequest {
        url: NetUrl::parse_https("https://loop.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    assert_eq!(
        svc.fetch(s1, &req_loop, &stub, &stub),
        Err(NetError::TooManyRedirects)
    );

    svc.allow_destination(s1, "big.example", 443).unwrap();
    let req_big = NetRequest {
        url: NetUrl::parse_https("https://big.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    assert_eq!(
        svc.fetch(s1, &req_big, &stub, &stub),
        Err(NetError::ResponseTooLarge)
    );
}
