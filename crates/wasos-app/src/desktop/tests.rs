use super::*;

use crate::boot;
use wasos_protocol::Rect;

#[test]
fn desktop_idle_wakeup() {
    let host = boot().unwrap();
    let origin = VerifiedOrigin::local("index.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    let loaded = host
        .load_local_wasm(
            session,
            origin,
            include_bytes!("../../../../www/index.wasm"),
            800,
            540,
            None,
        )
        .unwrap();
    let mut instance = Some(loaded.instance);
    let mut step = |now, events: &[AbiEvent]| {
        host.step_tab_frame_isolated(session, &mut instance, surface, 16, now, events)
            .unwrap()
            .unwrap()
    };
    let first = step(0, &[]);
    assert!(first.presented.is_some());
    assert!(can_wait_for_input(&host, first.on_demand, false, false));
    assert!(!can_wait_for_input(&host, first.on_demand, true, false));
    assert!(!can_wait_for_input(&host, first.on_demand, false, true));
    assert!(!can_wait_for_input(&host, false, false, false));
    assert!(step(16, &[]).presented.is_none());
    let next = step(
        1000,
        &[AbiEvent {
            kind: AbiEventKind::Resize,
            a: 640,
            b: 480,
            c: 1000,
        }],
    );
    assert_eq!(next.events_consumed, 1);
    assert_eq!(next.presented.map(|(w, h, _)| (w, h)), Some((640, 480)));
    assert!(next.on_demand);
    host.close_tab(tab).unwrap();
}

fn trap_module() -> &'static [u8] {
    // Módulo mínimo: memory(1), wasos_init(i32,i32), wasos_frame(i32) -> unreachable
    &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f, 0x7f,
        0x00, 0x60, 0x01, 0x7f, 0x00, 0x03, 0x03, 0x02, 0x00, 0x01, 0x05, 0x03, 0x01, 0x00, 0x01,
        0x07, 0x25, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, 0x0a, b'w', b'a',
        b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00, 0x00, 0x0b, b'w', b'a', b's', b'o',
        b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00, 0x01, 0x0a, 0x08, 0x02, 0x02, 0x00, 0x0b,
        0x03, 0x00, 0x00, 0x0b,
    ]
}

#[test]
fn desktop_step_marks_error_and_clears_confirm() {
    let host = boot().unwrap();
    let origin = VerifiedOrigin::local("trap.wasm").unwrap();
    let tab_id = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab_id).unwrap();
    let surface = host
        .create_tab_surface(tab_id, Rect::new(0, 56, 160, 100).unwrap())
        .unwrap();
    let loaded = host
        .load_local_wasm(session, origin.clone(), trap_module(), 160, 100, None)
        .unwrap();
    let mut tab = DesktopTab {
        tab: tab_id,
        session,
        surface,
        instance: Some(loaded.instance),
        frame_gen: 0,
        origin,
        label: "Local".to_owned(),
        url: "trap.wasm".to_owned(),
        badge: "LOCAL".to_owned(),
        alert: None,
        pending_resize: Some((320, 200)),
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };
    let mut pending_confirm = Some(PendingHostConfirm::ExternalNav(
        "https://externo.wasos.local/".to_owned(),
    ));

    match step_active_tab_frame(&host, &mut tab, 16, 100, &mut pending_confirm) {
        TabFrameOutcome::TabFailed { cleared_confirm } => assert!(cleared_confirm),
        _ => panic!("esperaba TabFailed"),
    }
    assert!(tab.instance.is_none());
    assert!(tab.pending_resize.is_none());
    assert_eq!(tab.badge, "ERROR");
    assert!(
        tab.alert
            .as_deref()
            .is_some_and(|m| m.contains("ERROR EN FRAME"))
    );
    assert!(pending_confirm.is_none());
    assert_eq!(host.abi_session_instances(session), Ok(0));

    // Un error global de proveedor (ABI ausente) mantiene su propio diagnóstico.
    let loaded2 = host
        .load_local_wasm(
            session,
            tab.origin.clone(),
            &[
                0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f,
                0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, 0x03, 0x03, 0x02, 0x00, 0x01, 0x05, 0x03, 0x01,
                0x00, 0x01, 0x07, 0x25, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
                0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00, 0x00, 0x0b,
                b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00, 0x01, 0x0a,
                0x07, 0x02, 0x02, 0x00, 0x0b, 0x02, 0x00, 0x0b,
            ],
            160,
            100,
            None,
        )
        .unwrap();
    tab.instance = Some(loaded2.instance);
    tab.badge = "LOCAL".to_owned();
    tab.alert = None;
    assert!(host.remove_abi());
    match step_active_tab_frame(&host, &mut tab, 16, 116, &mut pending_confirm) {
        TabFrameOutcome::GlobalUnavailable(AbiError::Unavailable) => {}
        _ => panic!("esperaba GlobalUnavailable"),
    }
    assert!(tab.instance.is_some());
    assert_eq!(tab.badge, "LOCAL");
    assert!(tab.alert.is_none());
}

