#![cfg(all(
    feature = "abi",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache"
))]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_protocol::{
    AppRoute, FetchDnsResolver, FetchError, FetchLimits, FetchRequest, FetchResponseMeta,
    FetchTransport, VerifiedOrigin,
};

struct TestLoopbackHttp {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestLoopbackHttp {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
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
                        let headers = &text[..header_end];
                        let mut lines = headers.split("\r\n");
                        let req_line = lines.next().unwrap_or("");
                        let mut parts = req_line.split_whitespace();
                        let method = parts.next().unwrap_or("");
                        let path = parts.next().unwrap_or("/");
                        let content_len: usize = lines
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        let mut body = buf[header_end + 4..n].to_vec();
                        while body.len() < content_len {
                            let mut extra = [0u8; 1024];
                            match stream.read(&mut extra) {
                                Ok(0) | Err(_) => break,
                                Ok(m) => body.extend_from_slice(&extra[..m]),
                            }
                        }
                        let (status, ct, resp_body) = match (method, path) {
                            ("GET", "/api/hello") => (200, "text/plain", b"hola-wasos".to_vec()),
                            ("POST", "/api/echo") => {
                                let mut out = b"echo:".to_vec();
                                out.extend_from_slice(&body[..content_len.min(body.len())]);
                                (200, "text/plain", out)
                            }
                            _ => (404, "text/plain", b"not-found".to_vec()),
                        };
                        let resp = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            resp_body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(&resp_body);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for TestLoopbackHttp {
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

struct ControlledTransport {
    release_slow: Arc<AtomicBool>,
    responses: BTreeMap<String, Vec<u8>>,
    calls: Arc<Mutex<Vec<(SocketAddr, String)>>>,
}

impl FetchTransport for ControlledTransport {
    fn send_fetch(
        &self,
        resolved: SocketAddr,
        req: &FetchRequest,
        _limits: FetchLimits,
        cancelled: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        let key = format!("{}{}", req.url.host(), req.url.path_and_query());
        if let Ok(mut log) = self.calls.lock() {
            log.push((resolved, key.clone()));
        }
        if req.url.path_and_query().starts_with("/slow") {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !self.release_slow.load(Ordering::Acquire) {
                if cancelled.load(Ordering::Acquire) {
                    return Err(FetchError::Cancelled);
                }
                if Instant::now() >= deadline {
                    return Err(FetchError::Timeout);
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        if cancelled.load(Ordering::Acquire) {
            return Err(FetchError::Cancelled);
        }
        match self.responses.get(&key) {
            Some(body) => Ok((
                200,
                Some("application/octet-stream".to_owned()),
                body.clone(),
            )),
            None => Ok((404, Some("text/plain".to_owned()), b"missing".to_vec())),
        }
    }
}

/// Módulo Wasm que dispara secuencias parametrizadas por `cmd` (URLs en sección de datos).
fn fetch_driver_wasm(url_a: &str, url_b: &str, body: &str) -> Vec<u8> {
    let url_a_esc = url_a.replace('\\', "\\\\").replace('"', "\\\"");
    let url_b_esc = url_b.replace('\\', "\\\\").replace('"', "\\\"");
    let body_esc = body.replace('\\', "\\\\").replace('"', "\\\"");
    let src = format!(
        r#"(module
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (import "wasos_v1" "io_cancel" (func $fetch_cancel (param i64) (result i32)))
            (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
            (memory (export "memory") 2)
            (data (i32.const 0) "{url_a_esc}")
            (data (i32.const 512) "{url_b_esc}")
            (data (i32.const 1024) "{body_esc}")
            (global $id_a (mut i64) (i64.const 0))
            (global $id_b (mut i64) (i64.const 0))
            (global $id_c (mut i64) (i64.const 0))
            (global $next_req (mut i64) (i64.const 1))
            (func $fetch_start (param $method i32) (param $url_ptr i32) (param $url_len i32) (param $body_ptr i32) (param $body_len i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
                (local $req i64)
                (local.set $req (global.get $next_req))
                (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                (memory.fill (i32.const 16384) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 16384) (local.get $req))
                (i32.store16 (i32.const 16392) (i32.const 20))
                (i64.store (i32.const 16416) (i64.extend_i32_u (local.get $method)))
                (i64.store (i32.const 16424)
                    (i64.or
                        (i64.extend_i32_u (local.get $body_ptr))
                        (i64.shl (i64.extend_i32_u (local.get $body_len)) (i64.const 32))
                    )
                )
                (i32.store (i32.const 16432) (local.get $url_ptr))
                (i32.store (i32.const 16436) (local.get $url_len))
                (i32.store (i32.const 16440) (local.get $out_ptr))
                (i32.store (i32.const 16444) (local.get $out_cap))
                (if (i32.lt_s (call $io_submit (i32.const 16384) (i32.const 1)) (i32.const 0))
                    (then (return (i64.const -1)))
                )
                (if (i32.gt_s (call $io_poll (i32.const 16448) (i32.const 1)) (i32.const 0))
                    (then
                        (if (i32.ne (i32.load (i32.const 16456)) (i32.const 0))
                            (then (return (i64.extend_i32_s (i32.load (i32.const 16456)))))
                        )
                    )
                )
                (local.get $req)
            )
            (func $fetch_poll (param $target_req i64) (result i32)
                (local $tries i32)
                (loop $lp
                    (if (i32.le_s (call $io_poll (i32.const 16448) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const 0)))
                    )
                    (if (i64.eq (i64.load (i32.const 16448)) (local.get $target_req))
                        (then
                            (if (i32.ne (i32.load (i32.const 16456)) (i32.const 0))
                                (then (return (i32.load (i32.const 16456))))
                            )
                            (return (i32.wrap_i64 (i64.load (i32.const 16464))))
                        )
                    )
                    (local.set $tries (i32.add (local.get $tries) (i32.const 1)))
                    (br_if $lp (i32.lt_u (local.get $tries) (i32.const 32)))
                )
                (i32.const 0)
            )
            (func $emit_i64 (param $v i64)
                (local $i i32)
                (local $nibble i32)
                (local $ch i32)
                (local.set $i (i32.const 0))
                (loop $l
                    (local.set $nibble (i32.wrap_i64 (i64.and (i64.shr_u (local.get $v) (i64.extend_i32_u (i32.mul (i32.sub (i32.const 15) (local.get $i)) (i32.const 4)))) (i64.const 15))))
                    (local.set $ch (if (result i32) (i32.lt_u (local.get $nibble) (i32.const 10)) (then (i32.add (i32.const 48) (local.get $nibble))) (else (i32.add (i32.const 87) (local.get $nibble)))))
                    (i32.store8 (i32.add (i32.const 4096) (local.get $i)) (local.get $ch))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $l (i32.lt_u (local.get $i) (i32.const 16)))
                )
                (drop (call $log (i32.const 4096) (i32.const 16)))
            )
            (func (export "wasos_init") (param i32 i32))
            ;; cmd 1: start GET url_a -> id_a, emit id_a
            ;; cmd 2: start POST url_b -> id_b, emit id_b
            ;; cmd 3: poll id_a (buf 2048, cap 2048), emit ret (and log body if > 0)
            ;; cmd 4: poll id_b (buf 2048, cap 2048), emit ret (and log body if > 0)
            ;; cmd 5: cancel id_a, emit ret
            ;; cmd 6: start GET url_a invalid method (99) -> emit ret
            ;; cmd 7: start GET OOB url_ptr (-1) -> emit ret
            ;; cmd 8: start GET url_b with tiny cap (8) -> id_c, emit id_c
            ;; cmd 9: poll literal 1 -> emit ret
            ;; cmd 10: cancel literal 1 -> emit ret
            ;; cmd 11: poll id_c -> emit ret
            (func (export "wasos_frame") (param $cmd i32)
                (local $r i32)
                (if (i32.eq (local.get $cmd) (i32.const 1)) (then
                    (global.set $id_a (call $fetch_start (i32.const 1) (i32.const 0) (i32.const {la}) (i32.const 0) (i32.const 0) (i32.const 2048) (i32.const 2048)))
                    (call $emit_i64 (global.get $id_a))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 2)) (then
                    (global.set $id_b (call $fetch_start (i32.const 3) (i32.const 512) (i32.const {lb}) (i32.const 1024) (i32.const {lbody}) (i32.const 2048) (i32.const 2048)))
                    (call $emit_i64 (global.get $id_b))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 3)) (then
                    (local.set $r (call $fetch_poll (global.get $id_a)))
                    (call $emit_i64 (i64.extend_i32_s (local.get $r)))
                    (if (i32.gt_s (local.get $r) (i32.const 0)) (then
                        (drop (call $log (i32.const 2048) (local.get $r)))
                    ))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 4)) (then
                    (local.set $r (call $fetch_poll (global.get $id_b)))
                    (call $emit_i64 (i64.extend_i32_s (local.get $r)))
                    (if (i32.gt_s (local.get $r) (i32.const 0)) (then
                        (drop (call $log (i32.const 2048) (local.get $r)))
                    ))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 5)) (then
                    (local.set $r (call $fetch_cancel (global.get $id_a)))
                    (drop (call $io_poll (i32.const 8192) (i32.const 1)))
                    (call $emit_i64 (i64.extend_i32_s (local.get $r)))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 6)) (then
                    (call $emit_i64 (call $fetch_start (i32.const 99) (i32.const 0) (i32.const {la}) (i32.const 0) (i32.const 0) (i32.const 2048) (i32.const 2048)))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 7)) (then
                    (call $emit_i64 (call $fetch_start (i32.const 1) (i32.const -1) (i32.const 10) (i32.const 0) (i32.const 0) (i32.const 2048) (i32.const 2048)))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 8)) (then
                    (global.set $id_c (call $fetch_start (i32.const 1) (i32.const 512) (i32.const {lb}) (i32.const 0) (i32.const 0) (i32.const 2048) (i32.const 8)))
                    (call $emit_i64 (global.get $id_c))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 9)) (then
                    (call $emit_i64 (i64.extend_i32_s (call $fetch_poll (i64.const 1))))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 10)) (then
                    (call $emit_i64 (i64.extend_i32_s (call $fetch_cancel (i64.const 1))))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 11)) (then
                    (call $emit_i64 (i64.extend_i32_s (call $fetch_poll (global.get $id_c))))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 12)) (then
                    (call $emit_i64 (call $fetch_start (i32.const 3) (i32.const 512) (i32.const {lb}) (i32.const 1024) (i32.const 2097153) (i32.const 2048) (i32.const 2048)))
                    (return)
                ))
                (if (i32.eq (local.get $cmd) (i32.const 13)) (then
                    (call $emit_i64 (call $fetch_start (i32.const 3) (i32.const 512) (i32.const {lb}) (i32.const -1) (i32.const 16) (i32.const 2048) (i32.const 2048)))
                    (return)
                ))
            )
        )"#,
        la = url_a.len(),
        lb = url_b.len(),
        lbody = body.len(),
    );
    wat::parse_str(&src).expect("compile driver wat")
}

