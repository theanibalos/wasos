use crate::HttpsClient;
use BlockError::{
    Cancelled, InvalidContentRange, InvalidRange, QuotaExceeded, SizeMismatch, TransportFailed,
};
use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wasos_protocol::{
    BlockError, ByteRange, ContentRange, HttpsLimits, NetUrl, RangeResponse, RangeTransport,
    is_public_ip,
};

const CANCEL_SLICE: Duration = Duration::from_millis(25);
const MAX_IDLE_CONNS: usize = 8;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

enum RangeConn {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl RangeConn {
    fn set_timeouts(&mut self, slice: Duration) -> Result<(), BlockError> {
        let tcp = match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls.get_mut(),
        };
        tcp.set_read_timeout(Some(slice))
            .map_err(|_| TransportFailed)?;
        tcp.set_write_timeout(Some(slice))
            .map_err(|_| TransportFailed)?;
        Ok(())
    }
}

struct PooledConn {
    conn: RangeConn,
    last_used: Instant,
}

#[derive(Default)]
struct ConnPool {
    idle: Mutex<Vec<PooledConn>>,
}

impl ConnPool {
    fn take(&self) -> Option<RangeConn> {
        let now = Instant::now();
        let mut guard = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(entry) = guard.pop() {
            if now.duration_since(entry.last_used) <= IDLE_TIMEOUT {
                return Some(entry.conn);
            }
        }
        None
    }

    fn put(&self, conn: RangeConn) {
        let now = Instant::now();
        let mut guard = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|e| now.duration_since(e.last_used) <= IDLE_TIMEOUT);
        if guard.len() < MAX_IDLE_CONNS {
            guard.push(PooledConn {
                conn,
                last_used: now,
            });
        }
    }
}

fn validate_range_target(addr: SocketAddr, url: &NetUrl, total: u64) -> Result<(), BlockError> {
    let literal = url.host().parse::<IpAddr>().ok();
    let local = url.host() == "localhost" || literal.is_some_and(|ip| ip.is_loopback());
    if addr.port() != url.port()
        || literal.is_some_and(|ip| ip != addr.ip())
        || (local && !addr.ip().is_loopback())
        || (!local && (url.is_plain_loopback() || !is_public_ip(addr.ip())))
    {
        return Err(TransportFailed);
    }
    if total == 0 {
        return Err(InvalidRange);
    }
    Ok(())
}

/// Transporte de un único paquete. La IP resuelta y el tamaño proceden del host.
pub struct PinnedRangeTransport<'a> {
    client: &'a HttpsClient,
    addr: SocketAddr,
    url: &'a NetUrl,
    total: u64,
    pool: ConnPool,
}

/// Transporte propio (`Send + Sync + 'static`) para lecturas asíncronas cancelables.
pub struct OwnedRangeTransport {
    config: Option<Arc<ClientConfig>>,
    limits: HttpsLimits,
    addr: SocketAddr,
    url: NetUrl,
    total: u64,
    pool: ConnPool,
}

impl OwnedRangeTransport {
    pub(crate) fn new(
        config: Option<Arc<ClientConfig>>,
        limits: HttpsLimits,
        addr: SocketAddr,
        url: NetUrl,
        total: u64,
    ) -> Result<Self, BlockError> {
        validate_range_target(addr, &url, total)?;
        if !url.is_plain_loopback() && config.is_none() {
            return Err(TransportFailed);
        }
        Ok(Self {
            config,
            limits,
            addr,
            url,
            total,
            pool: ConnPool::default(),
        })
    }
}

impl HttpsClient {
    pub fn range_transport<'a>(
        &'a self,
        addr: SocketAddr,
        url: &'a NetUrl,
        total: u64,
    ) -> Result<PinnedRangeTransport<'a>, BlockError> {
        validate_range_target(addr, url, total)?;
        Ok(PinnedRangeTransport {
            client: self,
            addr,
            url,
            total,
            pool: ConnPool::default(),
        })
    }
}

impl RangeTransport for PinnedRangeTransport<'_> {
    fn max_range_bytes(&self) -> usize {
        self.client.limits().max_download_bytes
    }

    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        let cancel = AtomicBool::new(false);
        self.fetch_range_cancellable(url, range, &cancel)
    }

    fn fetch_range_cancellable(
        &self,
        url: &NetUrl,
        range: ByteRange,
        cancel: &AtomicBool,
    ) -> Result<RangeResponse, BlockError> {
        let config = if url.is_plain_loopback() {
            None
        } else {
            Some(&self.client.config)
        };
        fetch_range_inner(
            config,
            self.client.limits(),
            self.addr,
            self.url,
            self.total,
            url,
            range,
            cancel,
            &self.pool,
        )
    }
}

