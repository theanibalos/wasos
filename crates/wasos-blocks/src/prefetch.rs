use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use wasos_protocol::{
    Blake3Hash, BlockError, BlockPrefetchLimits, BlockPrefetchStats, NavGeneration,
    PrefetchRequestId, ResourceId, SessionId, VerifiedOrigin,
};

/// Clave exacta de bloque verificado dentro de la caché de precarga.
/// Incluye sesión, origen, generación, recurso, raíz BLAKE3, tamaño e índice de bloque.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PrefetchKey {
    pub(crate) owner: u64,
    pub(crate) origin: String,
    pub(crate) generation: u64,
    pub(crate) resource: u64,
    pub(crate) root: [u8; 32],
    pub(crate) size: u64,
    pub(crate) block_idx: u64,
}

impl PrefetchKey {
    pub(crate) fn new(
        owner: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> Self {
        Self {
            owner: owner.0,
            origin: origin.as_str().to_string(),
            generation: generation.0,
            resource: resource.0,
            root: root.0,
            size,
            block_idx,
        }
    }
}

/// Puerta de prioridad para demanda explícita.
/// Mientras exista al menos una lectura explícita activa, las tareas de precarga
/// esperan sin invocar el transporte hasta que la demanda termine o se cancele la precarga.
pub(crate) struct DemandGate {
    active_demands: Mutex<usize>,
    cvar: Condvar,
}

impl DemandGate {
    pub(crate) fn new() -> Self {
        Self {
            active_demands: Mutex::new(0),
            cvar: Condvar::new(),
        }
    }

    pub(crate) fn acquire(self: &Arc<Self>) -> (DemandTicket, DemandTicket) {
        let mut active = self
            .active_demands
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *active += 1;
        drop(active);
        let released = Arc::new(AtomicBool::new(false));
        let t1 = DemandTicket {
            gate: Arc::clone(self),
            released: Arc::clone(&released),
        };
        let t2 = DemandTicket {
            gate: Arc::clone(self),
            released,
        };
        (t1, t2)
    }

    pub(crate) fn wait_for_demand_idle(&self, cancel: &AtomicBool) -> bool {
        let mut active = self
            .active_demands
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while *active > 0 {
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            active = self.cvar.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        !cancel.load(Ordering::Acquire)
    }

    pub(crate) fn notify_cancel(&self) {
        // Adquirir el mutex brevemente evita perder la notificación entre la lectura
        // de `cancel` y la entrada en `cvar.wait`.
        let _guard = self
            .active_demands
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.cvar.notify_all();
    }
}

pub(crate) struct DemandTicket {
    gate: Arc<DemandGate>,
    released: Arc<AtomicBool>,
}

impl DemandTicket {
    pub(crate) fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            let mut active = self
                .gate
                .active_demands
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *active = active.saturating_sub(1);
            if *active == 0 {
                self.gate.cvar.notify_all();
            }
        }
    }
}

impl Drop for DemandTicket {
    fn drop(&mut self) {
        self.release();
    }
}

struct PrefetchEntry {
    bytes: Arc<[u8]>,
    seq: u64,
    uses_https: bool,
}

struct InFlightPrefetch {
    owner: SessionId,
    generation: NavGeneration,
    resource: ResourceId,
    uses_https: bool,
    reserved_bytes: usize,
    cancel: Arc<AtomicBool>,
}

struct PrefetchState {
    enabled: bool,
    limits: BlockPrefetchLimits,
    next_seq: u64,
    entries: BTreeMap<PrefetchKey, PrefetchEntry>,
    session_cached_bytes: BTreeMap<u64, usize>,
    total_cached_bytes: usize,
    inflight: BTreeMap<u64, InFlightPrefetch>,
    session_reserved_bytes: BTreeMap<u64, usize>,
    total_reserved_bytes: usize,
    completed_blocks: u64,
    cache_hits: u64,
    cancelled_jobs: u64,
    preempted_jobs: u64,
    rejected_blocks: u64,
    evictions: u64,
}

impl PrefetchState {
    fn new() -> Self {
        Self {
            enabled: true,
            limits: BlockPrefetchLimits::default(),
            next_seq: 1,
            entries: BTreeMap::new(),
            session_cached_bytes: BTreeMap::new(),
            total_cached_bytes: 0,
            inflight: BTreeMap::new(),
            session_reserved_bytes: BTreeMap::new(),
            total_reserved_bytes: 0,
            completed_blocks: 0,
            cache_hits: 0,
            cancelled_jobs: 0,
            preempted_jobs: 0,
            rejected_blocks: 0,
            evictions: 0,
        }
    }