#[test]
fn desktop_pending_frame_progress() {
    let host = boot().unwrap();
    let origin = VerifiedOrigin::local("index.wasm").unwrap();

    let tab_a_id = host.open_tab(origin.clone()).unwrap();
    let s_a = host.tab_session(tab_a_id).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a_id, Rect::new(0, 56, 160, 100).unwrap())
        .unwrap();
    let loaded_a = host
        .load_local_wasm(
            s_a,
            origin.clone(),
            include_bytes!("../../../../www/index.wasm"),
            160,
            100,
            None,
        )
        .unwrap();
    let tab_a = DesktopTab {
        tab: tab_a_id,
        session: s_a,
        surface: surf_a,
        instance: Some(loaded_a.instance),
        frame_gen: 1,
        origin: origin.clone(),
        label: "A".to_owned(),
        url: "a.wasm".to_owned(),
        badge: "LOCAL".to_owned(),
        alert: None,
        pending_resize: None,
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };

    let tab_b_id = host.open_tab(origin.clone()).unwrap();
    let s_b = host.tab_session(tab_b_id).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b_id, Rect::new(0, 56, 160, 100).unwrap())
        .unwrap();
    let loaded_b = host
        .load_local_wasm(
            s_b,
            origin.clone(),
            include_bytes!("../../../../www/index.wasm"),
            160,
            100,
            None,
        )
        .unwrap();
    let mut tab_b = DesktopTab {
        tab: tab_b_id,
        session: s_b,
        surface: surf_b,
        instance: Some(loaded_b.instance),
        frame_gen: 1,
        origin,
        label: "B".to_owned(),
        url: "b.wasm".to_owned(),
        badge: "LOCAL".to_owned(),
        alert: None,
        pending_resize: None,
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };

    let mut queue = TabFrameQueue::default();
    let (_tx_a, rx_a) = std::sync::mpsc::channel();
    let ticket_a = PendingFrameTicket {
        tab: tab_a_id,
        session: s_a,
        instance: loaded_a.instance,
        frame_gen: 1,
    };
    assert!(queue.submit(ticket_a, rx_a));
    // Cola acotada a 1 frame pendiente por pestaña.
    let (_tx_dup, rx_dup) = std::sync::mpsc::channel();
    assert!(!queue.submit(ticket_a, rx_dup));
    assert!(queue.is_pending(tab_a_id));
    assert!(queue.has_pending());
    assert!(queue.poll_for_tab(&tab_a).is_none());

    // Mientras A está pendiente, cambiar a B y avanzar B no se bloquea.
    let mut pending_confirm = None;
    match step_active_tab_frame(&host, &mut tab_b, 16, 100, &mut pending_confirm) {
        TabFrameOutcome::Stepped { report, .. } => assert!(report.presented.is_some()),
        _ => panic!("tab_b debe avanzar sin bloquearse por tab_a"),
    }

    // Cerrar A cancela su entrada pendiente sin afectar a B.
    queue.cancel(tab_a_id);
    assert!(!queue.is_pending(tab_a_id));
    assert!(!queue.has_pending());
    host.close_tab(tab_a_id).unwrap();
    host.close_tab(tab_b_id).unwrap();
}

#[test]
fn desktop_late_frame_attack() {
    let host = boot().unwrap();
    let origin = VerifiedOrigin::local("index.wasm").unwrap();
    let tab_id = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab_id).unwrap();
    let surface = host
        .create_tab_surface(tab_id, Rect::new(0, 56, 4, 4).unwrap())
        .unwrap();
    let old_loaded = host
        .load_local_wasm(
            session,
            origin.clone(),
            include_bytes!("../../../../www/index.wasm"),
            4,
            4,
            None,
        )
        .unwrap();
    let mut queue = TabFrameQueue::default();
    let (tx_old, rx_old) = std::sync::mpsc::channel();
    assert!(queue.submit(
        PendingFrameTicket {
            tab: tab_id,
            session,
            instance: old_loaded.instance,
            frame_gen: 1,
        },
        rx_old,
    ));

    // Reemplazar instancia (navegación / recarga) incrementando frame_gen.
    let new_loaded = host
        .load_local_wasm(
            session,
            origin.clone(),
            include_bytes!("../../../../www/index.wasm"),
            4,
            4,
            None,
        )
        .unwrap();
    let tab = DesktopTab {
        tab: tab_id,
        session,
        surface,
        instance: Some(new_loaded.instance),
        frame_gen: 2,
        origin,
        label: "Reemplazada".to_owned(),
        url: "new.wasm".to_owned(),
        badge: "LOCAL".to_owned(),
        alert: None,
        pending_resize: None,
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };

    // Inyectar frame tardío de la instancia previa con navegación forjada y píxeles.
    tx_old
        .send(Ok(AbiFrameReport {
            presented: Some((4, 4, vec![0xAA; 4 * 4 * 4])),
            events_consumed: 0,
            logs: vec!["forged".to_owned()],
            nav_request: Some(wasos_protocol::AbiNavRequest::SameOrigin {
                route: wasos_protocol::AppRoute::parse("/forged").unwrap(),
                mode: wasos_protocol::NavMode::Push,
            }),
            gpu_submitted: false,
            pointer_capture: None,
            on_demand: false,
            memory_bytes: 0,
        }))
        .unwrap();

    // El resultado tardío se descarta silenciosamente y limpia la ranura.
    assert!(queue.poll_for_tab(&tab).is_none());
    assert!(!queue.is_pending(tab_id));
    host.close_tab(tab_id).unwrap();
}

