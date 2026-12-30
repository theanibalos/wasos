use super::common::mp4::{
    CHILD_LOCK, FIX_COUNTER, generate_med00_mp4, generate_movie, generate_mus01_m4a, helper_binary,
    live_children, player_wasm_bytes,
};
use std::fs;
use std::sync::atomic::Ordering;
use std::time::Duration;
use wasos_protocol::{MediaStreamState, VerifiedOrigin};

#[test]
fn concurrent_egui_two_movies_and_music() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-perf04-mix-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_movie(&dir, "testsrc2=size=1920x1080:rate=30");
    let music = generate_mus01_m4a(&dir);
    let helper = helper_binary();
    let host = wasos_app::boot().unwrap();
    host.set_async_media_open(true);
    let mut players = Vec::new();
    for path in [&mp4, &mp4, &music] {
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let loaded = host
            .load_local_wasm(session, origin, &player_wasm_bytes(), 320, 180, None)
            .unwrap();
        let nav = host.nav_current(session).unwrap().unwrap().generation;
        let (pb, _) = host
            .media_open_mp4_fixture(session, nav, path, &helper)
            .unwrap();
        players.push((session, loaded.instance, pb));
    }
    let tab = host
        .open_tab(VerifiedOrigin::local("egui_demo.wasm").unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let active = host.tab_session(tab).unwrap();
    let scene = host
        .spawn_abi_app(
            active,
            include_bytes!("../../../../www/egui_demo.wasm"),
            320,
            240,
        )
        .unwrap();
    let mut first = None;
    let mut changed = false;
    let mut ended = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    for turn in 1..=600u64 {
        assert!(std::time::Instant::now() < deadline);
        for &(s, app, _) in &players {
            host.step_abi_app(s, app, 16, turn * 16, Vec::new())
                .unwrap();
            host.complete_gpu_session_inflight(s);
        }
        let report = host
            .step_abi_app(active, scene, 16, turn * 16, Vec::new())
            .unwrap();
        assert!(report.gpu_submitted);
        if turn % 10 == 1 {
            let pixels = host.render_gpu_offscreen(active, 320, 240).unwrap();
            changed |= first.get_or_insert_with(|| pixels.clone()) != &pixels;
        }
        host.complete_gpu_session_inflight(active);
        host.audio_drain_all(768).unwrap();
        let (s, _, pb) = players[2];
        let track = host.media_playback_info(s, pb).unwrap();
        if track.state == MediaStreamState::Ended {
            assert!(
                track.clock_ms >= 1980,
                "pista cortada a {} ms",
                track.clock_ms
            );
            ended = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(ended && changed);
    for &(s, _, pb) in &players[..2] {
        let info = host.media_playback_info(s, pb).unwrap();
        assert_eq!((info.width, info.height), (1920, 1080));
        assert_eq!(info.video_bytes_copied, 0);
        assert!(info.clock_ms >= 1500 && info.frames_dropped_late > 0);
    }
    assert!(host.remove_media());
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert!(live_children().is_empty());
    fs::remove_dir_all(dir).unwrap();
}

fn exercise_concurrent_playback(revoke: bool) {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-perf04-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_media());
    host.install_media_with_limits(wasos_protocol::MediaLimits {
        max_decoders_total: 2,
        max_decoders_per_session: 1,
        ..Default::default()
    })
    .unwrap();
    host.set_async_media_open(true);
    let open = || {
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(s, origin, &wasm, 320, 180, None)
            .unwrap();
        let nav = host.nav_current(s).unwrap().unwrap().generation;
        let (id, token) = host.media_open_mp4_fixture(s, nav, &mp4, &helper).unwrap();
        (s, app.instance, id, token, tab)
    };
    let a = open();
    #[cfg(target_os = "linux")]
    if revoke {
        // Detener únicamente el auxiliar recién creado por este ensayo.
        let children = live_children();
        assert_eq!(children.len(), 1);
        let pid = children[0];
        assert_eq!(
            fs::read_link(format!("/proc/{pid}/exe")).unwrap(),
            helper.canonicalize().unwrap()
        );
        assert!(
            std::process::Command::new("kill")
                .args(["-STOP", &pid.to_string()])
                .status()
                .unwrap()
                .success()
        );
    }
    let b = open();
    let started = std::time::Instant::now();
    for (s, app, id, _, _) in [a, b] {
        host.step_abi_app(s, app, 16, 16, Vec::new()).unwrap();
        // El primer turno solo despacha. Nunca espera al auxiliar para consumir el lote.
        assert_eq!(host.media_playback_info(s, id).unwrap().frames_presented, 0);
    }
    assert_eq!(host.media_stats().unwrap().active_helpers, 2);
    assert_eq!(
        host.media_open_helper_session(a.0),
        Err(wasos_protocol::MediaError::QuotaExceeded)
    );
    if revoke {
        assert!(!host.media_revoke_source(b.0, a.3));
        assert!(host.media_revoke_source(a.0, a.3));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "se esperó al timeout del auxiliar"
        );
        assert!(host.media_playback_info(a.0, a.2).is_err());
        assert_eq!(host.media_stats().unwrap().active_helpers, 1);
        assert_eq!(
            host.media_open_helper_session(b.0),
            Err(wasos_protocol::MediaError::QuotaExceeded)
        );
    } else {
        host.media_playback_seek(a.0, a.2, 500).unwrap();
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut now = 16;
    host.activate_tab(b.4).unwrap();
    loop {
        assert!(std::time::Instant::now() < deadline, "sin progreso A/V");
        now += 16;
        let mut ready = true;
        for (s, app, id, _, _) in [a, b] {
            if revoke && s == a.0 {
                continue;
            }
            host.step_abi_app(s, app, 16, now, Vec::new()).unwrap();
            let info = host.media_playback_info(s, id).unwrap();
            if s == a.0 {
                if now < 160 || host.media_playback_info(b.0, b.2).unwrap().frames_presented < 3 {
                    assert_eq!(info.video_bytes_copied, 0);
                } else {
                    host.activate_tab(a.4).unwrap();
                    if let Some(pts) = info.last_presented_pts_ms {
                        assert!(pts >= 500);
                    }
                }
            }

            assert!(info.pending_video_frames <= 4 && info.pending_audio_bytes <= 65536);
            ready &= info.frames_presented >= 3 && info.audio_bytes_copied > 0;
        }
        host.audio_drain_all(768).unwrap();
        if ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    if !revoke {
        assert!(host.media_revoke_source(a.0, a.3));
    }
    assert!(host.media_revoke_source(b.0, b.3));
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert!(live_children().is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_playback_progress() {
    exercise_concurrent_playback(false);
}

#[test]
fn concurrent_playback_revocation_attack() {
    exercise_concurrent_playback(true);
}

#[test]
fn local_mp4_fixture_playback() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-med05a-play-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();

    let loaded = host
        .load_local_wasm(session, origin, &wasm, 320, 180, None)
        .unwrap();
    let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

    let (pb_id, _src_tok) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .expect("abrir fixture MP4 de MED00");
    assert_eq!(host.media_stats().unwrap().active_helpers, 1);

    let mut first_img: Option<Vec<u8>> = None;
    let mut video_changed = false;
    let mut saw_first_frame = false;
    let mut time_ms = 0u64;
    let mut ended = false;

    for _ in 0..160 {
        time_ms += 16;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
            .unwrap();
        let info = host.media_playback_info(session, pb_id).unwrap();
        if !saw_first_frame && info.last_presented_pts_ms.is_some() {
            assert_eq!(info.last_presented_pts_ms, Some(0));
            saw_first_frame = true;
        }
        if info.last_presented_pts_ms.is_some() {
            let img = host.render_gpu_offscreen(session, 64, 36).unwrap();
            video_changed |= first_img.get_or_insert_with(|| img.clone()) != &img;
        }
        host.audio_drain_all(1_920).unwrap();
        if info.state == MediaStreamState::Ended {
            ended = true;
            break;
        }
    }

    let final_info = host.media_playback_info(session, pb_id).unwrap();
    assert!(saw_first_frame, "no se presentó el primer frame");
    assert!(
        video_changed,
        "la imagen decodificada no cambió durante la reproducción"
    );
    assert!(ended, "no alcanzó EOF: {final_info:?}");
    assert!(
        final_info.clock_ms >= 2_800,
        "reloj PCM insuficiente: {} ms",
        final_info.clock_ms
    );
    let astats = host.audio_stats().unwrap();
    assert!(
        astats.total_frames_written >= 140_000,
        "pocas muestras de audio escritas: {}",
        astats.total_frames_written
    );
    assert!(
        astats.total_frames_played >= 140_000,
        "pocas muestras de audio reproducidas: {}",
        astats.total_frames_played
    );
    assert!(final_info.video_bytes_copied > 0);
    assert!(final_info.audio_bytes_copied > 0);

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    assert_eq!(host.media_playback_stats().active_audio_streams, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn local_mp4_fixture_revoked() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-med05a-rev-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    let host = wasos_app::boot().unwrap();
    let origin1 = VerifiedOrigin::local("player.wasm").unwrap();
    let origin2 = VerifiedOrigin::local("vecina.wasm").unwrap();
    let tab1 = host.open_tab(origin1.clone()).unwrap();
    let tab2 = host.open_tab(origin2.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let s2 = host.tab_session(tab2).unwrap();

    let app1 = host
        .load_local_wasm(s1, origin1, &wasm, 320, 180, None)
        .unwrap();
    // Pestaña vecina independiente (modo standalone sin fixture).
    let app2 = host
        .load_local_wasm(s2, origin2, &wasm, 160, 120, None)
        .unwrap();
    let nav1 = host.nav_current(s1).unwrap().unwrap().generation;

    let (pb1, src1) = host
        .media_open_mp4_fixture(s1, nav1, &mp4, &helper)
        .unwrap();

    for i in 1..=10u64 {
        let _ = host
            .step_abi_app(s1, app1.instance, 16, i * 16, Vec::new())
            .unwrap();
        let _ = host
            .step_abi_app(s2, app2.instance, 16, i * 16, Vec::new())
            .unwrap();
        host.audio_drain_all(1_920).unwrap();
    }
    let before = host.media_playback_info(s1, pb1).unwrap();
    assert!(before.frames_presented >= 2);
    let written_before = host.audio_stats().unwrap().total_frames_written;
    assert!(written_before > 0);

    // Revocar la concesión a mitad de reproducción.
    assert!(host.media_revoke_source(s1, src1));
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    // Tras revocar, cesan audio y vídeo en tab1 mientras tab2 sigue viva.
    for i in 11..=16u64 {
        let _ = host
            .step_abi_app(s1, app1.instance, 16, i * 16, Vec::new())
            .unwrap();
        let r2 = host
            .step_abi_app(s2, app2.instance, 16, i * 16, Vec::new())
            .unwrap();
        assert!(
            r2.presented.is_some(),
            "la pestaña vecina debe seguir presentando"
        );
    }
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(
        host.audio_stats().unwrap().total_frames_written,
        written_before
    );

    host.close_tab(tab1).unwrap();
    host.close_tab(tab2).unwrap();
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn local_mp4_playback() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-med06-play-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let app = host
        .load_local_wasm(session, origin, &wasm, 320, 180, None)
        .unwrap();
    let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

    let (pb_id, _src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .unwrap();

    // 1. Arranque y reproducción inicial (resolución 1280x720).
    for i in 1..=12u64 {
        let _ = host
            .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
            .unwrap();
        host.audio_drain_all(1_600).unwrap();
    }
    let info = host.media_playback_info(session, pb_id).unwrap();
    assert_eq!((info.width, info.height), (1280, 720));
    assert!(info.frames_presented >= 2);
    assert!(info.clock_ms > 0);
    assert_eq!(info.volume_pct, 100);

    // 2. Pausa y reanudación.
    host.media_playback_set_paused(session, pb_id, true)
        .unwrap();
    let paused_info = host.media_playback_info(session, pb_id).unwrap();
    assert!(paused_info.paused);
    let _ = host
        .step_abi_app(session, app.instance, 33, 500, Vec::new())
        .unwrap();
    let still_paused = host.media_playback_info(session, pb_id).unwrap();
    assert_eq!(still_paused.frames_presented, paused_info.frames_presented);
    host.media_playback_set_paused(session, pb_id, false)
        .unwrap();

    // 3. Volumen (50% y 0% silencio) sin mutar estado de sesión ajena.
    host.media_playback_set_volume(session, pb_id, 50).unwrap();
    assert_eq!(
        host.media_playback_info(session, pb_id).unwrap().volume_pct,
        50
    );
    host.media_playback_set_volume(session, pb_id, 0).unwrap();
    assert_eq!(
        host.media_playback_info(session, pb_id).unwrap().volume_pct,
        0
    );
    host.media_playback_set_volume(session, pb_id, 100).unwrap();

    // 4. Búsqueda hacia adelante (1500 ms) y hacia atrás (0 ms).
    let gen_before = host.media_playback_info(session, pb_id).unwrap().generation;
    let gen_fwd = host.media_playback_seek(session, pb_id, 1_500).unwrap();
    assert!(gen_fwd.0 > gen_before.0);
    let after_fwd = host.media_playback_info(session, pb_id).unwrap();
    assert_eq!(after_fwd.position_ms, 1_500);
    assert_eq!(after_fwd.last_presented_pts_ms, None);

    for i in 1..=8u64 {
        let _ = host
            .step_abi_app(session, app.instance, 33, 600 + i * 33, Vec::new())
            .unwrap();
        host.audio_drain_all(1_600).unwrap();
    }
    let fwd_playing = host.media_playback_info(session, pb_id).unwrap();
    assert!(fwd_playing.clock_ms >= 1_500);
    if let Some(pts) = fwd_playing.last_presented_pts_ms {
        assert!(pts >= 1_500, "frame previo tras seek adelante: pts={pts}");
    }

    let gen_back = host.media_playback_seek(session, pb_id, 0).unwrap();
    assert!(gen_back.0 > gen_fwd.0);
    let after_back = host.media_playback_info(session, pb_id).unwrap();
    assert_eq!(after_back.position_ms, 0);
    assert_eq!(after_back.last_presented_pts_ms, None);
    for i in 1..=6u64 {
        let _ = host
            .step_abi_app(session, app.instance, 33, 950 + i * 33, Vec::new())
            .unwrap();
        host.audio_drain_all(1_600).unwrap();
    }
    let final_info = host.media_playback_info(session, pb_id).unwrap();
    assert!(final_info.frames_presented > 0);
    assert!(final_info.video_bytes_copied > 0);
    assert!(final_info.audio_bytes_copied > 0);
    let drift_ms = final_info
        .last_presented_pts_ms
        .map(|pts| final_info.clock_ms.abs_diff(pts))
        .unwrap_or(0);
    eprintln!(
        "MED06 metrics: {}x{} frames={} dropped={} drift_ms={} video_bytes={} audio_bytes={} clock_ms={}",
        final_info.width,
        final_info.height,
        final_info.frames_presented,
        final_info.frames_dropped_late,
        drift_ms,
        final_info.video_bytes_copied,
        final_info.audio_bytes_copied,
        final_info.clock_ms
    );

    // 5. Cierre limpio y liberación total.
    host.close_tab(tab).unwrap();
    let pstats = host.media_playback_stats();
    assert_eq!(pstats.active_playbacks, 0);
    assert_eq!(pstats.active_plane_textures, 0);
    assert_eq!(pstats.active_audio_streams, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn local_mp4_seek_close_attack() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-med06-atk-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let app = host
        .load_local_wasm(session, origin, &wasm, 320, 180, None)
        .unwrap();
    let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

    let (pb_id, _src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .unwrap();

    for i in 1..=6u64 {
        let _ = host
            .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
            .unwrap();
        host.audio_drain_all(1_600).unwrap();
    }
    let gen1 = host.media_playback_info(session, pb_id).unwrap().generation;

    // Seek adelante -> generación cambia; frame atrasado de gen1 debe rechazarse.
    let gen2 = host.media_playback_seek(session, pb_id, 1_000).unwrap();
    assert!(gen2.0 > gen1.0);
    let stale_audio = wasos_app::DecodedAudioFrame {
        meta: wasos_protocol::MediaAudioFrame {
            lease: wasos_protocol::MediaBufferLease::new(
                wasos_protocol::MediaFrameLeaseId(99),
                session,
                wasos_protocol::MediaDecoderId(1),
                gen1,
                wasos_protocol::MediaTrackId(2),
                32,
            )
            .unwrap(),
            format: wasos_protocol::AudioFormat::new(
                48_000,
                2,
                wasos_protocol::AudioSampleFormat::PcmF32,
            )
            .unwrap(),
            frame_count: 4,
            offset_bytes: 0,
            byte_len: 32,
            pts: 100,
            pts_ms: 100,
            duration_ticks: 21,
        },
        data: vec![0u8; 32],
    };
    assert_eq!(
        host.media_playback_submit_audio(session, pb_id, gen1, nav_gen, stale_audio),
        Err(wasos_protocol::MediaError::StaleGeneration)
    );
    assert!(
        host.media_playback_info(session, pb_id)
            .unwrap()
            .stale_outputs_rejected
            >= 1
    );

    // Seek adicional justo antes de cerrar la pestaña.
    let gen3 = host.media_playback_seek(session, pb_id, 2_000).unwrap();
    assert!(gen3.0 > gen2.0);
    host.close_tab(tab).unwrap();

    let pstats = host.media_playback_stats();
    assert_eq!(pstats.active_playbacks, 0);
    assert_eq!(pstats.active_plane_textures, 0);
    assert_eq!(pstats.active_audio_streams, 0);
    assert_eq!(pstats.pending_video_frames, 0);
    assert_eq!(pstats.pending_audio_bytes, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}
