use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use wasos_protocol::{AppRoute, EgressMode, VerifiedOrigin};

pub(super) fn host_with_helper() -> wasos_app::Host {
    let host = wasos_app::boot().unwrap();
    let output = Command::new("bash")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .arg("scripts/build-media-helper.sh")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = String::from_utf8(output.stdout).unwrap();
    host.configure_media_helper(
        path.trim().strip_prefix("build-media-helper: ").unwrap(),
        Duration::from_secs(5),
        2 * 1024 * 1024,
    )
    .unwrap();
    host
}

pub(super) fn sample_mp4() -> Vec<u8> {
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=30",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-g",
            "5",
            "-movflags",
            "frag_keyframe+empty_moov",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let data = output.stdout;
    assert!(data.len() < 256 * 1024);
    data
}

fn opener_path(port: u16, path: &str, allowed: bool) -> Vec<u8> {
    let url = format!("http://127.0.0.1:{port}{path}");
    opener_url(&url, allowed)
}
pub(super) fn opener_url(url: &str, allowed: bool) -> Vec<u8> {
    let reject = if allowed { "le_s" } else { "gt_s" };
    wat::parse_str(format!(
        r#"(module
    (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
    (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
    (memory (export "memory") 1)
    (data (i32.const 0) "{url}")
    (global $h (mut i64) (i64.const 0))
    (global $next_req (mut i64) (i64.const 1))
    (func $open (param $ptr i32) (param $len i32) (result i64)
      (local $req i64)
      (local.set $req (global.get $next_req))
      (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
      (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
      (i64.store (i32.const 8192) (local.get $req))
      (i32.store16 (i32.const 8200) (i32.const 41))
      (i32.store (i32.const 8240) (local.get $ptr))
      (i32.store (i32.const 8244) (local.get $len))
      (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
      (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
      (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
      (i64.load (i32.const 8272)))
    (func $seek (param $h i64) (param $pos i64) (result i32)
      (local $req i64)
      (local.set $req (global.get $next_req))
      (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
      (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
      (i64.store (i32.const 8192) (local.get $req))
      (i32.store16 (i32.const 8200) (i32.const 43))
      (i64.store (i32.const 8208) (local.get $h))
      (i64.store (i32.const 8224) (local.get $pos))
      (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
      (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
      (i32.load (i32.const 8264)))
    (func (export "wasos_init")(param i32 i32)
      (global.set $h (call $open (i32.const 0)(i32.const {})))
      (if (i64.{reject} (global.get $h)(i64.const 0))(then unreachable)))
    (func (export "wasos_frame")(param $dt i32)
      (if (i32.eq (local.get $dt)(i32.const 37))(then
        (if (call $seek (global.get $h)(i64.const 300))(then unreachable))))))"#,
        url.len()
    ))
    .unwrap()
}

fn opener(port: u16, allowed: bool) -> Vec<u8> {
    opener_path(port, "/clip.mp4", allowed)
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
) -> std::io::Result<usize> {
    let len = end - start + 1;
    write!(
        sock,
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
        data.len()
    )?;
    sock.write_all(&data[start..=end])?;
    Ok(len)
}

struct RangeServer {
    port: u16,
    stop: Arc<AtomicBool>,
    requests_by_path: Arc<BTreeMap<String, Arc<AtomicUsize>>>,
    bytes_served: Arc<AtomicUsize>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RangeServer {
    fn start(data: Arc<Vec<u8>>, paths: &[&str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let mut map = BTreeMap::new();
        for path in paths {
            map.insert((*path).to_string(), Arc::new(AtomicUsize::new(0)));
        }
        let requests_by_path = Arc::new(map);
        let requests_bg = Arc::clone(&requests_by_path);

        let bytes_served = Arc::new(AtomicUsize::new(0));
        let bytes_bg = Arc::clone(&bytes_served);

        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        let data = Arc::clone(&data);
                        let requests = Arc::clone(&requests_bg);
                        let bytes = Arc::clone(&bytes_bg);
                        workers.push(thread::spawn(move || {
                            let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
                            let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));
                            let Some(req) = read_http_request(&mut sock) else {
                                return;
                            };
                            let Some(path) = parse_request_path(&req) else {
                                return;
                            };
                            if let Some(counter) = requests.get(path) {
                                counter.fetch_add(1, Ordering::SeqCst);
                                let (start, end) = parse_range(&req, data.len());
                                if let Ok(sent) = write_range_response(&mut sock, &data, start, end)
                                {
                                    bytes.fetch_add(sent, Ordering::SeqCst);
                                }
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
            requests_by_path,
            bytes_served,
            handle: Some(handle),
        }
    }

    fn requests(&self, path: &str) -> usize {
        self.requests_by_path
            .get(path)
            .map(|c| c.load(Ordering::SeqCst))
            .unwrap_or(0)
    }

    fn bytes_served(&self) -> usize {
        self.bytes_served.load(Ordering::SeqCst)
    }

    fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}

#[test]
fn stream_airgap_before_dns_and_revocation() {
    let host = wasos_app::boot().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    host.host_navigate(
        sid,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    host.spawn_abi_app(sid, &opener(port, false), 64, 64)
        .unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    host.set_session_egress_mode(sid, EgressMode::LoopbackOnly);
    let id = host
        .spawn_abi_app(sid, &opener(port, true), 64, 64)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let (mut socket, _) = loop {
        if let Ok(pair) = listener.accept() {
            break pair;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    };
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut request = [0; 512];
    assert!(socket.read(&mut request).unwrap() > 0);
    host.step_abi_app(sid, id, 16, 0, vec![]).unwrap();
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    let mut rest = Vec::new();
    socket.read_to_end(&mut rest).unwrap();
    assert!(listener.accept().is_err());
}

#[test]
pub(super) fn stream_real_mp4_seek_and_revoke() {
    let host = host_with_helper();
    let data = sample_mp4();
    let data_len = data.len();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for end in [0, data.len() - 1] {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let req = read_http_request(&mut sock).unwrap();
            assert!(
                req.to_lowercase()
                    .contains(&format!("range: bytes=0-{end}\r\n"))
            );
            write_range_response(&mut sock, &data, 0, end).unwrap();
        }
    });
    let session = host.open_session().unwrap();
    let sid = session.id();
    host.host_navigate(
        sid,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let open_started = Instant::now();
    let id = host
        .spawn_abi_app(sid, &opener(port, true), 64, 64)
        .unwrap();
    let mut first_frame_ms = None;
    for target in [1, 3] {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut tick = 0;
        while host.media_playback_stats().frames_presented < target {
            assert!(
                Instant::now() < deadline,
                "{:?}",
                host.media_playback_stats()
            );
            host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
            tick += 16;
            thread::sleep(Duration::from_millis(5));
        }
        if target == 1 {
            first_frame_ms = Some(open_started.elapsed().as_millis());
            host.step_abi_app(sid, id, 37, 200, vec![]).unwrap();
        }
    }
    let stats = host.media_playback_stats();
    println!(
        "RH02 baseline stream_real_mp4_seek_and_revoke: first_frame_ms={} frames_presented={} bytes_served={} mp4_len={}",
        first_frame_ms.unwrap_or(0),
        stats.frames_presented,
        data_len + 1,
        data_len
    );
    server.join().unwrap();
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn stream_neighbor_progress() {
    let host = host_with_helper();
    let data = Arc::new(sample_mp4());
    let server = RangeServer::start(Arc::clone(&data), &["/a.mp4", "/b.mp4"]);
    let port = server.port;

    let session_a = host.open_session().unwrap();
    let sid_a = session_a.id();
    let session_b = host.open_session().unwrap();
    let sid_b = session_b.id();
    for sid in [sid_a, sid_b] {
        host.host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
    }

    let open_started = Instant::now();
    let id_a = host
        .spawn_abi_app(sid_a, &opener_path(port, "/a.mp4", true), 64, 64)
        .unwrap();
    let id_b = host
        .spawn_abi_app(sid_b, &opener_path(port, "/b.mp4", true), 64, 64)
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut tick = 0;
    loop {
        let stats = host.media_playback_stats();
        if stats.active_playbacks == 2 && stats.frames_presented >= 2 {
            break;
        }
        assert!(Instant::now() < deadline, "{stats:?}");
        host.step_abi_app(sid_a, id_a, 16, tick, vec![]).unwrap();
        host.step_abi_app(sid_b, id_b, 16, tick, vec![]).unwrap();
        tick += 16;
        thread::sleep(Duration::from_millis(5));
    }
    let first_frames_ms = open_started.elapsed().as_millis();

    host.set_session_egress_mode(sid_a, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 1);
    let a_reqs_after_revoke = server.requests("/a.mp4");
    let frames_before_b = host.media_playback_stats().frames_presented;

    host.step_abi_app(sid_b, id_b, 37, tick, vec![]).unwrap();
    tick += 16;

    let deadline_b = Instant::now() + Duration::from_secs(8);
    while host.media_playback_stats().frames_presented < frames_before_b + 2 {
        assert!(
            Instant::now() < deadline_b,
            "{:?}",
            host.media_playback_stats()
        );
        host.step_abi_app(sid_b, id_b, 16, tick, vec![]).unwrap();
        tick += 16;
        thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(server.requests("/a.mp4"), a_reqs_after_revoke);
    assert_eq!(host.media_playback_stats().active_playbacks, 1);

    let final_stats = host.media_playback_stats();
    println!(
        "RH02 baseline stream_neighbor_progress: first_frames_ms={} frames_presented={} req_a={} req_b={} bytes_served={}",
        first_frames_ms,
        final_stats.frames_presented,
        server.requests("/a.mp4"),
        server.requests("/b.mp4"),
        server.bytes_served()
    );

    host.set_session_egress_mode(sid_b, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    server.stop_and_join();
}

#[test]
pub(super) fn stream_stale_reply_rejected() {
    let host = host_with_helper();
    let data = Arc::new(sample_mp4());
    let server_data = Arc::clone(&data);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (in_flight_tx, in_flight_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();

    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let req = read_http_request(&mut sock).unwrap();
        assert_eq!(parse_request_path(&req), Some("/slow.mp4"));
        let (start, end) = parse_range(&req, server_data.len());
        in_flight_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let _ = write_range_response(&mut sock, &server_data, start, end);
    });

    let session_a = host.open_session().unwrap();
    let sid_a = session_a.id();
    host.host_navigate(
        sid_a,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let _id_a = host
        .spawn_abi_app(sid_a, &opener_path(port, "/slow.mp4", true), 64, 64)
        .unwrap();

    in_flight_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("timed out waiting for in-flight /slow.mp4 request");

    host.set_session_egress_mode(sid_a, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);

    let _ = release_tx.send(());
    server.join().unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let media = host.media_stats().unwrap();
        if media.active_helpers == 0 && media.active_sessions == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "{media:?}");
        thread::sleep(Duration::from_millis(10));
    }

    let playback = host.media_playback_stats();
    assert_eq!(playback.frames_presented, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    let ok_server = RangeServer::start(Arc::clone(&data), &["/ok.mp4"]);
    let session_c = host.open_session().unwrap();
    let sid_c = session_c.id();
    host.host_navigate(
        sid_c,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(ok_server.port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let open_started = Instant::now();
    let id_c = host
        .spawn_abi_app(sid_c, &opener_path(ok_server.port, "/ok.mp4", true), 64, 64)
        .unwrap();
    let ok_deadline = Instant::now() + Duration::from_secs(5);
    let mut tick = 0;
    while host.media_playback_stats().frames_presented < 1 {
        assert!(
            Instant::now() < ok_deadline,
            "{:?}",
            host.media_playback_stats()
        );
        host.step_abi_app(sid_c, id_c, 16, tick, vec![]).unwrap();
        tick += 16;
        thread::sleep(Duration::from_millis(5));
    }
    let recovery_ms = open_started.elapsed().as_millis();
    println!(
        "RH02 baseline stream_stale_reply_rejected: recovery_first_frame_ms={} frames_presented={} ok_requests={} ok_bytes={}",
        recovery_ms,
        host.media_playback_stats().frames_presented,
        ok_server.requests("/ok.mp4"),
        ok_server.bytes_served()
    );

    host.set_session_egress_mode(sid_c, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    ok_server.stop_and_join();
}

#[test]
fn stream_images_pending_and_limits() {
    let host = host_with_helper();
    for codec in ["mjpeg", "libwebp"] {
        let output = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64",
                "-frames:v",
                "1",
                "-c:v",
                codec,
                "-threads:v",
                "1",
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let bytes: String = output.stdout.iter().map(|b| format!("\\{b:02x}")).collect();
        for (limit, check) in [
            (64, "(i32.ne (local.get $n)(i32.const 16384))"),
            (32, "(i32.ge_s (local.get $n)(i32.const 0))"),
        ] {
            let session = host.open_session().unwrap();
            let sid = session.id();
            let wasm=wat::parse_str(format!(r#"(module
              (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
              (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
              (import "wasos_v1" "log" (func $log (param i32 i32)(result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "done")
              (data (i32.const 64) "{bytes}")
              (global $next_req (mut i64) (i64.const 1))
              (func $decode (param $sp i32) (param $sl i32) (param $mw i32) (param $mh i32) (param $op i32) (param $oc i32) (param $mp i32) (result i32)
                (local $req i64)
                (local.set $req (global.get $next_req))
                (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                (memory.fill (i32.const 57344) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 57344) (local.get $req))
                (i32.store16 (i32.const 57352) (i32.const 42))
                (i64.store (i32.const 57376) (i64.extend_i32_u (local.get $mw)))
                (i64.store (i32.const 57384) (i64.extend_i32_u (local.get $mh)))
                (i32.store (i32.const 57392) (local.get $sp))
                (i32.store (i32.const 57396) (local.get $sl))
                (i32.store (i32.const 57400) (local.get $op))
                (i32.store (i32.const 57404) (local.get $oc))
                (if (i32.lt_s (call $io_submit (i32.const 57344) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
                (if (i32.le_s (call $io_poll (i32.const 57408) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
                (if (i32.lt_s (i32.load (i32.const 57416)) (i32.const 0)) (then (return (i32.load (i32.const 57416)))))
                (i32.wrap_i64 (i64.load (i32.const 57424))))
              (func $call (result i32)(call $decode (i32.const 64)(i32.const {})(i32.const {limit})(i32.const 64)(i32.const 32768)(i32.const 16384)(i32.const 16)))
              (func (export "wasos_init")(param i32 i32)(if (call $call)(then unreachable)))
              (func (export "wasos_frame")(param i32)(local $n i32)
                (local.set $n(call $call))
                (if (local.get $n)(then(if {check}(then unreachable))(drop(call $log(i32.const 0)(i32.const 4)))))))"#,output.stdout.len())).unwrap();
            let id = host.spawn_abi_app(sid, &wasm, 64, 64).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let step = host.step_abi_app(sid, id, 16, 0, vec![]).unwrap();
                if step.logs.iter().any(|s| s == "done") {
                    break;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[test]
fn media_tracks_without_host_codec() {
    let host = host_with_helper();
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-g",
            "5",
            "-c:a",
            "aac",
            "-ac",
            "2",
            "-movflags",
            "frag_keyframe+empty_moov",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let data = Arc::new(output.stdout);
    let server = RangeServer::start(Arc::clone(&data), &["/av.mp4"]);
    let session = host.open_session().unwrap();
    let sid = session.id();
    host.host_navigate(
        sid,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(server.port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let id = host
        .spawn_abi_app(sid, &opener_path(server.port, "/av.mp4", true), 64, 64)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut tick = 0;
    loop {
        assert!(
            Instant::now() < deadline,
            "{:?}",
            host.media_playback_stats()
        );
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        let stats = host.media_playback_stats();
        if stats.active_plane_textures == 3
            && stats.active_audio_streams >= 1
            && (stats.frames_presented >= 1 || stats.pending_video_frames >= 1)
            && stats.audio_bytes_copied > 0
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    server.stop_and_join();
}

#[test]
fn media_hls_no_request() {
    let host = host_with_helper();
    let playlist =
        Arc::new(b"#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:2.0,\n/seg0.ts\n#EXT-X-ENDLIST\n".to_vec());
    let server = RangeServer::start(playlist, &["/master.m3u8"]);
    let session = host.open_session().unwrap();
    let sid = session.id();
    let entry = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(server.port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
    for path in ["/master.m3u8", "/master.m3u8?token=1"] {
        let url = format!("http://127.0.0.1:{}{path}", server.port);
        assert_eq!(
            host.open_authorized_url_media_reader(sid, entry.generation, &url)
                .err(),
            Some(wasos_protocol::MediaError::Unsupported)
        );
    }
    assert_eq!(server.requests("/master.m3u8"), 0);
    assert_eq!(server.requests("/seg0.ts"), 0);
    assert_eq!(server.bytes_served(), 0);
    server.stop_and_join();
}

fn opener_with_pause(port: u16, path: &str) -> Vec<u8> {
    let url = format!("http://127.0.0.1:{port}{path}");
    wat::parse_str(format!(
        r#"(module
    (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
    (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
    (import "wasos_v1" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
    (memory (export "memory") 1)
    (data (i32.const 0) "{url}")
    (global $h (mut i64) (i64.const 0))
    (global $next_req (mut i64) (i64.const 1))
    (func $open (param $ptr i32) (param $len i32) (result i64)
      (local $req i64)
      (local.set $req (global.get $next_req))
      (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
      (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
      (i64.store (i32.const 8192) (local.get $req))
      (i32.store16 (i32.const 8200) (i32.const 41))
      (i32.store (i32.const 8240) (local.get $ptr))
      (i32.store (i32.const 8244) (local.get $len))
      (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i64.const -1))))
      (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i64.const -5))))
      (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0)) (then (return (i64.extend_i32_s (i32.load (i32.const 8264))))))
      (i64.load (i32.const 8272)))
    (func $pause (param $h i64) (param $p i32) (result i32)
      (call $media_ctrl (local.get $h) (i32.const 2) (i64.extend_i32_s (local.get $p)) (i32.const 0) (i32.const 0)))
    (func $seek (param $h i64) (param $pos i64) (result i32)
      (local $req i64)
      (local.set $req (global.get $next_req))
      (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
      (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
      (i64.store (i32.const 8192) (local.get $req))
      (i32.store16 (i32.const 8200) (i32.const 43))
      (i64.store (i32.const 8208) (local.get $h))
      (i64.store (i32.const 8224) (local.get $pos))
      (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0)) (then (return (i32.const -1))))
      (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0)) (then (return (i32.const -5))))
      (i32.load (i32.const 8264)))
    (func (export "wasos_init")(param i32 i32)
      (global.set $h (call $open (i32.const 0)(i32.const {})))
      (if (i64.le_s (global.get $h)(i64.const 0))(then unreachable)))
    (func (export "wasos_frame")(param $dt i32)
      (if (i32.eq (local.get $dt)(i32.const 21))(then
        (if (call $pause (global.get $h)(i32.const 1))(then unreachable))))
      (if (i32.eq (local.get $dt)(i32.const 22))(then
        (if (call $pause (global.get $h)(i32.const 0))(then unreachable))))
      (if (i32.eq (local.get $dt)(i32.const 37))(then
        (if (call $seek (global.get $h)(i64.const 300))(then unreachable))))))"#,
        url.len()
    ))
    .unwrap()
}

#[test]
fn stream_credit_resume() {
    let host = host_with_helper();
    let data = Arc::new(sample_mp4());
    let server = RangeServer::start(Arc::clone(&data), &["/clip.mp4"]);
    let session = host.open_session().unwrap();
    let sid = session.id();
    host.host_navigate(
        sid,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(server.port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let id = host
        .spawn_abi_app(sid, &opener_with_pause(server.port, "/clip.mp4"), 64, 64)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut tick = 0u64;
    loop {
        assert!(
            Instant::now() < deadline,
            "{:?}",
            host.media_playback_stats()
        );
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        if host.media_playback_stats().frames_presented >= 1 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    // Pausar el consumidor y comprobar que no avanza frames mientras está en pausa.
    host.step_abi_app(sid, id, 21, tick, vec![]).unwrap();
    tick += 21;
    let paused_frames = host.media_playback_stats().frames_presented;
    for _ in 0..8 {
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(host.media_playback_stats().frames_presented, paused_frames);

    // Reanudar y verificar que el avance por crédito retoma la presentación.
    host.step_abi_app(sid, id, 22, tick, vec![]).unwrap();
    tick += 22;
    let resume_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < resume_deadline,
            "frames_presented={} paused_frames={}",
            host.media_playback_stats().frames_presented,
            paused_frames
        );
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        if host.media_playback_stats().frames_presented >= paused_frames + 2 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    host.set_session_egress_mode(sid, EgressMode::Airgap);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    server.stop_and_join();
}

#[test]
fn stream_without_credit_bounded() {
    let host = host_with_helper();
    let data = Arc::new(sample_mp4());
    let server = RangeServer::start(Arc::clone(&data), &["/clip.mp4"]);
    let session = host.open_session().unwrap();
    let sid = session.id();
    host.host_navigate(
        sid,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(server.port)).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let id = host
        .spawn_abi_app(sid, &opener_with_pause(server.port, "/clip.mp4"), 64, 64)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut tick = 0u64;
    loop {
        assert!(
            Instant::now() < deadline,
            "{:?}",
            host.media_playback_stats()
        );
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        if host.media_playback_stats().frames_presented >= 1 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    // Pausar el consumidor: no deben acumularse lotes ni peticiones sin crédito.
    host.step_abi_app(sid, id, 21, tick, vec![]).unwrap();
    tick += 21;
    let req_before = server.requests("/clip.mp4");
    for _ in 0..12 {
        host.step_abi_app(sid, id, 16, tick, vec![]).unwrap();
        tick += 16;
        let stats = host.media_playback_stats();
        assert!(
            stats.pending_video_frames <= 4,
            "pending_video_frames={}",
            stats.pending_video_frames
        );
        assert!(
            stats.pending_audio_bytes <= 64 * 1024,
            "pending_audio_bytes={}",
            stats.pending_audio_bytes
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(server.requests("/clip.mp4"), req_before);

    // Reanudar, disparar un seek y cerrar inmediatamente la instancia durante el salto.
    host.step_abi_app(sid, id, 22, tick, vec![]).unwrap();
    tick += 22;
    host.step_abi_app(sid, id, 37, tick, vec![]).unwrap();
    drop(session);
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    let close_deadline = Instant::now() + Duration::from_secs(3);
    while host.media_stats().unwrap().active_helpers > 0 {
        assert!(
            Instant::now() < close_deadline,
            "active_helpers={}",
            host.media_stats().unwrap().active_helpers
        );
        thread::sleep(Duration::from_millis(10));
    }
    server.stop_and_join();
}
