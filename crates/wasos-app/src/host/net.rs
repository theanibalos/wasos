use super::Host;
use wasos_protocol::{
    DnsResolver, DuplicateProvider, NetError, NetRequest, NetResponse, NetTransport, Provider,
    SessionId,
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
    fn grant_count(&self, session: SessionId) -> usize;
    fn total_grants(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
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

    pub fn remove_net(&self) -> bool {
        let Some((id, mut backend)) = self.net.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
