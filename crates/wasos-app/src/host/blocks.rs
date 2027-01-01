use super::Host;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wasos_protocol::{
    AbiResourceInfo, AsyncBlockLimits, Blake3Hash, BlockCompressionLimits, BlockDiskCacheLimits,
    BlockDiskCacheStats, BlockError, BlockPrefetchLimits, BlockPrefetchStats, ByteRange,
    ContentHash, DuplicateProvider, MAX_BAO_RANGE_BYTES, NavGeneration, NetUrl, PrefetchRequestId,
    Provider, RangeResponse, RangeTransport, ReadPoll, ReadRequestId, ResourceBridge, ResourceId,
    SessionId, VerifiedOrigin,
};

pub type BoundBlockReader = Arc<
    dyn Fn(ByteRange, &std::sync::atomic::AtomicBool) -> Result<Vec<u8>, BlockError> + Send + Sync,
>;

pub trait ManifestResourceReader {
    fn read_index(&mut self, index_path: &str) -> Result<Vec<u8>, BlockError>;
    fn open_bound_reader(
        &mut self,
        resource_path: &str,
        pack_size: u64,
    ) -> Result<BoundBlockReader, BlockError>;
}

struct BoundRangeTransportAdapter {
    reader: BoundBlockReader,
    total: u64,
}

