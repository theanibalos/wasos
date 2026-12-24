#![cfg(all(feature = "gpu", feature = "display"))]

use wasos_gpu::GpuService;
use wasos_protocol::{
    DisplayConfig, GpuBridge, GpuCommand, GpuError, GpuExecutionBudget, GpuLimits, SessionId,
    encode_gpu_commands,
};

static WINDOW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn commands() -> Vec<u8> {
    encode_gpu_commands(&[GpuCommand::Clear {
        r: 0.1,
        g: 0.2,
        b: 0.3,
        a: 1.0,
    }])
}

#[test]
fn gpu_window_continuous() {
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open_gpu_window(
        "WasOS GP03A",
        DisplayConfig::new(320, 200, 56, 1).unwrap(),
    )
    .unwrap();
    let mut gpu = GpuService::new();
    let (w, h) = window.pixel_size();
    gpu.attach_window(window.native_handle().unwrap(), w, h)
        .unwrap();
    let bar = vec![0; w as usize * 56 * 4];
    let sid = SessionId(1);
    let cmds = commands();
    for frame in 0..128 {
        window.poll_events(1);
        gpu.submit_commands(sid, &cmds)
            .unwrap_or_else(|e| panic!("frame {frame}: {e:?}"));
        gpu.present_window_3d(sid, w, h, 56, &bar, None, None)
            .unwrap();
    }
    assert!(gpu.budget_stats().inflight_work < 64);
    gpu.close_session(sid);
    assert_eq!(gpu.budget_stats().inflight_work, 0);
}

