use wasos_protocol::{AbiEvent, AbiEventKind, GpuLimits, Rect, VerifiedOrigin};

pub(super) fn build_aurora() -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target/sdk-test");
    assert!(
        std::process::Command::new(env!("CARGO"))
            .current_dir(&root)
            .args([
                "build",
                "--manifest-path",
                "sdk/Cargo.toml",
                "-p",
                "wasos-template-gpu",
                "--target",
                "wasm32-unknown-unknown",
                "--release",
                "--locked",
                "--offline",
                "--target-dir"
            ])
            .arg(&target)
            .status()
            .unwrap()
            .success()
    );
    let wasm = std::fs::read(target.join("wasm32-unknown-unknown/release/wasos_template_gpu.wasm"))
        .unwrap();
    println!("Aurora: {} bytes", wasm.len());
    wasm
}

fn run(restrict: bool) {
    let wasm = build_aurora();
    let host = wasos_app::boot().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
        .unwrap();
    let session = host.tab_session(tab).unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 48, 320, 180).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let baseline = host.gpu_stats().unwrap();
    if restrict {
        host.grant_session_gpu_limits(
            session,
            GpuLimits {
                max_pipelines_per_session: 1,
                ..GpuLimits::default()
            },
        )
        .unwrap();
    }
    let app = host.spawn_abi_app(session, &wasm, 320, 180).unwrap();
    let mut last: Option<Vec<u8>> = None;
    let click = AbiEvent {
        kind: AbiEventKind::MouseDown,
        a: 80,
        b: 90,
        c: 0,
    };
    let moved = AbiEvent {
        kind: AbiEventKind::MouseMove,
        ..click
    };
    let frames: &[&[AbiEvent]] = &[&[], &[], &[click], &[moved]];
    for (i, events) in frames.iter().enumerate() {
        let frame = host
            .step_interactive_session_with_events(
                session,
                app,
                surface,
                80,
                (i as u64 + 1) * 80,
                events,
            )
            .unwrap();
        let image = if restrict {
            assert!(!frame.gpu_submitted && frame.presented.is_some());
            assert_eq!(host.gpu_stats().unwrap(), baseline);
            host.surface_framebuffer(session, surface).unwrap().unwrap()
        } else {
            assert!(frame.gpu_submitted && frame.presented.is_none());
            assert_eq!(host.gpu_stats().unwrap().active_pipelines, 3);
            host.render_gpu_offscreen(session, 320, 180).unwrap()
        };
        assert!(image.chunks_exact(4).any(|p| p[1] > 100));
        if let Some(prev) = last {
            assert_eq!(
                image == prev,
                i == 2,
                "avance, pausa y movimiento de lente (frame {i})"
            );
        }
        last = Some(image);
    }
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_stats().unwrap(), baseline);
}

#[test]
fn sdk_glass_two_pass_render() {
    run(false);
}
#[test]
fn sdk_glass_pipeline_quota_attack() {
    run(true);
}
