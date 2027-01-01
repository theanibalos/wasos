//! Ejecutor asíncrono acotado de canales WebSocket RFC 6455 con backpressure real.

use crate::SystemDnsResolver;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wasos_protocol::{
    FetchDnsResolver, NavGeneration, SessionId, VerifiedOrigin, WsChannelId, WsError, WsLimits,
    WsMessage, WsOriginPolicy, WsPoll, WsStats, WsTransport, WsUrl,
};

const MAX_STALE_HISTORY: usize = 64;

struct ChannelBuffers {
    tx: VecDeque<WsMessage>,
    tx_bytes: usize,
    rx: VecDeque<WsMessage>,
    rx_bytes: usize,
    terminal: Option<WsError>,
}

impl ChannelBuffers {
    fn new() -> Self {
        Self {
            tx: VecDeque::new(),
            tx_bytes: 0,
            rx: VecDeque::new(),
            rx_bytes: 0,
            terminal: None,
        }
    }

    fn clear(&mut self) {
        self.tx.clear();
        self.tx_bytes = 0;
        self.rx.clear();
        self.rx_bytes = 0;
    }
}

struct ActiveChannel {
    owner: SessionId,
    origin: VerifiedOrigin,
    generation: NavGeneration,
    cancelled: Arc<AtomicBool>,
    buffers: Arc<Mutex<ChannelBuffers>>,
}

impl ActiveChannel {
    fn cancel_and_clear(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut buf) = self.buffers.lock() {
            buf.clear();
            buf.terminal.get_or_insert(WsError::Cancelled);
        }
    }
}

pub struct WsExecutor {
    limits: WsLimits,
    dns: crate::DnsSlots,
    next_id: u64,
    channels: BTreeMap<WsChannelId, ActiveChannel>,
    stale: VecDeque<(WsChannelId, SessionId)>,
    total_sent: u64,
    total_received: u64,
    total_failed: u64,
}

impl Default for WsExecutor {
    fn default() -> Self {
        Self::new(WsLimits::default())
    }
}

impl Drop for WsExecutor {
    fn drop(&mut self) {
        self.clear_all();
    }
}

impl WsExecutor {
    pub(super) fn active(&self, id: WsChannelId) -> bool {
        self.channels.contains_key(&id)
    }
    pub fn new(limits: WsLimits) -> Self {
        Self {
            limits,
            dns: Default::default(),
            next_id: 1,
            channels: BTreeMap::new(),
            stale: VecDeque::new(),
            total_sent: 0,
            total_received: 0,
            total_failed: 0,
        }
    }

    pub fn set_limits(&mut self, limits: WsLimits) -> Result<(), WsError> {
        let validated = WsLimits::new(
            limits.max_url_bytes,
            limits.max_message_bytes,
            limits.max_channels_per_session,
            limits.max_channels_total,
            limits.max_rx_queue_messages,
            limits.max_rx_queue_bytes,
            limits.max_tx_queue_messages,
            limits.max_tx_queue_bytes,
            limits.timeout_ms,
        )?;
        self.limits = validated;
        Ok(())
    }

    pub fn limits(&self) -> WsLimits {
        self.limits
    }

