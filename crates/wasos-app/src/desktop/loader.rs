//! Carga de módulos Wasm locales/remotos, picker nativo y apertura de pestañas.

use super::{ActiveNativePick, DesktopTab};
use crate::Host;
use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs};
use wasos_protocol::{
    AppRoute, ContentHash, DisplayConfig, LoadError, LoadSource, NetUrl, VerifiedOrigin,
    is_public_ip,
};

pub(super) const MAX_DESKTOP_WASM_BYTES: u64 = 2 * 1024 * 1024;
pub(super) const DEFAULT_DOCKER_INDEX: &str = "https://wasos.app/index.wasm";
pub(super) const EMBEDDED_WELCOME_WASM: &[u8] = include_bytes!("../../../../www/index.wasm");

pub(super) fn short_hash(hash: &ContentHash) -> String {
    let b = hash.0;
    format!("{:02x}{:02x}{:02x}", b[0], b[1], b[2])
}

pub(super) fn format_entry_url(origin: &VerifiedOrigin, route: &AppRoute) -> String {
    format!("{}{}", origin.as_str(), route.as_relative_url())
}

pub(super) fn resolve_target(url: &NetUrl) -> Result<SocketAddr, LoadError> {
    if matches!(url.host(), "localhost" | "127.0.0.1") {
        return Ok(SocketAddr::from(([127, 0, 0, 1], url.port())));
    }
    if url.is_plain_loopback() {
        return Err(LoadError::ForbiddenDestination);
    }
    let Ok(addrs) = (url.host(), url.port()).to_socket_addrs() else {
        return Err(LoadError::DnsFailed);
    };
    let mut first = None;
    for addr in addrs {
        if !is_public_ip(addr.ip()) {
            return Err(LoadError::ForbiddenDestination);
        }
        first.get_or_insert(addr);
    }
    first.ok_or(LoadError::DnsFailed)
}

pub(super) fn is_web_url(raw: &str) -> bool {
    raw.starts_with("https://") || raw.starts_with("http://")
}

pub(super) fn clamp_content_size(width: u32, height: u32) -> (u32, u32) {
    let surf = wasos_protocol::SurfaceLimits::default();
    let abi = wasos_protocol::AbiLimits::default();
    let max_w = surf.max_width.min(abi.max_surface_width).max(1);
    let max_h = surf.max_height.min(abi.max_surface_height).max(1);
    let w = width.max(1);
    let h = height.max(1);
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    // Escala proporcional para conservar la relación de aspecto libre sin bandas
    // negras ni superar el presupuesto máximo de píxeles/memoria de `AbiLimits`.
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    let sw = ((w as f64) * scale).floor().clamp(1.0, max_w as f64) as u32;
    let sh = ((h as f64) * scale).floor().clamp(1.0, max_h as f64) as u32;
    (sw, sh)
}

/// Recrea la superficie 2D de la pestaña al cambiar de documento para liberar
/// el framebuffer anterior y evitar que píxeles residuales se muestren sobre
/// un documento nuevo.
fn reset_tab_surface(host: &Host, tab: &mut DesktopTab, width: u32, height: u32) {
    let old = tab.surface;
    let (w, h) = clamp_content_size(width, height);
    if host.destroy_surface(tab.session, old).is_ok()
        && let Ok(new_surface) = host.create_surface(tab.session, w, h)
    {
        tab.surface = new_surface;
    }
}

