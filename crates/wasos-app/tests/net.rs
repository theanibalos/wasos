use wasos_protocol::{NetError, NetMethod, NetRequest, NetUrl, RequestKind};

#[cfg(feature = "net")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn net_feature() {
    #[cfg(not(feature = "net"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&10));
        assert_eq!(host.net_stats(), Err(NetError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.allow_net_destination(s.id(), "api.example", 443),
            Err(NetError::Unavailable)
        );
        let req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://api.example/data").unwrap(),
        };
        let _ = (&req.kind, &req.method, &req.url);
    }

    #[cfg(feature = "net")]
    {
        use std::net::{IpAddr, Ipv4Addr};
        use wasos_protocol::NetResponse;

        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("net", "WasOS: 1 providers\nprovider 10\n"),
            ("alpha,net", "WasOS: 2 providers\nprovider 1\nprovider 10\n"),
            ("beta,net", "WasOS: 2 providers\nprovider 2\nprovider 10\n"),
            (
                "alpha,beta,net",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 10\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs"
        )) {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell,data-plane,surface,input,fs,net"),
                "WasOS: 9 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.net_stats(), Err(NetError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&10));
        assert!(host.install_net().is_err());

        let sim = wasos_net::SimNetwork::default();
        sim.set_dns(
            "api.example",
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        sim.add_route(
            "api.example",
            443,
            "/data",
            NetResponse {
                status: 200,
                location: None,
                body: b"ok-net".to_vec(),
            },
        );

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        host.allow_net_destination(s1_id, "api.example", 443)
            .unwrap();
        assert_eq!(
            host.net_stats(),
            Ok(wasos_app::NetStats { total_grants: 1 })
        );
        assert_eq!(host.net_grant_count(s1_id), Ok(1));

        let req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://api.example/data").unwrap(),
        };
        let resp = host.net_fetch(s1_id, &req, &sim, &sim).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, b"ok-net");

        drop(s1);
        assert_eq!(
            host.net_stats(),
            Ok(wasos_app::NetStats { total_grants: 0 })
        );
        assert_eq!(
            host.net_fetch(s1_id, &req, &sim, &sim),
            Err(NetError::UnauthorizedDestination)
        );
    }
}

