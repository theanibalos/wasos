use super::Host;
pub use wasos_protocol::StorageStats;
use wasos_protocol::{DuplicateProvider, Provider, StorageBridge, StorageError, VerifiedOrigin};

#[allow(dead_code)]
pub(crate) trait StorageBackend: StorageBridge {
    fn stats(&self) -> StorageStats;
    fn clear_runtime(&mut self);
    fn wipe_all(&mut self) -> Result<(), StorageError>;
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
        backend.wipe_all()
    }

    pub fn remove_storage(&self) -> bool {
        let Some((id, mut backend)) = self.storage.take() else {
            return false;
        };
        backend.clear_runtime();
        self.kernel.borrow_mut().unregister(id)
    }
}