pub(super) fn load_local_into_tab(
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
    let max_wasm_bytes = host
        .session_abi_limits(tab.session)
        .map_or(MAX_DESKTOP_WASM_BYTES, |l| l.max_module_bytes as u64);
    if meta.len() > max_wasm_bytes {
        let label = if max_wasm_bytes.is_multiple_of(1024 * 1024) {
            format!("{} MiB", max_wasm_bytes / (1024 * 1024))
        } else {
            format!("{max_wasm_bytes} B")
        };
        tab.alert = Some(format!(
            "BLOQUEADO: el modulo supera {label} (requiere perfil pesado)"
        ));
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
            tab.ram_used_bytes = 0;
            tab.instance = Some(loaded.instance);
            tab.origin = loaded.origin;
            tab.label = "Local".to_owned();
            tab.url = raw_path.to_owned();
            tab.suspended = false;
            tab.badge = if host.storage_is_persistent() {
                format!("LOCAL·EFIMERO {}", short_hash(&loaded.hash))
            } else {
                format!("LOCAL {}", short_hash(&loaded.hash))
            };
            tab.alert = None;
            reset_tab_surface(host, tab, init_w, init_h);
            tab.pending_resize = Some((init_w, init_h));
            tab.gpu_faults = 0;
            tab.gpu_halted = false;
            tab.has_gpu_scene = false;
            tab.gpu_scene_dirty = false;
        }
        Err(err) => {
            let limits = host.session_abi_limits(tab.session).unwrap_or_default();
            let detail = match &err {
                wasos_protocol::LoadError::Abi(
                    wasos_protocol::AbiError::InvalidModule
                    | wasos_protocol::AbiError::ForbiddenImport
                    | wasos_protocol::AbiError::MissingExport,
                ) => wasos_worker::diagnose_abi_module(&local_bytes, &limits).err(),
                _ => None,
            };
            let msg = match (err, detail) {
                (_, Some(why)) => why,
                (wasos_protocol::LoadError::Abi(abi_err), None) => abi_err.diagnostic_es(&limits),
                (other, None) => format!("{other:?}"),
            };
            eprintln!("[wasos-desktop] BLOQUEADO ({raw_path}): {msg}");
            tab.alert = Some(format!("BLOQUEADO: {msg}"));
        }
    }
}

fn fail_url_load(host: &Host, tab: &mut DesktopTab, record_nav: bool, alert: String) {
    if !record_nav {
        // La navegación ya avanzó en `NavManager`: destruir instancia vieja para
        // nunca mostrar la identidad nueva sobre contenido anterior ni disparar `WrongOwner`.
        if let Some(prev) = tab.instance.take() {
            let _ = host.destroy_abi_app(tab.session, prev);
        }
        host.close_gpu_session(tab.session);
        let (sw, sh) = host
            .surface_dimensions(tab.session, tab.surface)
            .unwrap_or((1, 1));
        reset_tab_surface(host, tab, sw, sh);
        tab.has_gpu_scene = false;
        tab.gpu_scene_dirty = false;
        if let Ok(Some(entry)) = host.nav_current(tab.session) {
            tab.origin = entry.origin;
            tab.url = format_entry_url(&tab.origin, &entry.route);
        }
        tab.badge = "ERROR".to_owned();
    }
    tab.alert = Some(alert);
}

pub(super) fn load_url_into_tab(
    host: &Host,
    content_size: (u32, u32),
    tab: &mut DesktopTab,
    url_hashes: &mut BTreeMap<String, ContentHash>,
    raw_url: &str,
    record_nav: bool,
    known_hash: Option<ContentHash>,
) {
    let egress = host.session_egress_mode(tab.session);
    if egress == wasos_protocol::EgressMode::Airgap {
        fail_url_load(
            host,
            tab,
            record_nav,
            "MODO AISLADO: salida de red y navegacion bloqueadas".to_owned(),
        );
        return;
    }
    let Ok(parsed) = NetUrl::parse_https_or_loopback_http(raw_url) else {
        fail_url_load(
            host,
            tab,
            record_nav,
            "BLOQUEADO: usa https:// o http://localhost".to_owned(),
        );
        return;
    };
    if egress == wasos_protocol::EgressMode::LoopbackOnly
        && !(parsed.is_plain_loopback() && wasos_protocol::is_strict_loopback_host(parsed.host()))
    {
        fail_url_load(
            host,
            tab,
            record_nav,
            "MODO SOLO LOCAL: solo se permite 127.0.0.1 (pulsa Ctrl+E para cambiar modo)"
                .to_owned(),
        );
        return;
    }
    let addr = match resolve_target(&parsed) {
        Ok(a) => a,
        Err(err) => {
            fail_url_load(host, tab, record_nav, format!("BLOQUEADO: {err:?}"));
            return;
        }
    };
    finish_url_load(
        host,
        content_size,
        tab,
        url_hashes,
        raw_url,
        record_nav,
        known_hash,
        &parsed,
        addr,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_url_load(
    host: &Host,
    content_size: (u32, u32),
    tab: &mut DesktopTab,
    url_hashes: &mut BTreeMap<String, ContentHash>,
    raw_url: &str,
    record_nav: bool,
    known_hash: Option<ContentHash>,
    parsed: &NetUrl,
    addr: SocketAddr,
    downloaded: Option<Result<wasos_protocol::DownloadResult, wasos_protocol::HttpsError>>,
) {
    let (init_w, init_h) = clamp_content_size(content_size.0, content_size.1);
    if !record_nav {
        // En Back/Forward/Reload la generación ya es la actual: liberar la instancia y
        // sesión GPU previa antes de ejecutar `wasos_init` para no agotar cuotas ni
        // dejar recursos/buffers del documento anterior.
        if let Some(prev) = tab.instance.take() {
            let _ = host.destroy_abi_app(tab.session, prev);
        }
        host.close_gpu_session(tab.session);
        let (sw, sh) = host
            .surface_dimensions(tab.session, tab.surface)
            .unwrap_or((1, 1));
        reset_tab_surface(host, tab, sw, sh);
        tab.has_gpu_scene = false;
        tab.gpu_scene_dirty = false;
    }
    let res = host.load_wasm_inner(
        tab.session,
        addr,
        raw_url,
        init_w,
        init_h,
        known_hash,
        tab.instance,
        record_nav,
        downloaded,
    );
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
            tab.ram_used_bytes = 0;
            tab.instance = Some(loaded.instance);
            tab.origin = loaded.origin;
            if tab.label == "Nueva" {
                tab.label = parsed.host().to_owned();
            }
            tab.url = raw_url.to_owned();
            tab.suspended = false;
            tab.badge = format!("{kind}·{tag} {}", short_hash(&loaded.hash));
            tab.alert = None;
            reset_tab_surface(host, tab, init_w, init_h);
            tab.pending_resize = Some((init_w, init_h));
            tab.gpu_faults = 0;
            tab.gpu_halted = false;
            tab.has_gpu_scene = false;
            tab.gpu_scene_dirty = false;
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
            fail_url_load(
                host,
                tab,
                record_nav,
                format!("SIN CONEXION / BLOQUEADO: {err:?}"),
            );
        }
    }
}

