use crate::{Host, boot};
use wasos_protocol::{AbiError, AbiEvent, AbiEventKind, AbiFrameReport, VerifiedOrigin};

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

enum TabFrameOutcome {
    Idle,
    Stepped {
        inst: wasos_protocol::AbiInstanceId,
        report: AbiFrameReport,
    },
    TabFailed {
        cleared_confirm: bool,
    },
    GlobalUnavailable(AbiError),
}

fn step_active_tab_frame(
    host: &Host,
    tab: &mut DesktopTab,
    dt: u32,
    now: u64,
    pending_confirm: &mut Option<String>,
) -> TabFrameOutcome {
    let Some(inst) = tab.instance else {
        tab.pending_resize = None;
        return TabFrameOutcome::Idle;
    };
    let extra: Vec<AbiEvent> = tab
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
    match host.step_tab_frame_isolated(tab.session, &mut tab.instance, tab.surface, dt, now, &extra)
    {
        Ok(Some(report)) => TabFrameOutcome::Stepped { inst, report },
        Ok(None) => TabFrameOutcome::Idle,
        Err(AbiError::Unavailable) => TabFrameOutcome::GlobalUnavailable(AbiError::Unavailable),
        Err(err) => {
            tab.pending_resize = None;
            tab.badge = "ERROR".to_owned();
            tab.alert = Some(format!(
                "ERROR EN FRAME: {err:?} (R recargar, Ctrl+W cerrar)"
            ));
            let cleared_confirm = pending_confirm.take().is_some();
            TabFrameOutcome::TabFailed { cleared_confirm }
        }
    }
}

// Solo se consulta después de presentar. La marca no concede capacidades ni cambia cuotas.
fn can_wait_for_input(host: &Host, on_demand: bool, picker_open: bool) -> bool {
    on_demand
        && !picker_open
        && !host
            .audio_stats()
            .is_ok_and(|stats| stats.buffered_bytes > 0)
        && host.media_playback_stats().active_playbacks == 0
}

