use super::Host;
use std::collections::BTreeMap;
pub use wasos_protocol::StorageStats;
use wasos_protocol::{
    AbiInstanceId, BlockError, DuplicateProvider, NavGeneration, Provider, SessionId,
    StorageAbiBridge, StorageBridge, StorageError, StorageKey, StorageLimits, VerifiedOrigin,
};

#[allow(dead_code)]
pub(crate) trait StorageBackend: StorageBridge {
    fn stats(&self) -> StorageStats;
    fn clear_runtime(&mut self);
    fn wipe_all(&mut self) -> Result<(), StorageError>;
}

/// Solo los orígenes con identidad persistente verificable (`https://`, `http://localhost`)
/// pueden escribir en disco. Los orígenes `local:<nombre>` carecen de identidad fiable
/// entre carpetas y permanecen efímeros por documento (`KV02`).
pub fn is_persistent_origin(origin: &VerifiedOrigin) -> bool {
    !origin.as_str().starts_with("local:")
}

/// Clave interna de documento: sesión, instancia ABI y generación de navegación,
/// todos derivados del host. El nombre local no constituye una identidad.
pub(super) type EphemeralStorage = BTreeMap<(u64, u64, u64), BTreeMap<String, Vec<u8>>>;

/// Adaptador ABI local que deriva el `VerifiedOrigin` exclusivamente del host (`KV01`)
/// y aísla los orígenes `local:` por documento sin tocar disco (`KV02`).
pub(super) struct HostStorageAbiBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) instance: AbiInstanceId,
    pub(super) storage: &'a mut dyn StorageBackend,
    pub(super) ephemeral: &'a mut EphemeralStorage,
}

impl HostStorageAbiBridge<'_> {
    fn verified_binding(&self) -> Result<&(VerifiedOrigin, NavGeneration), StorageError> {
        match &self.binding {
            Ok(binding) => Ok(binding),
            Err(BlockError::Unavailable) => Err(StorageError::Unavailable),
            Err(_) => Err(StorageError::InvalidOrigin),
        }
    }
}