pub(super) fn poll_active_native_pick(
    host: &Host,
    tabs: &mut [DesktopTab],
    active_pick: &mut Option<ActiveNativePick>,
    host_dialog: bool,
    address_editing: bool,
    pending_confirm: &Option<super::PendingHostConfirm>,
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
            let res = match req.kind {
                wasos_protocol::FilePickKind::Dir => host.complete_native_picked_dir(
                    req.request_id,
                    req.session,
                    req.instance,
                    nav_gen,
                    &selected_path,
                    req.rights,
                ),
                wasos_protocol::FilePickKind::File => host.complete_native_picked_file(
                    req.request_id,
                    req.session,
                    req.instance,
                    nav_gen,
                    &selected_path,
                    req.rights,
                ),
            };
            match res {
                Ok(()) => {
                    eprintln!("wasos-picker: solicitud #{} aceptada", req.request_id.0);
                }
                Err(err) => {
                    let _ = host.cancel_picked_file(req.request_id, req.session, req.instance);
                    if let Some(tab) = tabs.iter_mut().find(|t| t.session == req.session) {
                        let label = if req.kind == wasos_protocol::FilePickKind::Dir {
                            "CARPETA RECHAZADA"
                        } else {
                            "ARCHIVO RECHAZADO"
                        };
                        tab.alert = Some(format!("{label}: {err:?}"));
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

pub(super) fn open_desktop_tab(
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
        frame_gen: 0,
        origin,
        label,
        url,
        badge: "VACIO".to_owned(),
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
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DroppedWasmOutcome {
    Opened(usize),
    NeedsHeavyProfile { path: String, reason: String },
}

/// Abre un archivo `.wasm` soltado en la ventana en una pestaña nueva aislada,
/// sin conceder acceso a la carpeta de origen ni aceptar enlaces, carpetas o no-`.wasm`.
/// Si supera la cuota estándar (`8 MiB`) pero entra en el perfil pesado (`32 MiB`),
/// solicita consentimiento explícito antes de abrir la pestaña.
pub(super) fn open_dropped_wasm_tab(
    host: &Host,
    cfg: DisplayConfig,
    content_size: (u32, u32),
    tabs: &mut Vec<DesktopTab>,
    active_idx: &mut usize,
    raw_path: &str,
) -> Result<DroppedWasmOutcome, String> {
    let validated = wasos_display::validate_dropped_wasm_path(raw_path)
        .map_err(|_| "DROP RECHAZADO: solo se admiten archivos .wasm locales".to_owned())?;
    let path = std::path::Path::new(&validated);
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| format!("DROP RECHAZADO: no se pudo acceder a {}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(
            "DROP RECHAZADO: debe ser un archivo regular (sin enlaces ni carpetas)".to_owned(),
        );
    }
    let default_max = wasos_protocol::AbiLimits::default().max_module_bytes as u64;
    let heavy_max = wasos_protocol::AbiLimits::heavy_app_profile().max_module_bytes as u64;
    if meta.len() > heavy_max {
        return Err(format!(
            "DROP RECHAZADO: el modulo pesa {:.2} MiB (limite maximo {} MiB)",
            meta.len() as f64 / (1024.0 * 1024.0),
            heavy_max / (1024 * 1024)
        ));
    }
    if meta.len() > default_max {
        return Ok(DroppedWasmOutcome::NeedsHeavyProfile {
            path: validated,
            reason: format!(
                "el modulo pesa {:.2} MiB (limite estandar {} MiB)",
                meta.len() as f64 / (1024.0 * 1024.0),
                default_max / (1024 * 1024)
            ),
        });
    }
    let origin = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| VerifiedOrigin::local(n).ok())
        .unwrap_or_else(|| VerifiedOrigin::local("app.wasm").unwrap());
    let mut new_tab = open_desktop_tab(host, cfg, origin, "Local".to_owned(), String::new())?;
    load_local_into_tab(host, content_size, &mut new_tab, &validated);
    if new_tab.instance.is_none() {
        let err = new_tab
            .alert
            .take()
            .unwrap_or_else(|| "DROP RECHAZADO: modulo .wasm invalido".to_owned());
        let _ = host.close_tab(new_tab.tab);
        return Err(err);
    }
    tabs.push(new_tab);
    let idx = tabs.len() - 1;
    *active_idx = idx;
    let _ = host.activate_tab(tabs[idx].tab);
    Ok(DroppedWasmOutcome::Opened(idx))
}

/// Abre una pestaña aislada tras aceptar explícitamente el perfil pesado para un `.wasm` soltado.
pub(super) fn open_dropped_wasm_heavy_tab(
    host: &Host,
    cfg: DisplayConfig,
    content_size: (u32, u32),
    tabs: &mut Vec<DesktopTab>,
    active_idx: &mut usize,
    mem_budget: &mut wasos_protocol::MultiTabMemoryBudget,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
    validated_path: &str,
) -> Result<usize, String> {
    let path = std::path::Path::new(validated_path);
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| format!("DROP RECHAZADO: no se pudo acceder a {}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(
            "DROP RECHAZADO: debe ser un archivo regular (sin enlaces ni carpetas)".to_owned(),
        );
    }
    let heavy_max = wasos_protocol::AbiLimits::heavy_app_profile().max_module_bytes as u64;
    if meta.len() > heavy_max {
        return Err(format!(
            "DROP RECHAZADO: el modulo pesa {:.2} MiB (limite maximo {} MiB)",
            meta.len() as f64 / (1024.0 * 1024.0),
            heavy_max / (1024 * 1024)
        ));
    }
    let origin = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| VerifiedOrigin::local(n).ok())
        .unwrap_or_else(|| VerifiedOrigin::local("app.wasm").unwrap());
    let prev_idx = *active_idx;
    let new_tab = open_desktop_tab(host, cfg, origin, "Local".to_owned(), String::new())?;
    tabs.push(new_tab);
    let idx = tabs.len() - 1;
    *active_idx = idx;
    let _ = super::try_confirm_heavy_profile_with_budget(
        host,
        tabs,
        idx,
        mem_budget,
        bg_scheduler,
        |tab| load_local_into_tab(host, content_size, tab, validated_path),
    );
    if tabs[idx].instance.is_none() {
        let err = tabs[idx]
            .alert
            .take()
            .unwrap_or_else(|| "DROP RECHAZADO: no se pudo cargar el modulo pesado".to_owned());
        if let Some(failed) = tabs.pop() {
            let _ = host.close_tab(failed.tab);
        }
        *active_idx = prev_idx.min(tabs.len().saturating_sub(1));
        if let Some(cur) = tabs.get(*active_idx) {
            let _ = host.activate_tab(cur.tab);
        }
        return Err(err);
    }
    let _ = host.activate_tab(tabs[idx].tab);
    Ok(idx)
}
