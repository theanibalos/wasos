//! Cliente HTTP/1.1 sobre TLS real (`rustls` + `ring`) para WasOS.
mod ranges;
pub use ranges::{OwnedRangeTransport, PinnedRangeTransport};

pub mod local_server;
pub mod test_support;

use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, ServerName};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use wasos_protocol::{
    BlockError, DownloadResult, HttpsError, HttpsLimits, NetError, NetMethod, NetRequest,
    NetResponse, NetTransport, NetUrl, Provider, SessionId,
};

pub const HTTPS_PROVIDER_ID: u64 = 11;

/// Cliente HTTPS síncrono con validación X.509/SNI, presupuesto previo de tamaño
/// y comprobación estricta de descarga completa.
pub struct HttpsClient {
    config: Arc<ClientConfig>,
    limits: HttpsLimits,
}

impl HttpsClient {
    pub fn new(root_ca_ders: &[&[u8]], limits: HttpsLimits) -> Result<Self, HttpsError> {
        let validated = HttpsLimits::new(
            limits.max_download_bytes,
            limits.max_header_bytes,
            limits.timeout_ms,
        )?;
        if root_ca_ders.is_empty() {
            return Err(HttpsError::InvalidCertificate);
        }
        let mut roots = RootCertStore::empty();
        for der in root_ca_ders {
            roots
                .add(CertificateDer::from((*der).to_vec()))
                .map_err(|_| HttpsError::InvalidCertificate)?;
        }
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| HttpsError::TransportFailed)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        Ok(Self {
            config: Arc::new(config),
            limits: validated,
        })
    }

    pub fn limits(&self) -> HttpsLimits {
        self.limits
    }

    pub fn download(&self, addr: SocketAddr, url: &NetUrl) -> Result<DownloadResult, HttpsError> {
        let (status, content_type, _location, body) = self.exchange(addr, NetMethod::Get, url)?;
        if status != 200 {
            return Err(HttpsError::HttpStatus(status));
        }
        Ok(DownloadResult {
            status,
            content_type,
            body,
        })
    }

    pub(crate) fn fetch_raw(
        &self,
        addr: SocketAddr,
        req: &NetRequest,
    ) -> Result<NetResponse, HttpsError> {
        let (status, _ct, location, body) = self.exchange(addr, req.method, &req.url)?;
        Ok(NetResponse {
            status,
            location,
            body,
        })
    }

    fn exchange(
        &self,
        addr: SocketAddr,
        method: NetMethod,
        url: &NetUrl,
    ) -> Result<(u16, Option<String>, Option<String>, Vec<u8>), HttpsError> {
        let server_name = ServerName::try_from(url.host().to_owned())
            .map_err(|_| HttpsError::InvalidCertificate)?;
        let timeout = Duration::from_millis(self.limits.timeout_ms);
        let tcp =
            TcpStream::connect_timeout(&addr, timeout).map_err(|_| HttpsError::TransportFailed)?;
        tcp.set_read_timeout(Some(timeout))
            .map_err(|_| HttpsError::TransportFailed)?;
        tcp.set_write_timeout(Some(timeout))
            .map_err(|_| HttpsError::TransportFailed)?;

        let conn = ClientConnection::new(Arc::clone(&self.config), server_name)
            .map_err(|_| HttpsError::InvalidCertificate)?;
        let mut tls = StreamOwned::new(conn, tcp);
        exchange_stream(&mut tls, self.limits, method, url)
    }
}

fn exchange_stream<S: Read + Write>(
    stream: &mut S,
    limits: HttpsLimits,
    method: NetMethod,
    url: &NetUrl,
) -> Result<(u16, Option<String>, Option<String>, Vec<u8>), HttpsError> {
    let method_str = match method {
        NetMethod::Get => "GET",
        NetMethod::Head => "HEAD",
    };
    let is_default_port = (!url.is_plain_loopback() && url.port() == 443)
        || (url.is_plain_loopback() && url.port() == 80);
    let host_hdr = if is_default_port {
        url.host().to_owned()
    } else {
        format!("{}:{}", url.host(), url.port())
    };
    let req_text = format!(
        "{method_str} {} HTTP/1.1\r\nHost: {host_hdr}\r\nConnection: close\r\nAccept-Encoding: identity\r\n\r\n",
        url.path_and_query()
    );
    stream
        .write_all(req_text.as_bytes())
        .map_err(classify_io_err)?;
    stream.flush().map_err(classify_io_err)?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= limits.max_header_bytes {
            return Err(HttpsError::TooLarge);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(HttpsError::IncompleteDownload),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) => return Err(classify_io_err(err)),
        }
    };

    if header_end > limits.max_header_bytes {
        return Err(HttpsError::TooLarge);
    }

    let header_text =
        std::str::from_utf8(&buf[..header_end]).map_err(|_| HttpsError::InvalidResponse)?;
    let parsed = parse_headers(header_text)?;

    let expected_len = match method {
        NetMethod::Head => 0,
        NetMethod::Get => parsed
            .content_length
            .ok_or(HttpsError::IncompleteDownload)?,
    };

    if expected_len > limits.max_download_bytes {
        return Err(HttpsError::TooLarge);
    }

    let initial_body = &buf[header_end + 4..];
    if initial_body.len() > expected_len {
        return Err(HttpsError::InvalidResponse);
    }

    let mut body = Vec::with_capacity(expected_len);
    body.extend_from_slice(initial_body);

    while body.len() < expected_len {
        match stream.read(&mut chunk) {
            Ok(0) => return Err(HttpsError::IncompleteDownload),
            Ok(n) => {
                let next_len = body.len().saturating_add(n);
                if next_len > expected_len {
                    return Err(HttpsError::InvalidResponse);
                }
                body.extend_from_slice(&chunk[..n]);
            }
            Err(err) => match classify_io_err(err) {
                HttpsError::IncompleteDownload => return Err(HttpsError::IncompleteDownload),
                other => return Err(other),
            },
        }
    }

    if body.len() != expected_len {
        return Err(HttpsError::IncompleteDownload);
    }

    Ok((parsed.status, parsed.content_type, parsed.location, body))
}

