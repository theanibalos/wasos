use wasos_protocol::{CacheError, VerifiedOrigin, sha256};

#[cfg(feature = "cache")]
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
fn cache_feature() {
    #[cfg(not(feature = "cache"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&13));
        assert_eq!(host.cache_stats(), Err(CacheError::Unavailable));
        let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
        assert_eq!(
            host.cache_get(&origin, sha256(b"x")),
            Err(CacheError::Unavailable)
        );
    }

    #[cfg(feature = "cache")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("cache", "WasOS: 1 providers\nprovider 13\n"),
            (
                "alpha,cache",
                "WasOS: 2 providers\nprovider 1\nprovider 13\n",
            ),
            (
                "beta,cache",
                "WasOS: 2 providers\nprovider 2\nprovider 13\n",
            ),
            (
                "alpha,beta,cache",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 13\n",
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
            feature = "fs",
            feature = "net",
            feature = "https",
            feature = "nav"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav,cache"
                ),
                "WasOS: 12 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\nprovider 13\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.cache_stats(), Err(CacheError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&13));
        assert!(host.install_cache().is_err());

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
        let h = sha256(b"payload-staged");
        let stage = host
            .cache_begin_stage(s1.id(), &origin, b"payload-staged".len(), h)
            .unwrap();
        host.cache_write_stage(s1.id(), stage, b"payload").unwrap();
        assert_eq!(
            host.cache_stats(),
            Ok(wasos_app::CacheStats {
                entries: 0,
                total_bytes: 0,
                staged: 1,
            })
        );

        drop(s1);
        assert_eq!(
            host.cache_stats(),
            Ok(wasos_app::CacheStats {
                entries: 0,
                total_bytes: 0,
                staged: 0,
            })
        );
        assert_eq!(host.cache_get(&origin, h), Err(CacheError::NotFound));
    }
}

