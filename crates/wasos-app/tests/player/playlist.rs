use super::common::mp4::{
    CHILD_LOCK, FIX_COUNTER, helper_binary, live_children, player_wasm_bytes,
};
use super::common::wait_for_error_frame;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use wasos_protocol::{AbiEvent, AbiEventKind, VerifiedOrigin};

fn generate_tone_m4a(dir: &Path, name: &str, freq_hz: u32, duration_s: &str) -> PathBuf {
    let out = dir.join(name);
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq_hz}:duration={duration_s}"),
            "-c:a",
            "aac",
            "-ar",
            "48000",
            "-ac",
            "2",
        ])
        .arg(&out)
        .status()
        .expect("ffmpeg requerido para generar pista M4A de prueba");
    assert!(st.success(), "ffmpeg falló generando {name}");
    out
}

#[test]
fn player_playlist_folder_and_loop_modes() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-ply01-ok-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let _ = generate_tone_m4a(&dir, "01_a.m4a", 440, "0.4");
    let _ = generate_tone_m4a(&dir, "02_b.m4a", 660, "0.4");
    fs::write(dir.join("notas.txt"), b"ignorar").unwrap();

    let helper = helper_binary();
    let wasm = player_wasm_bytes();
    let host = wasos_app::boot().unwrap();
    host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
        .unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let _ = host.focus_session(session).unwrap();
    let loaded = host
        .load_local_wasm(session, origin, &wasm, 480, 270, None)
        .unwrap();

    let mut t = 16u64;
    let _ = host
        .step_abi_app(session, loaded.instance, 16, t, Vec::new())
        .unwrap();

    host.queue_picked_dir(session, &dir, wasos_protocol::FileRights::Read)
        .unwrap();
    let key = |ch: u8| AbiEvent {
        kind: AbiEventKind::KeyDown,
        a: ch as u32,
        b: 0,
        c: 0,
    };
    t += 16;
    let r_open = host
        .step_abi_app(session, loaded.instance, 16, t, vec![key(b'f')])
        .unwrap();
    assert!(
        r_open.logs.iter().any(|l| l == "player_playlist_loaded"),
        "logs={:?}",
        r_open.logs
    );
    assert_eq!(host.fs_active_dir_grants().unwrap(), 1);
    assert_eq!(host.media_playback_stats().active_playbacks, 1);

    let mut saw_next = false;
    let mut saw_loop_one = false;
    let mut saw_loop_all = false;

    // 1. Reproducir pista 0 hasta EOF -> transición automática a pista 1.
    for _ in 0..220 {
        t += 16;
        let r = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(1_920);
        if r.logs.iter().any(|l| l == "player_playlist_next") {
            saw_next = true;
            break;
        }
    }
    assert!(saw_next, "no avanzó automáticamente a la pista 1");

    // 2. Activar bucle de una canción ('r' -> LOOP_ONE) y esperar EOF -> repite pista 1.
    t += 16;
    let r_m1 = host
        .step_abi_app(session, loaded.instance, 16, t, vec![key(b'r')])
        .unwrap();
    assert!(
        r_m1.logs.iter().any(|l| l == "player_loop_mode_one"),
        "logs={:?}",
        r_m1.logs
    );
    for _ in 0..220 {
        t += 16;
        let r = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(1_920);
        if r.logs.iter().any(|l| l == "player_loop_one") {
            saw_loop_one = true;
            break;
        }
    }
    assert!(saw_loop_one, "no repitió la pista actual en LOOP_ONE");

    // 3. Activar bucle de lista ('r' -> LOOP_ALL) y esperar EOF -> vuelve a pista 0.
    t += 16;
    let r_m2 = host
        .step_abi_app(session, loaded.instance, 16, t, vec![key(b'r')])
        .unwrap();
    assert!(
        r_m2.logs.iter().any(|l| l == "player_loop_mode_all"),
        "logs={:?}",
        r_m2.logs
    );
    for _ in 0..220 {
        t += 16;
        let r = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(1_920);
        if r.logs.iter().any(|l| l == "player_loop_all") {
            saw_loop_all = true;
            break;
        }
    }
    assert!(saw_loop_all, "no volvió a la pista 0 en LOOP_ALL");

    // 4. Navegación manual siguiente ('n') y anterior ('b').
    t += 16;
    let r_n = host
        .step_abi_app(session, loaded.instance, 16, t, vec![key(b'n')])
        .unwrap();
    assert!(
        r_n.logs.iter().any(|l| l == "player_playlist_track"),
        "logs={:?}",
        r_n.logs
    );
    t += 16;
    let r_b = host
        .step_abi_app(session, loaded.instance, 16, t, vec![key(b'b')])
        .unwrap();
    assert!(
        r_b.logs.iter().any(|l| l == "player_playlist_track"),
        "logs={:?}",
        r_b.logs
    );

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn player_playlist_folder_security_attack() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-ply01-atk-{}-{n}", std::process::id()));
    let outside = std::env::temp_dir().join(format!("wasos-ply01-out-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let secret = generate_tone_m4a(&outside, "secret.m4a", 520, "0.3");
    fs::write(dir.join("01_corrupt.mp3"), b"NO-ES-AUDIO-VALIDO").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, dir.join("00_sym.m4a")).unwrap();
        fs::hard_link(&secret, dir.join("00_hard.m4a")).unwrap();
    }

    let helper = helper_binary();
    let wasm = player_wasm_bytes();
    let host = wasos_app::boot().unwrap();
    host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
        .unwrap();
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let _ = host.focus_session(session).unwrap();
    let loaded = host
        .load_local_wasm(session, origin, &wasm, 480, 270, None)
        .unwrap();

    let mut t = 16u64;
    let _ = host
        .step_abi_app(session, loaded.instance, 16, t, Vec::new())
        .unwrap();

    // Con gesto real: solo se carga `01_corrupt.mp3` (symlink y hardlink omitidos).
    host.queue_picked_dir(session, &dir, wasos_protocol::FileRights::Read)
        .unwrap();
    t += 16;
    let r_open = host
        .step_abi_app(
            session,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: b'f' as u32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert!(
        r_open.logs.iter().any(|l| l == "player_playlist_loaded"),
        "logs={:?}",
        r_open.logs
    );
    let _ = wait_for_error_frame(&host, session, loaded.instance, &mut t);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    host.close_tab(tab).unwrap();
    assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
    assert!(live_children().is_empty());
}
