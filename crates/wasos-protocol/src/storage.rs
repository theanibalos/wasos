//! Contrato de almacenamiento clave-valor persistente aislado por `VerifiedOrigin`.

use crate::{SessionId, VerifiedOrigin};

/// Códigos de retorno de la ABI `wasos_v0` para almacenamiento clave-valor por origen (`KV01`).
pub const STORAGE_ABI_OK: i32 = 0;
pub const STORAGE_ABI_NOT_FOUND: i32 = -1;
pub const STORAGE_ABI_INVALID_KEY: i32 = -2;
pub const STORAGE_ABI_INVALID_PTR: i32 = -3;
pub const STORAGE_ABI_QUOTA: i32 = -4;
pub const STORAGE_ABI_UNAVAILABLE: i32 = -5;
pub const STORAGE_ABI_STALE: i32 = -6;
pub const STORAGE_ABI_BUFFER_TOO_SMALL: i32 = -7;
pub const STORAGE_ABI_ERROR: i32 = -8;

/// Identificador máximo de una clave en bytes ASCII.
pub const STORAGE_KEY_MAX_BYTES: usize = 128;

/// Valores por defecto de cuotas de almacenamiento por origen y globales.
pub const STORAGE_DEFAULT_MAX_ORIGINS: usize = 64;
pub const STORAGE_DEFAULT_MAX_KEYS_PER_ORIGIN: usize = 256;
pub const STORAGE_DEFAULT_MAX_VALUE_BYTES: usize = 256 * 1024;
pub const STORAGE_DEFAULT_ORIGIN_QUOTA_BYTES: u64 = 4 * 1024 * 1024;
pub const STORAGE_DEFAULT_TOTAL_QUOTA_BYTES: u64 = 64 * 1024 * 1024;

/// Techos duros para evitar configuraciones sin cota.
pub const STORAGE_HARD_MAX_ORIGINS: usize = 4096;
pub const STORAGE_HARD_MAX_KEYS_PER_ORIGIN: usize = 10_000;
pub const STORAGE_HARD_MAX_VALUE_BYTES: usize = 16 * 1024 * 1024;

/// Errores del servicio de almacenamiento persistente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    InvalidLimits,
    InvalidKey,
    InvalidOrigin,
    QuotaExceeded,
    KeyLimitReached,
    OriginLimitReached,
    ValueTooLarge,
    NotFound,
    SymlinkDenied,
    CorruptedState,
    IoError,
    Unavailable,
}

impl StorageError {
    pub const fn to_abi_code(self) -> i32 {
        match self {
            Self::NotFound => STORAGE_ABI_NOT_FOUND,
            Self::InvalidKey => STORAGE_ABI_INVALID_KEY,
            Self::InvalidLimits => STORAGE_ABI_INVALID_PTR,
            Self::InvalidOrigin => STORAGE_ABI_STALE,
            Self::QuotaExceeded
            | Self::KeyLimitReached
            | Self::OriginLimitReached
            | Self::ValueTooLarge => STORAGE_ABI_QUOTA,
            Self::Unavailable => STORAGE_ABI_UNAVAILABLE,
            Self::SymlinkDenied | Self::CorruptedState | Self::IoError => STORAGE_ABI_ERROR,
        }
    }
}

/// Límites estrictos de almacenamiento por origen y totales.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageLimits {
    pub max_origins: usize,
    pub max_keys_per_origin: usize,
    pub max_value_bytes: usize,
    pub max_origin_bytes: u64,
    pub max_total_bytes: u64,
}

impl StorageLimits {
    pub const fn new(
        max_origins: usize,
        max_keys_per_origin: usize,
        max_value_bytes: usize,
        max_origin_bytes: u64,
        max_total_bytes: u64,
    ) -> Result<Self, StorageError> {
        if max_origins == 0
            || max_origins > STORAGE_HARD_MAX_ORIGINS
            || max_keys_per_origin == 0
            || max_keys_per_origin > STORAGE_HARD_MAX_KEYS_PER_ORIGIN
            || max_value_bytes == 0
            || max_value_bytes > STORAGE_HARD_MAX_VALUE_BYTES
            || max_origin_bytes == 0
            || max_total_bytes == 0
        {
            return Err(StorageError::InvalidLimits);
        }
        if (max_value_bytes as u64) > max_origin_bytes || max_origin_bytes > max_total_bytes {
            return Err(StorageError::InvalidLimits);
        }
        Ok(Self {
            max_origins,
            max_keys_per_origin,
            max_value_bytes,
            max_origin_bytes,
            max_total_bytes,
        })
    }
}

impl Default for StorageLimits {
    fn default() -> Self {
        Self {
            max_origins: STORAGE_DEFAULT_MAX_ORIGINS,
            max_keys_per_origin: STORAGE_DEFAULT_MAX_KEYS_PER_ORIGIN,
            max_value_bytes: STORAGE_DEFAULT_MAX_VALUE_BYTES,
            max_origin_bytes: STORAGE_DEFAULT_ORIGIN_QUOTA_BYTES,
            max_total_bytes: STORAGE_DEFAULT_TOTAL_QUOTA_BYTES,
        }
    }
}

/// Estadísticas agregadas del servicio de almacenamiento.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageStats {
    pub active_origins: usize,
    pub total_keys: usize,
    pub total_bytes: u64,
    pub persistent: bool,
}

/// Clave validada y segura para almacenamiento por origen.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StorageKey(String);

impl StorageKey {
    pub fn new(raw: &str) -> Result<Self, StorageError> {
        let bytes = raw.as_bytes();
        if bytes.is_empty()
            || bytes.len() > STORAGE_KEY_MAX_BYTES
            || bytes[0] == b'.'
            || raw.contains("..")
            || !bytes
                .iter()
                .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_'))
        {
            return Err(StorageError::InvalidKey);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Puente abstracto para operaciones de almacenamiento aisladas por `VerifiedOrigin`.
pub trait StorageBridge {
    fn get(&self, origin: &VerifiedOrigin, key: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn set(&mut self, origin: &VerifiedOrigin, key: &str, value: &[u8])
    -> Result<(), StorageError>;
    fn delete(&mut self, origin: &VerifiedOrigin, key: &str) -> Result<bool, StorageError>;
    fn list_keys(&self, origin: &VerifiedOrigin) -> Result<Vec<String>, StorageError>;
    fn clear_origin(&mut self, origin: &VerifiedOrigin) -> Result<(), StorageError>;
    fn origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, StorageError>;
}

/// Puente ABI `wasos_v0` de almacenamiento clave-valor cuyo `VerifiedOrigin` deriva siempre el host.
pub trait StorageAbiBridge {
    fn get(&self, session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn set(&mut self, session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError>;
    fn delete(&mut self, session: SessionId, key: &str) -> Result<bool, StorageError>;
}
