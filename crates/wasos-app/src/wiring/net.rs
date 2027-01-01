use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_net(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_net::NetService::default());
        self.install_net_backend(Box::new(NetAdapter { inner }), provider)
    }

    pub fn install_net_with_limits(
        &self,
        limits: wasos_protocol::NetLimits,
    ) -> Result<(), wasos_protocol::NetError> {
        let (inner, provider) = SharedProvider::new(wasos_net::NetService::with_limits(limits)?);
        self.install_net_backend(Box::new(NetAdapter { inner }), provider)
            .map_err(|_| wasos_protocol::NetError::Unavailable)
    }
}

struct NetAdapter {
    inner: Rc<RefCell<wasos_net::NetService>>,
}

impl crate::NetBackend for NetAdapter {
    fn panel_available(&self, s: wasos_protocol::SessionId) -> bool {
        self.inner.borrow().panel_available(s)
    }
    fn record_resource(
        &mut self,
        s: wasos_protocol::SessionId,
        url: &wasos_protocol::NetUrl,
        received: usize,
    ) {
        self.inner.borrow_mut().record_resource(s, url, received)
    }
    fn network_panel(&self, s: wasos_protocol::SessionId) -> Option<wasos_protocol::NetworkPanel> {
        self.inner.borrow().network_panel(s)
    }
    fn network_action(
        &mut self,
        s: wasos_protocol::SessionId,
        action: wasos_protocol::NetworkAction,
    ) -> bool {
        self.inner.borrow_mut().network_action(s, action)
    }
    fn network_notice(&mut self, s: wasos_protocol::SessionId) -> bool {
        self.inner.borrow_mut().network_notice(s)
    }
    fn blocked(&self, s: wasos_protocol::SessionId, url: &wasos_protocol::NetUrl) -> bool {
        self.inner.borrow().blocked(s, url)
    }
    fn enable_public(&mut self, s: wasos_protocol::SessionId, g: wasos_protocol::NavGeneration) {
        self.inner.borrow_mut().enable_public(s, g)
    }
    fn public_enabled(
        &self,
        s: wasos_protocol::SessionId,
        g: wasos_protocol::NavGeneration,
    ) -> bool {
        self.inner.borrow().public_enabled(s, g)
    }
    fn authorized_origin_resolver(&self, public: bool) -> crate::host::AuthorizedOriginResolver {
        let resolver = self.inner.borrow().fetch_dns_resolver();
        Box::new(move |origin, mode, url| {
            wasos_net::resolve_origin_with_policy(resolver.as_ref(), origin, mode, url, public)
        })
    }

