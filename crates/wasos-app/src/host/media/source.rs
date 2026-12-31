//! Contrato neutral del host para leer rangos de bytes multimedia sin dependencias de red.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use wasos_protocol::MediaError;

/// Señal compartida para revocar y cancelar lectores multimedia activos.
#[derive(Clone, Default)]
pub struct MediaReaderCancel(Arc<AtomicBool>);

impl MediaReaderCancel {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn revoke(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_revoked(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn as_atomic(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

/// Lector neutral de rangos para fuentes locales, en memoria o remotas.
pub trait MediaRangeReader: Send {
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn is_revoked(&self) -> bool {
        false
    }

    fn read_exact_checked(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError>;

    /// Valida revocación y límites antes de reservar memoria o ejecutar I/O.
    fn read_range(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        if self.is_revoked() {
            return Err(MediaError::Unavailable);
        }
        let end = offset
            .checked_add(len as u64)
            .ok_or(MediaError::InvalidRange)?;
        if end > self.len() {
            return Err(MediaError::InvalidRange);
        }
        if len == 0 {
            return Ok(Vec::new());
        }
        self.read_exact_checked(offset, len)
    }
}

/// Lector de rangos respaldado por un buffer inmutable en memoria.
#[derive(Clone)]
pub struct MemoryMediaReader {
    data: Arc<[u8]>,
    cancel: MediaReaderCancel,
}

impl MemoryMediaReader {
    pub fn new(data: Vec<u8>) -> (Self, MediaReaderCancel) {
        let cancel = MediaReaderCancel::new();
        let reader = Self {
            data: Arc::from(data),
            cancel: cancel.clone(),
        };
        (reader, cancel)
    }
}

impl MediaRangeReader for MemoryMediaReader {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn is_revoked(&self) -> bool {
        self.cancel.is_revoked()
    }

    fn read_exact_checked(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let start = usize::try_from(offset).map_err(|_| MediaError::InvalidRange)?;
        let end = start.checked_add(len).ok_or(MediaError::InvalidRange)?;
        let slice = self.data.get(start..end).ok_or(MediaError::InvalidRange)?;
        Ok(slice.to_vec())
    }
}

/// Lector de rangos respaldado por un archivo local ya abierto y fijado por el host.
#[derive(Clone)]
pub struct FileMediaReader {
    #[cfg(unix)]
    file: Arc<std::fs::File>,
    #[cfg(not(unix))]
    file: Arc<std::sync::Mutex<std::fs::File>>,
    len: u64,
    cancel: MediaReaderCancel,
}

impl FileMediaReader {
    pub fn new(file: std::fs::File, len: u64) -> (Self, MediaReaderCancel) {
        let cancel = MediaReaderCancel::new();
        let reader = Self {
            #[cfg(unix)]
            file: Arc::new(file),
            #[cfg(not(unix))]
            file: Arc::new(std::sync::Mutex::new(file)),
            len,
            cancel: cancel.clone(),
        };
        (reader, cancel)
    }

    pub fn from_file(file: std::fs::File, len: u64) -> Self {
        Self::new(file, len).0
    }
}

impl MediaRangeReader for FileMediaReader {
    fn len(&self) -> u64 {
        self.len
    }

    fn is_revoked(&self) -> bool {
        self.cancel.is_revoked()
    }

    fn read_exact_checked(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let mut buf = vec![0u8; len];
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let mut read = 0usize;
            while read < len {
                let n = self
                    .file
                    .read_at(&mut buf[read..], offset + read as u64)
                    .map_err(|_| MediaError::Crashed)?;
                if n == 0 {
                    return Err(MediaError::Crashed);
                }
                read += n;
            }
        }
        #[cfg(not(unix))]
        {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| MediaError::Crashed)?;
            file.read_exact(&mut buf).map_err(|_| MediaError::Crashed)?;
        }
        Ok(buf)
    }
}

#[allow(dead_code)]
pub(crate) type MediaReaderFactory<'a> =
    &'a mut dyn FnMut() -> Result<Box<dyn MediaRangeReader>, MediaError>;
