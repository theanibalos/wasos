use super::Host;
use std::cell::RefCell;
use std::sync::Arc;
use wasos_protocol::{
    BlockError, DnsResolver, DuplicateProvider, FetchBridge, FetchDnsResolver, FetchError,
    FetchLimits, FetchOriginPolicy, FetchPoll, FetchRequest, FetchRequestId, FetchStats,
    FetchTransport, NavGeneration, NetError, NetRequest, NetResponse, NetTransport, NetUrl,
    Provider, SessionId, VerifiedOrigin, WsBridge, WsChannelId, WsError, WsLimits, WsMessage,
    WsOriginPolicy, WsPoll, WsStats, WsTransport, WsUrl,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetStats {
    pub total_grants: usize,
}

#[allow(dead_code)]
pub(crate) trait NetBackend {
    fn allow_destination(
        &mut self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError>;
    fn revoke_destination(&mut self, session: SessionId, host: &str, port: u16) -> bool;
    fn fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError>;
    fn set_fetch_limits(&mut self, limits: FetchLimits) -> Result<(), FetchError>;
    fn set_fetch_dns_resolver(&mut self, resolver: Arc<dyn FetchDnsResolver>);
    fn set_fetch_transport(&mut self, transport: Arc<dyn FetchTransport>);
    fn fetch_stats(&self) -> FetchStats;
    #[allow(clippy::too_many_arguments)]
    fn start_fetch(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        req: FetchRequest,
        default_transport: Option<Arc<dyn FetchTransport>>,
    ) -> Result<FetchRequestId, FetchError>;
    fn poll_fetch(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError>;
    fn cancel_fetch(&mut self, caller: SessionId, id: FetchRequestId) -> Result<bool, FetchError>;
    fn invalidate_fetch_generation(&mut self, session: SessionId, new_generation: NavGeneration);
    fn clear_inflight_fetches(&mut self);
    fn set_ws_limits(&mut self, limits: WsLimits) -> Result<(), WsError>;
    fn set_ws_dns_resolver(&mut self, resolver: Arc<dyn FetchDnsResolver>);
    fn set_ws_transport(&mut self, transport: Arc<dyn WsTransport>);
    fn ws_stats(&self) -> WsStats;
    #[allow(clippy::too_many_arguments)]
    fn open_ws(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        url: WsUrl,
        default_transport: Option<Arc<dyn WsTransport>>,
    ) -> Result<WsChannelId, WsError>;
    fn send_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError>;
    fn recv_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError>;
    fn close_ws(&mut self, caller: SessionId, id: WsChannelId) -> Result<bool, WsError>;
    fn invalidate_ws_generation(&mut self, session: SessionId, new_generation: NavGeneration);
    fn clear_active_ws(&mut self);
    fn grant_count(&self, session: SessionId) -> usize;
    fn total_grants(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(super) struct HostFetchBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) default_transport: Option<Arc<dyn FetchTransport>>,
    pub(super) net: &'a RefCell<Option<(u64, Box<dyn NetBackend>)>>,
}

impl FetchBridge for HostFetchBridge<'_> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<NetUrl, FetchError> {
        let Ok((origin, _)) = self.binding.as_ref() else {
            return Err(FetchError::StaleGeneration);
        };
        FetchOriginPolicy::resolve_url(raw, origin)
    }

    fn start_fetch(
        &mut self,
        session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(FetchError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.start_fetch(
            session,
            origin.clone(),
            *generation,
            req,
            self.default_transport.clone(),
        )
    }

    fn poll_fetch(
        &mut self,
        session: SessionId,
        request: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(FetchError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.poll_fetch(session, origin, *generation, request, max_len)
    }

    fn cancel_fetch(
        &mut self,
        session: SessionId,
        request: FetchRequestId,
    ) -> Result<bool, FetchError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.cancel_fetch(session, request)
    }
}

#[allow(dead_code)]
pub(super) struct HostWsBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) default_transport: Option<Arc<dyn WsTransport>>,
    pub(super) net: &'a RefCell<Option<(u64, Box<dyn NetBackend>)>>,
}

