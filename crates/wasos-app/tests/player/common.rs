use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::publish_bao_compressed;
use wasos_protocol::{AbiFrameReport, AbiInstanceId, Blake3Hash, NetUrl, SessionId};

pub(crate) const PLAYER_WASM: &[u8] = include_bytes!("../../../../www/player.wasm");
const WIDTH: usize = 32;
const HEIGHT: usize = 32;
const FRAME_MS: u16 = 20;
pub(crate) const AUDIO_FRAMES_PER_VIDEO: usize = 960; // 48_000 * 20 / 1_000

// BT.601 YUV for solid RGB primaries (matches TX03).
pub(crate) const YUV_RED: (u8, u8, u8) = (0x4c, 0x54, 0xff);
pub(crate) const YUV_GREEN: (u8, u8, u8) = (0x96, 0x2c, 0x15);
pub(crate) const YUV_BLUE: (u8, u8, u8) = (0x1d, 0xff, 0x6b);

pub(crate) struct LoopbackServer {
    pub(crate) addr: SocketAddr,
    pub(crate) routes: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LoopbackServer {
    pub(crate) fn start() -> Self {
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

    pub(crate) fn port(&self) -> u16 {
        self.addr.port()
    }

    pub(crate) fn set(&self, path: &str, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(path.to_owned(), body);
    }

    pub(crate) fn get(&self, path: &str) -> Vec<u8> {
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

pub(crate) fn build_av_stream(colors: &[(u8, u8, u8)]) -> Vec<u8> {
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

pub(crate) fn publish_av(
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

pub(crate) fn wait_for_gpu_color(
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

pub(crate) fn wait_for_error_frame(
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

pub(crate) fn pump_frames(
    host: &wasos_app::Host,
    sid: SessionId,
    inst: AbiInstanceId,
    n: usize,
    t: &mut u64,
) {
    for _ in 0..n {
        *t += 16;
        let _ = host.step_abi_app(sid, inst, 16, *t, Vec::new()).unwrap();
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
pub(crate) mod mp4 {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicU64;
    use std::sync::{Mutex, OnceLock};

    pub(crate) static FIX_COUNTER: AtomicU64 = AtomicU64::new(0);
    // Serializa los ensayos que compilan/inspeccionan /proc/self/task/*/children.
    pub(crate) static CHILD_LOCK: Mutex<()> = Mutex::new(());

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .to_path_buf()
    }

    pub(crate) fn player_wasm_bytes() -> Vec<u8> {
        let path = repo_root().join("www/player.wasm");
        fs::read(&path)
            .unwrap_or_else(|e| panic!("falta {}: {e} (ejecuta ./dev wasm)", path.display()))
    }

    pub(crate) fn helper_binary() -> PathBuf {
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

    pub(crate) fn generate_med00_mp4(dir: &Path) -> PathBuf {
        generate_movie(dir, "testsrc2=size=1280x720:rate=30")
    }

    pub(crate) fn generate_movie(dir: &Path, source: &str) -> PathBuf {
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

    pub(crate) fn live_children() -> Vec<u32> {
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

    pub(crate) fn generate_mus01_m4a(dir: &Path) -> PathBuf {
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
}
