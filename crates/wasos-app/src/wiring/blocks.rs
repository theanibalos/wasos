use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_blocks(&self) -> Result<(), DuplicateProvider> {
        self.install_blocks_backend(
            Box::new(BlocksAdapter {
                inner: wasos_blocks::BlockReader::default(),
            }),
            wasos_blocks::BlockReader::default(),
        )
    }

    pub fn install_blocks_with_limits(
        &self,
        limits: wasos_protocol::BlockLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        let svc = wasos_blocks::BlockReader::with_limits(limits)?;
        let provider = wasos_blocks::BlockReader::with_limits(limits)?;
        self.install_blocks_backend(Box::new(BlocksAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::BlockError::Unavailable)
    }
}

struct BlocksAdapter {
    inner: wasos_blocks::BlockReader,
}

impl crate::BlocksBackend for BlocksAdapter {
    fn read_block(
        &mut self,
        session: wasos_protocol::SessionId,
        url: &wasos_protocol::NetUrl,
        range: wasos_protocol::ByteRange,
        expected_hash: wasos_protocol::ContentHash,
        transport: &dyn wasos_protocol::RangeTransport,
    ) -> Result<Vec<u8>, wasos_protocol::BlockError> {
        self.inner
            .read_block(session, url, range, expected_hash, transport)
    }

    fn set_async_limits(
        &mut self,
        limits: wasos_protocol::AsyncBlockLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        self.inner.set_async_limits(limits)
    }

    fn set_compression_limits(
        &mut self,
        limits: wasos_protocol::BlockCompressionLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        self.inner.set_compression_limits(limits)
    }

    fn compression_limits(&self) -> wasos_protocol::BlockCompressionLimits {
        self.inner.compression_limits()
    }

    fn set_prefetch_limits(
        &mut self,
        limits: wasos_protocol::BlockPrefetchLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        self.inner.set_prefetch_limits(limits)
    }

    fn prefetch_limits(&self) -> wasos_protocol::BlockPrefetchLimits {
        self.inner.prefetch_limits()
    }

    fn revoke_prefetch_budget(&mut self) {
        self.inner.revoke_prefetch_budget();
    }

    fn revoke_session_prefetch(&mut self, session: wasos_protocol::SessionId) {
        self.inner.revoke_session_prefetch(session);
    }

    fn prefetch_stats(&self) -> wasos_protocol::BlockPrefetchStats {
        self.inner.prefetch_stats()
    }

    fn start_verified_prefetch(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        resource: wasos_protocol::ResourceId,
        range: wasos_protocol::ByteRange,
    ) -> Result<Option<wasos_protocol::PrefetchRequestId>, wasos_protocol::BlockError> {
        self.inner
            .start_verified_prefetch(caller, origin, generation, resource, range)
    }

    fn cancel_verified_prefetch(
        &mut self,
        caller: wasos_protocol::SessionId,
        request: wasos_protocol::PrefetchRequestId,
    ) -> Result<bool, wasos_protocol::BlockError> {
        self.inner.cancel_verified_prefetch(caller, request)
    }

    fn enable_disk_cache(
        &mut self,
        root: &std::path::Path,
        limits: wasos_protocol::BlockDiskCacheLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        self.inner.enable_disk_cache(root, limits)
    }

    fn disable_disk_cache(&mut self) {
        self.inner.disable_disk_cache();
    }

    fn disk_cache_stats(&self) -> Option<wasos_protocol::BlockDiskCacheStats> {
        self.inner.disk_cache_stats()
    }

    fn disk_cache_origin_bytes(
        &self,
        origin: &wasos_protocol::VerifiedOrigin,
    ) -> Result<u64, wasos_protocol::BlockError> {
        self.inner.disk_cache_origin_bytes(origin)
    }

    fn disk_cache_path(
        &self,
        origin: &wasos_protocol::VerifiedOrigin,
        root: wasos_protocol::Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> Result<std::path::PathBuf, wasos_protocol::BlockError> {
        self.inner.disk_cache_path(origin, root, size, block_idx)
    }

    fn clear_disk_cache(&self) -> Result<usize, wasos_protocol::BlockError> {
        self.inner.clear_disk_cache()
    }

    fn clear_disk_cache_origin(
        &self,
        origin: &wasos_protocol::VerifiedOrigin,
    ) -> Result<usize, wasos_protocol::BlockError> {
        self.inner.clear_disk_cache_origin(origin)
    }

    fn validate_static_index(
        &self,
        index_bytes: &[u8],
        url: &wasos_protocol::NetUrl,
        root: wasos_protocol::Blake3Hash,
        size: u64,
    ) -> Result<u64, wasos_protocol::BlockError> {
        wasos_blocks::BlockReader::validate_static_index(index_bytes, url, root, size)
    }

    fn register_verified_resource(
        &mut self,
        owner: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        url: wasos_protocol::NetUrl,
        root: wasos_protocol::Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        transport: std::sync::Arc<dyn wasos_protocol::RangeTransport + Send + Sync>,
        uses_https: bool,
    ) -> Result<wasos_protocol::ResourceId, wasos_protocol::BlockError> {
        self.inner.register_verified_resource(
            owner,
            origin,
            generation,
            url,
            root,
            size,
            index_bytes,
            transport,
            uses_https,
        )
    }

    fn revoke_verified_resource(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::ResourceId,
    ) -> Result<bool, wasos_protocol::BlockError> {
        self.inner.revoke_verified_resource(caller, id)
    }

    fn start_verified_read(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        resource: wasos_protocol::ResourceId,
        range: wasos_protocol::ByteRange,
    ) -> Result<wasos_protocol::ReadRequestId, wasos_protocol::BlockError> {
        self.inner
            .start_verified_read(caller, origin, generation, resource, range)
    }

    fn resource_info(
        &self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        index: usize,
    ) -> Option<wasos_protocol::AbiResourceInfo> {
        self.inner.resource_info(caller, origin, generation, index)
    }

    fn poll_verified_read_bounded(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        request: wasos_protocol::ReadRequestId,
        max_len: usize,
    ) -> Result<wasos_protocol::ReadPoll, wasos_protocol::BlockError> {
        self.inner
            .poll_verified_read_bounded(caller, origin, generation, request, max_len)
    }

    fn poll_verified_read(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        request: wasos_protocol::ReadRequestId,
    ) -> Result<wasos_protocol::ReadPoll, wasos_protocol::BlockError> {
        self.inner
            .poll_verified_read(caller, origin, generation, request)
    }

    fn cancel_verified_read(
        &mut self,
        caller: wasos_protocol::SessionId,
        request: wasos_protocol::ReadRequestId,
    ) -> Result<bool, wasos_protocol::BlockError> {
        self.inner.cancel_verified_read(caller, request)
    }

    fn invalidate_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        current_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .invalidate_generation(session, current_generation);
    }

    fn clear_https_resources(&mut self) {
        self.inner.clear_https_resources();
    }

    fn clear_verified_resources(&mut self) {
        self.inner.clear_verified_resources();
    }

    fn async_stats(&self) -> crate::AsyncBlocksStats {
        crate::AsyncBlocksStats {
            active_resources: self.inner.active_resources(),
            inflight_reads: self.inner.inflight_reads(),
            reserved_bytes: self.inner.reserved_bytes(),
        }
    }

    fn session_inflight(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_inflight(session)
    }

    fn session_reserved_bytes(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_reserved_bytes(session)
    }

    fn session_bytes(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_bytes(session)
    }

    fn total_bytes(&self) -> usize {
        self.inner.total_bytes()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
