use std::path::PathBuf;
use std::time::{Duration, Instant};
use wasos_display::{ViewportRect, compose_cpu_frame, render_chrome_rgba};
use wasos_protocol::{
    ChromeBarState, ChromeTabBarItem, GpuError, GpuExecutionBudget, GpuLimits, Rect, VerifiedOrigin,
};

#[test]
fn gpu_budget_recovery() {
    let limits = GpuLimits::default();
    let budget = GpuExecutionBudget::new(1, 2, 2, 2, 3, 5_000).unwrap();

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process_with_budget(limits, budget)
        .unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let t1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(t1).unwrap();

    let scene_bytes = include_bytes!("../../../../www/scene3d.wasm");
    let i1 = host.spawn_abi_app(s1, scene_bytes, 320, 240).unwrap();
    assert!(
        host.step_interactive_session(s1, i1, surf1, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    assert!(
        host.step_interactive_session(s1, i1, surf1, 16, 32)
            .unwrap()
            .gpu_submitted
    );
    // 3.er envío excede `max_command_submissions_per_session = 2` y `max_inflight_per_session = 2`.
    let third = host
        .step_interactive_session(s1, i1, surf1, 16, 48)
        .unwrap();
    assert!(!third.gpu_submitted);

    let before_close = host.gpu_budget_stats().unwrap();
    assert_eq!(before_close.shader_compiles, 1);
    assert_eq!(before_close.command_submissions, 2);
    assert_eq!(before_close.inflight_work, 2);
    assert!(before_close.total_vram_bytes > 0);

    // Cerrar sesión 1 reclama el 100 % de compilaciones, envíos, trabajo en vuelo y VRAM.
    host.close_tab(t1).unwrap();
    let after_close = host.gpu_budget_stats().unwrap();
    assert_eq!(after_close.shader_compiles, 0);
    assert_eq!(after_close.command_submissions, 0);
    assert_eq!(after_close.inflight_work, 0);
    assert_eq!(after_close.total_vram_bytes, 0);

    // Sesión 2 puede volver a compilar, enviar y renderizar sin residuo de sesión 1.
    let t2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(t2).unwrap();
    let surf2 = host
        .create_tab_surface(t2, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(t2).unwrap();
    let i2 = host.spawn_abi_app(s2, scene_bytes, 320, 240).unwrap();
    assert!(
        host.step_interactive_session(s2, i2, surf2, 16, 64)
            .unwrap()
            .gpu_submitted
    );
    let rgba = host.render_gpu_offscreen(s2, 64, 64).unwrap();
    assert_eq!(rgba.len(), 64 * 64 * 4);
    assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);

    host.close_tab(t2).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn gpu_watchdog_timeout_attack() {
    // Parte A: exceso global entre dos sesiones acotado sin tirar el auxiliar.
    let limits = GpuLimits::default();
    let tight_global = GpuExecutionBudget::new(2, 2, 4, 2, 2, 5_000).unwrap();
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process_with_budget(limits, tight_global)
        .unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let scene = include_bytes!("../../../../www/scene3d.wasm");
    let t1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let i1 = host.spawn_abi_app(s1, scene, 320, 240).unwrap();
    assert!(
        host.step_interactive_session(s1, i1, surf1, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    assert!(
        host.step_interactive_session(s1, i1, surf1, 16, 32)
            .unwrap()
            .gpu_submitted
    );

    let t2 = host.open_tab(origin.clone()).unwrap();
    let s2 = host.tab_session(t2).unwrap();
    let surf2 = host
        .create_tab_surface(t2, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let i2 = host.spawn_abi_app(s2, scene, 320, 240).unwrap();
    assert!(
        !host
            .step_interactive_session(s2, i2, surf2, 16, 48)
            .unwrap()
            .gpu_submitted,
        "sesión 2 debe ser rechazada al agotarse el tope global de trabajo en vuelo"
    );
    assert!(host.gpu_child_pid().is_some());
    host.close_tab(t1).unwrap();
    host.close_tab(t2).unwrap();

    // Parte B: proveedor controlado colgado; watchdog vence en ~200 ms, mata y recoge el hijo.
    assert!(host.remove_gpu());
    let watchdog_budget = GpuExecutionBudget::new(4, 8, 8, 4, 8, 200).unwrap();
    host.install_gpu_process_with_command(
        PathBuf::from("/bin/sh"),
        vec!["-c".to_owned(), "exec sleep 30".to_owned()],
        limits,
        watchdog_budget,
    )
    .unwrap();

    let t_hang = host.open_tab(origin.clone()).unwrap();
    let s_hang = host.tab_session(t_hang).unwrap();
    let t_2d = host.open_tab(origin).unwrap();
    let s_2d = host.tab_session(t_2d).unwrap();
    let surf_2d = host
        .create_tab_surface(t_2d, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let i_2d = host
        .spawn_abi_app(s_2d, include_bytes!("../../../../www/index.wasm"), 320, 240)
        .unwrap();

    let start = Instant::now();
    let res = host.render_gpu_offscreen(s_hang, 64, 64);
    let elapsed = start.elapsed();
    assert_eq!(res, Err(GpuError::TimedOut));
    assert!(
        elapsed < Duration::from_secs(2),
        "watchdog demasiado lento: {elapsed:?}"
    );
    assert_eq!(host.gpu_child_pid(), None);

    // La presentación 2D en CPU y la barra confiable siguen operativas.
    assert!(
        host.step_interactive_session(s_2d, i_2d, surf_2d, 16, 16)
            .unwrap()
            .presented
            .is_some()
    );
    let fb = host
        .surface_framebuffer(s_2d, surf_2d)
        .unwrap()
        .expect("fb 2D");
    let chrome = render_chrome_rgba(
        320,
        56,
        &[ChromeTabBarItem {
            label: "Inicio".to_owned(),
            active: true,
        }],
        &ChromeBarState {
            address_text: "http://localhost:8080/".to_owned(),
            address_editing: false,
            address_cursor: 0,
            host_dialog: false,
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            badge: "CPU·OK".to_owned(),
            alert: None,
            confirm_prompt: None,
        },
    );
    let frame = compose_cpu_frame(
        320,
        296,
        56,
        &chrome,
        320,
        240,
        &fb,
        ViewportRect {
            x: 0,
            y: 56,
            w: 320,
            h: 240,
        },
    )
    .unwrap();
    assert_eq!(&frame[..320 * 56 * 4], chrome.as_slice());

    host.close_tab(t_hang).unwrap();
    host.close_tab(t_2d).unwrap();
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "surface",
    feature = "shell"
))]
#[test]
fn background_gpu_inflight_retire_and_resume() {
    use wasos_protocol::{GpuExecutionBudget, GpuLimits, Rect, VerifiedOrigin};

    let host = wasos_app::Host::default();
    host.install_abi().unwrap();
    host.install_surface().unwrap();
    host.install_shell().unwrap();
    host.install_gpu_process_with_budget(
        GpuLimits::default(),
        GpuExecutionBudget {
            max_inflight_per_session: 4,
            max_inflight_global: 8,
            ..GpuExecutionBudget::default()
        },
    )
    .unwrap();

    // App mínima que llama gpu_submit con Clear verde en cada frame.
    let wasm = wat::parse_str(
        r#"(module
            (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
            (memory (export "memory") 1)
            (global $last_rc (mut i32) (i32.const 0))
            ;; GpuCommand::Clear(r=0.1, g=0.8, b=0.2, a=1.0): op=1u8 + 4x f32 (17 bytes)
            (data (i32.const 0)
                "\82\11\00\01"
                "\cd\cc\cc\3d"
                "\cd\cc\4c\3f"
                "\cd\cc\4c\3e"
                "\00\00\80\3f"
            )
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local.set $rc (i32.wrap_i64 (call $submit (i32.const 0) (i32.const 20) (i32.const 0))))
                (global.set $last_rc (local.get $rc))
                (if (i32.ne (local.get $rc) (i32.const 0))
                    (then unreachable)
                )
            )
        )"#,
    )
    .unwrap();

    let tab = host
        .open_tab(VerifiedOrigin::local("bg_video.wasm").unwrap())
        .unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    let inst = host.spawn_abi_app(sid, &wasm, 64, 64).unwrap();

    // Simular > max_inflight_per_session frames en segundo plano retirando inflight.
    for i in 0..8u64 {
        let report = host
            .step_interactive_session(sid, inst, surf, 16, i * 16)
            .expect("gpu_submit en segundo plano no debe agotar inflight");
        assert!(report.gpu_submitted);
        host.complete_gpu_session_inflight(sid);
        assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);
    }

    // Al volver a la pestaña, la última escena GPU pendiente sigue intacta y renderiza.
    let rgba = host
        .render_gpu_offscreen(sid, 16, 16)
        .expect("la última escena GPU debe seguir disponible tras retirar inflight");
    assert_eq!(rgba.len(), 16 * 16 * 4);
    assert!(rgba[1] > rgba[0] && rgba[1] > rgba[2]);

    // Sin retirar inflight (spam en el mismo frame), el límite sigue bloqueando.
    let mut hit_quota = false;
    for i in 8..16u64 {
        match host.step_interactive_session(sid, inst, surf, 16, i * 16) {
            Ok(_) => {}
            Err(_) => {
                hit_quota = true;
                break;
            }
        }
    }
    assert!(
        hit_quota,
        "sin retirar inflight, max_inflight_per_session debe bloquear"
    );

    host.close_tab(tab).unwrap();
    host.shutdown();
}
