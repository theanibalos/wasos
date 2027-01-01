//! Ejecutor asíncrono acotado de peticiones HTTP/HTTPS dinámicas.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wasos_protocol::{
    FetchDnsResolver, FetchError, FetchLimits, FetchOriginPolicy, FetchPoll, FetchRequest,
    FetchRequestId, FetchStats, FetchTransport, NavGeneration, SessionId, VerifiedOrigin,
};

const MAX_STALE_HISTORY: usize = 64;

type FetchOutcome = Result<(u16, Option<String>, Vec<u8>), FetchError>;

/// Resolutor DNS del sistema para peticiones dinámicas (validado posteriormente con `is_public_ip`).
pub struct SystemDnsResolver;

impl FetchDnsResolver for SystemDnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
        let addrs = (host, 443)
            .to_socket_addrs()
            .map_err(|_| FetchError::TransportFailed)?;
        Ok(addrs.map(|addr| addr.ip()).collect())
    }
}

struct InflightFetch {
    owner: SessionId,
    origin: VerifiedOrigin,
    generation: NavGeneration,
    reserved: usize,
    cancelled: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<FetchOutcome>>>,
}

impl InflightFetch {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

pub struct FetchExecutor {
    limits: FetchLimits,
    dns: crate::DnsSlots,
    next_id: u64,
    inflight: BTreeMap<FetchRequestId, InflightFetch>,
    stale: VecDeque<(FetchRequestId, SessionId)>,
    reserved_bytes: usize,
    total_completed: u64,
    total_failed: u64,
}

impl Default for FetchExecutor {
    fn default() -> Self {
        Self::new(FetchLimits::default())
    }
}

impl Drop for FetchExecutor {
    fn drop(&mut self) {
        self.clear_all();
    }
}

impl FetchExecutor {
    pub(super) fn active(&self, id: FetchRequestId) -> bool {
        self.inflight.contains_key(&id)
    }
    pub fn new(limits: FetchLimits) -> Self {
        Self {
            limits,
            dns: Default::default(),
            next_id: 1,
            inflight: BTreeMap::new(),
            stale: VecDeque::new(),
            reserved_bytes: 0,
            total_completed: 0,
            total_failed: 0,
        }
    }

    pub fn set_limits(&mut self, limits: FetchLimits) -> Result<(), FetchError> {
        let validated = FetchLimits::new(
            limits.max_url_bytes,
            limits.max_headers,
            limits.max_header_name_bytes,
            limits.max_header_value_bytes,
            limits.max_request_body_bytes,
            limits.max_response_body_bytes,
            limits.max_inflight_per_session,
            limits.max_inflight_total,
            limits.timeout_ms,
        )?;
        self.limits = validated;
        Ok(())
    }

    pub fn limits(&self) -> FetchLimits {
        self.limits
    }

