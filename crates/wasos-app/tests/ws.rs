#![cfg(all(
    feature = "abi",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache"
))]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_https::ws::compute_accept_key;
use wasos_protocol::{
    AppRoute, FetchDnsResolver, FetchError, VerifiedOrigin, WsConnection, WsError, WsLimits,
    WsMessage, WsPoll, WsTransport, WsUrl,
};

struct TestLoopbackWsServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    saw_masked_client_frame: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestLoopbackWsServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback ws");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let saw_masked = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let saw_masked_bg = Arc::clone(&saw_masked);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut buf = vec![0u8; 4096];
                        let n = match stream.read(&mut buf) {
                            Ok(n) if n > 0 => n,
                            _ => continue,
                        };
                        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let Some(header_end) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let key = text[..header_end].split("\r\n").find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("sec-websocket-key")
                                .then(|| v.trim().to_owned())
                        });
                        let Some(key) = key else {
                            continue;
                        };
                        let accept = compute_accept_key(&key);
                        let resp = format!(
                            "HTTP/1.1 101 Switching Protocols\r\n\
                             Upgrade: websocket\r\n\
                             Connection: Upgrade\r\n\
                             Sec-WebSocket-Accept: {accept}\r\n\r\n"
                        );
                        if stream.write_all(resp.as_bytes()).is_err() {
                            continue;
                        }
                        let _ = stream.flush();

                        // Loop de eco RFC 6455
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                        while !stop_bg.load(Ordering::Acquire) {
                            let mut hdr = [0u8; 2];
                            match stream.read_exact(&mut hdr) {
                                Ok(()) => {}
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::TimedOut
                                            | std::io::ErrorKind::WouldBlock
                                    ) =>
                                {
                                    continue;
                                }
                                Err(_) => break,
                            }
                            let opcode = hdr[0] & 0x0f;
                            let masked = (hdr[1] & 0x80) != 0;
                            if !masked {
                                break;
                            }
                            saw_masked_bg.store(true, Ordering::Release);
                            let len7 = hdr[1] & 0x7f;
                            let len: usize = match len7 {
                                0..=125 => len7 as usize,
                                126 => {
                                    let mut ext = [0u8; 2];
                                    if stream.read_exact(&mut ext).is_err() {
                                        break;
                                    }
                                    u16::from_be_bytes(ext) as usize
                                }
                                _ => break,
                            };
                            let mut mask = [0u8; 4];
                            if stream.read_exact(&mut mask).is_err() {
                                break;
                            }
                            let mut payload = vec![0u8; len];
                            if len > 0 && stream.read_exact(&mut payload).is_err() {
                                break;
                            }
                            for (i, b) in payload.iter_mut().enumerate() {
                                *b ^= mask[i & 3];
                            }
                            if opcode == 0x8 {
                                let _ = stream.write_all(&[0x88, 0x00]);
                                let _ = stream.flush();
                                break;
                            }
                            let mut reply = Vec::with_capacity(4 + payload.len());
                            reply.push(0x80 | opcode);
                            if payload.len() <= 125 {
                                reply.push(payload.len() as u8);
                            } else {
                                reply.push(126);
                                reply.extend_from_slice(&(payload.len() as u16).to_be_bytes());
                            }
                            reply.extend_from_slice(&payload);
                            if stream.write_all(&reply).is_err() {
                                break;
                            }
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            saw_masked_client_frame: saw_masked,
            handle: Some(handle),
        }
    }
}

impl Drop for TestLoopbackWsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct MockDns {
    entries: BTreeMap<String, Vec<IpAddr>>,
}

impl FetchDnsResolver for MockDns {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
        self.entries
            .get(&host.to_ascii_lowercase())
            .cloned()
            .ok_or(FetchError::TransportFailed)
    }
}

struct MockWsConn {
    rx: Arc<Mutex<VecDeque<WsMessage>>>,
    echo: bool,
    stall_tx: bool,
    closed: bool,
}

