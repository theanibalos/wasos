use std::time::Instant;
use wasos_protocol::{AppRoute, GpuError, GpuLimits, Rect, VerifiedOrigin};

const SCENE: &[u8] = include_bytes!("../../../../www/scene3d.wasm");

#[test]
fn gq05_queue_retirement() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let resources = host.gpu_stats().unwrap();
    let budget = host.gpu_budget_stats().unwrap();
    let origin = VerifiedOrigin::local("retirement").unwrap();

    for render in [false, true] {
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let app = host.spawn_abi_app(s, SCENE, 320, 240).unwrap();
        for now in [16, 32] {
            assert!(
                host.step_interactive_session(s, app, surface, 16, now)
                    .unwrap()
                    .gpu_submitted
            );
        }
        let id = host.gpu_submission_id(s).unwrap();
        let live = host.gpu_budget_stats().unwrap();
        assert_eq!((live.command_submissions, live.inflight_work), (2, 2));
        assert!(live.total_vram_bytes > 0);
        assert!(host.gpu_stats().unwrap().active_buffers > 0);

        #[cfg(debug_assertions)]
        wasos_gpu::ProcessGpuService::sample_ipc(true);
        if render {
            let frame = host.render_gpu_submission(s, id, 64, 64).unwrap();
            assert_eq!(frame.len(), 64 * 64 * 4);
            assert!(frame.chunks_exact(4).any(|pixel| pixel != &frame[..4]));
            let drained = host.gpu_budget_stats().unwrap();
            assert_eq!((drained.command_submissions, drained.inflight_work), (0, 0));
        }
        #[cfg(target_os = "linux")]
        {
            let pid = live.child_pid.unwrap();
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            let peak = status
                .lines()
                .find(|line| line.starts_with("VmHWM:"))
                .unwrap();
            eprintln!("GQ05 auxiliar {peak}");
        }
        let start = Instant::now();
        host.close_tab(tab).unwrap();
        eprintln!(
            "GQ05 render={render} retirada={:?} VRAM={} B",
            start.elapsed(),
            live.total_vram_bytes
        );
        #[cfg(debug_assertions)]
        eprintln!(
            "GQ05 IPC {:?}",
            wasos_gpu::ProcessGpuService::sample_ipc(false)
        );
        assert_eq!(host.gpu_submission_id(s), None);
        assert!(!host.complete_gpu_submission(s, id));
        assert_eq!(host.gpu_stats().unwrap(), resources);
        assert_eq!(host.gpu_budget_stats().unwrap(), budget);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }
    host.shutdown();
}

#[test]
fn gq05_stale_completion_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let cpu_tab = host
        .open_tab(VerifiedOrigin::local("cpu").unwrap())
        .unwrap();
    let cpu = host.tab_session(cpu_tab).unwrap();
    let cpu_surface = host
        .create_tab_surface(cpu_tab, Rect::new(0, 56, 8, 8).unwrap())
        .unwrap();
    host.activate_tab(cpu_tab).unwrap();
    let counter = wat::parse_str(
        r#"(module
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (i32.const 0xff000000)))
        (func (export "wasos_frame") (param i32)
            (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
            (drop (call $present (i32.const 0) (i32.const 8) (i32.const 8)))))"#,
    )
    .unwrap();
    let cpu_app = host.spawn_abi_app(cpu, &counter, 8, 8).unwrap();

    let origin = VerifiedOrigin::local("stale").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let s = host.tab_session(tab).unwrap();
    host.host_navigate(s, origin.clone(), AppRoute::parse("/first.wasm").unwrap())
        .unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    host.grant_session_gpu_limits(s, GpuLimits::heavy_app_profile())
        .unwrap();
    let submit = |now| {
        let app = host.spawn_abi_app(s, SCENE, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s, app, surface, 16, now)
                .unwrap()
                .gpu_submitted
        );
        (app, host.gpu_submission_id(s).unwrap())
    };
    let (mut app, mut current) = submit(16);
    for turn in 1..=3 {
        let stale = current;
        match turn {
            1 => {
                // Retirar también el acceso, no solo el perfil ampliado.
                host.revoke_session_gpu_limits(s);
                host.close_gpu_session(s);
                assert_eq!(host.gpu_submission_id(s), None);
            }
            2 => {
                host.host_navigate(s, origin.clone(), AppRoute::parse("/next.wasm").unwrap())
                    .unwrap();
                assert_eq!(host.gpu_submission_id(s), None);
                assert_eq!(
                    host.render_gpu_submission(s, stale, 64, 64),
                    Err(GpuError::PermissionDenied)
                );
            }
            _ => {
                assert!(host.kill_gpu_child());
                assert_eq!(host.gpu_child_pid(), None);
                assert_eq!(host.gpu_submission_id(s), None);
            }
        }
        host.destroy_abi_app(s, app).unwrap();
        assert_eq!(host.gpu_submission_id(s), None);
        assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);
        assert_eq!(host.gpu_session_vram_bytes(s).unwrap(), 0);

        host.activate_tab(cpu_tab).unwrap();
        let now = 16 + 32 * turn;
        assert!(
            host.step_interactive_session(cpu, cpu_app, cpu_surface, 16, now)
                .unwrap()
                .presented
                .is_some()
        );
        let pixels = host.surface_framebuffer(cpu, cpu_surface).unwrap().unwrap();
        assert_eq!(&pixels[..4], &[turn as u8, 0, 0, 255]);

        if turn == 3 {
            host.recover_gpu_child();
        }
        host.activate_tab(tab).unwrap();
        (app, current) = submit(now + 16);
        assert_ne!(current, stale);
        let before = host.gpu_budget_stats().unwrap();
        assert_eq!(before.inflight_work, 1);
        #[cfg(debug_assertions)]
        wasos_gpu::ProcessGpuService::sample_ipc(true);
        assert_eq!(
            host.render_gpu_submission(s, stale, 64, 64),
            Err(GpuError::PermissionDenied)
        );
        assert!(!host.complete_gpu_submission(s, stale));
        #[cfg(debug_assertions)]
        assert_eq!(
            wasos_gpu::ProcessGpuService::sample_ipc(false),
            Some((0, 0, std::time::Duration::ZERO))
        );
        assert_eq!(host.gpu_budget_stats().unwrap(), before);
        assert_eq!(host.gpu_submission_id(s), Some(current));
    }
    assert!(host.complete_gpu_submission(s, current));
    assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);
    host.close_tab(tab).unwrap();
    host.close_tab(cpu_tab).unwrap();
    host.shutdown();
}
