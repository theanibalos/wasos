/// Referencia opaca fuera del bus ligada a una generación para evitar reutilización.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BufferHandle {
    pub id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeaseId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferRights {
    Read,
    Write,
    ReadWrite,
}

impl BufferRights {
    pub const fn can_read(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub const fn can_write(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BufferError {
    InvalidLimits,
    InvalidSize,
    QuotaExceeded,
    OutOfBounds,
    WrongOwner,
    ReadOnly,
    NotSealed,
    Sealed,
    ActiveLeases,
    StaleHandle,
    InvalidLease,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRange {
    pub offset: usize,
    pub len: usize,
}

impl BufferRange {
    pub const fn checked(offset: usize, len: usize, capacity: usize) -> Result<Self, BufferError> {
        let Some(end) = offset.checked_add(len) else {
            return Err(BufferError::OutOfBounds);
        };
        if end > capacity {
            return Err(BufferError::OutOfBounds);
        }
        Ok(Self { offset, len })
    }

    pub const fn end(self) -> Option<usize> {
        self.offset.checked_add(self.len)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataPlaneLimits {
    pub max_buffers: usize,
    pub max_buffer_bytes: usize,
    pub max_session_bytes: usize,
    pub max_total_bytes: usize,
}

impl DataPlaneLimits {
    pub const fn new(
        max_buffers: usize,
        max_buffer_bytes: usize,
        max_session_bytes: usize,
        max_total_bytes: usize,
    ) -> Result<Self, BufferError> {
        if max_buffers == 0
            || max_buffer_bytes == 0
            || max_session_bytes < max_buffer_bytes
            || max_total_bytes < max_session_bytes
        {
            return Err(BufferError::InvalidLimits);
        }
        Ok(Self {
            max_buffers,
            max_buffer_bytes,
            max_session_bytes,
            max_total_bytes,
        })
    }
}

impl Default for DataPlaneLimits {
    fn default() -> Self {
        Self {
            max_buffers: 64,
            max_buffer_bytes: 1024 * 1024,
            max_session_bytes: 4 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}