    fn allow_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), wasos_protocol::NetError> {
        self.inner
            .borrow_mut()
            .allow_destination(session, host, port)
    }

    fn revoke_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> bool {
        self.inner
            .borrow_mut()
            .revoke_destination(session, host, port)
    }

    fn fetch(
        &self,
        session: wasos_protocol::SessionId,
        req: &wasos_protocol::NetRequest,
        resolver: &dyn wasos_protocol::DnsResolver,
        transport: &dyn wasos_protocol::NetTransport,
    ) -> Result<wasos_protocol::NetResponse, wasos_protocol::NetError> {
        self.inner.borrow().fetch(session, req, resolver, transport)
    }

    fn set_fetch_limits(
        &mut self,
        limits: wasos_protocol::FetchLimits,
    ) -> Result<(), wasos_protocol::FetchError> {
        self.inner.borrow_mut().set_fetch_limits(limits)
    }

    fn set_fetch_dns_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn wasos_protocol::FetchDnsResolver>,
    ) {
        self.inner.borrow_mut().set_fetch_dns_resolver(resolver);
    }

    fn set_fetch_transport(
        &mut self,
        transport: std::sync::Arc<dyn wasos_protocol::FetchTransport>,
    ) {
        self.inner.borrow_mut().set_fetch_transport(transport);
    }

    fn fetch_stats(&self) -> wasos_protocol::FetchStats {
        self.inner.borrow().fetch_stats()
    }

    fn start_fetch(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        req: wasos_protocol::FetchRequest,
        default_transport: Option<std::sync::Arc<dyn wasos_protocol::FetchTransport>>,
    ) -> Result<wasos_protocol::FetchRequestId, wasos_protocol::FetchError> {
        self.inner
            .borrow_mut()
            .start_fetch(session, origin, generation, req, default_transport)
    }

    fn poll_fetch(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        id: wasos_protocol::FetchRequestId,
        max_len: usize,
    ) -> Result<wasos_protocol::FetchPoll, wasos_protocol::FetchError> {
        self.inner
            .borrow_mut()
            .poll_fetch(caller, origin, generation, id, max_len)
    }

    fn cancel_fetch(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::FetchRequestId,
    ) -> Result<bool, wasos_protocol::FetchError> {
        self.inner.borrow_mut().cancel_fetch(caller, id)
    }

    fn invalidate_fetch_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .borrow_mut()
            .invalidate_fetch_generation(session, new_generation);
    }

    fn clear_inflight_fetches(&mut self) {
        self.inner.borrow_mut().clear_inflight_fetches();
    }

    fn set_ws_limits(
        &mut self,
        limits: wasos_protocol::WsLimits,
    ) -> Result<(), wasos_protocol::WsError> {
        self.inner.borrow_mut().set_ws_limits(limits)
    }

    fn set_ws_dns_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn wasos_protocol::FetchDnsResolver>,
    ) {
        self.inner.borrow_mut().set_ws_dns_resolver(resolver);
    }

    fn set_ws_transport(&mut self, transport: std::sync::Arc<dyn wasos_protocol::WsTransport>) {
        self.inner.borrow_mut().set_ws_transport(transport);
    }

    fn ws_stats(&self) -> wasos_protocol::WsStats {
        self.inner.borrow().ws_stats()
    }

    fn open_ws(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        url: wasos_protocol::WsUrl,
        default_transport: Option<std::sync::Arc<dyn wasos_protocol::WsTransport>>,
    ) -> Result<wasos_protocol::WsChannelId, wasos_protocol::WsError> {
        self.inner
            .borrow_mut()
            .open_ws(session, origin, generation, url, default_transport)
    }

    fn send_ws(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        id: wasos_protocol::WsChannelId,
        msg: wasos_protocol::WsMessage,
    ) -> Result<(), wasos_protocol::WsError> {
        self.inner
            .borrow_mut()
            .send_ws(caller, origin, generation, id, msg)
    }

    fn recv_ws(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        id: wasos_protocol::WsChannelId,
        max_len: usize,
    ) -> Result<wasos_protocol::WsPoll, wasos_protocol::WsError> {
        self.inner
            .borrow_mut()
            .recv_ws(caller, origin, generation, id, max_len)
    }

    fn close_ws(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::WsChannelId,
    ) -> Result<bool, wasos_protocol::WsError> {
        self.inner.borrow_mut().close_ws(caller, id)
    }

    fn invalidate_ws_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .borrow_mut()
            .invalidate_ws_generation(session, new_generation);
    }

    fn clear_active_ws(&mut self) {
        self.inner.borrow_mut().clear_active_ws();
    }

    fn grant_count(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.borrow().grant_count(session)
    }

    fn total_grants(&self) -> usize {
        self.inner.borrow().total_grants()
    }

    fn set_local_server_limits(
        &mut self,
        limits: wasos_protocol::LocalServerLimits,
    ) -> Result<(), wasos_protocol::LocalServerError> {
        self.inner.borrow_mut().set_local_server_limits(limits)
    }

    fn local_server_stats(&self) -> wasos_protocol::LocalServerStats {
        self.inner.borrow().local_server_stats()
    }

    fn active_local_ports(&self, session: wasos_protocol::SessionId) -> Vec<u16> {
        self.inner.borrow().active_local_ports(session)
    }

    fn allow_local_port(
        &mut self,
        session: wasos_protocol::SessionId,
        port: u16,
    ) -> Result<(), wasos_protocol::LocalServerError> {
        self.inner.borrow_mut().allow_local_port(session, port)
    }

    fn revoke_local_port(&mut self, session: wasos_protocol::SessionId, port: u16) -> bool {
        self.inner.borrow_mut().revoke_local_port(session, port)
    }

    fn local_listen(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        host: &str,
        port: u16,
    ) -> Result<wasos_protocol::LocalListenerId, wasos_protocol::LocalServerError> {
        self.inner
            .borrow_mut()
            .local_listen(session, origin, generation, host, port)
    }

    fn local_accept(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        listener_id: wasos_protocol::LocalListenerId,
    ) -> Result<wasos_protocol::LocalServerAcceptPoll, wasos_protocol::LocalServerError> {
        self.inner
            .borrow_mut()
            .local_accept(caller, origin, generation, listener_id)
    }

    fn local_recv(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        conn_id: wasos_protocol::LocalConnId,
        max_len: usize,
    ) -> Result<wasos_protocol::LocalServerRecvPoll, wasos_protocol::LocalServerError> {
        self.inner
            .borrow_mut()
            .local_recv(caller, origin, generation, conn_id, max_len)
    }

    fn local_send(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        conn_id: wasos_protocol::LocalConnId,
        data: &[u8],
    ) -> Result<usize, wasos_protocol::LocalServerError> {
        self.inner
            .borrow_mut()
            .local_send(caller, origin, generation, conn_id, data)
    }

    fn local_close_conn(
        &mut self,
        caller: wasos_protocol::SessionId,
        conn_id: wasos_protocol::LocalConnId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        self.inner.borrow_mut().local_close_conn(caller, conn_id)
    }

    fn local_close_listener(
        &mut self,
        caller: wasos_protocol::SessionId,
        listener_id: wasos_protocol::LocalListenerId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        self.inner
            .borrow_mut()
            .local_close_listener(caller, listener_id)
    }

    fn invalidate_local_server_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .borrow_mut()
            .invalidate_local_server_generation(session, new_generation);
    }

    fn close_internet_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_internet_session(session);
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }
}