#[test]
fn desktop_tab_gpu_circuit_breaker_halts_and_resets() {
    let host = crate::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab_id = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab_id).unwrap();
    let surface = host
        .create_tab_surface(tab_id, Rect::new(0, 56, 320, 200).unwrap())
        .unwrap();
    let mut tab = DesktopTab {
        tab: tab_id,
        session,
        surface,
        instance: None,
        frame_gen: 0,
        origin,
        label: "3D".to_owned(),
        url: "scene3d.wasm".to_owned(),
        badge: "LOCAL".to_owned(),
        alert: None,
        pending_resize: None,
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };

    // 1.er fallo: conserva aviso transitorio pero no detiene la pestaña todavía.
    assert!(!record_tab_gpu_fault(
        &mut tab,
        Some("GPU AUXILIAR NO DISPONIBLE (DeviceUnavailable)".to_owned())
    ));
    assert_eq!(tab.gpu_faults, 1);
    assert!(!tab.gpu_halted);
    assert!(
        tab.alert
            .as_deref()
            .is_some_and(|msg| msg.contains("GPU AUXILIAR NO DISPONIBLE"))
    );

    // 2.º fallo: dispara circuit breaker, detiene la pestaña (0% CPU/GPU) y avisa.
    assert!(record_tab_gpu_fault(
        &mut tab,
        Some("GPU AUXILIAR NO DISPONIBLE (DeviceUnavailable)".to_owned())
    ));
    assert_eq!(tab.gpu_faults, 2);
    assert!(tab.gpu_halted);
    let alert = tab.alert.as_deref().unwrap_or("");
    assert!(alert.contains("PESTAÑA DETENIDA"), "alert={alert}");
    assert!(alert.contains("RECARGAR"), "alert={alert}");

    // Recargar la pestaña limpia contadores, alerta y estado detenido.
    let mut tmp = std::env::temp_dir();
    tmp.push(format!(
        "wasos-cb-reset-{}-{}.wasm",
        std::process::id(),
        tab_id.0
    ));
    std::fs::write(&tmp, include_bytes!("../../../../www/index.wasm")).unwrap();
    super::loader::load_local_into_tab(&host, (320, 200), &mut tab, tmp.to_str().unwrap());
    let _ = std::fs::remove_file(&tmp);

    assert_eq!(tab.gpu_faults, 0);
    assert!(!tab.gpu_halted);
    assert!(tab.alert.is_none());

    host.close_tab(tab_id).unwrap();
}

