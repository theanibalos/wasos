use crate::BlockReader;
use crate::disk_cache::DiskBlockCache;
use crate::prefetch::{DemandTicket, PrefetchJobGuard, PrefetchKey, PrefetchStore};
use crate::static_bao::{BLOCK, StaticIndex};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use wasos_protocol::{
    AbiResourceInfo, AsyncBlockLimits, Blake3Hash, BlockCompressionLimits, BlockDiskCacheLimits,
    BlockDiskCacheStats, BlockError, BlockPrefetchLimits, BlockPrefetchStats, ByteRange,
    ContentRange, NavGeneration, NetUrl, PrefetchRequestId, RangeTransport, ReadPoll,
    ReadRequestId, ResourceId, SessionId, VerifiedOrigin,
};

pub(crate) struct RegisteredResource {
    pub(crate) owner: SessionId,
    pub(crate) origin: VerifiedOrigin,
    pub(crate) generation: NavGeneration,
    pub(crate) url: NetUrl,
    pub(crate) index: Arc<StaticIndex>,
    pub(crate) transport: Arc<dyn RangeTransport + Send + Sync>,
    pub(crate) uses_https: bool,
}

pub(crate) struct InFlightRead {
    pub(crate) owner: SessionId,
    pub(crate) origin: VerifiedOrigin,
    pub(crate) generation: NavGeneration,
    pub(crate) resource: ResourceId,
    pub(crate) reserved_bytes: usize,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) rx: Receiver<Result<Vec<u8>, BlockError>>,
    pub(crate) _demand_ticket: DemandTicket,
}

fn append_range_slice(out: &mut Vec<u8>, range: ByteRange, block_start: u64, block_bytes: &[u8]) {
    let block_end = block_start + (block_bytes.len() as u64) - 1;
    let copy_start = range.start.max(block_start) - block_start;
    let copy_end = range.end.min(block_end) - block_start;
    out.extend_from_slice(&block_bytes[copy_start as usize..=copy_end as usize]);
}

