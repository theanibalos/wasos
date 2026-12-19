//! Servidor TLS local efímero y PKI temporal exclusiva para pruebas de `wasos-https`.

use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

static PKI_SEQ: AtomicUsize = AtomicUsize::new(1);

#[derive(Clone, Debug)]
pub struct TestPki {
    pub ca_pem: Vec<u8>,
    pub ca_der: Vec<u8>,
    pub leaf_der: Vec<u8>,
    pub leaf_key_pem: Vec<u8>,
}

impl TestPki {
    pub fn generate(dns_name: &str) -> Self {
        Self::generate_multi(dns_name, &[dns_name])
    }

    pub fn generate_multi(primary_cn: &str, dns_names: &[&str]) -> Self {
        let seq = PKI_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-pki-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("crear directorio PKI temporal");

        let names: Vec<&str> = if dns_names.is_empty() {
            vec![primary_cn]
        } else {
            dns_names.to_vec()
        };
        let result = generate_in(&dir, primary_cn, &names);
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

fn generate_in(dir: &PathBuf, primary_cn: &str, dns_names: &[&str]) -> Result<TestPki, String> {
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
    let subj = format!("/CN={primary_cn}");
    run_openssl(
        dir,
        &[
            "req", "-new", "-key", "leaf.key", "-subj", &subj, "-out", "leaf.csr",
        ],
    )?;
    let san_list = dns_names
        .iter()
        .map(|name| format!("DNS:{name}"))
        .collect::<Vec<_>>()
        .join(",");
    let leaf_ext = format!(
        "[v3_req]\nbasicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName={san_list}\n"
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
        ca_pem,
        ca_der,
        leaf_der,
        leaf_key_pem,
    })
}

#[derive(Clone, Debug)]
pub enum TestHttpResponse {
    Partial {
        content_range: String,
        body: Vec<u8>,
    },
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
    served_ranges: Arc<Mutex<Vec<(u64, u64)>>>,
    handle: Option<JoinHandle<()>>,
}

enum ServerMode {
    Queue(VecDeque<TestHttpResponse>),
    Router(BTreeMap<String, TestHttpResponse>),
    Ranges {
        data: Vec<u8>,
        served_ranges: Arc<Mutex<Vec<(u64, u64)>>>,
    },
}

impl TestTlsServer {
    pub fn start(pki: &TestPki, responses: Vec<TestHttpResponse>) -> Self {
        Self::start_mode(pki, ServerMode::Queue(responses.into_iter().collect()))
    }

    pub fn start_router(pki: &TestPki, routes: BTreeMap<String, TestHttpResponse>) -> Self {
        Self::start_mode(pki, ServerMode::Router(routes))
    }

    pub fn start_ranges(pki: &TestPki, data: Vec<u8>) -> Self {
        let served_ranges = Arc::new(Mutex::new(Vec::new()));
        Self::start_mode(
            pki,
            ServerMode::Ranges {
                data,
                served_ranges,
            },
        )
    }

    fn start_mode(pki: &TestPki, mut mode: ServerMode) -> Self {
        let served_ranges = match &mode {
            ServerMode::Ranges { served_ranges, .. } => Arc::clone(served_ranges),
            _ => Arc::new(Mutex::new(Vec::new())),
        };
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
                serve_connection(tcp, &server_config, &mut mode, &req_count);
            }
        });

        Self {
            addr,
            stop,
            requests,
            served_ranges,
            handle: Some(handle),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::Acquire)
    }

    pub fn served_ranges(&self) -> Vec<(u64, u64)> {
        self.served_ranges.lock().unwrap().clone()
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
    mode: &mut ServerMode,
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

    let resp = match mode {
        ServerMode::Queue(queue) => {
            let selected = if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            };
            let Some(resp) = selected else {
                return;
            };
            resp
        }
        ServerMode::Router(routes) => {
            let req_text = String::from_utf8_lossy(&req_buf);
            let target = req_text
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/");
            routes
                .get(target)
                .cloned()
                .unwrap_or_else(|| TestHttpResponse::Status {
                    status: 404,
                    location: None,
                    body: b"not found".to_vec(),
                })
        }
        ServerMode::Ranges {
            data,
            served_ranges,
        } => {
            let req_text = String::from_utf8_lossy(&req_buf);
            let mut parsed = None;
            for line in req_text.split("\r\n") {
                if let Some((name, val)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("range")
                    && let Some(spec) = val.trim().strip_prefix("bytes=")
                    && let Some((s, e)) = spec.split_once('-')
                    && let (Ok(start), Ok(end)) = (s.parse::<u64>(), e.parse::<u64>())
                {
                    parsed = Some((start, end));
                }
            }
            if let Some((start, end)) = parsed
                && start <= end
                && (end as usize) < data.len()
            {
                served_ranges.lock().unwrap().push((start, end));
                TestHttpResponse::Partial {
                    content_range: format!("bytes {start}-{end}/{}", data.len()),
                    body: data[start as usize..=end as usize].to_vec(),
                }
            } else {
                TestHttpResponse::Status {
                    status: 416,
                    location: None,
                    body: Vec::new(),
                }
            }
        }
    };

    requests.fetch_add(1, Ordering::AcqRel);

    match &resp {
        TestHttpResponse::Partial {
            content_range,
            body,
        } => {
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: {content_range}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = tls.write_all(head.as_bytes());
            let _ = tls.write_all(body);
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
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
