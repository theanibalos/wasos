use super::{DesktopTab, default_aot_cache_dir, gpu_menu, loader::open_dropped_wasm_heavy_tab};
use crate::Host;
use std::sync::mpsc::Receiver;
use wasos_protocol::AbiError;

pub(super) enum PendingHostConfirm {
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

pub(super) struct ActiveLoadingJob {
    pub(super) target_path: String,
    pub(super) file_name: String,
    pub(super) size_bytes: u64,
    pub(super) wasm_bytes: Vec<u8>,
    pub(super) started_at: std::time::Instant,
    pub(super) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) rx: Receiver<Result<Vec<u8>, AbiError>>,
}

pub(super) fn start_heavy_loading_job(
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
    let program = super::super::abi::abi_child_binary();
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

pub(super) fn build_confirm_modal_spec(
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

pub(super) fn is_network_block_alert(alert: Option<&str>) -> bool {
    alert.is_some_and(|a| {
        a.contains("MODO SOLO LOCAL") || a.contains("MODO AISLADO") || a.contains("MODO ESTANCO")
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToastActionKind {
    AllowNetwork,
    Reload,
    Unmute,
}

pub(super) fn classify_alert_toast(
    alert: &str,
) -> (wasos_display::ToastSpec, Option<ToastActionKind>) {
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

pub(super) fn build_security_popover_spec(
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
    let block_cache_enabled = !std::env::var_os("WASOS_NO_BLOCK_CACHE").is_some_and(|v| v == "1")
        && host.blocks_disk_cache_stats().ok().flatten().is_some();
    let tab_ram_bytes = host
        .session_abi_limits(tab.session)
        .map(|l| l.max_memory_bytes as u64)
        .unwrap_or(wasos_protocol::ABI_DEFAULT_MEMORY_BYTES as u64);
    let tab_vram_bytes = host.gpu_session_vram_bytes(tab.session).unwrap_or(0) as u64;
    let origin_cache_bytes = if block_cache_enabled {
        host.blocks_disk_cache_origin_bytes(&tab.origin)
            .unwrap_or(0)
    } else {
        0
    };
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
        compute_gpu_vram_bytes: host.compute_gpu_session_vram_bytes(),
        aot_cache_enabled,
        block_cache_enabled,
        tab_ram_used_bytes: tab.ram_used_bytes,
        tab_ram_bytes,
        tab_vram_bytes,
        origin_cache_bytes,
        gpu_available: host.is_gpu_process(),
        network_available: host.network_panel_available(tab.session),
        network_rows: None,
        gpu_rows: None,
    }
}

pub(super) fn compose_sub_rect_over(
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
