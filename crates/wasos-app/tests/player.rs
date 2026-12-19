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