impl WsConnection for MockWsConn {
    fn send_message(&mut self, msg: &WsMessage) -> Result<(), WsError> {
        if self.closed {
            return Err(WsError::Closed);
        }
        if self.stall_tx {
            thread::sleep(Duration::from_millis(120));
            return Ok(());
        }
        if self.echo
            && let Ok(mut q) = self.rx.lock()
        {
            q.push_back(msg.clone());
        }
        Ok(())
    }

    fn recv_message(&mut self, max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
        if self.closed {
            return Err(WsError::Closed);
        }
        let Ok(mut q) = self.rx.lock() else {
            return Ok(None);
        };
        let Some(front) = q.front() else {
            return Ok(None);
        };
        if front.payload.len() > max_bytes {
            return Err(WsError::MessageTooLarge);
        }
        Ok(q.pop_front())
    }

    fn close(&mut self) {
        self.closed = true;
    }
}

struct MockWsTransport {
    pinned_seen: Arc<Mutex<Vec<SocketAddr>>>,
    echo: bool,
    stall_tx: bool,
    preload: Arc<Mutex<VecDeque<WsMessage>>>,
}

impl WsTransport for MockWsTransport {
    fn connect(
        &self,
        resolved: SocketAddr,
        _url: &WsUrl,
        _limits: WsLimits,
        _cancelled: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        if let Ok(mut seen) = self.pinned_seen.lock() {
            seen.push(resolved);
        }
        let rx = if self.echo {
            Arc::new(Mutex::new(VecDeque::new()))
        } else {
            Arc::clone(&self.preload)
        };
        Ok(Box::new(MockWsConn {
            rx,
            echo: self.echo,
            stall_tx: self.stall_tx,
            closed: false,
        }))
    }
}