pub(super) fn run_desktop_window(
    path: Option<&std::path::Path>,
    fixture_path: Option<&std::path::Path>,
    storage_dir: Option<&std::path::Path>,
) -> std::process::ExitCode {
    use std::collections::BTreeMap;
    use std::net::{SocketAddr, ToSocketAddrs};
    use wasos_protocol::{
        AppRoute, BackgroundTabPolicy, BackgroundTabScheduler, ChromeBarState, ChromeTabBarItem,
        ContentHash, DisplayConfig, DisplayEvent, LoadError, LoadSource, NavDecision, NetUrl,
        is_public_ip,
    };

    const MAX_DESKTOP_WASM_BYTES: u64 = 2 * 1024 * 1024;
    const DEFAULT_DOCKER_INDEX: &str = "http://localhost:8080/index.wasm";
    const EMBEDDED_WELCOME_WASM: &[u8] = include_bytes!("../../../www/index.wasm");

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

    fn clamp_content_size(width: u32, height: u32) -> (u32, u32) {
        let limits = wasos_protocol::SurfaceLimits::default();
        (
            width.clamp(1, limits.max_width),
            height.clamp(1, limits.max_height),
        )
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
        let (init_w, init_h) = clamp_content_size(content_size.0, content_size.1);
        let local_origin = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| VerifiedOrigin::local(n).ok())
            .unwrap_or_else(|| VerifiedOrigin::local("app.wasm").unwrap());
        match host.load_local_wasm(
            tab.session,
            local_origin,
            &local_bytes,
            init_w,
            init_h,
            tab.instance,
        ) {
            Ok(loaded) => {
                tab.instance = Some(loaded.instance);
                tab.origin = loaded.origin;
                tab.label = "Local".to_owned();
                tab.url = raw_path.to_owned();
                tab.badge = if host.storage_is_persistent() {
                    format!("LOCAL·EFIMERO {}", short_hash(&loaded.hash))
                } else {
                    format!("LOCAL {}", short_hash(&loaded.hash))
                };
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
        let (init_w, init_h) = clamp_content_size(content_size.0, content_size.1);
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
                if !record_nav {
                    // La navegación ya avanzó en `NavManager`: destruir instancia vieja para
                    // nunca mostrar la identidad nueva sobre contenido anterior.
                    if let Some(prev) = tab.instance.take() {
                        let _ = host.destroy_abi_app(tab.session, prev);
                    }
                    if let Ok(Some(entry)) = host.nav_current(tab.session) {
                        tab.origin = entry.origin;
                        tab.url = format_entry_url(&tab.origin, &entry.route);
                    }
                    tab.badge = "ERROR".to_owned();
                }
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
    if let Some(dir) = storage_dir
        && let Err(msg) = host.configure_persistent_storage(dir)
    {
        eprintln!("{msg}");
        return std::process::ExitCode::FAILURE;
    }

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

    struct ActiveNativePick {
        request: wasos_protocol::FilePickRequest,
        dialog: wasos_display::NativeFileDialogHandle,
    }

    fn poll_active_native_pick(
        host: &Host,
        tabs: &mut [DesktopTab],
        active_pick: &mut Option<ActiveNativePick>,
        host_dialog: bool,
        address_editing: bool,
        pending_confirm: &Option<String>,
    ) {
        let Some(pick) = active_pick.take() else {
            return;
        };
        let req = pick.request;
        let owner_alive = tabs
            .iter()
            .any(|t| t.session == req.session && t.instance == Some(req.instance));
        let request_still_pending = owner_alive
            && host
                .pending_pick_request(req.session, req.instance)
                .is_some_and(|cur| cur.request_id == req.request_id);
        let release_modal = |host: &Host| {
            if !host_dialog && !address_editing && pending_confirm.is_none() {
                let _ = host.leave_host_dialog();
            }
        };
        if !request_still_pending {
            let _ = host.cancel_picked_file(req.request_id, req.session, req.instance);
            eprintln!(
                "wasos-picker: solicitud #{} descartada (pestana o generacion cerrada)",
                req.request_id.0
            );
            release_modal(host);
            return;
        }
        match pick.dialog.try_poll() {
            None => {
                *active_pick = Some(pick);
            }
            Some(wasos_display::NativeDialogOutcome::Selected(selected_path)) => {
                let nav_gen = req.nav_gen.unwrap_or(wasos_protocol::NavGeneration(0));
                match host.complete_native_picked_file(
                    req.request_id,
                    req.session,
                    req.instance,
                    nav_gen,
                    &selected_path,
                    req.rights,
                ) {
                    Ok(()) => {
                        eprintln!("wasos-picker: solicitud #{} aceptada", req.request_id.0);
                    }
                    Err(err) => {
                        let _ = host.cancel_picked_file(req.request_id, req.session, req.instance);
                        if let Some(tab) = tabs.iter_mut().find(|t| t.session == req.session) {
                            tab.alert = Some(format!("ARCHIVO RECHAZADO: {err:?}"));
                        }
                        eprintln!(
                            "wasos-picker: solicitud #{} rechazada ({err:?})",
                            req.request_id.0
                        );
                    }
                }
                release_modal(host);
            }
            Some(wasos_display::NativeDialogOutcome::Cancelled) => {
                let _ = host.cancel_picked_file(req.request_id, req.session, req.instance);
                eprintln!("wasos-picker: solicitud #{} cancelada", req.request_id.0);
                release_modal(host);
            }
            Some(wasos_display::NativeDialogOutcome::Error) => {
                let _ = host.cancel_picked_file(req.request_id, req.session, req.instance);
                if let Some(tab) = tabs.iter_mut().find(|t| t.session == req.session) {
                    tab.alert = Some("ERROR ABRIENDO SELECTOR NATIVO".to_owned());
                }
                eprintln!(
                    "wasos-picker: solicitud #{} error del selector",
                    req.request_id.0
                );
                release_modal(host);
            }
        }
    }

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
        let _ = host.enable_async_picker(session, true);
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
            let helper = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("wasos-media-helper")));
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

    let mut last_ms = window.ticks_ms();
    let mut host_dialog = false;
    let mut address_editing = false;
    let mut address_buf = String::new();
    let mut address_cursor = 0usize;
    let mut pending_confirm: Option<String> = None;
    let mut active_pick: Option<ActiveNativePick> = None;
    let mut last_opened_pick_id: Option<wasos_protocol::FilePickRequestId> = None;
    let mut active_ime_composing = false;

    let reset_transient_ui = |window: &mut wasos_display::SdlWindow,
                              host: &Host,
                              address_editing: &mut bool,
                              pending_confirm: &mut Option<String>,
                              host_dialog: bool,
                              pick_active: bool| {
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
        if had_modal && !host_dialog && !pick_active {
            let _ = host.leave_host_dialog();
        }
    };

    let mut wait_for_input = false;
    'desktop: loop {
        let mut close_batch = wasos_display::TabCloseBatch::new();
        let events = if wait_for_input {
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
        wait_for_input = false;
        for ev in events {
            match ev {
                DisplayEvent::Quit => break 'desktop,
                DisplayEvent::WindowResized { width, height } => {
                    let target = clamp_content_size(width, height);
                    for tab in &mut tabs {
                        tab.pending_resize = Some(target);
                    }
                }
                DisplayEvent::SwitchTab(idx) => {
                    if idx < tabs.len() && idx != active_idx {
                        active_ime_composing = false;
                        reset_transient_ui(
                            &mut window,
                            &host,
                            &mut address_editing,
                            &mut pending_confirm,
                            host_dialog,
                            active_pick.is_some(),
                        );
                        active_idx = idx;
                        let _ = host.activate_tab(tabs[active_idx].tab);
                    }
                }
                DisplayEvent::NewTab => {
                    active_ime_composing = false;
                    reset_transient_ui(
                        &mut window,
                        &host,
                        &mut address_editing,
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
                    host_dialog = !host_dialog;
                    if host_dialog {
                        let _ = host.enter_host_dialog();
                    } else {
                        let _ = host.leave_host_dialog();
                    }
                }
                DisplayEvent::FocusAddressBar => {
                    active_ime_composing = false;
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
                    if let Some(target_url) = pending_confirm.take() {
                        window.set_confirm_pending(false);
                        if !host_dialog && active_pick.is_none() {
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
                        if !host_dialog && active_pick.is_none() {
                            let _ = host.leave_host_dialog();
                        }
                        tabs[active_idx].alert =
                            Some("CANCELADO: enlace externo rechazado por usuario".to_owned());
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
                DisplayEvent::GamepadConnected(_) | DisplayEvent::GamepadDisconnected(_) => {
                    // OS05: El mando no concede activación de usuario, navegación ni portapapeles.
                    continue;
                }
                DisplayEvent::Input(input_ev) => {
                    if let wasos_protocol::InputEvent::Key {
                        action: wasos_protocol::KeyAction::Down,
                        code: 0x4000_0044, // SDLK_F11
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
        // Si el host habilita Throttle, avanzan sin entrada, portapapeles ni navegación.
        for (i, bg_tab) in tabs.iter_mut().enumerate() {
            if i == active_idx {
                continue;
            }
            if bg_tab.instance.is_none() {
                continue;
            }
            if bg_scheduler.should_step(bg_tab.tab, false, now) {
                let mut ignored_confirm = None;
                let _ = step_active_tab_frame(&host, bg_tab, dt, now, &mut ignored_confirm);
            }
        }

        let mut submitted = false;
        let mut presented_2d = false;
        // Decisión nueva en cada vuelta, sin heredarla tras cambiar instancia o pestaña.
        let mut on_demand = tabs[active_idx].instance.is_none();
        let active_tab_id = tabs[active_idx].tab;
        if bg_scheduler.should_step(active_tab_id, true, now) {
            if let Some(os_text) = window.clipboard_text() {
                let _ = host.host_set_clipboard(&os_text);
            }
            match step_active_tab_frame(&host, &mut tabs[active_idx], dt, now, &mut pending_confirm)
            {
                TabFrameOutcome::Idle => {}
                TabFrameOutcome::Stepped { inst, report } => {
                    if let Some(dirty_text) = host.take_clipboard_dirty() {
                        let _ = window.set_clipboard_text(&dirty_text);
                    }
                    submitted = report.gpu_submitted;
                    presented_2d = report.presented.is_some();
                    on_demand = report.on_demand && !submitted;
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
                }
                TabFrameOutcome::TabFailed { cleared_confirm } => {
                    on_demand = true;
                    if cleared_confirm {
                        window.set_confirm_pending(false);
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
            let dialog = match request.rights {
                wasos_protocol::FileRights::Read => window.show_open_file_dialog(),
                wasos_protocol::FileRights::Write | wasos_protocol::FileRights::Export => {
                    window.show_save_file_dialog()
                }
            };
            let _ = host.enter_host_dialog();
            eprintln!(
                "wasos-picker: solicitud #{} abierta ({:?})",
                request.request_id.0, request.rights
            );
            last_opened_pick_id = Some(request.request_id);
            active_pick = Some(ActiveNativePick { request, dialog });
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
        let media_gpu = host.media_has_active_gpu_playback(active.session);
        if let Some(ref pixels) = chrome
            && (submitted || media_gpu)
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
                None
            };
            let overlay_buf = if presented_2d && active.instance.is_some() {
                host.surface_framebuffer(active.session, active.surface)
                    .ok()
                    .flatten()
            } else {
                None
            };
            let overlay = if let Some(ref bytes) = overlay_buf {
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
                Some((ow, oh, bytes.as_slice(), dst))
            } else {
                let (cw, ch) = window.content_size();
                window.set_content_size(cw, ch);
                None
            };
            if let Err(err) =
                host.present_gpu_3d(active.session, w, h, chrome_h, pixels, scene_dst, overlay)
            {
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
            let alert_line = active.alert.as_deref().unwrap_or("");
            let is_error = active.badge == "ERROR";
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
                    "Pulsa [R] para reintentar · Ejemplo: http://localhost:8080/index.wasm",
                ]
            };
            let title = if is_error {
                "WasOS · Error en pestana"
            } else {
                "WasOS · Sin aplicacion cargada"
            };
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

        wait_for_input = can_wait_for_input(&host, on_demand && !media_gpu, active_pick.is_some());
        if !wait_for_input {
            window.delay_ms(4);
        }
    }

    host.shutdown();
    if let Ok(stats) = host.fs_stats() {
        eprintln!("wasos-picker: cierre active_grants={}", stats.active_grants);
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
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
                include_bytes!("../../../www/index.wasm"),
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
        assert!(can_wait_for_input(&host, first.on_demand, false));
        assert!(!can_wait_for_input(&host, first.on_demand, true));
        assert!(!can_wait_for_input(&host, false, false));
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
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f,
            0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, 0x03, 0x03, 0x02, 0x00, 0x01, 0x05, 0x03, 0x01,
            0x00, 0x01, 0x07, 0x25, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
            0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00, 0x00, 0x0b,
            b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00, 0x01, 0x0a,
            0x08, 0x02, 0x02, 0x00, 0x0b, 0x03, 0x00, 0x00, 0x0b,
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
            origin,
            label: "Local".to_owned(),
            url: "trap.wasm".to_owned(),
            badge: "LOCAL".to_owned(),
            alert: None,
            pending_resize: Some((320, 200)),
        };
        let mut pending_confirm = Some("https://externo.wasos.local/".to_owned());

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
                    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x02, 0x60, 0x02,
                    0x7f, 0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, 0x03, 0x03, 0x02, 0x00, 0x01, 0x05,
                    0x03, 0x01, 0x00, 0x01, 0x07, 0x25, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r',
                    b'y', 0x02, 0x00, 0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i',
                    b't', 0x00, 0x00, 0x0b, b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a',
                    b'm', b'e', 0x00, 0x01, 0x0a, 0x07, 0x02, 0x02, 0x00, 0x0b, 0x02, 0x00, 0x0b,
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
}