fn download_loopback_http(
    addr: SocketAddr,
    url: &NetUrl,
    limits: HttpsLimits,
) -> Result<DownloadResult, HttpsError> {
    if !url.is_plain_loopback() || !addr.ip().is_loopback() {
        return Err(HttpsError::TransportFailed);
    }
    let timeout = Duration::from_millis(limits.timeout_ms);
    let mut tcp =
        TcpStream::connect_timeout(&addr, timeout).map_err(|_| HttpsError::TransportFailed)?;
    tcp.set_read_timeout(Some(timeout))
        .map_err(|_| HttpsError::TransportFailed)?;
    tcp.set_write_timeout(Some(timeout))
        .map_err(|_| HttpsError::TransportFailed)?;
    let (status, content_type, _location, body) =
        exchange_stream(&mut tcp, limits, NetMethod::Get, url)?;
    if status != 200 {
        return Err(HttpsError::HttpStatus(status));
    }
    Ok(DownloadResult {
        status,
        content_type,
        body,
    })
}

struct ParsedHeaders {
    status: u16,
    content_length: Option<usize>,
    content_type: Option<String>,
    location: Option<String>,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_headers(text: &str) -> Result<ParsedHeaders, HttpsError> {
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or(HttpsError::InvalidResponse)?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().ok_or(HttpsError::InvalidResponse)?;
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(HttpsError::InvalidResponse);
    }
    let status: u16 = parts
        .next()
        .ok_or(HttpsError::InvalidResponse)?
        .parse()
        .map_err(|_| HttpsError::InvalidResponse)?;

    let mut content_length = None;
    let mut content_type = None;
    let mut location = None;

    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(HttpsError::InvalidResponse);
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(HttpsError::InvalidResponse);
        } else if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(HttpsError::InvalidResponse);
            }
            let len: usize = value.parse().map_err(|_| HttpsError::InvalidResponse)?;
            content_length = Some(len);
        } else if name.eq_ignore_ascii_case("content-type") {
            content_type = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("location") {
            location = Some(value.to_owned());
        }
    }

    Ok(ParsedHeaders {
        status,
        content_length,
        content_type,
        location,
    })
}

fn classify_io_err(err: std::io::Error) -> HttpsError {
    if let Some(tls_err) = err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        return match tls_err {
            rustls::Error::InvalidCertificate(_)
            | rustls::Error::NoCertificatesPresented
            | rustls::Error::UnsupportedNameType => HttpsError::InvalidCertificate,
            rustls::Error::AlertReceived(alert)
                if matches!(
                    alert,
                    rustls::AlertDescription::BadCertificate
                        | rustls::AlertDescription::UnsupportedCertificate
                        | rustls::AlertDescription::CertificateRevoked
                        | rustls::AlertDescription::CertificateExpired
                        | rustls::AlertDescription::CertificateUnknown
                        | rustls::AlertDescription::UnknownCA
                        | rustls::AlertDescription::CertificateRequired
                ) =>
            {
                HttpsError::InvalidCertificate
            }
            _ => HttpsError::TransportFailed,
        };
    }
    if err.kind() == ErrorKind::UnexpectedEof {
        return HttpsError::IncompleteDownload;
    }
    HttpsError::TransportFailed
}

impl NetTransport for HttpsClient {
    fn send(&self, resolved: SocketAddr, req: &NetRequest) -> Result<NetResponse, NetError> {
        self.fetch_raw(resolved, req).map_err(|err| match err {
            HttpsError::TooLarge => NetError::ResponseTooLarge,
            HttpsError::Unavailable => NetError::Unavailable,
            _ => NetError::TransportFailed,
        })
    }
}

