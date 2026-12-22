use super::Host;
use std::collections::BTreeMap;
pub use wasos_protocol::StorageStats;
use wasos_protocol::{
    BlockError, DuplicateProvider, NavGeneration, Provider, SessionId, StorageAbiBridge,
    StorageBridge, StorageError, StorageKey, StorageLimits, VerifiedOrigin,
};

#[allow(dead_code)]
pub(crate) trait StorageBackend: StorageBridge {
    fn stats(&self) -> StorageStats;
    fn clear_runtime(&mut self);
    fn wipe_all(&mut self) -> Result<(), StorageError>;
}

/// Solo los orígenes con identidad persistente verificable (`https://`, `http://localhost`)
/// pueden escribir en disco. Los orígenes `local:<nombre>` carecen de identidad fiable
/// entre carpetas y permanecen efímeros por sesión (`KV02`).
pub fn is_persistent_origin(origin: &VerifiedOrigin) -> bool {
    !origin.as_str().starts_with("local:")
}

/// Adaptador ABI local que deriva el `VerifiedOrigin` exclusivamente del host (`KV01`)
/// y aísla los orígenes `local:` en un mapa efímero por sesión sin tocar disco (`KV02`).
pub(super) struct HostStorageAbiBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) storage: &'a mut dyn StorageBackend,
    pub(super) ephemeral: &'a mut BTreeMap<u64, BTreeMap<String, Vec<u8>>>,
}

impl HostStorageAbiBridge<'_> {
    fn verified_origin(&self) -> Result<&VerifiedOrigin, StorageError> {
        match &self.binding {
            Ok((origin, _)) => Ok(origin),
            Err(BlockError::Unavailable) => Err(StorageError::Unavailable),
            Err(_) => Err(StorageError::InvalidOrigin),
        }
    }
}

impl StorageAbiBridge for HostStorageAbiBridge<'_> {
    fn get(&self, session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let origin = self.verified_origin()?;
        if !is_persistent_origin(origin) {
            let parsed = StorageKey::new(key)?;
            return Ok(self
                .ephemeral
                .get(&session.0)
                .and_then(|m| m.get(parsed.as_str()).cloned()));
        }
        self.storage.get(origin, key)
    }

    fn set(&mut self, session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let origin = self.verified_origin()?.clone();
        if !is_persistent_origin(&origin) {
            let parsed = StorageKey::new(key)?;
            let limits = StorageLimits::default();
            if value.len() > limits.max_value_bytes {
                return Err(StorageError::ValueTooLarge);
            }
            let entry = self.ephemeral.entry(session.0).or_default();
            let existing = entry.get(parsed.as_str()).map_or(0u64, |v| v.len() as u64);
            let current_bytes: u64 = entry.values().map(|v| v.len() as u64).sum();
            let next_bytes = current_bytes
                .saturating_sub(existing)
                .checked_add(value.len() as u64)
                .ok_or(StorageError::QuotaExceeded)?;
            if !entry.contains_key(parsed.as_str()) && entry.len() >= limits.max_keys_per_origin {
                return Err(StorageError::KeyLimitReached);
            }
            if next_bytes > limits.max_origin_bytes {
                return Err(StorageError::QuotaExceeded);
            }
            entry.insert(parsed.as_str().to_owned(), value.to_vec());
            return Ok(());
        }
        self.storage.set(&origin, key, value)
    }

    fn delete(&mut self, session: SessionId, key: &str) -> Result<bool, StorageError> {
        let origin = self.verified_origin()?.clone();
        if !is_persistent_origin(&origin) {
            let parsed = StorageKey::new(key)?;
            let Some(entry) = self.ephemeral.get_mut(&session.0) else {
                return Ok(false);
            };
            let removed = entry.remove(parsed.as_str()).is_some();
            if entry.is_empty() {
                self.ephemeral.remove(&session.0);
            }
            return Ok(removed);
        }
        self.storage.delete(&origin, key)
    }
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_storage_backend(
        &self,
        backend: Box<dyn StorageBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.storage.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.storage.replace(Some((id, backend)));
        Ok(())
    }

    pub fn has_storage_backend(&self) -> bool {
        self.storage.borrow().is_some()
    }

    pub fn storage_is_persistent(&self) -> bool {
        self.storage
            .borrow()
            .as_ref()
            .is_some_and(|(_, b)| b.stats().persistent)
    }

    pub fn storage_clear_ephemeral_session(&self, session: SessionId) {
        self.ephemeral_storage.borrow_mut().remove(&session.0);
    }

    pub fn storage_stats(&self) -> Result<StorageStats, StorageError> {
        let storage = self.storage.borrow();
        let (_, backend) = storage.as_ref().ok_or(StorageError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn storage_get(
        &self,
        origin: &VerifiedOrigin,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let storage = self.storage.borrow();
        let (_, backend) = storage.as_ref().ok_or(StorageError::Unavailable)?;
        backend.get(origin, key)
    }

    pub fn storage_set(
        &self,
        origin: &VerifiedOrigin,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        let mut storage = self.storage.borrow_mut();
        let (_, backend) = storage.as_mut().ok_or(StorageError::Unavailable)?;
        backend.set(origin, key, value)
    }

    pub fn storage_delete(&self, origin: &VerifiedOrigin, key: &str) -> Result<bool, StorageError> {
        let mut storage = self.storage.borrow_mut();
        let (_, backend) = storage.as_mut().ok_or(StorageError::Unavailable)?;
        backend.delete(origin, key)
    }

    pub fn storage_list_keys(&self, origin: &VerifiedOrigin) -> Result<Vec<String>, StorageError> {
        let storage = self.storage.borrow();
        let (_, backend) = storage.as_ref().ok_or(StorageError::Unavailable)?;
        backend.list_keys(origin)
    }

    pub fn storage_clear_origin(&self, origin: &VerifiedOrigin) -> Result<(), StorageError> {
        let mut storage = self.storage.borrow_mut();
        let (_, backend) = storage.as_mut().ok_or(StorageError::Unavailable)?;
        backend.clear_origin(origin)
    }

    pub fn storage_origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, StorageError> {
        let storage = self.storage.borrow();
        let (_, backend) = storage.as_ref().ok_or(StorageError::Unavailable)?;
        backend.origin_bytes(origin)
    }

    pub fn storage_wipe_all(&self) -> Result<(), StorageError> {
        let mut storage = self.storage.borrow_mut();
        let (_, backend) = storage.as_mut().ok_or(StorageError::Unavailable)?;
        backend.wipe_all()?;
        self.ephemeral_storage.borrow_mut().clear();
        Ok(())
    }

    pub fn remove_storage(&self) -> bool {
        let Some((id, mut backend)) = self.storage.take() else {
            return false;
        };
        backend.clear_runtime();
        self.ephemeral_storage.borrow_mut().clear();
        self.kernel.borrow_mut().unregister(id)
    }
}