#[test]
fn gpu_window_quota_guard() {
    let budget = GpuExecutionBudget::new(2, 4, 2, 2, 3, 2000).unwrap();
    let mut gpu = GpuService::with_limits_and_budget(GpuLimits::default(), budget).unwrap();
    let a = SessionId(1);
    let b = SessionId(2);
    let cmds = commands();
    gpu.submit_commands(a, &cmds).unwrap();
    gpu.submit_commands(a, &cmds).unwrap();
    assert_eq!(
        gpu.present_window_3d(a, 320, 256, 56, &[], None, None),
        Err(GpuError::DeviceUnavailable)
    );
    assert_eq!(gpu.submit_commands(a, &cmds), Err(GpuError::QuotaExceeded));
    gpu.submit_commands(b, &cmds).unwrap();
    assert_eq!(gpu.submit_commands(b, &cmds), Err(GpuError::QuotaExceeded));
    gpu.close_session(a);
    assert_eq!(gpu.budget_stats().inflight_work, 1);
    gpu.submit_commands(b, &cmds).unwrap();
    gpu.close_session(b);
    assert_eq!(gpu.budget_stats().inflight_work, 0);
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "input",
    feature = "audio",
    feature = "nav",
    feature = "surface",
    feature = "media"
))]
#[test]
fn gpu_window_desktop_apps() {
    use wasos_protocol::{InputEvent, KeyAction, Rect, VerifiedOrigin};
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open_gpu_window(
        "WasOS GP03A · escritorio",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&20));
    let (w, h) = window.pixel_size();
    host.attach_gpu_window(window.native_handle().unwrap(), w, h)
        .unwrap();
    let bar = vec![0; w as usize * 56 * 4];
    let tab = host
        .open_tab(VerifiedOrigin::local("index.wasm").unwrap())
        .unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let mut previous = None;
    let mut now = 0;
    for (name, bytes) in [
        (
            "cyberrun.wasm",
            include_bytes!("../../../www/cyberrun.wasm").as_slice(),
        ),
        (
            "pacman3d.wasm",
            include_bytes!("../../../www/pacman3d.wasm").as_slice(),
        ),
    ] {
        let app = host
            .load_local_wasm(
                sid,
                VerifiedOrigin::local(name).unwrap(),
                bytes,
                480,
                300,
                previous,
            )
            .unwrap();
        previous = Some(app.instance);
        for frame in 0..96 {
            window.poll_events(1);
            if frame == 8 || frame == 70 {
                host.dispatch_input(
                    InputEvent::key(
                        2,
                        if frame == 8 {
                            KeyAction::Down
                        } else {
                            KeyAction::Up
                        },
                    )
                    .unwrap(),
                )
                .unwrap();
            }
            now += 16;
            let report = host
                .step_interactive_session(sid, app.instance, surface, 16, now)
                .unwrap();
            assert!(report.gpu_submitted, "{name} frame {frame}");
            host.present_gpu_3d(sid, w, h, 56, &bar, None, None)
                .unwrap();
            host.audio_drain_all(768).unwrap();
        }
        let pixels = host.render_gpu_offscreen(sid, 128, 80).unwrap();
        assert!(
            pixels.chunks_exact(4).any(|p| p != &pixels[..4]),
            "{name} sin geometría"
        );
    }
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "input",
    feature = "surface",
    feature = "nav",
    feature = "media",
    feature = "audio"
))]
#[test]
fn gpu_window_video() {
    use wasos_protocol::{Rect, VerifiedOrigin};
    let _guard = WINDOW_LOCK.lock().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let helper =
        std::path::Path::new(env!("CARGO_BIN_EXE_wasos-app")).with_file_name("wasos-media-helper");
    assert!(
        std::process::Command::new("bash")
            .arg("scripts/build-media-helper.sh")
            .current_dir(root)
            .env("CARGO_TARGET_DIR", helper.parent().unwrap())
            .status()
            .unwrap()
            .success()
    );
    let file = std::env::temp_dir().join(format!("gp03a-{}.mp4", std::process::id()));
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-n",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x80:rate=25:duration=5",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-threads:v",
                "1"
            ])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let mut window = wasos_display::SdlWindow::open_gpu_window(
        "WasOS GP03A · vídeo",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    let (w, h) = window.pixel_size();
    host.attach_gpu_window(window.native_handle().unwrap(), w, h)
        .unwrap();
    let bar = vec![0; w as usize * 56 * 4];
    let origin = VerifiedOrigin::local("player.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    let app = host
        .load_local_wasm(
            sid,
            origin,
            include_bytes!("../../../www/player.wasm"),
            480,
            300,
            None,
        )
        .unwrap();
    let generation = host.nav_current(sid).unwrap().unwrap().generation;
    let playback = host.media_open_mp4_fixture(sid, generation, &file, &helper);
    std::fs::remove_file(file).unwrap();
    let (id, _) = playback.unwrap();
    let mut images = Vec::new();
    let mut paused_clock = None;
    for frame in 1..=104 {
        if frame == 28 {
            host.media_playback_set_paused(sid, id, true).unwrap();
            paused_clock = Some(host.media_playback_info(sid, id).unwrap().clock_ms);
        }
        if frame == 36 {
            assert_eq!(
                Some(host.media_playback_info(sid, id).unwrap().clock_ms),
                paused_clock
            );
            host.media_playback_set_paused(sid, id, false).unwrap();
        }
        window.poll_events(1);
        let report = host
            .step_interactive_session(sid, app.instance, surf, 16, frame * 16)
            .unwrap();
        if frame > 8 {
            assert!(
                report.gpu_submitted || host.media_has_active_gpu_playback(sid),
                "frame {frame}: {:?}",
                report.logs
            );
            host.present_gpu_3d(sid, w, h, 56, &bar, None, None)
                .unwrap();
        }
        if frame == 12 || frame == 104 {
            let rgba = host.render_gpu_offscreen(sid, 128, 80).unwrap();
            assert!(
                rgba.chunks_exact(4).any(|p| p != &rgba[..4]),
                "imagen uniforme en {frame}"
            );
            images.push(rgba);
        }
    }
    assert!(images[0] != images[1], "vídeo congelado");
    assert!(
        host.media_playback_info(sid, id)
            .unwrap()
            .last_presented_pts_ms
            .unwrap()
            > 1000
    );
    host.close_tab(tab).unwrap();
    host.shutdown();
}
