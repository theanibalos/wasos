use super::Host;
use wasos_protocol::{
    CacheError, ContentHash, DuplicateProvider, Provider, SessionId, StagingId, VerifiedOrigin,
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

    pub fn remove_cache(&self) -> bool {
        let Some((id, mut backend)) = self.cache.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