impl StorageAbiBridge for HostStorageAbiBridge<'_> {
    fn get(&self, session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let (origin, generation) = self.verified_binding()?;
        if !is_persistent_origin(origin) {
            let parsed = StorageKey::new(key)?;
            return Ok(self
                .ephemeral
                .get(&(session.0, self.instance.0, generation.0))
                .and_then(|m| m.get(parsed.as_str()).cloned()));
        }
        self.storage.get(origin, key)
    }

    fn set(&mut self, session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let (origin, generation) = self.verified_binding()?.clone();
        if !is_persistent_origin(&origin) {
            let parsed = StorageKey::new(key)?;
            let limits = StorageLimits::default();
            if value.len() > limits.max_value_bytes {
                return Err(StorageError::ValueTooLarge);
            }
            let document = (session.0, self.instance.0, generation.0);
            let existing = self
                .ephemeral
                .get(&document)
                .and_then(|m| m.get(parsed.as_str()));
            // Mantener la cuota agregada de la sesión aunque tenga varias instancias.
            let mut keys = 0usize;
            let mut bytes = 0u64;
            for (_, entry) in self
                .ephemeral
                .range((session.0, 0, 0)..=(session.0, u64::MAX, u64::MAX))
            {
                keys += entry.len();
                bytes += entry.values().map(|v| v.len() as u64).sum::<u64>();
            }
            if existing.is_none() && keys >= limits.max_keys_per_origin {
                return Err(StorageError::KeyLimitReached);
            }
            let next_bytes = bytes
                .saturating_sub(existing.map_or(0, |v| v.len() as u64))
                .checked_add(value.len() as u64)
                .ok_or(StorageError::QuotaExceeded)?;
            if next_bytes > limits.max_origin_bytes {
                return Err(StorageError::QuotaExceeded);
            }
            self.ephemeral
                .entry(document)
                .or_default()
                .insert(parsed.as_str().to_owned(), value.to_vec());
            return Ok(());
        }
        self.storage.set(&origin, key, value)
    }

    fn delete(&mut self, session: SessionId, key: &str) -> Result<bool, StorageError> {
        let (origin, generation) = self.verified_binding()?.clone();
        if !is_persistent_origin(&origin) {
            let parsed = StorageKey::new(key)?;
            let document = (session.0, self.instance.0, generation.0);
            let Some(entry) = self.ephemeral.get_mut(&document) else {
                return Ok(false);
            };
            let removed = entry.remove(parsed.as_str()).is_some();
            if entry.is_empty() {
                self.ephemeral.remove(&document);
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
        self.ephemeral_storage
            .borrow_mut()
            .retain(|(sid, _, _), _| *sid != session.0);
    }

    pub(super) fn storage_clear_ephemeral_instance(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
    ) {
        self.ephemeral_storage
            .borrow_mut()
            .retain(|(sid, iid, _), _| *sid != session.0 || *iid != instance.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    // Las operaciones locales nunca deben invocar el almacén persistente.
    struct NoPersistence;
    impl StorageBridge for NoPersistence {
        fn get(&self, _: &VerifiedOrigin, _: &str) -> Result<Option<Vec<u8>>, StorageError> {
            panic!("persistent get")
        }
        fn set(&mut self, _: &VerifiedOrigin, _: &str, _: &[u8]) -> Result<(), StorageError> {
            panic!("persistent set")
        }
        fn delete(&mut self, _: &VerifiedOrigin, _: &str) -> Result<bool, StorageError> {
            panic!("persistent delete")
        }
        fn list_keys(&self, _: &VerifiedOrigin) -> Result<Vec<String>, StorageError> {
            panic!("persistent list")
        }
        fn clear_origin(&mut self, _: &VerifiedOrigin) -> Result<(), StorageError> {
            panic!("persistent clear")
        }
        fn origin_bytes(&self, _: &VerifiedOrigin) -> Result<u64, StorageError> {
            panic!("persistent bytes")
        }
    }
    impl StorageBackend for NoPersistence {
        fn stats(&self) -> StorageStats {
            panic!("persistent stats")
        }
        fn clear_runtime(&mut self) {
            panic!("persistent clear_runtime")
        }
        fn wipe_all(&mut self) -> Result<(), StorageError> {
            panic!("persistent wipe_all")
        }
    }

    #[test]
    fn ephemeral_storage_keeps_aggregate_session_quota() {
        let host = Host::default();
        let session = SessionId(1);
        let binding = Ok((
            VerifiedOrigin::local("document.wasm").unwrap(),
            NavGeneration(1),
        ));
        let mut backend = NoPersistence;
        let mut ephemeral = host.ephemeral_storage.borrow_mut();
        let limits = StorageLimits::default();
        {
            let mut first = HostStorageAbiBridge {
                binding: binding.clone(),
                instance: AbiInstanceId(1),
                storage: &mut backend,
                ephemeral: &mut ephemeral,
            };
            for i in 0..limits.max_keys_per_origin {
                first.set(session, &format!("key-{i}"), b"").unwrap();
            }
        }
        {
            let mut second = HostStorageAbiBridge {
                binding,
                instance: AbiInstanceId(2),
                storage: &mut backend,
                ephemeral: &mut ephemeral,
            };
            assert_eq!(second.get(session, "key-0"), Ok(None));
            assert_eq!(
                second.set(session, "own", b"x"),
                Err(StorageError::KeyLimitReached)
            );
            // Una sesión distinta conserva su propio cupo.
            assert_eq!(second.set(SessionId(2), "own", b"x"), Ok(()));
        }
        drop(ephemeral);
        host.storage_clear_ephemeral_instance(session, AbiInstanceId(1));
        assert!(
            !host
                .ephemeral_storage
                .borrow()
                .keys()
                .any(|(s, _, _)| *s == session.0)
        );
        assert!(
            host.ephemeral_storage
                .borrow()
                .keys()
                .any(|(s, _, _)| *s == 2)
        );
    }
}