#[test]
fn desktop_memory_budget_denial_blocks_resume_and_heavy_profile() {
    use wasos_protocol::{AbiLimits, BackgroundTabScheduler, MultiTabMemoryBudget};

    let host = boot().unwrap();
    let mib = 1024 * 1024;
    let make_tab = |name: &str, load_now: bool| -> DesktopTab {
        let origin = VerifiedOrigin::local(name).unwrap();
        let tab_id = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab_id).unwrap();
        let surface = host
            .create_tab_surface(tab_id, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let instance = if load_now {
            Some(
                host.load_local_wasm(
                    session,
                    origin.clone(),
                    include_bytes!("../../../../www/index.wasm"),
                    160,
                    100,
                    None,
                )
                .unwrap()
                .instance,
            )
        } else {
            None
        };
        DesktopTab {
            tab: tab_id,
            session,
            surface,
            instance,
            frame_gen: 1,
            origin,
            label: name.to_owned(),
            url: name.to_owned(),
            badge: if load_now {
                "LOCAL".to_owned()
            } else {
                "SUSPENDIDA".to_owned()
            },
            alert: None,
            pending_resize: None,
            gpu_faults: 0,
            gpu_halted: false,
            has_gpu_scene: false,
            gpu_scene_dirty: false,
            heavy_profile: false,
            compute_gpu_enabled: false,
            suspended: !load_now,
            ram_used_bytes: 0,
        }
    };

    let mut tabs = vec![
        make_tab("a.wasm", true),
        make_tab("b.wasm", true),
        make_tab("c.wasm", false),
    ];
    let id_a = tabs[0].tab;
    let id_b = tabs[1].tab;
    let id_c = tabs[2].tab;
    let s_c = tabs[2].session;

    let mut mem_budget = MultiTabMemoryBudget::default(); // 512 MiB RAM / 256 MiB VRAM
    let mut bg_scheduler =
        BackgroundTabScheduler::new(wasos_protocol::BackgroundTabPolicy::Pause).unwrap();
    bg_scheduler.set_pinned(id_a, true);
    bg_scheduler.set_pinned(id_b, true);
    mem_budget.record(id_a, 256 * mib, 0);
    mem_budget.record(id_b, 256 * mib, 0);
    assert_eq!(mem_budget.total_ram_bytes(), 512 * mib);

    // Ruta 1 (IS-02): reanudar C con A y B fijadas agotando el presupuesto -> denegado, 0 llamadas al cargador.
    let mut loader_calls = 0usize;
    let res_resume = try_resume_suspended_tab_with_budget(
        &host,
        &mut tabs,
        2,
        &mut mem_budget,
        &bg_scheduler,
        |_| {
            loader_calls += 1;
        },
    );
    assert_eq!(res_resume, Err(AbiError::InstanceLimitExceeded));
    assert_eq!(loader_calls, 0);
    assert!(tabs[2].suspended);
    assert!(tabs[2].instance.is_none());
    assert!(
        tabs[2]
            .alert
            .as_deref()
            .is_some_and(|m| m.contains("PRESUPUESTO DE MEMORIA AGOTADO"))
    );
    assert!(!tabs[0].suspended && tabs[0].instance.is_some());
    assert!(!tabs[1].suspended && tabs[1].instance.is_some());
    assert_eq!(mem_budget.total_ram_bytes(), 512 * mib);

    // Ruta 2 (IS-02): confirmar perfil pesado en C con presupuesto agotado -> denegado, sin conceder permiso ni cargar.
    tabs[2].alert = None;
    let res_heavy = try_confirm_heavy_profile_with_budget(
        &host,
        &mut tabs,
        2,
        &mut mem_budget,
        &bg_scheduler,
        |_| {
            loader_calls += 1;
        },
    );
    assert_eq!(res_heavy, Err(AbiError::InstanceLimitExceeded));
    assert_eq!(loader_calls, 0);
    assert!(!tabs[2].heavy_profile);
    assert_eq!(host.session_abi_limits(s_c), Ok(AbiLimits::default()));
    assert!(
        tabs[2]
            .alert
            .as_deref()
            .is_some_and(|m| m.contains("PRESUPUESTO DE MEMORIA AGOTADO PARA PERFIL PESADO"))
    );
    assert!(!tabs[0].suspended && tabs[0].instance.is_some());
    assert!(!tabs[1].suspended && tabs[1].instance.is_some());
    assert_eq!(mem_budget.total_ram_bytes(), 512 * mib);

    // Al desfijar A se libera presupuesto: el perfil pesado de C se concede y suspende únicamente A (B sigue viva).
    bg_scheduler.set_pinned(id_a, false);
    let mut heavy_loader_calls = 0usize;
    let res_heavy_ok = try_confirm_heavy_profile_with_budget(
        &host,
        &mut tabs,
        2,
        &mut mem_budget,
        &bg_scheduler,
        |tab| {
            heavy_loader_calls += 1;
            let loaded = host
                .load_local_wasm(
                    tab.session,
                    tab.origin.clone(),
                    include_bytes!("../../../../www/index.wasm"),
                    160,
                    100,
                    None,
                )
                .unwrap();
            tab.instance = Some(loaded.instance);
            tab.suspended = false;
            tab.badge = "LOCAL".to_owned();
        },
    );
    assert_eq!(res_heavy_ok, Ok(vec![id_a]));
    assert_eq!(heavy_loader_calls, 1);
    assert!(tabs[0].suspended && tabs[0].instance.is_none());
    assert!(!tabs[1].suspended && tabs[1].instance.is_some());
    assert!(tabs[2].heavy_profile && tabs[2].instance.is_some());
    assert_eq!(
        host.session_abi_limits(s_c),
        Ok(AbiLimits::heavy_app_profile())
    );
    assert_eq!(
        mem_budget.total_ram_bytes(),
        256 * mib + AbiLimits::heavy_app_profile().max_memory_bytes
    );

    // Al desfijar B y reanudar A, se suspende B y se carga A correctamente.
    bg_scheduler.set_pinned(id_b, false);
    let mut resume_loader_calls = 0usize;
    let res_resume_ok = try_resume_suspended_tab_with_budget(
        &host,
        &mut tabs,
        0,
        &mut mem_budget,
        &bg_scheduler,
        |tab| {
            resume_loader_calls += 1;
            let loaded = host
                .load_local_wasm(
                    tab.session,
                    tab.origin.clone(),
                    include_bytes!("../../../../www/index.wasm"),
                    160,
                    100,
                    None,
                )
                .unwrap();
            tab.instance = Some(loaded.instance);
            tab.suspended = false;
            tab.badge = "LOCAL".to_owned();
        },
    );
    assert_eq!(res_resume_ok, Ok(vec![id_b]));
    assert_eq!(resume_loader_calls, 1);
    assert!(!tabs[0].suspended && tabs[0].instance.is_some());
    assert!(tabs[1].suspended && tabs[1].instance.is_none());

    host.close_tab(id_a).unwrap();
    host.close_tab(id_b).unwrap();
    host.close_tab(id_c).unwrap();
}

