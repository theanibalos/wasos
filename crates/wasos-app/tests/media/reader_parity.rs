use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
use wasos_app::{FileMediaReader, Host, MediaRangeReader, MediaReaderCancel, MemoryMediaReader};
use wasos_protocol::{
    AbiEvent, AbiEventKind, AppRoute, EgressMode, FetchDnsResolver, FetchError, FileHandle,
    FileRights, MediaError, NavGeneration, SessionId, VerifiedOrigin,
};

const SAMPLE_LEN: usize = 600 * 1024;

fn sample_bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31).wrapping_add(i >> 8).wrapping_add(17)) as u8)
        .collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "wasos-reader-parity-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct CountingDns {
    ips: Vec<IpAddr>,
    hosts: Mutex<Vec<String>>,
}

impl CountingDns {
    fn new(ips: Vec<IpAddr>) -> Self {
        Self {
            ips,
            hosts: Mutex::new(Vec::new()),
        }
    }

    fn queries(&self) -> usize {
        self.hosts.lock().unwrap().len()
    }

    fn queried_hosts(&self) -> Vec<String> {
        self.hosts.lock().unwrap().clone()
    }
}

impl FetchDnsResolver for CountingDns {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
        self.hosts.lock().unwrap().push(host.to_string());
        Ok(self.ips.clone())
    }
}

fn read_http_request(sock: &mut TcpStream) -> Option<String> {
    let mut req = Vec::with_capacity(256);
    while !req.ends_with(b"\r\n\r\n") && req.len() < 8192 {
        let mut byte = [0];
        match sock.read_exact(&mut byte) {
            Ok(()) => req.push(byte[0]),
            Err(_) => return None,
        }
    }
    if !req.ends_with(b"\r\n\r\n") {
        return None;
    }
    String::from_utf8(req).ok()
}

fn parse_request_path(req: &str) -> Option<&str> {
    req.lines().next()?.split_whitespace().nth(1)
}

fn parse_range(req: &str, total_len: usize) -> (usize, usize) {
    let last = total_len.saturating_sub(1);
    for line in req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(spec) = lower.strip_prefix("range: bytes=") {
            let mut parts = spec.trim().splitn(2, '-');
            let start = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0)
                .min(last);
            let end = parts
                .next()
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(last)
                .min(last);
            return (start, end.max(start));
        }
    }
    (0, last)
}

fn write_range_response(
    sock: &mut TcpStream,
    data: &[u8],
    start: usize,
    end: usize,
) -> std::io::Result<()> {
    let len = end - start + 1;
    write!(
        sock,
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
        data.len()
    )?;
    sock.write_all(&data[start..=end])
}

