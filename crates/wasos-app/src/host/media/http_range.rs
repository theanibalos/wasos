//! Fuente por rangos. Solo se usa desde el hilo de reproducción.
use super::source::MediaRangeReader;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use wasos_protocol::MediaError;

pub(in crate::host) type AuthorizedRangeOpener = Box<
    dyn FnOnce(&AtomicBool) -> Result<(crate::host::https::BoundRangeReadFn, u64), MediaError>
        + Send,
>;

pub(super) struct HttpRangeSource {
    read: crate::host::https::BoundRangeReadFn,
    total_len: u64,
    cancel: Arc<AtomicBool>,
}

impl HttpRangeSource {
    pub(super) fn open(
        opener: AuthorizedRangeOpener,
        cancel: Arc<AtomicBool>,
    ) -> Result<(Self, u64), MediaError> {
        if cancel.load(Ordering::Acquire) {
            return Err(MediaError::Unavailable);
        }
        let (read, total_len) = opener(&cancel)?;
        if total_len == 0 || total_len > i64::MAX as u64 {
            return Err(MediaError::InvalidRange);
        }
        Ok((
            Self {
                read,
                total_len,
                cancel,
            },
            total_len,
        ))
    }
}

impl MediaRangeReader for HttpRangeSource {
    fn len(&self) -> u64 {
        self.total_len
    }

    fn is_revoked(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn read_exact_checked(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        (self.read)(offset, len, &self.cancel).map_err(|_| MediaError::Crashed)
    }
}
