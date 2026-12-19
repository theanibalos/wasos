#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpsError {
    InvalidLimits,
    InvalidCertificate,
    TooLarge,
    IncompleteDownload,
    HttpStatus(u16),
    InvalidResponse,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpsLimits {
    pub max_download_bytes: usize,
    pub max_header_bytes: usize,
    pub timeout_ms: u64,
}

impl HttpsLimits {
    pub const fn new(
        max_download_bytes: usize,
        max_header_bytes: usize,
        timeout_ms: u64,
    ) -> Result<Self, HttpsError> {
        if max_download_bytes == 0 || max_header_bytes == 0 || timeout_ms == 0 {
            return Err(HttpsError::InvalidLimits);
        }
        Ok(Self {
            max_download_bytes,
            max_header_bytes,
            timeout_ms,
        })
    }
}

impl Default for HttpsLimits {
    fn default() -> Self {
        Self {
            max_download_bytes: 1024 * 1024,
            max_header_bytes: 16 * 1024,
            timeout_ms: 5_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadResult {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}
