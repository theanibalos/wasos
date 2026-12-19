//! Servidor HTTPS TLS local respaldado por un directorio real en disco.

use crate::test_support::TestPki;
use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_SERVED_WASM_BYTES: u64 = 2 * 1024 * 1024;

pub struct LocalDirTlsServer {
    addr: SocketAddr,
    root_dir: PathBuf,
    ca_der: Vec<u8>,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl LocalDirTlsServer {
    pub fn start(
        dir: PathBuf,
        primary_host: &str,
        extra_hosts: &[&str],
        port: u16,
        write_ca_file: bool,
    ) -> Result<Self, String> {
        let canonical_root = std::fs::canonicalize(&dir)
            .map_err(|e| format!("no se pudo resolver {}: {e}", dir.display()))?;
        if !canonical_root.is_dir() {
            return Err(format!("{} no es un directorio", canonical_root.display()));
        }

        let mut all_hosts = vec![primary_host];
        for h in extra_hosts {
            if !all_hosts.contains(h) {
                all_hosts.push(h);
            }
        }
        let pki = TestPki::generate_multi(primary_host, &all_hosts);
        if write_ca_file {
            std::fs::write(canonical_root.join(".wasos-ca.der"), &pki.ca_der)
                .map_err(|e| format!("no se pudo escribir .wasos-ca.der: {e}"))?;
            std::fs::write(canonical_root.join(".wasos-ca.pem"), &pki.ca_pem)
                .map_err(|e| format!("no se pudo escribir .wasos-ca.pem: {e}"))?;
        }

        let cert = CertificateDer::from(pki.leaf_der);
        let key = PrivateKeyDer::from_pem_slice(&pki.leaf_key_pem)
            .map_err(|e| format!("clave TLS inválida: {e}"))?;
        let server_config = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| format!("protocolos TLS inválidos: {e}"))?
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .map_err(|e| format!("config TLS inválida: {e}"))?,
        );

        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("no se pudo enlazar 127.0.0.1:{port}: {e}"))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("dirección local inválida: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let stop_flag = Arc::clone(&stop);
        let req_count = Arc::clone(&requests);
        let root_for_thread = canonical_root.clone();

        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let Ok(tcp) = stream else {
                    break;
                };
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(3)));
                serve_dir_connection(tcp, &server_config, &root_for_thread, &req_count);
            }
        });

        Ok(Self {
            addr,
            root_dir: canonical_root,
            ca_der: pki.ca_der,
            stop,
            requests,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn ca_der(&self) -> &[u8] {
        &self.ca_der
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::Acquire)
    }

    pub fn wait_until_stopped(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LocalDirTlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

enum ResolveOutcome {
    Ok(Vec<u8>),
    Forbidden,
    NotFound,
}

fn resolve_wasm_file(canonical_root: &Path, raw_target: &str) -> ResolveOutcome {
    let raw_path = raw_target.split(['?', '#']).next().unwrap_or("");
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.bytes().any(|b| b.is_ascii_control())
    {
        return ResolveOutcome::Forbidden;
    }

    let rel = Path::new(trimmed);
    let mut has_component = false;
    for comp in rel.components() {
        has_component = true;
        match comp {
            Component::Normal(seg) => {
                let Some(name) = seg.to_str() else {
                    return ResolveOutcome::Forbidden;
                };
                if name.starts_with('.') {
                    return ResolveOutcome::Forbidden;
                }
            }
            _ => return ResolveOutcome::Forbidden,
        }
    }
    if !has_component || rel.extension().and_then(|e| e.to_str()) != Some("wasm") {
        return ResolveOutcome::Forbidden;
    }

    let joined = canonical_root.join(rel);
    let Ok(resolved) = std::fs::canonicalize(&joined) else {
        return ResolveOutcome::NotFound;
    };
    if !resolved.starts_with(canonical_root) {
        return ResolveOutcome::Forbidden;
    }
    let Ok(meta) = std::fs::metadata(&resolved) else {
        return ResolveOutcome::NotFound;
    };
    if !meta.is_file() || meta.len() > MAX_SERVED_WASM_BYTES {
        return ResolveOutcome::Forbidden;
    }
    match std::fs::read(&resolved) {
        Ok(bytes) => ResolveOutcome::Ok(bytes),
        Err(_) => ResolveOutcome::NotFound,
    }
}

fn serve_dir_connection(
    tcp: TcpStream,
    config: &Arc<ServerConfig>,
    canonical_root: &Path,
    requests: &AtomicUsize,
) {
    let Ok(conn) = rustls::ServerConnection::new(Arc::clone(config)) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(conn, tcp);

    let mut req_buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match tls.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => {
                req_buf.extend_from_slice(&tmp[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n") || req_buf.len() >= 16 * 1024 {
                    break;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::UnexpectedEof
                ) =>
            {
                return;
            }
            Err(_) => return,
        }
    }

    let req_text = String::from_utf8_lossy(&req_buf);
    let mut parts = req_text
        .lines()
        .next()
        .map(|l| l.split_whitespace())
        .into_iter()
        .flatten();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    requests.fetch_add(1, Ordering::AcqRel);

    if method != "GET" && method != "HEAD" {
        write_status(&mut tls, 405, "Method Not Allowed", b"method not allowed");
        return;
    }

    match resolve_wasm_file(canonical_root, target) {
        ResolveOutcome::Ok(body) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = tls.write_all(head.as_bytes());
            if method == "GET" {
                let _ = tls.write_all(&body);
            }
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
        ResolveOutcome::Forbidden => {
            write_status(&mut tls, 403, "Forbidden", b"forbidden");
        }
        ResolveOutcome::NotFound => {
            write_status(&mut tls, 404, "Not Found", b"not found");
        }
    }
}

fn write_status(
    tls: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
    status: u16,
    reason: &str,
    body: &[u8],
) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = tls.write_all(head.as_bytes());
    let _ = tls.write_all(body);
    tls.conn.send_close_notify();
    let _ = tls.flush();
}
