//! Lector verificado por rangos de bytes y verificación SHA-256 o Bao/BLAKE3 para WasOS.
mod async_reader;
mod compress;
mod disk_cache;
mod prefetch;
mod static_bao;
pub use compress::{BLOCK_FRAME_HEADER_LEN, decode_block_frame, encode_block_frame};
pub use disk_cache::DiskBlockCache;
pub use static_bao::{
    StaticIndex, publish_bao, publish_bao_compressed, publish_bao_compressed_with_limits,
};

use async_reader::{InFlightRead, RegisteredResource};
use prefetch::{DemandGate, PrefetchStore};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use wasos_protocol::{
    AsyncBlockLimits, BlockCompressionLimits, BlockError, BlockLimits, ByteRange, ContentHash,
    ContentRange, NetUrl, Provider, RangeResponse, RangeTransport, SessionId, sha256,
};

pub const BLOCKS_PROVIDER_ID: u64 = 14;

/// Lector acotado de rangos de bytes con validación de cuotas, `Content-Range` y hash por bloque.
pub struct BlockReader {
    limits: BlockLimits,
    async_limits: AsyncBlockLimits,
    compression_limits: BlockCompressionLimits,
    session_bytes: BTreeMap<u64, usize>,
    gen_resource_bytes: BTreeMap<(u64, u64), usize>,
    reserved_session_bytes: BTreeMap<u64, usize>,
    total_bytes: usize,
    reserved_total_bytes: usize,
    next_resource_id: u64,
    next_request_id: u64,
    next_prefetch_id: u64,
    resources: BTreeMap<u64, RegisteredResource>,
    inflight: BTreeMap<u64, InFlightRead>,
    disk_cache: Option<Arc<DiskBlockCache>>,
    demand_gate: Arc<DemandGate>,
    prefetch: Arc<PrefetchStore>,
}

