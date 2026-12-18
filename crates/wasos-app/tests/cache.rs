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