#[cfg(feature = "cache")]
#[test]
fn cache_reuse() {
    use std::cell::Cell;

    let host = wasos_app::boot().unwrap();
    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let cdn = VerifiedOrigin::https("cdn.example", None).unwrap();
    let app = VerifiedOrigin::https("app.example", None).unwrap();

    let artifact = b"\0asm-shared-runtime-v1".to_vec();
    let hash = sha256(&artifact);
    let downloads = Cell::new(0usize);

    #[cfg(feature = "net")]
    let sim = {
        use std::net::{IpAddr, Ipv4Addr};
        use wasos_protocol::NetResponse;

        let sim = wasos_net::SimNetwork::default();
        sim.set_dns(
            "cdn.example",
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        sim.add_route(
            "cdn.example",
            443,
            "/runtime.wasm",
            NetResponse {
                status: 200,
                location: None,
                body: artifact.clone(),
            },
        );
        host.allow_net_destination(s1.id(), "cdn.example", 443)
            .unwrap();
        sim
    };

    let fetch_with_cache =
        |sid: wasos_protocol::SessionId, origin: &VerifiedOrigin| -> Result<Vec<u8>, CacheError> {
            match host.cache_get(origin, hash) {
                Ok(bytes) => return Ok(bytes),
                Err(CacheError::NotFound) => {}
                Err(err) => return Err(err),
            }
            downloads.set(downloads.get() + 1);
            let downloaded = {
                #[cfg(feature = "net")]
                {
                    use wasos_protocol::{NetMethod, NetRequest, NetUrl, RequestKind};
                    let req = NetRequest {
                        url: NetUrl::parse_https("https://cdn.example/runtime.wasm").unwrap(),
                        method: NetMethod::Get,
                        kind: RequestKind::AppFetch,
                    };
                    host.net_fetch(sid, &req, &sim, &sim)
                        .map_err(|_| CacheError::NotFound)?
                        .body
                }
                #[cfg(not(feature = "net"))]
                {
                    artifact.clone()
                }
            };
            host.cache_put_verified(sid, origin, hash, downloaded.clone())?;
            Ok(downloaded)
        };

    // Primera petición: falla en caché, descarga una vez y publica atómicamente.
    assert_eq!(fetch_with_cache(s1.id(), &cdn), Ok(artifact.clone()));
    assert_eq!(downloads.get(), 1);
    #[cfg(feature = "net")]
    assert_eq!(sim.connections().len(), 1);

    // Segunda petición en el mismo origen: servida íntegramente desde caché sin descarga repetida.
    assert_eq!(fetch_with_cache(s2.id(), &cdn), Ok(artifact.clone()));
    assert_eq!(downloads.get(), 1);
    #[cfg(feature = "net")]
    assert_eq!(sim.connections().len(), 1);

    // Concesión explícita entre orígenes permite reutilización verificada sin descarga adicional.
    host.cache_grant_cross_origin(&cdn, &app, hash).unwrap();
    assert_eq!(fetch_with_cache(s2.id(), &app), Ok(artifact));
    assert_eq!(downloads.get(), 1);

    drop(s1);
    drop(s2);
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "cache")]
#[test]
fn cache_poison() {
    let host = wasos_app::boot().unwrap();
    let s_bad = host.open_session().unwrap();
    let s_good = host.open_session().unwrap();
    let origin_a = VerifiedOrigin::https("a.example", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.example", None).unwrap();

    // 1. Publicación parcial explícita rechazada sin hacerse visible.
    let partial_bytes = b"0123456789abcdef";
    let partial_hash = sha256(partial_bytes);
    let st1 = host
        .cache_begin_stage(s_bad.id(), &origin_b, partial_bytes.len(), partial_hash)
        .unwrap();
    host.cache_write_stage(s_bad.id(), st1, b"012345").unwrap();
    assert_eq!(
        host.cache_commit_stage(s_bad.id(), st1),
        Err(CacheError::PartialWrite)
    );
    assert_eq!(
        host.cache_get(&origin_b, partial_hash),
        Err(CacheError::NotFound)
    );

    // Otra escritura parcial abandonada al cerrar sesión desaparece por completo.
    let st2 = host
        .cache_begin_stage(s_bad.id(), &origin_b, partial_bytes.len(), partial_hash)
        .unwrap();
    host.cache_write_stage(s_bad.id(), st2, b"012").unwrap();
    drop(s_bad);
    assert_eq!(
        host.cache_commit_stage(s_good.id(), st2),
        Err(CacheError::NotFound)
    );
    assert_eq!(host.cache_stats().unwrap().staged, 0);

    // 2. Hash alterado rechazado antes de almacenar.
    let bogus_hash = sha256(b"trusted-wasm");
    assert_eq!(
        host.cache_put_verified(s_good.id(), &origin_a, bogus_hash, b"evil-wasm".to_vec()),
        Err(CacheError::IntegrityMismatch)
    );

    // 3. Lectura entre orígenes sin permiso explícito denegada.
    let clean = b"origin-a-verified".to_vec();
    let clean_hash = sha256(&clean);
    host.cache_put_verified(s_good.id(), &origin_a, clean_hash, clean.clone())
        .unwrap();
    assert_eq!(
        host.cache_get(&origin_b, clean_hash),
        Err(CacheError::CrossOriginDenied)
    );

    // 4. Corrupción en almacenamiento detectada en lectura (nunca entrega bytes adulterados).
    assert_eq!(host.cache_corrupt_for_test(&origin_a, clean_hash), Ok(true));
    assert_eq!(
        host.cache_get(&origin_a, clean_hash),
        Err(CacheError::IntegrityMismatch)
    );

    // Control sano posterior en origin_a sigue funcionando limpiamente.
    let healthy = b"fresh-verified-module".to_vec();
    let healthy_hash = sha256(&healthy);
    host.cache_put_verified(s_good.id(), &origin_a, healthy_hash, healthy.clone())
        .unwrap();
    assert_eq!(host.cache_get(&origin_a, healthy_hash), Ok(healthy));

    drop(s_good);
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(all(feature = "cache", feature = "https", feature = "nav", feature = "abi"))]
#[test]
fn cache_full_navigation() {
    use std::collections::BTreeMap;
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::{CacheLimits, LoadSource, VerifiedOrigin};

    fn numbered_module(id: u32) -> Vec<u8> {
        let mut bytes = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32))
            )"#,
        )
        .unwrap();
        let payload = id.to_le_bytes();
        bytes.push(0x00);
        bytes.push(1 + 2 + payload.len() as u8);
        bytes.push(0x02);
        bytes.extend_from_slice(b"id");
        bytes.extend_from_slice(&payload);
        bytes
    }

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_cache());
    let limits = CacheLimits::new(4, 256, 256).unwrap();
    host.install_cache_with_limits(limits).unwrap();

    let mut routes = BTreeMap::new();
    let mut first_hash = None;
    for i in 0..1000u32 {
        let body = numbered_module(i);
        if i == 0 {
            first_hash = Some(sha256(&body));
        }
        routes.insert(
            format!("/app-{i}.wasm"),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body,
            },
        );
    }

    let pki = TestPki::generate("cache.wasos.local");
    let server = TestTlsServer::start_router(&pki, routes);
    let port = server.addr().port();
    host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

    let mut s = host.open_session().unwrap();
    let mut max_entries = 0usize;
    let mut max_bytes = 0usize;
    let mut prev = None;
    for i in 0..1000u32 {
        if i > 0 && i % 32 == 0 {
            if let Some(inst) = prev.take() {
                let _ = host.destroy_abi_app(s.id(), inst);
            }
            drop(s);
            s = host.open_session().unwrap();
        }
        let url = format!("https://cache.wasos.local:{port}/app-{i}.wasm");
        let loaded = host
            .navigate_and_load_wasm(s.id(), server.addr(), &url, 64, 64, None, prev)
            .unwrap();
        prev = Some(loaded.instance);
        let st = host.cache_stats().unwrap();
        max_entries = max_entries.max(st.entries);
        max_bytes = max_bytes.max(st.total_bytes);
        assert!(st.entries <= limits.max_entries);
        assert!(st.total_bytes <= limits.max_total_bytes);
    }

    // Al haber saturado entradas y bytes, el primer módulo fue expulsado.
    let origin = VerifiedOrigin::https("cache.wasos.local", Some(port)).unwrap();
    assert_eq!(
        host.cache_get(&origin, first_hash.unwrap()),
        Err(CacheError::NotFound)
    );

    // Reabrir el primero sigue funcionando aunque haya que volver a descargarlo.
    let first_url = format!("https://cache.wasos.local:{port}/app-0.wasm");
    let reopened = host
        .navigate_and_load_wasm(s.id(), server.addr(), &first_url, 64, 64, first_hash, prev)
        .unwrap();
    assert_eq!(reopened.source, LoadSource::Downloaded);
    assert_eq!(reopened.hash, first_hash.unwrap());
    assert_eq!(server.request_count(), 1001);
    assert!(max_entries <= 4);
    assert!(max_bytes <= 256);

    drop(s);
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "cache")]
#[test]
fn cache_pressure_isolation() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_cache());
    let limits = wasos_protocol::CacheLimits::new(3, 64, 128).unwrap();
    host.install_cache_with_limits(limits).unwrap();

    let s = host.open_session().unwrap();
    let origin_a = VerifiedOrigin::https("a.wasos.local", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.wasos.local", None).unwrap();

    #[cfg(feature = "storage")]
    {
        host.storage_set(&origin_a, "theme", b"dark").unwrap();
    }

    // Origen A almacena un módulo y concede acceso cruzado temporal a B.
    let mod_a = vec![b'A'; 48];
    let hash_a = sha256(&mod_a);
    host.cache_put_verified_evicting(s.id(), &origin_a, hash_a, mod_a.clone())
        .unwrap();
    host.cache_grant_cross_origin(&origin_a, &origin_b, hash_a)
        .unwrap();
    assert_eq!(host.cache_get(&origin_b, hash_a), Ok(mod_a.clone()));

    // Datos corruptos deben rechazarse sin expulsar mod_a.
    assert_eq!(
        host.cache_put_verified_evicting(s.id(), &origin_b, sha256(b"good"), b"corrupt".to_vec()),
        Err(CacheError::IntegrityMismatch)
    );
    assert_eq!(host.cache_get(&origin_a, hash_a), Ok(mod_a));

    // Archivo mayor al límite por entrada se rechaza sin expulsar mod_a.
    let huge = vec![b'H'; 65];
    assert_eq!(
        host.cache_put_verified_evicting(s.id(), &origin_b, sha256(&huge), huge),
        Err(CacheError::QuotaExceeded)
    );
    assert_eq!(host.cache_stats().unwrap().entries, 1);

    // Origen B satura la caché (por bytes y entradas), expulsando mod_a.
    for tag in [b'1', b'2', b'3'] {
        let data = vec![tag; 48];
        let h = sha256(&data);
        host.cache_put_verified_evicting(s.id(), &origin_b, h, data)
            .unwrap();
    }
    let st = host.cache_stats().unwrap();
    assert!(st.entries <= limits.max_entries);
    assert!(st.total_bytes <= limits.max_total_bytes);

    // La entrada y la concesión entre orígenes fueron revocadas al expulsar.
    assert_eq!(host.cache_get(&origin_a, hash_a), Err(CacheError::NotFound));
    assert_eq!(host.cache_get(&origin_b, hash_a), Err(CacheError::NotFound));

    // Las preferencias de usuario permanecen intactas tras la presión de caché.
    #[cfg(feature = "storage")]
    {
        assert_eq!(
            host.storage_get(&origin_a, "theme"),
            Ok(Some(b"dark".to_vec()))
        );
    }

    drop(s);
    assert_eq!(host.active_sessions(), 0);
}