    fn session_cached(&self, session: SessionId) -> usize {
        self.session_cached_bytes
            .get(&session.0)
            .copied()
            .unwrap_or(0)
    }

    fn session_reserved(&self, session: SessionId) -> usize {
        self.session_reserved_bytes
            .get(&session.0)
            .copied()
            .unwrap_or(0)
    }

    fn session_inflight(&self, session: SessionId) -> usize {
        self.inflight
            .values()
            .filter(|job| job.owner == session)
            .count()
    }

    fn add_cached_bytes(&mut self, session: u64, len: usize) {
        *self.session_cached_bytes.entry(session).or_insert(0) += len;
        self.total_cached_bytes += len;
    }

    fn sub_cached_bytes(&mut self, session: u64, len: usize) {
        if let Some(slot) = self.session_cached_bytes.get_mut(&session) {
            *slot = slot.saturating_sub(len);
            if *slot == 0 {
                self.session_cached_bytes.remove(&session);
            }
        }
        self.total_cached_bytes = self.total_cached_bytes.saturating_sub(len);
    }

    fn add_reserved_bytes(&mut self, session: u64, len: usize) {
        *self.session_reserved_bytes.entry(session).or_insert(0) += len;
        self.total_reserved_bytes += len;
    }

    fn sub_reserved_bytes(&mut self, session: u64, len: usize) {
        if let Some(slot) = self.session_reserved_bytes.get_mut(&session) {
            *slot = slot.saturating_sub(len);
            if *slot == 0 {
                self.session_reserved_bytes.remove(&session);
            }
        }
        self.total_reserved_bytes = self.total_reserved_bytes.saturating_sub(len);
    }

    fn evict_oldest_for_session(&mut self, session: u64) -> bool {
        let oldest = self
            .entries
            .iter()
            .filter(|(k, _)| k.owner == session)
            .min_by_key(|(_, v)| v.seq)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            if let Some(entry) = self.entries.remove(&key) {
                self.sub_cached_bytes(key.owner, entry.bytes.len());
                self.evictions += 1;
                return true;
            }
        }
        false
    }

    fn evict_oldest_global(&mut self) -> bool {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, v)| v.seq)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            if let Some(entry) = self.entries.remove(&key) {
                self.sub_cached_bytes(key.owner, entry.bytes.len());
                self.evictions += 1;
                return true;
            }
        }
        false
    }

    fn cancel_inflight_matching(
        &mut self,
        mut predicate: impl FnMut(&InFlightPrefetch) -> bool,
        count_as_preempted: bool,
    ) -> usize {
        let ids: Vec<u64> = self
            .inflight
            .iter()
            .filter(|(_, job)| predicate(job))
            .map(|(&id, _)| id)
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(job) = self.inflight.remove(&id) {
                job.cancel.store(true, Ordering::Release);
                self.sub_reserved_bytes(job.owner.0, job.reserved_bytes);
                if count_as_preempted {
                    self.preempted_jobs += 1;
                } else {
                    self.cancelled_jobs += 1;
                }
            }
        }
        count
    }

    fn remove_entries_matching(
        &mut self,
        mut predicate: impl FnMut(&PrefetchKey, &PrefetchEntry) -> bool,
    ) {
        let keys: Vec<PrefetchKey> = self
            .entries
            .iter()
            .filter(|(k, v)| predicate(k, v))
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if let Some(entry) = self.entries.remove(&key) {
                self.sub_cached_bytes(key.owner, entry.bytes.len());
            }
        }
    }
}

pub(crate) struct AdmittedPrefetch {
    pub(crate) blocks: Vec<(u64, usize)>,
    pub(crate) cancel: Arc<AtomicBool>,
}

pub(crate) struct PrefetchJobGuard {
    store: Arc<PrefetchStore>,
    job_id: u64,
}

impl PrefetchJobGuard {
    pub(crate) fn new(store: Arc<PrefetchStore>, job_id: u64) -> Self {
        Self { store, job_id }
    }
}

impl Drop for PrefetchJobGuard {
    fn drop(&mut self) {
        self.store.finish_job(self.job_id);
    }
}

pub(crate) struct PrefetchStore {
    state: Mutex<PrefetchState>,
}

