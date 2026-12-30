mod gpu_menu;
mod loader;
#[cfg(test)]
mod tests;

use loader::{
    DEFAULT_DOCKER_INDEX, DroppedWasmOutcome, EMBEDDED_WELCOME_WASM, clamp_content_size,
    format_entry_url, is_web_url, load_local_into_tab, load_url_into_tab, open_desktop_tab,
    open_dropped_wasm_heavy_tab, open_dropped_wasm_tab, poll_active_native_pick,
};

use crate::Host;
use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;
use wasos_protocol::{AbiError, AbiEvent, AbiEventKind, AbiFrameReport, VerifiedOrigin};

enum PendingHostConfirm {
    ExternalNav(String),
    LocalPort(u16),
    PurgeAotCache,
    ChangeGpu(gpu_menu::Choice),
    HeavyProfile {
        target: String,
        is_url: bool,
        open_new_tab: bool,
        reason: String,
    },
}

struct ActiveLoadingJob {
    target_path: String,
    file_name: String,
    size_bytes: u64,
    wasm_bytes: Vec<u8>,
    started_at: std::time::Instant,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<Result<Vec<u8>, AbiError>>,
}

fn default_aot_cache_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".cache"))
        })
        .map(|root| root.join("wasos").join("aot"))
}

fn default_aot_key_path() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local").join("state"))
        })
        .map(|root| root.join("wasos").join("aot.key"))
}

#[cfg(test)]
pub(super) fn enable_default_aot_cache_at(
    host: &Host,
    aot_dir: &std::path::Path,
    purge: bool,
    disable: bool,
) -> bool {
    enable_default_aot_cache_with_key_at(host, aot_dir, None, purge, disable)
}

pub(super) fn enable_default_aot_cache_with_key_at(
    host: &Host,
    aot_dir: &std::path::Path,
    key_path: Option<&std::path::Path>,
    purge: bool,
    disable: bool,
) -> bool {
    let open = |host: &Host| match key_path {
        Some(key) => {
            host.enable_aot_cache_with_key(aot_dir, key, wasos_protocol::AotCacheLimits::default())
        }
        None => host.enable_aot_cache(aot_dir, wasos_protocol::AotCacheLimits::default()),
    };
    if purge {
        if aot_dir.exists() && open(host).is_ok() {
            let _ = host.clear_aot_cache();
        }
        if disable {
            let _ = host.disable_aot_cache();
            return false;
        }
    }
    if disable {
        return false;
    }
    open(host).is_ok()
}

fn enable_default_aot_cache(host: &Host) {
    let purge = std::env::var_os("WASOS_PURGE_AOT_CACHE").is_some_and(|v| v == "1");
    let disable = std::env::var_os("WASOS_NO_AOT_CACHE").is_some_and(|v| v == "1");
    if let Some(aot_dir) = default_aot_cache_dir() {
        let key_path = default_aot_key_path();
        let _ = enable_default_aot_cache_with_key_at(
            host,
            &aot_dir,
            key_path.as_deref(),
            purge,
            disable,
        );
    }
}

fn start_heavy_loading_job(
    host: &Host,
    target_path: &str,
    cfg: wasos_protocol::DisplayConfig,
    csize: (u32, u32),
    tabs: &mut Vec<DesktopTab>,
    active_idx: &mut usize,
    mem_budget: &mut wasos_protocol::MultiTabMemoryBudget,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
) -> Option<ActiveLoadingJob> {
    let path = std::path::Path::new(target_path);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("app.wasm")
        .to_owned();
    let wasm_bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => {
            tabs[*active_idx].alert = Some(format!("ERROR LEYENDO {}", path.display()));
            return None;
        }
    };
    let heavy_limits = wasos_protocol::AbiLimits::heavy_app_profile();
    // Si ya está en caché AOT, abrir de inmediato sin mostrar barra de compilación.
    if host.has_aot_artifact(&wasm_bytes, Some(heavy_limits)) {
        if let Err(msg) = open_dropped_wasm_heavy_tab(
            host,
            cfg,
            csize,
            tabs,
            active_idx,
            mem_budget,
            bg_scheduler,
            target_path,
        ) {
            tabs[*active_idx].alert = Some(msg);
        }
        return None;
    }
    let size_bytes = wasm_bytes.len() as u64;
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_thread = std::sync::Arc::clone(&cancel);
    let program = super::abi::abi_child_binary();
    let bytes_for_thread = wasm_bytes.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let res = wasos_worker::precompile_aot_in_child_cancellable(
            &program,
            heavy_limits,
            &bytes_for_thread,
            std::time::Duration::from_secs(180),
            &cancel_thread,
        );
        let _ = tx.send(res);
    });
    Some(ActiveLoadingJob {
        target_path: target_path.to_owned(),
        file_name,
        size_bytes,
        wasm_bytes,
        started_at: std::time::Instant::now(),
        cancel,
        rx,
    })
}