fn compile_scripted_ws_guest(url: &str, kind: u8, send_payload: &[u8], out_cap: u32) -> Vec<u8> {
    let url_bytes = url.as_bytes();
    let url_data = url_bytes
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let payload_data = send_payload
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let wat = format!(
        r#"
    (module
      (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
      (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
      (import "wasos_v1" "handle_close" (func $ws_close (param i64) (result i32)))
      (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
      (memory (export "memory") 1)
      (data (i32.const 0) "{url_data}")
      (data (i32.const 256) "{payload_data}")
      (global $ch (mut i64) (i64.const 0))
      (global $phase (mut i32) (i32.const 0))
      (global $next_req (mut i64) (i64.const 1))
      (global $last_kind (mut i32) (i32.const 0))

      (func $ws_open (param $ptr i32) (param $len i32) (result i64)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 21))
        (i32.store (i32.const 8240) (local.get $ptr))
        (i32.store (i32.const 8244) (local.get $len))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i64.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i64.const -5)))
        )
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
        )
        (i64.load (i32.const 8272))
      )
      (func $ws_send (param $h i64) (param $k i32) (param $ptr i32) (param $len i32) (result i32)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 22))
        (i64.store (i32.const 8208) (local.get $h))
        (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $k)))
        (i32.store (i32.const 8240) (local.get $ptr))
        (i32.store (i32.const 8244) (local.get $len))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -5)))
        )
        (i32.load (i32.const 8264))
      )
      (func $ws_recv (param $h i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
        (local $req i64)
        (local $st i32)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 23))
        (i64.store (i32.const 8208) (local.get $h))
        (i32.store (i32.const 8248) (local.get $out_ptr))
        (i32.store (i32.const 8252) (local.get $out_cap))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -5)))
        )
        (local.set $st (i32.load (i32.const 8264)))
        (if (i32.eq (local.get $st) (i32.const -5))
          (then (return (i32.const 0)))
        )
        (if (i32.ne (local.get $st) (i32.const 0))
          (then (return (local.get $st)))
        )
        (global.set $last_kind (i32.wrap_i64 (i64.load (i32.const 8280))))
        (i32.wrap_i64 (i64.load (i32.const 8272)))
      )

      (func $log_i32 (param $v i32)
        (local $p i32)
        (local $n i32)
        (local $neg i32)
        (local.set $p (i32.const 900))
        (if (i32.lt_s (local.get $v) (i32.const 0))
          (then
            (local.set $neg (i32.const 1))
            (local.set $v (i32.sub (i32.const 0) (local.get $v)))
          )
        )
        (if (i32.eq (local.get $v) (i32.const 0))
          (then
            (i32.store8 (i32.const 900) (i32.const 48))
            (drop (call $log (i32.const 900) (i32.const 1)))
            (return)
          )
        )
        (local.set $p (i32.const 930))
        (block $done
          (loop $digits
            (br_if $done (i32.eq (local.get $v) (i32.const 0)))
            (local.set $p (i32.sub (local.get $p) (i32.const 1)))
            (i32.store8 (local.get $p)
              (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10))))
            (local.set $v (i32.div_u (local.get $v) (i32.const 10)))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
            (br $digits)
          )
        )
        (if (local.get $neg)
          (then
            (local.set $p (i32.sub (local.get $p) (i32.const 1)))
            (i32.store8 (local.get $p) (i32.const 45))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
          )
        )
        (drop (call $log (local.get $p) (local.get $n)))
      )

      (func (export "wasos_init") (param i32 i32))

      (func (export "wasos_frame") (param i32)
        (local $r i32)
        (local $ch i64)
        (if (i32.eq (global.get $phase) (i32.const 0))
          (then
            (local.set $ch (call $ws_open (i32.const 0) (i32.const {url_len})))
            (if (i64.le_s (local.get $ch) (i64.const 0))
              (then
                (call $log_i32 (i32.wrap_i64 (local.get $ch)))
                (global.set $phase (i32.const 9))
                (return)
              )
            )
            (global.set $ch (local.get $ch))
            (local.set $r (call $ws_send (local.get $ch) (i32.const {kind}) (i32.const 256) (i32.const {pay_len})))
            (if (i32.lt_s (local.get $r) (i32.const 0))
              (then
                (call $log_i32 (local.get $r))
                (global.set $phase (i32.const 9))
                (return)
              )
            )
            (global.set $phase (i32.const 1))
            (return)
          )
        )
        (if (i32.eq (global.get $phase) (i32.const 1))
          (then
            (local.set $r (call $ws_recv (global.get $ch) (i32.const 512) (i32.const {out_cap})))
            (if (i32.eq (local.get $r) (i32.const 0))
              (then (return))
            )
            (if (i32.lt_s (local.get $r) (i32.const 0))
              (then
                (call $log_i32 (local.get $r))
                (global.set $phase (i32.const 9))
                (return)
              )
            )
            ;; Prefijo con kind numérico (de CqEntry::aux) y payload en 512
            (call $log_i32 (global.get $last_kind))
            (if (i32.gt_s (local.get $r) (i32.const 0))
              (then
                (drop (call $log (i32.const 512) (local.get $r)))
              )
            )
            (drop (call $ws_close (global.get $ch)))
            (global.set $phase (i32.const 9))
          )
        )
      )
    )
    "#,
        url_len = url_bytes.len(),
        pay_len = send_payload.len(),
    );
    wat::parse_str(&wat).expect("compilar scripted ws guest")
}

fn new_host() -> wasos_app::Host {
    wasos_app::boot().expect("boot host")
}

