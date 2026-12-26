use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_net(&self) -> Result<(), DuplicateProvider> {
        self.install_net_backend(
            Box::new(NetAdapter {
                inner: wasos_net::NetService::default(),
            }),
            wasos_net::NetService::default(),
        )
    }

    pub fn install_net_with_limits(
        &self,
        limits: wasos_protocol::NetLimits,
    ) -> Result<(), wasos_protocol::NetError> {
        let svc = wasos_net::NetService::with_limits(limits)?;
        let provider = wasos_net::NetService::with_limits(limits)?;
        self.install_net_backend(Box::new(NetAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::NetError::Unavailable)
    }
}

struct NetAdapter {
    inner: wasos_net::NetService,
}

impl crate::NetBackend for NetAdapter {
    fn allow_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), wasos_protocol::NetError> {
        self.inner.allow_destination(session, host, port)
    }

    fn revoke_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> bool {
        self.inner.revoke_destination(session, host, port)
    }

    fn fetch(
        &self,
        session: wasos_protocol::SessionId,
        req: &wasos_protocol::NetRequest,
        resolver: &dyn wasos_protocol::DnsResolver,
        transport: &dyn wasos_protocol::NetTransport,
    ) -> Result<wasos_protocol::NetResponse, wasos_protocol::NetError> {
        self.inner.fetch(session, req, resolver, transport)
    }

    fn set_fetch_limits(
        &mut self,
        limits: wasos_protocol::FetchLimits,
    ) -> Result<(), wasos_protocol::FetchError> {
        self.inner.set_fetch_limits(limits)
    }

    fn set_fetch_dns_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn wasos_protocol::FetchDnsResolver>,
    ) {
        self.inner.set_fetch_dns_resolver(resolver);
    }

    fn set_fetch_transport(
        &mut self,
        transport: std::sync::Arc<dyn wasos_protocol::FetchTransport>,
    ) {
        self.inner.set_fetch_transport(transport);
    }

    fn fetch_stats(&self) -> wasos_protocol::FetchStats {
        self.inner.fetch_stats()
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
            .poll_fetch(caller, origin, generation, id, max_len)
    }

    fn cancel_fetch(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::FetchRequestId,
    ) -> Result<bool, wasos_protocol::FetchError> {
        self.inner.cancel_fetch(caller, id)
    }

    fn invalidate_fetch_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .invalidate_fetch_generation(session, new_generation);
    }

    fn clear_inflight_fetches(&mut self) {
        self.inner.clear_inflight_fetches();
    }

    fn set_ws_limits(
        &mut self,
        limits: wasos_protocol::WsLimits,
    ) -> Result<(), wasos_protocol::WsError> {
        self.inner.set_ws_limits(limits)
    }

    fn set_ws_dns_resolver(
        &mut self,
        resolver: std::sync::Arc<dyn wasos_protocol::FetchDnsResolver>,
    ) {
        self.inner.set_ws_dns_resolver(resolver);
    }

    fn set_ws_transport(&mut self, transport: std::sync::Arc<dyn wasos_protocol::WsTransport>) {
        self.inner.set_ws_transport(transport);
    }

    fn ws_stats(&self) -> wasos_protocol::WsStats {
        self.inner.ws_stats()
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
        self.inner.send_ws(caller, origin, generation, id, msg)
    }

    fn recv_ws(
        &mut self,
        caller: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        generation: wasos_protocol::NavGeneration,
        id: wasos_protocol::WsChannelId,
        max_len: usize,
    ) -> Result<wasos_protocol::WsPoll, wasos_protocol::WsError> {
        self.inner.recv_ws(caller, origin, generation, id, max_len)
    }

    fn close_ws(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::WsChannelId,
    ) -> Result<bool, wasos_protocol::WsError> {
        self.inner.close_ws(caller, id)
    }

    fn invalidate_ws_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner.invalidate_ws_generation(session, new_generation);
    }

    fn clear_active_ws(&mut self) {
        self.inner.clear_active_ws();
    }

    fn grant_count(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.grant_count(session)
    }

    fn total_grants(&self) -> usize {
        self.inner.total_grants()
    }

    fn set_local_server_limits(
        &mut self,
        limits: wasos_protocol::LocalServerLimits,
    ) -> Result<(), wasos_protocol::LocalServerError> {
        self.inner.set_local_server_limits(limits)
    }

    fn local_server_stats(&self) -> wasos_protocol::LocalServerStats {
        self.inner.local_server_stats()
    }

    fn active_local_ports(&self, session: wasos_protocol::SessionId) -> Vec<u16> {
        self.inner.active_local_ports(session)
    }

    fn allow_local_port(
        &mut self,
        session: wasos_protocol::SessionId,
        port: u16,
    ) -> Result<(), wasos_protocol::LocalServerError> {
        self.inner.allow_local_port(session, port)
    }

    fn revoke_local_port(&mut self, session: wasos_protocol::SessionId, port: u16) -> bool {
        self.inner.revoke_local_port(session, port)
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
            .local_send(caller, origin, generation, conn_id, data)
    }

    fn local_close_conn(
        &mut self,
        caller: wasos_protocol::SessionId,
        conn_id: wasos_protocol::LocalConnId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        self.inner.local_close_conn(caller, conn_id)
    }

    fn local_close_listener(
        &mut self,
        caller: wasos_protocol::SessionId,
        listener_id: wasos_protocol::LocalListenerId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        self.inner.local_close_listener(caller, listener_id)
    }

    fn invalidate_local_server_generation(
        &mut self,
        session: wasos_protocol::SessionId,
        new_generation: wasos_protocol::NavGeneration,
    ) {
        self.inner
            .invalidate_local_server_generation(session, new_generation);
    }

    fn close_internet_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_internet_session(session);
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
