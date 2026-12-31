use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use wasos_protocol::{DuplicateProvider, StorageError, StorageLimits, VerifiedOrigin};

impl Host {
    pub fn install_storage(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_storage::StorageService::default());
        self.install_storage_backend(Box::new(StorageAdapter { inner }), provider)
    }

    pub fn install_storage_with_limits(&self, limits: StorageLimits) -> Result<(), StorageError> {
        let (inner, provider) =
            SharedProvider::new(wasos_storage::StorageService::with_limits(limits)?);
        self.install_storage_backend(Box::new(StorageAdapter { inner }), provider)
            .map_err(|_| StorageError::Unavailable)
    }

    pub fn install_storage_dir(
        &self,
        root: impl AsRef<Path>,
        limits: StorageLimits,
    ) -> Result<(), StorageError> {
        let (inner, provider) =
            SharedProvider::new(wasos_storage::StorageService::open_dir(root, limits)?);
        self.install_storage_backend(Box::new(StorageAdapter { inner }), provider)
            .map_err(|_| StorageError::Unavailable)
    }

    /// Reemplaza el modo en memoria por almacenamiento persistente privado bajo política
    /// explícita del host (`KV02`). Valida el directorio antes de sustituir el proveedor.
    pub fn enable_persistent_storage(
        &self,
        root: impl AsRef<Path>,
        limits: StorageLimits,
    ) -> Result<(), StorageError> {
        let (inner, provider) =
            SharedProvider::new(wasos_storage::StorageService::open_dir(root, limits)?);
        let _ = self.remove_storage();
        self.install_storage_backend(Box::new(StorageAdapter { inner }), provider)
            .map_err(|_| StorageError::Unavailable)
    }
}

struct StorageAdapter {
    inner: Rc<RefCell<wasos_storage::StorageService>>,
}

impl wasos_protocol::StorageBridge for StorageAdapter {
    fn get(&self, origin: &VerifiedOrigin, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.borrow().get(origin, key)
    }

    fn set(
        &mut self,
        origin: &VerifiedOrigin,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        self.inner.borrow_mut().set(origin, key, value)
    }

    fn delete(&mut self, origin: &VerifiedOrigin, key: &str) -> Result<bool, StorageError> {
        self.inner.borrow_mut().delete(origin, key)
    }

    fn list_keys(&self, origin: &VerifiedOrigin) -> Result<Vec<String>, StorageError> {
        self.inner.borrow().list_keys(origin)
    }

    fn clear_origin(&mut self, origin: &VerifiedOrigin) -> Result<(), StorageError> {
        self.inner.borrow_mut().clear_origin(origin)
    }

    fn origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, StorageError> {
        self.inner.borrow().origin_bytes(origin)
    }
}

impl crate::StorageBackend for StorageAdapter {
    fn stats(&self) -> crate::StorageStats {
        self.inner.borrow().stats()
    }

    fn clear_runtime(&mut self) {
        self.inner.borrow_mut().clear_runtime();
    }

    fn wipe_all(&mut self) -> Result<(), StorageError> {
        self.inner.borrow_mut().wipe_all()
    }
}