/// Servicio HTTPS por sesión con raíces confiables configurables y métricas auditables.
pub struct HttpsService {
    limits: HttpsLimits,
    trusted_cas: Vec<Vec<u8>>,
    ok_by_session: BTreeMap<u64, usize>,
    rejected_by_session: BTreeMap<u64, usize>,
}

impl Default for HttpsService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for HttpsService {
    fn id(&self) -> u64 {
        HTTPS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl HttpsService {
    pub fn new() -> Self {
        Self {
            limits: HttpsLimits::default(),
            trusted_cas: Vec::new(),
            ok_by_session: BTreeMap::new(),
            rejected_by_session: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: HttpsLimits) -> Result<Self, HttpsError> {
        let validated = HttpsLimits::new(
            limits.max_download_bytes,
            limits.max_header_bytes,
            limits.timeout_ms,
        )?;
        Ok(Self {
            limits: validated,
            trusted_cas: Vec::new(),
            ok_by_session: BTreeMap::new(),
            rejected_by_session: BTreeMap::new(),
        })
    }

    pub fn limits(&self) -> HttpsLimits {
        self.limits
    }

    pub fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), HttpsError> {
        let mut probe = RootCertStore::empty();
        probe
            .add(CertificateDer::from(der.clone()))
            .map_err(|_| HttpsError::InvalidCertificate)?;
        self.trusted_cas.push(der);
        Ok(())
    }

    pub fn add_system_root_cas_from_pem(&mut self, pem: &[u8]) -> Result<usize, HttpsError> {
        let mut probe = RootCertStore::empty();
        let mut loaded = Vec::new();
        for item in CertificateDer::pem_slice_iter(pem) {
            let Ok(cert) = item else {
                continue;
            };
            if probe.add(cert.clone()).is_ok() {
                loaded.push(cert.to_vec());
            }
        }
        if loaded.is_empty() {
            return Err(HttpsError::InvalidCertificate);
        }
        let count = loaded.len();
        self.trusted_cas.extend(loaded);
        Ok(count)
    }

    pub fn add_system_root_cas(&mut self) -> Result<usize, HttpsError> {
        const MAX_BUNDLE_BYTES: u64 = 2 * 1024 * 1024;
        let path = std::path::Path::new("/etc/ssl/certs/ca-certificates.crt");
        let meta = std::fs::metadata(path).map_err(|_| HttpsError::InvalidCertificate)?;
        if meta.len() > MAX_BUNDLE_BYTES {
            return Err(HttpsError::InvalidCertificate);
        }
        let pem = std::fs::read(path).map_err(|_| HttpsError::InvalidCertificate)?;
        self.add_system_root_cas_from_pem(&pem)
    }

    pub fn trusted_ca_count(&self) -> usize {
        self.trusted_cas.len()
    }

    pub fn download(
        &mut self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError> {
        let outcome = if url.is_plain_loopback() {
            download_loopback_http(addr, url, self.limits)
        } else {
            let refs: Vec<&[u8]> = self.trusted_cas.iter().map(Vec::as_slice).collect();
            HttpsClient::new(&refs, self.limits).and_then(|client| client.download(addr, url))
        };
        match &outcome {
            Ok(_) => {
                *self.ok_by_session.entry(session.0).or_insert(0) += 1;
            }
            Err(_) => {
                *self.rejected_by_session.entry(session.0).or_insert(0) += 1;
            }
        }
        outcome
    }

    pub fn range_transport(
        &self,
        addr: SocketAddr,
        url: NetUrl,
        total: u64,
    ) -> Result<OwnedRangeTransport, BlockError> {
        if url.is_plain_loopback() {
            return OwnedRangeTransport::new(None, self.limits, addr, url, total);
        }
        let refs: Vec<&[u8]> = self.trusted_cas.iter().map(Vec::as_slice).collect();
        let client =
            HttpsClient::new(&refs, self.limits).map_err(|_| BlockError::TransportFailed)?;
        OwnedRangeTransport::new(Some(client.config), self.limits, addr, url, total)
    }

    pub fn total_ok(&self) -> usize {
        self.ok_by_session.values().sum()
    }

    pub fn total_rejected(&self) -> usize {
        self.rejected_by_session.values().sum()
    }

    pub fn session_ok(&self, session: SessionId) -> usize {
        self.ok_by_session.get(&session.0).copied().unwrap_or(0)
    }

    pub fn session_rejected(&self, session: SessionId) -> usize {
        self.rejected_by_session
            .get(&session.0)
            .copied()
            .unwrap_or(0)
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.ok_by_session.remove(&session.0);
        self.rejected_by_session.remove(&session.0);
    }

    pub fn clear_all(&mut self) {
        self.trusted_cas.clear();
        self.ok_by_session.clear();
        self.rejected_by_session.clear();
    }
}
