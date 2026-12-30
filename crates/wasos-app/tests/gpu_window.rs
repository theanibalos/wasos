#![cfg(all(feature = "gpu", feature = "display"))]

use wasos_gpu::GpuService;
use wasos_protocol::{
    DisplayConfig, GpuBridge, GpuCommand, GpuError, GpuExecutionBudget, GpuLimits, SessionId,
    encode_gpu_commands,
};

#[path = "gpu_window/gq04.rs"]
mod gq04;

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
    use wasos_protocol::{
        ChromeBarState, ChromeTabBarItem, InputEvent, KeyAction, Rect, VerifiedOrigin,
    };
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open(
        "WasOS GP04 · escritorio",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&20));
    assert!(host.provider_ids().contains(&22));
    assert!(!host.provider_ids().contains(&17));
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    let (win_w, win_h) = window.window_size();
    let chrome_tabs = [ChromeTabBarItem {
        label: "Lab".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "local:lab".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "GPU PROC".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let _ = (win_w, win_h);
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
        let mut last_pixels = Vec::new();
        for frame in 0..96 {
            window.poll_events(1);
            let (win_w, win_h) = window.window_size();
            let scene_dst = (0, 56, win_w, win_h.saturating_sub(56).max(1));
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
            let render_w = scene_dst.2.clamp(1, 2048);
            let render_h = scene_dst.3.clamp(1, 2048);
            let pixels = host.render_gpu_offscreen(sid, render_w, render_h).unwrap();
            window
                .present_browser_composited(
                    &chrome_tabs,
                    &bar,
                    render_w,
                    render_h,
                    &pixels,
                    scene_dst,
                    None,
                )
                .unwrap();
            last_pixels = pixels;
            host.audio_drain_all(768).unwrap();
        }
        assert!(
            last_pixels.chunks_exact(4).any(|p| p != &last_pixels[..4]),
            "{name} sin geometría"
        );
    }
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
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
    let mut window = wasos_display::SdlWindow::open(
        "WasOS GP04 · vídeo",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&22));
    assert!(!host.provider_ids().contains(&17));
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    let (win_w, win_h) = window.window_size();
    let _ = (win_w, win_h);
    let chrome_tabs = [wasos_protocol::ChromeTabBarItem {
        label: "Video".to_owned(),
        active: true,
    }];
    let bar = wasos_protocol::ChromeBarState {
        address_text: "local:player.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "MP4".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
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
    let mut gpu_frames_submitted = 0usize;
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
        let (win_w, win_h) = window.window_size();
        let scene_dst = (0, 56, win_w, win_h.saturating_sub(56).max(1));
        let report = host
            .step_interactive_session(sid, app.instance, surf, 16, frame * 16)
            .unwrap();
        if report.gpu_submitted || host.media_has_active_gpu_playback(sid) {
            gpu_frames_submitted += 1;
        }
        if frame > 8 {
            if frame >= 12 {
                assert!(gpu_frames_submitted > 0, "frame {frame}: {:?}", report.logs);
            }
            if gpu_frames_submitted > 0 {
                let render_w = scene_dst.2.clamp(1, 2048);
                let render_h = scene_dst.3.clamp(1, 2048);
                let pixels = host.render_gpu_offscreen(sid, render_w, render_h).unwrap();
                window
                    .present_browser_composited(
                        &chrome_tabs,
                        &bar,
                        render_w,
                        render_h,
                        &pixels,
                        scene_dst,
                        None,
                    )
                    .unwrap();
                if frame == 12 || frame == 104 {
                    assert!(
                        pixels.chunks_exact(4).any(|p| p != &pixels[..4]),
                        "imagen uniforme en {frame}"
                    );
                    images.push(pixels);
                }
            }
        }
    }
    assert!(
        gpu_frames_submitted >= 20,
        "solo {gpu_frames_submitted} envíos GPU"
    );
    assert!(images[0] != images[1], "vídeo congelado");
    assert!(
        host.media_playback_info(sid, id)
            .unwrap()
            .last_presented_pts_ms
            .unwrap()
            > 1000
    );
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    host.close_tab(tab).unwrap();
    host.shutdown();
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
fn gpu_window_process_compose() {
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, Rect, VerifiedOrigin};
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open(
        "WasOS GP04 · proceso GPU",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&22));
    assert!(!host.provider_ids().contains(&17));
    assert!(host.is_gpu_process());
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    let (win_w, win_h) = window.window_size();
    let _ = (win_w, win_h);
    let chrome_tabs = [ChromeTabBarItem {
        label: "Scene3D".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "local:scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "GPU PROC".to_owned(),
        alert: None,
        confirm_prompt: None,
    };

    let tab = host
        .open_tab(VerifiedOrigin::local("scene3d.wasm").unwrap())
        .unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let app = host
        .load_local_wasm(
            sid,
            VerifiedOrigin::local("scene3d.wasm").unwrap(),
            include_bytes!("../../../www/scene3d.wasm"),
            480,
            300,
            None,
        )
        .unwrap();

    // Overlay 2D semitransparente para verificar la composición confiable bajo la barra.
    let ov_w = 64u32;
    let ov_h = 32u32;
    let mut ov_rgba = vec![0u8; (ov_w * ov_h * 4) as usize];
    for px in ov_rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&[20, 220, 90, 128]);
    }
    let ov_dst = (16, 72, ov_w, ov_h);

    let mut last_scene = Vec::new();
    for frame in 0..80 {
        window.poll_events(1);
        let (cur_w, cur_h) = window.window_size();
        let scene_dst = (0, 56, cur_w, cur_h.saturating_sub(56).max(1));
        let report = host
            .step_interactive_session(sid, app.instance, surf, 16, (frame + 1) * 16)
            .unwrap();
        assert!(report.gpu_submitted, "scene3d frame {frame}");
        let render_w = scene_dst.2.clamp(1, 2048);
        let render_h = scene_dst.3.clamp(1, 2048);
        let pixels = host.render_gpu_offscreen(sid, render_w, render_h).unwrap();
        window
            .present_browser_composited(
                &chrome_tabs,
                &bar,
                render_w,
                render_h,
                &pixels,
                scene_dst,
                Some((ov_w, ov_h, &ov_rgba, ov_dst)),
            )
            .unwrap();
        last_scene = pixels;
    }

    let pid = host.gpu_child_pid().expect("PID auxiliar GPU");
    assert_ne!(pid, std::process::id());
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    assert!(
        last_scene.chunks_exact(4).any(|p| p != &last_scene[..4]),
        "la escena 3D debe tener píxeles distintos"
    );

    host.close_tab(tab).unwrap();
    let after = host.gpu_budget_stats().unwrap();
    assert_eq!(after.shader_compiles, 0);
    assert_eq!(after.command_submissions, 0);
    assert_eq!(after.inflight_work, 0);
    assert_eq!(after.total_vram_bytes, 0);
    assert!(!after.host_vulkan_initialized);
    host.shutdown();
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
fn gpu_window_process_crash_attack() {
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayError, Rect, VerifiedOrigin};
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open(
        "WasOS GP04 · crash auxiliar",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let (win_w, _win_h) = window.window_size();
    let chrome_tabs = [
        ChromeTabBarItem {
            label: "3D".to_owned(),
            active: false,
        },
        ChromeTabBarItem {
            label: "CPU".to_owned(),
            active: true,
        },
    ];
    let bar = ChromeBarState {
        address_text: "local:index.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "MODO CPU".to_owned(),
        alert: None,
        confirm_prompt: None,
    };

    // Rects que invaden la barra confiable o salen de la ventana deben rechazarse.
    let tiny = vec![0u8; 4 * 4 * 4];
    assert_eq!(
        window.present_browser_composited(&chrome_tabs, &bar, 4, 4, &tiny, (0, 20, 4, 4), None),
        Err(DisplayError::InvalidConfig)
    );
    assert_eq!(
        window.present_browser_composited(
            &chrome_tabs,
            &bar,
            4,
            4,
            &tiny,
            (win_w - 2, 56, 4, 4),
            None,
        ),
        Err(DisplayError::InvalidConfig)
    );
    assert_eq!(
        window.present_browser_composited(
            &chrome_tabs,
            &bar,
            4,
            4,
            &tiny,
            (0, 56, 4, 4),
            Some((4, 4, &tiny, (0, 10, 4, 4))),
        ),
        Err(DisplayError::InvalidConfig)
    );

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&22));
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    let t_3d = host
        .open_tab(VerifiedOrigin::local("scene3d.wasm").unwrap())
        .unwrap();
    let s_3d = host.tab_session(t_3d).unwrap();
    let surf_3d = host
        .create_tab_surface(t_3d, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    let app_3d = host
        .load_local_wasm(
            s_3d,
            VerifiedOrigin::local("scene3d.wasm").unwrap(),
            include_bytes!("../../../www/scene3d.wasm"),
            480,
            300,
            None,
        )
        .unwrap();

    let t_2d = host
        .open_tab(VerifiedOrigin::local("index.wasm").unwrap())
        .unwrap();
    let s_2d = host.tab_session(t_2d).unwrap();
    let surf_2d = host
        .create_tab_surface(t_2d, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    let app_2d = host
        .load_local_wasm(
            s_2d,
            VerifiedOrigin::local("index.wasm").unwrap(),
            include_bytes!("../../../www/index.wasm"),
            480,
            300,
            None,
        )
        .unwrap();

    host.activate_tab(t_3d).unwrap();
    let rep_3d = host
        .step_interactive_session(s_3d, app_3d.instance, surf_3d, 16, 16)
        .unwrap();
    assert!(rep_3d.gpu_submitted);
    assert!(host.render_gpu_offscreen(s_3d, 128, 96).is_ok());

    // Simular muerte del proceso auxiliar GPU.
    assert!(host.kill_gpu_child());
    assert_eq!(
        host.render_gpu_offscreen(s_3d, 128, 96),
        Err(GpuError::DeviceUnavailable)
    );
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    // La pestaña 2D y la barra confiable siguen presentando en CPU sin Vulkan.
    host.activate_tab(t_2d).unwrap();
    let _ = host
        .step_interactive_session(s_2d, app_2d.instance, surf_2d, 16, 32)
        .unwrap();
    let fb = host
        .surface_framebuffer(s_2d, surf_2d)
        .unwrap()
        .unwrap_or_else(|| vec![0u8; 480 * 300 * 4]);
    let (fb_w, fb_h) = host.surface_dimensions(s_2d, surf_2d).unwrap_or((480, 300));
    let mut alert_bar = bar;
    alert_bar.alert = Some("GPU AUXILIAR NO DISPONIBLE · MODO CPU".to_owned());
    window
        .present_browser_sized(&chrome_tabs, &alert_bar, fb_w, fb_h, &fb)
        .unwrap();
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    host.close_tab(t_3d).unwrap();
    host.close_tab(t_2d).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "input",
    feature = "surface",
    feature = "display",
    feature = "gpu",
    feature = "nav",
    feature = "https",
    feature = "cache",
    target_os = "linux"
))]
#[test]
fn gpu_window_dmabuf_compose() {
    use wasos_display::SdlWindow;
    use wasos_protocol::{AppRoute, ChromeBarState, ChromeTabBarItem, Rect, VerifiedOrigin};

    let _guard = WINDOW_LOCK.lock().unwrap();
    let cfg = DisplayConfig::new(640, 400, 56, 1).unwrap();
    let mut window = SdlWindow::open("WasOS DMA-BUF test", cfg).unwrap();

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 640, 400).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    host.host_navigate(sid, origin, AppRoute::parse("/scene3d.wasm").unwrap())
        .unwrap();
    let inst = host
        .spawn_abi_app(sid, include_bytes!("../../../www/scene3d.wasm"), 640, 400)
        .unwrap();
    let rep = host
        .step_interactive_session(sid, inst, surf, 16, 16)
        .unwrap();
    assert!(rep.gpu_submitted);

    let (win_w, win_h) = window.window_size();
    let scene_dst = (0, 56, win_w, win_h.saturating_sub(56).max(1));
    let render_w = scene_dst.2.clamp(1, 2048);
    let render_h = scene_dst.3.clamp(1, 2048);

    let chrome_tabs = [ChromeTabBarItem {
        label: "[1] scene3d".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "http://localhost:8080/scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "DMABUF".to_owned(),
        alert: None,
        confirm_prompt: None,
    };

    let mut initial_gen = None;
    for frame in 0..10u64 {
        if frame > 0 {
            let rep = host
                .step_interactive_session(sid, inst, surf, 16, (frame + 1) * 16)
                .unwrap();
            assert!(rep.gpu_submitted);
        }
        let (fd, generation, desc) = host
            .render_gpu_dmabuf(sid, render_w, render_h)
            .expect("render_gpu_dmabuf error")
            .expect("render_gpu_dmabuf devolvió None (fallback)");
        match initial_gen {
            None => initial_gen = Some(generation),
            Some(expected) => assert_eq!(
                generation, expected,
                "debe reutilizar la misma superficie DMA-BUF sin reexportar cada frame"
            ),
        }
        window
            .present_browser_dmabuf(&chrome_tabs, &bar, fd, generation, desc, scene_dst, None)
            .expect("present_browser_dmabuf falló");
    }

    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display",
    feature = "nav",
    target_os = "linux"
))]
#[test]
fn gpu_window_dmabuf_fallback_to_memfd() {
    use wasos_display::SdlWindow;
    use wasos_protocol::{
        AppRoute, ChromeBarState, ChromeTabBarItem, DRM_FORMAT_ABGR8888, DRM_FORMAT_MOD_LINEAR,
        GpuSharedSurfaceDesc, Rect, VerifiedOrigin,
    };

    let _guard = WINDOW_LOCK.lock().unwrap();
    let cfg = DisplayConfig::new(640, 400, 56, 1).unwrap();
    let mut window = SdlWindow::open("WasOS DMA-BUF fallback test", cfg).unwrap();

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 640, 400).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    host.host_navigate(sid, origin, AppRoute::parse("/scene3d.wasm").unwrap())
        .unwrap();
    let inst = host
        .spawn_abi_app(sid, include_bytes!("../../../www/scene3d.wasm"), 640, 400)
        .unwrap();
    let rep = host
        .step_interactive_session(sid, inst, surf, 16, 16)
        .unwrap();
    assert!(rep.gpu_submitted);

    let (win_w, win_h) = window.window_size();
    let scene_dst = (0, 56, win_w, win_h.saturating_sub(56).max(1));
    let render_w = scene_dst.2.clamp(1, 2048);
    let render_h = scene_dst.3.clamp(1, 2048);

    let chrome_tabs = [ChromeTabBarItem {
        label: "[1] scene3d".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "http://localhost:8080/scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "FALLBACK".to_owned(),
        alert: None,
        confirm_prompt: None,
    };

    // Forzar fallo de importación EGL/DMA-BUF usando un descriptor inválido (-1).
    let invalid_desc = GpuSharedSurfaceDesc {
        width: render_w,
        height: render_h,
        stride: render_w * 4,
        offset: 0,
        drm_fourcc: DRM_FORMAT_ABGR8888,
        modifier: DRM_FORMAT_MOD_LINEAR,
        drm_vendor_id: 0,
        drm_device_id: 0,
    };
    assert!(
        window
            .present_browser_dmabuf(&chrome_tabs, &bar, -1, 1, invalid_desc, scene_dst, None)
            .is_err(),
        "DMA-BUF con FD inválido debe fallar limpiamente"
    );

    // En la misma sesión, el respaldo memfd sellado debe renderizar y componer sin error.
    let rgba = host
        .render_gpu_offscreen(sid, render_w, render_h)
        .expect("fallback memfd falló");
    assert_eq!(rgba.len(), (render_w as usize) * (render_h as usize) * 4);
    assert!(rgba.iter().any(|&b| b != 0));
    window
        .present_browser_composited(
            &chrome_tabs,
            &bar,
            render_w,
            render_h,
            &rgba,
            scene_dst,
            None,
        )
        .expect("present_browser_composited tras fallback DMA-BUF falló");
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display",
    feature = "nav",
    feature = "worker-process"
))]
#[test]
fn gpu_window_dmabuf_cross_gpu_rejected_attack() {
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode, Rect, VerifiedOrigin};

    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open(
        "WasOS GP05 · DMA-BUF cross-GPU",
        DisplayConfig::new(480, 300, 56, 1).unwrap(),
    )
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.provider_ids().contains(&22));
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    let (win_w, win_h) = window.window_size();
    let scene_dst = (0, 56, win_w, win_h.saturating_sub(56).max(1));
    let render_w = scene_dst.2.clamp(1, 2048);
    let render_h = scene_dst.3.clamp(1, 2048);

    let origin = VerifiedOrigin::local("scene3d.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 480, 300).unwrap())
        .unwrap();
    let app = host
        .load_local_wasm(
            sid,
            origin,
            include_bytes!("../../../www/scene3d.wasm"),
            480,
            300,
            None,
        )
        .unwrap();

    let rep = host
        .step_interactive_session(sid, app.instance, surf, 16, 16)
        .unwrap();
    assert!(rep.gpu_submitted);

    let (fd, generation, desc) = host
        .render_gpu_dmabuf(sid, render_w, render_h)
        .expect("render_gpu_dmabuf error")
        .expect("render_gpu_dmabuf devolvió None");
    assert_ne!(desc.drm_vendor_id, 0);
    assert_ne!(desc.drm_device_id, 0);

    let chrome_tabs = [ChromeTabBarItem {
        label: "CrossGPU".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "local:scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "GP05".to_owned(),
        alert: None,
        confirm_prompt: None,
    };

    // Caso A: identidad DRM de otra GPU -> rechazo limpio sin tocar eglCreateImageKHR.
    let mut wrong_gpu_desc = desc;
    wrong_gpu_desc.drm_vendor_id ^= 0xffff;
    assert_eq!(
        window.present_browser_dmabuf(
            &chrome_tabs,
            &bar,
            fd,
            generation,
            wrong_gpu_desc,
            scene_dst,
            None,
        ),
        Err(wasos_protocol::DisplayError::Unavailable),
        "DMA-BUF de otra GPU debe rechazarse con Unavailable sin SIGABRT"
    );

    // Caso B: identidad DRM vacía -> rechazo fail-closed InvalidConfig.
    let mut empty_id_desc = desc;
    empty_id_desc.drm_vendor_id = 0;
    empty_id_desc.drm_device_id = 0;
    assert_eq!(
        window.present_browser_dmabuf(
            &chrome_tabs,
            &bar,
            fd,
            generation,
            empty_id_desc,
            scene_dst,
            None,
        ),
        Err(wasos_protocol::DisplayError::InvalidConfig),
        "DMA-BUF sin identidad DRM debe rechazarse con InvalidConfig"
    );

    // El respaldo memfd sellado debe seguir funcionando en la misma sesión.
    let rgba = host
        .render_gpu_offscreen(sid, render_w, render_h)
        .expect("fallback memfd falló tras rechazo DRM");
    assert_eq!(rgba.len(), (render_w as usize) * (render_h as usize) * 4);
    assert!(rgba.iter().any(|&b| b != 0));
    window
        .present_browser_composited(
            &chrome_tabs,
            &bar,
            render_w,
            render_h,
            &rgba,
            scene_dst,
            None,
        )
        .expect("present_browser_composited falló tras rechazo DRM");
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    host.close_tab(tab).unwrap();
    host.shutdown();
}
