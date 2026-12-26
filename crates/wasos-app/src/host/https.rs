use super::Host;
use std::net::SocketAddr;
use std::sync::Arc;
use wasos_protocol::{
    BlockError, DownloadResult, DuplicateProvider, FetchTransport, HttpsError, NetUrl, Provider,
    RangeTransport, SessionId, WsTransport,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpsStats {
    pub trusted_cas: usize,
    pub total_ok: usize,
    pub total_rejected: usize,
}

#[allow(dead_code)]
pub(crate) trait HttpsBackend {
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), HttpsError>;
    fn add_system_root_cas(&mut self) -> Result<usize, HttpsError>;
    fn download(
        &mut self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError>;
    fn range_transport(
        &self,
        addr: SocketAddr,
        url: NetUrl,
        total: u64,
    ) -> Result<Arc<dyn RangeTransport + Send + Sync>, BlockError>;
    fn fetch_transport(&self) -> Arc<dyn FetchTransport>;
    fn ws_transport(&self) -> Arc<dyn WsTransport>;
    fn stats(&self) -> HttpsStats;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_https_backend(
        &self,
        backend: Box<dyn HttpsBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.https.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.https.replace(Some((id, backend)));
        Ok(())
    }

    pub fn https_stats(&self) -> Result<HttpsStats, HttpsError> {
        let https = self.https.borrow();
        let (_, backend) = https.as_ref().ok_or(HttpsError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn add_https_trusted_ca(&self, der: Vec<u8>) -> Result<(), HttpsError> {
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        backend.add_trusted_ca_der(der)
    }

    pub fn add_https_system_roots(&self) -> Result<usize, HttpsError> {
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        backend.add_system_root_cas()
    }

    pub fn https_download(
        &self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError> {
        let egress = self.session_egress_mode(session);
        match egress {
            wasos_protocol::EgressMode::Airgap => return Err(HttpsError::Unavailable),
            wasos_protocol::EgressMode::LoopbackOnly => {
                if !addr.ip().is_loopback() || !super::net::is_strict_loopback_net_url(url) {
                    return Err(HttpsError::Unavailable);
                }
            }
            wasos_protocol::EgressMode::Standard => {}
        }
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(HttpsError::Unavailable);
        }
        backend.download(session, addr, url)
    }

    pub(super) fn https_fetch_transport(&self) -> Option<Arc<dyn FetchTransport>> {
        self.https
            .borrow()
            .as_ref()
            .map(|(_, backend)| backend.fetch_transport())
    }

    pub(super) fn https_ws_transport(&self) -> Option<Arc<dyn WsTransport>> {
        self.https
            .borrow()
            .as_ref()
            .map(|(_, backend)| backend.ws_transport())
    }

    pub fn remove_https(&self) -> bool {
        let Some((id, mut backend)) = self.https.take() else {
            return false;
        };
        if let Some((_, blocks)) = self.blocks.borrow_mut().as_mut() {
            blocks.clear_https_resources();
        }
        self.clear_inflight_fetches();
        self.clear_active_ws();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
