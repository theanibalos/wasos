use super::Host;
use wasos_protocol::{
    AppRoute, BlockError, DuplicateProvider, HistoryEntry, ManifestError, NavError, NavGeneration,
    NavMode, Provider, ResourceManifest, SessionId, VerifiedOrigin,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavStats {
    pub active_sessions: usize,
}

#[allow(dead_code)]
pub(crate) trait NavBackend {
    fn host_navigate(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        route: AppRoute,
    ) -> Result<HistoryEntry, NavError>;
    fn app_route(
        &mut self,
        session: SessionId,
        caller_gen: NavGeneration,
        mode: NavMode,
        raw_route: &str,
    ) -> Result<HistoryEntry, NavError>;
    fn reload(&mut self, session: SessionId) -> Result<HistoryEntry, NavError>;
    fn back(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError>;
    fn forward(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError>;
    fn current(&self, session: SessionId) -> Option<HistoryEntry>;
    fn history_len(&self, session: SessionId) -> usize;
    fn can_go_back(&self, session: SessionId) -> bool;
    fn can_go_forward(&self, session: SessionId) -> bool;
    fn validate_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) -> Result<(), NavError>;
    fn active_sessions(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    pub fn bind_manifest(
        &self,
        session: SessionId,
        generation: NavGeneration,
        bytes: Option<&[u8]>,
    ) -> Result<Option<ResourceManifest>, ManifestError> {
        let Some(bytes) = bytes else { return Ok(None) };
        let (origin, current) = self
            .current_nav_binding(session)
            .map_err(|_| ManifestError::StaleNavigation)?;
        if generation != current {
            return Err(ManifestError::StaleNavigation);
        }
        ResourceManifest::parse(bytes, origin, current).map(Some)
    }

    #[allow(dead_code)]
    pub(crate) fn install_nav_backend(
        &self,
        backend: Box<dyn NavBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.nav.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.nav.replace(Some((id, backend)));
        Ok(())
    }

    pub fn nav_stats(&self) -> Result<NavStats, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(NavStats {
            active_sessions: backend.active_sessions(),
        })
    }

    pub fn host_navigate(
        &self,
        session: SessionId,
        origin: VerifiedOrigin,
        route: AppRoute,
    ) -> Result<HistoryEntry, NavError> {
        let entry = {
            let mut nav = self.nav.borrow_mut();
            let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
            if !self.sessions.borrow().contains_key(&session.0) {
                return Err(NavError::SessionNotFound);
            }
            backend.host_navigate(session, origin, route)?
        };
        self.storage_clear_ephemeral_session(session);
        self.invalidate_blocks_generation(session, entry.generation);
        self.invalidate_fetch_generation(session, entry.generation);
        self.invalidate_ws_generation(session, entry.generation);
        self.invalidate_local_server_generation(session, entry.generation);
        self.invalidate_fs_generation(session, entry.generation);
        self.invalidate_gpu_frame(session);
        self.invalidate_media_generation(session, entry.generation);
        Ok(entry)
    }

    pub fn app_route(
        &self,
        session: SessionId,
        caller_gen: NavGeneration,
        mode: NavMode,
        raw_route: &str,
    ) -> Result<HistoryEntry, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        backend.app_route(session, caller_gen, mode, raw_route)
    }

    pub fn nav_reload(&self, session: SessionId) -> Result<HistoryEntry, NavError> {
        let entry = {
            let mut nav = self.nav.borrow_mut();
            let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
            backend.reload(session)?
        };
        self.storage_clear_ephemeral_session(session);
        self.invalidate_blocks_generation(session, entry.generation);
        self.invalidate_fetch_generation(session, entry.generation);
        self.invalidate_ws_generation(session, entry.generation);
        self.invalidate_local_server_generation(session, entry.generation);
        self.invalidate_fs_generation(session, entry.generation);
        self.invalidate_gpu_frame(session);
        self.invalidate_media_generation(session, entry.generation);
        Ok(entry)
    }

    pub fn nav_back(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let entry = {
            let mut nav = self.nav.borrow_mut();
            let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
            backend.back(session)?
        };
        if let Some(ref e) = entry {
            self.storage_clear_ephemeral_session(session);
            self.invalidate_blocks_generation(session, e.generation);
            self.invalidate_fetch_generation(session, e.generation);
            self.invalidate_ws_generation(session, e.generation);
            self.invalidate_local_server_generation(session, e.generation);
            self.invalidate_fs_generation(session, e.generation);
            self.invalidate_gpu_frame(session);
            self.invalidate_media_generation(session, e.generation);
        }
        Ok(entry)
    }

    pub fn nav_forward(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let entry = {
            let mut nav = self.nav.borrow_mut();
            let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
            backend.forward(session)?
        };
        if let Some(ref e) = entry {
            self.storage_clear_ephemeral_session(session);
            self.invalidate_blocks_generation(session, e.generation);
            self.invalidate_fetch_generation(session, e.generation);
            self.invalidate_ws_generation(session, e.generation);
            self.invalidate_local_server_generation(session, e.generation);
            self.invalidate_fs_generation(session, e.generation);
            self.invalidate_gpu_frame(session);
            self.invalidate_media_generation(session, e.generation);
        }
        Ok(entry)
    }

    pub fn nav_current(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(backend.current(session))
    }

    pub fn nav_history_len(&self, session: SessionId) -> Result<usize, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(backend.history_len(session))
    }

    pub fn nav_can_go_back(&self, session: SessionId) -> bool {
        self.nav
            .borrow()
            .as_ref()
            .is_some_and(|(_, backend)| backend.can_go_back(session))
    }

    pub fn nav_can_go_forward(&self, session: SessionId) -> bool {
        self.nav
            .borrow()
            .as_ref()
            .is_some_and(|(_, backend)| backend.can_go_forward(session))
    }

    pub fn nav_validate_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) -> Result<(), NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        backend.validate_generation(session, generation)
    }

    pub(super) fn current_nav_binding(
        &self,
        session: SessionId,
    ) -> Result<(VerifiedOrigin, NavGeneration), BlockError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(BlockError::Unavailable)?;
        let entry = backend
            .current(session)
            .ok_or(BlockError::StaleGeneration)?;
        Ok((entry.origin, entry.generation))
    }

    pub(super) fn verify_nav_binding(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
    ) -> Result<(), BlockError> {
        let (cur_origin, cur_gen) = self.current_nav_binding(session)?;
        if cur_gen != generation {
            return Err(BlockError::StaleGeneration);
        }
        if &cur_origin != origin {
            return Err(BlockError::WrongOwner);
        }
        Ok(())
    }

    pub fn remove_nav(&self) -> bool {
        self.revoke_streams(None);
        let Some((id, mut backend)) = self.nav.take() else {
            return false;
        };
        if let Some((_, blocks)) = self.blocks.borrow_mut().as_mut() {
            blocks.clear_verified_resources();
        }
        self.nav_instances.borrow_mut().invalidate_nav();
        self.ephemeral_storage.borrow_mut().clear();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
