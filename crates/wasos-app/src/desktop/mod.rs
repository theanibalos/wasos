mod aot_cache;
mod frame_queue;
mod gpu_menu;
mod loader;
mod modals;
mod navigation;
mod network_menu;
mod tab_budget;
#[cfg(test)]
mod tests;

#[cfg(test)]
use aot_cache::enable_default_aot_cache_at;
use aot_cache::{default_aot_cache_dir, enable_default_aot_cache, enable_default_blocks_cache};
use frame_queue::{
    FrameClock, FrameStats, TabFrameOutcome, can_wait_for_input, defer_background, frame_delay_ms,
    record_tab_gpu_fault, step_active_tab_frame,
};
#[cfg(test)]
use frame_queue::{PendingFrameTicket, TabFrameQueue};
use loader::{
    DEFAULT_DOCKER_INDEX, DroppedWasmOutcome, EMBEDDED_WELCOME_WASM, clamp_content_size,
    format_entry_url, is_web_url, load_local_into_tab, load_url_into_tab, open_desktop_tab,
    open_dropped_wasm_heavy_tab, open_dropped_wasm_tab, poll_active_native_pick,
};
use modals::{
    ActiveLoadingJob, PendingHostConfirm, ToastActionKind, build_confirm_modal_spec,
    build_security_popover_spec, classify_alert_toast, compose_sub_rect_over,
    is_network_block_alert, start_heavy_loading_job,
};
use tab_budget::{
    ActiveNativePick, DesktopTab, reclaim_paused_tab_slots, tab_budget_ram_bytes,
    try_confirm_heavy_profile_with_budget, try_resume_suspended_tab_with_budget,
};

use crate::Host;
use wasos_protocol::VerifiedOrigin;
#[cfg(test)]
use wasos_protocol::{AbiError, AbiEvent, AbiEventKind, AbiFrameReport};

pub(super) fn run_desktop_window(
    path: Option<&std::path::Path>,
    fixture_path: Option<&std::path::Path>,
    storage_dir: Option<&std::path::Path>,
    gpu_adapter: Option<&str>,
    profile: crate::DesktopProfile,
) -> std::process::ExitCode {
    let mut selected = gpu_adapter.map(str::to_owned);
    loop {
        let mut restart = None;
        let result = run_window_once(
            path,
            fixture_path,
            storage_dir,
            selected.as_deref(),
            profile,
            &mut restart,
        );
        if restart.is_none() {
            return result;
        }
        selected = restart;
    }
}

