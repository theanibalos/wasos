use crate::net::NetUrl;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockError {
    InvalidLimits,
    InvalidRange,
    InvalidContentRange,
    SizeMismatch,
    HashMismatch,
    QuotaExceeded,
    TransportFailed,
    WrongOwner,
    StaleGeneration,
    NotFound,
    Cancelled,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Blake3Hash(pub [u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReadRequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadPoll {
    Pending,
    Ready(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsyncBlockLimits {
    pub max_resources_per_session: usize,
    pub max_inflight_per_session: usize,
    pub max_inflight_total: usize,
}

impl AsyncBlockLimits {
    pub const fn new(
        max_resources_per_session: usize,
        max_inflight_per_session: usize,
        max_inflight_total: usize,
    ) -> Result<Self, BlockError> {
        if max_resources_per_session == 0
            || max_inflight_per_session == 0
            || max_inflight_total == 0
            || max_inflight_per_session > max_inflight_total
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_resources_per_session,
            max_inflight_per_session,
            max_inflight_total,
        })
    }
}

impl Default for AsyncBlockLimits {
    fn default() -> Self {
        Self {
            max_resources_per_session: 16,
            max_inflight_per_session: 4,
            max_inflight_total: 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockDiskCacheLimits {
    pub max_entry_bytes: usize,
    pub max_bytes_per_origin: u64,
    pub max_total_bytes: u64,
    pub max_entries_per_origin: usize,
    pub max_total_entries: usize,
}

impl BlockDiskCacheLimits {
    pub const fn new(
        max_entry_bytes: usize,
        max_bytes_per_origin: u64,
        max_total_bytes: u64,
        max_entries_per_origin: usize,
        max_total_entries: usize,
    ) -> Result<Self, BlockError> {
        if max_entry_bytes == 0
            || max_bytes_per_origin == 0
            || max_total_bytes == 0
            || max_entries_per_origin == 0
            || max_total_entries == 0
            || (max_entry_bytes as u64) > max_bytes_per_origin
            || max_bytes_per_origin > max_total_bytes
            || max_entries_per_origin > max_total_entries
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_entry_bytes,
            max_bytes_per_origin,
            max_total_bytes,
            max_entries_per_origin,
            max_total_entries,
        })
    }
}

impl Default for BlockDiskCacheLimits {
    fn default() -> Self {
        Self {
            max_entry_bytes: 128 * 1024,
            max_bytes_per_origin: 8 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024,
            max_entries_per_origin: 128,
            max_total_entries: 512,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockDiskCacheStats {
    pub entries: usize,
    pub total_bytes: u64,
    pub origins: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub revalidation_failures: u64,
}

pub const BLOCK_COMPRESSION_MAX_BYTES: usize = 256 * 1024;
pub const BLOCK_COMPRESSION_MAX_RATIO: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BlockCompressionCodec {
    Raw = 0,
    Lz4 = 1,
}

impl BlockCompressionCodec {
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Raw),
            1 => Some(Self::Lz4),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockCompressionLimits {
    pub max_compressed_bytes: usize,
    pub max_uncompressed_bytes: usize,
    pub max_expansion_ratio: usize,
}

impl BlockCompressionLimits {
    pub const fn new(
        max_compressed_bytes: usize,
        max_uncompressed_bytes: usize,
        max_expansion_ratio: usize,
    ) -> Result<Self, BlockError> {
        if max_compressed_bytes == 0
            || max_uncompressed_bytes == 0
            || max_expansion_ratio == 0
            || max_compressed_bytes > BLOCK_COMPRESSION_MAX_BYTES
            || max_uncompressed_bytes > BLOCK_COMPRESSION_MAX_BYTES
            || max_expansion_ratio > BLOCK_COMPRESSION_MAX_RATIO
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_compressed_bytes,
            max_uncompressed_bytes,
            max_expansion_ratio,
        })
    }
}

impl Default for BlockCompressionLimits {
    fn default() -> Self {
        Self {
            max_compressed_bytes: 80 * 1024,
            max_uncompressed_bytes: 80 * 1024,
            max_expansion_ratio: 16,
        }
    }
}

pub const BLOCK_PREFETCH_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const BLOCK_PREFETCH_MAX_BLOCKS: usize = 32;
pub const BLOCK_PREFETCH_MAX_INFLIGHT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrefetchRequestId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockPrefetchLimits {
    pub max_blocks_per_request: usize,
    pub max_bytes_per_session: usize,
    pub max_total_bytes: usize,
    pub max_inflight_per_session: usize,
    pub max_inflight_total: usize,
}

impl BlockPrefetchLimits {
    pub const fn new(
        max_blocks_per_request: usize,
        max_bytes_per_session: usize,
        max_total_bytes: usize,
        max_inflight_per_session: usize,
        max_inflight_total: usize,
    ) -> Result<Self, BlockError> {
        if max_blocks_per_request == 0
            || max_bytes_per_session == 0
            || max_total_bytes == 0
            || max_inflight_per_session == 0
            || max_inflight_total == 0
            || max_blocks_per_request > BLOCK_PREFETCH_MAX_BLOCKS
            || max_bytes_per_session > max_total_bytes
            || max_total_bytes > BLOCK_PREFETCH_MAX_BYTES
            || max_inflight_per_session > max_inflight_total
            || max_inflight_total > BLOCK_PREFETCH_MAX_INFLIGHT
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_blocks_per_request,
            max_bytes_per_session,
            max_total_bytes,
            max_inflight_per_session,
            max_inflight_total,
        })
    }
}

impl Default for BlockPrefetchLimits {
    fn default() -> Self {
        Self {
            max_blocks_per_request: 4,
            max_bytes_per_session: 512 * 1024,
            max_total_bytes: 2 * 1024 * 1024,
            max_inflight_per_session: 1,
            max_inflight_total: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockPrefetchStats {
    pub enabled: bool,
    pub cached_blocks: usize,
    pub cached_bytes: usize,
    pub inflight_jobs: usize,
    pub reserved_bytes: usize,
    pub completed_blocks: u64,
    pub cache_hits: u64,
    pub cancelled_jobs: u64,
    pub preempted_jobs: u64,
    pub rejected_blocks: u64,
    pub evictions: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub fn new(start: u64, end: u64) -> Result<Self, BlockError> {
        let Some(diff) = end.checked_sub(start) else {
            return Err(BlockError::InvalidRange);
        };
        if diff.checked_add(1).is_none() {
            return Err(BlockError::InvalidRange);
        }
        Ok(Self { start, end })
    }

    pub fn len(self) -> u64 {
        (self.end - self.start) + 1
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn to_header_value(self) -> String {
        format!("bytes={}-{}", self.start, self.end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

impl ContentRange {
    pub fn parse(raw: &str) -> Result<Self, BlockError> {
        let Some(rest) = raw.strip_prefix("bytes ") else {
            return Err(BlockError::InvalidContentRange);
        };
        let Some((bounds, total_str)) = rest.split_once('/') else {
            return Err(BlockError::InvalidContentRange);
        };
        let Some((start_str, end_str)) = bounds.split_once('-') else {
            return Err(BlockError::InvalidContentRange);
        };
        let start = parse_ascii_u64(start_str).ok_or(BlockError::InvalidContentRange)?;
        let end = parse_ascii_u64(end_str).ok_or(BlockError::InvalidContentRange)?;
        let total = parse_ascii_u64(total_str).ok_or(BlockError::InvalidContentRange)?;
        if total == 0 || start > end || end >= total {
            return Err(BlockError::InvalidContentRange);
        }
        if (end - start).checked_add(1).is_none() {
            return Err(BlockError::InvalidContentRange);
        }
        Ok(Self { start, end, total })
    }

    pub fn len(self) -> u64 {
        (self.end - self.start) + 1
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn matches(self, requested: ByteRange) -> bool {
        self.start == requested.start && self.end == requested.end
    }
}

fn parse_ascii_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLimits {
    pub max_block_bytes: usize,
    pub max_bytes_per_session: usize,
    pub max_total_bytes: usize,
}

impl BlockLimits {
    pub const fn new(
        max_block_bytes: usize,
        max_bytes_per_session: usize,
        max_total_bytes: usize,
    ) -> Result<Self, BlockError> {
        if max_block_bytes == 0
            || max_bytes_per_session == 0
            || max_total_bytes == 0
            || max_block_bytes > max_bytes_per_session
            || max_bytes_per_session > max_total_bytes
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_block_bytes,
            max_bytes_per_session,
            max_total_bytes,
        })
    }
}

impl Default for BlockLimits {
    fn default() -> Self {
        Self {
            max_block_bytes: 1024 * 1024,
            max_bytes_per_session: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeResponse {
    pub status: u16,
    pub content_range: String,
    pub body: Vec<u8>,
}

/// Un MiB de datos más espacio para las pruebas Bao de cada bloque de 64 KiB.
pub const MAX_BAO_RANGE_BYTES: usize = 1152 * 1024;

pub trait RangeTransport {
    /// Tope por petición, antes de emitir tráfico. Una cuota rechazada no se reintenta.
    fn max_range_bytes(&self) -> usize {
        MAX_BAO_RANGE_BYTES
    }

    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError>;

    fn fetch_range_cancellable(
        &self,
        url: &NetUrl,
        range: ByteRange,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<RangeResponse, BlockError> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(BlockError::Cancelled);
        }
        self.fetch_range(url, range)
    }
}
