use crate::{Host, boot};

pub(super) fn run_desktop_window(path: Option<&std::path::Path>) -> std::process::ExitCode {
    use std::collections::BTreeMap;
    use std::net::{SocketAddr, ToSocketAddrs};
    use wasos_protocol::{
        AbiEvent, AbiEventKind, AppRoute, BackgroundTabPolicy, BackgroundTabScheduler,
        ChromeBarState, ChromeTabBarItem, ContentHash, DisplayConfig, DisplayEvent, LoadError,
        LoadSource, NavDecision, NetUrl, VerifiedOrigin, is_public_ip, sha256,
    };

    const MAX_DESKTOP_WASM_BYTES: u64 = 2 * 1024 * 1024;
    const DEFAULT_DOCKER_INDEX: &str = "http://localhost:8080/index.wasm";

    struct DesktopTab {
        tab: wasos_protocol::TabId,
        session: wasos_protocol::SessionId,
        surface: wasos_protocol::SurfaceId,
        instance: Option<wasos_protocol::AbiInstanceId>,
        origin: VerifiedOrigin,
        label: String,
        url: String,
        badge: String,
        alert: Option<String>,
        pending_resize: Option<(u32, u32)>,
    }

    fn short_hash(hash: &ContentHash) -> String {
        let b = hash.0;
        format!("{:02x}{:02x}{:02x}", b[0], b[1], b[2])
    }

    fn char_to_byte(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map_or(s.len(), |(idx, _)| idx)
    }

    fn format_entry_url(origin: &VerifiedOrigin, route: &AppRoute) -> String {
        format!("{}{}", origin.as_str(), route.as_relative_url())
    }

    fn resolve_target(url: &NetUrl) -> Result<SocketAddr, LoadError> {
        if matches!(url.host(), "localhost" | "127.0.0.1") {
            return Ok(SocketAddr::from(([127, 0, 0, 1], url.port())));
        }
        if url.is_plain_loopback() {
            return Err(LoadError::ForbiddenDestination);
        }
        let Ok(addrs) = (url.host(), url.port()).to_socket_addrs() else {
            return Err(LoadError::DnsFailed);
        };
        for addr in addrs {
            if !is_public_ip(addr.ip()) {
                return Err(LoadError::ForbiddenDestination);
            }
            return Ok(addr);
        }
        Err(LoadError::DnsFailed)
    }

    fn is_web_url(raw: &str) -> bool {
        raw.starts_with("https://") || raw.starts_with("http://")
    }

    fn load_local_into_tab(
        host: &Host,
        content_size: (u32, u32),
        tab: &mut DesktopTab,
        raw_path: &str,
    ) {
        let file_path = std::path::Path::new(raw_path);
        let Ok(meta) = std::fs::metadata(file_path) else {
            tab.alert = Some(format!("NO SE PUDO LEER {}", file_path.display()));
            return;
        };
        if meta.len() > MAX_DESKTOP_WASM_BYTES {
            tab.alert = Some("BLOQUEADO: el modulo supera 2 MiB".to_owned());
            return;
        }
        let Ok(local_bytes) = std::fs::read(file_path) else {
            tab.alert = Some(format!("ERROR LEYENDO {}", file_path.display()));
            return;
        };
        let (init_w, init_h) = (
            content_size.0.clamp(160, 1024),
            content_size.1.clamp(100, 768),
        );
        let local_hash = sha256(&local_bytes);
        match host.spawn_abi_app(tab.session, &local_bytes, init_w, init_h) {
            Ok(inst) => {
                if let Some(prev) = tab.instance.replace(inst) {
                    let _ = host.destroy_abi_app(tab.session, prev);
                }
                let local_origin = file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| VerifiedOrigin::local(n).ok())
                    .unwrap_or_else(|| VerifiedOrigin::local("app.wasm").unwrap());
                if let Ok(route) = AppRoute::parse("/local.wasm") {
                    let _ = host.host_navigate(tab.session, local_origin.clone(), route);
                }
                tab.origin = local_origin;
                tab.label = "Local".to_owned();
                tab.url = raw_path.to_owned();
                tab.badge = format!("LOCAL {}", short_hash(&local_hash));
                tab.alert = None;
                tab.pending_resize = Some(content_size);
            }
            Err(err) => {
                tab.alert = Some(format!("BLOQUEADO: {err:?}"));
            }
        }
    }

    fn load_url_into_tab(
        host: &Host,
        content_size: (u32, u32),
        tab: &mut DesktopTab,
        url_hashes: &mut BTreeMap<String, ContentHash>,
        raw_url: &str,
        record_nav: bool,
        known_hash: Option<ContentHash>,
    ) {
        let Ok(parsed) = NetUrl::parse_https_or_loopback_http(raw_url) else {
            tab.alert = Some("BLOQUEADO: usa https:// o http://localhost".to_owned());
            return;
        };
        let addr = match resolve_target(&parsed) {
            Ok(a) => a,
            Err(err) => {
                tab.alert = Some(format!("BLOQUEADO: {err:?}"));
                return;
            }
        };
        let (init_w, init_h) = (
            content_size.0.clamp(160, 1024),
            content_size.1.clamp(100, 768),
        );
        let res = if record_nav {
            host.navigate_and_load_wasm(
                tab.session,
                addr,
                raw_url,
                init_w,
                init_h,
                known_hash,
                tab.instance,
            )
        } else {
            host.load_wasm_without_nav(
                tab.session,
                addr,
                raw_url,
                init_w,
                init_h,
                known_hash,
                tab.instance,
            )
        };
        match res {
            Ok(loaded) => {
                let kind = if parsed.is_plain_loopback() {
                    "DEV"
                } else {
                    "TLS"
                };
                let tag = match loaded.source {
                    LoadSource::Downloaded => "DL",
                    LoadSource::CacheHit => "HIT",
                };
                tab.instance = Some(loaded.instance);
                tab.origin = loaded.origin;
                if tab.label == "Nueva" {
                    tab.label = parsed.host().to_owned();
                }
                tab.url = raw_url.to_owned();
                tab.badge = format!("{kind}·{tag} {}", short_hash(&loaded.hash));
                tab.alert = None;
                tab.pending_resize = Some(content_size);
                url_hashes.insert(tab.url.clone(), loaded.hash);
                if host.has_blocks_backend()
                    && let Ok(Some(entry)) = host.nav_current(tab.session)
                    && let Err(err) =
                        host.auto_mount_manifest(tab.session, addr, &loaded.url, entry.generation)
                {
                    tab.alert = Some(format!("MANIFIESTO BLOQUEADO: {err:?}"));
                }
            }
            Err(err) => {
                tab.alert = Some(format!("SIN CONEXION / BLOQUEADO: {err:?}"));
            }
        }
    }

    // La superficie de Vulkan pertenece al host y debe caer antes que la ventana SDL.
    let mut window;
    let host = match boot() {
        Ok(h) => h,
        Err(err) => {
            eprintln!("error arrancando host: {err:?}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let _ = host.add_https_system_roots();
    let _ = host.enable_audio_system_output();

    let cfg = match DisplayConfig::new(800, 540, 56, 1) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("configuración display inválida: {err:?}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let gpu = host.has_gpu_backend();
    let open = if gpu {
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
    if gpu {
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
    let mut tabs: Vec<DesktopTab> = Vec::with_capacity(1);
    let cli_arg = path.and_then(|p| p.to_str()).map(str::to_owned);
    let initial_url = cli_arg
        .clone()
        .unwrap_or_else(|| DEFAULT_DOCKER_INDEX.to_owned());

    fn open_desktop_tab(
        host: &Host,
        cfg: DisplayConfig,
        origin: VerifiedOrigin,
        label: String,
        url: String,
    ) -> Result<DesktopTab, String> {
        let tab = host
            .open_tab(origin.clone())
            .map_err(|err| format!("error abriendo pestaña: {err:?}"))?;
        let session = host.tab_session(tab).map_err(|err| {
            let _ = host.close_tab(tab);
            format!("error consultando sesión de pestaña: {err:?}")
        })?;
        let Some(bounds) = wasos_protocol::Rect::new(0, cfg.chrome_height, cfg.width, cfg.height)
        else {
            let _ = host.close_tab(tab);
            return Err("rectángulo de superficie inválido".to_owned());
        };
        let surface = match host.create_tab_surface(tab, bounds) {
            Ok(s) => s,
            Err(err) => {
                let _ = host.close_tab(tab);
                return Err(format!("error creando superficie: {err:?}"));
            }
        };
        Ok(DesktopTab {
            tab,
            session,
            surface,
            instance: None,
            origin,
            label,
            url,
            badge: "VACIO".to_owned(),
            alert: None,
            pending_resize: None,
        })
    }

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
    } else {
        load_local_into_tab(&host, (cfg.width, cfg.height), &mut tabs[0], &initial_url);
    }

    let mut active_idx = 0usize;
    let _ = host.activate_tab(tabs[active_idx].tab);
    let mut bg_scheduler = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause)
        .expect("política de segundo plano válida");

    let mut last_ms = window.ticks_ms();
    let mut host_dialog = false;
    let mut address_editing = false;
    let mut address_buf = String::new();
    let mut address_cursor = 0usize;
    let mut pending_confirm: Option<String> = None;

    let reset_transient_ui = |window: &mut wasos_display::SdlWindow,
                              host: &Host,
                              address_editing: &mut bool,
                              pending_confirm: &mut Option<String>,
                              host_dialog: bool| {
        let mut had_modal = false;
        if *address_editing {
            *address_editing = false;
            window.set_address_editing(false);
            had_modal = true;
        }
        if pending_confirm.take().is_some() {
            window.set_confirm_pending(false);
            had_modal = true;
        }
        if had_modal && !host_dialog {
            let _ = host.leave_host_dialog();
        }
    };

    'desktop: loop {
        let mut close_req: Option<usize> = None;
        for ev in window.poll_events(tabs.len()) {
            match ev {
                DisplayEvent::Quit => break 'desktop,
                DisplayEvent::WindowResized { width, height } => {
                    let target = (width.clamp(320, 1024), height.clamp(200, 768));
                    for tab in &mut tabs {
                        tab.pending_resize = Some(target);
                    }
                }
                DisplayEvent::SwitchTab(idx) => {
                    if idx < tabs.len() && idx != active_idx {
                        reset_transient_ui(
                            &mut window,
                            &host,
                            &mut address_editing,
                            &mut pending_confirm,
                            host_dialog,
                        );
                        active_idx = idx;
                        let _ = host.activate_tab(tabs[active_idx].tab);
                    }
                }
                DisplayEvent::NewTab => {
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
                        &mut pending_confirm,
                        host_dialog,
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
                            tabs.push(new_tab);
                            active_idx = tabs.len() - 1;
                            let _ = host.activate_tab(tabs[active_idx].tab);
                        }
                        Err(_) => {
                            tabs[active_idx].alert =
                                Some("LIMITE DE PESTANAS ALCANZADO (16)".to_owned());
                        }
                    }
                }
                DisplayEvent::CloseTab(idx) => {
                    if idx < tabs.len() {
                        close_req = Some(idx);
                    }
                }
                DisplayEvent::CloseActiveTab => {
                    close_req = Some(active_idx);
                }
                DisplayEvent::ToggleHostDialog => {
                    if address_editing {
                        continue;
                    }
                    host_dialog = !host_dialog;
                    if host_dialog {
                        let _ = host.enter_host_dialog();
                    } else {
                        let _ = host.leave_host_dialog();
                    }
                }
                DisplayEvent::FocusAddressBar => {
                    address_editing = true;
                    address_buf = tabs[active_idx].url.clone();
                    address_cursor = address_buf.chars().count();
                    tabs[active_idx].alert = None;
                    window.set_address_editing(true);
                    let _ = host.enter_host_dialog();
                }
                DisplayEvent::AddressText(txt) => {
                    if address_editing && address_buf.len() + txt.len() <= 200 {
                        let b = char_to_byte(&address_buf, address_cursor);
                        address_buf.insert_str(b, &txt);
                        address_cursor += txt.chars().count();
                    }
                }
                DisplayEvent::AddressBackspace => {
                    if address_editing && address_cursor > 0 {
                        let start = char_to_byte(&address_buf, address_cursor - 1);
                        let end = char_to_byte(&address_buf, address_cursor);
                        address_buf.replace_range(start..end, "");
                        address_cursor -= 1;
                    }
                }
                DisplayEvent::AddressDelete => {
                    if address_editing && address_cursor < address_buf.chars().count() {
                        let start = char_to_byte(&address_buf, address_cursor);
                        let end = char_to_byte(&address_buf, address_cursor + 1);
                        address_buf.replace_range(start..end, "");
                    }
                }
                DisplayEvent::AddressCursorLeft => {
                    if address_editing && address_cursor > 0 {
                        address_cursor -= 1;
                    }
                }
                DisplayEvent::AddressCursorRight => {
                    if address_editing && address_cursor < address_buf.chars().count() {
                        address_cursor += 1;
                    }
                }
                DisplayEvent::AddressHome => {
                    if address_editing {
                        address_cursor = 0;
                    }
                }
                DisplayEvent::AddressEnd => {
                    if address_editing {
                        address_cursor = address_buf.chars().count();
                    }
                }
                DisplayEvent::AddressCancel => {
                    if address_editing {
                        address_editing = false;
                        window.set_address_editing(false);
                        if !host_dialog {
                            let _ = host.leave_host_dialog();
                        }
                    }
                }
                DisplayEvent::AddressSubmit => {
                    if address_editing {
                        address_editing = false;
                        window.set_address_editing(false);
                        if !host_dialog {
                            let _ = host.leave_host_dialog();
                        }
                        let submitted = address_buf.trim().to_owned();
                        if !submitted.is_empty() {
                            let csize = window.content_size();
                            if is_web_url(&submitted) {
                                let known = url_hashes.get(&submitted).copied();
                                load_url_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &mut url_hashes,
                                    &submitted,
                                    true,
                                    known,
                                );
                            } else {
                                load_local_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &submitted,
                                );
                            }
                        }
                    }
                }
                DisplayEvent::NavBack => {
                    let sid = tabs[active_idx].session;
                    if let Ok(Some(entry)) = host.nav_back(sid) {
                        let target = format_entry_url(&entry.origin, &entry.route);
                        let known = url_hashes.get(&target).copied();
                        let csize = window.content_size();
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
                DisplayEvent::NavForward => {
                    let sid = tabs[active_idx].session;
                    if let Ok(Some(entry)) = host.nav_forward(sid) {
                        let target = format_entry_url(&entry.origin, &entry.route);
                        let known = url_hashes.get(&target).copied();
                        let csize = window.content_size();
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
                DisplayEvent::NavReload => {
                    let csize = window.content_size();
                    if is_web_url(&tabs[active_idx].url) {
                        let sid = tabs[active_idx].session;
                        let target = match host.nav_reload(sid) {
                            Ok(entry) => format_entry_url(&entry.origin, &entry.route),
                            Err(_) => tabs[active_idx].url.clone(),
                        };
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target,
                            false,
                            None,
                        );
                    } else {
                        let path_str = tabs[active_idx].url.clone();
                        load_local_into_tab(&host, csize, &mut tabs[active_idx], &path_str);
                    }
                }
                DisplayEvent::HostConfirm => {
                    if let Some(target_url) = pending_confirm.take() {
                        window.set_confirm_pending(false);
                        if !host_dialog {
                            let _ = host.leave_host_dialog();
                        }
                        let known = url_hashes.get(&target_url).copied();
                        let csize = window.content_size();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target_url,
                            true,
                            known,
                        );
                    }
                }
                DisplayEvent::HostDeny => {
                    if pending_confirm.take().is_some() {
                        window.set_confirm_pending(false);
                        if !host_dialog {
                            let _ = host.leave_host_dialog();
                        }
                        tabs[active_idx].alert =
                            Some("CANCELADO: enlace externo rechazado por usuario".to_owned());
                    }
                }
                DisplayEvent::Input(input_ev) => {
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
                    tabs[active_idx].alert = None;
                    let _ = host.dispatch_input(input_ev);
                }
            }
        }

        if let Some(idx) = close_req
            && idx < tabs.len()
        {
            reset_transient_ui(
                &mut window,
                &host,
                &mut address_editing,
                &mut pending_confirm,
                host_dialog,
            );
            let removed = tabs.remove(idx);
            bg_scheduler.forget_tab(removed.tab);
            let _ = host.close_tab(removed.tab);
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
            } else if idx < active_idx {
                active_idx -= 1;
            } else {
                active_idx = active_idx.min(tabs.len() - 1);
            }
            let _ = host.activate_tab(tabs[active_idx].tab);
        }

        let now = window.ticks_ms();
        let dt = (now.saturating_sub(last_ms) as u32).clamp(1, 50);
        last_ms = now;

        let mut submitted = false;
        let active_tab_id = tabs[active_idx].tab;
        if bg_scheduler.should_step(active_tab_id, true, now)
            && let Some(inst) = tabs[active_idx].instance
        {
            let extra: Vec<AbiEvent> = tabs[active_idx]
                .pending_resize
                .take()
                .map(|(rw, rh)| {
                    vec![AbiEvent {
                        kind: AbiEventKind::Resize,
                        a: rw,
                        b: rh,
                        c: 1000,
                    }]
                })
                .unwrap_or_default();

            let report = match host.step_interactive_session_with_events(
                tabs[active_idx].session,
                inst,
                tabs[active_idx].surface,
                dt,
                now,
                &extra,
            ) {
                Ok(rep) => rep,
                Err(err) => {
                    eprintln!("error ejecutando frame: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            };

            submitted = report.gpu_submitted;
            let audio_frames = ((48_000u64 * dt as u64) / 1_000).clamp(1, 4_800) as usize;
            let _ = host.audio_drain_all(audio_frames);
            if pending_confirm.is_none()
                && let Some(req) = report.nav_request
            {
                match host.evaluate_nav_request(&tabs[active_idx].origin, &req) {
                    Ok(NavDecision::LoadSameOrigin { target_url, .. }) => {
                        let known = url_hashes.get(&target_url).copied();
                        let csize = window.content_size();
                        load_url_into_tab(
                            &host,
                            csize,
                            &mut tabs[active_idx],
                            &mut url_hashes,
                            &target_url,
                            true,
                            known,
                        );
                        // No mezclar un frame anterior con la identidad del nuevo destino.
                        if tabs[active_idx].instance != Some(inst) {
                            continue;
                        }
                    }
                    Ok(NavDecision::RequireHostConfirmation { target_url, .. }) => {
                        pending_confirm = Some(target_url);
                        window.set_confirm_pending(true);
                        let _ = host.enter_host_dialog();
                    }
                    Err(err) => {
                        tabs[active_idx].alert = Some(format!("BLOQUEADO: {err:?}"));
                    }
                }
            }
        } else {
            tabs[active_idx].pending_resize = None;
        }

        let active = &tabs[active_idx];
        let chrome_tabs: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let muted =
                    host.is_audio_session_muted(item.session) || host.is_audio_global_muted();
                let label = if muted {
                    format!("[{}] {} [MUTE]", idx + 1, item.label)
                } else {
                    format!("[{}] {}", idx + 1, item.label)
                };
                ChromeTabBarItem {
                    label,
                    active: idx == active_idx,
                }
            })
            .collect();
        let bar = ChromeBarState {
            address_text: if address_editing {
                address_buf.clone()
            } else {
                active.url.clone()
            },
            address_editing,
            address_cursor,
            host_dialog,
            badge: active.badge.clone(),
            alert: active.alert.clone(),
            confirm_prompt: pending_confirm
                .as_ref()
                .map(|u| format!("CONFIRMAR EXTERNO: {u}  [Enter] Abrir [Esc] No")),
        };

        let (w, h) = window.pixel_size();
        let (_, logical_h) = window.window_size();
        let chrome_h = ((cfg.chrome_height as u64 * h as u64) / logical_h.max(1) as u64) as u32;
        if w == 0 || chrome_h == 0 || h <= chrome_h {
            window.delay_ms(16);
            continue;
        }
        let chrome =
            gpu.then(|| wasos_display::render_chrome_rgba(w, chrome_h, &chrome_tabs, &bar));
        if let Some(ref pixels) = chrome
            && submitted
        {
            let (cw, ch) = window.content_size();
            window.set_content_size(cw, ch);
            if let Err(err) = host.present_gpu_3d(active.session, w, h, chrome_h, pixels) {
                eprintln!("error presentando escena 3D: {err:?}");
                return std::process::ExitCode::FAILURE;
            }
        } else if active.instance.is_some() {
            let (fb_w, fb_h) = host
                .surface_dimensions(active.session, active.surface)
                .unwrap_or((cfg.width, cfg.height));
            let fb = match host.surface_framebuffer(active.session, active.surface) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => vec![0u8; (fb_w as usize) * (fb_h as usize) * 4],
                Err(err) => {
                    eprintln!("error leyendo superficie: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            };
            if let Some(ref pixels) = chrome {
                window.set_content_size(fb_w, fb_h);
                let layout = DisplayConfig {
                    width: fb_w,
                    height: fb_h,
                    chrome_height: chrome_h,
                    scale: 1,
                };
                let Some(v) = wasos_display::content_viewport(layout, w, h) else {
                    return std::process::ExitCode::FAILURE;
                };
                if let Err(err) = host.present_gpu_2d(
                    w,
                    h,
                    chrome_h,
                    pixels,
                    fb_w,
                    fb_h,
                    &fb,
                    (v.x, v.y, v.w, v.h),
                ) {
                    eprintln!("error presentando superficie 2D: {err:?}");
                    return std::process::ExitCode::FAILURE;
                }
            } else if let Err(err) =
                window.present_browser_sized(&chrome_tabs, &bar, fb_w, fb_h, &fb)
            {
                eprintln!("error presentando frame SDL3: {err:?}");
                return std::process::ExitCode::FAILURE;
            }
        } else {
            let dest_line = format!("Destino: {}", active.url);
            let lines = [
                dest_line.as_str(),
                "Pulsa [L] para escribir una URL (http://localhost o https://)",
                "Pulsa [+] o [Ctrl+T] para abrir pestana / [x] o [Ctrl+W] cerrar",
                "Pulsa [R] para reintentar · Ejemplo: http://localhost:8080/index.wasm",
            ];
            let title = "WasOS · Sin aplicacion cargada";
            if let Some(ref pixels) = chrome {
                let content =
                    wasos_display::render_empty_content_rgba(w, h - chrome_h, title, &lines);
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

        window.delay_ms(4);
    }

    host.shutdown();
    std::process::ExitCode::SUCCESS
}
