use wasos_display::{ViewportRect, compose_cpu_frame, render_chrome_rgba};
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, GpuError, Rect, VerifiedOrigin};

#[test]
fn gpu_process_render() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();
    assert!(host.provider_ids().contains(&22));
    assert!(!host.provider_ids().contains(&17));

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let bytes = include_bytes!("../../../../www/scene3d.wasm");
    let inst = host.spawn_abi_app(session, bytes, 320, 240).unwrap();
    let report = host
        .step_interactive_session(session, inst, surf, 16, 16)
        .unwrap();
    assert!(report.gpu_submitted);

    let budget = host.gpu_budget_stats().unwrap();
    assert!(
        !budget.host_vulkan_initialized,
        "el host no debe inicializar Vulkan cuando usa el proceso auxiliar GPU"
    );
    let pid = host.gpu_child_pid().expect("PID del auxiliar GPU");
    assert_ne!(pid, std::process::id());

    let rgba = host.render_gpu_offscreen(session, 128, 96).unwrap();
    assert_eq!(rgba.len(), 128 * 96 * 4);
    let corner = &rgba[0..4];
    assert!(
        rgba.chunks_exact(4).any(|px| px != corner),
        "el auxiliar GPU debe devolver una escena 3D visible"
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
    let after = host.gpu_budget_stats().unwrap();
    assert_eq!(after.shader_compiles, 0);
    assert_eq!(after.command_submissions, 0);
    assert_eq!(after.inflight_work, 0);
    assert_eq!(after.total_vram_bytes, 0);
    assert!(!after.host_vulkan_initialized);
}

#[test]
fn gpu_process_on_demand_lifecycle() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();
    assert_eq!(
        host.gpu_child_pid(),
        None,
        "no debe lanzar --gpu-child al arrancar sin pestañas GPU"
    );

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let bytes = include_bytes!("../../../../www/scene3d.wasm");

    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();
    let inst1 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
    let rep1 = host
        .step_interactive_session(s1, inst1, surf1, 16, 16)
        .unwrap();
    assert!(rep1.gpu_submitted);
    let pid1 = host.gpu_child_pid().expect("debe arrancar --gpu-child");
    host.close_tab(tab1).unwrap();
    assert_eq!(
        host.gpu_child_pid(),
        None,
        "al cerrar la última pestaña GPU debe apagarse --gpu-child"
    );

    let tab2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let surf2 = host
        .create_tab_surface(tab2, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab2).unwrap();
    let inst2 = host.spawn_abi_app(s2, bytes, 320, 240).unwrap();
    let rep2 = host
        .step_interactive_session(s2, inst2, surf2, 16, 32)
        .unwrap();
    assert!(rep2.gpu_submitted);
    let pid2 = host.gpu_child_pid().expect("debe relanzar --gpu-child");
    assert_ne!(pid2, pid1);
    let rgba = host.render_gpu_offscreen(s2, 128, 96).unwrap();
    let corner = &rgba[0..4];
    assert!(rgba.chunks_exact(4).any(|px| px != corner));
    host.close_tab(tab2).unwrap();
    assert_eq!(host.gpu_child_pid(), None);
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
}

#[test]
fn gpu_process_shutdown_on_app_destroy_same_tab() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();
    assert_eq!(host.gpu_child_pid(), None);

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let bytes = include_bytes!("../../../../www/scene3d.wasm");

    let tab1 = host.open_tab(origin).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();

    let inst1 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
    let rep1 = host
        .step_interactive_session(s1, inst1, surf1, 16, 16)
        .unwrap();
    assert!(rep1.gpu_submitted);
    let pid1 = host.gpu_child_pid().expect("debe arrancar --gpu-child");

    // Navegar a una app 2D en la misma pestaña destruye la instancia anterior sin cerrar la pestaña.
    host.destroy_abi_app(s1, inst1).unwrap();
    assert_eq!(
        host.gpu_child_pid(),
        None,
        "al destruir la última app GPU de la sesión debe apagarse --gpu-child"
    );

    let inst2 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
    let rep2 = host
        .step_interactive_session(s1, inst2, surf1, 16, 32)
        .unwrap();
    assert!(rep2.gpu_submitted);
    let pid2 = host.gpu_child_pid().expect("debe relanzar --gpu-child");
    assert_ne!(pid2, pid1);
    let rgba = host.render_gpu_offscreen(s1, 128, 96).unwrap();
    let corner = &rgba[0..4];
    assert!(rgba.chunks_exact(4).any(|px| px != corner));

    host.destroy_abi_app(s1, inst2).unwrap();
    assert_eq!(host.gpu_child_pid(), None);
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
}

