#![cfg(all(
    feature = "abi",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache",
    target_os = "linux"
))]

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use wasos_app::Host;
use wasos_protocol::{
    AbiError, AbiInstanceId, AppRoute, FetchDnsResolver, FetchError, FetchLimits, FetchRequest,
    FetchTransport, SessionId, VerifiedOrigin, WsConnection, WsError, WsLimits, WsTransport, WsUrl,
};

const WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
enum Kind {
    Fetch,
    Ws,
}

fn loopback() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn accept(listener: &TcpListener) -> TcpStream {
    let end = Instant::now() + WAIT;
    loop {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_millis(500)))
                    .unwrap();
                return socket;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                assert!(Instant::now() < end, "no actual TCP connection");
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("accept: {e}"),
        }
    }
}

fn assert_closed(mut socket: TcpStream) {
    let mut byte = [0];
    match socket.read(&mut byte) {
        Ok(0) => (),
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            ()
        }
        result => panic!("expected actual TCP close within 500 ms, got {result:?}"),
    }
}

fn read_headers(socket: &mut TcpStream) -> String {
    let mut bytes = vec![];
    let mut one = [0u8];
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 4096);
        socket.read_exact(&mut one).unwrap();
        bytes.push(one[0]);
    }
    String::from_utf8(bytes).unwrap()
}

fn tab(host: &Host, addr: SocketAddr) -> SessionId {
    let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(addr.port())).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    host.host_navigate(session, origin, AppRoute::parse("/app.wasm").unwrap())
        .unwrap();
    session
}

impl Kind {
    fn url(self, addr: SocketAddr) -> String {
        match self {
            Self::Fetch => format!("http://{addr}/hold"),
            Self::Ws => format!("ws://{addr}/hold"),
        }
    }

    fn set_limits(self, host: &Host) {
        match self {
            Self::Fetch => {
                let mut limits = FetchLimits::default();
                limits.max_inflight_per_session = 1;
                limits.max_inflight_total = 2;
                host.set_net_fetch_limits(limits).unwrap();
            }
            Self::Ws => {
                let mut limits = WsLimits::default();
                limits.max_channels_per_session = 1;
                limits.max_channels_total = 2;
                host.set_net_ws_limits(limits).unwrap();
            }
        }
    }

    fn logical_count(self, host: &Host) -> usize {
        match self {
            Self::Fetch => host.fetch_stats().unwrap().inflight_requests,
            Self::Ws => host.ws_stats().unwrap().active_channels,
        }
    }
}

// A cancellable logical request may still own a socket (e.g. while a transport
// is blocked, or DNS is still unwinding). Hold real TCP connections deliberately
// without cooperation so the reservation lifetime cannot depend on fast I/O.
#[derive(Default)]
struct HeldTcp {
    release: AtomicBool,
}