fn parse_i64_hex(s: &str) -> i64 {
    u64::from_str_radix(s, 16).expect("hex i64") as i64
}

fn poll_until_ready(
    host: &wasos_app::Host,
    session: wasos_protocol::SessionId,
    instance: wasos_protocol::AbiInstanceId,
    cmd: u32,
) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let rep = host
            .step_abi_app(session, instance, cmd, 1, Vec::new())
            .expect("step_abi_app");
        let code = parse_i64_hex(&rep.logs[0]);
        if code != 0 {
            return rep.logs;
        }
        assert!(
            Instant::now() < deadline,
            "fetch timed out waiting for result"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn wasm_fetch_same_origin_and_granted() {
    let server = TestLoopbackHttp::start();
    let host = wasos_app::boot().expect("boot host");
    let session = host.open_session().expect("open session");
    let sid = session.id();
    let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(server.addr.port())).unwrap();
    host.host_navigate(sid, origin, AppRoute::parse("/app.wasm").unwrap())
        .unwrap();

    // 1. Real loopback HTTP GET /api/hello and POST /api/echo via Wasm imports.
    let wasm = fetch_driver_wasm("/api/hello", "/api/echo", "ping");
    let inst = host.spawn_abi_app(sid, &wasm, 64, 64).unwrap();

    let rep1 = host.step_abi_app(sid, inst, 1, 1, Vec::new()).unwrap();
    let id1 = parse_i64_hex(&rep1.logs[0]);
    assert!(id1 > 0, "expected positive fetch id, got {id1}");

    let logs1 = poll_until_ready(&host, sid, inst, 3);
    let len1 = parse_i64_hex(&logs1[0]);
    assert_eq!(len1, "hola-wasos".len() as i64);
    assert_eq!(logs1[1], "hola-wasos");

    let rep2 = host.step_abi_app(sid, inst, 2, 2, Vec::new()).unwrap();
    let id2 = parse_i64_hex(&rep2.logs[0]);
    assert!(id2 > id1);

    let logs2 = poll_until_ready(&host, sid, inst, 4);
    // `wasos_v1` `IoOp::Fetch` transmits the request body packed in `arg1`.
    assert_eq!(logs2[1], "echo:ping");
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);
    assert_eq!(host.fetch_stats().unwrap().total_completed, 2);

    // 2. Explicit cross-origin HTTPS grant + pinned public IP + clean cancel on slow fetch.
    let mut dns_map = BTreeMap::new();
    dns_map.insert(
        "api.example".to_owned(),
        vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
    );
    host.set_net_fetch_dns_resolver(Arc::new(MockDns { entries: dns_map }))
        .unwrap();

    let release_slow = Arc::new(AtomicBool::new(false));
    let mut responses = BTreeMap::new();
    responses.insert("api.example/data".to_owned(), b"granted-https".to_vec());
    let calls = Arc::new(Mutex::new(Vec::new()));
    host.set_net_fetch_transport(Arc::new(ControlledTransport {
        release_slow: Arc::clone(&release_slow),
        responses,
        calls: Arc::clone(&calls),
    }))
    .unwrap();

    host.allow_net_destination(sid, "api.example", 443).unwrap();
    let cross_wasm = fetch_driver_wasm("https://api.example/slow", "https://api.example/data", "x");
    let cross_inst = host.spawn_abi_app(sid, &cross_wasm, 64, 64).unwrap();

    let start_slow = host
        .step_abi_app(sid, cross_inst, 1, 3, Vec::new())
        .unwrap();
    let slow_id = parse_i64_hex(&start_slow.logs[0]);
    assert!(slow_id > 0);
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);

    let cancel_rep = host
        .step_abi_app(sid, cross_inst, 5, 4, Vec::new())
        .unwrap();
    assert_eq!(parse_i64_hex(&cancel_rep.logs[0]), 0);
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);

    let start_granted = host
        .step_abi_app(sid, cross_inst, 2, 5, Vec::new())
        .unwrap();
    assert!(parse_i64_hex(&start_granted.logs[0]) > 0);
    let logs_g = poll_until_ready(&host, sid, cross_inst, 4);
    assert_eq!(logs_g[1], "granted-https");

    let recorded = calls.lock().unwrap();
    assert!(recorded.iter().any(|(addr, key)| {
        addr.ip() == IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))
            && addr.port() == 443
            && key == "api.example/data"
    }));
    drop(recorded);

    // 3. Direct host-level FetchResponseMeta sanity.
    let meta = FetchResponseMeta::new(
        200,
        Some("text/plain".to_owned()),
        5,
        &FetchLimits::default(),
    )
    .unwrap();
    assert_eq!(meta.status(), 200);

    host.shutdown();
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);
}