struct RangeServer {
    port: u16,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RangeServer {
    fn start(data: Arc<Vec<u8>>, expected_path: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_bg = Arc::clone(&requests);

        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        let data = Arc::clone(&data);
                        let requests = Arc::clone(&requests_bg);
                        workers.push(thread::spawn(move || {
                            let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
                            let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));
                            let Some(req) = read_http_request(&mut sock) else {
                                return;
                            };
                            if parse_request_path(&req) == Some(expected_path) {
                                requests.fetch_add(1, Ordering::SeqCst);
                                let (start, end) = parse_range(&req, data.len());
                                let _ = write_range_response(&mut sock, &data, start, end);
                            } else {
                                let _ = write!(
                                    sock,
                                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                );
                            }
                        }));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        Self {
            port,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}

impl Drop for RangeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn open_authorized_file_reader(
    host: &Host,
    sid: SessionId,
    nav_gen: NavGeneration,
    dir: &TempDir,
    name: &str,
    data: &[u8],
) -> (FileMediaReader, MediaReaderCancel) {
    std::fs::write(dir.path().join(name), data).unwrap();
    host.focus_session(sid).unwrap();
    host.queue_picked_file(sid, dir.path(), name, FileRights::Read)
        .unwrap();

    // Minimal module that obtains user activation, calls fs_pick_open(0) and logs the handle as decimal ASCII.
    let wat = r#"(module
  (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
  (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
  (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func $fs_pick_open (param $rights i32) (result i64)
    (local $rc i32)
    (memory.fill (i32.const 512) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 512) (i64.const 1))
    (i32.store16 (i32.const 520) (i32.const 1))
    (i64.store (i32.const 544) (i64.extend_i32_u (local.get $rights)))
    (local.set $rc (call $io_submit (i32.const 512) (i32.const 1)))
    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
    (local.set $rc (call $io_poll (i32.const 576) (i32.const 1)))
    (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
    (local.set $rc (i32.load (i32.const 584)))
    (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
    (i64.load (i32.const 592)))
  (func $log_u64 (param $v i64)
    (local $pos i32)
    (local.set $pos (i32.const 128))
    (if (i64.eqz (local.get $v))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48)))
      (else
        (loop $digits
          (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
          (i32.store8 (local.get $pos)
            (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $v) (i64.const 10)))))
          (local.set $v (i64.div_u (local.get $v) (i64.const 10)))
          (br_if $digits (i64.ne (local.get $v) (i64.const 0))))))
    (drop (call $log (local.get $pos) (i32.sub (i32.const 128) (local.get $pos)))))
  (func (export "wasos_init") (param i32 i32))
  (func (export "wasos_frame") (param $dt i32)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_u64 (call $fs_pick_open (i32.const 0)))))))"#;
    let wasm = wat::parse_str(wat).unwrap();
    let inst = host.spawn_abi_app(sid, &wasm, 16, 16).unwrap();
    let click = AbiEvent {
        kind: AbiEventKind::MouseDown,
        a: 4,
        b: 4,
        c: 0,
    };
    let result = host.step_abi_app(sid, inst, 1, 10, vec![click]).unwrap();
    assert_eq!(result.logs.len(), 1);
    let guest_handle = result.logs[0].parse::<u64>().unwrap();
    assert!(guest_handle > 0);
    let handle = FileHandle {
        id: 1,
        generation: 1,
    };
    let reader = host
        .open_authorized_file_media_reader(sid, nav_gen, handle)
        .unwrap();
    host.destroy_abi_app(sid, inst).unwrap();
    reader
}

fn assert_parity_seek_eof(reader: &mut dyn MediaRangeReader, expected: &[u8]) {
    let total = expected.len() as u64;
    assert_eq!(reader.len(), total);

    let cases = [
        (0u64, 64usize),
        (64, 128),
        (192, 64),
        (256 * 1024 - 16, 64),
        (100, 32),
        (total - 64, 64),
        (total - 1, 1),
    ];
    for (offset, len) in cases {
        let got = reader.read_range(offset, len).unwrap();
        let start = offset as usize;
        assert_eq!(
            got,
            expected[start..start + len],
            "offset={offset} len={len}"
        );
    }

    assert_eq!(reader.read_range(total, 0), Ok(Vec::new()));
    assert_eq!(reader.read_range(total, 1), Err(MediaError::InvalidRange));
    assert_eq!(
        reader.read_range(total - 1, 2),
        Err(MediaError::InvalidRange)
    );
    assert_eq!(
        reader.read_range(u64::MAX, 1),
        Err(MediaError::InvalidRange)
    );
}

fn assert_parity_revoked(
    reader: &mut dyn MediaRangeReader,
    cancel: &MediaReaderCancel,
    expected: &[u8],
) {
    assert_eq!(reader.read_range(0, 32), Ok(expected[..32].to_vec()));
    cancel.revoke();
    assert!(reader.is_revoked());
    assert_eq!(reader.read_range(0, 16), Err(MediaError::Unavailable));
    assert_eq!(
        reader.read_range(expected.len() as u64 / 2, 16),
        Err(MediaError::Unavailable)
    );
    assert_eq!(
        reader.read_range(expected.len() as u64, 0),
        Err(MediaError::Unavailable)
    );
}