#[test]
fn wasm_ws_live_echo_and_granted() {
    let server = TestLoopbackWsServer::start();
    let host = new_host();
    let session = host.open_session().expect("session");
    let sid = session.id();
    let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(server.addr.port()))
        .expect("loopback origin");
    host.host_navigate(sid, origin, AppRoute::parse("/").expect("route"))
        .expect("nav");

    // 1. Eco de texto mismo origen sobre TCP real RFC 6455
    let text_wasm = compile_scripted_ws_guest("/live", 1, b"ping-wasos", 256);
    let inst = host.spawn_abi_app(sid, &text_wasm, 16, 16).expect("spawn");
    let start = Instant::now();
    let mut logs = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        let rep = host
            .step_abi_app(sid, inst, 16, 1, Vec::new())
            .expect("step");
        if !rep.logs.is_empty() {
            logs = rep.logs;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(logs, vec!["1", "ping-wasos"]);
    assert!(
        server.saw_masked_client_frame.load(Ordering::Acquire),
        "el cliente debe enmascarar sus tramas RFC 6455"
    );
    host.destroy_abi_app(sid, inst).expect("destroy");

    // 2. Eco binario sobre TCP real RFC 6455
    let bin_wasm = compile_scripted_ws_guest("/live", 2, b"BIN!", 256);
    let inst2 = host.spawn_abi_app(sid, &bin_wasm, 16, 16).expect("spawn2");
    let start = Instant::now();
    let mut logs2 = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        let rep = host
            .step_abi_app(sid, inst2, 16, 2, Vec::new())
            .expect("step2");
        if !rep.logs.is_empty() {
            logs2 = rep.logs;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(logs2, vec!["2", "BIN!"]);
    host.destroy_abi_app(sid, inst2).expect("destroy2");

    // 3. Cross-origin wss:// con concesión explícita e IP pública fijada
    let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    let mut dns_map = BTreeMap::new();
    dns_map.insert("live.example.org".to_owned(), vec![public_ip]);
    host.set_net_ws_dns_resolver(Arc::new(MockDns { entries: dns_map }))
        .expect("set dns");
    let seen = Arc::new(Mutex::new(Vec::new()));
    host.set_net_ws_transport(Arc::new(MockWsTransport {
        pinned_seen: Arc::clone(&seen),
        echo: true,
        stall_tx: false,
        preload: Arc::new(Mutex::new(VecDeque::new())),
    }))
    .expect("set transport");
    host.allow_net_destination(sid, "live.example.org", 443)
        .expect("grant wss");
    let cross_origin = VerifiedOrigin::https("app.example.com", None).expect("https origin");
    host.host_navigate(sid, cross_origin, AppRoute::parse("/").expect("route"))
        .expect("nav https");

    let cross_wasm =
        compile_scripted_ws_guest("wss://live.example.org/stream", 1, b"granted-live", 256);
    let inst3 = host
        .spawn_abi_app(sid, &cross_wasm, 16, 16)
        .expect("spawn3");
    let start = Instant::now();
    let mut logs3 = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        let rep = host
            .step_abi_app(sid, inst3, 16, 3, Vec::new())
            .expect("step3");
        if !rep.logs.is_empty() {
            logs3 = rep.logs;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(logs3, vec!["1", "granted-live"]);
    assert_eq!(
        seen.lock().expect("seen").as_slice(),
        &[SocketAddr::new(public_ip, 443)]
    );

    host.shutdown();
    let stats = host.ws_stats().expect("ws_stats");
    assert_eq!(stats.active_channels, 0);
    assert_eq!(stats.rx_queued_bytes, 0);
    assert_eq!(stats.tx_queued_bytes, 0);
}

#[test]
fn wasm_ws_quota_backpressure_ssrf_and_stale_gen_attack() {
    let host = new_host();
    let session1 = host.open_session().expect("s1");
    let session2 = host.open_session().expect("s2");
    let s1 = session1.id();
    let s2 = session2.id();
    let origin = VerifiedOrigin::https("app.example.com", None).expect("https origin");
    host.host_navigate(s1, origin.clone(), AppRoute::parse("/").expect("r"))
        .expect("nav s1");
    host.host_navigate(s2, origin.clone(), AppRoute::parse("/").expect("r"))
        .expect("nav s2");

    let public_ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    let mut dns_map = BTreeMap::new();
    dns_map.insert("good.example.org".to_owned(), vec![public_ip]);
    dns_map.insert(
        "rebind.example.org".to_owned(),
        vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))],
    );
    dns_map.insert(
        "mixed.example.org".to_owned(),
        vec![public_ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))],
    );
    host.set_net_ws_dns_resolver(Arc::new(MockDns { entries: dns_map }))
        .expect("dns");

    let preload = Arc::new(Mutex::new(VecDeque::new()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    host.set_net_ws_transport(Arc::new(MockWsTransport {
        pinned_seen: Arc::clone(&seen),
        echo: false,
        stall_tx: true,
        preload: Arc::clone(&preload),
    }))
    .expect("transport");

    // 1. Cross-origin sin concesión -> -2 (PermissionDenied)
    let ungranted_wasm = compile_scripted_ws_guest("wss://evil.example.net/ws", 1, b"x", 64);
    let inst = host
        .spawn_abi_app(s1, &ungranted_wasm, 16, 16)
        .expect("spawn ungranted");
    let rep = host
        .step_abi_app(s1, inst, 16, 1, Vec::new())
        .expect("step");
    assert_eq!(rep.logs, vec!["-2"]);
    host.destroy_abi_app(s1, inst).expect("destroy");

    // 2. Downgrade wss -> ws aunque exista grant -> -2 (PermissionDenied)
    host.allow_net_destination(s1, "127.0.0.1", 8080)
        .expect("grant loop");
    let downgrade_wasm = compile_scripted_ws_guest("ws://127.0.0.1:8080/live", 1, b"x", 64);
    let inst = host
        .spawn_abi_app(s1, &downgrade_wasm, 16, 16)
        .expect("spawn downgrade");
    let rep = host
        .step_abi_app(s1, inst, 16, 2, Vec::new())
        .expect("step");
    assert_eq!(rep.logs, vec!["-2"]);
    host.destroy_abi_app(s1, inst).expect("destroy");

    // 3. SSRF literal, DNS rebinding y respuesta mixta -> -2 (PermissionDenied)
    for host_name in [
        "169.254.169.254",
        "[::ffff:127.0.0.1]",
        "rebind.example.org",
        "mixed.example.org",
    ] {
        let clean_host = host_name.trim_matches(['[', ']']);
        host.allow_net_destination(s1, clean_host, 443)
            .expect("grant ssrf test");
        let wasm = compile_scripted_ws_guest(&format!("wss://{host_name}/ws"), 1, b"x", 64);
        let i = host.spawn_abi_app(s1, &wasm, 16, 16).expect("spawn ssrf");
        let rep = host.step_abi_app(s1, i, 16, 3, Vec::new()).expect("step");
        assert_eq!(rep.logs, vec!["-2"], "SSRF no bloqueado para {host_name}");
        host.destroy_abi_app(s1, i).expect("destroy");
    }

    // 4. Límites estrictos: 1 canal por sesión, TX max 1 msg / 8B, RX max 2 msg / 8B
    let tight = WsLimits::new(256, 64, 1, 2, 2, 8, 1, 8, 5_000).expect("tight limits");
    host.set_net_ws_limits(tight).expect("set limits");
    host.allow_net_destination(s1, "good.example.org", 443)
        .expect("grant good");

    // Precargar 6 mensajes de 4 bytes en RX para verificar backpressure estricto
    {
        let mut q = preload.lock().expect("preload");
        for i in 0..6u8 {
            q.push_back(WsMessage::text(vec![b'a' + i, b'-', b'o', b'k']));
        }
    }

    let url = WsUrl::parse("wss://good.example.org/live").expect("url");
    let ch1 = host.open_dynamic_ws(s1, url.clone()).expect("open ch1");
    // Cuota de canales por sesión -> QuotaExceeded
    assert_eq!(
        host.open_dynamic_ws(s1, url.clone()),
        Err(WsError::QuotaExceeded)
    );
    // Aislamiento entre sesiones -> WrongOwner
    assert_eq!(
        host.send_dynamic_ws(s2, ch1, WsMessage::text(b"hi".to_vec())),
        Err(WsError::WrongOwner)
    );
    assert_eq!(host.recv_dynamic_ws(s2, ch1, 64), Err(WsError::WrongOwner));
    assert_eq!(host.close_dynamic_ws(s2, ch1), Err(WsError::WrongOwner));

    // Verificar backpressure RX: el worker nunca supera 8 bytes en cola
    thread::sleep(Duration::from_millis(80));
    let stats_rx = host.ws_stats().expect("stats rx");
    assert!(
        stats_rx.rx_queued_bytes <= 8,
        "backpressure RX excedido: {}",
        stats_rx.rx_queued_bytes
    );

    // Drenar los 6 mensajes sin perder ninguno
    let mut received = Vec::new();
    let start = Instant::now();
    while received.len() < 6 && start.elapsed() < Duration::from_secs(3) {
        match host.recv_dynamic_ws(s1, ch1, 64).expect("recv") {
            WsPoll::Message(msg) => received.push(msg.payload),
            WsPoll::Pending => thread::sleep(Duration::from_millis(5)),
            WsPoll::Closed => break,
        }
    }
    assert_eq!(received.len(), 6);
    assert_eq!(received[0], b"a-ok");
    assert_eq!(received[5], b"f-ok");

    // Verificar backpressure TX: primer mensaje llena la cola (1 msg), segundo y tercero -> QueueFull
    host.send_dynamic_ws(s1, ch1, WsMessage::text(b"1234".to_vec()))
        .expect("tx 1");
    let tx_err = host.send_dynamic_ws(s1, ch1, WsMessage::text(b"5678".to_vec()));
    assert!(
        matches!(tx_err, Ok(()) | Err(WsError::QueueFull)),
        "inesperado: {tx_err:?}"
    );
    // Saturar garantizando al menos un QueueFull cuando el worker está en stall_tx
    let mut saw_queue_full = matches!(tx_err, Err(WsError::QueueFull));
    for _ in 0..4 {
        if host.send_dynamic_ws(s1, ch1, WsMessage::text(b"abcd".to_vec()))
            == Err(WsError::QueueFull)
        {
            saw_queue_full = true;
            break;
        }
    }
    assert!(saw_queue_full, "se esperaba QueueFull por backpressure TX");

    // 5. nav_reload invalida canal activo -> StaleGeneration y contadores en 0
    host.nav_reload(s1).expect("reload s1");
    assert_eq!(
        host.send_dynamic_ws(s1, ch1, WsMessage::text(b"late".to_vec())),
        Err(WsError::StaleGeneration)
    );
    assert_eq!(
        host.recv_dynamic_ws(s1, ch1, 64),
        Err(WsError::StaleGeneration)
    );
    let stats_after_reload = host.ws_stats().expect("stats reload");
    assert_eq!(stats_after_reload.active_channels, 0);
    assert_eq!(stats_after_reload.rx_queued_bytes, 0);
    assert_eq!(stats_after_reload.tx_queued_bytes, 0);

    // 6. local:tool.wasm no tiene red implícita -> -2 (PermissionDenied)
    let local_origin = VerifiedOrigin::local("tool.wasm").expect("local");
    host.host_navigate(s2, local_origin, AppRoute::parse("/").expect("r"))
        .expect("nav local");
    let local_wasm = compile_scripted_ws_guest("wss://good.example.org/live", 1, b"x", 64);
    let il = host
        .spawn_abi_app(s2, &local_wasm, 16, 16)
        .expect("spawn local");
    let rep = host.step_abi_app(s2, il, 16, 4, Vec::new()).expect("step");
    assert_eq!(rep.logs, vec!["-2"]);
    host.destroy_abi_app(s2, il).expect("destroy local");

    // 7. Kind inválido, OOB, out_cap=0 y destroy_abi_app cerrando canal abierto desde Wasm
    let raw_oob = wat::parse_str(
        r#"
    (module
      (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
      (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
      (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
      (memory (export "memory") 1)
      (data (i32.const 0) "wss://good.example.org/live")
      (global $next_req (mut i64) (i64.const 1))
      (func $ws_open (param $ptr i32) (param $len i32) (result i64)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 21))
        (i32.store (i32.const 8240) (local.get $ptr))
        (i32.store (i32.const 8244) (local.get $len))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i64.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i64.const -5)))
        )
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
        )
        (i64.load (i32.const 8272))
      )
      (func $ws_send (param $h i64) (param $k i32) (param $ptr i32) (param $len i32) (result i32)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 22))
        (i64.store (i32.const 8208) (local.get $h))
        (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $k)))
        (i32.store (i32.const 8240) (local.get $ptr))
        (i32.store (i32.const 8244) (local.get $len))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -5)))
        )
        (i32.load (i32.const 8264))
      )
      (func $ws_recv (param $h i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
        (local $req i64)
        (local.set $req (global.get $next_req))
        (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
        (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
        (i64.store (i32.const 8192) (local.get $req))
        (i32.store16 (i32.const 8200) (i32.const 23))
        (i64.store (i32.const 8208) (local.get $h))
        (i32.store (i32.const 8248) (local.get $out_ptr))
        (i32.store (i32.const 8252) (local.get $out_cap))
        (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -1)))
        )
        (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
          (then (return (i32.const -5)))
        )
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i32.load (i32.const 8264))))
        )
        (i32.wrap_i64 (i64.load (i32.const 8272)))
      )
      (func $log_i32 (param $v i32)
        (local $p i32) (local $n i32) (local $neg i32)
        (if (i32.lt_s (local.get $v) (i32.const 0))
          (then
            (local.set $neg (i32.const 1))
            (local.set $v (i32.sub (i32.const 0) (local.get $v)))
          )
        )
        (if (i32.eq (local.get $v) (i32.const 0))
          (then
            (i32.store8 (i32.const 900) (i32.const 48))
            (drop (call $log (i32.const 900) (i32.const 1)))
            (return)
          )
        )
        (local.set $p (i32.const 930))
        (block $done
          (loop $digits
            (br_if $done (i32.eq (local.get $v) (i32.const 0)))
            (local.set $p (i32.sub (local.get $p) (i32.const 1)))
            (i32.store8 (local.get $p) (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10))))
            (local.set $v (i32.div_u (local.get $v) (i32.const 10)))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
            (br $digits)
          )
        )
        (if (local.get $neg)
          (then
            (local.set $p (i32.sub (local.get $p) (i32.const 1)))
            (i32.store8 (local.get $p) (i32.const 45))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
          )
        )
        (drop (call $log (local.get $p) (local.get $n)))
      )
      (func (export "wasos_init") (param i32 i32))
      (func (export "wasos_frame") (param i32)
        (local $ch i64)
        (call $log_i32 (i32.wrap_i64 (call $ws_open (i32.const 65535) (i32.const 16))))
        (local.set $ch (call $ws_open (i32.const 0) (i32.const 27)))
        (call $log_i32 (call $ws_send (local.get $ch) (i32.const 99) (i32.const 0) (i32.const 1)))
        (call $log_i32 (call $ws_recv (local.get $ch) (i32.const 512) (i32.const 0)))
        (call $log_i32 (i32.wrap_i64 (call $ws_open (i32.const 0) (i32.const 27))))
      )
    )
    "#,
    )
    .expect("compile raw_oob");
    let iw = host.spawn_abi_app(s1, &raw_oob, 16, 16).expect("spawn iw");
    let rep = host
        .step_abi_app(s1, iw, 16, 5, Vec::new())
        .expect("step iw");
    assert_eq!(rep.logs, vec!["-10", "-1", "-5", "-4"]);
    assert_eq!(host.ws_stats().expect("stats open").active_channels, 1);
    host.destroy_abi_app(s1, iw).expect("destroy iw");
    assert_eq!(
        host.ws_stats()
            .expect("stats after destroy")
            .active_channels,
        0
    );

    host.shutdown();
    let stats_final = host.ws_stats().expect("stats final");
    assert_eq!(stats_final.active_channels, 0);
    assert_eq!(stats_final.rx_queued_bytes, 0);
    assert_eq!(stats_final.tx_queued_bytes, 0);
}
