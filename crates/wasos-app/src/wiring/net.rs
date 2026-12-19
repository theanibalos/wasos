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

    fn grant_count(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.grant_count(session)
    }

    fn total_grants(&self) -> usize {
        self.inner.total_grants()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
