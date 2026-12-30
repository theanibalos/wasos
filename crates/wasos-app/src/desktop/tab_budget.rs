use crate::Host;
use wasos_protocol::{AbiError, VerifiedOrigin};

pub(super) struct ActiveNativePick {
    pub(super) request: wasos_protocol::FilePickRequest,
    pub(super) dialog: wasos_display::NativeFileDialogHandle,
}

pub(super) struct DesktopTab {
    pub(super) tab: wasos_protocol::TabId,
    pub(super) session: wasos_protocol::SessionId,
    pub(super) surface: wasos_protocol::SurfaceId,
    pub(super) instance: Option<wasos_protocol::AbiInstanceId>,
    #[allow(dead_code)]
    pub(super) frame_gen: u64,
    pub(super) origin: VerifiedOrigin,
    pub(super) label: String,
    pub(super) url: String,
    pub(super) badge: String,
    pub(super) alert: Option<String>,
    pub(super) pending_resize: Option<(u32, u32)>,
    pub(super) gpu_faults: u8,
    pub(super) gpu_halted: bool,
    pub(super) has_gpu_scene: bool,
    pub(super) gpu_scene_dirty: bool,
    pub(super) heavy_profile: bool,
    pub(super) compute_gpu_enabled: bool,
    pub(super) suspended: bool,
    pub(super) ram_used_bytes: u64,
}

#[allow(dead_code)]
pub(super) fn tab_budget_ram_bytes(host: &Host, tab: &DesktopTab) -> usize {
    host.session_abi_limits(tab.session)
        .map(|l| l.max_memory_bytes)
        .unwrap_or(wasos_protocol::ABI_DEFAULT_MEMORY_BYTES)
}

pub(super) fn reclaim_paused_tab_slots(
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
pub(super) fn try_resume_suspended_tab_with_budget<F>(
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
pub(super) fn try_confirm_heavy_profile_with_budget<F>(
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
