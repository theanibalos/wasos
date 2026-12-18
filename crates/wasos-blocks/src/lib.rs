//! Lector verificado por rangos de bytes y verificación SHA-256 por bloque para WasOS.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use wasos_protocol::{
    BlockError, BlockLimits, ByteRange, ContentHash, ContentRange, NetUrl, Provider, RangeResponse,
    RangeTransport, SessionId, sha256,
};

pub const BLOCKS_PROVIDER_ID: u64 = 14;

/// Lector acotado de rangos de bytes con validación de cuotas, `Content-Range` y hash por bloque.
pub struct BlockReader {
    limits: BlockLimits,
    session_bytes: BTreeMap<u64, usize>,
    total_bytes: usize,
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
            session_bytes: BTreeMap::new(),
            total_bytes: 0,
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
            session_bytes: BTreeMap::new(),
            total_bytes: 0,
        })
    }

    pub fn limits(&self) -> BlockLimits {
        self.limits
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
        let expected_len = usize::try_from(range.len()).map_err(|_| BlockError::QuotaExceeded)?;
        if expected_len > self.limits.max_block_bytes {
            return Err(BlockError::QuotaExceeded);
        }
        let used_session = self.session_bytes(session);
        if used_session.saturating_add(expected_len) > self.limits.max_bytes_per_session {
            return Err(BlockError::QuotaExceeded);
        }
        if self.total_bytes.saturating_add(expected_len) > self.limits.max_total_bytes {
            return Err(BlockError::QuotaExceeded);
        }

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

        *self.session_bytes.entry(session.0).or_insert(0) += expected_len;
        self.total_bytes += expected_len;
        Ok(resp.body)
    }

    pub fn close_session(&mut self, session: SessionId) {
        if let Some(used) = self.session_bytes.remove(&session.0) {
            self.total_bytes = self.total_bytes.saturating_sub(used);
        }
    }

    pub fn clear_all(&mut self) {
        self.session_bytes.clear();
        self.total_bytes = 0;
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