#[test]
fn gpu_process_shutdown_on_same_tab_navigation_3d_to_2d() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();
    assert_eq!(host.gpu_child_pid(), None);

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let bytes_3d = include_bytes!("../../../../www/scene3d.wasm");
    let bytes_2d = include_bytes!("../../../../www/blog.wasm");

    let tab1 = host.open_tab(origin).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();

    let inst_3d = host.spawn_abi_app(s1, bytes_3d, 320, 240).unwrap();
    let rep_3d = host
        .step_interactive_session(s1, inst_3d, surf1, 16, 16)
        .unwrap();
    assert!(rep_3d.gpu_submitted);
    assert!(host.gpu_child_pid().is_some());

    // Simula navegación provisional: instancia entrante 2D creada antes de destruir la 3D saliente.
    let inst_2d = host.spawn_abi_app(s1, bytes_2d, 320, 240).unwrap();
    host.destroy_abi_app(s1, inst_3d).unwrap();
    assert_eq!(
        host.gpu_child_pid(),
        None,
        "al navegar de 3D a 2D en la misma pestaña debe apagarse --gpu-child"
    );

    let _ = host
        .step_interactive_session(s1, inst_2d, surf1, 16, 32)
        .unwrap();
    assert_eq!(host.gpu_child_pid(), None);

    host.destroy_abi_app(s1, inst_2d).unwrap();
    assert_eq!(host.gpu_child_pid(), None);
}

#[test]
fn gpu_process_same_tab_navigation_3d_to_3d_preserves_incoming_and_other_tab() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let bytes_3d = include_bytes!("../../../../www/scene3d.wasm");
    let bytes_2d = include_bytes!("../../../../www/blog.wasm");

    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();

    let inst1 = host.spawn_abi_app(s1, bytes_3d, 320, 240).unwrap();
    let rep1 = host
        .step_interactive_session(s1, inst1, surf1, 16, 16)
        .unwrap();
    assert!(rep1.gpu_submitted);
    let pid1 = host.gpu_child_pid().expect("debe arrancar --gpu-child");

    // Refleja ProvisionalGpuGuard durante el solapamiento 3D -> 3D en la misma pestaña.
    let base_limits = host.gpu_session_limits(s1).unwrap();
    let outgoing_vram = host.gpu_session_vram_bytes(s1).unwrap_or(0);
    let temp_limits = wasos_protocol::GpuLimits {
        max_session_vram_bytes: base_limits
            .max_session_vram_bytes
            .saturating_add(outgoing_vram)
            .min(base_limits.max_total_vram_bytes),
        max_buffers_per_session: base_limits.max_buffers_per_session.saturating_mul(2),
        max_shaders_per_session: base_limits.max_shaders_per_session.saturating_mul(2),
        max_pipelines_per_session: base_limits.max_pipelines_per_session.saturating_mul(2),
        ..base_limits
    };
    host.grant_session_gpu_limits(s1, temp_limits).unwrap();
    let inst2 = host.spawn_abi_app(s1, bytes_3d, 320, 240).unwrap();
    host.destroy_abi_app(s1, inst1).unwrap();
    host.revoke_session_gpu_limits(s1);

    assert_eq!(host.gpu_child_pid(), Some(pid1));
    let rep2 = host
        .step_interactive_session(s1, inst2, surf1, 16, 32)
        .unwrap();
    assert!(rep2.gpu_submitted);
    let rgba1 = host.render_gpu_offscreen(s1, 128, 96).unwrap();
    let corner1 = &rgba1[0..4];
    assert!(rgba1.chunks_exact(4).any(|px| px != corner1));

    // Segunda pestaña 3D activa: navegar tab1 de 3D a 2D no debe matar --gpu-child.
    let tab2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let surf2 = host
        .create_tab_surface(tab2, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let inst_tab2 = host.spawn_abi_app(s2, bytes_3d, 320, 240).unwrap();
    let rep_tab2 = host
        .step_interactive_session(s2, inst_tab2, surf2, 16, 48)
        .unwrap();
    assert!(rep_tab2.gpu_submitted);

    let inst_2d = host.spawn_abi_app(s1, bytes_2d, 320, 240).unwrap();
    host.destroy_abi_app(s1, inst2).unwrap();
    assert_eq!(host.gpu_child_pid(), Some(pid1));
    let rgba2 = host.render_gpu_offscreen(s2, 128, 96).unwrap();
    let corner2 = &rgba2[0..4];
    assert!(rgba2.chunks_exact(4).any(|px| px != corner2));

    host.destroy_abi_app(s1, inst_2d).unwrap();
    assert_eq!(host.gpu_child_pid(), Some(pid1));
    host.destroy_abi_app(s2, inst_tab2).unwrap();
    assert_eq!(host.gpu_child_pid(), None);
}