    pub fn stats(&self) -> FetchStats {
        FetchStats {
            inflight_requests: self.inflight.len(),
            reserved_bytes: self.reserved_bytes,
            total_completed: self.total_completed,
            total_failed: self.total_failed,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_fetch(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        grants: &BTreeSet<(String, u16)>,
        req: FetchRequest,
        resolver: &dyn FetchDnsResolver,
        transport: Arc<dyn FetchTransport>,
    ) -> Result<FetchRequestId, FetchError> {
        self.start_fetch_with_dns(
            session, origin, generation, grants, req, resolver, transport, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_fetch_with_dns(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        grants: &BTreeSet<(String, u16)>,
        req: FetchRequest,
        resolver: &dyn FetchDnsResolver,
        transport: Arc<dyn FetchTransport>,
        deferred: Option<Arc<dyn FetchDnsResolver>>,
    ) -> Result<FetchRequestId, FetchError> {
        req.validate(&self.limits)?;
        if deferred.is_some() {
            FetchOriginPolicy::authorize_resource(&origin, &req.url, true)?;
        } else {
            FetchOriginPolicy::authorize(&origin, grants, &req.url)?;
        }

        if self.inflight.len() >= self.limits.max_inflight_total {
            return Err(FetchError::QuotaExceeded);
        }
        let session_inflight = self
            .inflight
            .values()
            .filter(|entry| entry.owner == session)
            .count();
        if session_inflight >= self.limits.max_inflight_per_session {
            return Err(FetchError::QuotaExceeded);
        }

        let target = &req.url;
        let resolve = |origin: &VerifiedOrigin,
                       target: &wasos_protocol::NetUrl,
                       resolver: &dyn FetchDnsResolver| {
            let ips = match target.host().parse::<IpAddr>() {
                Ok(ip) => vec![ip],
                Err(_) => resolver.resolve(target.host())?,
            };
            FetchOriginPolicy::validate_resolved_ips(origin, target, &ips)?;
            Ok::<_, FetchError>(SocketAddr::new(ips[0], target.port()))
        };
        let pin = if let Some(dns) = deferred
            && target.host().parse::<IpAddr>().is_err()
        {
            let slot = self
                .dns
                .reserve(
                    session,
                    self.limits.max_inflight_total,
                    self.limits.max_inflight_per_session,
                )
                .ok_or(FetchError::QuotaExceeded)?;
            crate::Pin::Pending(dns, slot)
        } else {
            let addr = resolve(&origin, target, resolver)?;
            crate::Pin::Ready(addr)
        };

        let reserved = req.body.len();
        let next_reserved = self
            .reserved_bytes
            .checked_add(reserved)
            .ok_or(FetchError::QuotaExceeded)?;

        let id = FetchRequestId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(FetchError::QuotaExceeded)?;

        let cancelled = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));

        let worker_cancelled = Arc::clone(&cancelled);
        let worker_done = Arc::clone(&done);
        let worker_result = Arc::clone(&result);
        let limits = self.limits;

        std::thread::Builder::new()
            .name("wasos-fetch".to_owned())
            .spawn(move || {
                if worker_cancelled.load(Ordering::Acquire) {
                    worker_done.store(true, Ordering::Release);
                    return;
                }
                let outcome = pin
                    .resolve(req.url.host(), req.url.port())
                    .and_then(|pinned| {
                        if worker_cancelled.load(Ordering::Acquire) {
                            return Err(FetchError::Cancelled);
                        }
                        transport.send_fetch(pinned, &req, limits, &worker_cancelled)
                    });
                if !worker_cancelled.load(Ordering::Acquire)
                    && let Ok(mut slot) = worker_result.lock()
                {
                    *slot = Some(outcome);
                }
                worker_done.store(true, Ordering::Release);
            })
            .map_err(|_| FetchError::TransportFailed)?;

        self.reserved_bytes = next_reserved;
        self.inflight.insert(
            id,
            InflightFetch {
                owner: session,
                origin,
                generation,
                reserved,
                cancelled,
                done,
                result,
            },
        );
        Ok(id)
    }

    pub fn poll_fetch(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let Some(entry) = self.inflight.get(&id) else {
            if let Some((_, owner)) = self.stale.iter().find(|(req_id, _)| *req_id == id) {
                if *owner != caller {
                    return Err(FetchError::WrongOwner);
                }
                return Err(FetchError::StaleGeneration);
            }
            return Err(FetchError::NotFound);
        };
        if entry.owner != caller {
            return Err(FetchError::WrongOwner);
        }
        if &entry.origin != origin || entry.generation != generation {
            let removed = self.inflight.remove(&id).expect("entry checked");
            removed.cancel();
            self.reserved_bytes = self.reserved_bytes.saturating_sub(removed.reserved);
            self.record_stale(id, caller);
            return Err(FetchError::StaleGeneration);
        }
        if entry.cancelled.load(Ordering::Acquire) {
            let removed = self.inflight.remove(&id).expect("entry checked");
            self.reserved_bytes = self.reserved_bytes.saturating_sub(removed.reserved);
            return Err(FetchError::Cancelled);
        }
        if !entry.done.load(Ordering::Acquire) {
            return Ok(FetchPoll::Pending);
        }

        let removed = self.inflight.remove(&id).expect("entry checked");
        self.reserved_bytes = self.reserved_bytes.saturating_sub(removed.reserved);
        let outcome = removed
            .result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or(Err(FetchError::TransportFailed));

        match outcome {
            Ok((status, content_type, body)) => {
                if body.len() > max_len || body.len() > self.limits.max_response_body_bytes {
                    self.total_failed = self.total_failed.saturating_add(1);
                    return Err(FetchError::ResponseTooLarge);
                }
                self.total_completed = self.total_completed.saturating_add(1);
                Ok(FetchPoll::Ready {
                    status,
                    content_type,
                    body,
                })
            }
            Err(err) => {
                self.total_failed = self.total_failed.saturating_add(1);
                Ok(FetchPoll::Failed(err))
            }
        }
    }

    pub fn cancel_fetch(
        &mut self,
        caller: SessionId,
        id: FetchRequestId,
    ) -> Result<bool, FetchError> {
        let Some(entry) = self.inflight.get(&id) else {
            return Ok(false);
        };
        if entry.owner != caller {
            return Err(FetchError::WrongOwner);
        }
        let removed = self.inflight.remove(&id).expect("entry checked");
        removed.cancel();
        self.reserved_bytes = self.reserved_bytes.saturating_sub(removed.reserved);
        Ok(true)
    }

    pub fn invalidate_generation(&mut self, session: SessionId, new_generation: NavGeneration) {
        let stale_ids: Vec<FetchRequestId> = self
            .inflight
            .iter()
            .filter(|(_, entry)| entry.owner == session && entry.generation != new_generation)
            .map(|(id, _)| *id)
            .collect();
        for id in stale_ids {
            if let Some(entry) = self.inflight.remove(&id) {
                entry.cancel();
                self.reserved_bytes = self.reserved_bytes.saturating_sub(entry.reserved);
                self.record_stale(id, session);
            }
        }
    }

    pub fn close_session(&mut self, session: SessionId) {
        let ids: Vec<FetchRequestId> = self
            .inflight
            .iter()
            .filter(|(_, entry)| entry.owner == session)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(entry) = self.inflight.remove(&id) {
                entry.cancel();
                self.reserved_bytes = self.reserved_bytes.saturating_sub(entry.reserved);
            }
        }
        self.stale.retain(|(_, owner)| *owner != session);
    }

    pub fn clear_all(&mut self) {
        for entry in self.inflight.values() {
            entry.cancel();
        }
        self.inflight.clear();
        self.stale.clear();
        self.reserved_bytes = 0;
    }

    fn record_stale(&mut self, id: FetchRequestId, owner: SessionId) {
        if self.stale.len() >= MAX_STALE_HISTORY {
            self.stale.pop_front();
        }
        self.stale.push_back((id, owner));
    }
}
