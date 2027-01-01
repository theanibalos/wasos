use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wasos_app::Host;
use wasos_protocol::*;
struct Probe;
impl FetchDnsResolver for Probe {
    fn resolve(&self, name: &str) -> Result<Vec<IpAddr>, FetchError> {
        let mut ips = vec!["93.184.216.34".parse().unwrap()];
        if name == "mixed.example" {
            ips.push("192.168.1.1".parse().unwrap());
        }
        Ok(ips)
    }
}
impl FetchTransport for Probe {
    fn send_fetch(
        &self,
        addr: SocketAddr,
        r: &FetchRequest,
        _: FetchLimits,
        c: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        assert_eq!(addr, "93.184.216.34:443".parse().unwrap());
        assert!(r.headers.is_empty());
        if r.url.host().starts_with("slow") {
            let end = Instant::now() + Duration::from_secs(3);
            while !c.load(Ordering::Acquire) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
            return Err(FetchError::Cancelled);
        }
        Ok((200, None, r.url.host().as_bytes().to_vec()))
    }
}
pub(super) fn setup() -> Host {
    let h = wasos_app::boot().unwrap();
    h.set_net_fetch_dns_resolver(Arc::new(Probe)).unwrap();
    h.set_net_fetch_transport(Arc::new(Probe)).unwrap();
    h
}
fn tab(h: &Host, name: &str) -> SessionId {
    let o = VerifiedOrigin::https(name, None).unwrap();
    let s = h.tab_session(h.open_tab(o.clone()).unwrap()).unwrap();
    h.host_navigate(s, o, AppRoute::parse("/").unwrap())
        .unwrap();
    s
}
pub(super) fn req(name: &str) -> FetchRequest {
    FetchRequest::new(
        NetUrl::parse_https(&format!("https://{name}/data")).unwrap(),
        FetchMethod::Get,
        vec![],
        vec![],
    )
}
pub(super) fn read(h: &Host, s: SessionId, id: FetchRequestId, name: &str) {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        match h.poll_dynamic_fetch(s, id, 1024).unwrap() {
            FetchPoll::Pending => {
                assert!(Instant::now() < end);
                std::thread::yield_now()
            }
            FetchPoll::Ready { status, body, .. } => {
                assert_eq!(status, 200);
                assert_eq!(body, name.as_bytes());
                return;
            }
            other => panic!("{other:?}"),
        }
    }
}
fn load_pair(public: bool) {
    let h = setup();
    let a = tab(&h, "a.example");
    let b = tab(&h, "b.example");
    if public {
        h.enable_public_network(a).unwrap();
        h.enable_public_network(b).unwrap();
    }
    let mut samples = Vec::new();
    for run in 0..6 {
        let start = Instant::now();
        let mut latency = vec![];
        let mut neighbor = vec![];
        for _ in 0..500 {
            let t = Instant::now();
            let x = h.start_dynamic_fetch(a, req("a.example")).unwrap();
            let y = h.start_dynamic_fetch(b, req("b.example")).unwrap();
            read(&h, b, y, "b.example");
            neighbor.push(t.elapsed().as_micros());
            read(&h, a, x, "a.example");
            latency.push(t.elapsed().as_micros());
        }
        let rate = 1000.0 / start.elapsed().as_secs_f64();
        latency.sort_unstable();
        neighbor.sort_unstable();
        if run > 0 {
            samples.push((latency[494], neighbor[494], rate as u64));
        }
    }
    println!("RED01 p99_us neighbor_us req_s {samples:?}");
    for values in [
        samples.iter().map(|v| v.0 as u64).collect::<Vec<_>>(),
        samples.iter().map(|v| v.1 as u64).collect(),
        samples.iter().map(|v| v.2).collect(),
    ] {
        if !stable(&values) {
            println!("RED01 muestra inconcluyente {values:?}");
        }
    }
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    h.shutdown();
}
#[test]
fn netopen01_baseline() {
    load_pair(false)
}
fn stable(samples: &[u64]) -> bool {
    if samples.len() != 5 {
        return false;
    }
    let mut s = samples.to_vec();
    s.sort_unstable();
    s[0] > 0 && s[4] - s[0] <= s[2] * 35 / 100
}
#[test]
fn netopen01_noise() {
    assert!(stable(&[236, 287, 250, 227, 213]));
    assert!(!stable(&[1, 1, 1, 1]));
    assert!(!stable(&[1, 1, 1, 1, 5]));
}
pub(super) fn public(h: &Host) -> SessionId {
    let s = tab(h, "a.example");
    h.enable_public_network(s).unwrap();
    s
}
#[test]
fn netopen02_public() {
    for ip in ["93.184.216.34", "2606:4700:4700::1111"] {
        assert!(is_public_ip(ip.parse().unwrap()))
    }
}
#[test]
fn netopen02_internal() {
    for ip in [
        "127.0.0.1",
        "192.168.1.1",
        "169.254.1.2",
        "::1",
        "fc00::1",
        "fe80::1",
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
        "2002::1",
        "2001:db8::1",
        "3fff::1",
        "192.88.99.1",
    ] {
        assert!(!is_public_ip(ip.parse().unwrap()), "{ip}")
    }
}
#[test]
fn netopen03_pinned() {
    // Comprobar TLS en servidores de laboratorio separados del transporte del guest.
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    for name in ["b.example", "c.example"] {
        let pki = TestPki::generate(name);
        let server = TestTlsServer::start(
            &pki,
            vec![TestHttpResponse::Ok {
                content_type: "application/octet-stream".into(),
                body: name.as_bytes().to_vec(),
            }],
        );
        let client = wasos_https::HttpsClient::new(&[&pki.ca_der], HttpsLimits::default()).unwrap();
        let url =
            NetUrl::parse_https(&format!("https://{name}:{}/data", server.addr().port())).unwrap();
        assert_eq!(
            client.download(server.addr(), &url).unwrap().body,
            name.as_bytes()
        );
        assert_eq!(server.request_count(), 1);
    }

    let h = setup();
    let s = public(&h);
    let id = h.start_dynamic_fetch(s, req("cdn.example")).unwrap();
    read(&h, s, id, "cdn.example");
    h.shutdown();
}
#[test]
fn netopen03_rebind() {
    let h = setup();
    let s = public(&h);
    let id = h.start_dynamic_fetch(s, req("mixed.example")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match h.poll_dynamic_fetch(s, id, 256).unwrap() {
            FetchPoll::Pending => {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            FetchPoll::Failed(FetchError::BlockedDestination) => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    h.shutdown();
}
#[test]
fn netopen04_parallel() {
    let h = setup();
    let a = public(&h);
    for name in ["a.example", "other.example"] {
        let b = tab(&h, name);
        h.enable_public_network(b).unwrap();
        let x = h.start_dynamic_fetch(a, req("x.example")).unwrap();
        let y = h.start_dynamic_fetch(b, req("y.example")).unwrap();
        read(&h, b, y, "y.example");
        read(&h, a, x, "x.example");
    }
    h.shutdown();
}
#[test]
fn netopen04_foreign() {
    let h = setup();
    let a = public(&h);
    let b = tab(&h, "a.example");
    let x = h.start_dynamic_fetch(a, req("slow.example")).unwrap();
    assert_eq!(h.cancel_dynamic_fetch(b, x), Err(FetchError::WrongOwner));
    assert!(matches!(
        h.poll_dynamic_fetch(b, x, 256),
        Err(FetchError::WrongOwner)
    ));
    assert!(h.start_dynamic_fetch(b, req("x.example")).is_err());
    assert!(h.cancel_dynamic_fetch(a, x).unwrap());
    let active = h.active_tab_id().unwrap().unwrap();
    let pending = h.start_dynamic_fetch(b, req("a.example")).unwrap();
    assert!(h.close_tab(active).unwrap());
    let replacement = tab(&h, "a.example");
    assert_ne!(replacement, b);
    assert!(h.poll_dynamic_fetch(replacement, pending, 256).is_err());
    assert!(
        h.start_dynamic_fetch(replacement, req("x.example"))
            .is_err()
    );
    h.shutdown();
}
#[test]
fn netopen05_revoke() {
    let h = setup();
    let a = public(&h);
    let t = h.active_tab_id().unwrap().unwrap();
    let b = public(&h);
    h.start_dynamic_fetch(a, req("slow.example")).unwrap();
    let id = h.start_dynamic_fetch(b, req("b.example")).unwrap();
    assert!(h.close_tab(t).unwrap());
    read(&h, b, id, "b.example");
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    h.shutdown();
}
struct HeldDns(std::sync::atomic::AtomicUsize, AtomicBool);
impl FetchDnsResolver for HeldDns {
    fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, FetchError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.1.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                return Err(FetchError::TransportFailed);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}
impl FetchTransport for WsProbe {
    fn send_fetch(
        &self,
        _: SocketAddr,
        _: &FetchRequest,
        _: FetchLimits,
        _: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(FetchError::TransportFailed)
    }
}
fn revoke_during_dns(revoke: impl FnOnce(&Host, SessionId)) {
    let h = setup();
    let s = public(&h);
    let dns = Arc::new(HeldDns(0.into(), false.into()));
    let calls = Arc::new(WsProbe(0.into()));
    h.set_net_fetch_dns_resolver(dns.clone()).unwrap();
    h.set_net_ws_dns_resolver(dns.clone()).unwrap();
    h.set_net_fetch_transport(calls.clone()).unwrap();
    h.set_net_ws_transport(calls.clone()).unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    let id = h.start_dynamic_fetch(s, req("pending.example")).unwrap();
    let ws = h
        .open_dynamic_ws(s, WsUrl::parse("wss://pending.example/x").unwrap())
        .unwrap();
    while dns.0.load(Ordering::SeqCst) != 2 {
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
    assert!(Instant::now() < end);
    let refs = Arc::strong_count(&calls);
    revoke(&h, s);
    dns.1.store(true, Ordering::Release);
    assert!(h.poll_dynamic_fetch(s, id, 256).is_err());
    assert!(h.close_dynamic_ws(s, ws) != Ok(true));
    while Arc::strong_count(&calls) > refs - 2 || Arc::strong_count(&dns) > refs - 2 {
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
    assert_eq!(calls.0.load(Ordering::SeqCst), 0);
    h.shutdown();
}
#[test]
fn netopen05_late() {
    revoke_during_dns(|h, s| {
        h.set_session_egress_mode(s, EgressMode::Airgap);
    });
    revoke_during_dns(|h, _| assert!(h.close_tab(h.active_tab_id().unwrap().unwrap()).unwrap()));
    revoke_during_dns(|h, _| h.shutdown());
    let h = setup();
    let a = public(&h);
    let x = h.start_dynamic_fetch(a, req("slow.example")).unwrap();
    h.nav_reload(a).unwrap();
    assert!(h.poll_dynamic_fetch(a, x, 256).is_err());
    assert!(h.start_dynamic_fetch(a, req("x.example")).is_err());
    h.enable_public_network(a).unwrap();
    let y = h.start_dynamic_fetch(a, req("slow.example")).unwrap();
    h.set_session_egress_mode(a, EgressMode::Airgap);
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    assert!(h.poll_dynamic_fetch(a, y, 256).is_err());
    h.set_session_egress_mode(a, EgressMode::Standard);
    assert!(h.start_dynamic_fetch(a, req("x.example")).is_err());
    h.enable_public_network(a).unwrap();
    assert!(h.revoke_net_destination(a, "x.example", 443).unwrap());
    assert!(h.start_dynamic_fetch(a, req("x.example")).is_err());
    h.shutdown();
}
#[test]
fn netopen06_origins() {
    let h = setup();
    let s = public(&h);
    let before = h.nav_current(s).unwrap();
    for name in ["b.example", "c.example"] {
        let id = h.start_dynamic_fetch(s, req(name)).unwrap();
        read(&h, s, id, name)
    }
    assert_eq!(h.nav_current(s).unwrap(), before);
    assert_eq!(h.net_grant_count(s).unwrap(), 0);
    h.shutdown();
}
#[test]
fn netopen06_authority() {
    let h = setup();
    let a = public(&h);
    for mode in [EgressMode::LoopbackOnly, EgressMode::Airgap] {
        h.set_session_egress_mode(a, mode);
        assert!(h.enable_public_network(a).is_err());
        assert!(h.start_dynamic_fetch(a, req("b.example")).is_err());
    }
    let o = VerifiedOrigin::local("file").unwrap();
    let s = h.tab_session(h.open_tab(o.clone()).unwrap()).unwrap();
    h.host_navigate(s, o, AppRoute::parse("/").unwrap())
        .unwrap();
    assert!(h.enable_public_network(s).is_err());
    assert!(h.start_dynamic_fetch(s, req("b.example")).is_err());
    assert!(FetchHeader::new("Cookie", "secret", &FetchLimits::default()).is_err());
    h.shutdown();
}
struct Socket;
impl WsConnection for Socket {
    fn send_message(&mut self, _: &WsMessage) -> Result<(), WsError> {
        Ok(())
    }
    fn recv_message(&mut self, _: usize) -> Result<Option<WsMessage>, WsError> {
        Ok(None)
    }
    fn close(&mut self) {}
}
pub(super) struct WsProbe(pub(super) std::sync::atomic::AtomicUsize);
impl WsTransport for WsProbe {
    fn connect(
        &self,
        addr: SocketAddr,
        _: &WsUrl,
        _: WsLimits,
        _: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        assert_eq!(addr, "93.184.216.34:443".parse().unwrap());
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Socket))
    }
}
#[test]
fn netopen07_transports() {
    let h = setup();
    let s = public(&h);
    let p = Arc::new(WsProbe(0.into()));
    h.set_net_ws_dns_resolver(Arc::new(Probe)).unwrap();
    h.set_net_ws_transport(p.clone()).unwrap();
    let other = public(&h);
    for name in ["b.example", "c.example"] {
        let id = h
            .open_dynamic_ws(s, WsUrl::parse(&format!("wss://{name}/socket")).unwrap())
            .unwrap();
        assert!(h.close_dynamic_ws(other, id).is_err());
        let request = h.start_dynamic_fetch(s, req(name)).unwrap();
        read(&h, s, request, name);
    }
    let end = Instant::now() + Duration::from_secs(2);
    while p.0.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < end);
        std::thread::yield_now()
    }
    h.shutdown();
}
#[test]
fn netopen07_bypass() {
    let h = setup();
    let s = public(&h);
    let g = h.nav_current(s).unwrap().unwrap().generation;
    assert!(
        h.open_dynamic_ws(s, WsUrl::parse("wss://192.168.0.1/live").unwrap())
            .is_err()
    );
    assert!(h.start_dynamic_fetch(s, req("192.168.0.1")).is_err());
    assert!(
        h.open_authorized_url_media_reader(s, g, "https://192.168.0.1/v.mp4")
            .is_err()
    );
    assert!(
        h.open_authorized_url_media_reader(s, g, "https://b.example/v.m3u8")
            .is_err()
    );
    for ip in ["127.0.0.1:443", "192.168.1.1:443"] {
        assert_eq!(
            h.https_download(s, ip.parse().unwrap(), &req("b.example").url)
                .unwrap_err(),
            HttpsError::Unavailable
        );
    }
    assert!(h.remove_net());
    assert!(h.start_dynamic_fetch(s, req("b.example")).is_err());
    h.shutdown();
}
#[test]
fn netopen08_cost() {
    load_pair(true)
}
#[test]
fn netopen08_pressure() {
    let h = setup();
    let a = public(&h);
    let b = public(&h);
    // Lectura de /proc solo al ejecutar este caso solo, sin otros tests en el proceso.
    let measure = std::env::var_os("WASOS_RED01_RESOURCES").is_some();
    let mut samples = Vec::new();
    let probe = Arc::new(Probe);
    h.set_net_fetch_transport(probe.clone()).unwrap();
    for _ in 0..if measure { 24 } else { 3 } {
        for i in 0..FetchLimits::default().max_inflight_per_session {
            h.start_dynamic_fetch(a, req(&format!("slow{i}.example")))
                .unwrap();
        }
        assert_eq!(
            h.start_dynamic_fetch(a, req("overflow.example")),
            Err(FetchError::QuotaExceeded)
        );
        let y = h.start_dynamic_fetch(b, req("next.example")).unwrap();
        read(&h, b, y, "next.example");
        h.set_session_egress_mode(a, EgressMode::Airgap);
        assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
        h.set_session_egress_mode(a, EgressMode::Standard);
        let end = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&probe) > 2 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        if measure {
            let fd = std::fs::read_dir("/proc/self/fd").unwrap().count();
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let rss = status
                .lines()
                .find(|line| line.starts_with("VmRSS:"))
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<usize>()
                .unwrap();
            samples.push((fd, rss));
        }
        h.enable_public_network(a).unwrap();
    }
    if measure {
        println!("RED01 (fd, RSS KiB) {samples:?}");
        let warm = &samples[8..16];
        let last = &samples[16..];
        assert!(
            last.iter()
                .all(|v| v.0 <= warm.iter().map(|v| v.0).max().unwrap())
        );
        // Admitir hasta 1 MiB de variación del asignador tras el calentamiento.
        assert!(
            last.iter().map(|v| v.1).max().unwrap()
                <= warm.iter().map(|v| v.1).max().unwrap() + 1024
        );
    }
    h.shutdown();
}