fn build_confirm_modal_spec(
    confirm: &PendingHostConfirm,
    origin_url: &str,
) -> wasos_display::ConfirmModalSpec {
    match confirm {
        PendingHostConfirm::ExternalNav(target_url) => wasos_display::ConfirmModalSpec {
            badge: "NAVEGACIÓN EXTERNA".to_owned(),
            title: "¿Abrir enlace externo?".to_owned(),
            subtitle: target_url.clone(),
            body: "La aplicación solicita navegar a otro origen. El nuevo origen iniciará sin los permisos de esta pestaña.".to_owned(),
            accept_label: "Abrir".to_owned(),
            deny_label: "Cancelar".to_owned(),
            accent: wasos_display::ModalAccent::Blue,
        },
        PendingHostConfirm::LocalPort(port) => wasos_display::ConfirmModalSpec {
            badge: "RED LOCAL".to_owned(),
            title: "¿Autorizar servicio local?".to_owned(),
            subtitle: format!("127.0.0.1:{port}  (desde {origin_url})"),
            body: "Esta pestaña pasará a MODO LOCAL (internet bloqueado, solo loopback 127.0.0.1). El modo se mantiene hasta que pulses Ctrl+E.".to_owned(),
            accept_label: "Autorizar".to_owned(),
            deny_label: "Rechazar".to_owned(),
            accent: wasos_display::ModalAccent::Amber,
        },
        PendingHostConfirm::ChangeGpu(choice) => wasos_display::ConfirmModalSpec {
            badge: "GPU DEL HOST".into(),
            title: "¿Reiniciar WasOS?".into(),
            subtitle: choice.label.clone(),
            body: "Se cerrarán todas las pestañas y se abrirá la página de inicio. Guarda tu trabajo antes de continuar. La selección dura hasta cerrar WasOS.".into(),
            accept_label: "Reiniciar".into(),
            deny_label: "Cancelar".into(),
            accent: wasos_display::ModalAccent::Amber,
        },
        PendingHostConfirm::PurgeAotCache => wasos_display::ConfirmModalSpec {
            badge: "CACHE AOT".to_owned(),
            title: "¿Purgar caché AOT en disco?".to_owned(),
            subtitle: default_aot_cache_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "~/.cache/wasos/aot".to_owned()),
            body: "Se eliminarán todos los artefactos .cwasm compilados para liberar espacio y borrar el historial local de módulos pesados. No borra archivos ni datos guardados.".to_owned(),
            accept_label: "Purgar".to_owned(),
            deny_label: "Cancelar".to_owned(),
            accent: wasos_display::ModalAccent::Red,
        },
        PendingHostConfirm::HeavyProfile {
            target,
            open_new_tab,
            reason,
            ..
        } => {
            let subtitle = if *open_new_tab {
                std::path::Path::new(target)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(target.as_str())
                    .to_owned()
            } else {
                origin_url.to_owned()
            };
            wasos_display::ConfirmModalSpec {
                badge: "PERFIL PESADO".to_owned(),
                title: "¿Activar perfil de alto consumo?".to_owned(),
                subtitle,
                body: format!(
                    "{reason}. Se ampliará la cuota de esta pestaña a 256 MiB de RAM y 32 MiB de módulo Wasm."
                ),
                accept_label: "Activar".to_owned(),
                deny_label: "Mantener estándar".to_owned(),
                accent: wasos_display::ModalAccent::Amber,
            }
        }
    }
}

