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

pub(crate) type DownloadTask =
    Box<dyn FnOnce(SocketAddr, &NetUrl) -> Result<DownloadResult, HttpsError> + Send>;

#[derive(Clone, Default)]
pub(crate) struct DownloadCancel {
    cancelled: Arc<std::sync::atomic::AtomicBool>,
    on_cancel: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[allow(dead_code)]
impl DownloadCancel {
    pub(crate) fn with_hook(on_cancel: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            on_cancel: Some(Arc::new(on_cancel)),
        }
    }

    pub(crate) fn check(&self) -> Result<(), HttpsError> {
        if self.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            Err(HttpsError::Unavailable)
        } else {
            Ok(())
        }
    }

    pub(crate) fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(on_cancel) = &self.on_cancel {
            on_cancel();
        }
    }
}

pub(crate) type BoundRangeReadFn = Box<
    dyn FnMut(u64, usize, &std::sync::atomic::AtomicBool) -> Result<Vec<u8>, BlockError> + Send,
>;

#[allow(dead_code)]
pub(crate) type RangeProbe = Box<
    dyn FnOnce(
            SocketAddr,
            NetUrl,
            &std::sync::atomic::AtomicBool,
        ) -> Result<(BoundRangeReadFn, u64), BlockError>
        + Send,
>;
pub(crate) trait HttpsBackend {
    fn range_probe(&self) -> RangeProbe;
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), HttpsError>;
    fn add_system_root_cas(&mut self) -> Result<usize, HttpsError>;
    fn download(
        &mut self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError>;
    fn download_task(&self) -> (DownloadCancel, DownloadTask);
    fn record_download(&mut self, session: SessionId, ok: bool);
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
        if self.network_blocked(session, url) {
            return Err(HttpsError::Unavailable);
        }
        let egress = self.session_egress_mode(session);
        match egress {
            wasos_protocol::EgressMode::Airgap => return Err(HttpsError::Unavailable),
            wasos_protocol::EgressMode::LoopbackOnly => {
                if !addr.ip().is_loopback() || !super::net::is_strict_loopback_net_url(url) {
                    return Err(HttpsError::Unavailable);
                }
            }
            wasos_protocol::EgressMode::Standard => {
                if self
                    .current_nav_binding(session)
                    .is_ok_and(|(_, g)| self.public_enabled(session, g))
                    && (url.is_plain_loopback()
                        || !wasos_protocol::is_public_ip(addr.ip())
                        || addr.port() != url.port())
                {
                    return Err(HttpsError::Unavailable);
                }
            }
        }
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(HttpsError::Unavailable);
        }
        let result = backend.download(session, addr, url);
        self.record_resource(session, url, result.as_ref().map_or(0, |r| r.body.len()));
        result
    }

    pub(in crate::host) fn https_download_block_bytes(
        &self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<Vec<u8>, BlockError> {
        self.https_download(session, addr, url)
            .map(|res| res.body)
            .map_err(|err| match err {
                HttpsError::Unavailable => BlockError::Unavailable,
                HttpsError::TooLarge => BlockError::QuotaExceeded,
                HttpsError::HttpStatus(404) => BlockError::NotFound,
                _ => BlockError::TransportFailed,
            })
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
        self.revoke_streams(None);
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
