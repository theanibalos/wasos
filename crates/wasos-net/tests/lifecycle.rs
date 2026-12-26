use std::net::{IpAddr, SocketAddr};
use wasos_net::{NET_PROVIDER_ID, NetService, SimNetwork, is_public_ip};
use wasos_protocol::{
    NetError, NetMethod, NetRequest, NetResponse, NetUrl, Provider, RequestKind, SessionId,
};

#[test]
fn net_session_lifecycle() {
    assert_eq!(NET_PROVIDER_ID, 10);

    let sim = SimNetwork::default();
    let pub_ip: IpAddr = "93.184.216.34".parse().unwrap();
    sim.set_dns("example.com", vec![pub_ip]);
    sim.add_route(
        "example.com",
        443,
        "/",
        NetResponse {
            status: 200,
            location: None,
            body: b"ok".to_vec(),
        },
    );

    let mut svc = NetService::default();
    assert_eq!(Provider::id(&svc), 10);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    svc.allow_destination(s1, "example.com", 443).unwrap();
    svc.allow_destination(s2, "example.com", 443).unwrap();
    assert_eq!(svc.total_grants(), 2);

    let req = NetRequest {
        url: NetUrl::parse_https("https://example.com/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    assert_eq!(svc.fetch(s1, &req, &sim, &sim).unwrap().body, b"ok");
    assert_eq!(svc.fetch(s2, &req, &sim, &sim).unwrap().body, b"ok");

    svc.close_session(s1);
    svc.close_session(s1);
    assert_eq!(svc.grant_count(s1), 0);
    assert_eq!(svc.total_grants(), 1);
    assert_eq!(
        svc.fetch(s1, &req, &sim, &sim),
        Err(NetError::UnauthorizedDestination)
    );
    assert_eq!(svc.fetch(s2, &req, &sim, &sim).unwrap().status, 200);

    Provider::stop(&mut svc);
    assert_eq!(svc.total_grants(), 0);
    assert_eq!(
        svc.fetch(s2, &req, &sim, &sim),
        Err(NetError::UnauthorizedDestination)
    );
}

#[test]
fn net_rebinding_isolation() {
    let sim = SimNetwork::default();
    let pub1: IpAddr = "93.184.216.34".parse().unwrap();
    let pub2: IpAddr = "1.1.1.1".parse().unwrap();
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();

    sim.set_dns_sequence("flip.example", vec![vec![pub1], vec![loopback]]);
    sim.set_dns("safe.example", vec![pub2]);
    sim.add_route(
        "flip.example",
        443,
        "/",
        NetResponse {
            status: 200,
            location: None,
            body: b"first".to_vec(),
        },
    );
    sim.add_route(
        "safe.example",
        443,
        "/",
        NetResponse {
            status: 200,
            location: None,
            body: b"safe".to_vec(),
        },
    );

    let mut svc = NetService::default();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    svc.allow_destination(s1, "flip.example", 443).unwrap();
    svc.allow_destination(s2, "safe.example", 443).unwrap();

    let flip_req = NetRequest {
        url: NetUrl::parse_https("https://flip.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };
    let safe_req = NetRequest {
        url: NetUrl::parse_https("https://safe.example/").unwrap(),
        method: NetMethod::Get,
        kind: RequestKind::AppFetch,
    };

    assert_eq!(svc.fetch(s1, &flip_req, &sim, &sim).unwrap().body, b"first");
    assert_eq!(
        svc.fetch(s1, &flip_req, &sim, &sim),
        Err(NetError::BlockedDestination)
    );
    assert_eq!(svc.fetch(s2, &safe_req, &sim, &sim).unwrap().body, b"safe");

    let conns = sim.connections();
    assert_eq!(
        conns,
        vec![SocketAddr::new(pub1, 443), SocketAddr::new(pub2, 443)]
    );
    assert!(conns.iter().all(|addr| is_public_ip(addr.ip())));
}