impl HeldTcp {
    fn hold(&self, addr: SocketAddr) {
        let socket = TcpStream::connect_timeout(&addr, WAIT).unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        while !self.release.load(Ordering::Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(socket);
    }
}

impl FetchTransport for HeldTcp {
    fn send_fetch(
        &self,
        addr: SocketAddr,
        _: &FetchRequest,
        _: FetchLimits,
        _: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        self.hold(addr);
        Err(FetchError::Cancelled)
    }
}

impl WsTransport for HeldTcp {
    fn connect(
        &self,
        addr: SocketAddr,
        _: &WsUrl,
        _: WsLimits,
        _: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        self.hold(addr);
        Err(WsError::Cancelled)
    }
}

fn quota_retained(kind: Kind) {
    let listener = loopback();
    let addr = listener.local_addr().unwrap();
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    let transport = Arc::new(HeldTcp::default());
    host.set_net_fetch_transport(transport.clone()).unwrap();
    host.set_net_ws_transport(transport.clone()).unwrap();
    kind.set_limits(&host);
    let a = tab(&host, addr);
    let b = tab(&host, addr);
    let c = tab(&host, addr);
    let app_a = spawn_guest(&host, a, kind, addr);
    let app_b = spawn_guest(&host, b, kind, addr);
    let app_c = spawn_guest(&host, c, kind, addr);

    assert_eq!(step(&host, a, app_a, 1), "accepted");
    let peer_a = accept(&listener);
    assert_eq!(step(&host, a, app_a, 2), "accepted");
    assert_eq!(kind.logical_count(&host), 0);
    // Session quota must not be returned until its physical transport is done.
    assert_eq!(step(&host, a, app_a, 1), "denied");
    assert_eq!(step(&host, b, app_b, 1), "accepted");
    let peer_b = accept(&listener);
    assert_eq!(step(&host, b, app_b, 2), "accepted");
    assert_eq!(kind.logical_count(&host), 0);
    // Global quota must survive both logical cancellations, across sessions.
    assert_eq!(step(&host, c, app_c, 1), "denied");
    assert!(matches!(listener.accept(), Err(e) if e.kind() == ErrorKind::WouldBlock));

    transport.release.store(true, Ordering::Release);
    assert_closed(peer_a);
    assert_closed(peer_b);
    let end = Instant::now() + WAIT;
    while step(&host, a, app_a, 1) != "accepted" {
        assert!(Instant::now() < end, "quota was never recovered");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_closed(accept(&listener));
    assert_eq!(step(&host, a, app_a, 2), "accepted");
    host.shutdown();
}

#[test]
fn fetch_physical_quota_retained_until_transport_exits() {
    quota_retained(Kind::Fetch);
}

#[test]
fn ws_physical_quota_retained_until_transport_exits() {
    quota_retained(Kind::Ws);
}

fn guest_wasm(kind: Kind, url: &str) -> Vec<u8> {
    let (op, close) = match kind {
        Kind::Fetch => (20, "io_cancel"),
        Kind::Ws => (21, "handle_close"),
    };
    let handle = if matches!(kind, Kind::Ws) {
        "(global.set $handle (i64.load (i32.const 8336)))"
    } else {
        "(global.set $handle (global.get $next))"
    };
    wat::parse_str(format!(
        r#"(module
        (import "wasos_v1" "io_submit" (func $submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $poll (param i32 i32) (result i32)))
        (import "wasos_v1" "{close}" (func $cancel (param i64) (result i32)))
        (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{url}")
        (data (i32.const 512) "accepted")
        (data (i32.const 528) "denied")
        (global $next (mut i64) (i64.const 0))
        (global $handle (mut i64) (i64.const 0))
        (func (export "wasos_init") (param i32 i32))
        (func $report (param $success i32)
            (if (local.get $success)
                (then (drop (call $log (i32.const 512) (i32.const 8))))
                (else (drop (call $log (i32.const 528) (i32.const 6))))))
        (func (export "wasos_frame") (param $step i32)
            (if (i32.eq (local.get $step) (i32.const 1))
              (then
                (global.set $next (i64.add (global.get $next) (i64.const 1)))
                (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 8192) (global.get $next))
                (i32.store16 (i32.const 8200) (i32.const {op}))
                (i64.store (i32.const 8224) (i64.const 1))
                (i32.store (i32.const 8240) (i32.const 0))
                (i32.store (i32.const 8244) (i32.const {url_len}))
                (i32.store (i32.const 8248) (i32.const 2048))
                (i32.store (i32.const 8252) (i32.const 256))
                (if (i32.lt_s (call $submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                    (then (call $report (i32.const 0)) (return)))
                (if (i32.gt_s (call $poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                    (then
                      (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                          (then (call $report (i32.const 0)) (return)))))
                {handle}
                (call $report (i32.const 1)))
              (else
                (call $report (i32.eqz (call $cancel (global.get $handle))))
                (drop (call $poll (i32.const 8320) (i32.const 1)))))))"#,
        url_len = url.len(),
    ))
    .unwrap()
}

fn spawn_guest(host: &Host, session: SessionId, kind: Kind, addr: SocketAddr) -> AbiInstanceId {
    spawn_guest_url(host, session, kind, &kind.url(addr))
}

fn spawn_guest_url(host: &Host, session: SessionId, kind: Kind, url: &str) -> AbiInstanceId {
    let app = host
        .spawn_abi_app(session, &guest_wasm(kind, url), 4, 4)
        .unwrap();
    assert!(
        host.abi_child_pid(session, app).unwrap().is_some(),
        "not the isolated ABI"
    );
    app
}

fn step(host: &Host, session: SessionId, app: AbiInstanceId, n: u32) -> String {
    host.step_abi_app(session, app, n, 1, vec![]).unwrap().logs[0].clone()
}

fn ws_handshake(peer: &mut TcpStream, headers: &str) {
    let client_key = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim())
        })
        .unwrap();
    let accept = wasos_https::ws::compute_accept_key(client_key);
    peer.write_all(
        format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(35));
}

fn guest_revocation(kind: Kind, complete_handshake: bool) {
    let listener = loopback();
    let addr = listener.local_addr().unwrap();
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    kind.set_limits(&host);
    let session = tab(&host, addr);
    let app = spawn_guest(&host, session, kind, addr);
    let step = |n| step(&host, session, app, n);
    for _ in 0..5 {
        // A recently cancelled operation may still be unwinding; wait for its
        // physical permit, rather than assuming logical cancellation releases it.
        let end = Instant::now() + WAIT;
        while step(1) != "accepted" {
            assert!(Instant::now() < end, "failed to recover socket permit");
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut peer = accept(&listener);
        let headers = read_headers(&mut peer);
        assert!(headers.starts_with("GET /hold HTTP/1.1"));
        if matches!(kind, Kind::Ws) && complete_handshake {
            ws_handshake(&mut peer, &headers);
        }
        assert_eq!(kind.logical_count(&host), 1);
        assert_eq!(step(2), "accepted");
        assert_eq!(kind.logical_count(&host), 0);
        // Old code merely flipped an AtomicBool; a peer waiting for a response
        // or an Upgrade remained open until the normal I/O timeout.
        assert_closed(peer);
    }

    let end = Instant::now() + WAIT;
    while step(1) != "accepted" {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut peer = accept(&listener);
    let headers = read_headers(&mut peer);
    if matches!(kind, Kind::Ws) && complete_handshake {
        ws_handshake(&mut peer, &headers);
    }
    assert!(host.set_session_airgap(session, true));
    assert_closed(peer);
    assert_eq!(kind.logical_count(&host), 0);
    assert_eq!(step(1), "denied");
    assert!(matches!(listener.accept(), Err(e) if e.kind() == ErrorKind::WouldBlock));
    host.shutdown();
}

#[test]
fn fetch_guest_cancel_and_airgap_close_real_socket() {
    guest_revocation(Kind::Fetch, false);
}

#[test]
fn ws_guest_close_and_airgap_during_upgrade() {
    guest_revocation(Kind::Ws, false);
}

#[test]
fn ws_guest_close_after_upgrade() {
    guest_revocation(Kind::Ws, true);
}

// A public resolver can be stuck in getaddrinfo independently of the TCP
// transport. Cancelled DNS must share the same bounded reservation lifetime.
#[derive(Default)]
struct HeldDns {
    entered: AtomicUsize,
    release: AtomicBool,
}

impl FetchDnsResolver for HeldDns {
    fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, FetchError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(3);
        while !self.release.load(Ordering::Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        // Controlled synthetic address; no external traffic is generated.
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}

#[derive(Default)]
struct CountTransport {
    entered: AtomicUsize,
    release: AtomicBool,
}

impl CountTransport {
    fn hold(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let end = Instant::now() + WAIT;
        while !self.release.load(Ordering::Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl FetchTransport for CountTransport {
    fn send_fetch(
        &self,
        _: SocketAddr,
        _: &FetchRequest,
        _: FetchLimits,
        _: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        self.hold();
        Err(FetchError::TransportFailed)
    }
}

impl WsTransport for CountTransport {
    fn connect(
        &self,
        _: SocketAddr,
        _: &WsUrl,
        _: WsLimits,
        _: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        self.hold();
        Err(WsError::TransportFailed)
    }
}

fn public_tab(host: &Host) -> SessionId {
    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    host.host_navigate(session, origin, AppRoute::parse("/app.wasm").unwrap())
        .unwrap();
    host.enable_public_network(session).unwrap();
    session
}

fn dns_quota_retained(kind: Kind) {
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    kind.set_limits(&host);
    let dns = Arc::new(HeldDns::default());
    let transport = Arc::new(CountTransport::default());
    host.set_net_fetch_dns_resolver(dns.clone()).unwrap();
    host.set_net_ws_dns_resolver(dns.clone()).unwrap();
    host.set_net_fetch_transport(transport.clone()).unwrap();
    host.set_net_ws_transport(transport.clone()).unwrap();
    let baseline_refs = Arc::strong_count(&dns);
    let url = match kind {
        Kind::Fetch => "https://pending.example/hold",
        Kind::Ws => "wss://pending.example/hold",
    };
    let a = public_tab(&host);
    let b = public_tab(&host);
    let c = public_tab(&host);
    let aa = spawn_guest_url(&host, a, kind, url);
    let bb = spawn_guest_url(&host, b, kind, url);
    let cc = spawn_guest_url(&host, c, kind, url);
    let wait_entered = |n| {
        let end = Instant::now() + WAIT;
        while dns.entered.load(Ordering::SeqCst) != n {
            assert!(
                Instant::now() < end,
                "expected {n} DNS calls, saw {}",
                dns.entered.load(Ordering::SeqCst)
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    assert_eq!(step(&host, a, aa, 1), "accepted");
    wait_entered(1);
    assert_eq!(step(&host, a, aa, 2), "accepted");
    assert_eq!(step(&host, a, aa, 1), "denied");
    assert_eq!(step(&host, b, bb, 1), "accepted");
    wait_entered(2);
    assert!(host.set_session_airgap(b, true));
    assert_eq!(step(&host, b, bb, 1), "denied");
    assert_eq!(step(&host, c, cc, 1), "denied");
    assert_eq!(kind.logical_count(&host), 0);
    assert_eq!(dns.entered.load(Ordering::SeqCst), 2);

    dns.release.store(true, Ordering::Release);
    let end = Instant::now() + WAIT;
    while Arc::strong_count(&dns) > baseline_refs {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(transport.entered.load(Ordering::SeqCst), 0);
    while step(&host, c, cc, 1) != "accepted" {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    wait_entered(3);
    while transport.entered.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(transport.entered.load(Ordering::SeqCst), 1);
    transport.release.store(true, Ordering::Release);
    host.shutdown();
}

#[test]
fn fetch_physical_quota_retained_during_cancelled_dns() {
    dns_quota_retained(Kind::Fetch);
}

#[test]
fn ws_physical_quota_retained_during_cancelled_dns() {
    dns_quota_retained(Kind::Ws);
}

#[derive(Clone, Copy)]
enum Teardown {
    Navigate,
    Session,
    Crash,
    Remove,
}

fn guest_teardown(kind: Kind, teardown: Teardown) {
    let listener = loopback();
    let addr = listener.local_addr().unwrap();
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    kind.set_limits(&host);
    let session = tab(&host, addr);
    let app = spawn_guest(&host, session, kind, addr);
    assert_eq!(step(&host, session, app, 1), "accepted");
    let mut peer = accept(&listener);
    read_headers(&mut peer);
    match teardown {
        Teardown::Navigate => {
            let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(addr.port())).unwrap();
            host.host_navigate(session, origin, AppRoute::parse("/next.wasm").unwrap())
                .unwrap();
        }
        Teardown::Session => {
            assert!(
                host.close_tab(host.active_tab_id().unwrap().unwrap())
                    .unwrap()
            );
        }
        Teardown::Crash => {
            let pid = host.abi_child_pid(session, app).unwrap().unwrap();
            assert!(
                std::process::Command::new("kill")
                    .args(["-KILL", &pid.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                host.step_abi_app(session, app, 1, 1, vec![]),
                Err(AbiError::ExecutionFailed)
            );
        }
        Teardown::Remove => {
            assert!(host.remove_net());
            assert!(!host.provider_ids().contains(&10));
            assert_eq!(step(&host, session, app, 1), "denied");
        }
    }
    assert_closed(peer);
    if matches!(teardown, Teardown::Remove) {
        host.install_net().unwrap();
        assert!(host.provider_ids().contains(&10));
    }
    assert_eq!(kind.logical_count(&host), 0);
    host.shutdown();
}

#[test]
fn dynamic_guest_network_teardown_on_navigation() {
    guest_teardown(Kind::Fetch, Teardown::Navigate);
    guest_teardown(Kind::Ws, Teardown::Navigate);
}

#[test]
fn dynamic_guest_network_teardown_on_tab_close() {
    guest_teardown(Kind::Fetch, Teardown::Session);
    guest_teardown(Kind::Ws, Teardown::Session);
}

#[test]
fn dynamic_guest_network_teardown_on_child_crash() {
    guest_teardown(Kind::Fetch, Teardown::Crash);
    guest_teardown(Kind::Ws, Teardown::Crash);
}

#[test]
fn dynamic_guest_network_teardown_on_provider_withdrawal() {
    guest_teardown(Kind::Fetch, Teardown::Remove);
    guest_teardown(Kind::Ws, Teardown::Remove);
}