impl Default for BlockReader {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for BlockReader {
    fn id(&self) -> u64 {
        BLOCKS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl BlockReader {
    pub fn new() -> Self {
        Self {
            limits: BlockLimits::default(),
            async_limits: AsyncBlockLimits::default(),
            compression_limits: BlockCompressionLimits::default(),
            session_bytes: BTreeMap::new(),
            gen_resource_bytes: BTreeMap::new(),
            reserved_session_bytes: BTreeMap::new(),
            total_bytes: 0,
            reserved_total_bytes: 0,
            next_resource_id: 1,
            next_request_id: 1,
            next_prefetch_id: 1,
            resources: BTreeMap::new(),
            inflight: BTreeMap::new(),
            disk_cache: None,
            demand_gate: Arc::new(DemandGate::new()),
            prefetch: Arc::new(PrefetchStore::new()),
        }
    }

    pub fn with_limits(limits: BlockLimits) -> Result<Self, BlockError> {
        let validated = BlockLimits::new(
            limits.max_block_bytes,
            limits.max_bytes_per_session,
            limits.max_total_bytes,
        )?;
        Ok(Self {
            limits: validated,
            async_limits: AsyncBlockLimits::default(),
            compression_limits: BlockCompressionLimits::default(),
            session_bytes: BTreeMap::new(),
            gen_resource_bytes: BTreeMap::new(),
            reserved_session_bytes: BTreeMap::new(),
            total_bytes: 0,
            reserved_total_bytes: 0,
            next_resource_id: 1,
            next_request_id: 1,
            next_prefetch_id: 1,
            resources: BTreeMap::new(),
            inflight: BTreeMap::new(),
            disk_cache: None,
            demand_gate: Arc::new(DemandGate::new()),
            prefetch: Arc::new(PrefetchStore::new()),
        })
    }

    pub fn limits(&self) -> BlockLimits {
        self.limits
    }

    pub fn compression_limits(&self) -> BlockCompressionLimits {
        self.compression_limits
    }

    pub fn set_compression_limits(
        &mut self,
        limits: BlockCompressionLimits,
    ) -> Result<(), BlockError> {
        let validated = BlockCompressionLimits::new(
            limits.max_compressed_bytes,
            limits.max_uncompressed_bytes,
            limits.max_expansion_ratio,
        )?;
        self.compression_limits = validated;
        Ok(())
    }

    pub fn session_bytes(&self, session: SessionId) -> usize {
        self.session_bytes.get(&session.0).copied().unwrap_or(0)
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn read_block(
        &mut self,
        session: SessionId,
        url: &NetUrl,
        range: ByteRange,
        expected_hash: ContentHash,
        transport: &dyn RangeTransport,
    ) -> Result<Vec<u8>, BlockError> {
        let range = ByteRange::new(range.start, range.end)?;
        let expected_len = self.check_budget(session, range)?;
        let resp = transport.fetch_range(url, range)?;
        if resp.status != 206 {
            return Err(BlockError::InvalidContentRange);
        }
        let parsed = ContentRange::parse(&resp.content_range)?;
        if !parsed.matches(range) {
            return Err(BlockError::InvalidContentRange);
        }
        if resp.body.len() != expected_len {
            return Err(BlockError::SizeMismatch);
        }
        if sha256(&resp.body) != expected_hash {
            return Err(BlockError::HashMismatch);
        }

        self.charge(session, expected_len);
        Ok(resp.body)
    }

    /// Verifica una porción Bao completa antes de publicar bytes o cobrar cuota.
    /// El host obtiene la raíz y el tamaño de una fuente de confianza independiente.
    pub fn read_bao_slice(
        &mut self,
        session: SessionId,
        range: ByteRange,
        root: bao::Hash,
        resource_size: u64,
        proof: &[u8],
    ) -> Result<Vec<u8>, BlockError> {
        let range = ByteRange::new(range.start, range.end)?;
        if range.end >= resource_size {
            return Err(BlockError::InvalidRange);
        }
        let len = self.check_budget(session, range)?;
        // Bao incluye chunks de 1024 B y padres de 64 B. Reservar margen para
        // dos chunks parciales, dos caminos de hasta 54 niveles y la cabecera.
        let max_proof = len.saturating_add(len / 16).saturating_add(10 * 1024);
        if proof.len() > max_proof {
            return Err(BlockError::QuotaExceeded);
        }
        if proof.len() < len || !proof.starts_with(&resource_size.to_le_bytes()) {
            return Err(BlockError::SizeMismatch);
        }
        let mut decoder = bao::decode::SliceDecoder::new(proof, &root, range.start, range.len());
        let mut bytes = vec![0; len];
        decoder
            .read_exact(&mut bytes)
            .map_err(|err| match err.kind() {
                ErrorKind::UnexpectedEof => BlockError::SizeMismatch,
                _ => BlockError::HashMismatch,
            })?;
        if !decoder.into_inner().is_empty() {
            return Err(BlockError::SizeMismatch);
        }
        self.charge(session, len);
        Ok(bytes)
    }

    fn check_budget(&self, session: SessionId, range: ByteRange) -> Result<usize, BlockError> {
        let len = usize::try_from(range.len()).map_err(|_| BlockError::QuotaExceeded)?;
        let session_used = self
            .session_bytes(session)
            .checked_add(self.session_reserved_bytes(session))
            .ok_or(BlockError::QuotaExceeded)?;
        let session_after = session_used
            .checked_add(len)
            .ok_or(BlockError::QuotaExceeded)?;
        let total_used = self
            .total_bytes
            .checked_add(self.reserved_total_bytes)
            .ok_or(BlockError::QuotaExceeded)?;
        let total_after = total_used
            .checked_add(len)
            .ok_or(BlockError::QuotaExceeded)?;
        if len > self.limits.max_block_bytes
            || session_after > self.limits.max_bytes_per_session
            || total_after > self.limits.max_total_bytes
        {
            return Err(BlockError::QuotaExceeded);
        }
        Ok(len)
    }

    fn charge(&mut self, session: SessionId, len: usize) {
        *self.session_bytes.entry(session.0).or_insert(0) += len;
        self.total_bytes += len;
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.prefetch.revoke_session(session, &self.demand_gate);
        let ids: Vec<u64> = self
            .inflight
            .iter()
            .filter(|(_, req)| req.owner == session)
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            if let Some(req) = self.inflight.remove(&id) {
                req.cancel.store(true, Ordering::Release);
            }
        }
        self.resources.retain(|_, res| res.owner != session);
        self.gen_resource_bytes
            .retain(|&(sid, _), _| sid != session.0);
        if let Some(res_used) = self.reserved_session_bytes.remove(&session.0) {
            self.reserved_total_bytes = self.reserved_total_bytes.saturating_sub(res_used);
        }
        if let Some(used) = self.session_bytes.remove(&session.0) {
            self.total_bytes = self.total_bytes.saturating_sub(used);
        }
    }

    pub fn clear_all(&mut self) {
        self.prefetch.clear_all(&self.demand_gate);
        for req in self.inflight.values() {
            req.cancel.store(true, Ordering::Release);
        }
        self.inflight.clear();
        self.resources.clear();
        self.gen_resource_bytes.clear();
        self.reserved_session_bytes.clear();
        self.reserved_total_bytes = 0;
        self.session_bytes.clear();
        self.total_bytes = 0;
        self.disk_cache = None;
    }
}

/// Servidor simulado de rangos que registra exactamente los intervalos consultados.
pub struct SimRangeServer {
    dataset: Vec<u8>,
    requests: RefCell<Vec<ByteRange>>,
    served_bytes: Cell<usize>,
    next_override: RefCell<Option<RangeResponse>>,
}

impl SimRangeServer {
    pub fn new(dataset: Vec<u8>) -> Self {
        Self {
            dataset,
            requests: RefCell::new(Vec::new()),
            served_bytes: Cell::new(0),
            next_override: RefCell::new(None),
        }
    }

    pub fn set_next_override(&self, resp: RangeResponse) {
        self.next_override.replace(Some(resp));
    }

    pub fn requests(&self) -> Vec<ByteRange> {
        self.requests.borrow().clone()
    }

    pub fn served_bytes(&self) -> usize {
        self.served_bytes.get()
    }
}

impl RangeTransport for SimRangeServer {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        self.requests.borrow_mut().push(range);
        if let Some(resp) = self.next_override.borrow_mut().take() {
            return Ok(resp);
        }
        let total = self.dataset.len() as u64;
        if range.start > range.end || range.end >= total {
            return Err(BlockError::InvalidContentRange);
        }
        let start = range.start as usize;
        let end = range.end as usize;
        let slice = self.dataset[start..=end].to_vec();
        self.served_bytes.set(self.served_bytes.get() + slice.len());
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{total}", range.start, range.end),
            body: slice,
        })
    }
}