impl RangeTransport for OwnedRangeTransport {
    fn max_range_bytes(&self) -> usize {
        self.limits.max_download_bytes
    }

    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        let cancel = AtomicBool::new(false);
        self.fetch_range_cancellable(url, range, &cancel)
    }

    fn fetch_range_cancellable(
        &self,
        url: &NetUrl,
        range: ByteRange,
        cancel: &AtomicBool,
    ) -> Result<RangeResponse, BlockError> {
        fetch_range_inner(
            self.config.as_ref(),
            self.limits,
            self.addr,
            &self.url,
            self.total,
            url,
            range,
            cancel,
            &self.pool,
        )
    }
}

fn connect_range_conn(
    config: Option<&Arc<ClientConfig>>,
    addr: SocketAddr,
    url: &NetUrl,
    total_timeout: Duration,
    slice: Duration,
    cancel: &AtomicBool,
) -> Result<RangeConn, BlockError> {
    let tcp = TcpStream::connect_timeout(&addr, total_timeout).map_err(|_| {
        if cancel.load(Ordering::Acquire) {
            Cancelled
        } else {
            TransportFailed
        }
    })?;
    if cancel.load(Ordering::Acquire) {
        return Err(Cancelled);
    }
    tcp.set_read_timeout(Some(slice))
        .map_err(|_| TransportFailed)?;
    tcp.set_write_timeout(Some(slice))
        .map_err(|_| TransportFailed)?;
    if url.is_plain_loopback() {
        Ok(RangeConn::Plain(tcp))
    } else {
        let cfg = config.ok_or(TransportFailed)?;
        let name = ServerName::try_from(url.host().to_owned()).map_err(|_| TransportFailed)?;
        let conn = ClientConnection::new(cfg.clone(), name).map_err(|_| TransportFailed)?;
        Ok(RangeConn::Tls(Box::new(StreamOwned::new(conn, tcp))))
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_range_inner(
    config: Option<&Arc<ClientConfig>>,
    limits: HttpsLimits,
    addr: SocketAddr,
    expected_url: &NetUrl,
    total: u64,
    url: &NetUrl,
    range: ByteRange,
    cancel: &AtomicBool,
    pool: &ConnPool,
) -> Result<RangeResponse, BlockError> {
    if cancel.load(Ordering::Acquire) {
        return Err(Cancelled);
    }
    let range = ByteRange::new(range.start, range.end)?;
    if url != expected_url || range.end >= total {
        return Err(InvalidRange);
    }
    if range.len() > limits.max_download_bytes as u64 {
        return Err(QuotaExceeded);
    }
    let total_timeout = Duration::from_millis(limits.timeout_ms);
    let deadline = Instant::now() + total_timeout;
    let slice = CANCEL_SLICE.min(total_timeout);

    // Reutiliza conexiones keep-alive del mismo paquete; reintenta una vez si el socket murió inactivo.
    for attempt in 0..2 {
        let reused = if attempt == 0 { pool.take() } else { None };
        let is_reused = reused.is_some();
        let mut conn = match reused {
            Some(mut c) => {
                if c.set_timeouts(slice).is_err() {
                    continue;
                }
                c
            }
            None => {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .filter(|d| !d.is_zero())
                    .ok_or(TransportFailed)?;
                connect_range_conn(config, addr, url, remaining, slice.min(remaining), cancel)?
            }
        };
        let res = match &mut conn {
            RangeConn::Plain(tcp) => {
                let mut wrapped = CancellableStream {
                    inner: tcp,
                    cancel,
                    deadline,
                };
                exchange(&mut wrapped, url, limits.max_header_bytes, range, total)
            }
            RangeConn::Tls(tls) => {
                let mut wrapped = CancellableStream {
                    inner: tls.as_mut(),
                    cancel,
                    deadline,
                };
                exchange(&mut wrapped, url, limits.max_header_bytes, range, total)
            }
        };
        if cancel.load(Ordering::Acquire) {
            return Err(Cancelled);
        }
        match res {
            Ok((resp, keep_alive)) => {
                if keep_alive {
                    pool.put(conn);
                }
                return Ok(resp);
            }
            Err(TransportFailed) if is_reused && attempt == 0 && Instant::now() < deadline => {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(TransportFailed)
}

struct CancellableStream<'a, S> {
    inner: &'a mut S,
    cancel: &'a AtomicBool,
    deadline: Instant,
}

impl<S: Read> Read for CancellableStream<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
            }
            match self.inner.read(buf) {
                Ok(n) => return Ok(n),
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if self.cancel.load(Ordering::Acquire) {
                        return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
                    }
                    if Instant::now() >= self.deadline {
                        return Err(io::Error::new(ErrorKind::TimedOut, "timeout"));
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }
}

impl<S: Write> Write for CancellableStream<'_, S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
            }
            match self.inner.write(buf) {
                Ok(n) => return Ok(n),
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if self.cancel.load(Ordering::Acquire) {
                        return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
                    }
                    if Instant::now() >= self.deadline {
                        return Err(io::Error::new(ErrorKind::TimedOut, "timeout"));
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
            }
            match self.inner.flush() {
                Ok(()) => return Ok(()),
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if self.cancel.load(Ordering::Acquire) {
                        return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
                    }
                    if Instant::now() >= self.deadline {
                        return Err(io::Error::new(ErrorKind::TimedOut, "timeout"));
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }
}

fn exchange(
    stream: &mut (impl Read + Write),
    url: &NetUrl,
    max_header: usize,
    range: ByteRange,
    total: u64,
) -> Result<(RangeResponse, bool), BlockError> {
    let host = url.host();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    write!(stream, "GET {} HTTP/1.1\r\nHost: {host}:{}\r\nRange: {}\r\nAccept-Encoding: identity\r\nConnection: keep-alive\r\n\r\n",
        url.path_and_query(),url.port(),range.to_header_value())
        .and_then(|_| stream.flush()).map_err(|_| TransportFailed)?;
    read_response(stream, max_header, range, total)
}

fn read_response(
    stream: &mut impl Read,
    max_header: usize,
    range: ByteRange,
    total: u64,
) -> Result<(RangeResponse, bool), BlockError> {
    // No anticipar bytes de aplicación del cuerpo al buscar el fin de cabeceras.
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() == max_header {
            return Err(QuotaExceeded);
        }
        stream.read_exact(&mut byte).map_err(|_| TransportFailed)?;
        head.push(byte[0]);
    }
    let text = std::str::from_utf8(&head[..head.len() - 4]).map_err(|_| InvalidContentRange)?;
    let mut lines = text.split("\r\n");
    let status = lines.next().ok_or(InvalidContentRange)?;
    if !status.starts_with("HTTP/1.1 206 ") || status.chars().any(char::is_control) {
        return Err(InvalidContentRange);
    }
    let mut length = None;
    let mut content_range = None;
    let mut explicit_keep_alive = false;
    let mut explicit_close = false;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(InvalidContentRange)?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.chars().any(|c| c.is_control() && c != '\t')
        {
            return Err(InvalidContentRange);
        }
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(InvalidContentRange);
                }
                length = Some(value.parse::<u64>().map_err(|_| InvalidContentRange)?);
            }
            "content-range" => {
                let parsed = ContentRange::parse(value)?;
                if content_range.is_some() || !parsed.matches(range) || parsed.total != total {
                    return Err(InvalidContentRange);
                }
                content_range = Some(value.to_owned());
            }
            "connection" => {
                for tok in value.split(',') {
                    let tok = tok.trim_matches([' ', '\t']).to_ascii_lowercase();
                    if tok == "close" {
                        explicit_close = true;
                    } else if tok == "keep-alive" {
                        explicit_keep_alive = true;
                    }
                }
            }
            "transfer-encoding" | "content-encoding" => return Err(InvalidContentRange),
            "content-type" if value.to_ascii_lowercase().starts_with("multipart/") => {
                return Err(InvalidContentRange);
            }
            _ => {}
        }
    }
    let content_range = content_range.ok_or(InvalidContentRange)?;
    if length != Some(range.len()) {
        return Err(SizeMismatch);
    }
    let mut body = vec![0; range.len() as usize];
    stream.read_exact(&mut body).map_err(|_| SizeMismatch)?;
    let keep_alive = explicit_keep_alive && !explicit_close;
    if !keep_alive && stream.read(&mut byte).map_err(|_| TransportFailed)? != 0 {
        return Err(SizeMismatch);
    }
    Ok((
        RangeResponse {
            status: 206,
            content_range,
            body,
        },
        keep_alive,
    ))
}

#[test]
fn rejects_before_body() {
    let mut input = &b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/9\r\nContent-Length: 4\r\n\r\ndefg"[..];
    assert_eq!(
        read_response(&mut input, 512, ByteRange::new(3, 5).unwrap(), 9),
        Err(SizeMismatch)
    );
    assert_eq!(input, b"defg");
}
