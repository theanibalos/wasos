use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_nav(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_nav::NavManager::default());
        self.install_nav_backend(Box::new(NavAdapter { inner }), provider)
    }

    pub fn install_nav_with_limits(
        &self,
        limits: wasos_protocol::NavLimits,
    ) -> Result<(), wasos_protocol::NavError> {
        let (inner, provider) = SharedProvider::new(wasos_nav::NavManager::with_limits(limits)?);
        self.install_nav_backend(Box::new(NavAdapter { inner }), provider)
            .map_err(|_| wasos_protocol::NavError::Unavailable)
    }
}

struct NavAdapter {
    inner: Rc<RefCell<wasos_nav::NavManager>>,
}

impl crate::NavBackend for NavAdapter {
    fn host_navigate(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        route: wasos_protocol::AppRoute,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner
            .borrow_mut()
            .host_navigate(session, origin, route)
    }

    fn app_route(
        &mut self,
        session: wasos_protocol::SessionId,
        caller_gen: wasos_protocol::NavGeneration,
        mode: wasos_protocol::NavMode,
        raw_route: &str,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner
            .borrow_mut()
            .app_route(session, caller_gen, mode, raw_route)
    }

    fn reload(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner.borrow_mut().reload(session)
    }

    fn back(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::HistoryEntry>, wasos_protocol::NavError> {
        self.inner.borrow_mut().back(session)
    }

    fn forward(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::HistoryEntry>, wasos_protocol::NavError> {
        self.inner.borrow_mut().forward(session)
    }

    fn current(&self, session: wasos_protocol::SessionId) -> Option<wasos_protocol::HistoryEntry> {
        self.inner.borrow().current(session).cloned()
    }

    fn history_len(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.borrow().history_len(session)
    }

    fn can_go_back(&self, session: wasos_protocol::SessionId) -> bool {
        self.inner.borrow().can_go_back(session)
    }

    fn can_go_forward(&self, session: wasos_protocol::SessionId) -> bool {
        self.inner.borrow().can_go_forward(session)
    }

    fn validate_generation(
        &self,
        session: wasos_protocol::SessionId,
        generation: wasos_protocol::NavGeneration,
    ) -> Result<(), wasos_protocol::NavError> {
        self.inner.borrow().validate_generation(session, generation)
    }

    fn active_sessions(&self) -> usize {
        self.inner.borrow().active_sessions()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }
}