#[test]
fn wasm_fetch_quota_ssrf_and_stale_gen_attack() {
    let host = wasos_app::boot().expect("boot host");
    host.set_net_fetch_limits(FetchLimits::new(1024, 8, 64, 256, 1024, 4096, 1, 4, 2000).unwrap())
        .unwrap();

    let mut dns_map = BTreeMap::new();
    dns_map.insert(
        "api.example".to_owned(),
        vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
    );
    dns_map.insert(
        "rebind.example".to_owned(),
        vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))],
    );
    dns_map.insert(
        "mixed.example".to_owned(),
        vec![
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        ],
    );
    host.set_net_fetch_dns_resolver(Arc::new(MockDns { entries: dns_map }))
        .unwrap();

    let release_slow = Arc::new(AtomicBool::new(false));
    let mut responses = BTreeMap::new();
    responses.insert("api.example/ok".to_owned(), b"isolated-ok".to_vec());
    host.set_net_fetch_transport(Arc::new(ControlledTransport {
        release_slow: Arc::clone(&release_slow),
        responses,
        calls: Arc::new(Mutex::new(Vec::new())),
    }))
    .unwrap();

    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let s1_id = s1.id();
    let s2_id = s2.id();
    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    host.host_navigate(s1_id, origin.clone(), AppRoute::parse("/app.wasm").unwrap())
        .unwrap();
    host.host_navigate(s2_id, origin.clone(), AppRoute::parse("/app.wasm").unwrap())
        .unwrap();

    // Cross-origin ungranted + downgrade loopback HTTP (even if granted).
    host.allow_net_destination(s1_id, "127.0.0.1", 8080)
        .unwrap();
    let ungranted_wasm = fetch_driver_wasm(
        "https://evil.example/steal",
        "http://127.0.0.1:8080/secret",
        "x",
    );
    let inst_u = host.spawn_abi_app(s1_id, &ungranted_wasm, 64, 64).unwrap();
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_u, 1, 1, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_u, 2, 2, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );
    // Invalid method & OOB pointer.
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_u, 6, 3, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -1
    );
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_u, 7, 4, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -10
    );

    // SSRF literal IPs even with explicit grant.
    for bad in [
        "https://127.0.0.1/admin",
        "https://169.254.169.254/latest/meta-data",
        "https://[::ffff:127.0.0.1]/admin",
    ] {
        let parsed = wasos_protocol::NetUrl::parse_https(bad).unwrap();
        host.allow_net_destination(s1_id, parsed.host(), parsed.port())
            .unwrap();
        let w = fetch_driver_wasm(bad, bad, "");
        let inst = host.spawn_abi_app(s1_id, &w, 64, 64).unwrap();
        let code = parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst, 1, 5, Vec::new())
                .unwrap()
                .logs[0],
        );
        assert_eq!(code, -2, "SSRF must be blocked for {bad}");
        host.destroy_abi_app(s1_id, inst).unwrap();
    }

    // DNS rebinding & mixed private IP resolution.
    host.allow_net_destination(s1_id, "rebind.example", 443)
        .unwrap();
    host.allow_net_destination(s1_id, "mixed.example", 443)
        .unwrap();
    let rebind_wasm = fetch_driver_wasm("https://rebind.example/a", "https://mixed.example/b", "x");
    let inst_r = host.spawn_abi_app(s1_id, &rebind_wasm, 64, 64).unwrap();
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_r, 1, 6, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_r, 2, 7, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );

    // Quota exhaustion + tiny out_cap + stale generation invalidation.
    host.allow_net_destination(s1_id, "api.example", 443)
        .unwrap();
    let slow_wasm = fetch_driver_wasm(
        "https://api.example/slow",
        "https://api.example/ok",
        "payload",
    );
    let inst_s1 = host.spawn_abi_app(s1_id, &slow_wasm, 64, 64).unwrap();
    let slow_id = parse_i64_hex(
        &host
            .step_abi_app(s1_id, inst_s1, 1, 8, Vec::new())
            .unwrap()
            .logs[0],
    );
    assert!(slow_id > 0);
    // Second concurrent fetch hits max_inflight_per_session = 1.
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_s1, 2, 9, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -4
    );

    // Cross-session isolation: s2 tries to poll/cancel s1's fetch id.
    host.allow_net_destination(s2_id, "api.example", 443)
        .unwrap();
    let inst_s2 = host.spawn_abi_app(s2_id, &slow_wasm, 64, 64).unwrap();
    // Adversarial body packing in `arg1`: > FETCH_MAX_BODY_BYTES -> QuotaExceeded (-4), OOB ptr -> MemoryFault (-10).
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s2_id, inst_s2, 12, 10, Vec::new())
                .unwrap()
                .logs[0]
        ),
        wasos_abi::AbiStatus::QuotaExceeded.as_i32() as i64
    );
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s2_id, inst_s2, 13, 10, Vec::new())
                .unwrap()
                .logs[0]
        ),
        wasos_abi::AbiStatus::MemoryFault.as_i32() as i64
    );
    // Cmd 9 polls id=1 on s2 (per-instance v1_io); returns 0 (no leak of s1) and cmd 10 cancel -> NotFound (-3).
    let steal_poll = parse_i64_hex(
        &host
            .step_abi_app(s2_id, inst_s2, 9, 11, Vec::new())
            .unwrap()
            .logs[0],
    );
    let steal_cancel = parse_i64_hex(
        &host
            .step_abi_app(s2_id, inst_s2, 10, 12, Vec::new())
            .unwrap()
            .logs[0],
    );
    assert_eq!(steal_poll, 0);
    assert_eq!(steal_cancel, -3);
    // Tiny out_cap (8 < "isolated-ok".len()) -> QuotaExceeded (-4).
    assert!(
        parse_i64_hex(
            &host
                .step_abi_app(s2_id, inst_s2, 8, 10, Vec::new())
                .unwrap()
                .logs[0]
        ) > 0
    );
    let tiny_logs = poll_until_ready(&host, s2_id, inst_s2, 11);
    assert_eq!(parse_i64_hex(&tiny_logs[0]), -4);
    // s2's own fetch still succeeds.
    assert!(
        parse_i64_hex(
            &host
                .step_abi_app(s2_id, inst_s2, 2, 13, Vec::new())
                .unwrap()
                .logs[0]
        ) > 0
    );
    let s2_logs = poll_until_ready(&host, s2_id, inst_s2, 4);
    assert_eq!(s2_logs[1], "isolated-ok");

    // Host reload advances NavGeneration -> cancels s1's pending fetch and returns StaleGeneration (-13).
    host.nav_reload(s1_id).unwrap();
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(s1_id, inst_s1, 3, 14, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -13
    );

    // Local origin has no implicit network access.
    let s_local = host.open_session().unwrap();
    let local_id = s_local.id();
    host.host_navigate(
        local_id,
        VerifiedOrigin::local("tool.wasm").unwrap(),
        AppRoute::parse("/local.wasm").unwrap(),
    )
    .unwrap();
    let local_wasm = fetch_driver_wasm("/api/local", "https://api.example/ok", "x");
    let inst_l = host.spawn_abi_app(local_id, &local_wasm, 64, 64).unwrap();
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(local_id, inst_l, 1, 15, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );
    assert_eq!(
        parse_i64_hex(
            &host
                .step_abi_app(local_id, inst_l, 2, 16, Vec::new())
                .unwrap()
                .logs[0]
        ),
        -2
    );

    // Destroying instance with inflight fetch cancels it cleanly.
    let slow_id2 = parse_i64_hex(
        &host
            .step_abi_app(s1_id, inst_s1, 1, 17, Vec::new())
            .unwrap()
            .logs[0],
    );
    assert!(slow_id2 > 0);
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
    host.destroy_abi_app(s1_id, inst_s1).unwrap();
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);

    release_slow.store(true, Ordering::Release);
    host.shutdown();
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.fetch_stats().unwrap().reserved_bytes, 0);
}
