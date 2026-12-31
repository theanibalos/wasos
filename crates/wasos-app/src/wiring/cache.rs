use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_cache(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_cache::ContentCache::default());
        self.install_cache_backend(Box::new(CacheAdapter { inner }), provider)
    }

    pub fn install_cache_with_limits(
        &self,
        limits: wasos_protocol::CacheLimits,
    ) -> Result<(), wasos_protocol::CacheError> {
        let (inner, provider) =
            SharedProvider::new(wasos_cache::ContentCache::with_limits(limits)?);
        self.install_cache_backend(Box::new(CacheAdapter { inner }), provider)
            .map_err(|_| wasos_protocol::CacheError::Unavailable)
    }
}

struct CacheAdapter {
    inner: Rc<RefCell<wasos_cache::ContentCache>>,
}

impl crate::CacheBackend for CacheAdapter {
    fn begin_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        expected_len: usize,
        expected_hash: wasos_protocol::ContentHash,
    ) -> Result<wasos_protocol::StagingId, wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .begin_stage(session, origin, expected_len, expected_hash)
    }

    fn write_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        id: wasos_protocol::StagingId,
        chunk: &[u8],
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner.borrow_mut().write_stage(session, id, chunk)
    }

    fn commit_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        id: wasos_protocol::StagingId,
    ) -> Result<wasos_protocol::ContentHash, wasos_protocol::CacheError> {
        self.inner.borrow_mut().commit_stage(session, id)
    }

    fn put_verified(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        expected_hash: wasos_protocol::ContentHash,
        data: Vec<u8>,
    ) -> Result<wasos_protocol::ContentHash, wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .put_verified(session, origin, expected_hash, data)
    }

    fn put_verified_evicting(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        expected_hash: wasos_protocol::ContentHash,
        data: Vec<u8>,
    ) -> Result<wasos_protocol::ContentHash, wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .put_verified_evicting(session, origin, expected_hash, data)
    }

    fn get(
        &self,
        caller_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> Result<Vec<u8>, wasos_protocol::CacheError> {
        self.inner.borrow().get(caller_origin, hash)
    }

    fn grant_cross_origin(
        &mut self,
        from_origin: &wasos_protocol::VerifiedOrigin,
        to_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .grant_cross_origin(from_origin, to_origin, hash)
    }

    fn revoke_cross_origin(
        &mut self,
        to_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> bool {
        self.inner.borrow_mut().revoke_cross_origin(to_origin, hash)
    }

    fn corrupt_for_test(
        &mut self,
        origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> bool {
        self.inner.borrow_mut().corrupt_for_test(origin, hash)
    }

    fn enable_aot_disk_cache(
        &mut self,
        root: &std::path::Path,
        limits: wasos_protocol::AotCacheLimits,
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner.borrow_mut().enable_aot_disk_cache(root, limits)
    }

    fn enable_aot_disk_cache_with_key(
        &mut self,
        root: &std::path::Path,
        key_path: &std::path::Path,
        limits: wasos_protocol::AotCacheLimits,
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .enable_aot_disk_cache_with_key(root, key_path, limits)
    }

    fn aot_enabled(&self) -> bool {
        self.inner.borrow().aot_enabled()
    }

    fn aot_get(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<Vec<u8>> {
        self.inner.borrow_mut().aot_get(wasm, engine_fingerprint)
    }

    fn aot_put(
        &mut self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
        artifact: &[u8],
    ) -> Result<Option<std::path::PathBuf>, wasos_protocol::CacheError> {
        self.inner
            .borrow_mut()
            .aot_put(wasm, engine_fingerprint, artifact)
    }

    fn aot_invalidate(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> bool {
        self.inner
            .borrow_mut()
            .aot_invalidate(wasm, engine_fingerprint)
    }

    fn aot_stats(&self) -> Option<wasos_protocol::AotCacheStats> {
        self.inner.borrow().aot_stats()
    }

    fn aot_artifact_path(
        &self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
    ) -> Option<std::path::PathBuf> {
        self.inner
            .borrow()
            .aot_artifact_path(wasm, engine_fingerprint)
    }

    fn aot_clear_all(&mut self) -> bool {
        self.inner.borrow_mut().aot_clear_all()
    }

    fn disable_aot_disk_cache(&mut self) {
        self.inner.borrow_mut().disable_aot_disk_cache();
    }

    fn stats(&self) -> crate::CacheStats {
        let inner = self.inner.borrow();
        crate::CacheStats {
            entries: inner.entry_count(),
            total_bytes: inner.total_bytes(),
            staged: inner.staged_count(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }
}
