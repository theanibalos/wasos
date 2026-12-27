use super::Host;
use std::path::{Path, PathBuf};
use wasos_protocol::{
    AotCacheLimits, AotCacheStats, CacheError, ContentHash, DuplicateProvider, Provider, SessionId,
    StagingId, VerifiedOrigin,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: usize,
    pub total_bytes: usize,
    pub staged: usize,
}

#[allow(dead_code)]
pub(crate) trait CacheBackend {
    fn begin_stage(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_len: usize,
        expected_hash: ContentHash,
    ) -> Result<StagingId, CacheError>;
    fn write_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
        chunk: &[u8],
    ) -> Result<(), CacheError>;
    fn commit_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
    ) -> Result<ContentHash, CacheError>;
    fn put_verified(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError>;
    fn put_verified_evicting(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError>;
    fn get(&self, caller_origin: &VerifiedOrigin, hash: ContentHash)
    -> Result<Vec<u8>, CacheError>;
    fn grant_cross_origin(
        &mut self,
        from_origin: &VerifiedOrigin,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<(), CacheError>;
    fn revoke_cross_origin(&mut self, to_origin: &VerifiedOrigin, hash: ContentHash) -> bool;
    fn corrupt_for_test(&mut self, origin: &VerifiedOrigin, hash: ContentHash) -> bool;
    fn enable_aot_disk_cache(
        &mut self,
        root: &Path,
        limits: AotCacheLimits,
    ) -> Result<(), CacheError>;
    fn enable_aot_disk_cache_with_key(
        &mut self,
        root: &Path,
        key_path: &Path,
        limits: AotCacheLimits,
    ) -> Result<(), CacheError>;
    fn aot_enabled(&self) -> bool;
    fn aot_get(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<Vec<u8>>;
    fn aot_put(
        &mut self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
        artifact: &[u8],
    ) -> Result<Option<PathBuf>, CacheError>;
    fn aot_invalidate(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> bool;
    fn aot_stats(&self) -> Option<AotCacheStats>;
    fn aot_artifact_path(&self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<PathBuf>;
    fn aot_clear_all(&mut self) -> bool;
    fn disable_aot_disk_cache(&mut self);
    fn stats(&self) -> CacheStats;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_cache_backend(
        &self,
        backend: Box<dyn CacheBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.cache.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.cache.replace(Some((id, backend)));
        Ok(())
    }

    pub fn cache_stats(&self) -> Result<CacheStats, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn cache_begin_stage(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_len: usize,
        expected_hash: ContentHash,
    ) -> Result<StagingId, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(CacheError::NotFound);
        }
        backend.begin_stage(session, origin, expected_len, expected_hash)
    }

    pub fn cache_write_stage(
        &self,
        session: SessionId,
        id: StagingId,
        chunk: &[u8],
    ) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.write_stage(session, id, chunk)
    }

    pub fn cache_commit_stage(
        &self,
        session: SessionId,
        id: StagingId,
    ) -> Result<ContentHash, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.commit_stage(session, id)
    }

    pub fn cache_put_verified(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(CacheError::NotFound);
        }
        backend.put_verified(session, origin, expected_hash, data)
    }

    pub fn cache_put_verified_evicting(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(CacheError::NotFound);
        }
        backend.put_verified_evicting(session, origin, expected_hash, data)
    }

    pub fn cache_get(
        &self,
        caller_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<Vec<u8>, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        backend.get(caller_origin, hash)
    }

    pub fn cache_grant_cross_origin(
        &self,
        from_origin: &VerifiedOrigin,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.grant_cross_origin(from_origin, to_origin, hash)
    }

    pub fn cache_revoke_cross_origin(
        &self,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<bool, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        Ok(backend.revoke_cross_origin(to_origin, hash))
    }

    pub fn cache_corrupt_for_test(
        &self,
        origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<bool, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        Ok(backend.corrupt_for_test(origin, hash))
    }

    pub fn enable_aot_cache(&self, root: &Path, limits: AotCacheLimits) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.enable_aot_disk_cache(root, limits)
    }

    pub fn enable_aot_cache_with_key(
        &self,
        root: &Path,
        key_path: &Path,
        limits: AotCacheLimits,
    ) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.enable_aot_disk_cache_with_key(root, key_path, limits)
    }

    pub fn aot_cache_stats(&self) -> Result<Option<AotCacheStats>, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        Ok(backend.aot_stats())
    }

    pub fn aot_cache_artifact_path(
        &self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
    ) -> Result<Option<PathBuf>, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        Ok(backend.aot_artifact_path(wasm, engine_fingerprint))
    }

    pub fn clear_aot_cache(&self) -> Result<bool, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        Ok(backend.aot_clear_all())
    }

    pub fn disable_aot_cache(&self) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.disable_aot_disk_cache();
        Ok(())
    }

    pub fn remove_cache(&self) -> bool {
        let Some((id, mut backend)) = self.cache.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