#[test]
fn desktop_nav_back_blocked_in_loopback_only_destroys_stale_instance_without_wrong_owner() {
    use wasos_protocol::{AppRoute, EgressMode};

    let host = boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab_id = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab_id).unwrap();
    let surface = host
        .create_tab_surface(tab_id, Rect::new(0, 56, 160, 100).unwrap())
        .unwrap();

    // Primera página: devserver.wasm
    let dev_route = AppRoute::parse("/devserver.wasm").unwrap();
    let _ = host
        .host_navigate(session, origin.clone(), dev_route)
        .unwrap();

    // Segunda página: sqlite.wasm con instancia viva vinculada a la generación actual.
    let sqlite_route = AppRoute::parse("/sqlite.wasm").unwrap();
    let _ = host
        .host_navigate(session, origin.clone(), sqlite_route)
        .unwrap();
    let inst = host
        .spawn_abi_app(
            session,
            include_bytes!("../../../../www/index.wasm"),
            160,
            100,
        )
        .unwrap();

    let mut tab = DesktopTab {
        tab: tab_id,
        session,
        surface,
        instance: Some(inst),
        frame_gen: 1,
        origin,
        label: "sqlite".to_owned(),
        url: "http://localhost:8080/sqlite.wasm".to_owned(),
        badge: "DEV".to_owned(),
        alert: None,
        pending_resize: None,
        gpu_faults: 0,
        gpu_halted: false,
        has_gpu_scene: false,
        gpu_scene_dirty: false,
        heavy_profile: false,
        compute_gpu_enabled: false,
        suspended: false,
        ram_used_bytes: 0,
    };

    // El usuario acepta un puerto local -> la pestaña pasa a LoopbackOnly (solo 127.0.0.1).
    host.set_session_egress_mode(session, EgressMode::LoopbackOnly);

    // El usuario pulsa Atrás (<): nav_back avanza NavGeneration a devserver.wasm.
    let prev = host.nav_back(session).unwrap().unwrap();
    let target = format_entry_url(&prev.origin, &prev.route);
    let mut url_hashes = std::collections::BTreeMap::new();
    load_url_into_tab(
        &host,
        (160, 100),
        &mut tab,
        &mut url_hashes,
        &target,
        false,
        None,
    );

    assert!(tab.instance.is_none());
    assert_eq!(tab.url, "http://localhost:8080/devserver.wasm");
    assert_eq!(tab.badge, "ERROR");
    assert!(
        tab.alert
            .as_deref()
            .is_some_and(|m| m.contains("MODO SOLO LOCAL"))
    );

    let mut pending_confirm = None;
    assert!(matches!(
        step_active_tab_frame(&host, &mut tab, 16, 16, &mut pending_confirm),
        TabFrameOutcome::Idle
    ));

    host.close_tab(tab_id).unwrap();
}

#[test]
fn desktop_open_tab_fits_default_shell_layout() {
    let host = crate::boot().unwrap();
    let cfg = wasos_protocol::DisplayConfig::new(800, 532, 68, 1).unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = open_desktop_tab(
        &host,
        cfg,
        origin,
        "Directorio".to_owned(),
        "http://localhost:8080/index.wasm".to_owned(),
    )
    .expect("chrome_height(68) + height(532) == 600 debe caber en el layout por defecto");
    host.close_tab(tab.tab).unwrap();
}

#[test]
fn desktop_refresh_budget() {
    assert_eq!(frame_delay_ms(60.0, 17_000), 0);
    assert_eq!(frame_delay_ms(60.0, 14_000), 2);
    assert_eq!(frame_delay_ms(60.0, 2_000), 4);
    assert_eq!(frame_delay_ms(120.0, 9_000), 0);
    assert_eq!(frame_delay_ms(59.94, 15_000), 1);
}

#[test]
fn desktop_refresh_invalid_attack() {
    for hz in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
        assert_eq!(frame_delay_ms(hz, 1), 4);
    }
    assert_eq!(frame_delay_ms(60.0, u64::MAX), 0);
    assert_eq!(frame_delay_ms(24.0, 0), 4);
}

#[test]
fn concurrent_background_budget() {
    use std::time::Duration;
    assert!(!defer_background(false, Duration::from_secs(5)));
    assert!(!defer_background(true, Duration::from_micros(2999)));
    assert!(defer_background(true, Duration::from_millis(3)));
}