#[cfg(feature = "net")]
#[test]
fn approved_destination() {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use wasos_protocol::NetResponse;

    let host = wasos_app::boot().unwrap();
    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let s1_id = s1.id();
    let s2_id = s2.id();

    let sim = wasos_net::SimNetwork::default();
    let api_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    let cdn_ip = IpAddr::V4(Ipv4Addr::new(198, 41, 0, 4));
    let host_ip = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
    sim.set_dns("api.example", vec![api_ip]);
    sim.set_dns("cdn.example", vec![cdn_ip]);
    sim.set_dns("host.example", vec![host_ip]);

    sim.add_route(
        "api.example",
        443,
        "/data",
        NetResponse {
            status: 200,
            location: None,
            body: b"approved-payload".to_vec(),
        },
    );
    sim.add_route(
        "cdn.example",
        443,
        "/v1",
        NetResponse {
            status: 302,
            location: Some("https://api.example/data".to_owned()),
            body: Vec::new(),
        },
    );
    sim.add_route(
        "host.example",
        443,
        "/app.wasm",
        NetResponse {
            status: 200,
            location: None,
            body: b"\0asm".to_vec(),
        },
    );

    host.allow_net_destination(s1_id, "api.example", 443)
        .unwrap();
    host.allow_net_destination(s1_id, "cdn.example", 443)
        .unwrap();
    assert_eq!(host.net_grant_count(s1_id), Ok(2));
    assert_eq!(host.net_grant_count(s2_id), Ok(0));

    let direct_req = NetRequest {
        kind: RequestKind::AppFetch,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://api.example/data").unwrap(),
    };
    let direct_resp = host.net_fetch(s1_id, &direct_req, &sim, &sim).unwrap();
    assert_eq!(direct_resp.status, 200);
    assert_eq!(direct_resp.body, b"approved-payload");

    let redirect_req = NetRequest {
        kind: RequestKind::AppFetch,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://cdn.example/v1").unwrap(),
    };
    let redirect_resp = host.net_fetch(s1_id, &redirect_req, &sim, &sim).unwrap();
    assert_eq!(redirect_resp.status, 200);
    assert_eq!(redirect_resp.body, b"approved-payload");

    let nav_req = NetRequest {
        kind: RequestKind::HostNavigation,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://host.example/app.wasm").unwrap(),
    };
    let nav_resp = host.net_fetch(s1_id, &nav_req, &sim, &sim).unwrap();
    assert_eq!(nav_resp.status, 200);
    assert_eq!(nav_resp.body, b"\0asm");

    assert_eq!(
        host.net_fetch(s2_id, &direct_req, &sim, &sim),
        Err(NetError::UnauthorizedDestination)
    );
    host.allow_net_destination(s2_id, "api.example", 443)
        .unwrap();
    assert_eq!(
        host.net_stats(),
        Ok(wasos_app::NetStats { total_grants: 3 })
    );
    assert_eq!(
        host.net_fetch(s2_id, &direct_req, &sim, &sim).unwrap().body,
        b"approved-payload"
    );

    let expected_conns = vec![
        SocketAddr::new(api_ip, 443),
        SocketAddr::new(cdn_ip, 443),
        SocketAddr::new(api_ip, 443),
        SocketAddr::new(host_ip, 443),
        SocketAddr::new(api_ip, 443),
    ];
    assert_eq!(sim.connections(), expected_conns);

    drop(s1);
    assert_eq!(
        host.net_stats(),
        Ok(wasos_app::NetStats { total_grants: 1 })
    );
    assert_eq!(
        host.net_fetch(s2_id, &direct_req, &sim, &sim).unwrap().body,
        b"approved-payload"
    );

    drop(s2);
    assert_eq!(
        host.net_stats(),
        Ok(wasos_app::NetStats { total_grants: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "net")]
#[test]
fn blocked_destination() {
    use std::net::{IpAddr, Ipv4Addr};
    use wasos_protocol::NetResponse;

    let host = wasos_app::boot().unwrap();
    let s_evil = host.open_session().unwrap();
    let s_good = host.open_session().unwrap();
    let evil_id = s_evil.id();
    let good_id = s_good.id();

    let sim = wasos_net::SimNetwork::default();
    let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    let safe_ip = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
    sim.set_dns("good.example", vec![safe_ip]);
    sim.set_dns("public-ungranted.example", vec![public_ip]);
    sim.set_dns_sequence(
        "rebind.example",
        vec![
            vec![public_ip],
            vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
            vec![public_ip, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
        ],
    );
    sim.set_dns("hop.example", vec![public_ip]);
    sim.set_dns("other.example", vec![public_ip]);

    sim.add_route(
        "good.example",
        443,
        "/ok",
        NetResponse {
            status: 200,
            location: None,
            body: b"safe-ok".to_vec(),
        },
    );
    sim.add_route(
        "rebind.example",
        443,
        "/ping",
        NetResponse {
            status: 200,
            location: None,
            body: b"step-1".to_vec(),
        },
    );
    sim.add_route(
        "hop.example",
        443,
        "/to-local",
        NetResponse {
            status: 302,
            location: Some("https://127.0.0.1/admin".to_owned()),
            body: Vec::new(),
        },
    );
    sim.add_route(
        "hop.example",
        443,
        "/to-http",
        NetResponse {
            status: 302,
            location: Some("http://good.example/plain".to_owned()),
            body: Vec::new(),
        },
    );
    sim.add_route(
        "hop.example",
        443,
        "/to-ungranted",
        NetResponse {
            status: 302,
            location: Some("https://other.example/secret".to_owned()),
            body: Vec::new(),
        },
    );

    host.allow_net_destination(good_id, "good.example", 443)
        .unwrap();

    let ungranted = NetRequest {
        kind: RequestKind::AppFetch,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://public-ungranted.example/x").unwrap(),
    };
    assert_eq!(
        host.net_fetch(evil_id, &ungranted, &sim, &sim),
        Err(NetError::UnauthorizedDestination)
    );

    for url in [
        "https://127.0.0.1/admin",
        "https://10.0.0.1/meta",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/local",
        "https://[fc00::1]/ula",
        "https://[fe80::1]/ll",
        "https://[::ffff:127.0.0.1]/mapped",
        "https://[::ffff:192.168.1.5]/mapped-priv",
        "https://[64:ff9b::10.0.0.1]/nat64",
    ] {
        let req = NetRequest {
            kind: RequestKind::HostNavigation,
            method: NetMethod::Get,
            url: NetUrl::parse_https(url).unwrap(),
        };
        assert_eq!(
            host.net_fetch(evil_id, &req, &sim, &sim),
            Err(NetError::BlockedDestination),
            "debió bloquear {url}"
        );
    }

    assert_eq!(
        NetUrl::parse_https("http://good.example/ok"),
        Err(NetError::UnsupportedScheme)
    );
    assert_eq!(
        NetUrl::parse_https("https://user:pass@good.example/ok"),
        Err(NetError::InvalidUrl)
    );

    host.allow_net_destination(evil_id, "rebind.example", 443)
        .unwrap();
    let rebind_req = NetRequest {
        kind: RequestKind::AppFetch,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://rebind.example/ping").unwrap(),
    };
    assert_eq!(
        host.net_fetch(evil_id, &rebind_req, &sim, &sim)
            .unwrap()
            .body,
        b"step-1"
    );
    assert_eq!(
        host.net_fetch(evil_id, &rebind_req, &sim, &sim),
        Err(NetError::BlockedDestination)
    );
    assert_eq!(
        host.net_fetch(evil_id, &rebind_req, &sim, &sim),
        Err(NetError::BlockedDestination)
    );

    host.allow_net_destination(evil_id, "hop.example", 443)
        .unwrap();
    for (path, expected_err) in [
        ("https://hop.example/to-local", NetError::BlockedDestination),
        ("https://hop.example/to-http", NetError::UnsupportedScheme),
        (
            "https://hop.example/to-ungranted",
            NetError::UnauthorizedDestination,
        ),
    ] {
        let req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https(path).unwrap(),
        };
        assert_eq!(host.net_fetch(evil_id, &req, &sim, &sim), Err(expected_err));
    }

    drop(s_evil);
    assert_eq!(
        host.net_fetch(evil_id, &rebind_req, &sim, &sim),
        Err(NetError::UnauthorizedDestination)
    );

    let good_req = NetRequest {
        kind: RequestKind::AppFetch,
        method: NetMethod::Get,
        url: NetUrl::parse_https("https://good.example/ok").unwrap(),
    };
    assert_eq!(
        host.net_fetch(good_id, &good_req, &sim, &sim).unwrap().body,
        b"safe-ok"
    );

    let conns = sim.connections();
    assert!(!conns.is_empty());
    assert!(conns.iter().all(|addr| wasos_net::is_public_ip(addr.ip())));

    drop(s_good);
    assert_eq!(
        host.net_stats(),
        Ok(wasos_app::NetStats { total_grants: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}