#[test]
fn source_same_bytes() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let (mut mem, _mem_cancel) = MemoryMediaReader::new((*data).clone());
    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut remote, _remote_cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();

    assert_eq!(mem.len(), data.len() as u64);
    assert_eq!(remote.len(), data.len() as u64);

    let probes = [
        (0u64, 128usize),
        (256 * 1024 - 64, 192),
        (300 * 1024 + 13, 4096),
        (512 * 1024 - 17, 100),
        (data.len() as u64 - 512, 512),
        (0, 64),
        (data.len() as u64 - 1, 1),
        (256 * 1024 - 10, 20),
    ];
    for (offset, len) in probes {
        let mem_bytes = mem.read_range(offset, len).unwrap();
        let remote_bytes = remote.read_range(offset, len).unwrap();
        let start = offset as usize;
        assert_eq!(mem_bytes, data[start..start + len]);
        assert_eq!(remote_bytes, mem_bytes, "offset={offset} len={len}");
    }

    drop(remote);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn source_out_of_bounds() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let (mut mem, _mem_cancel) = MemoryMediaReader::new((*data).clone());
    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut remote, _remote_cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();

    let reqs_after_open = server.requests();
    let len = data.len() as u64;
    let invalid_ranges = [
        (u64::MAX, 1usize),
        (u64::MAX - 2, 8),
        (len, 1),
        (len - 4, 8),
        (len + 1, 1),
    ];
    for (offset, read_len) in invalid_ranges {
        assert_eq!(
            mem.read_range(offset, read_len),
            Err(MediaError::InvalidRange),
            "mem offset={offset} len={read_len}"
        );
        assert_eq!(
            remote.read_range(offset, read_len),
            Err(MediaError::InvalidRange),
            "remote offset={offset} len={read_len}"
        );
    }
    assert_eq!(server.requests(), reqs_after_open);

    drop(remote);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn source_pinned_destination() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let dns = Arc::new(CountingDns::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
    host.set_net_fetch_dns_resolver(Arc::clone(&dns) as Arc<dyn FetchDnsResolver>)
        .unwrap();

    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let url = format!("http://localhost:{port}/clip.mp4");
    let (mut remote, _cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();

    assert!(dns.queries() >= 1);
    assert!(dns.queried_hosts().iter().all(|h| h == "localhost"));
    assert!(server.requests() >= 1);
    assert_eq!(remote.read_range(0, 64).unwrap(), data[..64]);
    assert_eq!(
        remote.read_range(256 * 1024 - 16, 64).unwrap(),
        data[256 * 1024 - 16..256 * 1024 + 48]
    );

    drop(remote);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn source_mixed_ips_denied() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();

    // 1. Mixed public + private IPs for HTTPS origin.
    let mixed_public_dns = Arc::new(CountingDns::new(vec![
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
    ]));
    host.set_net_fetch_dns_resolver(Arc::clone(&mixed_public_dns) as Arc<dyn FetchDnsResolver>)
        .unwrap();
    let https_entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::https("example.com", None).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
    let res = host.open_authorized_url_media_reader(
        sid,
        https_entry.generation,
        "https://example.com/clip.mp4",
    );
    assert!(matches!(res, Err(MediaError::WrongOwner)));
    assert_eq!(mixed_public_dns.queried_hosts(), vec!["example.com"]);

    // 2. Mixed loopback + private IPs for loopback origin: zero HTTP requests.
    let mixed_loopback_dns = Arc::new(CountingDns::new(vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
    ]));
    host.set_net_fetch_dns_resolver(Arc::clone(&mixed_loopback_dns) as Arc<dyn FetchDnsResolver>)
        .unwrap();
    let local_entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
    let url = format!("http://localhost:{port}/clip.mp4");
    let res = host.open_authorized_url_media_reader(sid, local_entry.generation, &url);
    assert!(matches!(res, Err(MediaError::WrongOwner)));
    assert_eq!(server.requests(), 0);

    // 3. Airgap (ESTANCO): zero DNS queries and zero HTTP requests.
    let airgap_dns = Arc::new(CountingDns::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
    host.set_net_fetch_dns_resolver(Arc::clone(&airgap_dns) as Arc<dyn FetchDnsResolver>)
        .unwrap();
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    let res = host.open_authorized_url_media_reader(sid, local_entry.generation, &url);
    assert!(matches!(res, Err(MediaError::WrongOwner)));
    assert_eq!(airgap_dns.queries(), 0);
    assert_eq!(server.requests(), 0);

    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn reader_parity_seek_eof() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;
    let dir = TempDir::new("seek-eof");

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let (mut mem, _mem_cancel) = MemoryMediaReader::new((*data).clone());
    assert_parity_seek_eof(&mut mem, &data);

    let (mut file, _file_cancel) =
        open_authorized_file_reader(&host, sid, entry.generation, &dir, "sample.bin", &data);
    assert_parity_seek_eof(&mut file, &data);

    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut remote, _remote_cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();
    assert_parity_seek_eof(&mut *remote, &data);

    drop(remote);
    drop(file);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn reader_parity_revoked() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;
    let dir = TempDir::new("revoked");

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let (mut mem, mem_cancel) = MemoryMediaReader::new((*data).clone());
    assert_parity_revoked(&mut mem, &mem_cancel, &data);

    let (mut file, file_cancel) =
        open_authorized_file_reader(&host, sid, entry.generation, &dir, "sample.bin", &data);
    assert_parity_revoked(&mut file, &file_cancel, &data);

    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut remote, remote_cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();
    assert_parity_revoked(&mut *remote, &remote_cancel, &data);
    let reqs_after_revoke = server.requests();
    assert_eq!(remote.read_range(0, 16), Err(MediaError::Unavailable));
    assert_eq!(
        remote.read_range(data.len() as u64 / 2, 16),
        Err(MediaError::Unavailable)
    );
    assert_eq!(
        remote.read_range(data.len() as u64, 0),
        Err(MediaError::Unavailable)
    );
    assert_eq!(server.requests(), reqs_after_revoke);

    drop(remote);
    drop(file);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn source_cache_reuses_block() {
    let data = Arc::new(sample_bytes(SAMPLE_LEN));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut reader, _cancel) = host
        .open_authorized_url_media_reader(sid, entry.generation, &url)
        .unwrap();
    let after_probe = server.requests();
    assert_eq!(reader.read_range(0, 64).unwrap(), data[0..64]);
    assert_eq!(reader.read_range(1024, 128).unwrap(), data[1024..1152]);
    assert_eq!(
        server.requests(),
        after_probe + 1,
        "two reads in the same 256 KiB block must trigger exactly one range fetch"
    );

    drop(reader);
    drop(session);
    host.shutdown();
    server.stop_and_join();
}

#[test]
fn source_cache_eviction_isolated() {
    const BLOCK: usize = 256 * 1024;
    const TOTAL_BLOCKS: usize = 33;
    let data = Arc::new(sample_bytes(TOTAL_BLOCKS * BLOCK));
    let server = RangeServer::start(Arc::clone(&data), "/clip.mp4");
    let port = server.port;

    let host = wasos_app::boot().unwrap();
    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap();
    let e1 = host
        .host_navigate(s1.id(), origin.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    let e2 = host
        .host_navigate(s2.id(), origin, AppRoute::parse("/").unwrap())
        .unwrap();

    let url = format!("http://127.0.0.1:{port}/clip.mp4");
    let (mut r1, _c1) = host
        .open_authorized_url_media_reader(s1.id(), e1.generation, &url)
        .unwrap();
    let (mut r2, _c2) = host
        .open_authorized_url_media_reader(s2.id(), e2.generation, &url)
        .unwrap();

    let after_probe = server.requests();
    for idx in 0..32usize {
        let off = (idx * BLOCK) as u64;
        assert_eq!(
            r1.read_range(off, 16).unwrap(),
            data[idx * BLOCK..idx * BLOCK + 16]
        );
    }
    assert_eq!(server.requests(), after_probe + 32);

    // Block 33 (index 32) evicts the oldest block (index 0).
    let last_off = (32 * BLOCK) as u64;
    assert_eq!(
        r1.read_range(last_off, 16).unwrap(),
        data[32 * BLOCK..32 * BLOCK + 16]
    );
    assert_eq!(server.requests(), after_probe + 33);

    // Re-reading evicted block 0 must fetch again.
    assert_eq!(r1.read_range(0, 16).unwrap(), data[0..16]);
    assert_eq!(server.requests(), after_probe + 34);

    // Second session must NOT reuse r1's cached block 32.
    assert_eq!(
        r2.read_range(last_off, 16).unwrap(),
        data[32 * BLOCK..32 * BLOCK + 16]
    );
    assert_eq!(server.requests(), after_probe + 35);

    drop(r2);
    drop(r1);
    drop(s2);
    drop(s1);
    host.shutdown();
    server.stop_and_join();
}
