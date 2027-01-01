use super::common::mp4::{
    CHILD_LOCK, FIX_COUNTER, generate_med00_mp4, generate_mus01_m4a, helper_binary, live_children,
    player_wasm_bytes,
};
use super::common::wait_for_error_frame;
use std::fs;
use std::sync::atomic::Ordering;
use std::time::Duration;
use wasos_protocol::{AbiEvent, AbiEventKind, MediaStreamState, VerifiedOrigin};

#[test]
fn local_audio_only_playback() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-mus01-play-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let m4a = generate_mus01_m4a(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    for without_gpu in [false, true] {
        let host = wasos_app::boot().unwrap();
        if without_gpu {
            host.remove_gpu();
            assert!(!host.has_gpu_backend());
        }
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(session, origin, &wasm, 320, 180, None)
            .unwrap();
        let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

        let (pb_id, _src) = host
            .media_open_mp4_fixture(session, nav_gen, &m4a, &helper)
            .unwrap();

        let initial = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!((initial.width, initial.height), (0, 0));
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        if !without_gpu {
            assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        }

        // 1. Reproducción inicial: audio avanza sin texturas.
        let mut saw_playing = false;
        for i in 1..=10u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
            let cur = host.media_playback_info(session, pb_id).unwrap();
            if cur.state == MediaStreamState::Playing {
                saw_playing = true;
            }
        }
        let playing = host.media_playback_info(session, pb_id).unwrap();
        assert!(
            saw_playing,
            "audio-only no pasó a Playing (without_gpu={without_gpu}): {playing:?}"
        );
        assert!(playing.audio_bytes_copied > 0);
        assert!(playing.clock_ms > 0);
        assert_eq!(playing.frames_presented, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        if !without_gpu {
            assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        }

        // 2. Pausa: corta stream de audio y no escribe más muestras.
        host.media_playback_set_paused(session, pb_id, true)
            .unwrap();
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        let written_paused = host.audio_stats().unwrap().total_frames_written;
        for i in 11..=14u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        assert_eq!(
            host.audio_stats().unwrap().total_frames_written,
            written_paused
        );

        // 3. Reanudación hasta EOF.
        host.media_playback_set_paused(session, pb_id, false)
            .unwrap();
        let mut ended = false;
        for i in 15..=220u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
            let cur = host.media_playback_info(session, pb_id).unwrap();
            if cur.state == MediaStreamState::Ended {
                ended = true;
                break;
            }
        }
        let final_info = host.media_playback_info(session, pb_id).unwrap();
        assert!(
            ended,
            "audio-only no alcanzó EOF (without_gpu={without_gpu}): {final_info:?}"
        );
        // Drenar cualquier cola residual ya escrita en el anillo de audio.
        for _ in 0..40 {
            let _ = host.media_playback_tick(session, pb_id);
            host.audio_drain_all(1_600).unwrap();
        }
        let drained_info = host.media_playback_info(session, pb_id).unwrap();
        assert!(
            drained_info.clock_ms >= 1_800,
            "reloj PCM insuficiente (without_gpu={without_gpu}): {} ms (eof={})",
            drained_info.clock_ms,
            final_info.clock_ms
        );
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        let astats = host.audio_stats().unwrap();
        assert!(
            astats.total_frames_written >= 85_000,
            "pocas muestras escritas: {}",
            astats.total_frames_written
        );
        assert!(
            astats.total_frames_played >= 85_000,
            "pocas muestras reproducidas: {}",
            astats.total_frames_played
        );

        // 4. Cierre limpio.
        host.close_tab(tab).unwrap();
        let pstats = host.media_playback_stats();
        assert_eq!(pstats.active_playbacks, 0);
        assert_eq!(pstats.active_plane_textures, 0);
        assert_eq!(pstats.active_audio_streams, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        if !without_gpu {
            assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        }
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        host.shutdown();
    }
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn local_audio_only_revoked() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-mus01-rev-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let m4a = generate_mus01_m4a(&dir);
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
    let app2 = host
        .load_local_wasm(s2, origin2, &wasm, 160, 120, None)
        .unwrap();
    let nav1 = host.nav_current(s1).unwrap().unwrap().generation;

    let (pb1, src1) = host
        .media_open_mp4_fixture(s1, nav1, &m4a, &helper)
        .unwrap();

    for i in 1..=8u64 {
        let _ = host
            .step_abi_app(s1, app1.instance, 33, i * 33, Vec::new())
            .unwrap();
        let _ = host
            .step_abi_app(s2, app2.instance, 33, i * 33, Vec::new())
            .unwrap();
        host.audio_drain_all(1_600).unwrap();
    }
    let before = host.media_playback_info(s1, pb1).unwrap();
    assert!(before.audio_bytes_copied > 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    let written_before = host.audio_stats().unwrap().total_frames_written;
    assert!(written_before > 0);

    // Revocar la concesión corta el flujo inmediatamente sin afectar tab2.
    assert!(host.media_revoke_source(s1, src1));
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_audio_streams, 0);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    for i in 9..=14u64 {
        let _ = host
            .step_abi_app(s1, app1.instance, 33, i * 33, Vec::new())
            .unwrap();
        let r2 = host
            .step_abi_app(s2, app2.instance, 33, i * 33, Vec::new())
            .unwrap();
        assert!(
            r2.presented.is_some(),
            "la pestaña vecina debe seguir presentando"
        );
    }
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
fn local_picked_media_playback() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("wasos-player-pick-play-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let _mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    let host = wasos_app::boot().unwrap();
    host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
        .unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let loaded = host
        .load_local_wasm(session, origin, &wasm, 480, 270, None)
        .unwrap();

    // Primer frame: `player.wasm` pasa de `PHASE_INIT` a `PHASE_STANDALONE`.
    let mut time_ms = 16u64;
    let _ = host
        .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
        .unwrap();

    // Encola un MP4 local elegido por el usuario (sin --media-fixture ni Nginx).
    host.queue_picked_file(
        session,
        &dir,
        "muestra_med00.mp4",
        wasos_protocol::FileRights::Read,
    )
    .unwrap();

    // Pulsa 'o' para abrir el selector y lanzar la reproducción.
    let open_ev = AbiEvent {
        kind: AbiEventKind::KeyDown,
        a: b'o' as u32,
        b: 0,
        c: 0,
    };
    time_ms += 16;
    let _ = host
        .step_abi_app(session, loaded.instance, 16, time_ms, vec![open_ev])
        .unwrap();

    assert_eq!(host.media_stats().unwrap().active_helpers, 1);
    assert_eq!(host.media_playback_stats().active_playbacks, 1);

    let mut first_img: Option<Vec<u8>> = None;
    let mut video_changed = false;
    let mut saw_frames = false;
    let mut reached_eof = false;

    for _ in 0..200 {
        time_ms += 16;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
            .unwrap();
        let stats = host.media_playback_stats();
        if stats.frames_presented > 0 {
            saw_frames = true;
            let img = host.render_gpu_offscreen(session, 64, 36).unwrap();
            video_changed |= first_img.get_or_insert_with(|| img.clone()) != &img;
        }
        host.audio_drain_all(1_920).unwrap();
        if stats.active_playbacks == 1
            && host.audio_stats().unwrap().total_frames_played >= 130_000
            && saw_frames
            && video_changed
        {
            reached_eof = true;
            break;
        }
    }

    assert!(saw_frames, "no se presentó ningún frame del MP4 elegido");
    assert!(
        video_changed,
        "la imagen decodificada no cambió durante la reproducción del MP4 elegido"
    );
    assert!(
        reached_eof,
        "no se reprodujo audio suficiente (played={})",
        host.audio_stats().unwrap().total_frames_played
    );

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
fn local_picked_media_denied_and_revoked() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("wasos-player-pick-deny-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let bad_file = dir.join("not_media.mp4");
    fs::write(&bad_file, b"esto no es un archivo multimedia").unwrap();
    let _good_mp4 = generate_med00_mp4(&dir);
    let helper = helper_binary();
    let wasm = player_wasm_bytes();

    // (a) Un FileHandle de solo escritura pasado a media_open es rechazado con 0 helpers.
    let write_only_wasm = wat::parse_str(
        r#"(module
            (import "wasos_v1" "input_poll" (func $input (param i32) (result i32)))
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func $pick (param $rights i32) (result i64)
                (local $rc i32)
                (memory.fill (i32.const 1024) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 1024) (i64.const 1))
                (i32.store16 (i32.const 1032) (i32.const 1))
                (i64.store (i32.const 1056) (i64.extend_i32_u (local.get $rights)))
                (local.set $rc (call $io_submit (i32.const 1024) (i32.const 1)))
                (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                (local.set $rc (call $io_poll (i32.const 1088) (i32.const 1)))
                (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.const -5))))
                (local.set $rc (i32.load (i32.const 1096)))
                (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
                (i64.load (i32.const 1104)))
            (func $mopen (param $h i64) (result i64)
                (local $rc i32)
                (memory.fill (i32.const 1024) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 1024) (i64.const 2))
                (i32.store16 (i32.const 1032) (i32.const 40))
                (i64.store (i32.const 1040) (local.get $h))
                (local.set $rc (call $io_submit (i32.const 1024) (i32.const 1)))
                (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                (local.set $rc (call $io_poll (i32.const 1088) (i32.const 1)))
                (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.const -5))))
                (local.set $rc (i32.load (i32.const 1096)))
                (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
                (i64.load (i32.const 1104)))
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (local $fh i64)
                (if (i32.eq (call $input (i32.const 0)) (i32.const 1))
                    (then
                        (local.set $fh (call $pick (i32.const 1)))
                        (if (i64.gt_s (local.get $fh) (i64.const 0))
                            (then
                                (if (i64.gt_s (call $mopen (local.get $fh)) (i64.const 0))
                                    (then unreachable))))))))"#,
    )
    .unwrap();

    let host = wasos_app::boot().unwrap();
    host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
        .unwrap();
    let origin_wo = VerifiedOrigin::local("wo.wasm").unwrap();
    let tab_wo = host.open_tab(origin_wo.clone()).unwrap();
    let s_wo = host.tab_session(tab_wo).unwrap();
    let app_wo = host
        .load_local_wasm(s_wo, origin_wo, &write_only_wasm, 64, 64, None)
        .unwrap();
    host.queue_picked_file(
        s_wo,
        &dir,
        "not_media.mp4",
        wasos_protocol::FileRights::Write,
    )
    .unwrap();
    let _ = host
        .step_abi_app(
            s_wo,
            app_wo.instance,
            16,
            16,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: b'o' as u32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    host.close_tab(tab_wo).unwrap();

    // (b) En player.wasm, elegir un archivo corrupto muestra pantalla de error roja
    //     sin dejar helpers activos, y permite recuperarse eligiendo un MP4 válido.
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let loaded = host
        .load_local_wasm(session, origin, &wasm, 480, 270, None)
        .unwrap();

    // Primer frame: `player.wasm` pasa de `PHASE_INIT` a `PHASE_STANDALONE`.
    let mut t = 16u64;
    let _ = host
        .step_abi_app(session, loaded.instance, 16, t, Vec::new())
        .unwrap();

    host.queue_picked_file(
        session,
        &dir,
        "not_media.mp4",
        wasos_protocol::FileRights::Read,
    )
    .unwrap();
    t += 16;
    let _ = host
        .step_abi_app(
            session,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: b'o' as u32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    let _ = wait_for_error_frame(&host, session, loaded.instance, &mut t);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    // Recuperación: pulsar 'o' con un MP4 válido encolado.
    host.queue_picked_file(
        session,
        &dir,
        "muestra_med00.mp4",
        wasos_protocol::FileRights::Read,
    )
    .unwrap();
    t += 16;
    let _ = host
        .step_abi_app(
            session,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: b'o' as u32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(host.media_stats().unwrap().active_helpers, 1);

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}
