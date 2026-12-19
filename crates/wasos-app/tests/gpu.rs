#[test]
fn gpu_feature() {
    #[cfg(not(feature = "gpu"))]
    {
        use wasos_protocol::GpuError;
        let host = wasos_app::boot().unwrap();
        assert!(!host.has_gpu_backend());
        assert!(!host.provider_ids().contains(&17));
        assert_eq!(host.gpu_stats(), Err(GpuError::Unavailable));
    }

    #[cfg(feature = "gpu")]
    {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--offline",
                "--locked",
                "--no-default-features",
                "--features",
                "gpu",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "WasOS: 1 providers\nprovider 17\n"
        );

        let host = wasos_app::boot().unwrap();
        assert!(host.has_gpu_backend());
        assert!(host.provider_ids().contains(&17));
        assert_eq!(
            host.gpu_stats(),
            Ok(wasos_app::GpuStats {
                active_buffers: 0,
                active_shaders: 0,
                active_pipelines: 0,
                total_vram_bytes: 0,
            })
        );
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn gpu_wasm_3d_render() {
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let _surface = host
        .create_tab_surface(tab, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let bytes = include_bytes!("../../../www/scene3d.wasm");
    let inst = host.spawn_abi_app(session, bytes, 320, 240).unwrap();

    let report = host
        .step_interactive_session(session, inst, _surface, 16, 16)
        .unwrap();
    assert!(report.gpu_submitted);

    let stats = host.gpu_stats().unwrap();
    assert!(stats.active_buffers >= 2);
    assert_eq!(stats.active_shaders, 1);
    assert_eq!(stats.active_pipelines, 1);
    assert!(stats.total_vram_bytes > 0);

    let rgba = host.render_gpu_offscreen(session, 160, 120).unwrap();
    assert_eq!(rgba.len(), 160 * 120 * 4);
    let corner = &rgba[0..4];
    let has_lit_pixels = rgba.chunks_exact(4).any(|px| px != corner);
    assert!(
        has_lit_pixels,
        "la escena 3D debe dibujar geometria visible"
    );

    host.close_tab(tab).unwrap();
    assert_eq!(
        host.gpu_stats(),
        Ok(wasos_app::GpuStats {
            active_buffers: 0,
            active_shaders: 0,
            active_pipelines: 0,
            total_vram_bytes: 0,
        })
    );
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn gpu_sandbox_attack() {
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();

    let t1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    let inst1 = host
        .spawn_abi_app(s1, include_bytes!("../../../www/scene3d.wasm"), 320, 240)
        .unwrap();

    let t2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(t2).unwrap();
    let surf2 = host
        .create_tab_surface(t2, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    let inst2 = host
        .spawn_abi_app(s2, include_bytes!("fixtures/abi_gpu_attack.wasm"), 320, 240)
        .unwrap();

    let atk_report = host
        .step_interactive_session(s2, inst2, surf2, 16, 16)
        .unwrap();
    assert!(!atk_report.gpu_submitted);

    let ok_report = host
        .step_interactive_session(s1, inst1, surf1, 16, 32)
        .unwrap();
    assert!(ok_report.gpu_submitted);
    let rgba = host.render_gpu_offscreen(s1, 64, 64).unwrap();
    assert!(rgba.chunks_exact(4).any(|px| px != &rgba[0..4]));
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod desktop {
    use wasos_protocol::{AbiNavRequest, InputEvent, NavMode, PointerAction, Rect, VerifiedOrigin};

    #[test]
    fn desktop_scene_link() {
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let spawn = |bytes: &[u8]| host.spawn_abi_app(sid, bytes, 800, 540).unwrap();
        let step = |inst, t| {
            host.step_interactive_session(sid, inst, surface, 16, t)
                .unwrap()
        };
        let index = spawn(include_bytes!("../../../www/index.wasm"));
        assert!(step(index, 16).presented.is_some());
        host.dispatch_input(InputEvent::pointer(100, 460, PointerAction::Down))
            .unwrap();
        assert_eq!(
            step(index, 32).nav_request,
            Some(AbiNavRequest::parse("/scene3d.wasm", NavMode::Push).unwrap())
        );
        host.destroy_abi_app(sid, index).unwrap();
        let scene = spawn(include_bytes!("../../../www/scene3d.wasm"));
        let frame = step(scene, 48);
        assert!(frame.gpu_submitted && frame.presented.is_none());
        host.destroy_abi_app(sid, scene).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn desktop_rejected_submission() {
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        for (bytes, expected) in [
            (&include_bytes!("../../../www/scene3d.wasm")[..], true),
            (&include_bytes!("fixtures/abi_gpu_attack.wasm")[..], false),
            (&include_bytes!("../../../www/index.wasm")[..], false),
        ] {
            let inst = host.spawn_abi_app(sid, bytes, 800, 540).unwrap();
            let frame = host
                .step_interactive_session(sid, inst, surface, 16, 16)
                .unwrap();
            assert_eq!(frame.gpu_submitted, expected);
            host.destroy_abi_app(sid, inst).unwrap();
            assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        }
    }
}

#[cfg(all(feature = "abi", feature = "gpu"))]
#[path = "fixtures/video_texture.rs"]
mod video_texture;