fn run_window_once(
    path: Option<&std::path::Path>,
    fixture_path: Option<&std::path::Path>,
    storage_dir: Option<&std::path::Path>,
    gpu_adapter: Option<&str>,
    profile: crate::DesktopProfile,
    restart: &mut Option<String>,
) -> std::process::ExitCode {
    use std::collections::BTreeMap;
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, ChromeBarState, ChromeTabBarItem, ContentHash,
        DisplayConfig, DisplayEvent, NavDecision,
    };

    // La superficie de Vulkan pertenece al host y debe caer antes que la ventana SDL.
    let mut window;
    use crate::DesktopProfile;
    let host = match profile {
        DesktopProfile::Laboratory => match crate::boot_desktop_with_gpu_adapter(gpu_adapter) {
            Ok(host) => host,
            Err(err) => {
                eprintln!("error arrancando host: {err}");
                return std::process::ExitCode::FAILURE;
            }
        },
        DesktopProfile::ThirdParty | DesktopProfile::CheckThirdParty => {
            if fixture_path.is_some() {
                eprintln!("perfil de terceros: fixture prohibido");
                return std::process::ExitCode::from(2);
            }
            match crate::boot_third_party_with_gpu_adapter(gpu_adapter) {
                Ok(host) => host,
                Err(err) => {
                    eprintln!("perfil de terceros: {err}");
                    return std::process::ExitCode::from(2);
                }
            }
        }
    };
    if profile == DesktopProfile::CheckThirdParty {
        let mut ids = host.provider_ids();
        ids.sort_unstable();
        println!("{ids:?}");
        host.shutdown();
        return std::process::ExitCode::SUCCESS;
    }

    let _ = host.add_https_system_roots();
    let _ = host.enable_audio_system_output();
    if let Some(dir) = storage_dir
        && let Err(msg) = host.configure_persistent_storage(dir)
    {
        eprintln!("{msg}");
        return std::process::ExitCode::FAILURE;
    }

    let cfg = match DisplayConfig::new(800, 532, 68, 1) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("configuración display inválida: {err:?}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let gpu_process = host.is_gpu_process();
    let gpu_local = host.has_gpu_backend() && !gpu_process;
    let open = if gpu_local {
        wasos_display::SdlWindow::open_gpu_window
    } else {
        wasos_display::SdlWindow::open
    };
    window = match open("WasOS · Navegador Wasm", cfg) {
        Ok(w) => w,
        Err(err) => {
            eprintln!("no se pudo abrir la ventana SDL3: {err:?}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if gpu_local {
        let Some(handle) = window.native_handle() else {
            eprintln!("Vulkan requiere una ventana Wayland o X11");
            return std::process::ExitCode::FAILURE;
        };
        let (w, h) = window.pixel_size();
        if let Err(err) = host.attach_gpu_window(handle, w, h) {
            eprintln!("error conectando Vulkan: {err:?}");
            return std::process::ExitCode::FAILURE;
        }
    }

    let mut url_hashes: BTreeMap<String, ContentHash> = BTreeMap::new();
    let mut dmabuf_enabled = true;
    let mut tabs: Vec<DesktopTab> = Vec::with_capacity(1);
    let cli_arg = path.and_then(|p| p.to_str()).map(str::to_owned);
    let initial_url = cli_arg
        .clone()
        .unwrap_or_else(|| DEFAULT_DOCKER_INDEX.to_owned());

    let Ok(init_origin) = VerifiedOrigin::http_loopback("localhost", Some(8080)) else {
        return std::process::ExitCode::FAILURE;
    };
    let initial_label = if is_web_url(&initial_url) {
        "Directorio".to_owned()
    } else {
        "Local".to_owned()
    };
    let first_tab =
        match open_desktop_tab(&host, cfg, init_origin, initial_label, initial_url.clone()) {
            Ok(t) => t,
            Err(msg) => {
                eprintln!("{msg}");
                return std::process::ExitCode::FAILURE;
            }
        };
    tabs.push(first_tab);

    if is_web_url(&initial_url) {
        load_url_into_tab(
            &host,
            (cfg.width, cfg.height),
            &mut tabs[0],
            &mut url_hashes,
            &initial_url,
            true,
            None,
        );
        if path.is_none() && tabs[0].instance.is_none() {
            let (init_w, init_h) = (cfg.width.clamp(160, 1024), cfg.height.clamp(100, 768));
            let welcome_origin = VerifiedOrigin::local("index.wasm").unwrap();
            if let Ok(loaded) = host.load_local_wasm(
                tabs[0].session,
                welcome_origin,
                EMBEDDED_WELCOME_WASM,
                init_w,
                init_h,
                None,
            ) {
                tabs[0].instance = Some(loaded.instance);
                tabs[0].origin = loaded.origin;
                tabs[0].label = "Inicio".to_owned();
                tabs[0].url = "local:index.wasm".to_owned();
                tabs[0].badge = "INICIO".to_owned();
                tabs[0].alert = None;
            }
        }
    } else {
        load_local_into_tab(&host, (cfg.width, cfg.height), &mut tabs[0], &initial_url);
        if let Some(mp4) = fixture_path
            && tabs[0].instance.is_some()
            && let Ok(Some(entry)) = host.nav_current(tabs[0].session)
        {
            let helper =
                Host::resolve_media_helper_path_with(None, std::env::current_exe().ok().as_deref());
            match helper {
                Some(helper_path) => {
                    if let Err(err) = host.media_open_mp4_fixture(
                        tabs[0].session,
                        entry.generation,
                        mp4,
                        &helper_path,
                    ) {
                        tabs[0].alert = Some(format!("MP4 BLOQUEADO: {err:?}"));
                    } else {
                        tabs[0].badge = "MP4 LOCAL".to_owned();
                    }
                }
                None => {
                    tabs[0].alert = Some("MP4 BLOQUEADO: falta wasos-media-helper".to_owned());
                }
            }
        }
    }

    let mut active_idx = 0usize;
    let _ = host.activate_tab(tabs[active_idx].tab);
    let mut bg_scheduler = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause)
        .expect("política de segundo plano válida");
    let mut mem_budget = wasos_protocol::MultiTabMemoryBudget::default();
    for t in &tabs {
        if t.instance.is_some() {
            mem_budget.record(t.tab, tab_budget_ram_bytes(&host, t), 0);
        }
    }

    let mut last_ms = window.ticks_ms();
    let mut host_dialog = false;
    let mut address_editing = false;
    let mut security_popover_open = false;
    let mut network_menu: Option<network_menu::Menu> = None;
    let mut gpu_menu: Option<gpu_menu::Menu> = None;
    let mut toast_expire_at_ms: Option<u64> = None;
    let mut last_alert_for_toast: Option<String> = None;
    let mut last_toast_action: Option<ToastActionKind> = None;
    let mut address_editor = wasos_display::AddressEditor::new();
    let mut pending_confirm: Option<PendingHostConfirm> = None;
    let mut loading_job: Option<ActiveLoadingJob> = None;
    let mut navigation = navigation::Navigation::new();
    let mut active_pick: Option<ActiveNativePick> = None;
    enable_default_aot_cache(&host);
    enable_default_blocks_cache(&host);
    let mut last_opened_pick_id: Option<wasos_protocol::FilePickRequestId> = None;
    let mut active_ime_composing = false;
    let mut aot_flash_until_ms: Option<u64> = None;
    let mut last_badge_was_hit = false;
    let mut chrome_tabs: Vec<ChromeTabBarItem> = Vec::new();

    let reset_transient_ui = |window: &mut wasos_display::SdlWindow,
                              host: &Host,
                              address_editing: &mut bool,
                              security_popover_open: &mut bool,
                              pending_confirm: &mut Option<PendingHostConfirm>,
                              host_dialog: bool,
                              pick_active: bool| {
        let mut had_modal = false;
        window.set_mouse_captured(false);
        if *address_editing {
            *address_editing = false;
            window.set_address_editing(false);
            had_modal = true;
        }
        if *security_popover_open {
            *security_popover_open = false;
            window.set_security_popover(None);
            had_modal = true;
        }
        if pending_confirm.take().is_some() {
            window.set_confirm_modal(None);
            had_modal = true;
        }
        if had_modal && !host_dialog && !pick_active {
            let _ = host.leave_host_dialog();
        }
    };

    let mut wait_for_input = false;
    let mut last_gpu_frame: Option<(
        wasos_protocol::SessionId,
        Option<wasos_protocol::AbiInstanceId>,
        u32,
        u32,
        usize,
        usize,
        bool,
        bool,
        bool,
        (wasos_protocol::EgressMode, bool, bool, bool, bool),
        (String, String, Option<String>),
        (
            Option<(usize, usize)>,
            Option<wasos_display::ChromeHit>,
            Option<wasos_display::ChromeHit>,
            Option<wasos_display::ModalHit>,
            Option<wasos_display::ModalHit>,
            Option<wasos_display::ErrorCardHit>,
            Option<wasos_display::ToastHit>,
            Option<wasos_display::SecurityPopoverHit>,
            Option<wasos_display::LoadingModalSpec>,
            bool,
        ),
    )> = None;
    let mut last_media_frames: Option<(wasos_protocol::SessionId, u64)> = None;
    let measure = std::env::var("WASOS_FRAME_STATS").as_deref() == Ok("1");
    // Wayland compone la ventana. Evitar bloquear la siguiente vuelta en el
    // refresco de SDL cuando el compositor ya está regulando la presentación.
    let paced = !gpu_local
        && match std::env::var("WASOS_FRAME_CLOCK").as_deref() {
            Ok("sdl") => false,
            Ok("host") => true,
            _ => matches!(
                window.native_handle(),
                Some(wasos_protocol::NativeWindowHandle::Wayland { .. })
            ),
        };
    let mut vsync = window.configure_vsync(!paced, measure);
    if paced && vsync != Some(0) {
        vsync = window.configure_vsync(true, measure);
    }
    let paced = paced && vsync == Some(0);
    if measure {
        eprintln!(
            "wasos-frame hz={} vsync={vsync:?} host={paced}",
            window.refresh_hz()
        );
    }
    let epoch = std::time::Instant::now();
    let mut clock = FrameClock::default();
    let mut stats = FrameStats::default();
    let mut bg_cursor = 0usize;
    'desktop: loop {
        let mut close_batch = wasos_display::TabCloseBatch::new();
        let events = if wait_for_input {
            clock = FrameClock::default();
            stats.last = None;
            let before = window.ticks_ms();
            match window.wait_events(tabs.len(), 250) {
                Some(events) => events,
                // Un timeout no requiere ejecutar el guest ni volver a copiar la pantalla.
                None if window.ticks_ms().saturating_sub(before) >= 250 => continue,
                None => {
                    // Error o retorno anticipado de SDL. Evitar el sondeo activo.
                    window.delay_ms(16);
                    window.poll_events(tabs.len())
                }
            }
        } else {
            window.poll_events(tabs.len())
        };
        // Una navegación que reinicia la vuelta necesita el primer frame sin esperar.
        let frame_start = std::time::Instant::now();
        wait_for_input = false;
        for ev in events {
            if navigation.active() {
                match &ev {
                    DisplayEvent::NavReload | DisplayEvent::HostDeny => {
                        navigation.cancel();
                        continue;
                    }
                    DisplayEvent::SwitchTab(_)
                    | DisplayEvent::SwitchTabNext
                    | DisplayEvent::SwitchTabPrev
                    | DisplayEvent::NewTab
                    | DisplayEvent::DuplicateTab
                    | DisplayEvent::CloseActiveTab
                    | DisplayEvent::NavBack
                    | DisplayEvent::NavForward
                    | DisplayEvent::FocusAddressBar
                    | DisplayEvent::ToggleAirgap
                    | DisplayEvent::SetEgressMode(_)
                    | DisplayEvent::ToggleWasiLite
                    | DisplayEvent::ToggleComputeGpu
                    | DisplayEvent::ToggleHostDialog
                    | DisplayEvent::PurgeAotCache
                    | DisplayEvent::ErrorCardRetry
                    | DisplayEvent::ErrorCardAllowNetwork
                    | DisplayEvent::ToastAction => navigation.cancel(),
                    DisplayEvent::CloseTab(idx) if *idx == active_idx => navigation.cancel(),
                    _ => {}
                }
            }
            match ev {
                DisplayEvent::Quit => {
                    if let Some(job) = loading_job.take() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    break 'desktop;
                }
                DisplayEvent::WindowResized { width, height } => {
                    let target = clamp_content_size(width, height);
                    for tab in &mut tabs {
                        tab.pending_resize = Some(target);
                    }
                }
                DisplayEvent::SwitchTab(idx) => {
                    if idx < tabs.len() && idx != active_idx {
                        window.set_mouse_captured(false);
                        active_ime_composing = false;
                        reset_transient_ui(
                            &mut window,
                            &host,
                            &mut address_editing,
                            &mut security_popover_open,
                            &mut pending_confirm,
                            host_dialog,
                            active_pick.is_some(),
                        );
                        if idx != active_idx {
                            reclaim_paused_tab_slots(&host, &tabs[active_idx], &bg_scheduler);
                        }
                        active_idx = idx;
                        let target_id = tabs[active_idx].tab;
                        mem_budget.touch(target_id);
                        if tabs[active_idx].suspended && !tabs[active_idx].url.is_empty() {
                            let csize = window.content_size();
                            let resume_url = tabs[active_idx].url.clone();
                            let _ = try_resume_suspended_tab_with_budget(
                                &host,
                                &mut tabs,
                                active_idx,
                                &mut mem_budget,
                                &bg_scheduler,
                                |tab| {
                                    if is_web_url(&resume_url) {
                                        let known = url_hashes.get(&resume_url).copied();
                                        load_url_into_tab(
                                            &host,
                                            csize,
                                            tab,
                                            &mut url_hashes,
                                            &resume_url,
                                            false,
                                            known,
                                        );
                                    } else {
                                        load_local_into_tab(&host, csize, tab, &resume_url);
                                    }
                                },
                            );
                        }
                        if tabs[active_idx].has_gpu_scene {
                            tabs[active_idx].gpu_scene_dirty = true;
                        }
                        let _ = host.activate_tab(target_id);
                    }
                }
                DisplayEvent::NewTab => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let blank_origin = VerifiedOrigin::local("blank.wasm").unwrap();
                    match open_desktop_tab(
                        &host,
                        cfg,
                        blank_origin,
                        "Nueva".to_owned(),
                        String::new(),
                    ) {
                        Ok(new_tab) => {
                            reclaim_paused_tab_slots(&host, &tabs[active_idx], &bg_scheduler);
                            tabs.push(new_tab);
                            active_idx = tabs.len() - 1;
                            let _ = host.activate_tab(tabs[active_idx].tab);
                        }
                        Err(_) => {
                            tabs[active_idx].alert =
                                Some("LIMITE DE PESTANAS ALCANZADO (32)".to_owned());
                        }
                    }
                }
                DisplayEvent::DuplicateTab => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let source_url = tabs[active_idx].url.trim().to_owned();
                    let source_label = tabs[active_idx].label.clone();
                    let blank_origin = VerifiedOrigin::local("blank.wasm").unwrap();
                    match open_desktop_tab(&host, cfg, blank_origin, source_label, String::new()) {
                        Ok(new_tab) => {
                            reclaim_paused_tab_slots(&host, &tabs[active_idx], &bg_scheduler);
                            let insert_idx = active_idx + 1;
                            tabs.insert(insert_idx, new_tab);
                            active_idx = insert_idx;
                            let _ = host.activate_tab(tabs[active_idx].tab);
                            if !source_url.is_empty() {
                                let csize = window.content_size();
                                if is_web_url(&source_url) {
                                    let known = url_hashes.get(&source_url).copied();
                                    load_url_into_tab(
                                        &host,
                                        csize,
                                        &mut tabs[active_idx],
                                        &mut url_hashes,
                                        &source_url,
                                        true,
                                        known,
                                    );
                                } else {
                                    load_local_into_tab(
                                        &host,
                                        csize,
                                        &mut tabs[active_idx],
                                        &source_url,
                                    );
                                }
                            }
                        }
                        Err(_) => {
                            tabs[active_idx].alert =
                                Some("LIMITE DE PESTANAS ALCANZADO (32)".to_owned());
                        }
                    }
                }
                DisplayEvent::CloseTab(idx) => {
                    let open_ids: Vec<_> = tabs.iter().map(|t| t.tab).collect();
                    close_batch.push_index(&open_ids, idx);
                }
                DisplayEvent::CloseActiveTab => {
                    let open_ids: Vec<_> = tabs.iter().map(|t| t.tab).collect();
                    close_batch.push_index(&open_ids, active_idx);
                }
                DisplayEvent::ToggleHostDialog => {
                    if address_editing || active_pick.is_some() {
                        continue;
                    }
                    if security_popover_open {
                        security_popover_open = false;
                        window.set_security_popover(None);
                    }
                    host_dialog = !host_dialog;
                    if host_dialog {
                        window.set_mouse_captured(false);
                        let _ = host.enter_host_dialog();
                    } else {
                        let _ = host.leave_host_dialog();
                    }
                }
                DisplayEvent::ToggleSecurityPopover => {
                    if navigation.active()
                        || address_editing
                        || active_pick.is_some()
                        || pending_confirm.is_some()
                        || loading_job.is_some()
                    {
                        continue;
                    }
                    gpu_menu = None;
                    network_menu = None;
                    security_popover_open = !security_popover_open;
                    if security_popover_open {
                        window.set_mouse_captured(false);
                        window.set_security_popover(Some(build_security_popover_spec(
                            &host,
                            &tabs[active_idx],
                            &bg_scheduler,
                        )));
                        let _ = host.enter_host_dialog();
                    } else {
                        window.set_security_popover(None);
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                    }
                }
                DisplayEvent::CloseSecurityPopover => {
                    if security_popover_open {
                        security_popover_open = false;
                        window.set_security_popover(None);
                        if !host_dialog
                            && !address_editing
                            && active_pick.is_none()
                            && pending_confirm.is_none()
                        {
                            let _ = host.leave_host_dialog();
                        }
                    }
                }
                DisplayEvent::SetEgressMode(target_mode) => {
                    let sid = tabs[active_idx].session;
                    let current = host.session_egress_mode(sid);
                    if current != target_mode {
                        host.set_session_egress_mode(sid, target_mode);
                        let msg = match target_mode {
                            wasos_protocol::EgressMode::LoopbackOnly => {
                                "MODO SOLO LOCAL: internet bloqueado, permitido 127.0.0.1 (Ctrl+E)"
                            }
                            wasos_protocol::EgressMode::Airgap => {
                                "MODO AISLADO ACTIVO: toda red bloqueada, incluido 127.0.0.1 (Ctrl+E)"
                            }
                            wasos_protocol::EgressMode::Standard => {
                                "MODO INTERNET (permisos de red previos siguen revocados)"
                            }
                        };
                        tabs[active_idx].alert = Some(msg.to_owned());
                    }
                    if security_popover_open {
                        window.set_security_popover(Some(build_security_popover_spec(
                            &host,
                            &tabs[active_idx],
                            &bg_scheduler,
                        )));
                    }
                }
                DisplayEvent::ToastAction => match last_toast_action.take() {
                    Some(ToastActionKind::AllowNetwork) => {
                        let sid = tabs[active_idx].session;
                        host.set_session_egress_mode(sid, wasos_protocol::EgressMode::Standard);
                        tabs[active_idx].alert = None;
                        let csize = window.content_size();
                        if is_web_url(&tabs[active_idx].url) {
                            let target = tabs[active_idx].url.clone();
                            let known = url_hashes.get(&target).copied();
                            load_url_into_tab(
                                &host,
                                csize,
                                &mut tabs[active_idx],
                                &mut url_hashes,
                                &target,
                                false,
                                known,
                            );
                        }
                    }
                    Some(ToastActionKind::Reload) => {
                        let csize = window.content_size();
                        if is_web_url(&tabs[active_idx].url) {
                            let sid = tabs[active_idx].session;
                            if let Ok(entry) = host.nav_reload(sid) {
                                let target = format_entry_url(&entry.origin, &entry.route);
                                load_url_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &mut url_hashes,
                                    &target,
                                    false,
                                    None,
                                );
                            }
                        } else {
                            let path_str = tabs[active_idx].url.clone();
                            load_local_into_tab(&host, csize, &mut tabs[active_idx], &path_str);
                        }
                    }
                    Some(ToastActionKind::Unmute) => {
                        host.set_audio_session_muted(tabs[active_idx].session, false);
                        tabs[active_idx].alert = Some("AUDIO ACTIVO".to_owned());
                    }
                    None => {}
                },
                DisplayEvent::ModalFocusNext | DisplayEvent::ModalFocusPrev => {}
                DisplayEvent::ToggleAirgap => {
                    let active_tab = &mut tabs[active_idx];
                    let mode = host.cycle_session_egress_mode(active_tab.session);
                    match mode {
                        wasos_protocol::EgressMode::LoopbackOnly => {
                            if matches!(pending_confirm, Some(PendingHostConfirm::ExternalNav(_))) {
                                pending_confirm = None;
                                window.set_confirm_modal(None);
                                if !host_dialog && !address_editing && active_pick.is_none() {
                                    let _ = host.leave_host_dialog();
                                }
                            }
                            active_tab.alert = Some(
                                "MODO SOLO LOCAL: internet bloqueado, permitido 127.0.0.1 (Ctrl+E)"
                                    .to_owned(),
                            );
                        }
                        wasos_protocol::EgressMode::Airgap => {
                            if pending_confirm.take().is_some() {
                                window.set_confirm_modal(None);
                                if !host_dialog && !address_editing && active_pick.is_none() {
                                    let _ = host.leave_host_dialog();
                                }
                            }
                            active_tab.alert = Some(
                                "MODO AISLADO ACTIVO: toda red bloqueada, incluido 127.0.0.1 (Ctrl+E)"
                                    .to_owned(),
                            );
                        }
                        wasos_protocol::EgressMode::Standard => {
                            active_tab.alert = Some(
                                "MODO RED OK (permisos de red previos siguen revocados)".to_owned(),
                            );
                        }
                    }
                }
                DisplayEvent::ToggleBackgroundPin => {
                    let active_tab = &mut tabs[active_idx];
                    if active_tab.gpu_halted {
                        bg_scheduler.set_pinned(active_tab.tab, false);
                        active_tab.alert = Some(
                            "PESTANA DETENIDA: recarga antes de fijar en segundo plano".to_owned(),
                        );
                    } else if bg_scheduler.toggle_pinned(active_tab.tab) {
                        active_tab.alert = Some(
                            "SEGUNDO PLANO ACTIVO: seguira corriendo al cambiar de pestana (Ctrl+B)"
                                .to_owned(),
                        );
                    } else {
                        active_tab.alert = Some(
                            "SEGUNDO PLANO PAUSADO: se congelara al cambiar de pestana (Ctrl+B)"
                                .to_owned(),
                        );
                    }
                }
                DisplayEvent::ToggleWasiLite => {
                    let active_tab = &mut tabs[active_idx];
                    let current = host
                        .session_abi_limits(active_tab.session)
                        .map(|l| l.wasi_lite_enabled())
                        .unwrap_or(false);
                    match host.set_session_wasi_lite(active_tab.session, !current) {
                        Ok(updated) => {
                            let state = if updated.wasi_lite_enabled() {
                                "ACTIVO (solo 8 funciones sin disco ni red; pulsa R para recargar)"
                            } else {
                                "DESACTIVADO (pulsa R para recargar)"
                            };
                            active_tab.alert = Some(format!("WASI-LITE {state} (Ctrl+Shift+U)"));
                        }
                        Err(_) => {
                            active_tab.alert = Some(
                                "ERROR: no se pudo cambiar WASI-LITE en esta pestana".to_owned(),
                            );
                        }
                    }
                }
                DisplayEvent::ToggleComputeGpu => {
                    let active_tab = &mut tabs[active_idx];
                    if !active_tab.compute_gpu_enabled {
                        match host.enable_session_compute_gpu_profile(active_tab.session) {
                            Ok(applied) => {
                                active_tab.compute_gpu_enabled = true;
                                let vram = wasos_display::format_compute_vram_bytes(
                                    applied.max_session_vram_bytes as u64,
                                );
                                active_tab.alert = Some(format!(
                                    "GPU COMPUTE ACTIVO (256 MiB/buf, hasta {vram} VRAM, Ctrl+Shift+G)"
                                ));
                            }
                            Err(_) => {
                                active_tab.alert = Some(
                                    "ERROR: GPU Compute no disponible en esta pestana".to_owned(),
                                );
                            }
                        }
                    } else {
                        host.revoke_session_gpu_limits(active_tab.session);
                        active_tab.compute_gpu_enabled = false;
                        active_tab.alert = Some(
                            "GPU COMPUTE DESACTIVADO (cuota estandar, Ctrl+Shift+G)".to_owned(),
                        );
                    }
                    if security_popover_open {
                        window.set_security_popover(Some(build_security_popover_spec(
                            &host,
                            &tabs[active_idx],
                            &bg_scheduler,
                        )));
                    }
                }
                DisplayEvent::OpenNetworkMenu | DisplayEvent::SelectNetworkRow(_) => {
                    if security_popover_open
                        && gpu_menu.is_none()
                        && pending_confirm.is_none()
                        && loading_job.is_none()
                        && active_pick.is_none()
                    {
                        let sid = tabs[active_idx].session;
                        if let DisplayEvent::SelectNetworkRow(i) = ev {
                            if let Some(menu) = network_menu.as_mut()
                                && menu.valid(&host, sid)
                            {
                                menu.select(&host, i);
                            }
                        } else {
                            network_menu = network_menu::Menu::open(&host, sid);
                        }
                        last_gpu_frame = None;
                    }
                }
                DisplayEvent::OpenGpuMenu => {
                    if gpu_process
                        && network_menu.is_none()
                        && security_popover_open
                        && gpu_menu.is_none()
                        && pending_confirm.is_none()
                        && loading_job.is_none()
                        && active_pick.is_none()
                    {
                        gpu_menu = Some(gpu_menu::Menu::open(gpu_adapter));
                        last_gpu_frame = None;
                    }
                }
                DisplayEvent::SelectGpuRow(row) => {
                    if security_popover_open
                        && pending_confirm.is_none()
                        && loading_job.is_none()
                        && active_pick.is_none()
                        && let Some(menu) = gpu_menu.as_mut()
                    {
                        last_gpu_frame = None;
                        if let Some(choice) = menu.select(row) {
                            gpu_menu = None;
                            security_popover_open = false;
                            window.set_security_popover(None);
                            let confirm = PendingHostConfirm::ChangeGpu(choice);
                            window.set_confirm_modal(Some(build_confirm_modal_spec(
                                &confirm,
                                tabs[active_idx].origin.as_str(),
                            )));
                            pending_confirm = Some(confirm);
                        }
                    }
                }
                DisplayEvent::PurgeAotCache => {
                    if loading_job.is_none() && pending_confirm.is_none() {
                        let confirm = PendingHostConfirm::PurgeAotCache;
                        window.set_confirm_modal(Some(build_confirm_modal_spec(
                            &confirm,
                            tabs[active_idx].origin.as_str(),
                        )));
                        pending_confirm = Some(confirm);
                        window.set_mouse_captured(false);
                        let _ = host.enter_host_dialog();
                    }
                }
                DisplayEvent::PurgeOriginCache => {
                    let origin = tabs[active_idx].origin.clone();
                    match host.clear_blocks_disk_cache_origin(&origin) {
                        Ok(removed) => {
                            tabs[active_idx].alert = Some(format!(
                                "CACHÉ PURGADA ({}): {removed} bloques eliminados",
                                origin.as_str()
                            ));
                        }
                        Err(err) => {
                            tabs[active_idx].alert = Some(format!("ERROR PURGANDO CACHÉ: {err:?}"));
                        }
                    }
                    if security_popover_open {
                        window.set_security_popover(Some(build_security_popover_spec(
                            &host,
                            &tabs[active_idx],
                            &bg_scheduler,
                        )));
                    }
                }
                DisplayEvent::SwitchTabNext => {
                    if tabs.len() > 1 {
                        active_ime_composing = false;
                        reset_transient_ui(
                            &mut window,
                            &host,
                            &mut address_editing,
                            &mut security_popover_open,
                            &mut pending_confirm,
                            host_dialog,
                            active_pick.is_some(),
                        );
                        reclaim_paused_tab_slots(&host, &tabs[active_idx], &bg_scheduler);
                        active_idx = (active_idx + 1) % tabs.len();
                        let _ = host.activate_tab(tabs[active_idx].tab);
                    }
                }
                DisplayEvent::SwitchTabPrev => {
                    if tabs.len() > 1 {
                        active_ime_composing = false;
                        reset_transient_ui(
                            &mut window,
                            &host,
                            &mut address_editing,
                            &mut security_popover_open,
                            &mut pending_confirm,
                            host_dialog,
                            active_pick.is_some(),
                        );
                        reclaim_paused_tab_slots(&host, &tabs[active_idx], &bg_scheduler);
                        active_idx = (active_idx + tabs.len() - 1) % tabs.len();
                        let _ = host.activate_tab(tabs[active_idx].tab);
                    }
                }
                DisplayEvent::DismissAlert => {
                    tabs[active_idx].alert = None;
                }
                DisplayEvent::ErrorCardRetry => {
                    active_ime_composing = false;
                    let csize = window.content_size();
                    if is_web_url(&tabs[active_idx].url) {
                        let target = tabs[active_idx].url.clone();
                        let known = url_hashes.get(&target).copied();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target,
                            false,
                            known,
                        );
                    } else {
                        let path_str = tabs[active_idx].url.clone();
                        load_local_into_tab(&host, csize, &mut tabs[active_idx], &path_str);
                    }
                }
                DisplayEvent::ErrorCardAllowNetwork => {
                    let sid = tabs[active_idx].session;
                    while host.session_egress_mode(sid) != wasos_protocol::EgressMode::Standard {
                        host.cycle_session_egress_mode(sid);
                    }
                    tabs[active_idx].alert = None;
                    let csize = window.content_size();
                    if is_web_url(&tabs[active_idx].url) {
                        let target = tabs[active_idx].url.clone();
                        let known = url_hashes.get(&target).copied();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target,
                            false,
                            known,
                        );
                    }
                }
                DisplayEvent::FocusAddressBar => {
                    active_ime_composing = false;
                    if security_popover_open {
                        security_popover_open = false;
                        window.set_security_popover(None);
                    }
                    if pending_confirm.take().is_some() {
                        window.set_confirm_modal(None);
                    }
                    address_editing = true;
                    address_editor.set_text_and_select_all(tabs[active_idx].url.clone());
                    tabs[active_idx].alert = None;
                    window.set_address_editing(true);
                    let _ = host.enter_host_dialog();
                }
                DisplayEvent::AddressText(txt) => {
                    if address_editing {
                        address_editor.insert_text(&txt);
                    }
                }
                DisplayEvent::AddressBackspace => {
                    if address_editing {
                        address_editor.backspace();
                    }
                }
                DisplayEvent::AddressDelete => {
                    if address_editing {
                        address_editor.delete();
                    }
                }
                DisplayEvent::AddressCursorLeft => {
                    if address_editing {
                        address_editor.move_left(false);
                    }
                }
                DisplayEvent::AddressCursorRight => {
                    if address_editing {
                        address_editor.move_right(false);
                    }
                }
                DisplayEvent::AddressCursorLeftSelect => {
                    if address_editing {
                        address_editor.move_left(true);
                    }
                }
                DisplayEvent::AddressCursorRightSelect => {
                    if address_editing {
                        address_editor.move_right(true);
                    }
                }
                DisplayEvent::AddressHome => {
                    if address_editing {
                        address_editor.move_home(false);
                    }
                }
                DisplayEvent::AddressEnd => {
                    if address_editing {
                        address_editor.move_end(false);
                    }
                }
                DisplayEvent::AddressHomeSelect => {
                    if address_editing {
                        address_editor.move_home(true);
                    }
                }
                DisplayEvent::AddressEndSelect => {
                    if address_editing {
                        address_editor.move_end(true);
                    }
                }
                DisplayEvent::AddressWordLeft { select } => {
                    if address_editing {
                        address_editor.move_word_left(select);
                    }
                }
                DisplayEvent::AddressWordRight { select } => {
                    if address_editing {
                        address_editor.move_word_right(select);
                    }
                }
                DisplayEvent::AddressSelectAll => {
                    if address_editing {
                        address_editor.select_all();
                    }
                }
                DisplayEvent::AddressMouseDown { x, clicks } => {
                    if address_editing {
                        let (win_w, _) = window.window_size();
                        let origin_x =
                            wasos_display::address_text_origin_x(win_w, cfg.chrome_height);
                        let url_font = if cfg.chrome_height >= 64 { 13.5 } else { 12.0 };
                        address_editor.mouse_down(x as f32 - origin_x, clicks, url_font);
                    }
                }
                DisplayEvent::AddressMouseDrag { x } => {
                    if address_editing {
                        let (win_w, _) = window.window_size();
                        let origin_x =
                            wasos_display::address_text_origin_x(win_w, cfg.chrome_height);
                        let url_font = if cfg.chrome_height >= 64 { 13.5 } else { 12.0 };
                        address_editor.mouse_drag(x as f32 - origin_x, url_font);
                    }
                }
                DisplayEvent::AddressMouseUp => {
                    if address_editing {
                        address_editor.mouse_up();
                    }
                }
                DisplayEvent::AddressCopy => {
                    if address_editing && let Some(text) = address_editor.copy_text() {
                        let _ = window.set_clipboard_text(text);
                    }
                }
                DisplayEvent::AddressCut => {
                    if address_editing && let Some(text) = address_editor.cut_text() {
                        let _ = window.set_clipboard_text(&text);
                    }
                }
                DisplayEvent::AddressPaste => {
                    if address_editing && let Some(clip) = window.clipboard_text() {
                        address_editor.insert_text(&clip);
                    }
                }
                DisplayEvent::AddressCancel => {
                    if address_editing {
                        address_editing = false;
                        window.set_address_editing(false);
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                    }
                }
                DisplayEvent::AddressSubmit => {
                    if address_editing {
                        address_editing = false;
                        window.set_address_editing(false);
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                        let submitted = address_editor.text.trim().to_owned();
                        if !submitted.is_empty() {
                            let csize = window.content_size();
                            let prev_origin = tabs[active_idx].origin.clone();
                            if is_web_url(&submitted) {
                                let known = url_hashes.get(&submitted).copied();
                                navigation.start(&host, &mut tabs[active_idx], submitted, known);
                            } else {
                                load_local_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &submitted,
                                );
                            }
                            if tabs[active_idx].origin != prev_origin {
                                bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                            }
                        }
                    }
                }
                DisplayEvent::NavBack => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let sid = tabs[active_idx].session;
                    if let Ok(Some(entry)) = host.nav_back(sid) {
                        let target = format_entry_url(&entry.origin, &entry.route);
                        let known = url_hashes.get(&target).copied();
                        let csize = window.content_size();
                        let prev_origin = tabs[active_idx].origin.clone();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target,
                            false,
                            known,
                        );
                        if tabs[active_idx].origin != prev_origin {
                            bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                        }
                    }
                }
                DisplayEvent::NavForward => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let sid = tabs[active_idx].session;
                    if let Ok(Some(entry)) = host.nav_forward(sid) {
                        let target = format_entry_url(&entry.origin, &entry.route);
                        let known = url_hashes.get(&target).copied();
                        let csize = window.content_size();
                        let prev_origin = tabs[active_idx].origin.clone();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target,
                            false,
                            known,
                        );
                        if tabs[active_idx].origin != prev_origin {
                            bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                        }
                    }
                }
                DisplayEvent::NavReload => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let csize = window.content_size();
                    if is_web_url(&tabs[active_idx].url) {
                        let sid = tabs[active_idx].session;
                        match host.nav_reload(sid) {
                            Ok(entry) => {
                                let target = format_entry_url(&entry.origin, &entry.route);
                                load_url_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &mut url_hashes,
                                    &target,
                                    false,
                                    None,
                                );
                            }
                            Err(err) => {
                                tabs[active_idx].alert =
                                    Some(format!("RECARGA BLOQUEADA: {err:?}"));
                            }
                        }
                    } else {
                        let path_str = tabs[active_idx].url.clone();
                        load_local_into_tab(&host, csize, &mut tabs[active_idx], &path_str);
                    }
                }
                DisplayEvent::HostConfirm => {
                    if let Some(confirm) = pending_confirm.take() {
                        window.set_confirm_modal(None);
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                        match confirm {
                            PendingHostConfirm::ExternalNav(target_url) => {
                                let known = url_hashes.get(&target_url).copied();
                                navigation.start(&host, &mut tabs[active_idx], target_url, known);
                            }
                            PendingHostConfirm::LocalPort(port) => {
                                match host.allow_local_port(tabs[active_idx].session, port) {
                                    Ok(()) => {
                                        tabs[active_idx].alert = Some(format!(
                                            "SERVICIO LOCAL AUTORIZADO (MODO LOCAL): 127.0.0.1:{port} · Pulsa [Ctrl+B] para dejarlo en segundo plano"
                                        ));
                                    }
                                    Err(err) => {
                                        tabs[active_idx].alert = Some(format!(
                                            "SERVICIO LOCAL BLOQUEADO (127.0.0.1:{port}): {err:?}"
                                        ));
                                    }
                                }
                            }
                            PendingHostConfirm::ChangeGpu(choice) => {
                                *restart = Some(choice.selector);
                                break 'desktop;
                            }
                            PendingHostConfirm::PurgeAotCache => match host.clear_aot_cache() {
                                Ok(true) => {
                                    tabs[active_idx].alert = Some(
                                        "CACHE AOT PURGADA: artefactos .cwasm eliminados"
                                            .to_owned(),
                                    );
                                }
                                Ok(false) => {
                                    tabs[active_idx].alert =
                                        Some("CACHE AOT: desactivada o sin artefactos".to_owned());
                                }
                                Err(_) => {
                                    tabs[active_idx].alert =
                                        Some("ERROR: no se pudo purgar la cache AOT".to_owned());
                                }
                            },
                            PendingHostConfirm::HeavyProfile {
                                target,
                                is_url,
                                open_new_tab,
                                ..
                            } => {
                                let csize = window.content_size();
                                if open_new_tab {
                                    loading_job = start_heavy_loading_job(
                                        &host,
                                        &target,
                                        cfg,
                                        csize,
                                        &mut tabs,
                                        &mut active_idx,
                                        &mut mem_budget,
                                        &bg_scheduler,
                                    );
                                } else {
                                    let _ = try_confirm_heavy_profile_with_budget(
                                        &host,
                                        &mut tabs,
                                        active_idx,
                                        &mut mem_budget,
                                        &bg_scheduler,
                                        |tab| {
                                            if is_url {
                                                let known = url_hashes.get(&target).copied();
                                                load_url_into_tab(
                                                    &host,
                                                    csize,
                                                    tab,
                                                    &mut url_hashes,
                                                    &target,
                                                    false,
                                                    known,
                                                );
                                            } else {
                                                load_local_into_tab(&host, csize, tab, &target);
                                            }
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
                DisplayEvent::HostDeny => {
                    if let Some(job) = loading_job.take() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        window.set_loading_modal(None);
                        if !host_dialog && active_pick.is_none() && pending_confirm.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                        tabs[active_idx].alert =
                            Some("CANCELADO: compilacion del modulo cancelada".to_owned());
                        continue;
                    }
                    if let Some(confirm) = pending_confirm.take() {
                        window.set_confirm_modal(None);
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                        tabs[active_idx].alert = Some(match confirm {
                            PendingHostConfirm::ExternalNav(_) => {
                                "CANCELADO: enlace externo rechazado por usuario".to_owned()
                            }
                            PendingHostConfirm::LocalPort(port) => format!(
                                "CANCELADO: servicio local 127.0.0.1:{port} rechazado por usuario"
                            ),
                            PendingHostConfirm::ChangeGpu(_) => "Se conserva la GPU actual".into(),
                            PendingHostConfirm::PurgeAotCache => {
                                "CANCELADO: cache AOT conservada".to_owned()
                            }
                            PendingHostConfirm::HeavyProfile { .. } => {
                                "CANCELADO: se mantiene cuota estandar (64 MiB RAM / 8 MiB .wasm)"
                                    .to_owned()
                            }
                        });
                    }
                }
                DisplayEvent::ImePreedit { text, cursor_bytes } => {
                    if address_editing
                        || host_dialog
                        || pending_confirm.is_some()
                        || tabs[active_idx].instance.is_none()
                    {
                        continue;
                    }
                    if let Ok(ev) = wasos_protocol::InputEvent::ime_preedit(&text, cursor_bytes) {
                        active_ime_composing = true;
                        let _ = host.dispatch_input(ev);
                    }
                }
                DisplayEvent::ImeCommit(text) => {
                    if address_editing
                        || host_dialog
                        || pending_confirm.is_some()
                        || tabs[active_idx].instance.is_none()
                    {
                        active_ime_composing = false;
                        continue;
                    }
                    if let Ok(ev) = wasos_protocol::InputEvent::ime_commit(&text) {
                        active_ime_composing = false;
                        let _ = host.dispatch_input(ev);
                    }
                }
                DisplayEvent::ImeCancel => {
                    if active_ime_composing {
                        active_ime_composing = false;
                        if !address_editing
                            && !host_dialog
                            && pending_confirm.is_none()
                            && tabs[active_idx].instance.is_some()
                        {
                            let _ = host.dispatch_input(wasos_protocol::InputEvent::ime_cancel());
                        }
                    }
                }
                DisplayEvent::GamepadConnected(slot) => {
                    // OS05: El mando no concede activación de usuario, navegación ni portapapeles.
                    tabs[active_idx].alert = Some(format!("MANDO CONECTADO (PAD {})", slot + 1));
                    continue;
                }
                DisplayEvent::GamepadDisconnected(slot) => {
                    tabs[active_idx].alert = Some(format!("MANDO DESCONECTADO (PAD {})", slot + 1));
                    continue;
                }
                DisplayEvent::FileDropped(raw_path) => {
                    if pending_confirm.is_some() || host_dialog {
                        continue;
                    }
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut security_popover_open,
                        &mut pending_confirm,
                        host_dialog,
                        active_pick.is_some(),
                    );
                    let csize = window.content_size();
                    match open_dropped_wasm_tab(
                        &host,
                        cfg,
                        csize,
                        &mut tabs,
                        &mut active_idx,
                        &raw_path,
                    ) {
                        Ok(DroppedWasmOutcome::Opened(idx)) => {
                            let ram = tab_budget_ram_bytes(&host, &tabs[idx]);
                            mem_budget.record(tabs[idx].tab, ram, 0);
                        }
                        Ok(DroppedWasmOutcome::NeedsHeavyProfile { path, reason }) => {
                            pending_confirm = Some(PendingHostConfirm::HeavyProfile {
                                target: path,
                                is_url: false,
                                open_new_tab: true,
                                reason,
                            });
                            window.set_mouse_captured(false);
                            let _ = host.enter_host_dialog();
                        }
                        Err(msg) => {
                            tabs[active_idx].alert = Some(msg);
                        }
                    }
                    continue;
                }
                DisplayEvent::Input(input_ev) => {
                    if let wasos_protocol::InputEvent::Key {
                        action: wasos_protocol::KeyAction::Down,
                        code: 0x4000_0044, // SDLK_F11
                        ..
                    } = input_ev
                    {
                        let fs = window.toggle_fullscreen();
                        tabs[active_idx].alert = Some(if fs {
                            "PANTALLA COMPLETA (F11 para salir)".to_owned()
                        } else {
                            "VENTANA NORMAL".to_owned()
                        });
                        continue;
                    }
                    if matches!(
                        input_ev,
                        wasos_protocol::InputEvent::Key {
                            action: wasos_protocol::KeyAction::Down,
                            code: 109, // 'm'
                            ..
                        }
                    ) && (host_dialog
                        || host.media_has_active_gpu_playback(tabs[active_idx].session))
                    {
                        let muted = host.toggle_audio_session_muted(tabs[active_idx].session);
                        tabs[active_idx].alert = Some(if muted {
                            "AUDIO MUTEADO (M para activar)".to_owned()
                        } else {
                            "AUDIO ACTIVO".to_owned()
                        });
                        continue;
                    }
                    if host_dialog
                        && let wasos_protocol::InputEvent::Text(ref t) = input_ev
                        && t.eq_ignore_ascii_case("m")
                    {
                        let muted = host.toggle_audio_session_muted(tabs[active_idx].session);
                        tabs[active_idx].alert = Some(if muted {
                            "AUDIO MUTEADO (F2 -> M para activar)".to_owned()
                        } else {
                            "AUDIO ACTIVO".to_owned()
                        });
                        continue;
                    }
                    if tabs[active_idx].instance.is_none() {
                        continue;
                    }
                    tabs[active_idx].alert = None;
                    let _ = host.dispatch_input(input_ev);
                }
            }
        }

        if !close_batch.is_empty() {
            reset_transient_ui(
                &mut window,
                &host,
                &mut address_editing,
                &mut security_popover_open,
                &mut pending_confirm,
                host_dialog,
                active_pick.is_some(),
            );
            let mut open_ids: Vec<_> = tabs.iter().map(|t| t.tab).collect();
            let closed_ids = close_batch.apply(&mut open_ids, &mut active_idx);
            for closed_id in closed_ids {
                if let Some(pos) = tabs.iter().position(|t| t.tab == closed_id) {
                    let removed = tabs.remove(pos);
                    bg_scheduler.forget_tab(removed.tab);
                    let _ = host.close_tab(removed.tab);
                }
            }
            poll_active_native_pick(
                &host,
                &mut tabs,
                &mut active_pick,
                host_dialog,
                address_editing,
                &pending_confirm,
            );
            if tabs.is_empty() {
                let blank_origin = VerifiedOrigin::local("blank.wasm").unwrap();
                match open_desktop_tab(&host, cfg, blank_origin, "Nueva".to_owned(), String::new())
                {
                    Ok(fresh) => {
                        tabs.push(fresh);
                        active_idx = 0;
                    }
                    Err(msg) => {
                        eprintln!("{msg}");
                        break 'desktop;
                    }
                }
            }
            let _ = host.activate_tab(tabs[active_idx].tab);
        }

        let now = window.ticks_ms();
        let dt = (now.saturating_sub(last_ms) as u32).clamp(1, 50);
        last_ms = now;

        // Pestañas en segundo plano: política del host (Pause por defecto).
        // Solo avanzan las pestañas fijadas explícitamente ([Ctrl+B] / FONDO) o si el host
        // habilita Throttle, siempre sin entrada, portapapeles ni navegación.
        let mut bg_stepped = false;
        let bg_start = std::time::Instant::now();
        let count = tabs.len();
        let start = bg_cursor;
        let mut deferred = false;
        for offset in 0..count {
            let i = (start + offset) % count;
            let bg_tab = &mut tabs[i];
            if i == active_idx || bg_tab.gpu_halted {
                continue;
            }
            let Some(instance) = bg_tab.instance else {
                continue;
            };
            if bg_scheduler.should_step(bg_tab.tab, false, now) {
                if defer_background(bg_stepped, bg_start.elapsed()) {
                    if !deferred {
                        bg_cursor = i;
                        deferred = true;
                    }
                    host.advance_pinned_media(bg_tab.session, instance, dt);
                    continue;
                }
                let mut ignored_confirm = None;
                match step_active_tab_frame(&host, bg_tab, dt, now, &mut ignored_confirm) {
                    TabFrameOutcome::Stepped { report, .. } => {
                        bg_stepped = true;
                        if report.gpu_submitted {
                            bg_tab.has_gpu_scene = true;
                            bg_tab.gpu_scene_dirty = true;
                            host.complete_gpu_session_inflight(bg_tab.session);
                        }
                    }
                    TabFrameOutcome::TabFailed { .. } => {
                        bg_scheduler.set_pinned(bg_tab.tab, false);
                    }
                    TabFrameOutcome::Idle | TabFrameOutcome::GlobalUnavailable(_) => {}
                }
            }
        }

        // Completar compilación AOT asíncrona en segundo plano sin congelar la UI.
        if let Some(job) = loading_job.as_ref()
            && let Ok(res) = job.rx.try_recv()
        {
            let job = loading_job.take().unwrap();
            window.set_loading_modal(None);
            if !host_dialog && active_pick.is_none() && pending_confirm.is_none() {
                let _ = host.leave_host_dialog();
            }
            match res {
                Ok(cwasm) => {
                    let heavy_limits = wasos_protocol::AbiLimits::heavy_app_profile();
                    let cached = if !cwasm.is_empty() {
                        host.store_aot_artifact(&job.wasm_bytes, Some(heavy_limits), &cwasm)
                            .is_ok()
                    } else {
                        false
                    };
                    if !cached {
                        tabs[active_idx].alert = Some(format!(
                            "ERROR CACHE AOT: {} no cupo en cache ({:.2} MiB / {} MiB)",
                            job.file_name,
                            cwasm.len() as f64 / (1024.0 * 1024.0),
                            wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES / (1024 * 1024)
                        ));
                    } else {
                        eprintln!(
                            "wasos-aot: {} compilado y cacheado ({:.2} MiB) en {:.1} s",
                            job.file_name,
                            cwasm.len() as f64 / (1024.0 * 1024.0),
                            job.started_at.elapsed().as_secs_f32()
                        );
                        let csize = window.content_size();
                        if let Err(msg) = open_dropped_wasm_heavy_tab(
                            &host,
                            cfg,
                            csize,
                            &mut tabs,
                            &mut active_idx,
                            &mut mem_budget,
                            &bg_scheduler,
                            &job.target_path,
                        ) {
                            tabs[active_idx].alert = Some(msg);
                        }
                    }
                }
                Err(err) => {
                    let heavy_limits = wasos_protocol::AbiLimits::heavy_app_profile();
                    tabs[active_idx].alert = Some(format!(
                        "ERROR COMPILANDO {}: {}",
                        job.file_name,
                        err.diagnostic_es(&heavy_limits)
                    ));
                }
            }
        }

        let previous_origin = tabs[active_idx].origin.clone();
        if navigation.poll(
            &host,
            &mut tabs[active_idx],
            window.content_size(),
            &mut url_hashes,
        ) {
            if tabs[active_idx].origin != previous_origin {
                bg_scheduler.set_pinned(tabs[active_idx].tab, false);
            }
            continue;
        }

        let active_loading_spec = loading_job
            .as_ref()
            .map(|job| {
                let elapsed_ms = job.started_at.elapsed().as_millis() as u64 / 100 * 100;
                let mib = job.size_bytes as f64 / (1024.0 * 1024.0);
                wasos_display::LoadingModalSpec {
                    badge: "CARGANDO".to_owned(),
                    title: "Compilando modulo pesado...".to_owned(),
                    subtitle: format!("{} ({mib:.2} MiB)", job.file_name),
                    status: "Compilando".to_owned(),
                    elapsed_ms,
                    progress: None,
                }
            })
            .or_else(|| {
                navigation.loading_info().map(|(label, elapsed_ms)| {
                    wasos_display::LoadingModalSpec {
                        badge: "ABRIENDO".to_owned(),
                        title: label.clone(),
                        subtitle: label,
                        status: "Abriendo".to_owned(),
                        elapsed_ms,
                        progress: None,
                    }
                })
            });
        if active_loading_spec.is_some() && security_popover_open {
            security_popover_open = false;
            gpu_menu = None;
            window.set_security_popover(None);
            if !host_dialog
                && active_pick.is_none()
                && pending_confirm.is_none()
                && loading_job.is_none()
            {
                let _ = host.leave_host_dialog();
            }
        }
        window.set_loading_modal(active_loading_spec.clone());

        let mut input_us = 0;
        let mut guest_us = 0;
        let mut submitted = false;
        let mut presented_2d = false;
        let mut active_stepped = false;
        // Decisión nueva en cada vuelta, sin heredarla tras cambiar instancia o pestaña.
        let mut on_demand = tabs[active_idx].instance.is_none() || tabs[active_idx].gpu_halted;
        let active_tab_id = tabs[active_idx].tab;
        if tabs[active_idx].gpu_halted {
            tabs[active_idx].pending_resize = None;
        } else if !navigation.active() && bg_scheduler.should_step(active_tab_id, true, now) {
            let input_start = measure.then(std::time::Instant::now);
            host.set_gamepad_states(window.gamepad_states());
            if window.take_clipboard_update() {
                // No reutilizar texto anterior si el contenido nuevo es inválido.
                if !window
                    .clipboard_text()
                    .is_some_and(|text| host.host_set_clipboard(&text).is_ok())
                {
                    let _ = host.host_clear_clipboard();
                }
            }
            if let Some(t) = input_start {
                input_us = t.elapsed().as_micros() as u64;
            }
            let before = measure.then(std::time::Instant::now);
            let outcome =
                step_active_tab_frame(&host, &mut tabs[active_idx], dt, now, &mut pending_confirm);
            guest_us = before.map_or(0, |t| t.elapsed().as_micros() as u64);
            match outcome {
                TabFrameOutcome::Idle => {}
                TabFrameOutcome::Stepped { report } => {
                    active_stepped = true;
                    tabs[active_idx].ram_used_bytes = report.memory_bytes;
                    if let Some(dirty_text) = host.take_clipboard_dirty() {
                        let _ = window.set_clipboard_text(&dirty_text);
                    }
                    if let Some(capture) = report.pointer_capture {
                        if !capture
                            || (!host_dialog && !address_editing && pending_confirm.is_none())
                        {
                            window.set_mouse_captured(capture);
                        }
                    }
                    submitted = report.gpu_submitted;
                    if submitted {
                        tabs[active_idx].has_gpu_scene = true;
                    }
                    presented_2d = report.presented.is_some();
                    on_demand = report.on_demand && !submitted;
                    if pending_confirm.is_none()
                        && let Some(req) = report.nav_request
                    {
                        match host.evaluate_nav_request_for_session(
                            tabs[active_idx].session,
                            &tabs[active_idx].origin,
                            &req,
                        ) {
                            Ok(NavDecision::LoadSameOrigin { target_url, .. }) => {
                                let known = url_hashes.get(&target_url).copied();
                                window.set_mouse_captured(false);
                                navigation.start(&host, &mut tabs[active_idx], target_url, known);
                            }
                            Ok(NavDecision::RequireHostConfirmation { target_url, .. }) => {
                                let confirm = PendingHostConfirm::ExternalNav(target_url);
                                let spec =
                                    build_confirm_modal_spec(&confirm, &tabs[active_idx].url);
                                pending_confirm = Some(confirm);
                                window.set_confirm_modal(Some(spec));
                                let _ = host.enter_host_dialog();
                            }
                            Err(err) => {
                                tabs[active_idx].alert = Some(format!("BLOQUEADO: {err:?}"));
                            }
                        }
                    }
                    if pending_confirm.is_none()
                        && let Some(port) =
                            host.take_pending_local_port_request(tabs[active_idx].session)
                    {
                        let confirm = PendingHostConfirm::LocalPort(port);
                        let spec = build_confirm_modal_spec(&confirm, &tabs[active_idx].url);
                        pending_confirm = Some(confirm);
                        window.set_confirm_modal(Some(spec));
                        let _ = host.enter_host_dialog();
                    }
                }
                TabFrameOutcome::TabFailed { cleared_confirm } => {
                    on_demand = true;
                    if cleared_confirm {
                        pending_confirm = None;
                        window.set_confirm_modal(None);
                        if !host_dialog && !address_editing && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                    }
                }
                TabFrameOutcome::GlobalUnavailable(err) => {
                    eprintln!("error global de ABI ejecutando frame: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            }
        } else {
            tabs[active_idx].pending_resize = None;
        }
        if active_stepped || bg_stepped {
            let audio_frames = ((48_000u64 * dt as u64) / 1_000).clamp(1, 4_800) as usize;
            let _ = host.audio_drain_all(audio_frames);
        }

        poll_active_native_pick(
            &host,
            &mut tabs,
            &mut active_pick,
            host_dialog,
            address_editing,
            &pending_confirm,
        );
        if active_pick.is_none()
            && let Some(inst) = tabs[active_idx].instance
            && let Some(request) = host.pending_pick_request(tabs[active_idx].session, inst)
            && last_opened_pick_id != Some(request.request_id)
        {
            let dialog = match (request.kind, request.rights) {
                (wasos_protocol::FilePickKind::Dir, _) => window.show_open_folder_dialog(),
                (wasos_protocol::FilePickKind::File, wasos_protocol::FileRights::Read) => {
                    window.show_open_file_dialog()
                }
                (
                    wasos_protocol::FilePickKind::File,
                    wasos_protocol::FileRights::Write | wasos_protocol::FileRights::Export,
                ) => window.show_save_file_dialog(),
            };
            let _ = host.enter_host_dialog();
            eprintln!(
                "wasos-picker: solicitud #{} abierta ({:?})",
                request.request_id.0, request.rights
            );
            last_opened_pick_id = Some(request.request_id);
            active_pick = Some(ActiveNativePick { request, dialog });
        }

        if tabs[active_idx].alert.is_none() && host.network_notice(tabs[active_idx].session) {
            tabs[active_idx].alert = Some("Consumo de red de esta pestaña alcanzó 1 GiB".into());
        }
        let active = &tabs[active_idx];
        chrome_tabs.truncate(tabs.len());
        let mut tab_meta = Vec::with_capacity(tabs.len());
        for (idx, item) in tabs.iter().enumerate() {
            let muted = host.is_audio_session_muted(item.session) || host.is_audio_global_muted();
            let egress = host.session_egress_mode(item.session);
            let local_port_active = !host.active_local_ports(item.session).is_empty();
            tab_meta.push(wasos_display::TabMeta {
                egress_mode: egress,
                background_pinned: bg_scheduler.is_pinned(item.tab),
                suspended: item.suspended,
                muted,
                local_port_active,
            });
            if let Some(slot) = chrome_tabs.get_mut(idx) {
                if slot.label != item.label {
                    slot.label.clear();
                    slot.label.push_str(&item.label);
                }
                slot.active = idx == active_idx;
            } else {
                chrome_tabs.push(ChromeTabBarItem {
                    label: item.label.clone(),
                    active: idx == active_idx,
                });
            }
        }
        let pad_count = window.connected_gamepads();
        let badge = if pad_count > 0 {
            if active.badge.is_empty() {
                "PAD".to_owned()
            } else {
                format!("{} · PAD", active.badge)
            }
        } else {
            active.badge.clone()
        };
        let now_ms = window.ticks_ms();
        // Auto-descarte de toasts informativos; errores y bloqueos persisten.
        if let Some(alert_text) = tabs[active_idx].alert.clone() {
            if last_alert_for_toast.as_deref() != Some(alert_text.as_str()) {
                let (spec, act) = classify_alert_toast(&alert_text);
                toast_expire_at_ms = (!spec.persistent).then_some(now_ms + 4500);
                last_toast_action = act;
                last_alert_for_toast = Some(alert_text);
            } else if let Some(exp) = toast_expire_at_ms
                && now_ms >= exp
            {
                tabs[active_idx].alert = None;
                toast_expire_at_ms = None;
                last_alert_for_toast = None;
                last_toast_action = None;
            }
        } else {
            toast_expire_at_ms = None;
            last_alert_for_toast = None;
            last_toast_action = None;
        }
        let active = &tabs[active_idx];
        let toast_spec =
            if pending_confirm.is_none() && loading_job.is_none() && !security_popover_open {
                active.alert.as_deref().map(|a| classify_alert_toast(a).0)
            } else {
                None
            };
        window.set_toast(toast_spec.clone());
        if !security_popover_open {
            gpu_menu = None;
        }
        if gpu_menu.as_mut().is_some_and(gpu_menu::Menu::poll) {
            last_gpu_frame = None;
        }
        if !security_popover_open
            || network_menu
                .as_ref()
                .is_some_and(|m| !m.valid(&host, active.session))
        {
            network_menu = None;
        }
        let popover_spec = security_popover_open.then(|| {
            let mut spec = build_security_popover_spec(&host, active, &bg_scheduler);
            spec.network_rows = network_menu.as_ref().map(network_menu::Menu::rows);
            spec.gpu_rows = gpu_menu.as_ref().map(gpu_menu::Menu::rows);
            spec
        });
        window.set_security_popover(popover_spec.clone());

        let is_error_card =
            active.instance.is_none() && (active.badge == "ERROR" || active.gpu_halted);
        let show_allow_net = is_error_card && is_network_block_alert(active.alert.as_deref());
        window.set_has_alert(active.alert.is_some());
        window.set_error_card_mode(is_error_card, show_allow_net);

        let modal_spec = pending_confirm
            .as_ref()
            .map(|c| build_confirm_modal_spec(c, &active.url));
        if modal_spec.is_some() {
            window.set_confirm_modal(modal_spec.clone());
        }

        let badge_is_hit = active.badge.contains("HIT");
        if badge_is_hit && !last_badge_was_hit {
            aot_flash_until_ms = Some(now_ms + 320);
        }
        last_badge_was_hit = badge_is_hit;
        let aot_flash = aot_flash_until_ms.map_or(0.0, |until| {
            if now_ms >= until {
                aot_flash_until_ms = None;
                0.0
            } else {
                ((until - now_ms) as f32 / 320.0).clamp(0.0, 1.0)
            }
        });

        let (win_w_logical, _) = window.window_size();
        let (_, _, addr_w_logical, _) =
            wasos_display::chrome_addr_rect(win_w_logical, cfg.chrome_height);
        let url_font = if cfg.chrome_height >= 64 { 13.5 } else { 12.0 };
        if address_editing {
            address_editor
                .ensure_cursor_visible((addr_w_logical as f32 - 26.0).max(20.0), url_font);
        }
        let caret_alpha = if address_editing {
            let phase = (now_ms % 1000) as f32 / 1000.0;
            if phase < 0.55 { 1.0 } else { 0.25 }
        } else {
            1.0
        };
        let chrome_ui = wasos_display::ChromeUiState {
            address_selection: address_editing
                .then(|| address_editor.selected_range())
                .flatten(),
            address_scroll_x: if address_editing {
                address_editor.scroll_x
            } else {
                0.0
            },
            caret_alpha,
            hover: None,
            pressed: None,
            can_go_back: host.nav_can_go_back(active.session),
            can_go_forward: host.nav_can_go_forward(active.session),
            loading_progress: navigation.progress().or_else(|| {
                loading_job.as_ref().map(|j| {
                    let cycle = ((j.started_at.elapsed().as_millis() % 1800) as f32) / 1800.0;
                    0.15 + 0.70 * (0.5 - 0.5 * (cycle * 2.0 * std::f32::consts::PI).cos())
                })
            }),
            aot_flash: if navigation.active() { 0.0 } else { aot_flash },
            ui_scale: window.ui_scale(),
            tab_meta,
            popover_open: security_popover_open,
        };
        window.set_chrome_ui_state(chrome_ui);
        let active_chrome_ui = window.current_chrome_ui_state();
        let modal_ui = window.current_modal_ui_state(now_ms);
        let hover_err = window.hover_error_card();
        let hover_toast = window.hover_toast();
        let hover_popover = window.hover_popover();

        let mut bar = ChromeBarState {
            address_text: if address_editing {
                address_editor.text.clone()
            } else {
                active.url.clone()
            },
            address_editing,
            address_cursor: if address_editing {
                address_editor.cursor
            } else {
                0
            },
            host_dialog,
            egress_mode: host.session_egress_mode(active.session),
            background_pinned: bg_scheduler.is_pinned(active.tab),
            badge,
            alert: active.alert.clone(),
            confirm_prompt: pending_confirm.as_ref().map(|c| match c {
                PendingHostConfirm::ExternalNav(u) => {
                    format!("CONFIRMAR EXTERNO: {u}  [Enter] Abrir [Esc] No")
                }
                PendingHostConfirm::LocalPort(port) => {
                    format!(
                        "CONFIRMAR SERVICIO LOCAL 127.0.0.1:{port} (pasara a MODO LOCAL)? [Enter] Si / [Esc] No"
                    )
                }
                PendingHostConfirm::ChangeGpu(_) => "Reiniciar WasOS y cerrar todas las pestañas para cambiar la GPU".into(),
                PendingHostConfirm::PurgeAotCache => {
                    "PURGAR CACHE AOT EN DISCO? [Enter] Si / [Esc] No".to_owned()
                }
                PendingHostConfirm::HeavyProfile { reason, .. } => {
                    format!(
                        "PERFIL PESADO (256 MiB RAM / 32 MiB .wasm): {reason} [Enter] Si / [Esc] No"
                    )
                }
            }),
        };

        let (w, h) = window.pixel_size();
        let (_, logical_h) = window.window_size();
        let chrome_h = ((cfg.chrome_height as u64 * h as u64) / logical_h.max(1) as u64) as u32;
        if w == 0 || chrome_h == 0 || h <= chrome_h {
            window.delay_ms(16);
            continue;
        }
        let media_gpu = host.media_has_active_gpu_playback(active.session);
        let gpu_dirty = active.gpu_scene_dirty;
        let preserve_gpu_scene = active.has_gpu_scene && !active.gpu_halted;
        let animating = window.is_animating(now_ms)
            || aot_flash > 0.01
            || loading_job.is_some()
            || navigation.active();
        let gpu_frame_key = (
            active.session,
            active.instance,
            w,
            h,
            tabs.len(),
            active_idx,
            address_editing,
            host_dialog,
            security_popover_open,
            (
                bar.egress_mode,
                bar.background_pinned,
                pending_confirm.is_some() || loading_job.is_some() || navigation.active(),
                active_chrome_ui.can_go_back,
                active_chrome_ui.can_go_forward,
            ),
            (
                bar.address_text.clone(),
                bar.badge.clone(),
                bar.alert.clone(),
            ),
            (
                active_chrome_ui.address_selection,
                active_chrome_ui.hover,
                active_chrome_ui.pressed,
                modal_ui.hover,
                modal_ui.pressed,
                hover_err,
                hover_toast,
                hover_popover,
                active_loading_spec.clone(),
                animating,
            ),
        );
        let chrome_changed = last_gpu_frame.as_ref() != Some(&gpu_frame_key);
        let media_frames = if media_gpu {
            host.media_active_presented_frames(active.session)
        } else {
            0
        };
        let media_advanced = media_gpu && last_media_frames != Some((active.session, media_frames));
        let need_gpu_render =
            submitted || presented_2d || gpu_dirty || chrome_changed || media_advanced;
        let chrome = (gpu_local && need_gpu_render).then(|| {
            wasos_display::render_chrome_rgba_with_ui(
                w,
                chrome_h,
                &chrome_tabs,
                &bar,
                &active_chrome_ui,
            )
        });
        let modal_rgba = if gpu_local && need_gpu_render {
            if let Some(spec) = modal_spec.as_ref() {
                Some(wasos_display::render_confirm_modal_rgba_focused(
                    w,
                    h - chrome_h,
                    spec,
                    &modal_ui,
                    window.focused_modal(),
                ))
            } else if let Some(ref spec) = active_loading_spec {
                Some(wasos_display::render_loading_modal_rgba(
                    w,
                    h - chrome_h,
                    spec,
                    modal_ui.hover == Some(wasos_display::ModalHit::Deny),
                    modal_ui.pressed == Some(wasos_display::ModalHit::Deny),
                ))
            } else if let Some(ref pspec) = popover_spec
                && let Some(playout) = wasos_display::security_popover_layout(w, h, chrome_h)
            {
                let mut layer = vec![0u8; (w as usize) * ((h - chrome_h) as usize) * 4];
                let pw = playout.rect.w.round().max(1.0) as u32;
                let ph = playout.rect.h.round().max(1.0) as u32;
                let prgba = wasos_display::render_security_popover_rgba_default(
                    &playout,
                    pspec,
                    hover_popover,
                );
                compose_sub_rect_over(
                    &mut layer,
                    w,
                    h - chrome_h,
                    &prgba,
                    pw,
                    ph,
                    playout.rect.x.round() as i32,
                    (playout.rect.y - chrome_h as f32).round() as i32,
                );
                Some(layer)
            } else if let Some(ref tspec) = toast_spec
                && let Some(tlayout) =
                    wasos_display::toast_layout(w, h, chrome_h, tspec.action_label.is_some())
            {
                let mut layer = vec![0u8; (w as usize) * ((h - chrome_h) as usize) * 4];
                let tw = tlayout.rect.w.round().max(1.0) as u32;
                let th = tlayout.rect.h.round().max(1.0) as u32;
                let trgba = wasos_display::render_toast_rgba_default(tw, th, tspec, hover_toast);
                compose_sub_rect_over(
                    &mut layer,
                    w,
                    h - chrome_h,
                    &trgba,
                    tw,
                    th,
                    tlayout.rect.x.round() as i32,
                    (tlayout.rect.y - chrome_h as f32).round() as i32,
                );
                Some(layer)
            } else {
                None
            }
        } else {
            None
        };
        let render_start = measure.then(std::time::Instant::now);
        let mut composited_process = false;
        let mut rendered = !gpu_local;
        let mut gpu_fallback_alert: Option<String> = None;
        let mut gpu_frame_failed = false;
        if gpu_process
            && !active.gpu_halted
            && (submitted || media_gpu || gpu_dirty || preserve_gpu_scene)
            && need_gpu_render
        {
            let (win_w, win_h) = window.window_size();
            let logical_chrome_h = cfg.chrome_height;
            if win_w > 0 && win_h > logical_chrome_h {
                let scene_dst = if media_gpu && !submitted {
                    host.media_active_video_dimensions(active.session)
                        .and_then(|(vw, vh)| {
                            wasos_display::content_viewport(
                                DisplayConfig {
                                    width: vw,
                                    height: vh,
                                    chrome_height: logical_chrome_h,
                                    scale: 1,
                                },
                                win_w,
                                win_h,
                            )
                        })
                        .map_or(
                            (0, logical_chrome_h, win_w, win_h - logical_chrome_h),
                            |v| (v.x, v.y, v.w, v.h),
                        )
                } else {
                    let (cw, ch) =
                        clamp_content_size(win_w, win_h.saturating_sub(logical_chrome_h).max(1));
                    wasos_display::content_viewport(
                        DisplayConfig {
                            width: cw,
                            height: ch,
                            chrome_height: logical_chrome_h,
                            scale: 1,
                        },
                        win_w,
                        win_h,
                    )
                    .map_or(
                        (0, logical_chrome_h, win_w, win_h - logical_chrome_h),
                        |v| (v.x, v.y, v.w, v.h),
                    )
                };
                let render_w = scene_dst.2.clamp(1, 2048);
                let render_h = scene_dst.3.clamp(1, 2048);
                let mut present_composited_with_overlay = |bytes: Option<&[u8]>| -> Result<(), ()> {
                    let overlay = if let Some(bytes) = bytes {
                        let (ow, oh) = host
                            .surface_dimensions(active.session, active.surface)
                            .unwrap_or((cfg.width, cfg.height));
                        window.set_content_size(ow, oh);
                        let layout = DisplayConfig {
                            width: ow,
                            height: oh,
                            chrome_height: logical_chrome_h,
                            scale: 1,
                        };
                        let dst = wasos_display::content_viewport(layout, win_w, win_h).map_or(
                            (0, logical_chrome_h, win_w, win_h - logical_chrome_h),
                            |v| (v.x, v.y, v.w, v.h),
                        );
                        Some((ow, oh, bytes, dst))
                    } else {
                        let (cw, ch) = clamp_content_size(
                            win_w,
                            win_h.saturating_sub(logical_chrome_h).max(1),
                        );
                        window.set_content_size(cw, ch);
                        None
                    };

                    if dmabuf_enabled {
                        match host.render_gpu_dmabuf(active.session, render_w, render_h) {
                            Ok(Some((fd, generation, desc))) => {
                                if window
                                    .present_browser_dmabuf(
                                        &chrome_tabs,
                                        &bar,
                                        fd,
                                        generation,
                                        desc,
                                        scene_dst,
                                        overlay,
                                    )
                                    .is_ok()
                                {
                                    composited_process = true;
                                } else {
                                    dmabuf_enabled = false;
                                }
                            }
                            Ok(None) => {
                                dmabuf_enabled = false;
                            }
                            Err(err) => {
                                let msg = format!("GPU AUXILIAR NO DISPONIBLE ({err:?})");
                                bar.alert = Some(msg.clone());
                                gpu_fallback_alert = Some(msg);
                                gpu_frame_failed = true;
                            }
                        }
                    }

                    if !composited_process && gpu_fallback_alert.is_none() {
                        match host.render_gpu_offscreen(active.session, render_w, render_h) {
                            Ok(scene_rgba) => {
                                if let Err(err) = window.present_browser_composited(
                                    &chrome_tabs,
                                    &bar,
                                    render_w,
                                    render_h,
                                    &scene_rgba,
                                    scene_dst,
                                    overlay,
                                ) {
                                    eprintln!("error presentando escena compuesta SDL3: {err:?}");
                                    return Err(());
                                }
                                composited_process = true;
                            }
                            Err(err) => {
                                let msg = format!("GPU AUXILIAR NO DISPONIBLE ({err:?})");
                                bar.alert = Some(msg.clone());
                                gpu_fallback_alert = Some(msg);
                                gpu_frame_failed = true;
                            }
                        }
                    }
                    Ok(())
                };
                let present_res = if presented_2d && active.instance.is_some() {
                    host.with_surface_framebuffer(active.session, active.surface, |fb| {
                        present_composited_with_overlay(fb)
                    })
                    .unwrap_or_else(|_| present_composited_with_overlay(None))
                } else {
                    present_composited_with_overlay(None)
                };
                if present_res.is_err() {
                    return std::process::ExitCode::FAILURE;
                }
            }
        }
        if composited_process {
            // Frame ya compuesto por SDL3 con barra confiable encima.
            last_media_frames = media_gpu.then_some((active.session, media_frames));
            tabs[active_idx].gpu_scene_dirty = false;
            last_gpu_frame = Some(gpu_frame_key);
        } else if let Some(ref pixels) = chrome
            && (submitted || media_gpu || gpu_dirty || preserve_gpu_scene)
            && need_gpu_render
        {
            let scene_dst = if media_gpu && !submitted {
                host.media_active_video_dimensions(active.session)
                    .and_then(|(vw, vh)| {
                        wasos_display::content_viewport(
                            DisplayConfig {
                                width: vw,
                                height: vh,
                                chrome_height: chrome_h,
                                scale: 1,
                            },
                            w,
                            h,
                        )
                    })
                    .map(|v| (v.x, v.y, v.w, v.h))
            } else {
                let (cw, ch) = clamp_content_size(w, h.saturating_sub(chrome_h).max(1));
                wasos_display::content_viewport(
                    DisplayConfig {
                        width: cw,
                        height: ch,
                        chrome_height: chrome_h,
                        scale: 1,
                    },
                    w,
                    h,
                )
                .map(|v| (v.x, v.y, v.w, v.h))
            };
            let mut present_3d_with_overlay = |bytes: Option<&[u8]>| {
                let overlay = if let Some(ref modal) = modal_rgba {
                    Some((
                        w,
                        h - chrome_h,
                        modal.as_slice(),
                        (0, chrome_h, w, h - chrome_h),
                    ))
                } else if let Some(bytes) = bytes {
                    let (ow, oh) = host
                        .surface_dimensions(active.session, active.surface)
                        .unwrap_or((cfg.width, cfg.height));
                    window.set_content_size(ow, oh);
                    let layout = DisplayConfig {
                        width: ow,
                        height: oh,
                        chrome_height: chrome_h,
                        scale: 1,
                    };
                    let dst = wasos_display::content_viewport(layout, w, h)
                        .map_or((0, chrome_h, w, h - chrome_h), |v| (v.x, v.y, v.w, v.h));
                    Some((ow, oh, bytes, dst))
                } else {
                    let (cw, ch) = clamp_content_size(w, h.saturating_sub(chrome_h).max(1));
                    window.set_content_size(cw, ch);
                    None
                };
                host.present_gpu_3d(active.session, w, h, chrome_h, pixels, scene_dst, overlay)
            };
            let present_res = if modal_rgba.is_none() && presented_2d && active.instance.is_some() {
                host.with_surface_framebuffer(active.session, active.surface, |fb| {
                    present_3d_with_overlay(fb)
                })
                .unwrap_or_else(|_| present_3d_with_overlay(None))
            } else {
                present_3d_with_overlay(None)
            };
            if let Err(err) = present_res {
                eprintln!("error presentando escena 3D: {err:?}");
                return std::process::ExitCode::FAILURE;
            }
            last_media_frames = media_gpu.then_some((active.session, media_frames));
            tabs[active_idx].gpu_scene_dirty = false;
            last_gpu_frame = Some(gpu_frame_key);
        } else if !need_gpu_render
            && active.instance.is_some()
            && !active.gpu_halted
            && last_gpu_frame.as_ref() == Some(&gpu_frame_key)
        {
            rendered = false;
            // Conserva el último frame GPU/vídeo sin sobrescribirlo con la superficie 2D.
        } else if active.instance.is_some() && !active.gpu_halted {
            last_gpu_frame = None;
            let (fb_w, fb_h) = host
                .surface_dimensions(active.session, active.surface)
                .unwrap_or((cfg.width, cfg.height));
            let mut present_2d = |fb: &[u8]| -> Result<(), ()> {
                if let Some(ref pixels) = chrome {
                    window.set_content_size(fb_w, fb_h);
                    let layout = DisplayConfig {
                        width: fb_w,
                        height: fb_h,
                        chrome_height: chrome_h,
                        scale: 1,
                    };
                    let Some(v) = wasos_display::content_viewport(layout, w, h) else {
                        return Err(());
                    };
                    if let Some(ref modal) = modal_rgba {
                        let ch = (h - chrome_h).max(1);
                        let mut composed = vec![0u8; (w as usize) * (ch as usize) * 4];
                        for px in composed.chunks_exact_mut(4) {
                            px.copy_from_slice(&[13, 17, 24, 255]);
                        }
                        let vy0 = v.y.saturating_sub(chrome_h);
                        for dy in 0..v.h {
                            let sy = ((dy as u64 * fb_h as u64) / v.h.max(1) as u64)
                                .min(fb_h.saturating_sub(1) as u64)
                                as usize;
                            let oy = (vy0 + dy) as usize;
                            if oy >= ch as usize {
                                break;
                            }
                            for dx in 0..v.w {
                                let ox = (v.x + dx) as usize;
                                if ox >= w as usize {
                                    break;
                                }
                                let sx = ((dx as u64 * fb_w as u64) / v.w.max(1) as u64)
                                    .min(fb_w.saturating_sub(1) as u64)
                                    as usize;
                                let si = (sy * fb_w as usize + sx) * 4;
                                let di = (oy * w as usize + ox) * 4;
                                composed[di..di + 4].copy_from_slice(&fb[si..si + 4]);
                            }
                        }
                        wasos_display::compose_rgba_over(&mut composed, modal);
                        if let Err(err) = host.present_gpu_2d(
                            w,
                            h,
                            chrome_h,
                            pixels,
                            w,
                            ch,
                            &composed,
                            (0, chrome_h, w, ch),
                        ) {
                            eprintln!("error presentando superficie 2D con modal: {err:?}");
                            return Err(());
                        }
                    } else if let Err(err) = host.present_gpu_2d(
                        w,
                        h,
                        chrome_h,
                        pixels,
                        fb_w,
                        fb_h,
                        fb,
                        (v.x, v.y, v.w, v.h),
                    ) {
                        eprintln!("error presentando superficie 2D: {err:?}");
                        return Err(());
                    }
                } else if let Err(err) =
                    window.present_browser_sized(&chrome_tabs, &bar, fb_w, fb_h, fb)
                {
                    eprintln!("error presentando frame SDL3: {err:?}");
                    return Err(());
                }
                Ok(())
            };
            let present_res =
                host.with_surface_framebuffer(active.session, active.surface, |opt_fb| {
                    if let Some(fb) = opt_fb {
                        present_2d(fb)
                    } else {
                        let zeros = vec![0u8; (fb_w as usize) * (fb_h as usize) * 4];
                        present_2d(&zeros)
                    }
                });
            match present_res {
                Ok(Ok(())) => {}
                Ok(Err(())) => return std::process::ExitCode::FAILURE,
                Err(err) => {
                    eprintln!("error leyendo superficie: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            }
        } else {
            last_gpu_frame = None;
            let dest_line = format!("Destino: {}", active.url);
            let alert_line = active.alert.as_deref().unwrap_or("");
            let is_error = active.badge == "ERROR" || active.gpu_halted;
            let lines = if is_error {
                [
                    alert_line,
                    dest_line.as_str(),
                    "Pulsa [R] para recargar la pestana",
                    "Pulsa [x] o [Ctrl+W] para cerrar · Otras pestanas siguen activas",
                ]
            } else {
                [
                    dest_line.as_str(),
                    "Pulsa [L] para escribir una URL (http://localhost o https://)",
                    "Pulsa [+] o [Ctrl+T] para abrir pestana / [x] o [Ctrl+W] cerrar",
                    "Pulsa [R] para reintentar · Ejemplo: https://wasos.app/index.wasm",
                ]
            };
            let title = if is_error {
                "WasOS · Error en pestana"
            } else {
                "WasOS · Sin aplicacion cargada"
            };
            if let Some(ref pixels) = chrome {
                let mut content = wasos_display::render_empty_content_rgba_with_state(
                    w,
                    h - chrome_h,
                    title,
                    &lines,
                    is_error,
                    show_allow_net,
                    hover_err,
                );
                if let Some(ref modal) = modal_rgba {
                    wasos_display::compose_rgba_over(&mut content, modal);
                }
                if let Err(err) = host.present_gpu_2d(
                    w,
                    h,
                    chrome_h,
                    pixels,
                    w,
                    h - chrome_h,
                    &content,
                    (0, chrome_h, w, h - chrome_h),
                ) {
                    eprintln!("error presentando pantalla vacia: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            } else if let Err(err) = window.present_empty_browser(&chrome_tabs, &bar, title, &lines)
            {
                eprintln!("error presentando pantalla vacia SDL3: {err:?}");
                return std::process::ExitCode::FAILURE;
            }
        }

        if gpu_frame_failed {
            if record_tab_gpu_fault(&mut tabs[active_idx], gpu_fallback_alert) {
                bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                host.recover_gpu_child();
            }
        } else if let Some(msg) = gpu_fallback_alert {
            tabs[active_idx].alert = Some(msg);
        }

        let has_bg_pinned = tabs.iter().enumerate().any(|(i, t)| {
            i != active_idx
                && !t.gpu_halted
                && t.instance.is_some()
                && bg_scheduler.is_pinned(t.tab)
        });
        wait_for_input = !animating
            && !gpu_menu.as_ref().is_some_and(gpu_menu::Menu::loading)
            && !address_editing
            && can_wait_for_input(
                &host,
                on_demand && !media_gpu,
                active_pick.is_some(),
                has_bg_pinned,
            );

        if measure && rendered {
            if let Some(t) = render_start
                && stats.last.is_some()
            {
                stats.input_us += input_us;
                stats.before_gpu_us += t.duration_since(frame_start).as_micros() as u64;
                stats.render_us += t.elapsed().as_micros() as u64;
            }
            stats.sample(
                frame_start,
                guest_us,
                window.present_us().unwrap_or_default(),
                composited_process && dmabuf_enabled,
            );
        } else {
            stats.last = None;
        }
        if paced && rendered && !wait_for_input && !gpu_frame_failed {
            let wait = clock.wait_ns(
                window.refresh_hz(),
                frame_start.duration_since(epoch).as_nanos() as u64,
                epoch.elapsed().as_nanos() as u64,
            );
            if wait > 0 {
                std::thread::sleep(std::time::Duration::from_nanos(wait));
            }
        } else if !wait_for_input {
            clock = FrameClock::default();
            let idle_media = !need_gpu_render
                && !presented_2d
                && host.media_has_active_playback(tabs[active_idx].session);
            let delay = if idle_media {
                10
            } else if need_gpu_render && !gpu_frame_failed {
                frame_delay_ms(
                    window.refresh_hz(),
                    frame_start.elapsed().as_micros() as u64,
                )
            } else {
                4
            };
            if delay > 0 {
                window.delay_ms(delay);
            }
        }
    }

    host.shutdown();
    if let Ok(stats) = host.fs_stats() {
        eprintln!("wasos-picker: cierre active_grants={}", stats.active_grants);
    }
    std::process::ExitCode::SUCCESS
}
