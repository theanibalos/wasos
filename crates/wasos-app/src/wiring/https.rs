use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_https(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_https::HttpsService::default());
        self.install_https_backend(
            Box::new(HttpsAdapter {
                inner,
                range_bytes: wasos_protocol::MAX_BAO_RANGE_BYTES,
            }),
            provider,
        )
    }

    pub fn install_https_with_limits(
        &self,
        limits: wasos_protocol::HttpsLimits,
    ) -> Result<(), wasos_protocol::HttpsError> {
        let (inner, provider) =
            SharedProvider::new(wasos_https::HttpsService::with_limits(limits)?);
        self.install_https_backend(
            Box::new(HttpsAdapter {
                inner,
                range_bytes: limits.max_download_bytes,
            }),
            provider,
        )
        .map_err(|_| wasos_protocol::HttpsError::Unavailable)
    }
}

struct HttpsAdapter {
    range_bytes: usize,
    inner: Rc<RefCell<wasos_https::HttpsService>>,
}

impl crate::HttpsBackend for HttpsAdapter {
    fn range_probe(&self) -> crate::host::RangeProbe {
        let client = self.inner.borrow().download_client();
        Box::new(move |addr, url, cancel| {
            let (transport, len) = client.probe_open_range_transport(addr, url.clone(), cancel)?;
            let mut reader = wasos_https::CachedRangeReader::new(Box::new(transport), url, len)?;
            Ok((
                Box::new(move |offset, read_len, cancel| {
                    reader.read_range(offset, read_len, cancel)
                }),
                len,
            ))
        })
    }
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), wasos_protocol::HttpsError> {
        self.inner.borrow_mut().add_trusted_ca_der(der)
    }

    fn add_system_root_cas(&mut self) -> Result<usize, wasos_protocol::HttpsError> {
        self.inner.borrow_mut().add_system_root_cas()
    }

    fn download(
        &mut self,
        session: wasos_protocol::SessionId,
        addr: std::net::SocketAddr,
        url: &wasos_protocol::NetUrl,
    ) -> Result<wasos_protocol::DownloadResult, wasos_protocol::HttpsError> {
        self.inner.borrow_mut().download(session, addr, url)
    }

    fn download_task(&self) -> (crate::host::DownloadCancel, crate::host::DownloadTask) {
        let client = self.inner.borrow().download_client();
        let inner_cancel = std::sync::Arc::new(wasos_https::DownloadCancel::new());
        let hook_cancel = std::sync::Arc::clone(&inner_cancel);
        let cancel = crate::host::DownloadCancel::with_hook(move || hook_cancel.cancel());
        let task = Box::new(move |addr, url: &wasos_protocol::NetUrl| {
            client.download_cancellable(addr, url, &inner_cancel)
        });
        (cancel, task)
    }
    fn record_download(&mut self, session: wasos_protocol::SessionId, ok: bool) {
        self.inner.borrow_mut().record_download(session, ok);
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
        let transport =
            self.inner
                .borrow()
                .range_transport_with_limit(addr, url, total, self.range_bytes)?;
        Ok(std::sync::Arc::new(transport))
    }

    fn fetch_transport(&self) -> std::sync::Arc<dyn wasos_protocol::FetchTransport> {
        std::sync::Arc::new(self.inner.borrow().fetch_transport())
    }

    fn ws_transport(&self) -> std::sync::Arc<dyn wasos_protocol::WsTransport> {
        std::sync::Arc::new(self.inner.borrow().ws_transport())
    }

    fn stats(&self) -> crate::HttpsStats {
        let inner = self.inner.borrow();
        crate::HttpsStats {
            trusted_cas: inner.trusted_ca_count(),
            total_ok: inner.total_ok(),
            total_rejected: inner.total_rejected(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }
}