fn is_network_block_alert(alert: Option<&str>) -> bool {
    alert.is_some_and(|a| {
        a.contains("MODO SOLO LOCAL") || a.contains("MODO AISLADO") || a.contains("MODO ESTANCO")
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastActionKind {
    AllowNetwork,
    Reload,
    Unmute,
}

fn classify_alert_toast(alert: &str) -> (wasos_display::ToastSpec, Option<ToastActionKind>) {
    let upper = alert.to_ascii_uppercase();
    if is_network_block_alert(Some(alert)) {
        return (
            wasos_display::ToastSpec {
                severity: wasos_display::ToastSeverity::Warning,
                message: alert.to_owned(),
                action_label: Some("RED OK".to_owned()),
                persistent: true,
            },
            Some(ToastActionKind::AllowNetwork),
        );
    }
    if upper.contains("AUDIO MUTEADO") {
        return (
            wasos_display::ToastSpec {
                severity: wasos_display::ToastSeverity::Info,
                message: alert.to_owned(),
                action_label: Some("Activar".to_owned()),
                persistent: false,
            },
            Some(ToastActionKind::Unmute),
        );
    }
    if upper.contains("ERROR")
        || upper.contains("BLOQUEADO")
        || upper.contains("RECHAZADO")
        || upper.contains("DETENIDA")
        || upper.contains("AGOTADO")
    {
        let reload =
            upper.contains("RECARGA") || upper.contains("DETENIDA") || upper.contains("FRAME");
        return (
            wasos_display::ToastSpec {
                severity: wasos_display::ToastSeverity::Error,
                message: alert.to_owned(),
                action_label: reload.then(|| "Recargar".to_owned()),
                persistent: true,
            },
            reload.then_some(ToastActionKind::Reload),
        );
    }
    if upper.contains("AUTORIZADO")
        || upper.contains("PURGADA")
        || upper.contains("SEGUNDO PLANO ACTIVO")
    {
        return (
            wasos_display::ToastSpec {
                severity: wasos_display::ToastSeverity::Success,
                message: alert.to_owned(),
                action_label: None,
                persistent: false,
            },
            None,
        );
    }
    (
        wasos_display::ToastSpec {
            severity: wasos_display::ToastSeverity::Info,
            message: alert.to_owned(),
            action_label: None,
            persistent: false,
        },
        None,
    )
}

fn build_security_popover_spec(
    host: &Host,
    tab: &DesktopTab,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
) -> wasos_display::SecurityPopoverSpec {
    let connection_label = if tab.url.starts_with("https://") {
        "HTTPS verificado (TLS)".to_owned()
    } else if tab.url.starts_with("http://localhost") || tab.url.starts_with("http://127.0.0.1") {
        "HTTP local (loopback)".to_owned()
    } else if tab.url.is_empty() {
        "Pestaña vacía".to_owned()
    } else {
        "Archivo local aislado".to_owned()
    };
    let hash_short = tab
        .badge
        .split_whitespace()
        .last()
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_owned();
    let fs_grants = host.fs_stats().map_or(0, |s| s.active_grants);
    let wasi_lite_enabled = host
        .session_abi_limits(tab.session)
        .map(|l| l.wasi_lite_enabled())
        .unwrap_or(false);
    let aot_cache_enabled = !std::env::var_os("WASOS_NO_AOT_CACHE").is_some_and(|v| v == "1")
        && default_aot_cache_dir().is_some();
    wasos_display::SecurityPopoverSpec {
        origin_display: tab.origin.as_str().to_owned(),
        connection_label,
        hash_short,
        egress_mode: host.session_egress_mode(tab.session),
        background_pinned: bg_scheduler.is_pinned(tab.tab),
        local_ports: host.active_local_ports(tab.session),
        fs_grants,
        wasi_lite_enabled,
        compute_gpu_enabled: tab.compute_gpu_enabled,
        aot_cache_enabled,
        gpu_available: host.is_gpu_process(),
        gpu_rows: None,
    }
}

fn compose_sub_rect_over(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    ox: i32,
    oy: i32,
) {
    for sy in 0..src_h {
        let dy = oy + sy as i32;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        for sx in 0..src_w {
            let dx = ox + sx as i32;
            if dx < 0 || dx >= dst_w as i32 {
                continue;
            }
            let si = ((sy as usize) * (src_w as usize) + (sx as usize)) * 4;
            let sa = src[si + 3] as u32;
            if sa == 0 {
                continue;
            }
            let di = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
            if sa == 255 {
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                continue;
            }
            let inv = 255 - sa;
            dst[di] = ((src[si] as u32 * sa + dst[di] as u32 * inv + 127) / 255) as u8;
            dst[di + 1] = ((src[si + 1] as u32 * sa + dst[di + 1] as u32 * inv + 127) / 255) as u8;
            dst[di + 2] = ((src[si + 2] as u32 * sa + dst[di + 2] as u32 * inv + 127) / 255) as u8;
            dst[di + 3] = (sa + (dst[di + 3] as u32 * inv + 127) / 255).min(255) as u8;
        }
    }
}

struct ActiveNativePick {
    request: wasos_protocol::FilePickRequest,
    dialog: wasos_display::NativeFileDialogHandle,
}

struct DesktopTab {
    tab: wasos_protocol::TabId,
    session: wasos_protocol::SessionId,
    surface: wasos_protocol::SurfaceId,
    instance: Option<wasos_protocol::AbiInstanceId>,
    #[allow(dead_code)]
    frame_gen: u64,
    origin: VerifiedOrigin,
    label: String,
    url: String,
    badge: String,
    alert: Option<String>,
    pending_resize: Option<(u32, u32)>,
    gpu_faults: u8,
    gpu_halted: bool,
    has_gpu_scene: bool,
    gpu_scene_dirty: bool,
    heavy_profile: bool,
    compute_gpu_enabled: bool,
    suspended: bool,
}

#[allow(dead_code)]
fn tab_budget_ram_bytes(host: &Host, tab: &DesktopTab) -> usize {
    host.session_abi_limits(tab.session)
        .map(|l| l.max_memory_bytes)
        .unwrap_or(wasos_protocol::ABI_DEFAULT_MEMORY_BYTES)
}

fn reclaim_paused_tab_slots(
    host: &Host,
    tab: &DesktopTab,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
) {
    if bg_scheduler.policy() == wasos_protocol::BackgroundTabPolicy::Pause
        && !bg_scheduler.is_pinned(tab.tab)
        && let Some(inst) = tab.instance
    {
        let _ = host.reclaim_abi_app_shared_slots(tab.session, inst);
    }
}

fn suspend_desktop_tab(
    host: &Host,
    tab: &mut DesktopTab,
    budget: &mut wasos_protocol::MultiTabMemoryBudget,
) {
    if let Some(inst) = tab.instance.take() {
        let _ = host.destroy_abi_app(tab.session, inst);
    }
    host.close_gpu_session(tab.session);
    tab.has_gpu_scene = false;
    tab.gpu_scene_dirty = false;
    tab.pending_resize = None;
    tab.suspended = true;
    tab.badge = "SUSPENDIDA".to_owned();
    budget.remove(tab.tab);
}

#[allow(dead_code)]
fn enforce_tab_memory_budget(
    host: &Host,
    tabs: &mut [DesktopTab],
    budget: &mut wasos_protocol::MultiTabMemoryBudget,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
    active_tab: wasos_protocol::TabId,
    incoming_ram: usize,
    incoming_vram: usize,
) -> Result<Vec<wasos_protocol::TabId>, AbiError> {
    let victims = budget.plan_evictions(
        Some(active_tab),
        |id| bg_scheduler.is_pinned(id),
        incoming_ram,
        incoming_vram,
    )?;
    for victim_id in &victims {
        if let Some(tab) = tabs.iter_mut().find(|t| t.tab == *victim_id) {
            suspend_desktop_tab(host, tab, budget);
        }
    }
    Ok(victims)
}

#[allow(dead_code)]
fn try_resume_suspended_tab_with_budget<F>(
    host: &Host,
    tabs: &mut [DesktopTab],
    active_idx: usize,
    mem_budget: &mut wasos_protocol::MultiTabMemoryBudget,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
    loader: F,
) -> Result<Vec<wasos_protocol::TabId>, AbiError>
where
    F: FnOnce(&mut DesktopTab),
{
    let target_id = tabs[active_idx].tab;
    let incoming_ram = tab_budget_ram_bytes(host, &tabs[active_idx]);
    let victims = match enforce_tab_memory_budget(
        host,
        tabs,
        mem_budget,
        bg_scheduler,
        target_id,
        incoming_ram,
        0,
    ) {
        Ok(v) => v,
        Err(err) => {
            let limits = host
                .session_abi_limits(tabs[active_idx].session)
                .unwrap_or_default();
            tabs[active_idx].alert = Some(format!(
                "PRESUPUESTO DE MEMORIA AGOTADO: {}",
                err.diagnostic_es(&limits)
            ));
            return Err(err);
        }
    };
    loader(&mut tabs[active_idx]);
    if tabs[active_idx].instance.is_some() {
        mem_budget.record(target_id, incoming_ram, 0);
    }
    Ok(victims)
}

#[allow(dead_code)]
fn try_confirm_heavy_profile_with_budget<F>(
    host: &Host,
    tabs: &mut [DesktopTab],
    active_idx: usize,
    mem_budget: &mut wasos_protocol::MultiTabMemoryBudget,
    bg_scheduler: &wasos_protocol::BackgroundTabScheduler,
    loader: F,
) -> Result<Vec<wasos_protocol::TabId>, AbiError>
where
    F: FnOnce(&mut DesktopTab),
{
    let sid = tabs[active_idx].session;
    let tid = tabs[active_idx].tab;
    if let Err(err) = host.session_abi_limits(sid) {
        tabs[active_idx].alert = Some(format!("NO SE PUDO ACTIVAR PERFIL PESADO: {err:?}"));
        return Err(err);
    }
    let heavy_limits = wasos_protocol::AbiLimits::heavy_app_profile();
    let incoming_vram = host.gpu_session_vram_bytes(sid).unwrap_or(0);
    let victims = match enforce_tab_memory_budget(
        host,
        tabs,
        mem_budget,
        bg_scheduler,
        tid,
        heavy_limits.max_memory_bytes,
        incoming_vram,
    ) {
        Ok(v) => v,
        Err(err) => {
            tabs[active_idx].alert = Some(format!(
                "PRESUPUESTO DE MEMORIA AGOTADO PARA PERFIL PESADO: {}",
                err.diagnostic_es(&heavy_limits)
            ));
            return Err(err);
        }
    };
    let limits = match host.grant_session_heavy_profile(sid, None) {
        Ok(l) => l,
        Err(err) => {
            tabs[active_idx].alert = Some(format!("NO SE PUDO ACTIVAR PERFIL PESADO: {err:?}"));
            return Err(err);
        }
    };
    tabs[active_idx].heavy_profile = true;
    loader(&mut tabs[active_idx]);
    if tabs[active_idx].instance.is_some() {
        mem_budget.record(tid, limits.max_memory_bytes, incoming_vram);
    }
    Ok(victims)
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingFrameTicket {
    tab: wasos_protocol::TabId,
    session: wasos_protocol::SessionId,
    instance: wasos_protocol::AbiInstanceId,
    #[allow(dead_code)]
    frame_gen: u64,
}

#[allow(dead_code)]
struct PendingFrameSlot {
    ticket: PendingFrameTicket,
    rx: Receiver<Result<AbiFrameReport, AbiError>>,
}

/// Cola acotada (máximo 1 frame en vuelo por `TabId`) que desacopla la espera del
/// subproceso hijo del bombeo SDL y descarta cualquier resultado tardío cuya
/// `(session, instance, frame_gen)` ya no coincida con la pestaña viva.
#[allow(dead_code)]
#[derive(Default)]
struct TabFrameQueue {
    slots: BTreeMap<u64, PendingFrameSlot>,
}

#[allow(dead_code)]
impl TabFrameQueue {
    fn submit(
        &mut self,
        ticket: PendingFrameTicket,
        rx: Receiver<Result<AbiFrameReport, AbiError>>,
    ) -> bool {
        if self.slots.contains_key(&ticket.tab.0) {
            return false;
        }
        self.slots
            .insert(ticket.tab.0, PendingFrameSlot { ticket, rx });
        true
    }

    fn is_pending(&self, tab: wasos_protocol::TabId) -> bool {
        self.slots.contains_key(&tab.0)
    }

    fn has_pending(&self) -> bool {
        !self.slots.is_empty()
    }

    fn cancel(&mut self, tab: wasos_protocol::TabId) {
        self.slots.remove(&tab.0);
    }

    fn poll_for_tab(&mut self, tab: &DesktopTab) -> Option<Result<AbiFrameReport, AbiError>> {
        let slot = self.slots.get(&tab.tab.0)?;
        match slot.rx.try_recv() {
            Ok(res) => {
                let slot = self.slots.remove(&tab.tab.0)?;
                if slot.ticket.session == tab.session
                    && tab.instance == Some(slot.ticket.instance)
                    && slot.ticket.frame_gen == tab.frame_gen
                {
                    Some(res)
                } else {
                    None
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let slot = self.slots.remove(&tab.tab.0)?;
                if slot.ticket.session == tab.session
                    && tab.instance == Some(slot.ticket.instance)
                    && slot.ticket.frame_gen == tab.frame_gen
                {
                    Some(Err(AbiError::ExecutionFailed))
                } else {
                    None
                }
            }
        }
    }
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
    pending_confirm: &mut Option<PendingHostConfirm>,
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
            tab.has_gpu_scene = false;
            tab.gpu_scene_dirty = false;
            tab.badge = "ERROR".to_owned();
            let limits = host.session_abi_limits(tab.session).unwrap_or_default();
            let detail = err.diagnostic_es(&limits);
            eprintln!("[wasos-desktop] ERROR EN FRAME ({}): {detail}", tab.url);
            tab.alert = Some(format!(
                "ERROR EN FRAME: {detail} (R recargar, Ctrl+W cerrar)"
            ));
            if !tab.heavy_profile
                && matches!(
                    err,
                    AbiError::ExecutionFailed
                        | AbiError::MemoryOutOfBounds
                        | AbiError::InvalidModule
                        | AbiError::Timeout
                )
                && !tab.url.is_empty()
                && pending_confirm.is_none()
            {
                *pending_confirm = Some(PendingHostConfirm::HeavyProfile {
                    target: tab.url.clone(),
                    is_url: is_web_url(&tab.url),
                    open_new_tab: false,
                    reason: detail,
                });
            }
            let cleared_confirm = pending_confirm.take().is_some();
            TabFrameOutcome::TabFailed { cleared_confirm }
        }
    }
}

// Solo se consulta después de presentar. La marca no concede capacidades ni cambia cuotas.
fn record_tab_gpu_fault(tab: &mut DesktopTab, fallback_msg: Option<String>) -> bool {
    tab.gpu_faults = tab.gpu_faults.saturating_add(1);
    if tab.gpu_faults >= 2 {
        tab.gpu_halted = true;
        tab.has_gpu_scene = false;
        tab.gpu_scene_dirty = false;
        tab.alert = Some("FALLO REPETIDO DE GPU · PESTAÑA DETENIDA (PULSA RECARGAR)".to_owned());
        true
    } else {
        if let Some(msg) = fallback_msg {
            tab.alert = Some(msg);
        }
        false
    }
}

// Después de un turno garantizado, ceder al primer plano al consumir 3 ms.
// El siguiente recorrido empieza por la primera pestaña aplazada.
fn defer_background(stepped: bool, elapsed: std::time::Duration) -> bool {
    stepped && elapsed >= std::time::Duration::from_millis(3)
}

// Descontar del periodo tanto el trabajo de fondo como la espera de presentación.
fn frame_delay_ms(hz: f32, elapsed_us: u64) -> u32 {
    if !(1.0..=1000.0).contains(&hz) {
        return 4;
    }
    let period_us = (1_000_000.0 / f64::from(hz)) as u64;
    (period_us.saturating_sub(elapsed_us) / 1000).min(4) as u32
}

#[derive(Default)]
struct FrameClock {
    deadline: u64,
    period: u64,
}

impl FrameClock {
    fn wait_ns(&mut self, hz: f32, start: u64, now: u64) -> u64 {
        let hz = if (20.0..=500.0).contains(&hz) {
            hz
        } else {
            60.0
        };
        let period = (1e9 / f64::from(hz)).round() as u64;
        // Conservar la fase al despertar tarde, sin acumular deuda tras una pausa.
        if self.period != period || start.abs_diff(self.deadline) >= period {
            self.deadline = start;
            self.period = period;
        }
        self.deadline = self.deadline.saturating_add(period);
        let wait = self.deadline.saturating_sub(now);
        if wait == 0 {
            self.deadline = now;
        }
        wait.min(period)
    }
}

#[derive(Default)]
struct FrameStats {
    last: Option<std::time::Instant>,
    intervals: Vec<u64>,
    present_us: u64,
    guest_us: u64,
    input_us: u64,
    before_gpu_us: u64,
    render_us: u64,
}

impl FrameStats {
    fn sample(&mut self, start: std::time::Instant, guest: u64, present: u64, dmabuf: bool) {
        let Some(last) = self.last.replace(start) else {
            return;
        };
        self.intervals
            .push(start.duration_since(last).as_micros() as u64);
        self.present_us += present;
        self.guest_us += guest;
        if self.intervals.len() == 120 {
            self.intervals.sort_unstable();
            let elapsed = self.intervals.iter().sum::<u64>().max(1);
            eprintln!(
                "wasos-frame fps={:.2} p95_us={} max_us={} guest_avg_us={} present_avg_us={} input_avg_us={} before_gpu_avg_us={} render_avg_us={} dmabuf={dmabuf}",
                120e6 / elapsed as f64,
                self.intervals[113],
                self.intervals[119],
                self.guest_us / 120,
                self.present_us / 120,
                self.input_us / 120,
                self.before_gpu_us / 120,
                self.render_us / 120
            );
            self.intervals.clear();
            self.present_us = 0;
            self.guest_us = 0;
            self.input_us = 0;
            self.before_gpu_us = 0;
            self.render_us = 0;
        }
    }
}

fn can_wait_for_input(
    host: &Host,
    on_demand: bool,
    picker_open: bool,
    has_bg_pinned: bool,
) -> bool {
    on_demand
        && !picker_open
        && !has_bg_pinned
        && !host
            .audio_stats()
            .is_ok_and(|stats| stats.buffered_bytes > 0)
        && host.media_playback_stats().active_playbacks == 0
}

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
    let mut gpu_menu: Option<gpu_menu::Menu> = None;
    let mut toast_expire_at_ms: Option<u64> = None;
    let mut last_alert_for_toast: Option<String> = None;
    let mut last_toast_action: Option<ToastActionKind> = None;
    let mut address_editor = wasos_display::AddressEditor::new();
    let mut pending_confirm: Option<PendingHostConfirm> = None;
    let mut loading_job: Option<ActiveLoadingJob> = None;
    let mut active_pick: Option<ActiveNativePick> = None;
    enable_default_aot_cache(&host);
    let mut last_opened_pick_id: Option<wasos_protocol::FilePickRequestId> = None;
    let mut active_ime_composing = false;
    let mut aot_flash_until_ms: Option<u64> = None;
    let mut last_badge_for_flash = String::new();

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
                    if address_editing
                        || active_pick.is_some()
                        || pending_confirm.is_some()
                        || loading_job.is_some()
                    {
                        continue;
                    }
                    gpu_menu = None;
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
                            Ok(_) => {
                                active_tab.compute_gpu_enabled = true;
                                active_tab.alert = Some(
                                    "GPU COMPUTE ACTIVO (256 MiB/buf, hasta 16 GiB VRAM, Ctrl+Shift+G)"
                                        .to_owned(),
                                );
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
                DisplayEvent::OpenGpuMenu => {
                    if gpu_process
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
                                let csize = window.content_size();
                                let prev_origin = tabs[active_idx].origin.clone();
                                load_url_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &mut url_hashes,
                                    &target_url,
                                    true,
                                    known,
                                );
                                if tabs[active_idx].origin != prev_origin {
                                    bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                                }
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
                                    if loading_job.is_some() {
                                        window.set_mouse_captured(false);
                                        let _ = host.enter_host_dialog();
                                    }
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

        if let Some(job) = loading_job.as_ref() {
            let elapsed_ms = job.started_at.elapsed().as_millis() as u64;
            let mib = job.size_bytes as f64 / (1024.0 * 1024.0);
            window.set_loading_modal(Some(wasos_display::LoadingModalSpec {
                badge: "CARGANDO".to_owned(),
                title: "Compilando modulo pesado...".to_owned(),
                subtitle: format!("{} ({mib:.2} MiB)", job.file_name),
                status: "Cranelift en sandbox aislado (la proxima apertura usara cache AOT)"
                    .to_owned(),
                elapsed_ms,
                progress: None,
            }));
        }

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
        } else if bg_scheduler.should_step(active_tab_id, true, now) {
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
                TabFrameOutcome::Stepped { inst, report } => {
                    active_stepped = true;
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
                                let csize = window.content_size();
                                let prev_origin = tabs[active_idx].origin.clone();
                                load_url_into_tab(
                                    &host,
                                    csize,
                                    &mut tabs[active_idx],
                                    &mut url_hashes,
                                    &target_url,
                                    true,
                                    known,
                                );
                                if tabs[active_idx].origin != prev_origin {
                                    bg_scheduler.set_pinned(tabs[active_idx].tab, false);
                                }
                                // No mezclar un frame anterior con la identidad del nuevo destino.
                                if tabs[active_idx].instance != Some(inst) {
                                    continue;
                                }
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

        let active = &tabs[active_idx];
        let mut tab_meta = Vec::with_capacity(tabs.len());
        let chrome_tabs: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let muted =
                    host.is_audio_session_muted(item.session) || host.is_audio_global_muted();
                let egress = host.session_egress_mode(item.session);
                let local_port_active = !host.active_local_ports(item.session).is_empty();
                tab_meta.push(wasos_display::TabMeta {
                    egress_mode: egress,
                    background_pinned: bg_scheduler.is_pinned(item.tab),
                    suspended: item.suspended,
                    muted,
                    local_port_active,
                });
                ChromeTabBarItem {
                    label: item.label.clone(),
                    active: idx == active_idx,
                }
            })
            .collect();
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
        let popover_spec = security_popover_open.then(|| {
            let mut spec = build_security_popover_spec(&host, active, &bg_scheduler);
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

        if active.badge.contains("HIT") && !last_badge_for_flash.contains("HIT") {
            aot_flash_until_ms = Some(now_ms + 320);
        }
        last_badge_for_flash = active.badge.clone();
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
            loading_progress: loading_job.as_ref().map(|j| {
                let cycle = ((j.started_at.elapsed().as_millis() % 1800) as f32) / 1800.0;
                0.15 + 0.70 * (0.5 - 0.5 * (cycle * 2.0 * std::f32::consts::PI).cos())
            }),
            aot_flash,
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
        let animating = window.is_animating(now_ms) || aot_flash > 0.01 || loading_job.is_some();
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
                pending_confirm.is_some() || loading_job.is_some(),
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
        let need_gpu_render = submitted
            || presented_2d
            || gpu_dirty
            || chrome_changed
            || media_advanced
            || loading_job.is_some();
        let chrome = (gpu_local && need_gpu_render).then(|| {
            wasos_display::render_chrome_rgba_with_ui(
                w,
                chrome_h,
                &chrome_tabs,
                &bar,
                &active_chrome_ui,
            )
        });
        let modal_rgba = if gpu_local {
            if let Some(spec) = modal_spec.as_ref() {
                Some(wasos_display::render_confirm_modal_rgba_focused(
                    w,
                    h - chrome_h,
                    spec,
                    &modal_ui,
                    window.focused_modal(),
                ))
            } else if let Some(job) = loading_job.as_ref() {
                let elapsed_ms = job.started_at.elapsed().as_millis() as u64;
                let mib = job.size_bytes as f64 / (1024.0 * 1024.0);
                let spec = wasos_display::LoadingModalSpec {
                    badge: "CARGANDO".to_owned(),
                    title: "Compilando modulo pesado...".to_owned(),
                    subtitle: format!("{} ({mib:.2} MiB)", job.file_name),
                    status: "Cranelift en sandbox aislado (la proxima apertura usara cache AOT)"
                        .to_owned(),
                    elapsed_ms,
                    progress: None,
                };
                Some(wasos_display::render_loading_modal_rgba(
                    w,
                    h - chrome_h,
                    &spec,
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
            && (submitted || media_gpu || gpu_dirty)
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
                        chrome_height: logical_chrome_h,
                        scale: 1,
                    };
                    let dst = wasos_display::content_viewport(layout, win_w, win_h).map_or(
                        (0, logical_chrome_h, win_w, win_h - logical_chrome_h),
                        |v| (v.x, v.y, v.w, v.h),
                    );
                    Some((ow, oh, bytes.as_slice(), dst))
                } else {
                    let (cw, ch) =
                        clamp_content_size(win_w, win_h.saturating_sub(logical_chrome_h).max(1));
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
                                return std::process::ExitCode::FAILURE;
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
            }
        }
        if composited_process {
            // Frame ya compuesto por SDL3 con barra confiable encima.
            last_media_frames = media_gpu.then_some((active.session, media_frames));
            tabs[active_idx].gpu_scene_dirty = false;
            last_gpu_frame = Some(gpu_frame_key);
        } else if let Some(ref pixels) = chrome
            && (submitted || media_gpu || gpu_dirty)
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
            let overlay_buf = if presented_2d && active.instance.is_some() {
                host.surface_framebuffer(active.session, active.surface)
                    .ok()
                    .flatten()
            } else {
                None
            };
            let overlay = if let Some(ref modal) = modal_rgba {
                Some((
                    w,
                    h - chrome_h,
                    modal.as_slice(),
                    (0, chrome_h, w, h - chrome_h),
                ))
            } else if let Some(ref bytes) = overlay_buf {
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
                let (cw, ch) = clamp_content_size(w, h.saturating_sub(chrome_h).max(1));
                window.set_content_size(cw, ch);
                None
            };
            if let Err(err) =
                host.present_gpu_3d(active.session, w, h, chrome_h, pixels, scene_dst, overlay)
            {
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
                        return std::process::ExitCode::FAILURE;
                    }
                } else if let Err(err) = host.present_gpu_2d(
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