impl WsBridge for HostWsBridge<'_> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<WsUrl, WsError> {
        let Ok((origin, _)) = self.binding.as_ref() else {
            return Err(WsError::StaleGeneration);
        };
        WsOriginPolicy::resolve_url(raw, origin)
    }

    fn open_ws(&mut self, session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(WsError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.open_ws(
            session,
            origin.clone(),
            *generation,
            url,
            self.default_transport.clone(),
        )
    }

    fn send_ws(
        &mut self,
        session: SessionId,
        channel: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(WsError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.send_ws(session, origin, *generation, channel, msg)
    }

    fn recv_ws(
        &mut self,
        session: SessionId,
        channel: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(WsError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.recv_ws(session, origin, *generation, channel, max_len)
    }

    fn close_ws(&mut self, session: SessionId, channel: WsChannelId) -> Result<bool, WsError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.close_ws(session, channel)
    }
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_net_backend(
        &self,
        backend: Box<dyn NetBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.net.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.net.replace(Some((id, backend)));
        Ok(())
    }

    pub fn net_stats(&self) -> Result<NetStats, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        Ok(NetStats {
            total_grants: backend.total_grants(),
        })
    }

    pub fn net_grant_count(&self, session: SessionId) -> Result<usize, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        Ok(backend.grant_count(session))
    }

    pub fn allow_net_destination(
        &self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(NetError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(NetError::UnauthorizedDestination);
        }
        backend.allow_destination(session, host, port)
    }

    pub fn revoke_net_destination(
        &self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<bool, NetError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(NetError::Unavailable)?;
        Ok(backend.revoke_destination(session, host, port))
    }

    pub fn net_fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(NetError::UnauthorizedDestination);
        }
        backend.fetch(session, req, resolver, transport)
    }

    pub fn fetch_stats(&self) -> Result<FetchStats, FetchError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(FetchError::Unavailable)?;
        Ok(backend.fetch_stats())
    }

    pub fn set_net_fetch_limits(&self, limits: FetchLimits) -> Result<(), FetchError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.set_fetch_limits(limits)
    }

    pub fn set_net_fetch_dns_resolver(
        &self,
        resolver: Arc<dyn FetchDnsResolver>,
    ) -> Result<(), FetchError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.set_fetch_dns_resolver(resolver);
        Ok(())
    }

    pub fn set_net_fetch_transport(
        &self,
        transport: Arc<dyn FetchTransport>,
    ) -> Result<(), FetchError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.set_fetch_transport(transport);
        Ok(())
    }

    pub fn start_dynamic_fetch(
        &self,
        session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(FetchError::UnauthorizedOrigin);
        }
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| FetchError::StaleGeneration)?;
        let default_transport = self.https_fetch_transport();
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.start_fetch(session, origin, generation, req, default_transport)
    }

    pub fn poll_dynamic_fetch(
        &self,
        session: SessionId,
        id: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| FetchError::StaleGeneration)?;
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.poll_fetch(session, &origin, generation, id, max_len)
    }

    pub fn cancel_dynamic_fetch(
        &self,
        session: SessionId,
        id: FetchRequestId,
    ) -> Result<bool, FetchError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(FetchError::Unavailable)?;
        backend.cancel_fetch(session, id)
    }

    pub(super) fn invalidate_fetch_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) {
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.invalidate_fetch_generation(session, generation);
        }
    }

    pub(super) fn clear_inflight_fetches(&self) {
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.clear_inflight_fetches();
        }
    }

    pub fn ws_stats(&self) -> Result<WsStats, WsError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(WsError::Unavailable)?;
        Ok(backend.ws_stats())
    }

    pub fn set_net_ws_limits(&self, limits: WsLimits) -> Result<(), WsError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.set_ws_limits(limits)
    }

    pub fn set_net_ws_dns_resolver(
        &self,
        resolver: Arc<dyn FetchDnsResolver>,
    ) -> Result<(), WsError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.set_ws_dns_resolver(resolver);
        Ok(())
    }

    pub fn set_net_ws_transport(&self, transport: Arc<dyn WsTransport>) -> Result<(), WsError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.set_ws_transport(transport);
        Ok(())
    }

    pub fn open_dynamic_ws(&self, session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(WsError::UnauthorizedOrigin);
        }
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| WsError::StaleGeneration)?;
        let default_transport = self.https_ws_transport();
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.open_ws(session, origin, generation, url, default_transport)
    }

    pub fn send_dynamic_ws(
        &self,
        session: SessionId,
        id: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| WsError::StaleGeneration)?;
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.send_ws(session, &origin, generation, id, msg)
    }

    pub fn recv_dynamic_ws(
        &self,
        session: SessionId,
        id: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| WsError::StaleGeneration)?;
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.recv_ws(session, &origin, generation, id, max_len)
    }

    pub fn close_dynamic_ws(&self, session: SessionId, id: WsChannelId) -> Result<bool, WsError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(WsError::Unavailable)?;
        backend.close_ws(session, id)
    }

    pub(super) fn invalidate_ws_generation(&self, session: SessionId, generation: NavGeneration) {
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.invalidate_ws_generation(session, generation);
        }
    }

    pub(super) fn clear_active_ws(&self) {
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.clear_active_ws();
        }
    }

    pub fn remove_net(&self) -> bool {
        let Some((id, mut backend)) = self.net.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
