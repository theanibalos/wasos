use super::common::{
    AUDIO_FRAMES_PER_VIDEO, LoopbackServer, PLAYER_WASM, YUV_BLUE, YUV_GREEN, YUV_RED,
    build_av_stream, publish_av, pump_frames, wait_for_error_frame, wait_for_gpu_color,
};
use std::thread;
use std::time::{Duration, Instant};
use wasos_protocol::{AbiEvent, AbiEventKind, VerifiedOrigin};

#[test]
fn progressive_av_sync_playback() {
    // M41 (PLY01): lista de reproducción por carpeta, modos de bucle y glifos A-Z (~25 KiB).
    assert!(PLAYER_WASM.len() < 32 * 1024);
    let colors = [
        YUV_RED,   // 0 (0 ms)
        YUV_GREEN, // 1 (20 ms)
        YUV_BLUE,  // 2 (40 ms)
        YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED,
        YUV_GREEN, // 12 (240 ms, inside block 1 of WASBAO02!)
        YUV_GREEN, // 13
        YUV_GREEN, // 14
        YUV_GREEN, // 15
    ];
    let stream = build_av_stream(&colors);
    // Spans at least 2 WASBAO02 64 KiB blocks.
    assert!(stream.len() > 65_536);

    let server = LoopbackServer::start();
    let port = server.port();
    publish_av(
        &server,
        "/player.wasm",
        "/media/av.bao",
        "/media/av.idx",
        &stream,
    );
    server.set("/standalone.wasm", PLAYER_WASM.to_vec());

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();
    let tab1 = host.open_tab(origin.clone()).unwrap();
    let sid1 = host.tab_session(tab1).unwrap();
    let tab2 = host.open_tab(origin).unwrap();
    let sid2 = host.tab_session(tab2).unwrap();

    let loaded = host
        .navigate_and_load_wasm(
            sid1,
            server.addr,
            &format!("http://localhost:{port}/player.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav1 = host.nav_current(sid1).unwrap().unwrap();
    let ids = host
        .auto_mount_manifest(sid1, server.addr, &loaded.url, nav1.generation)
        .unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);

    let mut t = 0u64;
    // Frame 0 (RED) arrives and is presented at audio_clock_ms == 0.
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 0, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);
    // Without draining audio, video stays strictly on RED (clock-synced).
    pump_frames(&host, sid1, loaded.instance, 10, &mut t);
    let px_stay_red = host.render_gpu_offscreen(sid1, 8, 8).unwrap();
    assert!(px_stay_red[0] >= 240 && px_stay_red[1] <= 15 && px_stay_red[2] <= 15);

    // Drain 1 video frame of audio (960 frames = 20 ms) -> flips to GREEN.
    assert!(host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap() > 0);
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 1, &mut t);

    // Drain another 20 ms -> flips to BLUE.
    let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 2, &mut t);

    // Pause via Space key: drains & extra steps do not advance video or keep reads in flight.
    t += 16;
    let _ = host
        .step_abi_app(
            sid1,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: 32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
    let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO * 4).unwrap();
    pump_frames(&host, sid1, loaded.instance, 8, &mut t);
    let paused_px = host.render_gpu_offscreen(sid1, 8, 8).unwrap();
    assert!(paused_px[2] >= 240 && paused_px[0] <= 15 && paused_px[1] <= 15);

    // Resume via Space key and drain across the WASBAO02 block boundary to frame 12 (GREEN).
    t += 16;
    let _ = host
        .step_abi_app(
            sid1,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: 32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    for _ in 0..10 {
        pump_frames(&host, sid1, loaded.instance, 8, &mut t);
        let _ = host.render_gpu_offscreen(sid1, 8, 8);
        let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
    }
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 1, &mut t);

    // Standalone tab (404 manifest) draws fallback frame without opening audio/GPU resources.
    let standalone = host
        .navigate_and_load_wasm(
            sid2,
            server.addr,
            &format!("http://localhost:{port}/standalone.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav2 = host.nav_current(sid2).unwrap().unwrap();
    assert!(
        host.auto_mount_manifest(sid2, server.addr, &standalone.url, nav2.generation)
            .unwrap()
            .is_empty()
    );
    let s_rep = host
        .step_abi_app(sid2, standalone.instance, 16, 16, Vec::new())
        .unwrap();
    let (_, _, rgba) = s_rep.presented.expect("standalone fallback frame");
    assert_eq!(&rgba[0..4], &[28, 86, 122, 255]);

    // Closing both tabs releases GPU VRAM, audio streams and verified block resources.
    assert_eq!(host.close_tab(tab1), Ok(true));
    assert_eq!(host.close_tab(tab2), Ok(true));
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.gpu_stats().unwrap().active_pipelines, 0);
    let audio = host.audio_stats().unwrap();
    assert_eq!(audio.active_streams, 0);
    assert_eq!(audio.buffered_bytes, 0);
    let blocks = host.blocks_async_stats().unwrap();
    assert_eq!(blocks.active_resources, 0);
    assert_eq!(blocks.inflight_reads, 0);
    assert_eq!(blocks.reserved_bytes, 0);
}

