use super::Host;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use wasos_protocol::{
    BlockError, DnsResolver, DuplicateProvider, EgressMode, FetchBridge, FetchDnsResolver,
    FetchError, FetchLimits, FetchOriginPolicy, FetchPoll, FetchRequest, FetchRequestId,
    FetchStats, FetchTransport, LOCAL_PORT_MIN, LocalBindAddr, LocalConnId, LocalListenerId,
    LocalServerAcceptPoll, LocalServerBridge, LocalServerError, LocalServerLimits,
    LocalServerRecvPoll, LocalServerStats, NavGeneration, NetError, NetRequest, NetResponse,
    NetTransport, NetUrl, Provider, SessionId, VerifiedOrigin, WsBridge, WsChannelId, WsError,
    WsLimits, WsMessage, WsOriginPolicy, WsPoll, WsStats, WsTransport, WsUrl,
    is_strict_loopback_host,
};

pub(super) fn is_strict_loopback_net_url(url: &NetUrl) -> bool {
    url.is_plain_loopback() && is_strict_loopback_host(url.host())
}

pub(super) fn is_strict_loopback_ws_url(url: &WsUrl) -> bool {
    url.is_plain_loopback() && is_strict_loopback_host(url.host())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetStats {
    pub total_grants: usize,
}

#[allow(dead_code)]
pub(crate) type AuthorizedOriginResolver = Box<
    dyn Fn(&VerifiedOrigin, EgressMode, &NetUrl) -> Result<std::net::SocketAddr, FetchError>
        + Send
        + Sync,
>;

#[allow(dead_code)]
pub(crate) trait NetBackend {
    fn panel_available(&self, s: SessionId) -> bool;
    fn record_resource(&mut self, s: SessionId, url: &NetUrl, received: usize);
    fn network_panel(&self, s: wasos_protocol::SessionId) -> Option<wasos_protocol::NetworkPanel>;
    fn network_action(
        &mut self,
        s: wasos_protocol::SessionId,
        action: wasos_protocol::NetworkAction,
    ) -> bool;
    fn network_notice(&mut self, s: wasos_protocol::SessionId) -> bool;
    fn blocked(&self, s: wasos_protocol::SessionId, url: &wasos_protocol::NetUrl) -> bool;
    fn enable_public(&mut self, session: SessionId, generation: NavGeneration);
    fn public_enabled(&self, session: SessionId, generation: NavGeneration) -> bool;
    fn authorized_origin_resolver(&self, public: bool) -> AuthorizedOriginResolver;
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
    fn set_local_server_limits(
        &mut self,
        limits: LocalServerLimits,
    ) -> Result<(), LocalServerError>;
    fn local_server_stats(&self) -> LocalServerStats;
    fn active_local_ports(&self, session: SessionId) -> Vec<u16>;
    fn allow_local_port(&mut self, session: SessionId, port: u16) -> Result<(), LocalServerError>;
    fn revoke_local_port(&mut self, session: SessionId, port: u16) -> bool;
    fn local_listen(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        host: &str,
        port: u16,
    ) -> Result<LocalListenerId, LocalServerError>;
    fn local_accept(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        listener_id: LocalListenerId,
    ) -> Result<LocalServerAcceptPoll, LocalServerError>;
    fn local_recv(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        max_len: usize,
    ) -> Result<LocalServerRecvPoll, LocalServerError>;
    fn local_send(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        data: &[u8],
    ) -> Result<usize, LocalServerError>;
    fn local_close_conn(
        &mut self,
        caller: SessionId,
        conn_id: LocalConnId,
    ) -> Result<bool, LocalServerError>;
    fn local_close_listener(
        &mut self,
        caller: SessionId,
        listener_id: LocalListenerId,
    ) -> Result<bool, LocalServerError>;
    fn invalidate_local_server_generation(
        &mut self,
        session: SessionId,
        new_generation: NavGeneration,
    );
    fn close_internet_session(&mut self, session: SessionId);
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(super) struct HostLocalServerBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) egress_mode: EgressMode,
    pub(super) net: &'a RefCell<Option<(u64, Box<dyn NetBackend>)>>,
    pub(super) pending_requests: &'a RefCell<BTreeMap<u64, u16>>,
}