#[test]
fn ux09_host_nav_can_go_back_and_forward() {
    let host = boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab_id = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab_id).unwrap();

    assert!(!host.nav_can_go_back(session));
    assert!(!host.nav_can_go_forward(session));

    let r1 = wasos_protocol::AppRoute::parse("/a.wasm").unwrap();
    let r2 = wasos_protocol::AppRoute::parse("/b.wasm").unwrap();
    host.host_navigate(session, origin.clone(), r1).unwrap();
    assert!(!host.nav_can_go_back(session));
    assert!(!host.nav_can_go_forward(session));

    host.host_navigate(session, origin, r2).unwrap();
    assert!(host.nav_can_go_back(session));
    assert!(!host.nav_can_go_forward(session));

    host.nav_back(session).unwrap();
    assert!(!host.nav_can_go_back(session));
    assert!(host.nav_can_go_forward(session));

    host.nav_forward(session).unwrap();
    assert!(host.nav_can_go_back(session));
    assert!(!host.nav_can_go_forward(session));

    host.close_tab(tab_id).unwrap();
}

#[test]
fn desktop_pacing_deadlines() {
    let mut clock = FrameClock::default();
    assert_eq!(clock.wait_ns(60.0, 0, 8_000_000), 8_666_667);
    assert_eq!(clock.wait_ns(60.0, 16_900_000, 24_000_000), 9_333_334);
    assert_eq!(clock.wait_ns(120.0, 34_000_000, 36_000_000), 6_333_333);
}

#[test]
fn desktop_pacing_stall_attack() {
    let mut clock = FrameClock::default();
    assert_eq!(clock.wait_ns(60.0, 0, 900_000_000), 0);
    assert_eq!(clock.wait_ns(60.0, 900_000_000, 902_000_000), 14_666_667);
    for hz in [0.0, f32::NAN, f32::INFINITY, 1.0, f32::MAX] {
        assert_eq!(clock.wait_ns(hz, 0, 0), 16_666_667);
    }
    assert_eq!(clock.wait_ns(60.0, u64::MAX, u64::MAX), 0);
}

