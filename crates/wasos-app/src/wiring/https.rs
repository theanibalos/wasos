use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_https(&self) -> Result<(), DuplicateProvider> {
        self.install_https_backend(
            Box::new(HttpsAdapter {
                inner: wasos_https::HttpsService::default(),
            }),
            wasos_https::HttpsService::default(),
        )
    }

    pub fn install_https_with_limits(
        &self,
        limits: wasos_protocol::HttpsLimits,
    ) -> Result<(), wasos_protocol::HttpsError> {
        let svc = wasos_https::HttpsService::with_limits(limits)?;
        let provider = wasos_https::HttpsService::with_limits(limits)?;
        self.install_https_backend(Box::new(HttpsAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::HttpsError::Unavailable)
    }
}

struct HttpsAdapter {
    inner: wasos_https::HttpsService,
}

impl crate::HttpsBackend for HttpsAdapter {
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), wasos_protocol::HttpsError> {
        self.inner.add_trusted_ca_der(der)
    }

    fn add_system_root_cas(&mut self) -> Result<usize, wasos_protocol::HttpsError> {
        self.inner.add_system_root_cas()
    }

    fn download(
        &mut self,
        session: wasos_protocol::SessionId,
        addr: std::net::SocketAddr,
        url: &wasos_protocol::NetUrl,
    ) -> Result<wasos_protocol::DownloadResult, wasos_protocol::HttpsError> {
        self.inner.download(session, addr, url)
    }

    fn range_transport(
        &self,
        addr: std::net::SocketAddr,
        url: wasos_protocol::NetUrl,
        total: u64,
    ) -> Result<
        std::sync::Arc<dyn wasos_protocol::RangeTransport + Send + Sync>,
        wasos_protocol::BlockError,
    > {
        let transport = self.inner.range_transport(addr, url, total)?;
        Ok(std::sync::Arc::new(transport))
    }

    fn fetch_transport(&self) -> std::sync::Arc<dyn wasos_protocol::FetchTransport> {
        std::sync::Arc::new(self.inner.fetch_transport())
    }

    fn ws_transport(&self) -> std::sync::Arc<dyn wasos_protocol::WsTransport> {
        std::sync::Arc::new(self.inner.ws_transport())
    }

    fn stats(&self) -> crate::HttpsStats {
        crate::HttpsStats {
            trusted_cas: self.inner.trusted_ca_count(),
            total_ok: self.inner.total_ok(),
            total_rejected: self.inner.total_rejected(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
