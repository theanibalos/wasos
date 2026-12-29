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
    // M41 (PLY01): lista de reproducción por carpeta, modos de bucle y glifos A-Z (~25 KiB).
    assert!(PLAYER_WASM.len() < 32 * 1024);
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
        let _ = host.render_gpu_offscreen(sid1, 8, 8);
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
    use super::{AbiEvent, AbiEventKind, wait_for_error_frame};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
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
        generate_movie(dir, "testsrc2=size=1280x720:rate=30")
    }

    fn generate_movie(dir: &Path, source: &str) -> PathBuf {
        let out = dir.join("muestra_med00.mp4");
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                source,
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
    fn concurrent_egui_two_movies_and_music() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-perf04-mix-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_movie(&dir, "testsrc2=size=1920x1080:rate=30");
        let music = generate_mus01_m4a(&dir);
        let helper = helper_binary();
        let host = wasos_app::boot().unwrap();
        host.set_async_media_open(true);
        let mut players = Vec::new();
        for path in [&mp4, &mp4, &music] {
            let origin = VerifiedOrigin::local("player.wasm").unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let session = host.tab_session(tab).unwrap();
            let loaded = host
                .load_local_wasm(session, origin, &player_wasm_bytes(), 320, 180, None)
                .unwrap();
            let nav = host.nav_current(session).unwrap().unwrap().generation;
            let (pb, _) = host
                .media_open_mp4_fixture(session, nav, path, &helper)
                .unwrap();
            players.push((session, loaded.instance, pb));
        }
        let tab = host
            .open_tab(VerifiedOrigin::local("egui_demo.wasm").unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let active = host.tab_session(tab).unwrap();
        let scene = host
            .spawn_abi_app(
                active,
                include_bytes!("../../../www/egui_demo.wasm"),
                320,
                240,
            )
            .unwrap();
        let mut first = None;
        let mut changed = false;
        let mut ended = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        for turn in 1..=600u64 {
            assert!(std::time::Instant::now() < deadline);
            for &(s, app, _) in &players {
                host.step_abi_app(s, app, 16, turn * 16, Vec::new())
                    .unwrap();
                host.complete_gpu_session_inflight(s);
            }
            let report = host
                .step_abi_app(active, scene, 16, turn * 16, Vec::new())
                .unwrap();
            assert!(report.gpu_submitted);
            if turn % 10 == 1 {
                let pixels = host.render_gpu_offscreen(active, 320, 240).unwrap();
                changed |= first.get_or_insert_with(|| pixels.clone()) != &pixels;
            }
            host.complete_gpu_session_inflight(active);
            host.audio_drain_all(768).unwrap();
            let (s, _, pb) = players[2];
            let track = host.media_playback_info(s, pb).unwrap();
            if track.state == MediaStreamState::Ended {
                assert!(
                    track.clock_ms >= 1980,
                    "pista cortada a {} ms",
                    track.clock_ms
                );
                ended = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!(ended && changed);
        for &(s, _, pb) in &players[..2] {
            let info = host.media_playback_info(s, pb).unwrap();
            assert_eq!((info.width, info.height), (1920, 1080));
            assert_eq!(info.video_bytes_copied, 0);
            assert!(info.clock_ms >= 1500 && info.frames_dropped_late > 0);
        }
        assert!(host.remove_media());
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert!(live_children().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    fn exercise_concurrent_playback(revoke: bool) {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-perf04-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_media());
        host.install_media_with_limits(wasos_protocol::MediaLimits {
            max_decoders_total: 2,
            max_decoders_per_session: 1,
            ..Default::default()
        })
        .unwrap();
        host.set_async_media_open(true);
        let open = || {
            let origin = VerifiedOrigin::local("player.wasm").unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let s = host.tab_session(tab).unwrap();
            let app = host
                .load_local_wasm(s, origin, &wasm, 320, 180, None)
                .unwrap();
            let nav = host.nav_current(s).unwrap().unwrap().generation;
            let (id, token) = host.media_open_mp4_fixture(s, nav, &mp4, &helper).unwrap();
            (s, app.instance, id, token, tab)
        };
        let a = open();
        #[cfg(target_os = "linux")]
        if revoke {
            // Detener únicamente el auxiliar recién creado por este ensayo.
            let children = live_children();
            assert_eq!(children.len(), 1);
            let pid = children[0];
            assert_eq!(
                fs::read_link(format!("/proc/{pid}/exe")).unwrap(),
                helper.canonicalize().unwrap()
            );
            assert!(
                std::process::Command::new("kill")
                    .args(["-STOP", &pid.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let b = open();
        let started = std::time::Instant::now();
        for (s, app, id, _, _) in [a, b] {
            host.step_abi_app(s, app, 16, 16, Vec::new()).unwrap();
            // El primer turno solo despacha. Nunca espera al auxiliar para consumir el lote.
            assert_eq!(host.media_playback_info(s, id).unwrap().frames_presented, 0);
        }
        assert_eq!(host.media_stats().unwrap().active_helpers, 2);
        assert_eq!(
            host.media_open_helper_session(a.0),
            Err(wasos_protocol::MediaError::QuotaExceeded)
        );
        if revoke {
            assert!(!host.media_revoke_source(b.0, a.3));
            assert!(host.media_revoke_source(a.0, a.3));
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "se esperó al timeout del auxiliar"
            );
            assert!(host.media_playback_info(a.0, a.2).is_err());
            assert_eq!(host.media_stats().unwrap().active_helpers, 1);
            assert_eq!(
                host.media_open_helper_session(b.0),
                Err(wasos_protocol::MediaError::QuotaExceeded)
            );
        } else {
            host.media_playback_seek(a.0, a.2, 500).unwrap();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut now = 16;
        host.activate_tab(b.4).unwrap();
        loop {
            assert!(std::time::Instant::now() < deadline, "sin progreso A/V");
            now += 16;
            let mut ready = true;
            for (s, app, id, _, _) in [a, b] {
                if revoke && s == a.0 {
                    continue;
                }
                host.step_abi_app(s, app, 16, now, Vec::new()).unwrap();
                let info = host.media_playback_info(s, id).unwrap();
                if s == a.0 {
                    if now < 160 || host.media_playback_info(b.0, b.2).unwrap().frames_presented < 3
                    {
                        assert_eq!(info.video_bytes_copied, 0);
                    } else {
                        host.activate_tab(a.4).unwrap();
                        if let Some(pts) = info.last_presented_pts_ms {
                            assert!(pts >= 500);
                        }
                    }
                }

                assert!(info.pending_video_frames <= 4 && info.pending_audio_bytes <= 65536);
                ready &= info.frames_presented >= 3 && info.audio_bytes_copied > 0;
            }
            host.audio_drain_all(768).unwrap();
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if !revoke {
            assert!(host.media_revoke_source(a.0, a.3));
        }
        assert!(host.media_revoke_source(b.0, b.3));
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert!(live_children().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_playback_progress() {
        exercise_concurrent_playback(false);
    }

    #[test]
    fn concurrent_playback_revocation_attack() {
        exercise_concurrent_playback(true);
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
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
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
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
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

    #[test]
    fn local_mp4_playback() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med06-play-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(session, origin, &wasm, 320, 180, None)
            .unwrap();
        let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

        let (pb_id, _src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .unwrap();

        // 1. Arranque y reproducción inicial (resolución 1280x720).
        for i in 1..=12u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        let info = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!((info.width, info.height), (1280, 720));
        assert!(info.frames_presented >= 2);
        assert!(info.clock_ms > 0);
        assert_eq!(info.volume_pct, 100);

        // 2. Pausa y reanudación.
        host.media_playback_set_paused(session, pb_id, true)
            .unwrap();
        let paused_info = host.media_playback_info(session, pb_id).unwrap();
        assert!(paused_info.paused);
        let _ = host
            .step_abi_app(session, app.instance, 33, 500, Vec::new())
            .unwrap();
        let still_paused = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!(still_paused.frames_presented, paused_info.frames_presented);
        host.media_playback_set_paused(session, pb_id, false)
            .unwrap();

        // 3. Volumen (50% y 0% silencio) sin mutar estado de sesión ajena.
        host.media_playback_set_volume(session, pb_id, 50).unwrap();
        assert_eq!(
            host.media_playback_info(session, pb_id).unwrap().volume_pct,
            50
        );
        host.media_playback_set_volume(session, pb_id, 0).unwrap();
        assert_eq!(
            host.media_playback_info(session, pb_id).unwrap().volume_pct,
            0
        );
        host.media_playback_set_volume(session, pb_id, 100).unwrap();

        // 4. Búsqueda hacia adelante (1500 ms) y hacia atrás (0 ms).
        let gen_before = host.media_playback_info(session, pb_id).unwrap().generation;
        let gen_fwd = host.media_playback_seek(session, pb_id, 1_500).unwrap();
        assert!(gen_fwd.0 > gen_before.0);
        let after_fwd = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!(after_fwd.position_ms, 1_500);
        assert_eq!(after_fwd.last_presented_pts_ms, None);

        for i in 1..=8u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, 600 + i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        let fwd_playing = host.media_playback_info(session, pb_id).unwrap();
        assert!(fwd_playing.clock_ms >= 1_500);
        if let Some(pts) = fwd_playing.last_presented_pts_ms {
            assert!(pts >= 1_500, "frame previo tras seek adelante: pts={pts}");
        }

        let gen_back = host.media_playback_seek(session, pb_id, 0).unwrap();
        assert!(gen_back.0 > gen_fwd.0);
        let after_back = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!(after_back.position_ms, 0);
        assert_eq!(after_back.last_presented_pts_ms, None);
        for i in 1..=6u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, 950 + i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        let final_info = host.media_playback_info(session, pb_id).unwrap();
        assert!(final_info.frames_presented > 0);
        assert!(final_info.video_bytes_copied > 0);
        assert!(final_info.audio_bytes_copied > 0);
        let drift_ms = final_info
            .last_presented_pts_ms
            .map(|pts| final_info.clock_ms.abs_diff(pts))
            .unwrap_or(0);
        eprintln!(
            "MED06 metrics: {}x{} frames={} dropped={} drift_ms={} video_bytes={} audio_bytes={} clock_ms={}",
            final_info.width,
            final_info.height,
            final_info.frames_presented,
            final_info.frames_dropped_late,
            drift_ms,
            final_info.video_bytes_copied,
            final_info.audio_bytes_copied,
            final_info.clock_ms
        );

        // 5. Cierre limpio y liberación total.
        host.close_tab(tab).unwrap();
        let pstats = host.media_playback_stats();
        assert_eq!(pstats.active_playbacks, 0);
        assert_eq!(pstats.active_plane_textures, 0);
        assert_eq!(pstats.active_audio_streams, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn local_mp4_seek_close_attack() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med06-atk-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(session, origin, &wasm, 320, 180, None)
            .unwrap();
        let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

        let (pb_id, _src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .unwrap();

        for i in 1..=6u64 {
            let _ = host
                .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        let gen1 = host.media_playback_info(session, pb_id).unwrap().generation;

        // Seek adelante -> generación cambia; frame atrasado de gen1 debe rechazarse.
        let gen2 = host.media_playback_seek(session, pb_id, 1_000).unwrap();
        assert!(gen2.0 > gen1.0);
        let stale_audio = wasos_app::DecodedAudioFrame {
            meta: wasos_protocol::MediaAudioFrame {
                lease: wasos_protocol::MediaBufferLease::new(
                    wasos_protocol::MediaFrameLeaseId(99),
                    session,
                    wasos_protocol::MediaDecoderId(1),
                    gen1,
                    wasos_protocol::MediaTrackId(2),
                    32,
                )
                .unwrap(),
                format: wasos_protocol::AudioFormat::new(
                    48_000,
                    2,
                    wasos_protocol::AudioSampleFormat::PcmF32,
                )
                .unwrap(),
                frame_count: 4,
                offset_bytes: 0,
                byte_len: 32,
                pts: 100,
                pts_ms: 100,
                duration_ticks: 21,
            },
            data: vec![0u8; 32],
        };
        assert_eq!(
            host.media_playback_submit_audio(session, pb_id, gen1, nav_gen, stale_audio),
            Err(wasos_protocol::MediaError::StaleGeneration)
        );
        assert!(
            host.media_playback_info(session, pb_id)
                .unwrap()
                .stale_outputs_rejected
                >= 1
        );

        // Seek adicional justo antes de cerrar la pestaña.
        let gen3 = host.media_playback_seek(session, pb_id, 2_000).unwrap();
        assert!(gen3.0 > gen2.0);
        host.close_tab(tab).unwrap();

        let pstats = host.media_playback_stats();
        assert_eq!(pstats.active_playbacks, 0);
        assert_eq!(pstats.active_plane_textures, 0);
        assert_eq!(pstats.active_audio_streams, 0);
        assert_eq!(pstats.pending_video_frames, 0);
        assert_eq!(pstats.pending_audio_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn generate_mus01_m4a(dir: &Path) -> PathBuf {
        let out = dir.join("muestra_mus01.m4a");
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-t",
                "2",
                "-c:a",
                "aac",
                "-ac",
                "2",
            ])
            .arg(&out)
            .status()
            .expect("ejecutar ffmpeg para muestra MUS01");
        assert!(st.success(), "ffmpeg falló al generar muestra MUS01");
        out
    }

    #[test]
    fn local_audio_only_playback() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-mus01-play-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let m4a = generate_mus01_m4a(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        for without_gpu in [false, true] {
            let host = wasos_app::boot().unwrap();
            if without_gpu {
                host.remove_gpu();
                assert!(!host.has_gpu_backend());
            }
            let origin = VerifiedOrigin::local("player.wasm").unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let session = host.tab_session(tab).unwrap();
            let app = host
                .load_local_wasm(session, origin, &wasm, 320, 180, None)
                .unwrap();
            let nav_gen = host.nav_current(session).unwrap().unwrap().generation;

            let (pb_id, _src) = host
                .media_open_mp4_fixture(session, nav_gen, &m4a, &helper)
                .unwrap();

            let initial = host.media_playback_info(session, pb_id).unwrap();
            assert_eq!((initial.width, initial.height), (0, 0));
            assert_eq!(host.media_playback_stats().active_plane_textures, 0);
            if !without_gpu {
                assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
            }

            // 1. Reproducción inicial: audio avanza sin texturas.
            let mut saw_playing = false;
            for i in 1..=10u64 {
                let _ = host
                    .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                    .unwrap();
                host.audio_drain_all(1_600).unwrap();
                let cur = host.media_playback_info(session, pb_id).unwrap();
                if cur.state == MediaStreamState::Playing {
                    saw_playing = true;
                }
            }
            let playing = host.media_playback_info(session, pb_id).unwrap();
            assert!(
                saw_playing,
                "audio-only no pasó a Playing (without_gpu={without_gpu}): {playing:?}"
            );
            assert!(playing.audio_bytes_copied > 0);
            assert!(playing.clock_ms > 0);
            assert_eq!(playing.frames_presented, 0);
            assert_eq!(host.media_playback_stats().active_plane_textures, 0);
            if !without_gpu {
                assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
            }

            // 2. Pausa: corta stream de audio y no escribe más muestras.
            host.media_playback_set_paused(session, pb_id, true)
                .unwrap();
            assert_eq!(host.audio_stats().unwrap().active_streams, 0);
            let written_paused = host.audio_stats().unwrap().total_frames_written;
            for i in 11..=14u64 {
                let _ = host
                    .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                    .unwrap();
                host.audio_drain_all(1_600).unwrap();
            }
            assert_eq!(
                host.audio_stats().unwrap().total_frames_written,
                written_paused
            );

            // 3. Reanudación hasta EOF.
            host.media_playback_set_paused(session, pb_id, false)
                .unwrap();
            let mut ended = false;
            for i in 15..=220u64 {
                let _ = host
                    .step_abi_app(session, app.instance, 33, i * 33, Vec::new())
                    .unwrap();
                host.audio_drain_all(1_600).unwrap();
                let cur = host.media_playback_info(session, pb_id).unwrap();
                if cur.state == MediaStreamState::Ended {
                    ended = true;
                    break;
                }
            }
            let final_info = host.media_playback_info(session, pb_id).unwrap();
            assert!(
                ended,
                "audio-only no alcanzó EOF (without_gpu={without_gpu}): {final_info:?}"
            );
            // Drenar cualquier cola residual ya escrita en el anillo de audio.
            for _ in 0..40 {
                let _ = host.media_playback_tick(session, pb_id);
                host.audio_drain_all(1_600).unwrap();
            }
            let drained_info = host.media_playback_info(session, pb_id).unwrap();
            assert!(
                drained_info.clock_ms >= 1_800,
                "reloj PCM insuficiente (without_gpu={without_gpu}): {} ms (eof={})",
                drained_info.clock_ms,
                final_info.clock_ms
            );
            assert_eq!(host.media_playback_stats().active_plane_textures, 0);
            let astats = host.audio_stats().unwrap();
            assert!(
                astats.total_frames_written >= 85_000,
                "pocas muestras escritas: {}",
                astats.total_frames_written
            );
            assert!(
                astats.total_frames_played >= 85_000,
                "pocas muestras reproducidas: {}",
                astats.total_frames_played
            );

            // 4. Cierre limpio.
            host.close_tab(tab).unwrap();
            let pstats = host.media_playback_stats();
            assert_eq!(pstats.active_playbacks, 0);
            assert_eq!(pstats.active_plane_textures, 0);
            assert_eq!(pstats.active_audio_streams, 0);
            assert_eq!(host.audio_stats().unwrap().active_streams, 0);
            if !without_gpu {
                assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
            }
            assert_eq!(host.media_stats().unwrap().active_helpers, 0);

            host.shutdown();
        }
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn local_audio_only_revoked() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-mus01-rev-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let m4a = generate_mus01_m4a(&dir);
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
        let app2 = host
            .load_local_wasm(s2, origin2, &wasm, 160, 120, None)
            .unwrap();
        let nav1 = host.nav_current(s1).unwrap().unwrap().generation;

        let (pb1, src1) = host
            .media_open_mp4_fixture(s1, nav1, &m4a, &helper)
            .unwrap();

        for i in 1..=8u64 {
            let _ = host
                .step_abi_app(s1, app1.instance, 33, i * 33, Vec::new())
                .unwrap();
            let _ = host
                .step_abi_app(s2, app2.instance, 33, i * 33, Vec::new())
                .unwrap();
            host.audio_drain_all(1_600).unwrap();
        }
        let before = host.media_playback_info(s1, pb1).unwrap();
        assert!(before.audio_bytes_copied > 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        let written_before = host.audio_stats().unwrap().total_frames_written;
        assert!(written_before > 0);

        // Revocar la concesión corta el flujo inmediatamente sin afectar tab2.
        assert!(host.media_revoke_source(s1, src1));
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_audio_streams, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

        for i in 9..=14u64 {
            let _ = host
                .step_abi_app(s1, app1.instance, 33, i * 33, Vec::new())
                .unwrap();
            let r2 = host
                .step_abi_app(s2, app2.instance, 33, i * 33, Vec::new())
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

    #[test]
    fn local_picked_media_playback() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-player-pick-play-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let _mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        let host = wasos_app::boot().unwrap();
        host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
            .unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let loaded = host
            .load_local_wasm(session, origin, &wasm, 480, 270, None)
            .unwrap();

        // Primer frame: `player.wasm` pasa de `PHASE_INIT` a `PHASE_STANDALONE`.
        let mut time_ms = 16u64;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
            .unwrap();

        // Encola un MP4 local elegido por el usuario (sin --media-fixture ni Nginx).
        host.queue_picked_file(
            session,
            &dir,
            "muestra_med00.mp4",
            wasos_protocol::FileRights::Read,
        )
        .unwrap();

        // Pulsa 'o' para abrir el selector y lanzar la reproducción.
        let open_ev = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: b'o' as u32,
            b: 0,
            c: 0,
        };
        time_ms += 16;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, time_ms, vec![open_ev])
            .unwrap();

        assert_eq!(host.media_stats().unwrap().active_helpers, 1);
        assert_eq!(host.media_playback_stats().active_playbacks, 1);

        let mut first_img: Option<Vec<u8>> = None;
        let mut video_changed = false;
        let mut saw_frames = false;
        let mut reached_eof = false;

        for _ in 0..200 {
            time_ms += 16;
            let _ = host
                .step_abi_app(session, loaded.instance, 16, time_ms, Vec::new())
                .unwrap();
            let stats = host.media_playback_stats();
            if stats.frames_presented > 0 {
                saw_frames = true;
                let img = host.render_gpu_offscreen(session, 64, 36).unwrap();
                video_changed |= first_img.get_or_insert_with(|| img.clone()) != &img;
            }
            host.audio_drain_all(1_920).unwrap();
            if stats.active_playbacks == 1
                && host.audio_stats().unwrap().total_frames_played >= 130_000
                && saw_frames
                && video_changed
            {
                reached_eof = true;
                break;
            }
        }

        assert!(saw_frames, "no se presentó ningún frame del MP4 elegido");
        assert!(
            video_changed,
            "la imagen decodificada no cambió durante la reproducción del MP4 elegido"
        );
        assert!(
            reached_eof,
            "no se reprodujo audio suficiente (played={})",
            host.audio_stats().unwrap().total_frames_played
        );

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
    fn local_picked_media_denied_and_revoked() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-player-pick-deny-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bad_file = dir.join("not_media.mp4");
        fs::write(&bad_file, b"esto no es un archivo multimedia").unwrap();
        let _good_mp4 = generate_med00_mp4(&dir);
        let helper = helper_binary();
        let wasm = player_wasm_bytes();

        // (a) Un FileHandle de solo escritura pasado a media_open es rechazado con 0 helpers.
        let write_only_wasm = wat::parse_str(
            r#"(module
                (import "wasos_v0" "input_poll" (func $input (param i32) (result i32)))
                (import "wasos_v0" "fs_pick_open" (func $pick (param i32) (result i64)))
                (import "wasos_v0" "media_open" (func $mopen (param i64) (result i64)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (if (i32.eq (call $input (i32.const 0)) (i32.const 1))
                        (then
                            (local.set 0 (i32.wrap_i64 (call $pick (i32.const 1))))
                            (if (i32.gt_s (local.get 0) (i32.const 0))
                                (then
                                    (if (i64.gt_s (call $mopen (i64.extend_i32_s (local.get 0))) (i64.const 0))
                                        (then unreachable))))))))"#,
        )
        .unwrap();

        let host = wasos_app::boot().unwrap();
        host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
            .unwrap();
        let origin_wo = VerifiedOrigin::local("wo.wasm").unwrap();
        let tab_wo = host.open_tab(origin_wo.clone()).unwrap();
        let s_wo = host.tab_session(tab_wo).unwrap();
        let app_wo = host
            .load_local_wasm(s_wo, origin_wo, &write_only_wasm, 64, 64, None)
            .unwrap();
        host.queue_picked_file(
            s_wo,
            &dir,
            "not_media.mp4",
            wasos_protocol::FileRights::Write,
        )
        .unwrap();
        let _ = host
            .step_abi_app(
                s_wo,
                app_wo.instance,
                16,
                16,
                vec![AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'o' as u32,
                    b: 0,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        host.close_tab(tab_wo).unwrap();

        // (b) En player.wasm, elegir un archivo corrupto muestra pantalla de error roja
        //     sin dejar helpers activos, y permite recuperarse eligiendo un MP4 válido.
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let loaded = host
            .load_local_wasm(session, origin, &wasm, 480, 270, None)
            .unwrap();

        // Primer frame: `player.wasm` pasa de `PHASE_INIT` a `PHASE_STANDALONE`.
        let mut t = 16u64;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();

        host.queue_picked_file(
            session,
            &dir,
            "not_media.mp4",
            wasos_protocol::FileRights::Read,
        )
        .unwrap();
        t += 16;
        let _ = host
            .step_abi_app(
                session,
                loaded.instance,
                16,
                t,
                vec![AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'o' as u32,
                    b: 0,
                    c: 0,
                }],
            )
            .unwrap();
        let _ = wait_for_error_frame(&host, session, loaded.instance, &mut t);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        // Recuperación: pulsar 'o' con un MP4 válido encolado.
        host.queue_picked_file(
            session,
            &dir,
            "muestra_med00.mp4",
            wasos_protocol::FileRights::Read,
        )
        .unwrap();
        t += 16;
        let _ = host
            .step_abi_app(
                session,
                loaded.instance,
                16,
                t,
                vec![AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'o' as u32,
                    b: 0,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(host.media_stats().unwrap().active_helpers, 1);

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn generate_tone_m4a(dir: &Path, name: &str, freq_hz: u32, duration_s: &str) -> PathBuf {
        let out = dir.join(name);
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={freq_hz}:duration={duration_s}"),
                "-c:a",
                "aac",
                "-ar",
                "48000",
                "-ac",
                "2",
            ])
            .arg(&out)
            .status()
            .expect("ffmpeg requerido para generar pista M4A de prueba");
        assert!(st.success(), "ffmpeg falló generando {name}");
        out
    }

    #[test]
    fn player_playlist_folder_and_loop_modes() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-ply01-ok-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let _ = generate_tone_m4a(&dir, "01_a.m4a", 440, "0.4");
        let _ = generate_tone_m4a(&dir, "02_b.m4a", 660, "0.4");
        fs::write(dir.join("notas.txt"), b"ignorar").unwrap();

        let helper = helper_binary();
        let wasm = player_wasm_bytes();
        let host = wasos_app::boot().unwrap();
        host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
            .unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let _ = host.focus_session(session).unwrap();
        let loaded = host
            .load_local_wasm(session, origin, &wasm, 480, 270, None)
            .unwrap();

        let mut t = 16u64;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();

        host.queue_picked_dir(session, &dir, wasos_protocol::FileRights::Read)
            .unwrap();
        let key = |ch: u8| AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: ch as u32,
            b: 0,
            c: 0,
        };
        t += 16;
        let r_open = host
            .step_abi_app(session, loaded.instance, 16, t, vec![key(b'f')])
            .unwrap();
        assert!(
            r_open.logs.iter().any(|l| l == "player_playlist_loaded"),
            "logs={:?}",
            r_open.logs
        );
        assert_eq!(host.fs_active_dir_grants().unwrap(), 1);
        assert_eq!(host.media_playback_stats().active_playbacks, 1);

        let mut saw_next = false;
        let mut saw_loop_one = false;
        let mut saw_loop_all = false;

        // 1. Reproducir pista 0 hasta EOF -> transición automática a pista 1.
        for _ in 0..220 {
            t += 16;
            let r = host
                .step_abi_app(session, loaded.instance, 16, t, Vec::new())
                .unwrap();
            let _ = host.audio_drain_all(1_920);
            if r.logs.iter().any(|l| l == "player_playlist_next") {
                saw_next = true;
                break;
            }
        }
        assert!(saw_next, "no avanzó automáticamente a la pista 1");

        // 2. Activar bucle de una canción ('r' -> LOOP_ONE) y esperar EOF -> repite pista 1.
        t += 16;
        let r_m1 = host
            .step_abi_app(session, loaded.instance, 16, t, vec![key(b'r')])
            .unwrap();
        assert!(
            r_m1.logs.iter().any(|l| l == "player_loop_mode_one"),
            "logs={:?}",
            r_m1.logs
        );
        for _ in 0..220 {
            t += 16;
            let r = host
                .step_abi_app(session, loaded.instance, 16, t, Vec::new())
                .unwrap();
            let _ = host.audio_drain_all(1_920);
            if r.logs.iter().any(|l| l == "player_loop_one") {
                saw_loop_one = true;
                break;
            }
        }
        assert!(saw_loop_one, "no repitió la pista actual en LOOP_ONE");

        // 3. Activar bucle de lista ('r' -> LOOP_ALL) y esperar EOF -> vuelve a pista 0.
        t += 16;
        let r_m2 = host
            .step_abi_app(session, loaded.instance, 16, t, vec![key(b'r')])
            .unwrap();
        assert!(
            r_m2.logs.iter().any(|l| l == "player_loop_mode_all"),
            "logs={:?}",
            r_m2.logs
        );
        for _ in 0..220 {
            t += 16;
            let r = host
                .step_abi_app(session, loaded.instance, 16, t, Vec::new())
                .unwrap();
            let _ = host.audio_drain_all(1_920);
            if r.logs.iter().any(|l| l == "player_loop_all") {
                saw_loop_all = true;
                break;
            }
        }
        assert!(saw_loop_all, "no volvió a la pista 0 en LOOP_ALL");

        // 4. Navegación manual siguiente ('n') y anterior ('b').
        t += 16;
        let r_n = host
            .step_abi_app(session, loaded.instance, 16, t, vec![key(b'n')])
            .unwrap();
        assert!(
            r_n.logs.iter().any(|l| l == "player_playlist_track"),
            "logs={:?}",
            r_n.logs
        );
        t += 16;
        let r_b = host
            .step_abi_app(session, loaded.instance, 16, t, vec![key(b'b')])
            .unwrap();
        assert!(
            r_b.logs.iter().any(|l| l == "player_playlist_track"),
            "logs={:?}",
            r_b.logs
        );

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn player_playlist_folder_security_attack() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-ply01-atk-{}-{n}", std::process::id()));
        let outside =
            std::env::temp_dir().join(format!("wasos-ply01-out-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let secret = generate_tone_m4a(&outside, "secret.m4a", 520, "0.3");
        fs::write(dir.join("01_corrupt.mp3"), b"NO-ES-AUDIO-VALIDO").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, dir.join("00_sym.m4a")).unwrap();
            fs::hard_link(&secret, dir.join("00_hard.m4a")).unwrap();
        }

        let helper = helper_binary();
        let wasm = player_wasm_bytes();
        let host = wasos_app::boot().unwrap();
        host.configure_media_helper(helper, Duration::from_secs(10), 2 * 1024 * 1024)
            .unwrap();
        let origin = VerifiedOrigin::local("player.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let _ = host.focus_session(session).unwrap();
        let loaded = host
            .load_local_wasm(session, origin, &wasm, 480, 270, None)
            .unwrap();

        let mut t = 16u64;
        let _ = host
            .step_abi_app(session, loaded.instance, 16, t, Vec::new())
            .unwrap();

        // Con gesto real: solo se carga `01_corrupt.mp3` (symlink y hardlink omitidos).
        host.queue_picked_dir(session, &dir, wasos_protocol::FileRights::Read)
            .unwrap();
        t += 16;
        let r_open = host
            .step_abi_app(
                session,
                loaded.instance,
                16,
                t,
                vec![AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'f' as u32,
                    b: 0,
                    c: 0,
                }],
            )
            .unwrap();
        assert!(
            r_open.logs.iter().any(|l| l == "player_playlist_loaded"),
            "logs={:?}",
            r_open.logs
        );
        let _ = wait_for_error_frame(&host, session, loaded.instance, &mut t);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        host.close_tab(tab).unwrap();
        assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
        assert!(live_children().is_empty());
    }

    fn generate_solid_mp4(dir: &Path, name: &str, color: &str) -> PathBuf {
        let out = dir.join(name);
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s=64x64:r=25"),
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-threads:v",
                "1",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-an",
            ])
            .arg(&out)
            .status()
            .expect("ejecutar ffmpeg para MP4 sólido");
        assert!(st.success(), "ffmpeg falló generando {name}");
        out
    }

    #[test]
    fn multi_video_gpu_planes_independent_layout() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-multi-video-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4_red = generate_solid_mp4(&dir, "red.mp4", "red");
        let mp4_blue = generate_solid_mp4(&dir, "blue.mp4", "blue");
        let helper = helper_binary();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("multi.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin.clone(),
                wasos_protocol::AppRoute::parse("/multi.wasm").unwrap(),
            )
            .unwrap()
            .generation;

        let (pb1, src1) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4_red, &helper)
            .unwrap();
        let (pb2, src2) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4_blue, &helper)
            .unwrap();

        let wgsl = "@group(0)@binding(0)var y:texture_2d<f32>;@group(0)@binding(1)var u:texture_2d<f32>;@group(0)@binding(2)var v:texture_2d<f32>;@group(0)@binding(3)var s:sampler;struct O{@builtin(position)p:vec4f,@location(0)t:vec2f}@vertex fn vs_main(@location(0)p:vec3f,@location(1)t:vec3f)->O{return O(vec4f(p,1.),t.xy);}@fragment fn fs_main(i:O)->@location(0)vec4f{let l=textureSample(y,s,i.t).r;let cb=textureSample(u,s,i.t).r-0.5;let cr=textureSample(v,s,i.t).r-0.5;return vec4f(l+1.402*cr,l-0.344136*cb-0.714136*cr,l+1.772*cb,1.);}";
        let enc_verts = |x0: f32, x1: f32| -> String {
            [
                [x0, -1.0, 0.0, 0.0, 1.0, 0.0],
                [x1, -1.0, 0.0, 1.0, 1.0, 0.0],
                [x0, 1.0, 0.0, 0.0, 0.0, 0.0],
                [x1, -1.0, 0.0, 1.0, 1.0, 0.0],
                [x1, 1.0, 0.0, 1.0, 0.0, 0.0],
                [x0, 1.0, 0.0, 0.0, 0.0, 0.0],
            ]
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .map(|b| format!("\\{b:02x}"))
            .collect()
        };
        let left_verts = enc_verts(-1.0, 0.0);
        let right_verts = enc_verts(0.0, 1.0);

        let wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v0" "media_open" (func $mopen (param i64) (result i64)))
            (import "wasos_v0" "media_video_planes" (func $mplanes (param i64 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_texture_pipeline" (func $pipe (param i32 i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            ;; memory layout:
            ;; 0..20   planes1, 32..52 planes2
            ;; 64..208 left_verts (144B), 208..352 right_verts (144B)
            ;; 352..415 cmd buffer (63B)
            ;; 512..   wgsl
            (global $mh1 (mut i64) (i64.const 0))
            (global $mh2 (mut i64) (i64.const 0))
            (global $p1 (mut i32) (i32.const 0))
            (global $p2 (mut i32) (i32.const 0))
            (global $v1 (mut i32) (i32.const 0))
            (global $v2 (mut i32) (i32.const 0))
            (data (i32.const 64) "{left_verts}")
            (data (i32.const 208) "{right_verts}")
            (data (i32.const 512) "{wgsl}")
            (func $ok (param i32) (if (local.get 0) (then unreachable)))
            (func (export "wasos_init") (param i32 i32)
                (local $sh i32)
                (global.set $mh1 (call $mopen (i64.const {src1})))
                (global.set $mh2 (call $mopen (i64.const {src2})))
                (if (i64.le_s (global.get $mh1) (i64.const 0)) (then unreachable))
                (if (i64.le_s (global.get $mh2) (i64.const 0)) (then unreachable))
                (call $ok (call $mplanes (global.get $mh1) (i32.const 0) (i32.const 20)))
                (call $ok (call $mplanes (global.get $mh2) (i32.const 32) (i32.const 20)))
                (local.set $sh (call $shader (i32.const 512) (i32.const {wgsl_len})))
                (global.set $p1 (call $pipe (local.get $sh) (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 3)))
                (global.set $p2 (call $pipe (local.get $sh) (i32.const 1) (i32.const 0) (i32.const 32) (i32.const 3)))
                (global.set $v1 (call $buf (i32.const 1) (i32.const 144)))
                (global.set $v2 (call $buf (i32.const 1) (i32.const 144)))
                (call $ok (call $wbuf (global.get $v1) (i32.const 0) (i32.const 64) (i32.const 144)))
                (call $ok (call $wbuf (global.get $v2) (i32.const 0) (i32.const 208) (i32.const 144)))
                ;; Build 63-byte command buffer at 352
                (i32.store (i32.const 349) (i32.const 0x01003f82))
                (f32.store (i32.const 365) (f32.const 1.0))
                (i32.store8 (i32.const 369) (i32.const 2))
                (i32.store (i32.const 370) (global.get $p1))
                (i32.store8 (i32.const 374) (i32.const 3))
                (i32.store (i32.const 375) (i32.const 0))
                (i32.store (i32.const 379) (global.get $v1))
                (i32.store8 (i32.const 383) (i32.const 6))
                (i32.store (i32.const 384) (i32.const 0x01000006))
                (i32.store (i32.const 388) (i32.const 0))
                (i32.store8 (i32.const 392) (i32.const 2))
                (i32.store (i32.const 393) (global.get $p2))
                (i32.store8 (i32.const 397) (i32.const 3))
                (i32.store (i32.const 398) (i32.const 0))
                (i32.store (i32.const 402) (global.get $v2))
                (i32.store8 (i32.const 406) (i32.const 6))
                (i32.store (i32.const 407) (i32.const 0x01000006))
                (i32.store (i32.const 411) (i32.const 0)))
            (func (export "wasos_frame") (param i32)
                (call $ok (call $submit (i32.const 349) (i32.const 66)))))"#,
            wgsl_len = wgsl.len()
        ))
        .unwrap();

        let app = host.spawn_abi_app(session, &wasm, 64, 32).unwrap();
        let mut ready = false;
        for i in 1..=30u64 {
            let rep = host
                .step_abi_app(session, app, 40, i * 40, Vec::new())
                .unwrap();
            assert!(rep.gpu_submitted);
            let i1 = host.media_playback_info(session, pb1).unwrap();
            let i2 = host.media_playback_info(session, pb2).unwrap();
            if i1.frames_presented > 0 && i2.frames_presented > 0 {
                ready = true;
                break;
            }
        }
        assert!(ready, "ambos vídeos deben presentar al menos 1 frame");
        assert!(
            !host.media_has_active_gpu_playback(session),
            "el host no debe auto-presentar vídeos gestionados por el guest"
        );

        let img = host.render_gpu_offscreen(session, 64, 32).unwrap();
        let left = (16 * 64 + 16) * 4;
        let right = (16 * 64 + 48) * 4;
        assert!(
            img[left] > 180 && img[left + 2] < 60,
            "mitad izquierda debería ser roja: {:?}",
            &img[left..left + 4]
        );
        assert!(
            img[right + 2] > 180 && img[right] < 60,
            "mitad derecha debería ser azul: {:?}",
            &img[right..right + 4]
        );

        host.close_tab(tab).unwrap();
        let pstats = host.media_playback_stats();
        assert_eq!(pstats.active_playbacks, 0);
        assert_eq!(pstats.active_plane_textures, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn media_video_planes_readonly_and_ownership_attack() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-planes-attack-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
        let helper = helper_binary();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("attack.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin.clone(),
                wasos_protocol::AppRoute::parse("/attack.wasm").unwrap(),
            )
            .unwrap()
            .generation;

        let (_pb, src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .unwrap();

        let wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v0" "media_open" (func $mopen (param i64) (result i64)))
            (import "wasos_v0" "media_video_planes" (func $mplanes (param i64 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_destroy" (func $gdestroy (param i32) (result i32)))
            (import "wasos_v0" "gpu_write_texture" (func $gwrite (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
            (func (export "wasos_init") (param i32 i32)
                (local $mh i64)
                (local $y i32)
                (local.set $mh (call $mopen (i64.const {src})))
                (if (i64.le_s (local.get $mh) (i64.const 0)) (then unreachable))
                (call $expect (call $mplanes (local.get $mh) (i32.const 16) (i32.const 20)) (i32.const 0))
                (local.set $y (i32.load (i32.const 16)))
                ;; Planos de vídeo son de solo lectura: ni destruir ni sobrescribir.
                (call $expect (call $gdestroy (local.get $y)) (i32.const -1))
                (call $expect (call $gwrite (local.get $y) (i32.const 64) (i32.const 64) (i32.const 64)) (i32.const -1))
                ;; Handle ajeno/inexistente -> BAD_HANDLE (-3).
                (call $expect (call $mplanes (i64.const 999999) (i32.const 16) (i32.const 20)) (i32.const -3))
                ;; Puntero fuera de memoria -> OOB (-2).
                (call $expect (call $mplanes (local.get $mh) (i32.const 0x7fff0000) (i32.const 20)) (i32.const -2))
                ;; Buffer insuficiente -> INVALID_ARG (-1).
                (call $expect (call $mplanes (local.get $mh) (i32.const 16) (i32.const 12)) (i32.const -1)))
            (func (export "wasos_frame") (param i32)))"#
        ))
        .unwrap();

        let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
        let _ = host.step_abi_app(session, app, 16, 16, Vec::new()).unwrap();
        assert!(!host.media_has_active_gpu_playback(session));

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn build_gateway_guest(package: &str) -> Vec<u8> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = root.join("target/gateway-guest");
        let status = std::process::Command::new(env!("CARGO"))
            .current_dir(&root)
            .args([
                "build",
                "--locked",
                "--manifest-path",
                "sdk/wgpu-wasos/Cargo.toml",
                "-p",
                package,
                "--target",
                "wasm32-unknown-unknown",
                "--release",
                "--target-dir",
            ])
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        fs::read(
            target
                .join("wasm32-unknown-unknown/release")
                .join(format!("{}.wasm", package.replace('-', "_"))),
        )
        .unwrap()
    }

    #[test]
    fn gw07_video_extension_overlay() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-gw07-ok-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
        let helper = helper_binary();
        let wasm = build_gateway_guest("gateway-video");

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("gw07.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin,
                wasos_protocol::AppRoute::parse("/gw07.wasm").unwrap(),
            )
            .unwrap()
            .generation;
        let (_pb, src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .unwrap();

        let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
        let ev = wasos_protocol::AbiEvent {
            kind: wasos_protocol::AbiEventKind::MouseDown,
            a: src as u32,
            b: 0,
            c: 1,
        };
        let rep = host.step_abi_app(session, app, 16, 16, vec![ev]).unwrap();
        assert!(rep.gpu_submitted);
        let px = host.render_gpu_offscreen(session, 64, 64).unwrap();
        // Esquina inferior izquierda: vídeo rojo. Esquina superior derecha: overlay azul.
        let vid = &px[(48 * 64 + 16) * 4..][..4];
        let ovl = &px[(8 * 64 + 56) * 4..][..4];
        assert!(vid[0] > 180 && vid[2] < 80, "video pixel={vid:?}");
        assert!(ovl[2] > 200 && ovl[0] < 40, "overlay pixel={ovl:?}");

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn gw07_video_plane_attack() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-gw07-atk-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
        let helper = helper_binary();
        let wasm = build_gateway_guest("gateway-video");

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("gw07atk.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin,
                wasos_protocol::AppRoute::parse("/gw07atk.wasm").unwrap(),
            )
            .unwrap()
            .generation;
        let (_pb, src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
            .unwrap();

        let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
        let ev = wasos_protocol::AbiEvent {
            kind: wasos_protocol::AbiEventKind::MouseDown,
            a: src as u32,
            b: 1,
            c: 1,
        };
        let rep = host.step_abi_app(session, app, 16, 16, vec![ev]).unwrap();
        assert!(!rep.gpu_submitted);

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn ffmpeg_has_encoder(name: &str) -> bool {
        let Ok(out) = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output()
        else {
            return false;
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.split_whitespace().nth(1) == Some(name))
    }

    fn generate_video_mp4(
        dir: &Path,
        name: &str,
        width: u32,
        height: u32,
        fps: u32,
        secs: &str,
        vcodec: &str,
        with_audio: bool,
    ) -> PathBuf {
        let out = dir.join(name);
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=blue:s={width}x{height}:r={fps}"),
        ]);
        if with_audio {
            cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
        }
        cmd.args(["-t", secs, "-c:v", vcodec, "-pix_fmt", "yuv420p"]);
        if vcodec == "libx264" || vcodec == "libx265" {
            cmd.args(["-preset", "ultrafast"]);
        } else if vcodec == "libaom-av1" {
            cmd.args(["-cpu-used", "8", "-row-mt", "1", "-crf", "40"]);
        } else if vcodec == "libsvtav1" {
            cmd.args(["-preset", "12"]);
        }
        if with_audio {
            cmd.args(["-c:a", "aac", "-ac", "2"]);
        } else {
            cmd.arg("-an");
        }
        cmd.arg(&out);
        let st = cmd.status().expect("ejecutar ffmpeg para muestra MED08");
        assert!(st.success(), "ffmpeg falló generando {name}");
        out
    }

    #[test]
    fn media_4k_playback() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-4k-pb-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let helper = helper_binary();
        let mp4_4k = generate_video_mp4(&dir, "sample_4k.mp4", 3840, 2160, 6, "1", "libx264", true);

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("player4k.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin,
                wasos_protocol::AppRoute::parse("/player4k.wasm").unwrap(),
            )
            .unwrap()
            .generation;

        let app_wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        )
        .unwrap();
        let app = host.spawn_abi_app(session, &app_wasm, 64, 36).unwrap();

        let (pb_id, _src) = host
            .media_open_mp4_fixture(session, nav_gen, &mp4_4k, &helper)
            .unwrap();
        let info = host.media_playback_info(session, pb_id).unwrap();
        assert_eq!(info.width, 3840);
        assert_eq!(info.height, 2160);
        assert!(info.plane_handles.is_some());
        let frame_bytes_4k = (3840 * 2160 * 3 / 2) as u64;
        assert!(host.gpu_stats().unwrap().total_vram_bytes >= frame_bytes_4k as usize);

        let mut presented = false;
        let mut last = info;
        let mut time_ms = 0u64;
        for _ in 0..40 {
            time_ms += 40;
            let _ = host
                .step_abi_app(session, app, 40, time_ms, Vec::new())
                .unwrap();
            let _ = host.audio_drain_all(1_920);
            last = host.media_playback_info(session, pb_id).unwrap();
            if last.frames_presented > 0 && last.audio_bytes_copied > 0 && last.clock_ms > 0 {
                presented = true;
                break;
            }
        }
        assert!(
            presented,
            "4K debe presentar frames sincronizados con audio: {last:?}"
        );
        assert!(last.last_presented_pts_ms.is_some());
        assert!(last.video_bytes_copied >= frame_bytes_4k);

        host.close_tab(tab).unwrap();
        let pstats = host.media_playback_stats();
        assert_eq!(pstats.active_playbacks, 0);
        assert_eq!(pstats.active_plane_textures, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);

        // Si el entorno tiene libx265 / AV1, verificar probe + decodificación de 1 frame.
        let mut extra_codecs: Vec<(&str, &str, wasos_protocol::MediaCodec)> = Vec::new();
        if ffmpeg_has_encoder("libx265") {
            extra_codecs.push((
                "sample_hevc.mp4",
                "libx265",
                wasos_protocol::MediaCodec::Hevc,
            ));
        }
        if ffmpeg_has_encoder("libsvtav1") {
            extra_codecs.push((
                "sample_av1.mp4",
                "libsvtav1",
                wasos_protocol::MediaCodec::Av1,
            ));
        } else if ffmpeg_has_encoder("libaom-av1") {
            extra_codecs.push((
                "sample_av1.mp4",
                "libaom-av1",
                wasos_protocol::MediaCodec::Av1,
            ));
        }
        for (fname, enc, expected_codec) in extra_codecs {
            let sample = generate_video_mp4(&dir, fname, 320, 240, 10, "0.5", enc, false);
            let data = fs::read(&sample).unwrap();
            let s = host.open_session().unwrap();
            let hh = host.media_open_helper_session(s.id()).unwrap();
            let probe = host
                .media_probe_mp4_tracks(s.id(), hh, data.len() as u64, &mut |off, len| {
                    let end = off
                        .checked_add(len as u64)
                        .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                    if end > data.len() as u64 {
                        return Err(wasos_protocol::MediaError::InvalidRange);
                    }
                    Ok(data[off as usize..end as usize].to_vec())
                })
                .unwrap();
            assert!(
                probe.tracks.iter().any(|t| t.codec == expected_codec),
                "{fname} no reportó códec {expected_codec:?}: {:?}",
                probe.tracks
            );
            let vinfo = host
                .media_open_h264_video(s.id(), hh, data.len() as u64, &mut |off, len| {
                    let end = off
                        .checked_add(len as u64)
                        .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                    if end > data.len() as u64 {
                        return Err(wasos_protocol::MediaError::InvalidRange);
                    }
                    Ok(data[off as usize..end as usize].to_vec())
                })
                .unwrap();
            assert_eq!(vinfo.width, 320);
            assert_eq!(vinfo.height, 240);
            match host
                .media_next_video_frame(s.id(), hh, &mut |off, len| {
                    let end = off
                        .checked_add(len as u64)
                        .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                    if end > data.len() as u64 {
                        return Err(wasos_protocol::MediaError::InvalidRange);
                    }
                    Ok(data[off as usize..end as usize].to_vec())
                })
                .unwrap()
            {
                wasos_app::VideoFramePoll::Frame(fr) => {
                    assert_eq!(fr.data.len(), 320 * 240 * 3 / 2);
                    host.media_release_video_frame(
                        s.id(),
                        hh,
                        fr.meta.lease.id,
                        fr.meta.lease.generation,
                    )
                    .unwrap();
                }
                wasos_app::VideoFramePoll::Eof => panic!("{fname} no decodificó frame"),
            }
            host.media_close_helper_session(s.id(), hh).unwrap();
        }

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn media_4k_oversize_attack() {
        use std::os::unix::fs::PermissionsExt;
        use wasos_protocol::MediaError;

        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-4k-atk-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let helper = helper_binary();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::local("atk4k.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let nav_gen = host
            .host_navigate(
                session,
                origin,
                wasos_protocol::AppRoute::parse("/atk4k.wasm").unwrap(),
            )
            .unwrap()
            .generation;

        // Ataque 1: vídeo 4096x2160 por encima del límite de contrato (3840x2160).
        let oversize = generate_video_mp4(
            &dir,
            "oversize_4096.mp4",
            4096,
            2160,
            6,
            "0.5",
            "libx264",
            false,
        );
        let err = host
            .media_open_mp4_fixture(session, nav_gen, &oversize, &helper)
            .expect_err("4096x2160 debe rechazarse por límite de contrato");
        assert!(
            matches!(
                err,
                MediaError::InvalidDimensions | MediaError::QuotaExceeded
            ),
            "error inesperado: {err:?}"
        );
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

        // Ataque 2: flujo 4K corrupto / truncado.
        let valid_4k = generate_video_mp4(
            &dir,
            "corrupt_4k.mp4",
            3840,
            2160,
            6,
            "0.5",
            "libx264",
            false,
        );
        let mut bytes = fs::read(&valid_4k).unwrap();
        let half = bytes.len() / 2;
        bytes.truncate(half);
        let corrupt = dir.join("corrupt_4k_trunc.mp4");
        fs::write(&corrupt, &bytes).unwrap();
        assert!(
            host.media_open_mp4_fixture(session, nav_gen, &corrupt, &helper)
                .is_err(),
            "MP4 4K truncado debe rechazarse"
        );
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

        // Ataque 3: auxiliar malicioso que envía TAG_VIDEO_FRAME_SHM_OK con capacidad > límite
        // y otro con planos solapados.
        let py = ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"]
            .into_iter()
            .find(|p| Path::new(p).is_file())
            .expect("python3 absoluto");
        for (mode, expected) in [
            ("shm-oversize", MediaError::QuotaExceeded),
            ("shm-overlap", MediaError::InvalidRange),
        ] {
            let script = dir.join(format!("atk_{mode}.py"));
            let body = format!(
                r#"#!{py}
import struct, sys
MODE = {mode:?}
MAGIC = b"WM01"
VER = 1
inp = sys.stdin.buffer
out = sys.stdout.buffer
def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        c = inp.read(n - len(buf))
        if not c:
            return None
        buf.extend(c)
    return bytes(buf)
def send(tag, corr, payload):
    out.write(MAGIC + struct.pack("<HBBQI", VER, tag, 0, corr, len(payload)) + payload)
    out.flush()
while True:
    hdr = read_exact(20)
    if not hdr:
        break
    _, _, tag, _, corr, plen = struct.unpack("<4sHBBQI", hdr)
    if plen:
        read_exact(plen)
    if tag == 1:
        send(2, corr, struct.pack("<HI", VER, 64 * 1024))
    elif tag == 12:
        send(13, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 24))
    elif tag == 14:
        cap = 64 * 1024 * 1024 if MODE == "shm-oversize" else 24
        u_off = 0 if MODE == "shm-overlap" else 16
        frame_hdr = struct.pack(
            "<QQIIIIQQQII" + "IIII" * 3,
            1, 1, 1, 4, 4, 1, 0, 0, 1, cap, 3,
            0, 4, 4, 4,
            u_off, 2, 2, 2,
            20, 2, 2, 2,
        )
        send(25, corr, frame_hdr)
    elif tag == 5:
        send(6, corr, b"")
        break
"#
            );
            fs::write(&script, body).unwrap();
            let mut perms = fs::metadata(&script).unwrap().permissions();
            perms.set_mode(0o700);
            fs::set_permissions(&script, perms).unwrap();
            host.configure_media_helper(&script, Duration::from_secs(2), 64 * 1024)
                .unwrap();
            let hh = host.media_open_helper_session(session).unwrap();
            host.media_open_h264_video(session, hh, 1024, &mut |_, _| Ok(vec![0]))
                .unwrap();
            assert_eq!(
                host.media_next_video_frame(session, hh, &mut |_, _| Ok(vec![0])),
                Err(expected),
                "{mode} debe rechazarse con {expected:?}"
            );
            assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        }

        // Confirmar que una sesión sana sigue operando tras los ataques.
        let clean = generate_solid_mp4(&dir, "clean_after.mp4", "green");
        let (pb_ok, _) = host
            .media_open_mp4_fixture(session, nav_gen, &clean, &helper)
            .unwrap();
        assert!(host.media_playback_info(session, pb_ok).is_ok());

        host.close_tab(tab).unwrap();
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }
}

#[test]
fn video_material_on_moving_mesh() {
    const WGSL_MESH: &str = r#"
struct Uniforms { mvp: mat4x4<f32> }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(3) var smp: sampler;
struct VsOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) n: vec3f, @location(2) uv: vec2f) -> VsOut {
    var out: VsOut;
    out.pos = u.mvp * vec4f(p + n * 0.0, 1.0);
    out.uv = uv;
    return out;
}
@fragment fn fs_main(in: VsOut) -> @location(0) vec4f {
    return textureSample(tex, smp, in.uv);
}
"#;
    // Dos triángulos frontales CCW (normal +Z) con layout Pos3Normal3Uv2 (8 floats = 32 bytes/vértice).
    let quad: &[[f32; 8]] = &[
        [-0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [-0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0],
        [0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [-0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
    ];
    let verts: String = quad
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("\\{b:02x}"))
        .collect();
    let ident: String = [
        1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .map(|b| format!("\\{b:02x}"))
    .collect();
    // Rotación 180° en eje Y: voltea la cara trasera hacia la cámara -> debe quedar oculta por cull_back=1.
    let rot_y_180: String = [
        -1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .map(|b| format!("\\{b:02x}"))
    .collect();
    let wgsl = WGSL_MESH.replace('\n', " ");
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "wasos_v0" "gpu_create_texture" (func $create (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_texture_pipeline" (func $pipeline (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buffer (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $upload (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        ;; 2x2 RGBA: rojo brillante en los 4 píxeles
        (data (i32.const 16) "\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff")
        ;; SetPipeline(2: 5B) + SetVertexBuffer(3: 9B) + SetUniformBuffer(4: 9B) + Draw(6: 9B) = 32B
        (data (i32.const 4096) "\82\20\00\02\00\00\00\00\03\00\00\00\00\00\00\00\00\04\00\00\00\00\00\00\00\00\06\06\00\00\01\00\00\00\00")
        (data (i32.const 96) "{verts}")
        (data (i32.const 320) "{ident}")
        (data (i32.const 384) "{rot_y_180}")
        (data (i32.const 512) "{wgsl}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 1)))
            (call $ok (call $write (i32.load (i32.const 0)) (i32.const 8) (i32.const 16) (i32.const 16)))
            ;; layout = 4 (Pos3Normal3Uv2), flags = 3 (depth_test | cull_back), planes_ptr = 0, planes_len = 1
            (i32.store (i32.const 4100) (call $pipeline (call $shader (i32.const 512) (i32.const {}))
                (i32.const 4) (i32.const 3) (i32.const 0) (i32.const 1)))
            (i32.store (i32.const 4109) (call $buffer (i32.const 1) (i32.const 192)))
            (call $ok (call $upload (i32.load (i32.const 4109)) (i32.const 0) (i32.const 96) (i32.const 192)))
            (i32.store (i32.const 4118) (call $buffer (i32.const 2) (i32.const 64))))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $upload (i32.load (i32.const 4118)) (i32.const 0)
                (select (i32.const 320) (i32.const 384) (i32.lt_s (local.get 0) (i32.const 20))) (i32.const 64)))
            (call $ok (call $submit (i32.const 4096) (i32.const 35)))))"#,
        wgsl.len()
    ))
    .unwrap();

    let host = wasos_app::boot().unwrap();
    let s = host.open_session().unwrap();
    let app = host.spawn_abi_app(s.id(), &wasm, 8, 8).unwrap();

    // Frente visible: el centro muestra el color de la textura de vídeo.
    assert!(
        host.step_abi_app(s.id(), app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    let front = host.render_gpu_offscreen(s.id(), 8, 8).unwrap();
    let center = (4 * 8 + 4) * 4;
    assert!(
        front[center] > 200 && front[center + 1] < 40,
        "{:?}",
        &front[center..center + 4]
    );

    // Tras girar 180° en Y, la cara con el material queda oculta por cull_back / oclusión.
    assert!(
        host.step_abi_app(s.id(), app, 32, 48, vec![])
            .unwrap()
            .gpu_submitted
    );
    let back = host.render_gpu_offscreen(s.id(), 8, 8).unwrap();
    assert!(
        back[center] < 40 && back[center + 1] < 40 && back[center + 2] < 40,
        "{:?}",
        &back[center..center + 4]
    );

    // No se duplica ningún flujo de audio.
    assert!(host.audio_stats().unwrap().active_streams <= 1);
    host.destroy_abi_app(s.id(), app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn video_material_stale_frame() {
    let host = wasos_app::boot().unwrap();
    let s_a = host.open_session().unwrap();
    let s_b = host.open_session().unwrap();

    let app_a_wasm = wat::parse_str(
        r#"(module
        (import "wasos_v0" "gpu_create_texture" (func $create (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 16) "\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff")
        (func (export "wasos_init") (param i32 i32)
            (drop (call $create (i32.const 2) (i32.const 2) (i32.const 1))))
        (func (export "wasos_frame") (param i32)
            (drop (call $write (i32.const 1) (i32.const 8) (i32.const 16) (i32.const 16)))))"#,
    )
    .unwrap();
    let app_b_wasm = wat::parse_str(
        r#"(module
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            ;; El handle 1 de A ya no existe tras cerrar A -> InvalidHandle (-1).
            (call $expect (call $write (i32.const 1) (i32.const 8) (i32.const 0) (i32.const 16)) (i32.const -1))))"#,
    )
    .unwrap();

    let a = host.spawn_abi_app(s_a.id(), &app_a_wasm, 4, 4).unwrap();
    assert!(host.gpu_stats().unwrap().total_vram_bytes > 0);
    // Cerrar A invalida inmediatamente su material y libera VRAM.
    host.destroy_abi_app(s_a.id(), a).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    // B no puede reutilizar el frame/handle anterior de A.
    let b = host.spawn_abi_app(s_b.id(), &app_b_wasm, 4, 4).unwrap();
    assert!(
        !host
            .step_abi_app(s_b.id(), b, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    host.destroy_abi_app(s_b.id(), b).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}