impl LocalServerBridge for HostLocalServerBridge<'_> {
    fn listen(
        &mut self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<LocalListenerId, LocalServerError> {
        let addr = LocalBindAddr::parse(host, port)?;
        if !self.egress_mode.allows_loopback() {
            return Err(LocalServerError::AirgapBlocked);
        }
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(LocalServerError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        match backend.local_listen(session, origin.clone(), *generation, host, addr.port()) {
            Ok(id) => Ok(id),
            Err(LocalServerError::ConsentRequired) => {
                self.pending_requests
                    .borrow_mut()
                    .entry(session.0)
                    .or_insert(addr.port());
                Err(LocalServerError::ConsentRequired)
            }
            Err(err) => Err(err),
        }
    }

    fn accept(
        &mut self,
        session: SessionId,
        listener: LocalListenerId,
    ) -> Result<LocalServerAcceptPoll, LocalServerError> {
        if !self.egress_mode.allows_loopback() {
            return Err(LocalServerError::AirgapBlocked);
        }
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(LocalServerError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.local_accept(session, origin, *generation, listener)
    }

    fn recv(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
        max_len: usize,
    ) -> Result<LocalServerRecvPoll, LocalServerError> {
        if !self.egress_mode.allows_loopback() {
            return Err(LocalServerError::AirgapBlocked);
        }
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(LocalServerError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.local_recv(session, origin, *generation, conn, max_len)
    }

    fn send(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
        data: &[u8],
    ) -> Result<usize, LocalServerError> {
        if !self.egress_mode.allows_loopback() {
            return Err(LocalServerError::AirgapBlocked);
        }
        let Ok((origin, generation)) = self.binding.as_ref() else {
            return Err(LocalServerError::StaleGeneration);
        };
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.local_send(session, origin, *generation, conn, data)
    }

    fn close_conn(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
    ) -> Result<bool, LocalServerError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.local_close_conn(session, conn)
    }

    fn close_listener(
        &mut self,
        session: SessionId,
        listener: LocalListenerId,
    ) -> Result<bool, LocalServerError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.local_close_listener(session, listener)
    }
}

#[allow(dead_code)]
pub(super) struct HostFetchBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) egress_mode: EgressMode,
    pub(super) default_transport: Option<Arc<dyn FetchTransport>>,
    pub(super) net: &'a RefCell<Option<(u64, Box<dyn NetBackend>)>>,
}

impl FetchBridge for HostFetchBridge<'_> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<NetUrl, FetchError> {
        if self.egress_mode.is_airgap() {
            return Err(FetchError::BlockedDestination);
        }
        let Ok((origin, _)) = self.binding.as_ref() else {
            return Err(FetchError::StaleGeneration);
        };
        let url = FetchOriginPolicy::resolve_url(raw, origin)?;
        if self.egress_mode == EgressMode::LoopbackOnly && !is_strict_loopback_net_url(&url) {
            return Err(FetchError::BlockedDestination);
        }
        Ok(url)
    }

    fn start_fetch(
        &mut self,
        session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        if self.egress_mode.is_airgap() {
            return Err(FetchError::BlockedDestination);
        }
        if self.egress_mode == EgressMode::LoopbackOnly && !is_strict_loopback_net_url(&req.url) {
            return Err(FetchError::BlockedDestination);
        }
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
        if self.egress_mode.is_airgap() {
            return Err(FetchError::BlockedDestination);
        }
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
    pub(super) egress_mode: EgressMode,
    pub(super) default_transport: Option<Arc<dyn WsTransport>>,
    pub(super) net: &'a RefCell<Option<(u64, Box<dyn NetBackend>)>>,
}

