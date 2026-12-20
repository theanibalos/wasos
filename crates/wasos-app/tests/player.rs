#![cfg(all(
    feature = "abi",
    feature = "audio",
    feature = "gpu",
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache"
))]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::publish_bao_compressed;
use wasos_protocol::{
    AbiEvent, AbiEventKind, AbiFrameReport, AbiInstanceId, Blake3Hash, NetUrl, SessionId,
    VerifiedOrigin,
};

const PLAYER_WASM: &[u8] = include_bytes!("../../../www/player.wasm");
const WIDTH: usize = 32;
const HEIGHT: usize = 32;
const FRAME_MS: u16 = 20;
const AUDIO_FRAMES_PER_VIDEO: usize = 960; // 48_000 * 20 / 1_000

// BT.601 YUV for solid RGB primaries (matches TX03).
const YUV_RED: (u8, u8, u8) = (0x4c, 0x54, 0xff);
const YUV_GREEN: (u8, u8, u8) = (0x96, 0x2c, 0x15);
const YUV_BLUE: (u8, u8, u8) = (0x1d, 0xff, 0x6b);

struct LoopbackServer {
    addr: SocketAddr,
    routes: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LoopbackServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let routes = Arc::new(Mutex::new(BTreeMap::<String, Vec<u8>>::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let routes_bg = Arc::clone(&routes);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= 16384 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let text = String::from_utf8_lossy(&buf);
                let target = text
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let path = target.split('?').next().unwrap_or("/");
                let mut range = None;
                for line in text.split("\r\n") {
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("range")
                        && let Some(spec) = v.trim().strip_prefix("bytes=")
                        && let Some((s, e)) = spec.split_once('-')
                        && let (Ok(start), Ok(end)) = (s.parse::<u64>(), e.parse::<u64>())
                    {
                        range = Some((start, end));
                    }
                }
                let body = routes_bg.lock().unwrap().get(path).cloned();
                let Some(body) = body else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                    );
                    continue;
                };
                if let Some((start, end)) = range {
                    if start <= end && (end as usize) < body.len() {
                        let slice = &body[start as usize..=end as usize];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len(),
                            slice.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(slice);
                    } else {
                        let _ = stream.write_all(
                            b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&body);
                }
            }
        });
        Self {
            addr,
            routes,
            stop,
            handle: Some(handle),
        }
    }

    fn port(&self) -> u16 {
        self.addr.port()
    }

    fn set(&self, path: &str, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(path.to_owned(), body);
    }

    fn get(&self, path: &str) -> Vec<u8> {
        self.routes.lock().unwrap().get(path).cloned().unwrap()
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn hex(root: Blake3Hash) -> String {
    let mut s = String::with_capacity(64);
    for b in root.0 {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn build_av_stream(colors: &[(u8, u8, u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"WASAV01\0");
    out.extend_from_slice(&(WIDTH as u16).to_le_bytes());
    out.extend_from_slice(&(HEIGHT as u16).to_le_bytes());
    out.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    out.extend_from_slice(&FRAME_MS.to_le_bytes());
    let y_len = WIDTH * HEIGHT;
    let uv_len = (WIDTH / 2) * (HEIGHT / 2);
    for (idx, &(y, u, v)) in colors.iter().enumerate() {
        out.extend(std::iter::repeat_n(y, y_len));
        out.extend(std::iter::repeat_n(u, uv_len));
        out.extend(std::iter::repeat_n(v, uv_len));
        for s in 0..AUDIO_FRAMES_PER_VIDEO {
            let sample = ((idx as i16 + 1) * 1000).wrapping_add((s & 7) as i16);
            out.extend_from_slice(&sample.to_le_bytes());
            out.extend_from_slice(&sample.to_le_bytes());
        }
    }
    out
}

fn publish_av(
    server: &LoopbackServer,
    app_path: &str,
    bao_path: &str,
    idx_path: &str,
    stream: &[u8],
) -> Vec<u8> {
    let port = server.port();
    let bao_url =
        NetUrl::parse_https_or_loopback_http(&format!("http://localhost:{port}{bao_path}"))
            .unwrap();
    let mut pack = Vec::new();
    let (idx, root) = publish_bao_compressed(&bao_url, stream, &mut pack).unwrap();
    let root = Blake3Hash(*root.as_bytes());
    let manifest = format!(
        "WASMAN01\t1\tPlayerDemo\nav\t{bao_path}\t{}\t{}\t{idx_path}\n",
        hex(root),
        stream.len()
    );
    server.set(app_path, PLAYER_WASM.to_vec());
    server.set(&format!("{app_path}.wasman"), manifest.into_bytes());
    server.set(bao_path, pack.clone());
    server.set(idx_path, idx);
    pack
}

fn wait_for_gpu_color(
    host: &wasos_app::Host,
    sid: SessionId,
    inst: AbiInstanceId,
    channel: usize,
    t: &mut u64,
) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        *t += 16;
        let rep = host.step_abi_app(sid, inst, 16, *t, Vec::new()).unwrap();
        if rep.gpu_submitted {
            let px = host.render_gpu_offscreen(sid, 8, 8).unwrap();
            let p = &px[0..4];
            let other1 = (channel + 1) % 3;
            let other2 = (channel + 2) % 3;
            if p[channel] >= 240 && p[other1] <= 15 && p[other2] <= 15 && p[3] == 255 {
                return px;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timeout esperando color canal {channel}: submitted={} presented={:?} gpu={:?} audio={:?} blocks={:?}",
            rep.gpu_submitted,
            rep.presented
                .as_ref()
                .map(|(w, h, rgba)| (*w, *h, rgba[0..4].to_vec())),
            host.gpu_stats(),
            host.audio_stats(),
            host.blocks_async_stats()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_for_error_frame(
    host: &wasos_app::Host,
    sid: SessionId,
    inst: AbiInstanceId,
    t: &mut u64,
) -> AbiFrameReport {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        *t += 16;
        let rep = host.step_abi_app(sid, inst, 16, *t, Vec::new()).unwrap();
        if let Some((_, _, ref rgba)) = rep.presented
            && &rgba[0..4] == &[120, 24, 24, 255]
        {
            return rep;
        }
        assert!(
            Instant::now() < deadline,
            "timeout esperando frame de error"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn pump_frames(host: &wasos_app::Host, sid: SessionId, inst: AbiInstanceId, n: usize, t: &mut u64) {
    for _ in 0..n {
        *t += 16;
        let _ = host.step_abi_app(sid, inst, 16, *t, Vec::new()).unwrap();
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn progressive_av_sync_playback() {
    assert!(PLAYER_WASM.len() < 16 * 1024);
    let colors = [
        YUV_RED,   // 0 (0 ms)
        YUV_GREEN, // 1 (20 ms)
        YUV_BLUE,  // 2 (40 ms)
        YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED,
        YUV_GREEN, // 12 (240 ms, inside block 1 of WASBAO02!)
        YUV_GREEN, // 13
        YUV_GREEN, // 14
        YUV_GREEN, // 15
    ];
    let stream = build_av_stream(&colors);
    // Spans at least 2 WASBAO02 64 KiB blocks.
    assert!(stream.len() > 65_536);

    let server = LoopbackServer::start();
    let port = server.port();
    publish_av(
        &server,
        "/player.wasm",
        "/media/av.bao",
        "/media/av.idx",
        &stream,
    );
    server.set("/standalone.wasm", PLAYER_WASM.to_vec());

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();
    let tab1 = host.open_tab(origin.clone()).unwrap();
    let sid1 = host.tab_session(tab1).unwrap();
    let tab2 = host.open_tab(origin).unwrap();
    let sid2 = host.tab_session(tab2).unwrap();

    let loaded = host
        .navigate_and_load_wasm(
            sid1,
            server.addr,
            &format!("http://localhost:{port}/player.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav1 = host.nav_current(sid1).unwrap().unwrap();
    let ids = host
        .auto_mount_manifest(sid1, server.addr, &loaded.url, nav1.generation)
        .unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);

    let mut t = 0u64;
    // Frame 0 (RED) arrives and is presented at audio_clock_ms == 0.
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 0, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);
    // Without draining audio, video stays strictly on RED (clock-synced).
    pump_frames(&host, sid1, loaded.instance, 10, &mut t);
    let px_stay_red = host.render_gpu_offscreen(sid1, 8, 8).unwrap();
    assert!(px_stay_red[0] >= 240 && px_stay_red[1] <= 15 && px_stay_red[2] <= 15);

    // Drain 1 video frame of audio (960 frames = 20 ms) -> flips to GREEN.
    assert!(host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap() > 0);
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 1, &mut t);

    // Drain another 20 ms -> flips to BLUE.
    let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 2, &mut t);

    // Pause via Space key: drains & extra steps do not advance video or keep reads in flight.
    t += 16;
    let _ = host
        .step_abi_app(
            sid1,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: 32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
    let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO * 4).unwrap();
    pump_frames(&host, sid1, loaded.instance, 8, &mut t);
    let paused_px = host.render_gpu_offscreen(sid1, 8, 8).unwrap();
    assert!(paused_px[2] >= 240 && paused_px[0] <= 15 && paused_px[1] <= 15);

    // Resume via Space key and drain across the WASBAO02 block boundary to frame 12 (GREEN).
    t += 16;
    let _ = host
        .step_abi_app(
            sid1,
            loaded.instance,
            16,
            t,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: 32,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    for _ in 0..10 {
        pump_frames(&host, sid1, loaded.instance, 8, &mut t);
        let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
    }
    let _ = wait_for_gpu_color(&host, sid1, loaded.instance, 1, &mut t);

    // Standalone tab (404 manifest) draws fallback frame without opening audio/GPU resources.
    let standalone = host
        .navigate_and_load_wasm(
            sid2,
            server.addr,
            &format!("http://localhost:{port}/standalone.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav2 = host.nav_current(sid2).unwrap().unwrap();
    assert!(
        host.auto_mount_manifest(sid2, server.addr, &standalone.url, nav2.generation)
            .unwrap()
            .is_empty()
    );
    let s_rep = host
        .step_abi_app(sid2, standalone.instance, 16, 16, Vec::new())
        .unwrap();
    let (_, _, rgba) = s_rep.presented.expect("standalone fallback frame");
    assert_eq!(&rgba[0..4], &[28, 86, 122, 255]);

    // Closing both tabs releases GPU VRAM, audio streams and verified block resources.
    assert_eq!(host.close_tab(tab1), Ok(true));
    assert_eq!(host.close_tab(tab2), Ok(true));
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.gpu_stats().unwrap().active_pipelines, 0);
    let audio = host.audio_stats().unwrap();
    assert_eq!(audio.active_streams, 0);
    assert_eq!(audio.buffered_bytes, 0);
    let blocks = host.blocks_async_stats().unwrap();
    assert_eq!(blocks.active_resources, 0);
    assert_eq!(blocks.inflight_reads, 0);
    assert_eq!(blocks.reserved_bytes, 0);
}

#[test]
fn progressive_av_tamper_and_shutdown_attack() {
    let colors = [
        YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED, YUV_RED,
        YUV_RED, YUV_RED, YUV_GREEN, YUV_GREEN, YUV_BLUE, YUV_BLUE,
    ];
    let good_stream = build_av_stream(&colors);
    assert!(good_stream.len() > 65_536);

    let mut bad_header_stream = good_stream.clone();
    bad_header_stream[0..8].copy_from_slice(b"EVILAV!\0");

    let server = LoopbackServer::start();
    let port = server.port();
    let good_pack = publish_av(
        &server,
        "/player.wasm",
        "/media/good.bao",
        "/media/good.idx",
        &good_stream,
    );
    publish_av(
        &server,
        "/tamper.wasm",
        "/media/tamper.bao",
        "/media/tamper.idx",
        &good_stream,
    );
    publish_av(
        &server,
        "/badhdr.wasm",
        "/media/badhdr.bao",
        "/media/badhdr.idx",
        &bad_header_stream,
    );

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();

    // 1. Cabecera WASAV01 inválida dentro de WASBAO02 válido: rechaza limpio sin audio ni GPU.
    let t_bad = host.open_tab(origin.clone()).unwrap();
    let s_bad = host.tab_session(t_bad).unwrap();
    let bad_app = host
        .navigate_and_load_wasm(
            s_bad,
            server.addr,
            &format!("http://localhost:{port}/badhdr.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let bad_nav = host.nav_current(s_bad).unwrap().unwrap();
    host.auto_mount_manifest(s_bad, server.addr, &bad_app.url, bad_nav.generation)
        .unwrap();
    let mut t = 0u64;
    let _ = wait_for_error_frame(&host, s_bad, bad_app.instance, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.close_tab(t_bad), Ok(true));

    // 2. Bloque 1 alterado en mitad de la reproducción: tab1 entra en error y cierra audio;
    //    tab2 con un stream sano sigue reproduciendo sin interferencia.
    let tab1 = host.open_tab(origin.clone()).unwrap();
    let sid1 = host.tab_session(tab1).unwrap();
    let tab2 = host.open_tab(origin).unwrap();
    let sid2 = host.tab_session(tab2).unwrap();

    let app1 = host
        .navigate_and_load_wasm(
            sid1,
            server.addr,
            &format!("http://localhost:{port}/tamper.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav1 = host.nav_current(sid1).unwrap().unwrap();
    host.auto_mount_manifest(sid1, server.addr, &app1.url, nav1.generation)
        .unwrap();

    let app2 = host
        .navigate_and_load_wasm(
            sid2,
            server.addr,
            &format!("http://localhost:{port}/player.wasm"),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let nav2 = host.nav_current(sid2).unwrap().unwrap();
    host.auto_mount_manifest(sid2, server.addr, &app2.url, nav2.generation)
        .unwrap();

    let _ = wait_for_gpu_color(&host, sid1, app1.instance, 0, &mut t);
    let _ = wait_for_gpu_color(&host, sid2, app2.instance, 0, &mut t);
    assert_eq!(host.audio_stats().unwrap().active_streams, 2);

    // Corromper el segundo bloque del paquete de tab1 después de arrancar.
    let mut corrupt = server.get("/media/tamper.bao");
    let tail_pos = corrupt.len() - 32;
    corrupt[tail_pos] ^= 0xff;
    server.set("/media/tamper.bao", corrupt);
    server.set("/media/good.bao", good_pack);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut tab1_failed = false;
    while !tab1_failed {
        t += 16;
        let rep1 = host
            .step_abi_app(sid1, app1.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host
            .step_abi_app(sid2, app2.instance, 16, t, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(AUDIO_FRAMES_PER_VIDEO).unwrap();
        if let Some((_, _, ref rgba)) = rep1.presented
            && &rgba[0..4] == &[120, 24, 24, 255]
        {
            tab1_failed = true;
            break;
        }
        assert!(Instant::now() < deadline, "tab1 no detectó bloque alterado");
        thread::sleep(Duration::from_millis(2));
    }
    assert!(tab1_failed);
    // Solo queda vivo el stream de audio de tab2.
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);

    // 3. Recarga invalida recursos de tab2 y shutdown bajo carga limpia todo a cero.
    let _ = host.nav_reload(sid2).unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);
    host.shutdown();
    assert_eq!(host.active_sessions(), 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.gpu_stats().unwrap().active_pipelines, 0);
    let audio = host.audio_stats().unwrap();
    assert_eq!(audio.active_streams, 0);
    assert_eq!(audio.buffered_bytes, 0);
    let blocks = host.blocks_async_stats().unwrap();
    assert_eq!(blocks.active_resources, 0);
    assert_eq!(blocks.inflight_reads, 0);
    assert_eq!(blocks.reserved_bytes, 0);
}

#[test]
fn lab_player_visible() {
    // Con el laboratorio activo se puede repetir contra los archivos locales reales.
    let server = LoopbackServer::start();
    let (addr, path) = match std::env::var("WASOS_LAB_PLAYER") {
        Ok(name) => {
            assert!(matches!(
                name.as_str(),
                "player" | "player2" | "player3" | "player4"
            ));
            ("127.0.0.1:8080".parse().unwrap(), format!("/{name}.wasm"))
        }
        Err(_) => {
            let stream = build_av_stream(&[YUV_RED, YUV_GREEN, YUV_BLUE]);
            publish_av(
                &server,
                "/player.wasm",
                "/player.bao",
                "/player.idx",
                &stream,
            );
            (server.addr, "/player.wasm".to_owned())
        }
    };
    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(addr.port())).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let url = format!("http://localhost:{}{}", addr.port(), path);
    let previous = if path == "/player.wasm" && addr != server.addr {
        // La última tarjeta se ve al bajar hasta el final de la cuadrícula de dos columnas.
        let index = host
            .navigate_and_load_wasm(
                session,
                addr,
                "http://localhost:8080/index.wasm",
                800,
                484,
                None,
                None,
            )
            .unwrap();
        host.step_abi_app(session, index.instance, 16, 0, vec![])
            .unwrap();
        let event = |kind, a, b| AbiEvent { kind, a, b, c: 0 };
        let report = host
            .step_abi_app(
                session,
                index.instance,
                16,
                16,
                vec![
                    event(AbiEventKind::Wheel, (-20i32) as u32, 0),
                    event(AbiEventKind::MouseDown, 540, 380),
                ],
            )
            .unwrap();
        let request = report.nav_request.expect("clic en Player Media");
        let decision = host.evaluate_nav_request(&index.origin, &request).unwrap();
        assert!(
            matches!(decision, wasos_protocol::NavDecision::LoadSameOrigin { target_url, .. } if target_url == url)
        );
        Some(index.instance)
    } else {
        None
    };
    let loaded = host
        .navigate_and_load_wasm(session, addr, &url, 64, 64, None, previous)
        .unwrap();
    let generation = host.nav_current(session).unwrap().unwrap().generation;
    assert_eq!(
        host.auto_mount_manifest(session, addr, &loaded.url, generation)
            .unwrap()
            .len(),
        1
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut first = None;
    let mut changed = false;
    let mut previous = 0;
    let mut time = 0;
    // En laboratorio comprobar la reproducción hasta la última muestra de cada parte.
    let expected = if addr == server.addr {
        3 * AUDIO_FRAMES_PER_VIDEO as u64
    } else {
        let manifest = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/player-media")
                .join(format!("{}.wasman", &path[1..])),
        )
        .unwrap();
        let size: u64 = manifest
            .lines()
            .nth(1)
            .unwrap()
            .split('\t')
            .nth(3)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!((size - 16) % 13824, 0);
        (size - 16) / 13824 * 1920
    };
    loop {
        time += 16;
        let rep = host
            .step_abi_app(session, loaded.instance, 16, time, Vec::new())
            .unwrap();
        let stats = host.audio_stats().unwrap();
        assert!(
            Instant::now() < deadline,
            "reproducción detenida: {stats:?}"
        );
        if rep.gpu_submitted && stats.total_frames_written > previous {
            let image = host.render_gpu_offscreen(session, 32, 32).unwrap();
            changed |= first.get_or_insert_with(|| image.clone()) != &image;
            previous = stats.total_frames_written;
        }
        host.audio_drain_all(1920).unwrap();
        if host.audio_stats().unwrap().total_frames_played >= expected {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(changed);
    assert_eq!(host.audio_stats().unwrap().total_frames_written, expected);
    host.close_tab(tab).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn lab_player_missing_resource() {
    let server = LoopbackServer::start();
    let stream = build_av_stream(&[YUV_RED, YUV_GREEN]);
    publish_av(
        &server,
        "/player.wasm",
        "/player.bao",
        "/player.idx",
        &stream,
    );
    server.routes.lock().unwrap().remove("/player.bao");
    let host = wasos_app::boot().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::http_loopback("localhost", Some(server.port())).unwrap())
        .unwrap();
    let session = host.tab_session(tab).unwrap();
    let loaded = host
        .navigate_and_load_wasm(
            session,
            server.addr,
            &format!("http://localhost:{}/player.wasm", server.port()),
            64,
            64,
            None,
            None,
        )
        .unwrap();
    let generation = host.nav_current(session).unwrap().unwrap().generation;
    assert_eq!(
        host.auto_mount_manifest(session, server.addr, &loaded.url, generation)
            .unwrap()
            .len(),
        1
    );
    let report = wait_for_error_frame(&host, session, loaded.instance, &mut 0);
    assert!(!report.gpu_submitted);
    assert_eq!(host.audio_stats().unwrap().total_frames_written, 0);
    host.close_tab(tab).unwrap();
    assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
    assert_eq!(host.blocks_async_stats().unwrap().reserved_bytes, 0);
}

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
mod mp4_fixture_tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use wasos_protocol::{MediaStreamState, VerifiedOrigin};

    static FIX_COUNTER: AtomicU64 = AtomicU64::new(0);
    // Serializa los ensayos que compilan/inspeccionan /proc/self/task/*/children.
    static CHILD_LOCK: Mutex<()> = Mutex::new(());

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .to_path_buf()
    }

    fn player_wasm_bytes() -> Vec<u8> {
        let path = repo_root().join("www/player.wasm");
        fs::read(&path)
            .unwrap_or_else(|e| panic!("falta {}: {e} (ejecuta ./dev wasm)", path.display()))
    }

    fn helper_binary() -> PathBuf {
        static BIN: OnceLock<PathBuf> = OnceLock::new();
        BIN.get_or_init(|| {
            let root = repo_root();
            let target_dir = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.join("target"));
            let bin = target_dir.join("wasos-media-helper");
            let st = std::process::Command::new("bash")
                .current_dir(&root)
                .arg("scripts/build-media-helper.sh")
                .status()
                .expect("ejecutar scripts/build-media-helper.sh");
            assert!(st.success(), "falló scripts/build-media-helper.sh");
            bin
        })
        .clone()
    }

    fn generate_med00_mp4(dir: &Path) -> PathBuf {
        let out = dir.join("muestra_med00.mp4");
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-t",
                "3",
                "-c:v",
                "libx264",
                "-threads:v",
                "2",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-ac",
                "2",
            ])
            .arg(&out)
            .status()
            .expect("ejecutar ffmpeg para muestra MED00");
        assert!(st.success(), "ffmpeg falló generando muestra MED00");
        out
    }

    fn live_children() -> Vec<u32> {
        let mut children = Vec::new();
        for entry in fs::read_dir("/proc/self/task").unwrap() {
            let path = entry.unwrap().path().join("children");
            let text = match fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => panic!("{e}"),
            };
            for pid in text.split_whitespace() {
                children.push(pid.parse().unwrap());
            }
        }
        children
    }

    #[test]
    fn local_mp4_fixture_playback() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-med05a-play-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();

        let loaded = host
            .load_local_wasm(session, origin, &wasm, 320, 180, None)
            .unwrap();
        let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

        let (pb_id, _src_tok) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .expect("abrir fixture MP4 de MED00");
        assert_eq!(host.media_stats().unwrap().active_helpers, 1);

        let mut first_img: Option<Vec<u8>> = None;
        let mut video_changed = false;
        let mut saw_first_frame = false;
        let mut time_ms = 0u64;
        let mut ended = false;

        for _ in 0..160 {
            time_ms += 16;
            let _ = host
                .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
                .unwrap();
            let info = host.media_playback_info(session, pb_id).unwrap();
            if !saw_first_frame && info.last_presented_pts_ms.is_some() {
                assert_eq!(info.last_presented_pts_ms, Some(0));
                saw_first_frame = true;
            }
            if info.last_presented_pts_ms.is_some() {
                let img = host.render_gpu_offscreen(session, 64, 36).unwrap();
                video_changed |= first_img.get_or_insert_with(|| img.clone()) != &img;
            }
            host.audio_drain_all(1_920).unwrap();
            if info.state == MediaStreamState::Ended {
                ended = true;
                break;
            }
        }

        let final_info = host.media_playback_info(session, pb_id).unwrap();
        assert!(saw_first_frame, "no se presentó el primer frame");
        assert!(
            video_changed,
            "la imagen decodificada no cambió durante la reproducción"
        );
        assert!(ended, "no alcanzó EOF: {final_info:?}");
        assert!(
            final_info.clock_ms >= 2_800,
            "reloj PCM insuficiente: {} ms",
            final_info.clock_ms
        );
        let astats = host.audio_stats().unwrap();
        assert!(
            astats.total_frames_written >= 140_000,
            "pocas muestras de audio escritas: {}",
            astats.total_frames_written
        );
        assert!(
            astats.total_frames_played >= 140_000,
            "pocas muestras de audio reproducidas: {}",
            astats.total_frames_played
        );
        assert!(final_info.video_bytes_copied > 0);
        assert!(final_info.audio_bytes_copied > 0);

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        assert_eq!(host.media_playback_stats().active_audio_streams, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn local_mp4_fixture_revoked() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med05a-rev-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        let host = wasos_app::boot().unwrap();
        let origin1 = VerifiedOrigin::local("player.wasm").unwrap();
        let origin2 = VerifiedOrigin::local("vecina.wasm").unwrap();
        let tab1 = host.open_tab(origin1.clone()).unwrap();
        let tab2 = host.open_tab(origin2.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let s2 = host.tab_session(tab2).unwrap();

        let app1 = host
            .load_local_wasm(s1, origin1, &wasm, 320, 180, None)
            .unwrap();
        // Pestaña vecina independiente (modo standalone sin fixture).
        let app2 = host
            .load_local_wasm(s2, origin2, &wasm, 160, 120, None)
            .unwrap();
        let nav1 = host.nav_current(s1).unwrap().unwrap().generation;

        let (pb1, src1) = host
            .media_open_mp4_fixture(s1, nav1, &mp4, &helper)
            .unwrap();

        for i in 1..=10u64 {
            let _ = host
                .step_abi_app(s1, app1.instance, 16, i * 16, Vec::new())
                .unwrap();
            let _ = host
                .step_abi_app(s2, app2.instance, 16, i * 16, Vec::new())
                .unwrap();
            host.audio_drain_all(1_920).unwrap();
        }
        let before = host.media_playback_info(s1, pb1).unwrap();
        assert!(before.frames_presented >= 2);
        let written_before = host.audio_stats().unwrap().total_frames_written;
        assert!(written_before > 0);

        // Revocar la concesión a mitad de reproducción.
        assert!(host.media_revoke_source(s1, src1));
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        // Tras revocar, cesan audio y vídeo en tab1 mientras tab2 sigue viva.
        for i in 11..=16u64 {
            let _ = host
                .step_abi_app(s1, app1.instance, 16, i * 16, Vec::new())
                .unwrap();
            let r2 = host
                .step_abi_app(s2, app2.instance, 16, i * 16, Vec::new())
                .unwrap();
            assert!(
                r2.presented.is_some(),
                "la pestaña vecina debe seguir presentando"
            );
        }
        assert_eq!(
            host.audio_stats().unwrap().total_frames_written,
            written_before
        );

        host.close_tab(tab1).unwrap();
        host.close_tab(tab2).unwrap();
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }
}
