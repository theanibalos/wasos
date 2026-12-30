use super::{DesktopTab, PendingHostConfirm, loader::is_web_url};
use crate::Host;
use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;
use wasos_protocol::{AbiError, AbiEvent, AbiEventKind, AbiFrameReport};

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PendingFrameTicket {
    pub(super) tab: wasos_protocol::TabId,
    pub(super) session: wasos_protocol::SessionId,
    pub(super) instance: wasos_protocol::AbiInstanceId,
    #[allow(dead_code)]
    pub(super) frame_gen: u64,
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
pub(super) struct TabFrameQueue {
    slots: BTreeMap<u64, PendingFrameSlot>,
}

#[allow(dead_code)]
impl TabFrameQueue {
    pub(super) fn submit(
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

    pub(super) fn is_pending(&self, tab: wasos_protocol::TabId) -> bool {
        self.slots.contains_key(&tab.0)
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.slots.is_empty()
    }

    pub(super) fn cancel(&mut self, tab: wasos_protocol::TabId) {
        self.slots.remove(&tab.0);
    }

    pub(super) fn poll_for_tab(
        &mut self,
        tab: &DesktopTab,
    ) -> Option<Result<AbiFrameReport, AbiError>> {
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

pub(super) enum TabFrameOutcome {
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

pub(super) fn step_active_tab_frame(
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
pub(super) fn record_tab_gpu_fault(tab: &mut DesktopTab, fallback_msg: Option<String>) -> bool {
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
pub(super) fn defer_background(stepped: bool, elapsed: std::time::Duration) -> bool {
    stepped && elapsed >= std::time::Duration::from_millis(3)
}

// Descontar del periodo tanto el trabajo de fondo como la espera de presentación.
pub(super) fn frame_delay_ms(hz: f32, elapsed_us: u64) -> u32 {
    if !(1.0..=1000.0).contains(&hz) {
        return 4;
    }
    let period_us = (1_000_000.0 / f64::from(hz)) as u64;
    (period_us.saturating_sub(elapsed_us) / 1000).min(4) as u32
}

#[derive(Default)]
pub(super) struct FrameClock {
    deadline: u64,
    period: u64,
}

impl FrameClock {
    pub(super) fn wait_ns(&mut self, hz: f32, start: u64, now: u64) -> u64 {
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
pub(super) struct FrameStats {
    pub(super) last: Option<std::time::Instant>,
    intervals: Vec<u64>,
    present_us: u64,
    guest_us: u64,
    pub(super) input_us: u64,
    pub(super) before_gpu_us: u64,
    pub(super) render_us: u64,
}

impl FrameStats {
    pub(super) fn sample(
        &mut self,
        start: std::time::Instant,
        guest: u64,
        present: u64,
        dmabuf: bool,
    ) {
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

pub(super) fn can_wait_for_input(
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