    pub fn stats(&self) -> WsStats {
        let mut rx_queued_bytes = 0usize;
        let mut tx_queued_bytes = 0usize;
        for ch in self.channels.values() {
            if let Ok(buf) = ch.buffers.lock() {
                rx_queued_bytes = rx_queued_bytes.saturating_add(buf.rx_bytes);
                tx_queued_bytes = tx_queued_bytes.saturating_add(buf.tx_bytes);
            }
        }
        WsStats {
            active_channels: self.channels.len(),
            rx_queued_bytes,
            tx_queued_bytes,
            total_sent: self.total_sent,
            total_received: self.total_received,
            total_failed: self.total_failed,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_ws(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        grants: &BTreeSet<(String, u16)>,
        url: WsUrl,
        resolver: Option<&dyn FetchDnsResolver>,
        transport: Arc<dyn WsTransport>,
    ) -> Result<WsChannelId, WsError> {
        self.open_ws_with_dns(
            session, origin, generation, grants, url, resolver, transport, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_ws_with_dns(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        grants: &BTreeSet<(String, u16)>,
        url: WsUrl,
        resolver: Option<&dyn FetchDnsResolver>,
        transport: Arc<dyn WsTransport>,
        deferred: Option<Arc<dyn FetchDnsResolver>>,
    ) -> Result<WsChannelId, WsError> {
        url.validate_len(&self.limits)?;
        if deferred.is_some() {
            WsOriginPolicy::authorize_public(&origin, &url)?;
        } else {
            WsOriginPolicy::authorize(&origin, grants, &url)?;
        }

        if self.channels.len() >= self.limits.max_channels_total {
            return Err(WsError::QuotaExceeded);
        }
        let session_count = self
            .channels
            .values()
            .filter(|ch| ch.owner == session)
            .count();
        if session_count >= self.limits.max_channels_per_session {
            return Err(WsError::QuotaExceeded);
        }

        let target = &url;
        let resolve = |origin: &VerifiedOrigin, target: &WsUrl, resolver: &dyn FetchDnsResolver| {
            let ips = match target.host().parse::<IpAddr>() {
                Ok(ip) => vec![ip],
                Err(_) => resolver
                    .resolve(target.host())
                    .map_err(|_| WsError::TransportFailed)?,
            };
            WsOriginPolicy::validate_resolved_ips(origin, target, &ips)?;
            Ok::<_, WsError>(SocketAddr::new(ips[0], target.port()))
        };
        let pin = if let Some(dns) = deferred
            && target.host().parse::<IpAddr>().is_err()
        {
            let slot = self
                .dns
                .reserve(
                    session,
                    self.limits.max_channels_total,
                    self.limits.max_channels_per_session,
                )
                .ok_or(WsError::QuotaExceeded)?;
            crate::Pin::Pending(dns, slot)
        } else {
            let addr = resolve(&origin, target, resolver.unwrap_or(&SystemDnsResolver))?;
            crate::Pin::Ready(addr)
        };

        let id = WsChannelId(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or(WsError::QuotaExceeded)?;

        let cancelled = Arc::new(AtomicBool::new(false));
        let buffers = Arc::new(Mutex::new(ChannelBuffers::new()));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_buffers = Arc::clone(&buffers);
        let limits = self.limits;

        std::thread::Builder::new()
            .name("wasos-ws".to_owned())
            .spawn(move || {
                if worker_cancelled.load(Ordering::Acquire) {
                    return;
                }
                let mut conn = match pin
                    .resolve(url.host(), url.port())
                    .map_err(|e| match e {
                        wasos_protocol::FetchError::BlockedDestination => {
                            WsError::BlockedDestination
                        }
                        _ => WsError::TransportFailed,
                    })
                    .and_then(|pinned| {
                        if worker_cancelled.load(Ordering::Acquire) {
                            return Err(WsError::Cancelled);
                        }
                        transport.connect(pinned, &url, limits, &worker_cancelled)
                    }) {
                    Ok(c) => c,
                    Err(err) => {
                        if let Ok(mut buf) = worker_buffers.lock() {
                            buf.terminal = Some(err);
                        }
                        return;
                    }
                };

                let mut pending_rx: Option<WsMessage> = None;
                while !worker_cancelled.load(Ordering::Acquire) {
                    let mut did_work = false;

                    // 1. Vaciar un mensaje de salida (TX)
                    let outgoing = worker_buffers.lock().ok().and_then(|mut buf| {
                        let msg = buf.tx.pop_front()?;
                        buf.tx_bytes = buf.tx_bytes.saturating_sub(msg.payload.len());
                        Some(msg)
                    });
                    if let Some(msg) = outgoing {
                        did_work = true;
                        if let Err(err) = conn.send_message(&msg) {
                            if let Ok(mut buf) = worker_buffers.lock() {
                                buf.clear();
                                buf.terminal = Some(err);
                            }
                            break;
                        }
                    }

                    // 2. Entregar mensaje retenido por backpressure RX si ya hay espacio
                    if let Some(held) = pending_rx.take() {
                        match try_push_rx(&worker_buffers, held, limits) {
                            Ok(()) => did_work = true,
                            Err(still_held) => {
                                pending_rx = Some(still_held);
                            }
                        }
                    }

                    // 3. Leer de la red solo si no hay mensaje retenido (backpressure real)
                    if pending_rx.is_none() {
                        let can_read = worker_buffers.lock().ok().is_some_and(|buf| {
                            buf.rx.len() < limits.max_rx_queue_messages
                                && buf.rx_bytes < limits.max_rx_queue_bytes
                        });
                        if can_read {
                            match conn.recv_message(limits.max_message_bytes) {
                                Ok(Some(msg)) => {
                                    did_work = true;
                                    if let Err(held) = try_push_rx(&worker_buffers, msg, limits) {
                                        pending_rx = Some(held);
                                    }
                                }
                                Ok(None) => {}
                                Err(err) => {
                                    if let Ok(mut buf) = worker_buffers.lock() {
                                        buf.terminal = Some(err);
                                    }
                                    break;
                                }
                            }
                        }
                    }

                    if !did_work {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                conn.close();
            })
            .map_err(|_| WsError::TransportFailed)?;

        self.channels.insert(
            id,
            ActiveChannel {
                owner: session,
                origin,
                generation,
                cancelled,
                buffers,
            },
        );
        Ok(id)
    }

    pub fn send_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        msg.validate(&self.limits)?;
        let Some(ch) = self.channels.get(&id) else {
            return self.missing_channel_error(caller, id);
        };
        if ch.owner != caller {
            return Err(WsError::WrongOwner);
        }
        if &ch.origin != origin || ch.generation != generation {
            let removed = self.channels.remove(&id).expect("checked");
            removed.cancel_and_clear();
            self.record_stale(id, caller);
            return Err(WsError::StaleGeneration);
        }
        let terminal = {
            let mut buf = ch.buffers.lock().map_err(|_| WsError::TransportFailed)?;
            if let Some(err) = buf.terminal {
                Some(err)
            } else {
                let next_bytes = buf
                    .tx_bytes
                    .checked_add(msg.payload.len())
                    .ok_or(WsError::QueueFull)?;
                if buf.tx.len() >= self.limits.max_tx_queue_messages
                    || next_bytes > self.limits.max_tx_queue_bytes
                {
                    return Err(WsError::QueueFull);
                }
                buf.tx_bytes = next_bytes;
                buf.tx.push_back(msg);
                self.total_sent = self.total_sent.saturating_add(1);
                None
            }
        };
        if let Some(err) = terminal {
            let removed = self.channels.remove(&id).expect("checked");
            removed.cancel_and_clear();
            self.total_failed = self.total_failed.saturating_add(1);
            return Err(err);
        }
        Ok(())
    }

    pub fn recv_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let Some(ch) = self.channels.get(&id) else {
            return self
                .missing_channel_error(caller, id)
                .map(|()| WsPoll::Closed);
        };
        if ch.owner != caller {
            return Err(WsError::WrongOwner);
        }
        if &ch.origin != origin || ch.generation != generation {
            let removed = self.channels.remove(&id).expect("checked");
            removed.cancel_and_clear();
            self.record_stale(id, caller);
            return Err(WsError::StaleGeneration);
        }

        let (popped, too_large, terminal) = {
            let mut buf = ch.buffers.lock().map_err(|_| WsError::TransportFailed)?;
            if let Some(front) = buf.rx.front() {
                if front.payload.len() > max_len {
                    (None, true, None)
                } else {
                    let msg = buf.rx.pop_front().expect("checked");
                    buf.rx_bytes = buf.rx_bytes.saturating_sub(msg.payload.len());
                    (Some(msg), false, None)
                }
            } else {
                (None, false, buf.terminal)
            }
        };

        if too_large {
            return Err(WsError::MessageTooLarge);
        }
        if let Some(msg) = popped {
            self.total_received = self.total_received.saturating_add(1);
            return Ok(WsPoll::Message(msg));
        }
        if let Some(err) = terminal {
            let removed = self.channels.remove(&id).expect("checked");
            removed.cancel_and_clear();
            if err == WsError::Closed {
                return Ok(WsPoll::Closed);
            }
            self.total_failed = self.total_failed.saturating_add(1);
            return Err(err);
        }
        Ok(WsPoll::Pending)
    }

    pub fn close_ws(&mut self, caller: SessionId, id: WsChannelId) -> Result<bool, WsError> {
        let Some(ch) = self.channels.get(&id) else {
            return Ok(false);
        };
        if ch.owner != caller {
            return Err(WsError::WrongOwner);
        }
        let removed = self.channels.remove(&id).expect("checked");
        removed.cancel_and_clear();
        Ok(true)
    }

    pub fn invalidate_generation(&mut self, session: SessionId, new_generation: NavGeneration) {
        let stale_ids: Vec<WsChannelId> = self
            .channels
            .iter()
            .filter(|(_, ch)| ch.owner == session && ch.generation != new_generation)
            .map(|(id, _)| *id)
            .collect();
        for id in stale_ids {
            if let Some(ch) = self.channels.remove(&id) {
                ch.cancel_and_clear();
                self.record_stale(id, session);
            }
        }
    }

    pub fn close_session(&mut self, session: SessionId) {
        let ids: Vec<WsChannelId> = self
            .channels
            .iter()
            .filter(|(_, ch)| ch.owner == session)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(ch) = self.channels.remove(&id) {
                ch.cancel_and_clear();
            }
        }
        self.stale.retain(|(_, owner)| *owner != session);
    }

    pub fn clear_all(&mut self) {
        for ch in self.channels.values() {
            ch.cancel_and_clear();
        }
        self.channels.clear();
        self.stale.clear();
    }

    fn missing_channel_error(&self, caller: SessionId, id: WsChannelId) -> Result<(), WsError> {
        if let Some((_, owner)) = self.stale.iter().find(|(ch_id, _)| *ch_id == id) {
            if *owner != caller {
                return Err(WsError::WrongOwner);
            }
            return Err(WsError::StaleGeneration);
        }
        Err(WsError::NotFound)
    }

    fn record_stale(&mut self, id: WsChannelId, owner: SessionId) {
        if self.stale.len() >= MAX_STALE_HISTORY {
            self.stale.pop_front();
        }
        self.stale.push_back((id, owner));
    }
}

fn try_push_rx(
    buffers: &Arc<Mutex<ChannelBuffers>>,
    msg: WsMessage,
    limits: WsLimits,
) -> Result<(), WsMessage> {
    let Ok(mut buf) = buffers.lock() else {
        return Ok(());
    };
    let next_bytes = buf.rx_bytes.saturating_add(msg.payload.len());
    if buf.rx.len() >= limits.max_rx_queue_messages || next_bytes > limits.max_rx_queue_bytes {
        return Err(msg);
    }
    buf.rx_bytes = next_bytes;
    buf.rx.push_back(msg);
    Ok(())
}