impl WsBridge for HostWsBridge<'_> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<WsUrl, WsError> {
        if self.egress_mode.is_airgap() {
            return Err(WsError::BlockedDestination);
        }
        let Ok((origin, _)) = self.binding.as_ref() else {
            return Err(WsError::StaleGeneration);
        };
        let url = WsOriginPolicy::resolve_url(raw, origin)?;
        if self.egress_mode == EgressMode::LoopbackOnly && !is_strict_loopback_ws_url(&url) {
            return Err(WsError::BlockedDestination);
        }
        Ok(url)
    }

    fn open_ws(&mut self, session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        if self.egress_mode.is_airgap() {
            return Err(WsError::BlockedDestination);
        }
        if self.egress_mode == EgressMode::LoopbackOnly && !is_strict_loopback_ws_url(&url) {
            return Err(WsError::BlockedDestination);
        }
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
        if self.egress_mode.is_airgap() {
            return Err(WsError::BlockedDestination);
        }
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
        if self.egress_mode.is_airgap() {
            return Err(WsError::BlockedDestination);
        }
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

    pub fn set_session_egress_mode(&self, session: SessionId, mode: EgressMode) -> EgressMode {
        if !self.sessions.borrow().contains_key(&session.0) {
            return EgressMode::Standard;
        }
        self.revoke_streams(Some(session));
        if mode != EgressMode::Standard
            && let Some((_, backend)) = self.blocks.borrow_mut().as_mut()
        {
            backend.close_session(session);
        }
        match mode {
            EgressMode::Standard => {
                // Fail-closed: volver a modo estándar no restaura permisos previamente revocados
                // y cierra cualquier servidor local activo para no mezclar servidor local con internet.
                self.egress_modes.borrow_mut().remove(&session.0);
                self.pending_local_port_requests
                    .borrow_mut()
                    .remove(&session.0);
                if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
                    backend.close_session(session);
                }
                EgressMode::Standard
            }
            EgressMode::LoopbackOnly => {
                self.egress_modes
                    .borrow_mut()
                    .insert(session.0, EgressMode::LoopbackOnly);
                if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
                    backend.close_internet_session(session);
                }
                if let Some((_, backend)) = self.https.borrow_mut().as_mut() {
                    backend.close_session(session);
                }
                EgressMode::LoopbackOnly
            }
            EgressMode::Airgap => {
                self.egress_modes
                    .borrow_mut()
                    .insert(session.0, EgressMode::Airgap);
                self.pending_local_port_requests
                    .borrow_mut()
                    .remove(&session.0);
                if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
                    backend.close_session(session);
                }
                if let Some((_, backend)) = self.https.borrow_mut().as_mut() {
                    backend.close_session(session);
                }
                EgressMode::Airgap
            }
        }
    }

    pub fn cycle_session_egress_mode(&self, session: SessionId) -> EgressMode {
        let next = self.session_egress_mode(session).next_cycle();
        self.set_session_egress_mode(session, next)
    }

    pub fn set_session_airgap(&self, session: SessionId, enabled: bool) -> bool {
        let target = if enabled {
            EgressMode::Airgap
        } else {
            EgressMode::Standard
        };
        self.set_session_egress_mode(session, target).is_airgap()
    }

    pub fn toggle_session_airgap(&self, session: SessionId) -> bool {
        let next = !self.is_session_airgap(session);
        self.set_session_airgap(session, next)
    }

    pub fn is_session_airgap(&self, session: SessionId) -> bool {
        self.session_egress_mode(session).is_airgap()
    }

    pub fn session_egress_mode(&self, session: SessionId) -> EgressMode {
        self.egress_modes
            .borrow()
            .get(&session.0)
            .copied()
            .unwrap_or(EgressMode::Standard)
    }

    #[allow(dead_code)]
    pub(in crate::host) fn prepare_authorized_range_opener(
        &self,
        session: SessionId,
        origin: VerifiedOrigin,
        url: NetUrl,
    ) -> Result<crate::host::media::AuthorizedRangeOpener, wasos_protocol::MediaError> {
        if self.network_blocked(session, &url) {
            return Err(wasos_protocol::MediaError::WrongOwner);
        }
        let mode = self.session_egress_mode(session);
        let resolve = self
            .net
            .borrow()
            .as_ref()
            .ok_or(wasos_protocol::MediaError::Unavailable)?
            .1
            .authorized_origin_resolver(
                self.public_enabled(
                    session,
                    self.current_nav_binding(session)
                        .map_err(|_| wasos_protocol::MediaError::StaleGeneration)?
                        .1,
                ),
            );
        self.record_resource(session, &url, 0);
        let probe = self
            .https
            .borrow()
            .as_ref()
            .ok_or(wasos_protocol::MediaError::Unavailable)?
            .1
            .range_probe();
        Ok(Box::new(move |cancel: &std::sync::atomic::AtomicBool| {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err(wasos_protocol::MediaError::Unavailable);
            }
            let addr = resolve(&origin, mode, &url).map_err(|err| match err {
                FetchError::BlockedDestination | FetchError::UnauthorizedOrigin => {
                    wasos_protocol::MediaError::WrongOwner
                }
                _ => wasos_protocol::MediaError::Unavailable,
            })?;
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err(wasos_protocol::MediaError::Unavailable);
            }
            probe(addr, url, cancel).map_err(|_| wasos_protocol::MediaError::Unavailable)
        }))
    }

    /// Laboratorio RED01. Sólo el host activa la generación actual.
    pub fn enable_public_network(&self, session: SessionId) -> Result<(), NetError> {
        let (origin, generation) = self
            .current_nav_binding(session)
            .map_err(|_| NetError::UnauthorizedDestination)?;
        if origin.is_local() || !self.session_egress_mode(session).allows_internet() {
            return Err(NetError::UnauthorizedDestination);
        }
        let url = NetUrl::parse_https(origin.as_str())?;
        if url.host() == "localhost"
            || url
                .host()
                .parse()
                .is_ok_and(|ip| !wasos_protocol::is_public_ip(ip))
        {
            return Err(NetError::BlockedDestination);
        }
        self.net
            .borrow_mut()
            .as_mut()
            .ok_or(NetError::Unavailable)?
            .1
            .enable_public(session, generation);
        Ok(())
    }

    pub(super) fn public_enabled(&self, session: SessionId, generation: NavGeneration) -> bool {
        self.session_egress_mode(session).allows_internet()
            && self
                .net
                .borrow()
                .as_ref()
                .is_some_and(|(_, b)| b.public_enabled(session, generation))
    }

    pub fn allow_net_destination(
        &self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError> {
        if !self.session_egress_mode(session).allows_internet() {
            return Err(NetError::BlockedDestination);
        }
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
        let removed = backend.revoke_destination(session, host, port);
        drop(net);
        if self
            .current_nav_binding(session)
            .is_ok_and(|(_, g)| self.public_enabled(session, g))
        {
            // Sin lista persistente: una retirada explícita invalida la concesión amplia.
            self.set_session_egress_mode(session, EgressMode::Airgap);
            return Ok(true);
        }
        Ok(removed)
    }

    pub fn net_fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError> {
        if !self.session_egress_mode(session).allows_internet() {
            return Err(NetError::BlockedDestination);
        }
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
        let egress = self.session_egress_mode(session);
        if egress.is_airgap()
            || (egress == EgressMode::LoopbackOnly && !is_strict_loopback_net_url(&req.url))
        {
            return Err(FetchError::BlockedDestination);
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
        if self.is_session_airgap(session) {
            return Err(FetchError::BlockedDestination);
        }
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
        let egress = self.session_egress_mode(session);
        if egress.is_airgap()
            || (egress == EgressMode::LoopbackOnly && !is_strict_loopback_ws_url(&url))
        {
            return Err(WsError::BlockedDestination);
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
        if self.is_session_airgap(session) {
            return Err(WsError::BlockedDestination);
        }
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
        if self.is_session_airgap(session) {
            return Err(WsError::BlockedDestination);
        }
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

    pub fn local_server_stats(&self) -> Result<LocalServerStats, LocalServerError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(LocalServerError::Unavailable)?;
        Ok(backend.local_server_stats())
    }

    pub fn set_local_server_limits(
        &self,
        limits: LocalServerLimits,
    ) -> Result<(), LocalServerError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        backend.set_local_server_limits(limits)
    }

    pub fn allow_local_port(&self, session: SessionId, port: u16) -> Result<(), LocalServerError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(LocalServerError::WrongOwner);
        }
        if !self.session_egress_mode(session).allows_loopback() {
            return Err(LocalServerError::AirgapBlocked);
        }
        if port < LOCAL_PORT_MIN {
            return Err(LocalServerError::ForbiddenPort);
        }
        if self.session_egress_mode(session) == EgressMode::Standard {
            // Invariante de seguridad: autorizar un servidor local pasa automáticamente la pestaña
            // a modo LOCAL (LoopbackOnly), revocando cualquier permiso o conexión externa previa.
            self.set_session_egress_mode(session, EgressMode::LoopbackOnly);
        }
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(LocalServerError::Unavailable)?;
        self.pending_local_port_requests
            .borrow_mut()
            .remove(&session.0);
        backend.allow_local_port(session, port)
    }

    pub fn revoke_local_port(&self, session: SessionId, port: u16) -> bool {
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.revoke_local_port(session, port)
        } else {
            false
        }
    }

    pub fn active_local_ports(&self, session: SessionId) -> Vec<u16> {
        self.net
            .borrow()
            .as_ref()
            .map(|(_, backend)| backend.active_local_ports(session))
            .unwrap_or_default()
    }

    pub fn take_pending_local_port_request(&self, session: SessionId) -> Option<u16> {
        self.pending_local_port_requests
            .borrow_mut()
            .remove(&session.0)
    }

    pub(super) fn invalidate_local_server_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) {
        self.pending_local_port_requests
            .borrow_mut()
            .remove(&session.0);
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.invalidate_local_server_generation(session, generation);
        }
    }

    pub fn remove_net(&self) -> bool {
        self.revoke_streams(None);
        self.pending_local_port_requests.borrow_mut().clear();
        let Some((id, mut backend)) = self.net.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}

