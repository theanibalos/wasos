use super::common::{BarrierTransport, sample_payload};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::publish_bao;
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, AsyncBlockLimits, Blake3Hash, BlockError, ColorRgba, NetUrl, Rect, VerifiedOrigin,
};

#[test]
fn wasm_progressive_resource_read() {
    let original = sample_payload(200_123);
    let wasm = include_bytes!("../fixtures/progressive_v0.wasm");
    let pki = TestPki::generate("localhost");

    let host = wasos_app::boot().unwrap();
    host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

    // 1. Pestaña sin recurso externo: renderiza fallback gris sin fallar.
    let origin_none = VerifiedOrigin::https("offline.example", None).unwrap();
    let tab_none = host.open_tab(origin_none.clone()).unwrap();
    let s_none = host.tab_session(tab_none).unwrap();
    host.host_navigate(s_none, origin_none, AppRoute::parse("/").unwrap())
        .unwrap();
    let surf_none = host
        .create_tab_surface(tab_none, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let inst_none = host.spawn_abi_app(s_none, wasm, 4, 4).unwrap();
    host.step_interactive_session(s_none, inst_none, surf_none, 16, 16)
        .unwrap();
    assert_eq!(
        host.surface_pixel(s_none, surf_none, 0, 0),
        Ok(Some(ColorRgba::new(80, 80, 80, 255)))
    );
    assert_eq!(
        host.surface_pixel(s_none, surf_none, 1, 0),
        Ok(Some(ColorRgba::new(1, 0, 0, 255)))
    );

    // 2. Pestaña con BarrierTransport retenido: 3 frames no bloquean (< 50 ms) y avanzan.
    let url_mem = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
    let mut pack_mem = Vec::new();
    let (index_mem, root_mem) = publish_bao(&url_mem, &original, &mut pack_mem).unwrap();
    let root_mem = Blake3Hash(*root_mem.as_bytes());
    let origin_mem = VerifiedOrigin::https("assets.example", None).unwrap();
    let tab_mem = host.open_tab(origin_mem.clone()).unwrap();
    let s_mem = host.tab_session(tab_mem).unwrap();
    let e_mem = host
        .host_navigate(s_mem, origin_mem.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    let surf_mem = host
        .create_tab_surface(tab_mem, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let barrier = Arc::new(BarrierTransport::new(pack_mem));
    let _res_mem = host
        .register_verified_resource_with_transport(
            s_mem,
            &origin_mem,
            e_mem.generation,
            url_mem,
            root_mem,
            original.len() as u64,
            &index_mem,
            barrier.clone(),
        )
        .unwrap();
    let inst_mem = host.spawn_abi_app(s_mem, wasm, 4, 4).unwrap();

    for frame in 1u8..=3u8 {
        let t0 = Instant::now();
        host.step_interactive_session(s_mem, inst_mem, surf_mem, 16, u64::from(frame) * 16)
            .unwrap();
        assert!(
            t0.elapsed() < Duration::from_millis(50),
            "frame {frame} bloqueó: {:?}",
            t0.elapsed()
        );
        assert_eq!(
            host.surface_pixel(s_mem, surf_mem, 0, 0),
            Ok(Some(ColorRgba::new(0, 0, 200, 255)))
        );
        assert_eq!(
            host.surface_pixel(s_mem, surf_mem, 1, 0),
            Ok(Some(ColorRgba::new(frame, 0, 0, 255)))
        );
    }
    barrier.wait_entered(2);
    assert_eq!(host.blocks_session_inflight(s_mem), Ok(2));

    barrier.release();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while Instant::now() < deadline {
        host.step_interactive_session(s_mem, inst_mem, surf_mem, 16, 100)
            .unwrap();
        if host.surface_pixel(s_mem, surf_mem, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255))) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(ready, "la lectura progresiva no completó a tiempo");
    assert_eq!(
        host.surface_pixel(s_mem, surf_mem, 2, 0),
        Ok(Some(ColorRgba::new(
            original[0],
            original[1],
            original[2],
            original[3]
        )))
    );
    assert_eq!(
        host.surface_pixel(s_mem, surf_mem, 3, 0),
        Ok(Some(ColorRgba::new(
            original[65532],
            original[65533],
            original[65534],
            original[65535]
        )))
    );
    assert_eq!(host.blocks_session_inflight(s_mem), Ok(0));

    // 3. Pestaña sobre TLS real (sin descargar el bloque 2 intermedio).
    let mut pack_dummy = Vec::new();
    let dummy_url = NetUrl::parse_https("https://localhost:443/data.bao").unwrap();
    let _ = publish_bao(&dummy_url, &original, &mut pack_dummy).unwrap();
    let tls_server = TestTlsServer::start_ranges(&pki, pack_dummy);
    let tls_port = tls_server.addr().port();
    let tls_url = NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
    let mut pack_tls = Vec::new();
    let (index_tls, root_tls) = publish_bao(&tls_url, &original, &mut pack_tls).unwrap();
    let root_tls = Blake3Hash(*root_tls.as_bytes());
    let origin_tls = VerifiedOrigin::https("localhost", Some(tls_port)).unwrap();
    let tab_tls = host.open_tab(origin_tls.clone()).unwrap();
    let s_tls = host.tab_session(tab_tls).unwrap();
    let e_tls = host
        .host_navigate(s_tls, origin_tls.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    let surf_tls = host
        .create_tab_surface(tab_tls, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let _res_tls = host
        .register_verified_resource(
            s_tls,
            &origin_tls,
            e_tls.generation,
            tls_url,
            tls_server.addr(),
            root_tls,
            original.len() as u64,
            &index_tls,
        )
        .unwrap();
    let inst_tls = host.spawn_abi_app(s_tls, wasm, 4, 4).unwrap();
    let deadline_tls = Instant::now() + Duration::from_secs(5);
    let mut ready_tls = false;
    while Instant::now() < deadline_tls {
        host.step_interactive_session(s_tls, inst_tls, surf_tls, 16, 200)
            .unwrap();
        if host.surface_pixel(s_tls, surf_tls, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255))) {
            ready_tls = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(ready_tls, "la lectura progresiva TLS no completó a tiempo");
    assert_eq!(
        host.surface_pixel(s_tls, surf_tls, 2, 0),
        Ok(Some(ColorRgba::new(
            original[0],
            original[1],
            original[2],
            original[3]
        )))
    );
    assert_eq!(
        host.surface_pixel(s_tls, surf_tls, 3, 0),
        Ok(Some(ColorRgba::new(
            original[65532],
            original[65533],
            original[65534],
            original[65535]
        )))
    );
    // req_a pide bloque 0; req_b cruza frontera 64 KiB (bloques 0 y 1). Bloque 2 nunca se pide.
    assert_eq!(tls_server.served_ranges().len(), 3);

    // Cierre de pestañas libera todas las cuotas e instancias.
    assert_eq!(host.close_tab(tab_none), Ok(true));
    assert_eq!(host.close_tab(tab_mem), Ok(true));
    assert_eq!(host.close_tab(tab_tls), Ok(true));
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 0 })
    );
    assert_eq!(
        host.blocks_async_stats(),
        Ok(wasos_app::AsyncBlocksStats {
            active_resources: 0,
            inflight_reads: 0,
            reserved_bytes: 0,
        })
    );
    assert_eq!(
        host.abi_stats(),
        Ok(wasos_app::AbiStats {
            active_instances: 0
        })
    );
}

#[test]
fn wasm_resource_sandbox_attack() {
    let original = sample_payload(140_000);
    let url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
    let mut pack = Vec::new();
    let (index, root_raw) = publish_bao(&url, &original, &mut pack).unwrap();
    let root = Blake3Hash(*root_raw.as_bytes());
    let atk_wasm = include_bytes!("../fixtures/abi_resource_attack.wasm");
    let prog_wasm = include_bytes!("../fixtures/progressive_v0.wasm");

    let host = wasos_app::boot().unwrap();
    host.set_blocks_async_limits(AsyncBlockLimits::new(4, 2, 4).unwrap())
        .unwrap();

    let o1 = VerifiedOrigin::https("assets.example", None).unwrap();
    let o2 = VerifiedOrigin::https("attacker.example", None).unwrap();
    let t1 = host.open_tab(o1.clone()).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let t2 = host.open_tab(o2.clone()).unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let s2 = host.tab_session(t2).unwrap();
    let e1 = host
        .host_navigate(s1, o1.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    let e2 = host
        .host_navigate(s2, o2.clone(), AppRoute::parse("/").unwrap())
        .unwrap();

    let b1 = Arc::new(BarrierTransport::new(pack.clone()));
    let _r1 = host
        .register_verified_resource_with_transport(
            s1,
            &o1,
            e1.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            b1.clone(),
        )
        .unwrap();
    let inst_prog = host.spawn_abi_app(s1, prog_wasm, 4, 4).unwrap();
    let inst_atk = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();

    // Arranca lectura sana en s1.
    host.step_interactive_session(s1, inst_prog, surf1, 16, 16)
        .unwrap();
    b1.wait_entered(2);

    // Modo 1: s2 intenta leer/sondear/cancelar IDs de s1 -> -5 (WrongOwner).
    let rep1 = host.step_abi_app(s2, inst_atk, 1, 20, Vec::new()).unwrap();
    assert_eq!(rep1.logs, vec!["ok1"]);

    // Modo 2: sobre recurso corrupto propio de s2 -> OOB, rangos inválidos y out_cap pequeño.
    let b2 = Arc::new(BarrierTransport::new(pack.clone()));
    b2.corrupt_first_byte.store(true, Ordering::Release);
    let _r2 = host
        .register_verified_resource_with_transport(
            s2,
            &o2,
            e2.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            b2.clone(),
        )
        .unwrap();
    let rep2 = host.step_abi_app(s2, inst_atk, 2, 30, Vec::new()).unwrap();
    assert_eq!(rep2.logs, vec!["ok2"]);
    b2.release();

    // Modo 3: tras soltar transporte corrupto -> -3 sin tocar buffer centinela ni cobrar bytes.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_corrupt = false;
    while Instant::now() < deadline {
        let rep3 = host.step_abi_app(s2, inst_atk, 3, 40, Vec::new()).unwrap();
        if rep3.logs == vec!["corrupt_clean"] {
            saw_corrupt = true;
            break;
        }
        assert_eq!(rep3.logs, vec!["pending"]);
        thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_corrupt, "no se reportó fallo corrupt_clean");
    assert_eq!(host.blocks_session_bytes(s2), Ok(0));

    // Modo 2 + nav_reload -> modo 3 reporta stale_clean.
    let b2_stale = Arc::new(BarrierTransport::new(pack.clone()));
    let _r2_stale = host
        .register_verified_resource_with_transport(
            s2,
            &o2,
            e2.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            b2_stale.clone(),
        )
        .unwrap();
    // Registrar un segundo recurso en s2: revocamos el corrupto para que índice 0 sea el sano.
    assert_eq!(host.revoke_verified_resource(s2, _r2), Ok(true));
    let rep2b = host.step_abi_app(s2, inst_atk, 2, 50, Vec::new()).unwrap();
    assert_eq!(rep2b.logs, vec!["ok2"]);
    b2_stale.wait_entered(1);
    let e2_new = host.nav_reload(s2).unwrap();
    assert_eq!(host.blocks_session_inflight(s2), Ok(0));
    let rep3b = host.step_abi_app(s2, inst_atk, 3, 60, Vec::new()).unwrap();
    assert_eq!(rep3b.logs, vec!["stale_clean"]);
    assert_eq!(host.blocks_session_bytes(s2), Ok(0));
    b2_stale.release();

    // Modo 4: inundación de cuota con max_inflight_per_session = 2 -> quota_hit.
    let b2_quota = Arc::new(BarrierTransport::new(pack.clone()));
    let _r2_quota = host
        .register_verified_resource_with_transport(
            s2,
            &o2,
            e2_new.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            b2_quota.clone(),
        )
        .unwrap();
    let inst_atk2 = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();
    let rep4 = host.step_abi_app(s2, inst_atk2, 4, 70, Vec::new()).unwrap();
    assert_eq!(rep4.logs, vec!["quota_hit"]);
    assert_eq!(host.blocks_session_inflight(s2), Ok(2));

    // destroy_abi_app cancela automáticamente las lecturas de inst_atk2.
    host.destroy_abi_app(s2, inst_atk2).unwrap();
    assert_eq!(host.blocks_session_inflight(s2), Ok(0));
    assert_eq!(host.blocks_session_reserved_bytes(s2), Ok(0));
    b2_quota.release();

    // Modo 5: cancelación propia desde Wasm.
    let inst_atk3 = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();
    let rep5 = host.step_abi_app(s2, inst_atk3, 5, 80, Vec::new()).unwrap();
    assert_eq!(rep5.logs, vec!["cancel_ok"]);
    assert_eq!(host.blocks_session_inflight(s2), Ok(0));

    // s1 sigue sana y completa al soltar su barrera.
    b1.release();
    let deadline_s1 = Instant::now() + Duration::from_secs(5);
    let mut s1_ok = false;
    while Instant::now() < deadline_s1 {
        host.step_interactive_session(s1, inst_prog, surf1, 16, 90)
            .unwrap();
        if host.surface_pixel(s1, surf1, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255))) {
            s1_ok = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(s1_ok, "la sesión sana s1 debió completar sin daño");

    // Retirada en caliente de blocks con instancia viva: siguiente paso no falla ni hace trap.
    assert!(host.remove_blocks());
    assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
    let inst_prog2 = host.spawn_abi_app(s1, prog_wasm, 4, 4).unwrap();
    let rep_fb = host
        .step_interactive_session(s1, inst_prog2, surf1, 16, 100)
        .unwrap();
    assert!(rep_fb.presented.is_some());
    assert_eq!(
        host.surface_pixel(s1, surf1, 0, 0),
        Ok(Some(ColorRgba::new(80, 80, 80, 255)))
    );
}
