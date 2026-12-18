//! Servidor TLS local efímero y PKI temporal exclusiva para pruebas de `wasos-https`.

use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

static PKI_SEQ: AtomicUsize = AtomicUsize::new(1);

#[derive(Clone, Debug)]
pub struct TestPki {
    pub ca_der: Vec<u8>,
    pub leaf_der: Vec<u8>,
    pub leaf_key_pem: Vec<u8>,
}

impl TestPki {
    pub fn generate(dns_name: &str) -> Self {
        let seq = PKI_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-pki-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("crear directorio PKI temporal");

        let result = generate_in(&dir, dns_name);
        let _ = std::fs::remove_dir_all(&dir);
        result.expect("generar PKI de prueba con openssl")
    }
}

fn run_openssl(dir: &PathBuf, args: &[&str]) -> Result<(), String> {
    let output = Command::new("openssl")
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(())
}

fn generate_in(dir: &PathBuf, dns_name: &str) -> Result<TestPki, String> {
    run_openssl(
        dir,
        &[
            "ecparam",
            "-name",
            "prime256v1",
            "-genkey",
            "-noout",
            "-out",
            "ca.key",
        ],
    )?;
    let ca_ext = "[v3_ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n";
    std::fs::write(dir.join("ca.ext"), ca_ext).map_err(|e| e.to_string())?;
    run_openssl(
        dir,
        &[
            "req",
            "-new",
            "-x509",
            "-days",
            "2",
            "-key",
            "ca.key",
            "-subj",
            "/CN=WasOS Test CA",
            "-out",
            "ca.pem",
            "-config",
            "/dev/null",
        ],
    )
    .or_else(|_| {
        // Fallback sin -config /dev/null en instalaciones OpenSSL estrictas.
        run_openssl(
            dir,
            &[
                "req",
                "-new",
                "-x509",
                "-days",
                "2",
                "-key",
                "ca.key",
                "-subj",
                "/CN=WasOS Test CA",
                "-out",
                "ca.pem",
            ],
        )
    })?;
    // Re-firmar CA con extensiones CA=TRUE explícitas si hiciera falta usando ca.ext.
    run_openssl(
        dir,
        &[
            "req",
            "-new",
            "-key",
            "ca.key",
            "-subj",
            "/CN=WasOS Test CA",
            "-out",
            "ca.csr",
        ],
    )?;
    run_openssl(
        dir,
        &[
            "x509",
            "-req",
            "-in",
            "ca.csr",
            "-signkey",
            "ca.key",
            "-days",
            "2",
            "-extfile",
            "ca.ext",
            "-extensions",
            "v3_ca",
            "-out",
            "ca.pem",
        ],
    )?;

    run_openssl(
        dir,
        &[
            "ecparam",
            "-name",
            "prime256v1",
            "-genkey",
            "-noout",
            "-out",
            "leaf.key",
        ],
    )?;
    let subj = format!("/CN={dns_name}");
    run_openssl(
        dir,
        &[
            "req", "-new", "-key", "leaf.key", "-subj", &subj, "-out", "leaf.csr",
        ],
    )?;
    let leaf_ext = format!(
        "[v3_req]\nbasicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:{dns_name}\n"
    );
    std::fs::write(dir.join("leaf.ext"), leaf_ext).map_err(|e| e.to_string())?;
    run_openssl(
        dir,
        &[
            "x509",
            "-req",
            "-in",
            "leaf.csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "2",
            "-extfile",
            "leaf.ext",
            "-extensions",
            "v3_req",
            "-out",
            "leaf.pem",
        ],
    )?;

    let ca_pem = std::fs::read(dir.join("ca.pem")).map_err(|e| e.to_string())?;
    let leaf_pem = std::fs::read(dir.join("leaf.pem")).map_err(|e| e.to_string())?;
    let leaf_key_pem = std::fs::read(dir.join("leaf.key")).map_err(|e| e.to_string())?;

    let ca_der = CertificateDer::from_pem_slice(&ca_pem)
        .map_err(|e| e.to_string())?
        .to_vec();
    let leaf_der = CertificateDer::from_pem_slice(&leaf_pem)
        .map_err(|e| e.to_string())?
        .to_vec();

    Ok(TestPki {
        ca_der,
        leaf_der,
        leaf_key_pem,
    })
}

#[derive(Clone, Debug)]
pub enum TestHttpResponse {
    Ok {
        content_type: String,
        body: Vec<u8>,
    },
    OversizedDeclared {
        declared_len: usize,
    },
    Truncated {
        declared_len: usize,
        partial_body: Vec<u8>,
    },
    Status {
        status: u16,
        location: Option<String>,
        body: Vec<u8>,
    },
}

pub struct TestTlsServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl TestTlsServer {
    pub fn start(pki: &TestPki, responses: Vec<TestHttpResponse>) -> Self {
        let cert = CertificateDer::from(pki.leaf_der.clone());
        let key =
            PrivateKeyDer::from_pem_slice(&pki.leaf_key_pem).expect("clave privada PEM válida");
        let server_config = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .expect("protocolos TLS por defecto")
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .expect("configuración TLS del servidor"),
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("enlazar puerto efímero");
        let addr = listener.local_addr().expect("dirección local");
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let mut queue: VecDeque<TestHttpResponse> = responses.into_iter().collect();

        let stop_flag = Arc::clone(&stop);
        let req_count = Arc::clone(&requests);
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
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(2)));
                let resp = if queue.len() > 1 {
                    queue.pop_front()
                } else {
                    queue.front().cloned()
                };
                if let Some(resp) = resp {
                    serve_connection(tcp, &server_config, &resp, &req_count);
                }
            }
        });

        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::Acquire)
    }
}

impl Drop for TestTlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_connection(
    tcp: TcpStream,
    config: &Arc<ServerConfig>,
    resp: &TestHttpResponse,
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

    requests.fetch_add(1, Ordering::AcqRel);

    match resp {
        TestHttpResponse::Ok { content_type, body } => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = tls.write_all(head.as_bytes());
            let _ = tls.write_all(body);
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
        TestHttpResponse::OversizedDeclared { declared_len } => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = tls.write_all(head.as_bytes());
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
        TestHttpResponse::Truncated {
            declared_len,
            partial_body,
        } => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = tls.write_all(head.as_bytes());
            let _ = tls.write_all(partial_body);
            let _ = tls.flush();
            // Cerrar abruptamente sin completar Content-Length ni close_notify.
        }
        TestHttpResponse::Status {
            status,
            location,
            body,
        } => {
            let mut head = format!("HTTP/1.1 {status} Status\r\n");
            if let Some(loc) = location {
                head.push_str(&format!("Location: {loc}\r\n"));
            }
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ));
            let _ = tls.write_all(head.as_bytes());
            let _ = tls.write_all(body);
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    }
}