#[test]
fn ux04_drag_and_drop_local_wasm_opens_isolated_tab() {
    let host = boot().unwrap();
    let cfg = wasos_protocol::DisplayConfig::new(160, 100, 56, 4).unwrap();
    let base_origin = VerifiedOrigin::local("index.wasm").unwrap();
    let mut base_tab = super::loader::open_desktop_tab(
        &host,
        cfg,
        base_origin,
        "Inicio".to_owned(),
        String::new(),
    )
    .unwrap();
    let loaded_base = host
        .load_local_wasm(
            base_tab.session,
            base_tab.origin.clone(),
            include_bytes!("../../../../www/index.wasm"),
            160,
            100,
            None,
        )
        .unwrap();
    base_tab.instance = Some(loaded_base.instance);
    let base_id = base_tab.tab;
    let base_session = base_tab.session;
    let mut tabs = vec![base_tab];
    let mut active_idx = 0usize;

    let tmp_dir = std::env::temp_dir().join(format!("wasos-ux04-ok-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let wasm_path = tmp_dir.join("dropped_app.wasm");
    std::fs::write(&wasm_path, include_bytes!("../../../../www/index.wasm")).unwrap();
    // Archivo hermano que el módulo soltado NO debe poder leer.
    std::fs::write(tmp_dir.join("secret.txt"), b"top-secret").unwrap();

    let res = super::loader::open_dropped_wasm_tab(
        &host,
        cfg,
        (320, 200),
        &mut tabs,
        &mut active_idx,
        wasm_path.to_str().unwrap(),
    );
    assert_eq!(res, Ok(super::loader::DroppedWasmOutcome::Opened(1)));
    assert_eq!(tabs.len(), 2);
    assert_eq!(active_idx, 1);
    assert_eq!(tabs[0].tab, base_id);
    assert_ne!(tabs[1].tab, base_id);
    assert_ne!(tabs[1].session, base_session);
    assert!(tabs[1].instance.is_some());
    assert_eq!(tabs[1].origin.as_str(), "local:dropped_app.wasm");
    assert_eq!(host.active_tab_id(), Ok(Some(tabs[1].tab)));
    // Ninguna concesión de carpeta o archivo otorgada.
    assert_eq!(host.fs_active_dir_grants(), Ok(0));
    assert_eq!(host.fs_stats().map(|s| s.active_grants), Ok(0));

    let _ = host.close_tab(tabs[1].tab);
    let _ = host.close_tab(tabs[0].tab);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn ux04_drag_and_drop_non_wasm_and_dir_isolation_attack() {
    let host = boot().unwrap();
    let cfg = wasos_protocol::DisplayConfig::new(160, 100, 56, 4).unwrap();
    let base_origin = VerifiedOrigin::local("index.wasm").unwrap();
    let base_tab = super::loader::open_desktop_tab(
        &host,
        cfg,
        base_origin,
        "Inicio".to_owned(),
        String::new(),
    )
    .unwrap();
    let base_id = base_tab.tab;
    let mut tabs = vec![base_tab];
    let mut active_idx = 0usize;

    let tmp_dir = std::env::temp_dir().join(format!("wasos-ux04-atk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let real_wasm = tmp_dir.join("real.wasm");
    std::fs::write(&real_wasm, include_bytes!("../../../../www/index.wasm")).unwrap();
    let txt_file = tmp_dir.join("notes.txt");
    std::fs::write(&txt_file, b"hello").unwrap();
    let dir_as_wasm = tmp_dir.join("evil.wasm");
    std::fs::create_dir_all(&dir_as_wasm).unwrap();
    let corrupt_wasm = tmp_dir.join("corrupt.wasm");
    std::fs::write(&corrupt_wasm, b"not-a-valid-wasm").unwrap();
    let symlink_wasm = tmp_dir.join("link.wasm");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real_wasm, &symlink_wasm).unwrap();

    let traversal = format!("{}/../real.wasm", tmp_dir.display());
    let injected_nl = format!("{}\n", real_wasm.display());
    let injected_bidi = format!("{}\u{202E}", real_wasm.display());
    let mut bad_paths = vec![
        "",
        "relative.wasm",
        traversal.as_str(),
        injected_nl.as_str(),
        injected_bidi.as_str(),
        txt_file.to_str().unwrap(),
        dir_as_wasm.to_str().unwrap(),
        corrupt_wasm.to_str().unwrap(),
    ];
    #[cfg(unix)]
    bad_paths.push(symlink_wasm.to_str().unwrap());

    for bad in bad_paths {
        let res = super::loader::open_dropped_wasm_tab(
            &host,
            cfg,
            (320, 200),
            &mut tabs,
            &mut active_idx,
            bad,
        );
        assert!(res.is_err(), "debía rechazarse: {bad:?}");
        assert_eq!(tabs.len(), 1, "no debe abrir pestaña para {bad:?}");
        assert_eq!(active_idx, 0);
        assert_eq!(tabs[0].tab, base_id);
        assert_eq!(host.fs_active_dir_grants(), Ok(0));
        assert_eq!(host.fs_stats().map(|s| s.active_grants), Ok(0));
    }

    let _ = host.close_tab(tabs[0].tab);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn ux04_drag_and_drop_heavy_wasm_requests_consent_and_rejects_oversize() {
    let host = boot().unwrap();
    let cfg = wasos_protocol::DisplayConfig::new(160, 100, 56, 4).unwrap();
    let base_origin = VerifiedOrigin::local("index.wasm").unwrap();
    let base_tab = super::loader::open_desktop_tab(
        &host,
        cfg,
        base_origin,
        "Inicio".to_owned(),
        String::new(),
    )
    .unwrap();
    let base_id = base_tab.tab;
    let base_session = base_tab.session;
    let mut tabs = vec![base_tab];
    let mut active_idx = 0usize;
    let mut mem_budget = wasos_protocol::MultiTabMemoryBudget::default();
    let bg_scheduler =
        wasos_protocol::BackgroundTabScheduler::new(wasos_protocol::BackgroundTabPolicy::Pause)
            .unwrap();

    let tmp_dir = std::env::temp_dir().join(format!("wasos-ux04-heavy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Módulo válido con sección custom de relleno para superar 8 MiB pero quedar <= 32 MiB.
    let mut heavy_bytes = include_bytes!("../../../../www/index.wasm").to_vec();
    let pad_len = 9 * 1024 * 1024;
    heavy_bytes.push(0); // custom section
    let mut rem = pad_len + 1; // 1 byte de longitud del nombre ("")
    loop {
        let mut b = (rem & 0x7f) as u8;
        rem >>= 7;
        if rem != 0 {
            b |= 0x80;
        }
        heavy_bytes.push(b);
        if rem == 0 {
            break;
        }
    }
    heavy_bytes.push(0); // nombre vacío
    heavy_bytes.resize(heavy_bytes.len() + pad_len, 0);
    let heavy_path = tmp_dir.join("heavy_cad.wasm");
    std::fs::write(&heavy_path, &heavy_bytes).unwrap();

    // Sin consentimiento previo: pide perfil pesado y NO abre ni escala la pestaña base.
    let res = super::loader::open_dropped_wasm_tab(
        &host,
        cfg,
        (320, 200),
        &mut tabs,
        &mut active_idx,
        heavy_path.to_str().unwrap(),
    );
    let validated = match res {
        Ok(super::loader::DroppedWasmOutcome::NeedsHeavyProfile { path, reason }) => {
            assert!(reason.contains("limite estandar 8 MiB"), "{reason}");
            path
        }
        other => panic!("esperaba NeedsHeavyProfile, recibi {other:?}"),
    };
    assert_eq!(tabs.len(), 1);
    assert_eq!(active_idx, 0);
    assert_eq!(tabs[0].tab, base_id);
    assert!(!tabs[0].heavy_profile);
    assert_eq!(
        host.session_abi_limits(base_session),
        Ok(wasos_protocol::AbiLimits::default())
    );

    // Con consentimiento explícito: abre en pestaña aislada con perfil pesado.
    let idx = super::loader::open_dropped_wasm_heavy_tab(
        &host,
        cfg,
        (320, 200),
        &mut tabs,
        &mut active_idx,
        &mut mem_budget,
        &bg_scheduler,
        &validated,
    )
    .expect("heavy drop tras consentimiento debe abrir");
    assert_eq!(idx, 1);
    assert_eq!(tabs.len(), 2);
    assert_eq!(active_idx, 1);
    assert!(tabs[1].heavy_profile);
    assert!(tabs[1].instance.is_some());
    assert_eq!(tabs[1].origin.as_str(), "local:heavy_cad.wasm");
    assert!(!tabs[0].heavy_profile);
    assert_eq!(
        host.session_abi_limits(tabs[1].session),
        Ok(wasos_protocol::AbiLimits::heavy_app_profile())
    );

    // Módulo > 32 MiB: rechazo directo sin ofrecer perfil pesado.
    let too_big_path = tmp_dir.join("huge.wasm");
    let f = std::fs::File::create(&too_big_path).unwrap();
    f.set_len(33 * 1024 * 1024).unwrap();
    drop(f);
    let res_huge = super::loader::open_dropped_wasm_tab(
        &host,
        cfg,
        (320, 200),
        &mut tabs,
        &mut active_idx,
        too_big_path.to_str().unwrap(),
    );
    assert!(res_huge.is_err());
    assert_eq!(tabs.len(), 2);

    let _ = host.close_tab(tabs[1].tab);
    let _ = host.close_tab(tabs[0].tab);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn desktop_aot_cache_purge_disable_and_wasi_lite_toggle() {
    let host = crate::boot().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "wasos-desktop-aot-ctrl-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);

    // Con disable=true no se habilita la caché en disco.
    assert!(!super::enable_default_aot_cache_at(
        &host, &dir, false, true
    ));
    assert_eq!(host.aot_cache_stats(), Ok(None));

    // Habilitar, comprobar estado y purgar vía host.clear_aot_cache().
    assert!(super::enable_default_aot_cache_at(
        &host, &dir, false, false
    ));
    assert!(host.aot_cache_stats().unwrap().is_some());
    let keep = dir.join("user-note.txt");
    std::fs::write(&keep, b"ok").unwrap();
    assert_eq!(host.clear_aot_cache(), Ok(true));
    assert_eq!(std::fs::read(&keep).unwrap(), b"ok");
    assert_eq!(host.aot_cache_stats().unwrap().unwrap().entries, 0);

    // purge=true + disable=true limpia y deja desactivada la caché en disco.
    let host2 = crate::boot().unwrap();
    assert!(!super::enable_default_aot_cache_at(
        &host2, &dir, true, true
    ));
    assert_eq!(host2.aot_cache_stats(), Ok(None));

    // Toggle por sesión de wasi_lite: apagado por defecto, activable y revocable.
    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    assert!(
        !host
            .session_abi_limits(s1.id())
            .unwrap()
            .wasi_lite_enabled()
    );
    assert!(
        host.set_session_wasi_lite(s1.id(), true)
            .unwrap()
            .wasi_lite_enabled()
    );
    assert!(
        !host
            .session_abi_limits(s2.id())
            .unwrap()
            .wasi_lite_enabled()
    );
    host.revoke_session_abi_profile(s1.id());
    assert!(
        !host
            .session_abi_limits(s1.id())
            .unwrap()
            .wasi_lite_enabled()
    );

    drop(s2);
    drop(s1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[cfg(unix)]
fn desktop_blocks_cache_private_and_purge() {
    use super::aot_cache::configure_blocks_cache;
    use std::os::unix::fs::PermissionsExt;
    let host = boot().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "wasos-blocks-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    configure_blocks_cache(&host, &dir, false, false).unwrap();
    assert!(host.blocks_disk_cache_stats().unwrap().is_some());
    assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
    host.disable_blocks_disk_cache().unwrap();
    let origin = dir.join("a".repeat(64));
    std::fs::create_dir(&origin).unwrap();
    let block = origin.join(format!("{}.bao", "b".repeat(64)));
    std::fs::write(&block, b"stale").unwrap();
    configure_blocks_cache(&host, &dir, true, true).unwrap();
    assert!(!block.exists());
    assert_eq!(host.blocks_disk_cache_stats(), Ok(None));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(configure_blocks_cache(&host, &dir, false, false).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