#[test]
fn progressive_av_tamper_and_shutdown_attack() {
    let colors = [
        YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED,
        YUV_RED, YUV_RED, YUV_GREEN, YUV_GREEN, YUV_BLUE, YUV_BLUE,
    ];
    let good_stream = build_av_stream(&colors);
    assert!(good_stream.len() > 65_536);

    let mut bad_header_stream = good_stream.clone();
    bad_header_stream[0..8].copy_from_slice(b"EVILAV!\0");

    let server = LoopbackServer::start();
    let port = server.port();
    let good_pack = publish_av(
        &server,
        "/player.wasm",
        "/media/good.bao",
        "/media/good.idx",
        &good_stream,
    );
    publish_av(
        &server,
        "/tamper.wasm",
        "/media/tamper.bao",
        "/media/tamper.idx",
        &good_stream,
    );
    publish_av(
        &server,
        "/badhdr.wasm",
        "/media/badhdr.bao",
        "/media/badhdr.idx",
        &bad_header_stream,
    );

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();

    // 1. Cabecera WASAV01 inválida dentro de WASBAO02 válido: rechaza limpio sin audio ni GPU.
    let t_bad = host.open_tab(origin.clone()).unwrap();
    let s_bad = host.tab_session(t_bad).unwrap();
    let bad_app = host
        .navigate_and_load_wasm(
            s_bad,
            server.addr,
            &format!("http://localhost:{port}/badhdr.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let bad_nav = host.nav_current(s_bad).unwrap().unwrap();
    host.auto_mount_manifest(s_bad, server.addr, &bad_app.url, bad_nav.generation)
        .unwrap();
    let mut t = 0u64;
    let _ = wait_for_error_frame(&host, s_bad, bad_app.instance, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.close_tab(t_bad), Ok(true));

    // 2. Bloque 1 alterado en mitad de la reproducción: tab1 entra en error y cierra audio;
    //    tab2 con un stream sano sigue reproduciendo sin interferencia.
    let tab1 = host.open_tab(origin.clone()).unwrap();
    let sid1 = host.tab_session(tab1).unwrap();
    let tab2 = host.open_tab(origin).unwrap();
    let sid2 = host.tab_session(tab2).unwrap();

    let app1 = host
        .navigate_and_load_wasm(
            sid1,
            server.addr,
            &format!("http://localhost:{port}/tamper.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav1 = host.nav_current(sid1).unwrap().unwrap();
    host.auto_mount_manifest(sid1, server.addr, &app1.url, nav1.generation)
        .unwrap();

    let app2 = host
        .navigate_and_load_wasm(
            sid2,
            server.addr,
            &format!("http://localhost:{port}/player.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav2 = host.nav_current(sid2).unwrap().unwrap();
    host.auto_mount_manifest(sid2, server.addr, &app2.url, nav2.generation)
        .unwrap();

    let _ = wait_for_gpu_color(&host, sid1, app1.instance, 0, &mut t);
    let _ = wait_for_gpu_color(&host, sid2, app2.instance, 0, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 2);

    // Corromper el segundo bloque del paquete de tab1 después de arrancar.
    let mut corrupt = server.get("/media/tamper.bao");
    let tail_pos = corrupt.len() - 32;
    corrupt[tail_pos] ^= 0xff;
    server.set("/media/tamper.bao", corrupt);
    server.set("/media/good.bao", good_pack);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut tab1_failed = false;
    while !tab1_failed {
        t += 16;
        let rep1 = host
            .step_abi_app(sid1, app1.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host
            .step_abi_app(sid2, app2.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
        if let Some((_, _, ref rgba)) = rep1.presented
            && &rgba[0..4] == &[120, 24, 24, 255]
        {
            tab1_failed = true;
            break;
        }
        assert!(Instant::now() < deadline, "tab1 no detectó bloque alterado");
        thread::sleep(Duration::from_millis(2));
    }
    assert!(tab1_failed);
    // Solo queda vivo el stream de audio de tab2.
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);

    // 3. Recarga invalida recursos de tab2 y shutdown bajo carga limpia todo a cero.
    let _ = host.nav_reload(sid2).unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);
    host.shutdown();
    assert_eq!(host.active_sessions(), 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.gpu_stats().unwrap().active_pipelines, 0);
    let audio = host.audio_stats().unwrap();
    assert_eq!(audio.active_streams, 0);
    assert_eq!(audio.buffered_bytes, 0);
    let blocks = host.blocks_async_stats().unwrap();
    assert_eq!(blocks.active_resources, 0);
    assert_eq!(blocks.inflight_reads, 0);
    assert_eq!(blocks.reserved_bytes, 0);
}

#[test]
fn lab_player_visible() {
    // Con el laboratorio activo se puede repetir contra los archivos locales reales.
    let server = LoopbackServer::start();
    let (addr, path) = match std::env::var("WASOS_LAB_PLAYER") {
        Ok(name) => {
            assert!(matches!(
                name.as_str(),
                "player" | "player2" | "player3" | "player4"
            ));
            ("127.0.0.1:8080".parse().unwrap(), format!("/{name}.wasm"))
        }
        Err(_) => {
            let stream = build_av_stream(&[YUV_RED, YUV_GREEN, YUV_BLUE]);
            publish_av(
                &server,
                "/player.wasm",
                "/player.bao",
                "/player.idx",
                &stream,
            );
            (server.addr, "/player.wasm".to_owned())
        }
    };
    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(addr.port())).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let url = format!("http://localhost:{}{}", addr.port(), path);
    let previous = if path == "/player.wasm" && addr != server.addr {
        // La última tarjeta se ve al bajar hasta el final de la cuadrícula de dos columnas.
        let index = host
            .navigate_and_load_wasm(
                session,
                addr,
                "http://localhost:8080/index.wasm",
                800,
                484,
                None,
                None,
            )
            .unwrap();
        host.step_abi_app(session, index.instance, 16, 0, vec![])
            .unwrap();
        let event = |kind, a, b| AbiEvent { kind, a, b, c: 0 };
        let report = host
            .step_abi_app(
                session,
                index.instance,
                16,
                16,
                vec![
                    event(AbiEventKind::Wheel, (-20i32) as u32, 0),
                    event(AbiEventKind::MouseDown, 540, 380),
                ],
            )
            .unwrap();
        let request = report.nav_request.expect("clic en Player Media");
        let decision = host.evaluate_nav_request(&index.origin, &request).unwrap();
        assert!(
            matches!(decision, wasos_protocol::NavDecision::LoadSameOrigin { target_url, .. } if target_url == url)
        );
        Some(index.instance)
    } else {
        None
    };
    let loaded = host
        .navigate_and_load_wasm(session, addr, &url, 64, 64, None, previous)
        .unwrap();
    let generation = host.nav_current(session).unwrap().unwrap().generation;
    assert_eq!(
        host.auto_mount_manifest(session, addr, &loaded.url, generation)
            .unwrap()
            .len(),
        1
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut first = None;
    let mut changed = false;
    let mut previous = 0;
    let mut time = 0;
    // En laboratorio comprobar la reproducción hasta la última muestra de cada parte.
    let expected = if addr == server.addr {
        3 * AUDIO_FRAMES_PER_VIDEO as u64
    } else {
        let manifest = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/player-media")
                .join(format!("{}.wasman", &path[1..])),
        )
        .unwrap();
        let size: u64 = manifest
            .lines()
            .nth(1)
            .unwrap()
            .split('\t')
            .nth(3)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!((size - 16) % 13824, 0);
        (size - 16) / 13824 * 1920
    };
    loop {
        time += 16;
        let rep = host
            .step_abi_app(session, loaded.instance, 16, time, Vec::new())
            .unwrap();
        let stats = host.audio_stats().unwrap();
        assert!(
            Instant::now() < deadline,
            "reproducción detenida: {stats:?}"
        );
        if rep.gpu_submitted && stats.total_frames_written > previous {
            let image = host.render_gpu_offscreen(session, 32, 32).unwrap();
            changed |= first.get_or_insert_with(|| image.clone()) != &image;
            previous = stats.total_frames_written;
        }
        host.audio_drain_all(1920).unwrap();
        if host.audio_stats().unwrap().total_frames_played >= expected {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(changed);
    assert_eq!(host.audio_stats().unwrap().total_frames_written, expected);
    host.close_tab(tab).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn lab_player_missing_resource() {
    let server = LoopbackServer::start();
    let stream = build_av_stream(&[YUV_RED, YUV_GREEN]);
    publish_av(
        &server,
        "/player.wasm",
        "/player.bao",
        "/player.idx",
        &stream,
    );
    server.routes.lock().unwrap().remove("/player.bao");
    let host = wasos_app::boot().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::http_loopback("localhost", Some(server.port())).unwrap())
        .unwrap();
    let session = host.tab_session(tab).unwrap();
    let loaded = host
        .navigate_and_load_wasm(
            session,
            server.addr,
            &format!("http://localhost:{}/player.wasm", server.port()),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let generation = host.nav_current(session).unwrap().unwrap().generation;
    assert_eq!(
        host.auto_mount_manifest(session, server.addr, &loaded.url, generation)
            .unwrap()
            .len(),
        1
    );
    let report = wait_for_error_frame(&host, session, loaded.instance, &mut 0);
    assert!(!report.gpu_submitted);
    assert_eq!(host.audio_stats().unwrap().total_frames_written, 0);
    host.close_tab(tab).unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
    assert_eq!(host.blocks_async_stats().unwrap().reserved_bytes, 0);
}