impl PrefetchStore {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(PrefetchState::new()),
        }
    }

    pub(crate) fn limits(&self) -> BlockPrefetchLimits {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).limits
    }

    pub(crate) fn stats(&self) -> BlockPrefetchStats {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        BlockPrefetchStats {
            enabled: st.enabled,
            cached_blocks: st.entries.len(),
            cached_bytes: st.total_cached_bytes,
            inflight_jobs: st.inflight.len(),
            reserved_bytes: st.total_reserved_bytes,
            completed_blocks: st.completed_blocks,
            cache_hits: st.cache_hits,
            cancelled_jobs: st.cancelled_jobs,
            preempted_jobs: st.preempted_jobs,
            rejected_blocks: st.rejected_blocks,
            evictions: st.evictions,
        }
    }

    pub(crate) fn set_limits(
        &self,
        limits: BlockPrefetchLimits,
        gate: &DemandGate,
    ) -> Result<(), BlockError> {
        let validated = BlockPrefetchLimits::new(
            limits.max_blocks_per_request,
            limits.max_bytes_per_session,
            limits.max_total_bytes,
            limits.max_inflight_per_session,
            limits.max_inflight_total,
        )?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = true;
        st.limits = validated;

        let mut cancelled_any = false;
        // Recortar caché por sesión según el nuevo límite.
        let sessions: Vec<u64> = st.session_cached_bytes.keys().copied().collect();
        for sid in sessions {
            while st.session_cached(SessionId(sid)) > validated.max_bytes_per_session {
                if !st.evict_oldest_for_session(sid) {
                    break;
                }
            }
        }
        // Recortar caché global según el nuevo límite.
        while st.total_cached_bytes > validated.max_total_bytes {
            if !st.evict_oldest_global() {
                break;
            }
        }
        // Cancelar trabajos excedentes en vuelo si el nuevo límite es más estricto.
        let mut per_session_seen: BTreeMap<u64, usize> = BTreeMap::new();
        let mut total_seen = 0usize;
        let ids: Vec<u64> = st.inflight.keys().copied().collect();
        for id in ids {
            let sid = st.inflight[&id].owner.0;
            let s_count = per_session_seen.entry(sid).or_insert(0);
            if *s_count >= validated.max_inflight_per_session
                || total_seen >= validated.max_inflight_total
            {
                if let Some(job) = st.inflight.remove(&id) {
                    job.cancel.store(true, Ordering::Release);
                    st.sub_reserved_bytes(job.owner.0, job.reserved_bytes);
                    st.cancelled_jobs += 1;
                    cancelled_any = true;
                }
            } else {
                *s_count += 1;
                total_seen += 1;
            }
        }
        drop(st);
        if cancelled_any {
            gate.notify_cancel();
        }
        Ok(())
    }

    pub(crate) fn revoke_budget(&self, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = false;
        let cancelled = st.cancel_inflight_matching(|_| true, false);
        st.entries.clear();
        st.session_cached_bytes.clear();
        st.total_cached_bytes = 0;
        drop(st);
        if cancelled > 0 {
            gate.notify_cancel();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn admit_job(
        &self,
        job_id: u64,
        owner: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        root: Blake3Hash,
        size: u64,
        uses_https: bool,
        candidate_blocks: Vec<(u64, usize)>,
    ) -> Result<Option<AdmittedPrefetch>, BlockError> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.enabled {
            return Err(BlockError::Unavailable);
        }
        if candidate_blocks.is_empty() {
            return Ok(None);
        }
        if candidate_blocks.len() > st.limits.max_blocks_per_request {
            return Err(BlockError::QuotaExceeded);
        }

        let mut missing = Vec::with_capacity(candidate_blocks.len());
        let mut needed_bytes = 0usize;
        for (block_idx, block_len) in candidate_blocks {
            let key = PrefetchKey::new(owner, origin, generation, resource, root, size, block_idx);
            if !st.entries.contains_key(&key) {
                needed_bytes = needed_bytes
                    .checked_add(block_len)
                    .ok_or(BlockError::QuotaExceeded)?;
                missing.push((block_idx, block_len));
            }
        }
        if missing.is_empty() {
            return Ok(None);
        }

        if st.inflight.len() >= st.limits.max_inflight_total
            || st.session_inflight(owner) >= st.limits.max_inflight_per_session
        {
            return Err(BlockError::QuotaExceeded);
        }
        if needed_bytes > st.limits.max_bytes_per_session
            || needed_bytes > st.limits.max_total_bytes
        {
            return Err(BlockError::QuotaExceeded);
        }

        // Desalojar únicamente entradas antiguas de la propia sesión (aislamiento entre sesiones).
        while st
            .session_cached(owner)
            .checked_add(st.session_reserved(owner))
            .and_then(|v| v.checked_add(needed_bytes))
            .is_none_or(|after| after > st.limits.max_bytes_per_session)
            || st
                .total_cached_bytes
                .checked_add(st.total_reserved_bytes)
                .and_then(|v| v.checked_add(needed_bytes))
                .is_none_or(|after| after > st.limits.max_total_bytes)
        {
            if !st.evict_oldest_for_session(owner.0) {
                break;
            }
        }

        let session_after = st
            .session_cached(owner)
            .checked_add(st.session_reserved(owner))
            .and_then(|v| v.checked_add(needed_bytes))
            .ok_or(BlockError::QuotaExceeded)?;
        let total_after = st
            .total_cached_bytes
            .checked_add(st.total_reserved_bytes)
            .and_then(|v| v.checked_add(needed_bytes))
            .ok_or(BlockError::QuotaExceeded)?;
        if session_after > st.limits.max_bytes_per_session
            || total_after > st.limits.max_total_bytes
        {
            return Err(BlockError::QuotaExceeded);
        }

        let cancel = Arc::new(AtomicBool::new(false));
        st.add_reserved_bytes(owner.0, needed_bytes);
        st.inflight.insert(
            job_id,
            InFlightPrefetch {
                owner,
                generation,
                resource,
                uses_https,
                reserved_bytes: needed_bytes,
                cancel: Arc::clone(&cancel),
            },
        );
        Ok(Some(AdmittedPrefetch {
            blocks: missing,
            cancel,
        }))
    }

    pub(crate) fn commit_verified_block(
        &self,
        job_id: u64,
        key: PrefetchKey,
        bytes: Vec<u8>,
        uses_https: bool,
        expected_reserved: usize,
    ) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.enabled {
            return false;
        }
        let Some(job) = st.inflight.get_mut(&job_id) else {
            return false;
        };
        if job.cancel.load(Ordering::Acquire) {
            return false;
        }
        let release_amt = expected_reserved.min(job.reserved_bytes);
        job.reserved_bytes -= release_amt;
        let owner = job.owner.0;
        st.sub_reserved_bytes(owner, release_amt);

        if bytes.len() != expected_reserved {
            st.rejected_blocks += 1;
            return false;
        }
        if !st.entries.contains_key(&key) {
            let len = bytes.len();
            let seq = st.next_seq;
            st.next_seq += 1;
            st.entries.insert(
                key.clone(),
                PrefetchEntry {
                    bytes: Arc::from(bytes),
                    seq,
                    uses_https,
                },
            );
            st.add_cached_bytes(key.owner, len);
            st.completed_blocks += 1;
        }
        true
    }

    pub(crate) fn record_rejected_block(&self, job_id: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = st.inflight.get(&job_id) {
            if !job.cancel.load(Ordering::Acquire) {
                st.rejected_blocks += 1;
            }
        }
    }

    pub(crate) fn finish_job(&self, job_id: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = st.inflight.remove(&job_id) {
            st.sub_reserved_bytes(job.owner.0, job.reserved_bytes);
        }
    }

    pub(crate) fn get_verified_block(&self, key: &PrefetchKey) -> Option<Arc<[u8]>> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = st.entries.get(key).map(|entry| Arc::clone(&entry.bytes))?;
        st.cache_hits += 1;
        Some(bytes)
    }

    pub(crate) fn preempt_session(&self, session: SessionId, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(|job| job.owner == session, true);
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }

    pub(crate) fn cancel_job(
        &self,
        caller: SessionId,
        request: PrefetchRequestId,
        gate: &DemandGate,
    ) -> Result<bool, BlockError> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(job) = st.inflight.get(&request.0) else {
            return Ok(false);
        };
        if job.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        let removed = st.inflight.remove(&request.0).unwrap();
        removed.cancel.store(true, Ordering::Release);
        st.sub_reserved_bytes(removed.owner.0, removed.reserved_bytes);
        st.cancelled_jobs += 1;
        drop(st);
        gate.notify_cancel();
        Ok(true)
    }

    pub(crate) fn revoke_session(&self, session: SessionId, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(|job| job.owner == session, false);
        st.remove_entries_matching(|k, _| k.owner == session.0);
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }

    pub(crate) fn revoke_resource(&self, resource: ResourceId, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(|job| job.resource == resource, false);
        st.remove_entries_matching(|k, _| k.resource == resource.0);
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }

    pub(crate) fn invalidate_generation(
        &self,
        session: SessionId,
        current_generation: NavGeneration,
        gate: &DemandGate,
    ) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(
            |job| job.owner == session && job.generation != current_generation,
            false,
        );
        st.remove_entries_matching(|k, _| {
            k.owner == session.0 && k.generation != current_generation.0
        });
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }

    pub(crate) fn clear_https(&self, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(|job| job.uses_https, false);
        st.remove_entries_matching(|_, v| v.uses_https);
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }

    pub(crate) fn clear_all(&self, gate: &DemandGate) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = st.cancel_inflight_matching(|_| true, false);
        st.entries.clear();
        st.session_cached_bytes.clear();
        st.total_cached_bytes = 0;
        drop(st);
        if count > 0 {
            gate.notify_cancel();
        }
    }
}