#[test]
fn reclaim_shared_slots_wrong_owner_attack() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let bytes_2d = include_bytes!("../../../../www/blog.wasm");

    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();

    let tab2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(tab2).unwrap();

    let inst1 = host.spawn_abi_app(s1, bytes_2d, 320, 240).unwrap();
    let _ = host
        .step_interactive_session(s1, inst1, surf1, 16, 16)
        .unwrap();

    assert!(
        !host.reclaim_abi_app_shared_slots(s2, inst1),
        "otra sesión no debe poder liberar los memfd de inst1"
    );
    let _ = host
        .step_interactive_session(s1, inst1, surf1, 16, 32)
        .unwrap();
    assert!(
        host.reclaim_abi_app_shared_slots(s1, inst1),
        "el dueño debe poder liberar sus memfd"
    );
    let _ = host
        .step_interactive_session(s1, inst1, surf1, 16, 48)
        .unwrap();

    host.destroy_abi_app(s1, inst1).unwrap();
    assert!(!host.reclaim_abi_app_shared_slots(s1, inst1));
}

#[test]
fn gpu_process_crash_attack() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let t_3d = host.open_tab(origin.clone()).unwrap();
    let s_3d = host.tab_session(t_3d).unwrap();
    let surf_3d = host
        .create_tab_surface(t_3d, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let inst_3d = host
        .spawn_abi_app(
            s_3d,
            include_bytes!("../../../../www/scene3d.wasm"),
            320,
            240,
        )
        .unwrap();

    let t_2d = host.open_tab(origin).unwrap();
    let s_2d = host.tab_session(t_2d).unwrap();
    let surf_2d = host
        .create_tab_surface(t_2d, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let inst_2d = host
        .spawn_abi_app(s_2d, include_bytes!("../../../../www/index.wasm"), 320, 240)
        .unwrap();

    host.activate_tab(t_3d).unwrap();
    assert!(
        host.step_interactive_session(s_3d, inst_3d, surf_3d, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    let pid = host.gpu_child_pid().expect("PID auxiliar GPU");
    assert_ne!(pid, std::process::id());

    host.activate_tab(t_2d).unwrap();
    assert!(
        host.step_interactive_session(s_2d, inst_2d, surf_2d, 16, 16)
            .unwrap()
            .presented
            .is_some()
    );

    let before = host
        .surface_framebuffer(s_2d, surf_2d)
        .unwrap()
        .expect("primer frame 2D");

    // Simular caída abrupta del proceso auxiliar GPU.
    assert!(host.kill_gpu_child());
    assert_eq!(host.gpu_child_pid(), None);
    assert_eq!(
        host.render_gpu_offscreen(s_3d, 64, 64),
        Err(GpuError::DeviceUnavailable)
    );
    assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

    // La pestaña 2D, las sesiones y la barra confiable siguen operativas en CPU.
    assert_eq!(host.tab_session(t_3d), Ok(s_3d));
    assert_eq!(host.tab_session(t_2d), Ok(s_2d));
    // El índice solo redibuja si cambia. Forzar scroll después de la caída
    // distingue una presentación nueva de la reutilización del último frame.
    use wasos_protocol::{InputEvent, KeyAction};
    assert_eq!(
        host.dispatch_input(InputEvent::key(4, KeyAction::Down).unwrap()),
        Ok(s_2d)
    );
    let report = host
        .step_interactive_session(s_2d, inst_2d, surf_2d, 16, 32)
        .unwrap();
    assert!(report.presented.is_some());
    let fb = host
        .surface_framebuffer(s_2d, surf_2d)
        .unwrap()
        .expect("fb 2D");
    assert_eq!(fb.len(), before.len());
    assert!(
        fb != before,
        "el scroll debe cambiar los píxeles tras la caída"
    );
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
            badge: "GPU·ERR".to_owned(),
            alert: Some("Auxiliar GPU caido".to_owned()),
            confirm_prompt: None,
        },
    );
    let composed = compose_cpu_frame(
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
    assert_eq!(&composed[..320 * 56 * 4], chrome.as_slice());

    host.close_tab(t_3d).unwrap();
    host.close_tab(t_2d).unwrap();
}

#[test]
fn gpu_process_circuit_breaker_attack() {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let scene = include_bytes!("../../../../www/scene3d.wasm");
    let t_bad = host.open_tab(origin.clone()).unwrap();
    let s_bad = host.tab_session(t_bad).unwrap();
    let surf_bad = host
        .create_tab_surface(t_bad, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();
    let inst_bad = host.spawn_abi_app(s_bad, scene, 320, 240).unwrap();

    let t_good = host.open_tab(origin).unwrap();
    let s_good = host.tab_session(t_good).unwrap();
    let surf_good = host
        .create_tab_surface(t_good, Rect::new(0, 56, 320, 240).unwrap())
        .unwrap();

    // Provocar 2 fallos seguidos del auxiliar GPU atribuidos a `s_bad`.
    host.activate_tab(t_bad).unwrap();
    assert!(
        host.step_interactive_session(s_bad, inst_bad, surf_bad, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    assert!(host.gpu_child_pid().is_some());
    assert!(host.kill_gpu_child());
    assert_eq!(
        host.render_gpu_offscreen(s_bad, 32, 32),
        Err(GpuError::DeviceUnavailable)
    );
    assert_eq!(
        host.render_gpu_offscreen(s_bad, 32, 32),
        Err(GpuError::DeviceUnavailable)
    );

    // Habilitar recuperación para sesiones sanas: `s_bad` debe seguir bloqueada
    // sin relanzar `--gpu-child`.
    host.recover_gpu_child();
    assert_eq!(
        host.render_gpu_offscreen(s_bad, 32, 32),
        Err(GpuError::DeviceUnavailable)
    );
    assert_eq!(
        host.gpu_child_pid(),
        None,
        "una sesión con circuit breaker abierto no debe relanzar --gpu-child"
    );

    // Una sesión sana sí puede relanzar `--gpu-child` y renderizar.
    host.activate_tab(t_good).unwrap();
    let inst_good = host.spawn_abi_app(s_good, scene, 320, 240).unwrap();
    assert!(
        host.step_interactive_session(s_good, inst_good, surf_good, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    let good_rgba = host.render_gpu_offscreen(s_good, 32, 32).unwrap();
    assert_eq!(good_rgba.len(), 32 * 32 * 4);
    assert!(host.gpu_child_pid().is_some());

    // Cerrar/recargar la sesión culpable limpia el breaker y permite reintentar.
    host.close_gpu_session(s_bad);
    host.activate_tab(t_bad).unwrap();
    let inst_bad_reloaded = host.spawn_abi_app(s_bad, scene, 320, 240).unwrap();
    assert!(
        host.step_interactive_session(s_bad, inst_bad_reloaded, surf_bad, 16, 32)
            .unwrap()
            .gpu_submitted
    );
    let recovered = host.render_gpu_offscreen(s_bad, 32, 32).unwrap();
    assert_eq!(recovered.len(), 32 * 32 * 4);

    host.close_tab(t_bad).unwrap();
    host.close_tab(t_good).unwrap();
}