impl RangeTransport for BoundRangeTransportAdapter {
    fn max_range_bytes(&self) -> usize {
        MAX_BAO_RANGE_BYTES
    }

    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        self.fetch_range_cancellable(url, range, &cancel)
    }

    fn fetch_range_cancellable(
        &self,
        _url: &NetUrl,
        range: ByteRange,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<RangeResponse, BlockError> {
        let body = (self.reader)(range, cancel)?;
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{}", range.start, range.end, self.total),
            body,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlocksStats {
    pub total_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsyncBlocksStats {
    pub active_resources: usize,
    pub inflight_reads: usize,
    pub reserved_bytes: usize,
}

#[allow(dead_code)]
pub(crate) trait BlocksBackend {
    fn read_block(
        &mut self,
        session: SessionId,
        url: &NetUrl,
        range: ByteRange,
        expected_hash: ContentHash,
        transport: &dyn RangeTransport,
    ) -> Result<Vec<u8>, BlockError>;
    fn set_async_limits(&mut self, limits: AsyncBlockLimits) -> Result<(), BlockError>;
    fn set_compression_limits(&mut self, limits: BlockCompressionLimits) -> Result<(), BlockError>;
    fn compression_limits(&self) -> BlockCompressionLimits;
    fn set_prefetch_limits(&mut self, limits: BlockPrefetchLimits) -> Result<(), BlockError>;
    fn prefetch_limits(&self) -> BlockPrefetchLimits;
    fn revoke_prefetch_budget(&mut self);
    fn revoke_session_prefetch(&mut self, session: SessionId);
    fn prefetch_stats(&self) -> BlockPrefetchStats;
    fn start_verified_prefetch(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<Option<PrefetchRequestId>, BlockError>;
    fn cancel_verified_prefetch(
        &mut self,
        caller: SessionId,
        request: PrefetchRequestId,
    ) -> Result<bool, BlockError>;
    fn enable_disk_cache(
        &mut self,
        root: &Path,
        limits: BlockDiskCacheLimits,
    ) -> Result<(), BlockError>;
    fn disable_disk_cache(&mut self);
    fn disk_cache_stats(&self) -> Option<BlockDiskCacheStats>;
    fn disk_cache_origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, BlockError>;
    fn disk_cache_path(
        &self,
        origin: &VerifiedOrigin,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> Result<PathBuf, BlockError>;
    fn clear_disk_cache(&self) -> Result<usize, BlockError>;
    fn clear_disk_cache_origin(&self, origin: &VerifiedOrigin) -> Result<usize, BlockError>;
    fn validate_static_index(
        &self,
        index_bytes: &[u8],
        url: &NetUrl,
        root: Blake3Hash,
        size: u64,
    ) -> Result<u64, BlockError>;
    #[allow(clippy::too_many_arguments)]
    fn register_verified_resource(
        &mut self,
        owner: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        transport: Arc<dyn RangeTransport + Send + Sync>,
        uses_https: bool,
    ) -> Result<ResourceId, BlockError>;
    fn revoke_network_origin(&mut self, caller: SessionId, origin: &str);
    fn revoke_verified_resource(
        &mut self,
        caller: SessionId,
        id: ResourceId,
    ) -> Result<bool, BlockError>;
    fn start_verified_read(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError>;
    fn resource_info(
        &self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        index: usize,
    ) -> Option<AbiResourceInfo>;
    fn poll_verified_read_bounded(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError>;
    fn poll_verified_read(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        request: ReadRequestId,
    ) -> Result<ReadPoll, BlockError>;
    fn cancel_verified_read(
        &mut self,
        caller: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError>;
    fn invalidate_generation(&mut self, session: SessionId, current_generation: NavGeneration);
    fn clear_https_resources(&mut self);
    fn clear_verified_resources(&mut self);
    fn async_stats(&self) -> AsyncBlocksStats;
    fn session_inflight(&self, session: SessionId) -> usize;
    fn session_reserved_bytes(&self, session: SessionId) -> usize;
    fn session_bytes(&self, session: SessionId) -> usize;
    fn total_bytes(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

pub(super) struct HostResourceBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) blocks: &'a mut dyn BlocksBackend,
}

impl ResourceBridge for HostResourceBridge<'_> {
    fn resource_info(
        &self,
        session: SessionId,
        index: usize,
    ) -> Result<Option<AbiResourceInfo>, BlockError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(BlockError::Unavailable);
        };
        Ok(self
            .blocks
            .resource_info(session, origin, *generation, index))
    }

    fn start_read(
        &mut self,
        session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(BlockError::Unavailable);
        };
        self.blocks
            .start_verified_read(session, origin, *generation, resource, range)
    }

    fn poll_read(
        &mut self,
        session: SessionId,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(BlockError::Unavailable);
        };
        self.blocks
            .poll_verified_read_bounded(session, origin, *generation, request, max_len)
    }

    fn cancel_read(
        &mut self,
        session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        self.blocks.cancel_verified_read(session, request)
    }
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_blocks_backend(
        &self,
        backend: Box<dyn BlocksBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.blocks.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.blocks.replace(Some((id, backend)));
        Ok(())
    }

    pub fn blocks_stats(&self) -> Result<BlocksStats, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(BlocksStats {
            total_bytes: backend.total_bytes(),
        })
    }

    pub fn blocks_session_bytes(&self, session: SessionId) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.session_bytes(session))
    }

    pub fn read_block(
        &self,
        session: SessionId,
        url: &NetUrl,
        range: ByteRange,
        expected_hash: ContentHash,
        transport: &dyn RangeTransport,
    ) -> Result<Vec<u8>, BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        if self.network_blocked(session, url) {
            return Err(BlockError::WrongOwner);
        }
        backend.read_block(session, url, range, expected_hash, transport)
    }

    pub fn set_blocks_async_limits(&self, limits: AsyncBlockLimits) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.set_async_limits(limits)
    }

    pub fn set_blocks_compression_limits(
        &self,
        limits: BlockCompressionLimits,
    ) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.set_compression_limits(limits)
    }

    pub fn blocks_compression_limits(&self) -> Result<BlockCompressionLimits, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.compression_limits())
    }

    pub fn set_blocks_prefetch_limits(
        &self,
        limits: BlockPrefetchLimits,
    ) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.set_prefetch_limits(limits)
    }

    pub fn blocks_prefetch_limits(&self) -> Result<BlockPrefetchLimits, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.prefetch_limits())
    }

    pub fn revoke_blocks_prefetch_budget(&self) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.revoke_prefetch_budget();
        Ok(())
    }

    pub fn revoke_session_prefetch(&self, session: SessionId) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.revoke_session_prefetch(session);
        Ok(())
    }

    pub fn blocks_prefetch_stats(&self) -> Result<BlockPrefetchStats, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.prefetch_stats())
    }

    pub fn start_verified_prefetch(
        &self,
        session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<Option<PrefetchRequestId>, BlockError> {
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let (origin, generation) = self.current_nav_binding(session)?;
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.start_verified_prefetch(session, &origin, generation, resource, range)
    }

    pub fn cancel_verified_prefetch(
        &self,
        session: SessionId,
        request: PrefetchRequestId,
    ) -> Result<bool, BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.cancel_verified_prefetch(session, request)
    }

    /// Guarda hasta 448 bloques y sus pruebas por origen sin ampliar la cuota
    /// global de 32 MiB y 512 entradas. El directorio privado lo prepara la UI.
    pub fn enable_desktop_blocks_disk_cache(&self, root: &Path) -> Result<(), BlockError> {
        self.enable_blocks_disk_cache(
            root,
            BlockDiskCacheLimits {
                max_bytes_per_origin: 30 * 1024 * 1024,
                max_entries_per_origin: 448,
                ..BlockDiskCacheLimits::default()
            },
        )
    }

    pub fn enable_blocks_disk_cache(
        &self,
        root: &Path,
        limits: BlockDiskCacheLimits,
    ) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.enable_disk_cache(root, limits)
    }

    pub fn disable_blocks_disk_cache(&self) -> Result<(), BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.disable_disk_cache();
        Ok(())
    }

    pub fn blocks_disk_cache_stats(&self) -> Result<Option<BlockDiskCacheStats>, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.disk_cache_stats())
    }

    pub fn blocks_disk_cache_origin_bytes(
        &self,
        origin: &VerifiedOrigin,
    ) -> Result<u64, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        backend.disk_cache_origin_bytes(origin)
    }

    pub fn blocks_disk_cache_path(
        &self,
        origin: &VerifiedOrigin,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> Result<PathBuf, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        backend.disk_cache_path(origin, root, size, block_idx)
    }

    pub fn clear_blocks_disk_cache(&self) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        backend.clear_disk_cache()
    }

    pub fn clear_blocks_disk_cache_origin(
        &self,
        origin: &VerifiedOrigin,
    ) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        backend.clear_disk_cache_origin(origin)
    }

    pub fn has_blocks_backend(&self) -> bool {
        self.blocks.borrow().is_some()
    }

    pub fn blocks_async_stats(&self) -> Result<AsyncBlocksStats, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.async_stats())
    }

    pub fn blocks_session_inflight(&self, session: SessionId) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.session_inflight(session))
    }

    pub fn blocks_session_reserved_bytes(&self, session: SessionId) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.session_reserved_bytes(session))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_verified_resource(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        addr: SocketAddr,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
    ) -> Result<ResourceId, BlockError> {
        if self.blocks.borrow().is_none()
            || self.https.borrow().is_none()
            || self.nav.borrow().is_none()
        {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let mode = self.session_egress_mode(session);
        if self.network_blocked(session, &url)
            || mode.is_airgap()
            || (mode == wasos_protocol::EgressMode::LoopbackOnly
                && (!super::net::is_strict_loopback_net_url(&url) || !addr.ip().is_loopback()))
            || (!origin.is_local()
                && self.public_enabled(session, generation)
                && !wasos_protocol::is_public_ip(addr.ip()))
        {
            return Err(BlockError::WrongOwner);
        }
        self.verify_nav_binding(session, origin, generation)?;
        self.record_resource(session, &url, 0);
        let pack_size = {
            let blocks = self.blocks.borrow();
            let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
            backend.validate_static_index(index_bytes, &url, root, size)?
        };
        let transport = {
            let https = self.https.borrow();
            let (_, backend) = https.as_ref().ok_or(BlockError::Unavailable)?;
            backend.range_transport(addr, url.clone(), pack_size)?
        };
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.register_verified_resource(
            session,
            origin.clone(),
            generation,
            url,
            root,
            size,
            index_bytes,
            transport,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_verified_resource_with_bound_reader(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        reader: &mut dyn ManifestResourceReader,
    ) -> Result<ResourceId, BlockError> {
        self.register_verified_resource_with_bound_reader_inner(
            session,
            origin,
            generation,
            url,
            root,
            size,
            index_bytes,
            reader,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::host) fn register_verified_resource_with_bound_reader_inner(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        reader: &mut dyn ManifestResourceReader,
        from_https: bool,
    ) -> Result<ResourceId, BlockError> {
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        self.verify_nav_binding(session, origin, generation)?;
        let pack_size = {
            let blocks = self.blocks.borrow();
            let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
            backend.validate_static_index(index_bytes, &url, root, size)?
        };
        if from_https {
            if self.network_blocked(session, &url) {
                return Err(BlockError::WrongOwner);
            }
            self.record_resource(session, &url, 0);
        }
        let bound = reader.open_bound_reader(url.path_and_query(), pack_size)?;
        let transport: Arc<dyn RangeTransport + Send + Sync> =
            Arc::new(BoundRangeTransportAdapter {
                reader: bound,
                total: pack_size,
            });
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.register_verified_resource(
            session,
            origin.clone(),
            generation,
            url,
            root,
            size,
            index_bytes,
            transport,
            from_https,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_verified_resource_with_transport(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        url: NetUrl,
        root: Blake3Hash,
        size: u64,
        index_bytes: &[u8],
        transport: Arc<dyn RangeTransport + Send + Sync>,
    ) -> Result<ResourceId, BlockError> {
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        self.verify_nav_binding(session, origin, generation)?;
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.register_verified_resource(
            session,
            origin.clone(),
            generation,
            url,
            root,
            size,
            index_bytes,
            transport,
            false,
        )
    }

    pub fn revoke_verified_resource(
        &self,
        session: SessionId,
        resource: ResourceId,
    ) -> Result<bool, BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.revoke_verified_resource(session, resource)
    }

    pub fn start_verified_read(
        &self,
        session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let (origin, generation) = self.current_nav_binding(session)?;
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.start_verified_read(session, &origin, generation, resource, range)
    }

    pub fn poll_verified_read(
        &self,
        session: SessionId,
        request: ReadRequestId,
    ) -> Result<ReadPoll, BlockError> {
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        let (origin, generation) = self.current_nav_binding(session)?;
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.poll_verified_read(session, &origin, generation, request)
    }

    pub fn cancel_verified_read(
        &self,
        session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        backend.cancel_verified_read(session, request)
    }

    pub(super) fn invalidate_blocks_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) {
        if let Some((_, backend)) = self.blocks.borrow_mut().as_mut() {
            backend.invalidate_generation(session, generation);
        }
    }

    pub fn remove_blocks(&self) -> bool {
        let Some((id, mut backend)) = self.blocks.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