impl Host {
    pub fn network_panel_available(&self, s: SessionId) -> bool {
        self.net
            .borrow()
            .as_ref()
            .is_some_and(|(_, b)| b.panel_available(s))
    }
    pub(super) fn record_resource(&self, s: SessionId, url: &NetUrl, received: usize) {
        if let Some((_, b)) = self.net.borrow_mut().as_mut() {
            b.record_resource(s, url, received);
        }
    }
    pub fn network_panel(&self, s: SessionId) -> Option<wasos_protocol::NetworkPanel> {
        self.net.borrow().as_ref()?.1.network_panel(s)
    }
    pub fn network_action(&self, s: SessionId, action: wasos_protocol::NetworkAction) -> bool {
        let revoke = match &action {
            wasos_protocol::NetworkAction::Block(name, true) if name.starts_with("https://") => {
                Some(name.clone())
            }
            _ => None,
        };
        let applied = self
            .net
            .borrow_mut()
            .as_mut()
            .is_some_and(|(_, b)| b.network_action(s, action));
        if applied && let Some(name) = revoke {
            if let Some((_, blocks)) = self.blocks.borrow_mut().as_mut() {
                blocks.revoke_network_origin(s, &name);
            }
            self.revoke_remote_origin(Some(s), Some(&name));
        }
        applied
    }
    pub fn network_notice(&self, s: SessionId) -> bool {
        self.net
            .borrow_mut()
            .as_mut()
            .is_some_and(|(_, b)| b.network_notice(s))
    }
    pub(super) fn network_blocked(&self, s: SessionId, url: &NetUrl) -> bool {
        self.net
            .borrow()
            .as_ref()
            .is_some_and(|(_, b)| b.blocked(s, url))
    }
}