#[allow(clippy::too_many_arguments)]
fn fetch_and_verify_range(
    owner: SessionId,
    origin: &VerifiedOrigin,
    generation: NavGeneration,
    resource: ResourceId,
    index: &StaticIndex,
    url: &NetUrl,
    range: ByteRange,
    transport: &dyn RangeTransport,
    prefetch: &PrefetchStore,
    disk_cache: Option<&DiskBlockCache>,
    compression_limits: BlockCompressionLimits,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, BlockError> {
    let total_len = usize::try_from(range.len()).map_err(|_| BlockError::QuotaExceeded)?;
    let pack_size = index.pack_size();
    let first_block = range.start / BLOCK;
    let last_block = range.end / BLOCK;
    let mut out = Vec::with_capacity(total_len);
    let wire_limit = transport
        .max_range_bytes()
        .min(wasos_protocol::MAX_BAO_RANGE_BYTES) as u64;
    let mut block_idx = first_block;

    while block_idx <= last_block {
        if cancel.load(Ordering::Acquire) {
            return Err(BlockError::Cancelled);
        }
        let block_start = block_idx * BLOCK;
        let pf_key = PrefetchKey::new(
            owner,
            origin,
            generation,
            resource,
            index.root(),
            index.size(),
            block_idx,
        );
        if let Some(prefetched) = prefetch.get_verified_block(&pf_key) {
            append_range_slice(&mut out, range, block_start, &prefetched);
            block_idx += 1;
            continue;
        }
        let cached = if let Some(cache) = disk_cache {
            match cache.get_verified_block(origin, index, block_idx) {
                Ok(hit) => hit,
                Err(BlockError::HashMismatch) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        if let Some(bytes) = cached {
            append_range_slice(&mut out, range, block_start, &bytes);
            block_idx += 1;
            continue;
        }

        // Agrupa bloques contiguos sin caché en una sola petición HTTP Range.
        let run_start = block_idx;
        let first_wire = index.proof_range(block_start)?;
        if first_wire.len() > wire_limit {
            return Err(BlockError::QuotaExceeded);
        }
        let mut run_end = run_start;
        let mut wire_end = first_wire.end;
        let mut block_wire_lens =
            vec![usize::try_from(first_wire.len()).map_err(|_| BlockError::QuotaExceeded)?];

        while run_end < last_block {
            let next_idx = run_end + 1;
            let next_start = next_idx * BLOCK;
            let next_pf_key = PrefetchKey::new(
                owner,
                origin,
                generation,
                resource,
                index.root(),
                index.size(),
                next_idx,
            );
            if prefetch.get_verified_block(&next_pf_key).is_some() {
                break;
            }
            if let Some(cache) = disk_cache {
                match cache.get_verified_block(origin, index, next_idx) {
                    Ok(Some(_)) => break,
                    Ok(None) | Err(BlockError::HashMismatch) => {}
                    Err(err) => return Err(err),
                }
            }
            let next_wire = index.proof_range(next_start)?;
            if next_wire.start != wire_end.saturating_add(1) {
                break;
            }
            let next_total_wire = next_wire
                .end
                .saturating_sub(first_wire.start)
                .saturating_add(1);
            if next_total_wire > wire_limit {
                break;
            }
            block_wire_lens
                .push(usize::try_from(next_wire.len()).map_err(|_| BlockError::QuotaExceeded)?);
            wire_end = next_wire.end;
            run_end = next_idx;
        }

        let coalesced = ByteRange::new(first_wire.start, wire_end)?;
        let resp = transport.fetch_range_cancellable(url, coalesced, cancel)?;
        if cancel.load(Ordering::Acquire) {
            return Err(BlockError::Cancelled);
        }
        if resp.status != 206 {
            return Err(BlockError::InvalidContentRange);
        }
        let parsed = ContentRange::parse(&resp.content_range)?;
        if !parsed.matches(coalesced) || parsed.total != pack_size {
            return Err(BlockError::InvalidContentRange);
        }
        let expected_wire =
            usize::try_from(coalesced.len()).map_err(|_| BlockError::QuotaExceeded)?;
        if resp.body.len() != expected_wire {
            return Err(BlockError::SizeMismatch);
        }
        let mut offset = 0usize;
        for (step, &wire_len) in block_wire_lens.iter().enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err(BlockError::Cancelled);
            }
            let cur_idx = run_start + step as u64;
            let wire_slice = &resp.body[offset..offset + wire_len];
            offset += wire_len;
            let (verified, raw_proof) =
                index.decode_and_verify_wire_block(cur_idx, wire_slice, compression_limits)?;
            if cancel.load(Ordering::Acquire) {
                return Err(BlockError::Cancelled);
            }
            if let Some(cache) = disk_cache {
                let _ = cache.store_preverified_block(
                    origin,
                    index.root(),
                    index.size(),
                    cur_idx,
                    &raw_proof,
                );
            }
            append_range_slice(&mut out, range, cur_idx * BLOCK, &verified);
        }
        block_idx = run_end + 1;
    }

    if out.len() != total_len {
        return Err(BlockError::SizeMismatch);
    }
    Ok(out)
}

impl BlockReader {
    pub fn set_async_limits(&mut self, limits: AsyncBlockLimits) -> Result<(), BlockError> {
        self.async_limits = AsyncBlockLimits::new(
            limits.max_resources_per_session,
            limits.max_inflight_per_session,
            limits.max_inflight_total,
        )?;
        Ok(())
    }

    pub fn enable_disk_cache(
        &mut self,
        root: &Path,
        limits: BlockDiskCacheLimits,
    ) -> Result<(), BlockError> {
        let cache = DiskBlockCache::open(root, limits)?;
        self.disk_cache = Some(Arc::new(cache));
        Ok(())
    }

    pub fn disable_disk_cache(&mut self) {
        self.disk_cache = None;
    }

    pub fn disk_cache_stats(&self) -> Option<BlockDiskCacheStats> {
        self.disk_cache.as_ref().map(|c| c.stats())
    }

    pub fn disk_cache_origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, BlockError> {
        let cache = self.disk_cache.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(cache.origin_bytes(origin))
    }

    pub fn disk_cache_path(
        &self,
        origin: &VerifiedOrigin,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> Result<PathBuf, BlockError> {
        let cache = self.disk_cache.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(cache.cache_path(origin, root, size, block_idx))
    }

    pub fn clear_disk_cache(&self) -> Result<usize, BlockError> {
        let cache = self.disk_cache.as_ref().ok_or(BlockError::Unavailable)?;
        cache.clear_all()
    }

    pub fn clear_disk_cache_origin(&self, origin: &VerifiedOrigin) -> Result<usize, BlockError> {
        let cache = self.disk_cache.as_ref().ok_or(BlockError::Unavailable)?;
        cache.clear_origin(origin)
    }

    pub fn async_limits(&self) -> AsyncBlockLimits {
        self.async_limits
    }

    pub fn validate_static_index(
        index_bytes: &[u8],
        url: &NetUrl,
        root: Blake3Hash,
        size: u64,
    ) -> Result<u64, BlockError> {
        let index = StaticIndex::open(index_bytes, url, bao::Hash::from(root.0), size)?;
        Ok(index.pack_size())
    }

    pub fn active_resources(&self) -> usize {
        self.resources.len()
    }

    pub fn inflight_reads(&self) -> usize {
        self.inflight.len()
    }

    pub fn session_inflight(&self, session: SessionId) -> usize {
        self.inflight
            .values()
            .filter(|req| req.owner == session)
            .count()
    }

    pub fn reserved_bytes(&self) -> usize {
        self.reserved_total_bytes
    }

    pub fn session_reserved_bytes(&self, session: SessionId) -> usize {
        self.reserved_session_bytes
            .get(&session.0)
            .copied()
            .unwrap_or(0)
    }

    fn session_resources(&self, session: SessionId) -> usize {
        self.resources
            .values()
            .filter(|res| res.owner == session)
            .count()
    }

    fn reserve(&mut self, session: SessionId, len: usize) {
        *self.reserved_session_bytes.entry(session.0).or_insert(0) += len;
        self.reserved_total_bytes += len;
    }

    fn release_reservation(&mut self, session: SessionId, len: usize) {
        if let Some(used) = self.reserved_session_bytes.get_mut(&session.0) {
            *used = used.saturating_sub(len);
            if *used == 0 {
                self.reserved_session_bytes.remove(&session.0);
            }
        }
        self.reserved_total_bytes = self.reserved_total_bytes.saturating_sub(len);
    }

    fn charge_gen_bytes(&mut self, session: SessionId, generation: NavGeneration, len: usize) {
        self.charge(session, len);
        *self
            .gen_resource_bytes
            .entry((session.0, generation.0))
            .or_insert(0) += len;
    }

    fn release_gen_bytes_matching(&mut self, mut predicate: impl FnMut(u64, u64) -> bool) {
        let keys: Vec<(u64, u64)> = self
            .gen_resource_bytes
            .keys()
            .copied()
            .filter(|&(sid, gen_id)| predicate(sid, gen_id))
            .collect();
        for key @ (sid, _) in keys {
            if let Some(used) = self.gen_resource_bytes.remove(&key) {
                if let Some(slot) = self.session_bytes.get_mut(&sid) {
                    *slot = slot.saturating_sub(used);
                    if *slot == 0 {
                        self.session_bytes.remove(&sid);
                    }
                }
                self.total_bytes = self.total_bytes.saturating_sub(used);
            }
        }
    }

    fn cancel_inflight_matching(&mut self, mut predicate: impl FnMut(&InFlightRead) -> bool) {
        let ids: Vec<u64> = self
            .inflight
            .iter()
            .filter(|(_, req)| predicate(req))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            if let Some(req) = self.inflight.remove(&id) {
                req.cancel.store(true, Ordering::Release);
                self.release_reservation(req.owner, req.reserved_bytes);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_verified_resource(
        &mut self,
        owner: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        transport: Arc<dyn RangeTransport + Send + Sync>,
        uses_https: bool,
    ) -> Result<ResourceId, BlockError> {
        if self.session_resources(owner) >= self.async_limits.max_resources_per_session {
            return Err(BlockError::QuotaExceeded);
        }
        let index = StaticIndex::open(index_bytes, &url, bao::Hash::from(root.0), size)?;
        let id = self.next_resource_id;
        self.next_resource_id += 1;
        self.resources.insert(
            id,
            RegisteredResource {
                owner,
                origin,
                generation,
                url,
                index: Arc::new(index),
                transport,
                uses_https,
            },
        );
        Ok(ResourceId(id))
    }

    pub fn revoke_network_origin(&mut self, caller: SessionId, origin: &str) {
        let ids: Vec<_> = self
            .resources
            .iter()
            .filter(|(_, r)| r.owner == caller && r.uses_https && r.url.network_origin() == origin)
            .map(|(&id, _)| ResourceId(id))
            .collect();
        for id in ids {
            let _ = self.revoke_verified_resource(caller, id);
        }
    }

    pub fn revoke_verified_resource(
        &mut self,
        caller: SessionId,
        id: ResourceId,
    ) -> Result<bool, BlockError> {
        let Some(res) = self.resources.get(&id.0) else {
            return Ok(false);
        };
        if res.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        self.resources.remove(&id.0);
        self.cancel_inflight_matching(|req| req.resource == id);
        self.prefetch.revoke_resource(id, &self.demand_gate);
        Ok(true)
    }

    pub fn start_verified_read(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        let range = ByteRange::new(range.start, range.end)?;
        let res = self
            .resources
            .get(&resource.0)
            .ok_or(BlockError::NotFound)?;
        if res.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        if res.origin != *origin || res.generation != generation {
            return Err(BlockError::StaleGeneration);
        }
        if range.end >= res.index.size() {
            return Err(BlockError::InvalidRange);
        }
        if self.inflight.len() >= self.async_limits.max_inflight_total
            || self.session_inflight(caller) >= self.async_limits.max_inflight_per_session
        {
            return Err(BlockError::QuotaExceeded);
        }
        let len = self.check_budget(caller, range)?;
        let index = Arc::clone(&res.index);
        let url = res.url.clone();
        let transport = Arc::clone(&res.transport);
        let res_origin = res.origin.clone();
        let res_origin_bg = res_origin.clone();
        let res_gen = res.generation;
        let disk_cache = self.disk_cache.clone();
        let compression_limits = self.compression_limits;
        let prefetch = Arc::clone(&self.prefetch);

        // Prioridad estricta de demanda explícita: preemptar cualquier precarga en vuelo de la sesión.
        self.prefetch.preempt_session(caller, &self.demand_gate);
        let (host_ticket, worker_ticket) = self.demand_gate.acquire();

        let id = self.next_request_id;
        self.next_request_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let (tx, rx) = mpsc::sync_channel(1);

        self.reserve(caller, len);
        let spawned = thread::Builder::new()
            .name(format!("wasos-blk-{id}"))
            .spawn(move || {
                let _worker_ticket = worker_ticket;
                let result = fetch_and_verify_range(
                    caller,
                    &res_origin_bg,
                    res_gen,
                    resource,
                    &index,
                    &url,
                    range,
                    transport.as_ref(),
                    prefetch.as_ref(),
                    disk_cache.as_deref(),
                    compression_limits,
                    &cancel_bg,
                );
                if !cancel_bg.load(Ordering::Acquire) {
                    let _ = tx.try_send(result);
                }
            });
        if spawned.is_err() {
            host_ticket.release();
            self.release_reservation(caller, len);
            return Err(BlockError::TransportFailed);
        }

        self.inflight.insert(
            id,
            InFlightRead {
                owner: caller,
                origin: res_origin,
                generation: res_gen,
                resource,
                reserved_bytes: len,
                cancel,
                rx,
                _demand_ticket: host_ticket,
            },
        );
        Ok(ReadRequestId(id))
    }

    pub fn resource_info(
        &self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        index: usize,
    ) -> Option<AbiResourceInfo> {
        self.resources
            .iter()
            .filter(|(_, res)| {
                res.owner == caller && res.origin == *origin && res.generation == generation
            })
            .nth(index)
            .map(|(&id, res)| AbiResourceInfo {
                id: ResourceId(id),
                size: res.index.size(),
            })
    }

    pub fn poll_verified_read_bounded(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError> {
        let Some(req) = self.inflight.get(&request.0) else {
            return Err(BlockError::NotFound);
        };
        if req.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        if req.origin != *origin || req.generation != generation {
            let removed = self.inflight.remove(&request.0).unwrap();
            removed.cancel.store(true, Ordering::Release);
            self.release_reservation(removed.owner, removed.reserved_bytes);
            return Err(BlockError::StaleGeneration);
        }
        if max_len < req.reserved_bytes {
            return Err(BlockError::SizeMismatch);
        }
        self.poll_verified_read(caller, origin, generation, request)
    }

    pub fn poll_verified_read(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        request: ReadRequestId,
    ) -> Result<ReadPoll, BlockError> {
        let Some(req) = self.inflight.get(&request.0) else {
            return Err(BlockError::NotFound);
        };
        if req.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        if req.origin != *origin || req.generation != generation {
            let removed = self.inflight.remove(&request.0).unwrap();
            removed.cancel.store(true, Ordering::Release);
            self.release_reservation(removed.owner, removed.reserved_bytes);
            return Err(BlockError::StaleGeneration);
        }
        match req.rx.try_recv() {
            Err(TryRecvError::Empty) => Ok(ReadPoll::Pending),
            Err(TryRecvError::Disconnected) => {
                let removed = self.inflight.remove(&request.0).unwrap();
                self.release_reservation(removed.owner, removed.reserved_bytes);
                Err(BlockError::Cancelled)
            }
            Ok(Err(err)) => {
                let removed = self.inflight.remove(&request.0).unwrap();
                self.release_reservation(removed.owner, removed.reserved_bytes);
                Err(err)
            }
            Ok(Ok(bytes)) => {
                let removed = self.inflight.remove(&request.0).unwrap();
                self.release_reservation(removed.owner, removed.reserved_bytes);
                if bytes.len() != removed.reserved_bytes {
                    return Err(BlockError::SizeMismatch);
                }
                self.charge_gen_bytes(caller, removed.generation, bytes.len());
                Ok(ReadPoll::Ready(bytes))
            }
        }
    }

    pub fn cancel_verified_read(
        &mut self,
        caller: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        let Some(req) = self.inflight.get(&request.0) else {
            return Ok(false);
        };
        if req.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        let removed = self.inflight.remove(&request.0).unwrap();
        removed.cancel.store(true, Ordering::Release);
        self.release_reservation(removed.owner, removed.reserved_bytes);
        Ok(true)
    }

    pub fn invalidate_generation(&mut self, session: SessionId, current_generation: NavGeneration) {
        self.prefetch
            .invalidate_generation(session, current_generation, &self.demand_gate);
        self.cancel_inflight_matching(|req| {
            req.owner == session && req.generation != current_generation
        });
        self.resources
            .retain(|_, res| res.owner != session || res.generation == current_generation);
        self.release_gen_bytes_matching(|sid, gen_id| {
            sid == session.0 && gen_id != current_generation.0
        });
    }

    pub fn clear_https_resources(&mut self) {
        self.prefetch.clear_https(&self.demand_gate);
        let ids: Vec<ResourceId> = self
            .resources
            .iter()
            .filter(|(_, res)| res.uses_https)
            .map(|(&id, _)| ResourceId(id))
            .collect();
        self.cancel_inflight_matching(|req| ids.contains(&req.resource));
        self.resources.retain(|_, res| !res.uses_https);
    }

    pub fn clear_verified_resources(&mut self) {
        self.prefetch.clear_all(&self.demand_gate);
        self.cancel_inflight_matching(|_| true);
        self.resources.clear();
        self.release_gen_bytes_matching(|_, _| true);
    }

    pub fn set_prefetch_limits(&mut self, limits: BlockPrefetchLimits) -> Result<(), BlockError> {
        self.prefetch.set_limits(limits, &self.demand_gate)
    }

    pub fn prefetch_limits(&self) -> BlockPrefetchLimits {
        self.prefetch.limits()
    }

    pub fn revoke_prefetch_budget(&mut self) {
        self.prefetch.revoke_budget(&self.demand_gate);
    }

    pub fn revoke_session_prefetch(&mut self, session: SessionId) {
        self.prefetch.revoke_session(session, &self.demand_gate);
    }

    pub fn prefetch_stats(&self) -> BlockPrefetchStats {
        self.prefetch.stats()
    }

    pub fn start_verified_prefetch(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<Option<PrefetchRequestId>, BlockError> {
        let range = ByteRange::new(range.start, range.end)?;
        let res = self
            .resources
            .get(&resource.0)
            .ok_or(BlockError::NotFound)?;
        if res.owner != caller {
            return Err(BlockError::WrongOwner);
        }
        if res.origin != *origin || res.generation != generation {
            return Err(BlockError::StaleGeneration);
        }
        let size = res.index.size();
        if range.end >= size {
            return Err(BlockError::InvalidRange);
        }

        let first_block = range.start / BLOCK;
        let last_block = range.end / BLOCK;
        let mut candidate_blocks = Vec::new();
        for block_idx in first_block..=last_block {
            let block_start = block_idx * BLOCK;
            let block_len = (size - block_start).min(BLOCK) as usize;
            candidate_blocks.push((block_idx, block_len));
        }

        let index = Arc::clone(&res.index);
        let url = res.url.clone();
        let transport = Arc::clone(&res.transport);
        let res_origin = res.origin.clone();
        let res_gen = res.generation;
        let uses_https = res.uses_https;
        let root = index.root();
        let disk_cache = self.disk_cache.clone();
        let compression_limits = self.compression_limits;

        let job_id = self.next_prefetch_id;
        let admitted = self.prefetch.admit_job(
            job_id,
            caller,
            &res_origin,
            res_gen,
            resource,
            root,
            size,
            uses_https,
            candidate_blocks,
        )?;
        let Some(admitted) = admitted else {
            return Ok(None);
        };
        self.next_prefetch_id += 1;

        let prefetch = Arc::clone(&self.prefetch);
        let demand_gate = Arc::clone(&self.demand_gate);
        let cancel = admitted.cancel;
        let blocks = admitted.blocks;
        let spawned = thread::Builder::new()
            .name(format!("wasos-pf-{job_id}"))
            .spawn(move || {
                let _guard = PrefetchJobGuard::new(Arc::clone(&prefetch), job_id);
                let pack_size = index.pack_size();
                for (block_idx, block_len) in blocks {
                    if !demand_gate.wait_for_demand_idle(&cancel) {
                        break;
                    }
                    let block_start = block_idx * BLOCK;
                    let cached = if let Some(cache) = disk_cache.as_deref() {
                        match cache.get_verified_block(&res_origin, &index, block_idx) {
                            Ok(hit) => hit,
                            Err(BlockError::HashMismatch) => None,
                            Err(_) => {
                                prefetch.record_rejected_block(job_id);
                                break;
                            }
                        }
                    } else {
                        None
                    };
                    let (verified, raw_proof_opt) = if let Some(bytes) = cached {
                        (bytes, None)
                    } else {
                        let proof_range = match index.proof_range(block_start) {
                            Ok(r) => r,
                            Err(_) => {
                                prefetch.record_rejected_block(job_id);
                                break;
                            }
                        };
                        let resp =
                            match transport.fetch_range_cancellable(&url, proof_range, &cancel) {
                                Ok(r) => r,
                                Err(BlockError::Cancelled) => break,
                                Err(_) => {
                                    prefetch.record_rejected_block(job_id);
                                    break;
                                }
                            };
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        if resp.status != 206 {
                            prefetch.record_rejected_block(job_id);
                            break;
                        }
                        let parsed = match ContentRange::parse(&resp.content_range) {
                            Ok(p) => p,
                            Err(_) => {
                                prefetch.record_rejected_block(job_id);
                                break;
                            }
                        };
                        if !parsed.matches(proof_range) || parsed.total != pack_size {
                            prefetch.record_rejected_block(job_id);
                            break;
                        }
                        let (verified, raw_proof) = match index.decode_and_verify_wire_block(
                            block_idx,
                            &resp.body,
                            compression_limits,
                        ) {
                            Ok(pair) => pair,
                            Err(_) => {
                                prefetch.record_rejected_block(job_id);
                                break;
                            }
                        };
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        (verified, Some(raw_proof))
                    };
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let key = PrefetchKey::new(
                        caller,
                        &res_origin,
                        res_gen,
                        resource,
                        root,
                        size,
                        block_idx,
                    );
                    if !prefetch.commit_verified_block(job_id, key, verified, uses_https, block_len)
                    {
                        break;
                    }
                    if let (Some(cache), Some(raw_proof)) = (disk_cache.as_deref(), raw_proof_opt) {
                        if !cancel.load(Ordering::Acquire) {
                            let _ = cache.store_preverified_block(
                                &res_origin,
                                root,
                                size,
                                block_idx,
                                &raw_proof,
                            );
                        }
                    }
                }
            });
        if spawned.is_err() {
            self.prefetch.finish_job(job_id);
            return Err(BlockError::TransportFailed);
        }
        Ok(Some(PrefetchRequestId(job_id)))
    }

    pub fn cancel_verified_prefetch(
        &mut self,
        caller: SessionId,
        request: PrefetchRequestId,
    ) -> Result<bool, BlockError> {
        self.prefetch.cancel_job(caller, request, &self.demand_gate)
    }
}
