#[test]
fn media_feature() {
    #[cfg(not(feature = "media"))]
    {
        use wasos_protocol::MediaError;
        let host = wasos_app::boot().unwrap();
        assert!(!host.has_media_backend());
        assert!(!host.provider_ids().contains(&21));
        assert_eq!(host.media_stats(), Err(MediaError::Unavailable));
    }

    #[cfg(feature = "media")]
    {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--offline",
                "--locked",
                "--no-default-features",
                "--features",
                "media",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "WasOS: 1 providers\nprovider 21\n"
        );

        let host = wasos_app::boot().unwrap();
        assert!(host.has_media_backend());
        assert!(host.provider_ids().contains(&21));
        assert_eq!(
            host.media_stats(),
            Ok(wasos_app::MediaStats {
                helper_configured: false,
                active_sessions: 0,
                active_helpers: 0,
                total_requests: 0,
                timeouts: 0,
                protocol_errors: 0,
            })
        );
    }
}

#[cfg(all(feature = "media", unix))]
mod helper_tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use wasos_media::MEDIA_HELPER_MAX_SOURCE_READS;
    use wasos_protocol::{
        AudioFormat, AudioSampleFormat, MediaCodec, MediaError, MediaFrameLeaseId, MediaGeneration,
        MediaLimits, MediaPixelFormat, MediaTrackConfig,
    };

    // Serializa los ensayos que inspeccionan /proc/self/task/*/children.
    static CHILD_LOCK: Mutex<()> = Mutex::new(());
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct HelperScript(PathBuf);

    impl Drop for HelperScript {
        fn drop(&mut self) {
            if let Some(parent) = self.0.parent() {
                let _ = fs::remove_dir_all(parent);
            }
        }
    }

    fn python_abs_path() -> &'static str {
        for candidate in ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"] {
            if std::path::Path::new(candidate).is_file() {
                return candidate;
            }
        }
        panic!("no se encontró python3 absoluto para el auxiliar de prueba");
    }

    fn write_helper(tag: &str, mode: &str) -> HelperScript {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "wasos-media-helper-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("helper.py");
        let py = python_abs_path();
        let body = format!(
            r#"#!{py}
import struct, sys, time

MODE = {mode:?}
MAGIC = b"WM01"
VER = 1
HDR = 20
TAG_HELLO = 1
TAG_HELLO_OK = 2
TAG_RANGE_REQ = 3
TAG_RANGE_OK = 4
TAG_BYE = 5
TAG_BYE_OK = 6
TAG_OPEN_MP4 = 8
TAG_SOURCE_READ_REQ = 9
TAG_OPEN_VIDEO = 12
TAG_VIDEO_OPEN_OK = 13
TAG_NEXT_VIDEO_FRAME = 14
TAG_VIDEO_FRAME_OK = 15
TAG_RELEASE_VIDEO_FRAME = 17
TAG_RELEASE_OK = 18
TAG_OPEN_AUDIO = 19
TAG_AUDIO_OPEN_OK = 20
TAG_NEXT_AUDIO_FRAME = 21
TAG_AUDIO_FRAME_OK = 22
TAG_RELEASE_AUDIO_FRAME = 24

inp = sys.stdin.buffer
out = sys.stdout.buffer

def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        chunk = inp.read(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)

def send(tag, corr, payload, ver=VER, fake_len=None):
    plen = len(payload) if fake_len is None else fake_len
    out.write(MAGIC + struct.pack("<HBBQI", ver, tag, 0, corr, plen))
    if fake_len is None and payload:
        out.write(payload)
    out.flush()

if MODE == "stall-read":
    # No consume stdin para forzar bloqueo en escritura si no hay plazo absoluto.
    time.sleep(30)
    sys.exit(0)

while True:
    hdr = read_exact(HDR)
    if hdr is None:
        break
    magic, ver, tag, _res, corr, plen = struct.unpack("<4sHBBQI", hdr)
    payload = read_exact(plen) if plen else b""
    if payload is None:
        break
    if tag == TAG_HELLO:
        if MODE == "bad-version":
            send(TAG_HELLO_OK, corr, struct.pack("<HI", 99, 65536), ver=99)
            continue
        _cv, cmax = struct.unpack("<HI", payload)
        send(TAG_HELLO_OK, corr, struct.pack("<HI", VER, cmax))
        if MODE == "stall-write":
            # Deja de leer stdin tras HELLO para llenar el buffer de tubería (>64 KiB).
            time.sleep(30)
            break
    elif tag == TAG_RANGE_REQ:
        if MODE == "oversize":
            send(TAG_RANGE_OK, corr, b"", fake_len=100 * 1024 * 1024)
            time.sleep(10)
            break
        if MODE == "stall-reply":
            time.sleep(30)
            break
        if MODE == "bad-corr":
            off, dlen = struct.unpack("<QI", payload[:12])
            data = payload[12:12+dlen]
            send(TAG_RANGE_OK, corr + 1, struct.pack("<Q", off) + data)
            continue
        off, dlen = struct.unpack("<QI", payload[:12])
        data = payload[12:12+dlen]
        send(TAG_RANGE_OK, corr, struct.pack("<Q", off) + data[::-1])
    elif tag == TAG_BYE:
        if MODE == "stall-bye":
            time.sleep(30)
            break
        send(TAG_BYE_OK, corr, b"")
        break
    elif tag == TAG_OPEN_MP4:
        if MODE == "crash-open":
            sys.exit(42)
        if MODE == "bad-read-req":
            send(TAG_SOURCE_READ_REQ, corr, struct.pack("<QI", (1 << 64) - 4, 16))
            time.sleep(2)
            break
        if MODE == "read-flood":
            for _ in range({MEDIA_HELPER_MAX_SOURCE_READS} + 1):
                send(TAG_SOURCE_READ_REQ, corr, struct.pack("<QI", 0, 1))
                hdr2 = read_exact(HDR)
                if hdr2 is None:
                    break
                _m2, _v2, _t2, _r2, _c2, p2 = struct.unpack("<4sHBBQI", hdr2)
                if p2:
                    _ = read_exact(p2)
            break
    elif tag == TAG_OPEN_VIDEO:
        if MODE == "video-open-bad-dims":
            # Declara 3840x2160 aunque el host solo admite 1280x720.
            w, h = 3840, 2160
            fbytes = w * h * 3 // 2
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, w, h, 1, 30, fbytes))
        elif MODE == "video-open-odd-dims":
            w, h = 1281, 720
            fbytes = w * h * 3 // 2
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, w, h, 1, 30, fbytes))
        elif MODE == "video-frame-bad-dims":
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 24))
        elif MODE == "video-frame-bad-planes":
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 24))
        elif MODE == "video-frame-padded-stride":
            # 4x4 con stride Y=8, U=4, V=4 => 32 + 8 + 8 = 48 bytes.
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 48))
        elif MODE == "video-frame-oversize":
            send(TAG_VIDEO_OPEN_OK, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 24))
        else:
            break
    elif tag == TAG_NEXT_VIDEO_FRAME:
        if MODE == "video-frame-bad-dims":
            # Cabecera con dimensiones gigantes (u32::MAX) y payload mínimo.
            hdr_f = struct.pack(
                "<QQIIIIqQQII" + "IIII" * 3,
                1, 1, 1, 0xFFFFFFFF, 0xFFFFFFFF, 1, 0, 0, 1, 24, 3,
                0, 4, 4, 4,
                16, 2, 2, 2,
                20, 2, 2, 2,
            )
            send(TAG_VIDEO_FRAME_OK, corr, hdr_f + b"\x00" * 24)
        elif MODE == "video-frame-bad-planes":
            # Planos U y V solapados (ambos empiezan en offset 16).
            hdr_f = struct.pack(
                "<QQIIIIqQQII" + "IIII" * 3,
                1, 1, 1, 4, 4, 1, 0, 0, 1, 24, 3,
                0, 4, 4, 4,
                16, 2, 2, 2,
                16, 2, 2, 2,
            )
            send(TAG_VIDEO_FRAME_OK, corr, hdr_f + b"\x00" * 24)
        elif MODE == "video-frame-padded-stride":
            y = bytes([10, 11, 12, 13, 250, 250, 250, 250,
                       20, 21, 22, 23, 251, 251, 251, 251,
                       30, 31, 32, 33, 252, 252, 252, 252,
                       40, 41, 42, 43, 253, 253, 253, 253])
            u = bytes([50, 51, 240, 240, 60, 61, 241, 241])
            v = bytes([70, 71, 230, 230, 80, 81, 231, 231])
            pixels = y + u + v
            hdr_f = struct.pack(
                "<QQIIIIqQQII" + "IIII" * 3,
                1, 1, 1, 4, 4, 1, 3, 100, 1, len(pixels), 3,
                0, 8, 4, 4,
                32, 4, 2, 2,
                40, 4, 2, 2,
            )
            send(TAG_VIDEO_FRAME_OK, corr, hdr_f + pixels)
        elif MODE == "video-frame-oversize":
            send(TAG_VIDEO_FRAME_OK, corr, b"", fake_len=100 * 1024 * 1024)
            time.sleep(2)
            break
    elif tag == TAG_RELEASE_VIDEO_FRAME:
        send(TAG_RELEASE_OK, corr, b"")
    elif tag == TAG_OPEN_AUDIO:
        if MODE == "audio-bad-nan":
            send(TAG_AUDIO_OPEN_OK, corr, struct.pack("<IIIIII", 2, 48000, 2, 1, 48000, 8192))
        elif MODE == "audio-wrong-rate":
            send(TAG_AUDIO_OPEN_OK, corr, struct.pack("<IIIIII", 2, 44100, 2, 1, 44100, 8192))
        else:
            break
    elif tag == TAG_NEXT_AUDIO_FRAME:
        if MODE == "audio-bad-nan":
            # 1 frame estéreo f32 con NaN.
            pcm = struct.pack("<ff", float("nan"), 0.1)
            hdr_a = struct.pack("<QQIIIIIIqQQ", 1, 1, 2, 48000, 2, 2, 1, len(pcm), 0, 0, 1)
            send(TAG_AUDIO_FRAME_OK, corr, hdr_a + pcm)
    elif tag == TAG_RELEASE_AUDIO_FRAME:
        send(TAG_RELEASE_OK, corr, b"")
"#
        );
        fs::write(&path, body).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        HelperScript(path)
    }

    fn live_children() -> Vec<u32> {
        let mut children = Vec::new();
        for entry in fs::read_dir("/proc/self/task").unwrap() {
            let path = entry.unwrap().path().join("children");
            let text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => panic!("{err}"),
            };
            for pid in text.split_whitespace() {
                children.push(pid.parse().unwrap());
            }
        }
        children
    }

    #[test]
    fn media_helper_lifecycle() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = write_helper("ok", "ok");
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();

        // Sin auxiliar configurado devuelve Unavailable.
        assert_eq!(
            host.media_open_helper_session(s1.id()),
            Err(MediaError::Unavailable)
        );
        // Ruta relativa rechazada (el host exige ruta absoluta explícita).
        assert_eq!(
            host.configure_media_helper("helper.py", Duration::from_millis(500), 64 * 1024),
            Err(MediaError::InvalidConfig)
        );

        host.configure_media_helper(&helper.0, Duration::from_millis(2_000), 64 * 1024)
            .unwrap();

        let h1 = host.media_open_helper_session(s1.id()).unwrap();
        let h2 = host.media_open_helper_session(s2.id()).unwrap();
        assert_ne!(h1, h2);
        assert_eq!(live_children().len(), 2);

        // Intercambio en ambas sesiones y aislamiento de propietario.
        let (off1, bytes1) = host
            .media_exchange_range(s1.id(), h1, 1024, b"wasos-media")
            .unwrap();
        assert_eq!(off1, 1024);
        assert_eq!(bytes1, b"aidem-sosaw");

        assert_eq!(
            host.media_exchange_range(s2.id(), h1, 0, b"x"),
            Err(MediaError::WrongOwner)
        );
        assert_eq!(
            host.media_close_helper_session(s2.id(), h1),
            Err(MediaError::WrongOwner)
        );

        // Cerrar una sesión mantiene operativa la otra.
        host.media_close_helper_session(s1.id(), h1).unwrap();
        assert_eq!(live_children().len(), 1);
        let stats = host.media_stats().unwrap();
        assert_eq!(stats.active_helpers, 1);
        assert_eq!(stats.active_sessions, 1);

        let (off2, bytes2) = host
            .media_exchange_range(s2.id(), h2, 4096, b"mp4-range")
            .unwrap();
        assert_eq!(off2, 4096);
        assert_eq!(bytes2, b"egnar-4pm");

        // Cierre final y recogida completa del segundo proceso.
        host.media_close_helper_session(s2.id(), h2).unwrap();
        let final_stats = host.media_stats().unwrap();
        assert_eq!(final_stats.active_helpers, 0);
        assert_eq!(final_stats.active_sessions, 0);
        assert_eq!(final_stats.total_requests, 2);
        assert_eq!(final_stats.timeouts, 0);
        assert_eq!(final_stats.protocol_errors, 0);
        assert!(live_children().is_empty());
    }

    #[test]
    fn media_helper_stalled_or_oversize() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let timeout = Duration::from_millis(200);
        let ok_helper = write_helper("ok2", "ok");
        let host = wasos_app::boot().unwrap();
        let s_neighbor = host.open_session().unwrap();
        let s_atk = host.open_session().unwrap();

        // Sesión vecina sana activa durante los ataques.
        host.configure_media_helper(&ok_helper.0, Duration::from_millis(2_000), 512 * 1024)
            .unwrap();
        let h_ok = host.media_open_helper_session(s_neighbor.id()).unwrap();

        // 1. Versión errónea en negociación.
        let bad_ver = write_helper("badver", "bad-version");
        host.configure_media_helper(&bad_ver.0, timeout, 64 * 1024)
            .unwrap();
        assert_eq!(
            host.media_open_helper_session(s_atk.id()),
            Err(MediaError::Unsupported)
        );
        assert_eq!(live_children().len(), 1);

        // 2. Respuesta gigante declarada en cabecera (100 MiB > cuota).
        let oversize = write_helper("oversize", "oversize");
        host.configure_media_helper(&oversize.0, timeout, 64 * 1024)
            .unwrap();
        let h_over = host.media_open_helper_session(s_atk.id()).unwrap();
        assert_eq!(
            host.media_exchange_range(s_atk.id(), h_over, 0, b"probe"),
            Err(MediaError::QuotaExceeded)
        );
        assert_eq!(live_children().len(), 1);

        // 3. Correlación errónea.
        let bad_corr = write_helper("badcorr", "bad-corr");
        host.configure_media_helper(&bad_corr.0, timeout, 64 * 1024)
            .unwrap();
        let h_corr = host.media_open_helper_session(s_atk.id()).unwrap();
        assert_eq!(
            host.media_exchange_range(s_atk.id(), h_corr, 0, b"probe"),
            Err(MediaError::InvalidPacket)
        );
        assert_eq!(live_children().len(), 1);

        // 4. Lector bloqueado tras HELLO: escritura > buffer de tubería de Linux (64 KiB).
        let stall_write = write_helper("stallw", "stall-write");
        host.configure_media_helper(&stall_write.0, timeout, 512 * 1024)
            .unwrap();
        let h_sw = host.media_open_helper_session(s_atk.id()).unwrap();
        let big = vec![0x5au8; 256 * 1024];
        let start = Instant::now();
        assert_eq!(
            host.media_exchange_range(s_atk.id(), h_sw, 0, &big),
            Err(MediaError::Crashed)
        );
        assert!(start.elapsed() < Duration::from_millis(1_500));
        assert_eq!(live_children().len(), 1);

        // 4b. Auxiliar bloqueado sin responder a HELLO.
        let stall_read = write_helper("stallr", "stall-read");
        host.configure_media_helper(&stall_read.0, timeout, 512 * 1024)
            .unwrap();
        let start = Instant::now();
        assert_eq!(
            host.media_open_helper_session(s_atk.id()),
            Err(MediaError::Crashed)
        );
        assert!(start.elapsed() < Duration::from_millis(1_500));
        assert_eq!(live_children().len(), 1);

        // 5. Auxiliar bloqueado sin responder a RANGE_REQ.
        let stall_reply = write_helper("stallrep", "stall-reply");
        host.configure_media_helper(&stall_reply.0, timeout, 64 * 1024)
            .unwrap();
        let h_rep = host.media_open_helper_session(s_atk.id()).unwrap();
        let start = Instant::now();
        assert_eq!(
            host.media_exchange_range(s_atk.id(), h_rep, 0, b"wait"),
            Err(MediaError::Crashed)
        );
        assert!(start.elapsed() < Duration::from_millis(1_500));
        assert_eq!(live_children().len(), 1);

        // 6. Auxiliar bloqueado en cierre (BYE).
        let stall_bye = write_helper("stallbye", "stall-bye");
        host.configure_media_helper(&stall_bye.0, timeout, 64 * 1024)
            .unwrap();
        let h_bye = host.media_open_helper_session(s_atk.id()).unwrap();
        let start = Instant::now();
        host.media_close_helper_session(s_atk.id(), h_bye).unwrap();
        assert!(start.elapsed() < Duration::from_millis(1_500));
        assert_eq!(live_children().len(), 1);

        // La sesión vecina sigue operativa tras todos los fallos y ataques.
        let (off, data) = host
            .media_exchange_range(s_neighbor.id(), h_ok, 7, b"alive")
            .unwrap();
        assert_eq!(off, 7);
        assert_eq!(data, b"evila");

        let stats = host.media_stats().unwrap();
        assert_eq!(stats.active_helpers, 1);
        assert_eq!(stats.timeouts, 3);
        assert_eq!(stats.protocol_errors, 3);

        host.shutdown();
        assert!(live_children().is_empty());
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .to_path_buf()
    }

    fn real_media_helper() -> PathBuf {
        static BIN: OnceLock<PathBuf> = OnceLock::new();
        BIN.get_or_init(|| {
            let root = repo_root();
            let target_dir = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.join("target"));
            let bin = target_dir.join("wasos-media-helper");
            let status = std::process::Command::new("bash")
                .current_dir(&root)
                .arg("scripts/build-media-helper.sh")
                .status()
                .expect("ejecutar scripts/build-media-helper.sh");
            assert!(status.success(), "falló scripts/build-media-helper.sh");
            assert!(bin.is_file(), "falta binario {}", bin.display());
            bin
        })
        .clone()
    }

    fn find_mp4_atom(data: &[u8], fourcc: &[u8; 4]) -> Option<usize> {
        let mut pos = 0usize;
        while pos + 8 <= data.len() {
            let size = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
                as usize;
            if &data[pos + 4..pos + 8] == fourcc {
                return Some(pos);
            }
            if size < 8 || pos.checked_add(size).is_none_or(|end| end > data.len()) {
                break;
            }
            pos += size;
        }
        None
    }

    fn generate_mp4(dir: &std::path::Path, name: &str, faststart: bool) -> PathBuf {
        let out = dir.join(name);
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args([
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
            "1",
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
        ]);
        if faststart {
            cmd.args(["-movflags", "+faststart"]);
        }
        cmd.arg(&out);
        let status = cmd.status().expect("ejecutar ffmpeg para muestra MP4");
        assert!(status.success(), "ffmpeg falló generando {name}");
        out
    }

    #[test]
    fn media_child_mp4_tracks() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-med02-tracks-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let fast_path = generate_mp4(&dir, "fast.mp4", true);
        let end_path = generate_mp4(&dir, "end.mp4", false);
        let fast_bytes = fs::read(&fast_path).unwrap();
        let end_bytes = fs::read(&end_path).unwrap();

        let fast_moov = find_mp4_atom(&fast_bytes, b"moov").expect("moov en fast.mp4");
        let fast_mdat = find_mp4_atom(&fast_bytes, b"mdat").expect("mdat en fast.mp4");
        assert!(fast_moov < fast_mdat, "fast.mp4 debe tener moov al inicio");

        let end_moov = find_mp4_atom(&end_bytes, b"moov").expect("moov en end.mp4");
        let end_mdat = find_mp4_atom(&end_bytes, b"mdat").expect("mdat en end.mp4");
        assert!(end_moov > end_mdat, "end.mp4 debe tener moov al final");

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        host.configure_media_helper(&helper, Duration::from_secs(5), 512 * 1024)
            .unwrap();

        for (label, sample) in [("fast", &fast_bytes), ("end", &end_bytes)] {
            let h = host.media_open_helper_session(s1.id()).unwrap();
            let mut reads = 0usize;
            let mut max_chunk = 0usize;
            let probe = host
                .media_probe_mp4_tracks(s1.id(), h, sample.len() as u64, &mut |off, len| {
                    reads += 1;
                    max_chunk = max_chunk.max(len);
                    let start = usize::try_from(off).map_err(|_| MediaError::InvalidRange)?;
                    let end = start.checked_add(len).ok_or(MediaError::InvalidRange)?;
                    if end > sample.len() {
                        return Err(MediaError::InvalidRange);
                    }
                    Ok(sample[start..end].to_vec())
                })
                .unwrap_or_else(|e| panic!("probe falló para {label}: {e:?}"));

            assert!(reads > 0, "{label}: debe leer por rangos");
            assert!(
                max_chunk <= 256 * 1024,
                "{label}: chunk excesivo {max_chunk}"
            );
            assert_eq!(probe.tracks.len(), 2, "{label}: esperaba 2 pistas");
            let dur = probe.duration_ms.expect("duración conocida");
            assert!(
                (900..=1_250).contains(&dur),
                "{label}: duración inesperada {dur}"
            );

            let mut saw_h264 = false;
            let mut saw_aac = false;
            for track in &probe.tracks {
                match track.config {
                    MediaTrackConfig::Video(v) => {
                        assert_eq!(v.codec, MediaCodec::H264);
                        assert_eq!(v.width, 1280);
                        assert_eq!(v.height, 720);
                        assert_eq!(v.pixel_format, MediaPixelFormat::Yuv420p);
                        saw_h264 = true;
                    }
                    MediaTrackConfig::Audio(a) => {
                        assert_eq!(a.codec, MediaCodec::Aac);
                        assert_eq!(a.format.sample_rate_hz, 48_000);
                        assert_eq!(a.format.channels, 2);
                        saw_aac = true;
                    }
                }
            }
            assert!(saw_h264 && saw_aac, "{label}: faltan pistas H.264/AAC");
            host.media_close_helper_session(s1.id(), h).unwrap();
        }

        // Verificar que el escritorio no enlaza libav*.
        let desktop_bin = std::env::current_exe().unwrap();
        let ldd = std::process::Command::new("ldd")
            .arg(&desktop_bin)
            .output()
            .expect("ldd en binario de prueba");
        let ldd_out = String::from_utf8_lossy(&ldd.stdout);
        for lib in ["libavformat", "libavcodec", "libavutil", "libswresample"] {
            assert!(
                !ldd_out.contains(lib),
                "el proceso Rust no debe enlazar {lib}:\n{ldd_out}"
            );
        }

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }
    #[test]
    fn media_child_bad_container() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med02-bad-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let valid_path = generate_mp4(&dir, "valid.mp4", false);
        let valid_bytes = fs::read(&valid_path).unwrap();
        let truncated = &valid_bytes[..valid_bytes.len().min(256)];

        let mut bogus_size = Vec::new();
        bogus_size.extend_from_slice(&0xffff_ffffu32.to_be_bytes());
        bogus_size.extend_from_slice(b"ftypmp42\x00\x00\x00\x00mp42isom");
        bogus_size.extend_from_slice(&0x7fff_ffffu32.to_be_bytes());
        bogus_size.extend_from_slice(b"moov\x00\x00\x00\x00");

        let garbage = b"not-a-mp4-container-at-all-just-bytes-0123456789".to_vec();

        let host = wasos_app::boot().unwrap();
        let s_ok = host.open_session().unwrap();
        let s_atk = host.open_session().unwrap();

        host.configure_media_helper(&helper, Duration::from_secs(3), 512 * 1024)
            .unwrap();
        let h_ok = host.media_open_helper_session(s_ok.id()).unwrap();

        // 1. Truncado, tamaños falsos y datos basura contenidos y recogidos.
        for (name, bad) in [
            ("truncated", truncated),
            ("bogus_size", bogus_size.as_slice()),
            ("garbage", garbage.as_slice()),
        ] {
            let h = host.media_open_helper_session(s_atk.id()).unwrap();
            let err = host
                .media_probe_mp4_tracks(s_atk.id(), h, bad.len() as u64, &mut |off, len| {
                    let s = usize::try_from(off).map_err(|_| MediaError::InvalidRange)?;
                    let e = s.checked_add(len).ok_or(MediaError::InvalidRange)?;
                    if e > bad.len() {
                        return Err(MediaError::InvalidRange);
                    }
                    Ok(bad[s..e].to_vec())
                })
                .expect_err(&format!("{name} debía fallar"));
            assert!(
                matches!(err, MediaError::Unsupported | MediaError::InvalidPacket),
                "{name}: error inesperado {err:?}"
            );
            assert_eq!(live_children().len(), 1);
        }

        // 2. Caída abrupta, rango malicioso e inundación de lecturas con auxiliares simulados.
        let crash = write_helper("crash", "crash-open");
        host.configure_media_helper(&crash.0, Duration::from_millis(500), 64 * 1024)
            .unwrap();
        let h_crash = host.media_open_helper_session(s_atk.id()).unwrap();
        assert_eq!(
            host.media_probe_mp4_tracks(s_atk.id(), h_crash, 1024, &mut |_, _| Ok(vec![0; 1])),
            Err(MediaError::Crashed)
        );
        assert_eq!(live_children().len(), 1);

        let bad_req = write_helper("badreq", "bad-read-req");
        host.configure_media_helper(&bad_req.0, Duration::from_millis(500), 64 * 1024)
            .unwrap();
        let h_bad_req = host.media_open_helper_session(s_atk.id()).unwrap();
        assert_eq!(
            host.media_probe_mp4_tracks(s_atk.id(), h_bad_req, 1024, &mut |_, _| Ok(vec![0; 1])),
            Err(MediaError::InvalidRange)
        );
        assert_eq!(live_children().len(), 1);

        let flood = write_helper("flood", "read-flood");
        host.configure_media_helper(&flood.0, Duration::from_millis(1_000), 64 * 1024)
            .unwrap();
        let h_flood = host.media_open_helper_session(s_atk.id()).unwrap();
        let mut reads = 0;
        assert_eq!(
            host.media_probe_mp4_tracks(s_atk.id(), h_flood, 1024, &mut |off, len| {
                assert_eq!((off, len), (0, 1));
                reads += 1;
                Ok(vec![0])
            }),
            Err(MediaError::QuotaExceeded)
        );
        assert_eq!(reads, MEDIA_HELPER_MAX_SOURCE_READS);
        assert_eq!(live_children().len(), 1);

        // La sesión vecina sigue operativa tras todos los errores y caídas.
        let probe = host
            .media_probe_mp4_tracks(
                s_ok.id(),
                h_ok,
                valid_bytes.len() as u64,
                &mut |off, len| {
                    let s = off as usize;
                    Ok(valid_bytes[s..s + len].to_vec())
                },
            )
            .unwrap();
        assert_eq!(probe.tracks.len(), 2);
        host.media_close_helper_session(s_ok.id(), h_ok).unwrap();

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn generate_mp4_with_options(
        dir: &std::path::Path,
        name: &str,
        width: u32,
        height: u32,
        duration_s: u32,
        bframes: u32,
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
            &format!("testsrc2=size={width}x{height}:rate=30"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            &duration_s.to_string(),
            "-c:v",
            "libx264",
            "-threads:v",
            "2",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ]);
        if bframes > 0 {
            cmd.args(["-bf", &bframes.to_string()]);
        }
        cmd.args(["-c:a", "aac", "-ac", "2"]);
        cmd.arg(&out);
        let status = cmd
            .status()
            .expect("ejecutar ffmpeg para muestra MP4 MED03");
        assert!(status.success(), "ffmpeg falló generando {name}");
        out
    }

    fn decode_raw_yuv420p(mp4: &std::path::Path, out_yuv: &std::path::Path) -> Vec<u8> {
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-xerror", "-threads", "2", "-i"])
            .arg(mp4)
            .args(["-map", "0:v", "-pix_fmt", "yuv420p", "-f", "rawvideo"])
            .arg(out_yuv)
            .status()
            .expect("ejecutar ffmpeg rawvideo de referencia");
        assert!(status.success(), "ffmpeg rawvideo falló");
        fs::read(out_yuv).unwrap()
    }

    fn pack_yuv420p_respecting_stride(frame: &wasos_app::DecodedVideoFrame) -> Vec<u8> {
        let w = frame.meta.width as usize;
        let h = frame.meta.height as usize;
        let mut out = Vec::with_capacity(w * h * 3 / 2);
        for p in 0..3 {
            let layout = frame.meta.planes[p];
            for r in 0..layout.rows as usize {
                let start = layout.offset_bytes + r * layout.stride_bytes;
                out.extend_from_slice(&frame.data[start..start + layout.row_bytes]);
            }
        }
        out
    }

    fn read_slice(data: &[u8], off: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let start = usize::try_from(off).map_err(|_| MediaError::InvalidRange)?;
        let end = start.checked_add(len).ok_or(MediaError::InvalidRange)?;
        if end > data.len() {
            return Err(MediaError::InvalidRange);
        }
        Ok(data[start..end].to_vec())
    }

    #[test]
    fn media_h264_known_frames() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-med03-known-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mp4_path = generate_mp4_with_options(&dir, "med00_3s.mp4", 1280, 720, 3, 0);
        let mp4_bytes = fs::read(&mp4_path).unwrap();
        let ref_yuv = decode_raw_yuv420p(&mp4_path, &dir.join("ref.yuv"));
        let frame_bytes = 1280usize * 720 * 3 / 2;
        assert_eq!(ref_yuv.len(), 90 * frame_bytes);

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        host.configure_media_helper(&helper, Duration::from_secs(10), 2 * 1024 * 1024)
            .unwrap();

        let h = host.media_open_helper_session(s1.id()).unwrap();
        let info = host
            .media_open_h264_video(s1.id(), h, mp4_bytes.len() as u64, &mut |off, len| {
                read_slice(&mp4_bytes, off, len)
            })
            .expect("abrir pista H.264");
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
        assert_eq!(info.frame_bytes, frame_bytes);

        let mut count = 0usize;
        let mut prev_pts: Option<i64> = None;
        let mut frame_0 = Vec::new();
        let mut frame_45 = Vec::new();
        let mut frame_89 = Vec::new();

        loop {
            match host
                .media_next_video_frame(s1.id(), h, &mut |off, len| {
                    read_slice(&mp4_bytes, off, len)
                })
                .expect("decodificar siguiente frame")
            {
                wasos_app::VideoFramePoll::Frame(frame) => {
                    assert_eq!(frame.meta.width, 1280);
                    assert_eq!(frame.meta.height, 720);
                    assert_eq!(frame.meta.format, MediaPixelFormat::Yuv420p);
                    assert_eq!(frame.meta.plane_count, 3);
                    if let Some(prev) = prev_pts {
                        assert!(
                            frame.meta.pts > prev,
                            "orden PTS no creciente en frame {count}: {prev} -> {}",
                            frame.meta.pts
                        );
                    }
                    prev_pts = Some(frame.meta.pts);

                    if count == 0 {
                        // Exigir liberación antes de reutilizar el espacio.
                        assert_eq!(
                            host.media_next_video_frame(s1.id(), h, &mut |off, len| {
                                read_slice(&mp4_bytes, off, len)
                            }),
                            Err(MediaError::BufferFull)
                        );
                        // Propietario ajeno y generación caducada rechazados.
                        assert_eq!(
                            host.media_release_video_frame(
                                s2.id(),
                                h,
                                frame.meta.lease.id,
                                frame.meta.lease.generation
                            ),
                            Err(MediaError::WrongOwner)
                        );
                        assert_eq!(
                            host.media_release_video_frame(
                                s1.id(),
                                h,
                                frame.meta.lease.id,
                                MediaGeneration(frame.meta.lease.generation.0 + 1)
                            ),
                            Err(MediaError::StaleGeneration)
                        );
                        frame_0 = pack_yuv420p_respecting_stride(&frame);
                    } else if count == 45 {
                        frame_45 = pack_yuv420p_respecting_stride(&frame);
                    } else if count == 89 {
                        frame_89 = pack_yuv420p_respecting_stride(&frame);
                    }

                    let lease = frame.meta.lease;
                    host.media_release_video_frame(s1.id(), h, lease.id, lease.generation)
                        .expect("liberar frame");
                    if count == 0 {
                        // Doble devolución rechazada.
                        assert_eq!(
                            host.media_release_video_frame(s1.id(), h, lease.id, lease.generation),
                            Err(MediaError::LeaseAlreadyReleased)
                        );
                    }
                    count += 1;
                }
                wasos_app::VideoFramePoll::Eof => break,
            }
        }

        assert_eq!(count, 90, "debe emitir las 90 salidas tras vaciar");
        assert_eq!(frame_0, &ref_yuv[0..frame_bytes], "frame 0 no coincide");
        assert_eq!(
            frame_45,
            &ref_yuv[45 * frame_bytes..46 * frame_bytes],
            "frame 45 no coincide"
        );
        assert_eq!(
            frame_89,
            &ref_yuv[89 * frame_bytes..90 * frame_bytes],
            "frame 89 no coincide"
        );
        assert_ne!(frame_0, frame_45);
        assert_ne!(frame_45, frame_89);
        assert_ne!(frame_0, frame_89);

        host.media_close_helper_session(s1.id(), h).unwrap();

        // Comprobar reordenamiento y vaciado con B-frames.
        let bf_path = generate_mp4_with_options(&dir, "bframes.mp4", 320, 240, 1, 2);
        let bf_bytes = fs::read(&bf_path).unwrap();
        let bf_ref = decode_raw_yuv420p(&bf_path, &dir.join("bf_ref.yuv"));
        let bf_frame_bytes = 320usize * 240 * 3 / 2;
        assert_eq!(bf_ref.len(), 30 * bf_frame_bytes);

        let hb = host.media_open_helper_session(s1.id()).unwrap();
        let binfo = host
            .media_open_h264_video(s1.id(), hb, bf_bytes.len() as u64, &mut |off, len| {
                read_slice(&bf_bytes, off, len)
            })
            .unwrap();
        assert_eq!(binfo.width, 320);
        assert_eq!(binfo.height, 240);
        let mut bcount = 0usize;
        let mut bprev: Option<i64> = None;
        loop {
            match host
                .media_next_video_frame(s1.id(), hb, &mut |off, len| {
                    read_slice(&bf_bytes, off, len)
                })
                .unwrap()
            {
                wasos_app::VideoFramePoll::Frame(f) => {
                    if let Some(p) = bprev {
                        assert!(f.meta.pts > p, "PTS B-frame fuera de orden");
                    }
                    bprev = Some(f.meta.pts);
                    if bcount == 0 || bcount == 15 || bcount == 29 {
                        let packed = pack_yuv420p_respecting_stride(&f);
                        assert_eq!(
                            packed,
                            &bf_ref[bcount * bf_frame_bytes..(bcount + 1) * bf_frame_bytes]
                        );
                    }
                    host.media_release_video_frame(
                        s1.id(),
                        hb,
                        f.meta.lease.id,
                        f.meta.lease.generation,
                    )
                    .unwrap();
                    bcount += 1;
                }
                wasos_app::VideoFramePoll::Eof => break,
            }
        }
        assert_eq!(bcount, 30);
        host.media_close_helper_session(s1.id(), hb).unwrap();

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn media_h264_bad_dimensions() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med03-bad-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let small_path = generate_mp4_with_options(&dir, "small.mp4", 320, 240, 1, 0);
        let big_path = generate_mp4_with_options(&dir, "big_1080p.mp4", 1920, 1080, 1, 0);
        let small_bytes = fs::read(&small_path).unwrap();
        let big_bytes = fs::read(&big_path).unwrap();

        let limits = MediaLimits::new(2, 4, 4 * 1024 * 1024, 1280, 720, 2 * 1024 * 1024).unwrap();
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_media());
        host.install_media_with_limits(limits).unwrap();

        let s_ok = host.open_session().unwrap();
        let s_atk = host.open_session().unwrap();

        // Sesión vecina sana activa durante todos los ataques.
        host.configure_media_helper(&helper, Duration::from_secs(5), 2 * 1024 * 1024)
            .unwrap();
        let h_ok = host.media_open_helper_session(s_ok.id()).unwrap();
        let ok_info = host
            .media_open_h264_video(
                s_ok.id(),
                h_ok,
                small_bytes.len() as u64,
                &mut |off, len| read_slice(&small_bytes, off, len),
            )
            .unwrap();
        assert_eq!(ok_info.width, 320);

        // 1. Vídeo real 1920x1080 rechazado antes de abrir el decodificador (> 1280x720).
        let h_big = host.media_open_helper_session(s_atk.id()).unwrap();
        let err = host
            .media_open_h264_video(
                s_atk.id(),
                h_big,
                big_bytes.len() as u64,
                &mut |off, len| read_slice(&big_bytes, off, len),
            )
            .expect_err("1080p debe rechazarse con límite 720p");
        assert!(
            matches!(
                err,
                MediaError::InvalidDimensions | MediaError::QuotaExceeded
            ),
            "error inesperado: {err:?}"
        );
        assert_eq!(live_children().len(), 1);

        // 2. Auxiliares maliciosos en open/frame.
        for mode in ["video-open-bad-dims", "video-open-odd-dims"] {
            let script = write_helper(mode, mode);
            host.configure_media_helper(&script.0, Duration::from_millis(1_000), 64 * 1024)
                .unwrap();
            let h = host.media_open_helper_session(s_atk.id()).unwrap();
            assert_eq!(
                host.media_open_h264_video(s_atk.id(), h, 1024, &mut |_, _| Ok(vec![0; 1])),
                Err(MediaError::InvalidDimensions),
                "{mode} debe fallar con InvalidDimensions"
            );
            assert_eq!(live_children().len(), 1);
        }

        for (mode, expected) in [
            ("video-frame-bad-dims", MediaError::InvalidDimensions),
            ("video-frame-bad-planes", MediaError::InvalidRange),
            ("video-frame-oversize", MediaError::QuotaExceeded),
        ] {
            let script = write_helper(mode, mode);
            host.configure_media_helper(&script.0, Duration::from_millis(1_000), 64 * 1024)
                .unwrap();
            let h = host.media_open_helper_session(s_atk.id()).unwrap();
            host.media_open_h264_video(s_atk.id(), h, 1024, &mut |_, _| Ok(vec![0; 1]))
                .unwrap();
            assert_eq!(
                host.media_next_video_frame(s_atk.id(), h, &mut |_, _| Ok(vec![0; 1])),
                Err(expected),
                "{mode} debe contenerse con {expected:?}"
            );
            assert_eq!(live_children().len(), 1);
        }

        // 3. Stride con relleno aceptado y extraído correctamente en el padre.
        let padded = write_helper("padded", "video-frame-padded-stride");
        host.configure_media_helper(&padded.0, Duration::from_millis(1_000), 64 * 1024)
            .unwrap();
        let h_pad = host.media_open_helper_session(s_atk.id()).unwrap();
        let pinfo = host
            .media_open_h264_video(s_atk.id(), h_pad, 1024, &mut |_, _| Ok(vec![0; 1]))
            .unwrap();
        assert_eq!(pinfo.frame_bytes, 48);
        let wasos_app::VideoFramePoll::Frame(pframe) = host
            .media_next_video_frame(s_atk.id(), h_pad, &mut |_, _| Ok(vec![0; 1]))
            .unwrap()
        else {
            panic!("esperaba frame con stride relleno");
        };
        assert_eq!(pframe.meta.planes[0].stride_bytes, 8);
        assert_eq!(pframe.meta.planes[1].stride_bytes, 4);
        assert_eq!(pframe.meta.planes[2].stride_bytes, 4);
        let packed = pack_yuv420p_respecting_stride(&pframe);
        assert_eq!(
            packed,
            vec![
                10, 11, 12, 13, 20, 21, 22, 23, 30, 31, 32, 33, 40, 41, 42, 43, 50, 51, 60, 61, 70,
                71, 80, 81,
            ]
        );
        host.media_release_video_frame(
            s_atk.id(),
            h_pad,
            pframe.meta.lease.id,
            pframe.meta.lease.generation,
        )
        .unwrap();
        host.media_close_helper_session(s_atk.id(), h_pad).unwrap();
        assert_eq!(live_children().len(), 1);

        // 4. La sesión vecina sana sigue decodificando normalmente.
        let mut recovered = 0usize;
        while let wasos_app::VideoFramePoll::Frame(f) = host
            .media_next_video_frame(s_ok.id(), h_ok, &mut |off, len| {
                read_slice(&small_bytes, off, len)
            })
            .unwrap()
        {
            host.media_release_video_frame(
                s_ok.id(),
                h_ok,
                f.meta.lease.id,
                f.meta.lease.generation,
            )
            .unwrap();
            recovered += 1;
        }
        assert_eq!(recovered, 30);
        host.media_close_helper_session(s_ok.id(), h_ok).unwrap();

        // Confirmar que ningún lease falso sobrevive tras cerrar.
        assert_eq!(
            host.media_release_video_frame(
                s_ok.id(),
                h_ok,
                MediaFrameLeaseId(1),
                MediaGeneration(1)
            ),
            Err(MediaError::DecoderNotFound)
        );

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    fn decode_raw_pcm_f32le(mp4: &std::path::Path, out_pcm: &std::path::Path) -> Vec<f32> {
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-xerror", "-threads", "2", "-i"])
            .arg(mp4)
            .args([
                "-map",
                "0:a",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-c:a",
                "pcm_f32le",
                "-f",
                "f32le",
            ])
            .arg(out_pcm)
            .status()
            .expect("ejecutar ffmpeg pcm_f32le de referencia");
        assert!(status.success(), "ffmpeg pcm_f32le falló");
        let bytes = fs::read(out_pcm).unwrap();
        assert_eq!(bytes.len() % 4, 0);
        bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }

    fn rms(samples: &[f32]) -> f64 {
        assert!(!samples.is_empty());
        let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum_sq / samples.len() as f64).sqrt()
    }

    #[test]
    fn media_aac_known_samples() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wasos-med04-aac-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mp4_path = generate_mp4_with_options(&dir, "med00_3s.mp4", 1280, 720, 3, 0);
        let mp4_bytes = fs::read(&mp4_path).unwrap();
        let ref_pcm = decode_raw_pcm_f32le(&mp4_path, &dir.join("ref.pcm"));
        let ref_frames_per_ch = ref_pcm.len() / 2;
        assert_eq!(ref_pcm.len() % 2, 0);
        assert!(
            (144_000..=145_024).contains(&ref_frames_per_ch),
            "referencia MED00 fuera de rango de recorte AAC (144k..=145024): {ref_frames_per_ch}"
        );

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        host.configure_media_helper(&helper, Duration::from_secs(10), 512 * 1024)
            .unwrap();

        let target = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let h = host.media_open_helper_session(s1.id()).unwrap();
        let info = host
            .media_open_aac_audio(
                s1.id(),
                h,
                mp4_bytes.len() as u64,
                target,
                64 * 1024,
                &mut |off, len| read_slice(&mp4_bytes, off, len),
            )
            .expect("abrir pista AAC");
        assert_eq!(info.format, target);
        assert!(info.max_chunk_bytes <= 16 * 1024);

        let mut decoded_samples = Vec::<f32>::with_capacity(144_000 * 2);
        let mut chunks = 0usize;
        let mut prev_pts_ms: Option<u64> = None;

        loop {
            match host
                .media_next_audio_frame(s1.id(), h, &mut |off, len| {
                    read_slice(&mp4_bytes, off, len)
                })
                .expect("decodificar bloque AAC")
            {
                wasos_app::AudioFramePoll::Frame(frame) => {
                    assert_eq!(frame.meta.format, target);
                    assert_eq!(frame.data.len(), frame.meta.byte_len);
                    assert!(frame.meta.byte_len <= info.max_chunk_bytes);
                    if let Some(prev) = prev_pts_ms {
                        assert!(
                            frame.meta.pts_ms >= prev,
                            "pts_ms retrocedió: {prev} -> {}",
                            frame.meta.pts_ms
                        );
                    }
                    prev_pts_ms = Some(frame.meta.pts_ms);

                    if chunks == 0 {
                        // Exigir liberación antes de reutilizar espacio.
                        assert_eq!(
                            host.media_next_audio_frame(s1.id(), h, &mut |off, len| {
                                read_slice(&mp4_bytes, off, len)
                            }),
                            Err(MediaError::BufferFull)
                        );
                        assert_eq!(
                            host.media_release_audio_frame(
                                s2.id(),
                                h,
                                frame.meta.lease.id,
                                frame.meta.lease.generation
                            ),
                            Err(MediaError::WrongOwner)
                        );
                        assert_eq!(
                            host.media_release_audio_frame(
                                s1.id(),
                                h,
                                frame.meta.lease.id,
                                MediaGeneration(frame.meta.lease.generation.0 + 1)
                            ),
                            Err(MediaError::StaleGeneration)
                        );
                    }

                    for b in frame.data.chunks_exact(4) {
                        let s = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        assert!(s.is_finite(), "muestra no finita");
                        decoded_samples.push(s);
                    }
                    let lease = frame.meta.lease;
                    host.media_release_audio_frame(s1.id(), h, lease.id, lease.generation)
                        .expect("liberar bloque AAC");
                    if chunks == 0 {
                        assert_eq!(
                            host.media_release_audio_frame(s1.id(), h, lease.id, lease.generation),
                            Err(MediaError::LeaseAlreadyReleased)
                        );
                    }
                    chunks += 1;
                }
                wasos_app::AudioFramePoll::Eof => break,
            }
        }

        let frames_per_ch = decoded_samples.len() / 2;
        assert_eq!(decoded_samples.len() % 2, 0);
        // Comprobar duración (~3.0 s) y coincidencia exacta de muestras/canal con ffmpeg.
        assert_eq!(
            frames_per_ch, ref_frames_per_ch,
            "frames/canal difieren de referencia ffmpeg (dec={frames_per_ch}, ref={ref_frames_per_ch})"
        );
        let dur_ms = (frames_per_ch as u64) * 1_000 / 48_000;
        assert!(
            (3_000..=3_025).contains(&dur_ms),
            "duración inesperada: {dur_ms} ms"
        );

        let dec_rms = rms(&decoded_samples);
        let ref_rms = rms(&ref_pcm);
        assert!(dec_rms > 0.05, "señal silenciosa: rms={dec_rms}");
        assert!(
            (dec_rms - ref_rms).abs() < 0.005,
            "RMS difiere de referencia: dec={dec_rms} ref={ref_rms}"
        );

        let max_abs_diff = decoded_samples
            .iter()
            .zip(ref_pcm.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_abs_diff < 1e-4,
            "desviación máxima respecto a ffmpeg PCM: {max_abs_diff}"
        );

        host.media_close_helper_session(s1.id(), h).unwrap();
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }

    #[test]
    fn media_aac_queue_attack() {
        let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(live_children().is_empty());

        let helper = real_media_helper();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-med04-queue-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mp4_path = generate_mp4_with_options(&dir, "med00_3s.mp4", 320, 240, 3, 0);
        let mp4_bytes = fs::read(&mp4_path).unwrap();

        let host = wasos_app::boot().unwrap();
        let s_ok = host.open_session().unwrap();
        let s_atk = host.open_session().unwrap();
        host.configure_media_helper(&helper, Duration::from_secs(5), 512 * 1024)
            .unwrap();

        let target = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let max_queued_bytes = 32 * 1024;
        let h_ok = host.media_open_helper_session(s_ok.id()).unwrap();
        host.media_open_aac_audio(
            s_ok.id(),
            h_ok,
            mp4_bytes.len() as u64,
            target,
            max_queued_bytes,
            &mut |off, len| read_slice(&mp4_bytes, off, len),
        )
        .unwrap();

        // 1. Detener al consumidor e intentar inundar la cola.
        let mut produced_before_stall = 0usize;
        loop {
            match host.media_pump_audio_queue(s_ok.id(), h_ok, &mut |off, len| {
                read_slice(&mp4_bytes, off, len)
            }) {
                Ok(true) => produced_before_stall += 1,
                Ok(false) => panic!("EOF inesperado antes de llenar cola"),
                Err(MediaError::BufferFull) => break,
                Err(other) => panic!("error inesperado al llenar cola: {other:?}"),
            }
        }
        assert!(produced_before_stall > 0);
        let stalled_stats = host.media_audio_queue_stats(s_ok.id(), h_ok).unwrap();
        assert!(stalled_stats.queued_bytes > 0);
        assert!(stalled_stats.queued_bytes <= max_queued_bytes);
        assert!(stalled_stats.peak_in_flight_bytes <= max_queued_bytes);
        assert!(!stalled_stats.active_lease);

        // Varios reintentos adicionales con consumidor detenido NO piden más trabajo al auxiliar.
        for _ in 0..20 {
            assert_eq!(
                host.media_pump_audio_queue(s_ok.id(), h_ok, &mut |off, len| {
                    read_slice(&mp4_bytes, off, len)
                }),
                Err(MediaError::BufferFull)
            );
        }
        let after_attack = host.media_audio_queue_stats(s_ok.id(), h_ok).unwrap();
        assert_eq!(after_attack.queued_bytes, stalled_stats.queued_bytes);
        assert_eq!(after_attack.helper_requests, stalled_stats.helper_requests);
        assert!(after_attack.peak_in_flight_bytes <= max_queued_bytes);

        // 2. Reanudar consumidor y comprobar progreso hasta drenar / cancelar.
        let first = host
            .media_pop_audio_queue(s_ok.id(), h_ok)
            .unwrap()
            .expect("bloque en cola");
        assert!(!first.data.is_empty());
        let after_pop = host.media_audio_queue_stats(s_ok.id(), h_ok).unwrap();
        assert!(after_pop.queued_bytes < stalled_stats.queued_bytes);

        // Ahora vuelve a admitir producción sin superar nunca max_queued_bytes.
        let mut total_bytes_consumed = first.data.len();
        let mut peak_seen = after_attack.peak_in_flight_bytes;
        for _ in 0..4 {
            if let Ok(true) = host.media_pump_audio_queue(s_ok.id(), h_ok, &mut |off, len| {
                read_slice(&mp4_bytes, off, len)
            }) {}
            let st = host.media_audio_queue_stats(s_ok.id(), h_ok).unwrap();
            assert!(st.queued_bytes <= max_queued_bytes);
            peak_seen = peak_seen.max(st.peak_in_flight_bytes);
            if let Some(chunk) = host.media_pop_audio_queue(s_ok.id(), h_ok).unwrap() {
                total_bytes_consumed += chunk.data.len();
            }
        }
        assert!(total_bytes_consumed > first.data.len());
        assert!(peak_seen <= max_queued_bytes);

        // 3. Rechazar muestras NaN y frecuencia incompatible desde auxiliares maliciosos.
        let bad_nan = write_helper("aac-nan", "audio-bad-nan");
        host.configure_media_helper(&bad_nan.0, Duration::from_millis(1_000), 64 * 1024)
            .unwrap();
        let h_nan = host.media_open_helper_session(s_atk.id()).unwrap();
        host.media_open_aac_audio(s_atk.id(), h_nan, 1024, target, 32 * 1024, &mut |_, _| {
            Ok(vec![0; 1])
        })
        .unwrap();
        assert_eq!(
            host.media_next_audio_frame(s_atk.id(), h_nan, &mut |_, _| Ok(vec![0; 1])),
            Err(MediaError::InvalidPacket)
        );
        assert_eq!(live_children().len(), 1);

        let wrong_rate = write_helper("aac-rate", "audio-wrong-rate");
        host.configure_media_helper(&wrong_rate.0, Duration::from_millis(1_000), 64 * 1024)
            .unwrap();
        let h_rate = host.media_open_helper_session(s_atk.id()).unwrap();
        assert_eq!(
            host.media_open_aac_audio(s_atk.id(), h_rate, 1024, target, 32 * 1024, &mut |_, _| Ok(
                vec![0; 1]
            ),),
            Err(MediaError::InvalidConfig)
        );
        assert_eq!(live_children().len(), 1);

        // 4. Cancelar a mitad de reproducción libera cola, proceso y cuotas.
        host.media_close_helper_session(s_ok.id(), h_ok).unwrap();
        assert_eq!(
            host.media_audio_queue_stats(s_ok.id(), h_ok),
            Err(MediaError::DecoderNotFound)
        );
        assert!(live_children().is_empty());

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    }
}

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
mod playback_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use wasos_protocol::{
        AppRoute, AudioFormat, AudioSampleFormat, MediaBufferLease, MediaDecoderId, MediaError,
        MediaFrameLeaseId, MediaGeneration, MediaLimits, MediaPixelFormat, MediaPlaneLayout,
        MediaTrackId, MediaVideoFrame, NavGeneration, VerifiedOrigin,
    };

    static PB_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn synthetic_yuv_frame(
        session: wasos_protocol::SessionId,
        lease_id: u64,
        generation: MediaGeneration,
        w: u32,
        h: u32,
        pts_ms: u64,
        fill: u8,
    ) -> wasos_app::DecodedVideoFrame {
        let y_len = (w * h) as usize;
        let uv_len = ((w / 2) * (h / 2)) as usize;
        let total = y_len + uv_len * 2;
        let mut data = vec![fill; total];
        // Marca distinta por plano para comprobar copia exacta.
        for b in &mut data[y_len..y_len + uv_len] {
            *b = fill.wrapping_add(1);
        }
        for b in &mut data[y_len + uv_len..] {
            *b = fill.wrapping_add(2);
        }
        let lease = MediaBufferLease::new(
            MediaFrameLeaseId(lease_id),
            session,
            MediaDecoderId(1),
            generation,
            MediaTrackId(1),
            total,
        )
        .unwrap();
        let y = MediaPlaneLayout::new(0, w as usize, w as usize, h).unwrap();
        let u = MediaPlaneLayout::new(y_len, (w / 2) as usize, (w / 2) as usize, h / 2).unwrap();
        let v = MediaPlaneLayout::new(y_len + uv_len, (w / 2) as usize, (w / 2) as usize, h / 2)
            .unwrap();
        let meta = MediaVideoFrame::new(
            lease,
            MediaPixelFormat::Yuv420p,
            w,
            h,
            pts_ms as i64,
            pts_ms,
            33,
            3,
            [y, u, v],
            &MediaLimits::default(),
        )
        .unwrap();
        wasos_app::DecodedVideoFrame { meta, data }
    }

    fn synthetic_pcm_chunk(
        session: wasos_protocol::SessionId,
        lease_id: u64,
        generation: MediaGeneration,
        frames: u32,
        pts_ms: u64,
    ) -> wasos_app::DecodedAudioFrame {
        let format = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let byte_len = frames as usize * format.bytes_per_frame();
        let mut data = Vec::with_capacity(byte_len);
        for i in 0..frames {
            let s = ((i as f32) * 0.01).sin() * 0.1;
            data.extend_from_slice(&s.to_le_bytes());
            data.extend_from_slice(&s.to_le_bytes());
        }
        let lease = MediaBufferLease::new(
            MediaFrameLeaseId(lease_id),
            session,
            MediaDecoderId(1),
            generation,
            MediaTrackId(2),
            byte_len,
        )
        .unwrap();
        let meta = wasos_protocol::MediaAudioFrame::new(
            lease,
            format,
            frames,
            0,
            byte_len,
            pts_ms as i64,
            pts_ms,
            frames as u64,
            &MediaLimits::default(),
        )
        .unwrap();
        wasos_app::DecodedAudioFrame { meta, data }
    }

    fn real_media_helper() -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .to_path_buf();
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target"));
        let bin = target_dir.join("wasos-media-helper");
        let status = std::process::Command::new("bash")
            .current_dir(&root)
            .arg("scripts/build-media-helper.sh")
            .status()
            .expect("ejecutar scripts/build-media-helper.sh");
        assert!(status.success());
        bin
    }

    #[test]
    fn media_host_clock_and_planes() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let entry = host
            .host_navigate(s1.id(), origin, AppRoute::parse("/").unwrap())
            .unwrap();
        let nav_gen = entry.generation;

        let audio_fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let (w, h) = (64u32, 64u32);
        let frame_bytes = (w * h * 3 / 2) as usize;
        let pb = host
            .media_playback_open(s1.id(), nav_gen, w, h, Some(audio_fmt))
            .expect("abrir coordinación media/audio/gpu");

        let info0 = host.media_playback_info(s1.id(), pb).unwrap();
        assert_eq!(info0.generation, MediaGeneration(1));
        assert_eq!(info0.nav_generation, nav_gen);
        assert!(info0.plane_handles.is_some());
        let stream = info0.audio_stream.expect("pista de audio abierta");
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, frame_bytes);
        assert_eq!(host.audio_stats().unwrap().active_streams, 1);

        // Aislamiento entre sesiones.
        assert_eq!(
            host.media_playback_info(s2.id(), pb),
            Err(MediaError::WrongOwner)
        );

        // Encolar 4 frames (0, 33, 66, 100 ms) y PCM equivalente a 100 ms (4800 muestras).
        for (i, pts_ms) in [0u64, 33, 66, 100].into_iter().enumerate() {
            host.media_playback_submit_video(
                s1.id(),
                pb,
                MediaGeneration(1),
                nav_gen,
                synthetic_yuv_frame(
                    s1.id(),
                    (i + 1) as u64,
                    MediaGeneration(1),
                    w,
                    h,
                    pts_ms,
                    (i as u8) * 20,
                ),
            )
            .unwrap();
        }
        // Un quinto frame supera la cola acotada (4).
        assert_eq!(
            host.media_playback_submit_video(
                s1.id(),
                pb,
                MediaGeneration(1),
                nav_gen,
                synthetic_yuv_frame(s1.id(), 99, MediaGeneration(1), w, h, 133, 99),
            ),
            Err(MediaError::BufferFull)
        );

        let pcm = synthetic_pcm_chunk(s1.id(), 10, MediaGeneration(1), 4_800, 0);
        let pcm_len = pcm.data.len() as u64;
        host.media_playback_submit_audio(s1.id(), pb, MediaGeneration(1), nav_gen, pcm)
            .unwrap();

        // Con el reloj PCM detenido en 0 ms, solo se presenta el frame 0.
        let t0 = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(t0.clock_ms, 0);
        assert_eq!(t0.last_presented_pts_ms, Some(0));
        assert_eq!(t0.frames_presented, 1);
        assert_eq!(t0.frames_dropped_late, 0);
        assert_eq!(t0.video_bytes_copied, frame_bytes as u64);
        assert_eq!(t0.audio_bytes_copied, pcm_len);

        // Repetir tick con reloj detenido no cambia la imagen.
        let t0b = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(t0b.last_presented_pts_ms, Some(0));
        assert_eq!(t0b.frames_presented, 1);

        // Avanzar reloj PCM 33 ms (1600 muestras @ 48 kHz) => presenta frame 33 ms.
        host.audio_drain_stream(stream, 1_600).unwrap();
        let t1 = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(t1.clock_ms, 33);
        assert_eq!(t1.last_presented_pts_ms, Some(33));
        assert_eq!(t1.frames_presented, 2);
        assert_eq!(t1.frames_dropped_late, 0);

        // Avanzar reloj PCM hasta 100 ms (+3200 muestras) => salta 66 ms y muestra 100 ms.
        host.audio_drain_stream(stream, 3_200).unwrap();
        let t2 = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(t2.clock_ms, 100);
        assert_eq!(t2.last_presented_pts_ms, Some(100));
        assert_eq!(t2.frames_presented, 3);
        assert_eq!(t2.frames_dropped_late, 1);
        assert_eq!(t2.video_bytes_copied, (frame_bytes as u64) * 3);

        // En pausa la imagen permanece aunque llegue un frame ya vencido.
        host.media_playback_set_paused(s1.id(), pb, true).unwrap();
        host.media_playback_submit_video(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav_gen,
            synthetic_yuv_frame(s1.id(), 20, MediaGeneration(1), w, h, 90, 200),
        )
        .unwrap();
        let tp = host.media_playback_tick(s1.id(), pb).unwrap();
        assert!(tp.paused);
        assert_eq!(tp.last_presented_pts_ms, Some(100));
        assert_eq!(tp.frames_presented, 3);

        // Integración rápida con un frame real H.264 del auxiliar nativo.
        let helper = real_media_helper();
        let n = PB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-med04a-real-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mp4 = dir.join("clip.mp4");
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64:rate=30",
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
            ])
            .arg(&mp4)
            .status()
            .unwrap();
        assert!(st.success());
        let mp4_bytes = fs::read(&mp4).unwrap();
        host.configure_media_helper(&helper, Duration::from_secs(5), 512 * 1024)
            .unwrap();
        let h_dec = host.media_open_helper_session(s1.id()).unwrap();
        host.media_open_h264_video(s1.id(), h_dec, mp4_bytes.len() as u64, &mut |off, len| {
            let start = off as usize;
            Ok(mp4_bytes[start..start + len].to_vec())
        })
        .unwrap();
        let wasos_app::VideoFramePoll::Frame(real_f) = host
            .media_next_video_frame(s1.id(), h_dec, &mut |off, len| {
                let start = off as usize;
                Ok(mp4_bytes[start..start + len].to_vec())
            })
            .unwrap()
        else {
            panic!("esperaba frame H.264 real");
        };
        let real_lease = real_f.meta.lease;
        let gen2 = host.media_playback_seek(s1.id(), pb, 0).unwrap();
        host.media_playback_set_paused(s1.id(), pb, false).unwrap();
        host.media_playback_submit_video(s1.id(), pb, gen2, nav_gen, real_f)
            .unwrap();
        host.media_release_video_frame(s1.id(), h_dec, real_lease.id, real_lease.generation)
            .unwrap();
        let tr = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(tr.last_presented_pts_ms, Some(0));
        host.media_close_helper_session(s1.id(), h_dec).unwrap();

        // Cerrar libera planos GPU, stream de audio y colas.
        host.media_playback_close(s1.id(), pb).unwrap();
        let stats = host.media_playback_stats();
        assert_eq!(stats.active_playbacks, 0);
        assert_eq!(stats.active_plane_textures, 0);
        assert_eq!(stats.active_audio_streams, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_host_stale_output() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let nav1 = host
            .host_navigate(s1.id(), origin.clone(), AppRoute::parse("/a").unwrap())
            .unwrap()
            .generation;

        let audio_fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let (w, h) = (64u32, 64u32);
        let pb = host
            .media_playback_open(s1.id(), nav1, w, h, Some(audio_fmt))
            .unwrap();
        let old_stream = host
            .media_playback_info(s1.id(), pb)
            .unwrap()
            .audio_stream
            .unwrap();

        // Encolar frame y audio en generación 1 antes de buscar.
        host.media_playback_submit_video(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav1,
            synthetic_yuv_frame(s1.id(), 1, MediaGeneration(1), w, h, 33, 10),
        )
        .unwrap();
        host.media_playback_submit_audio(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav1,
            synthetic_pcm_chunk(s1.id(), 2, MediaGeneration(1), 1_600, 0),
        )
        .unwrap();
        let _ = host.media_playback_tick(s1.id(), pb).unwrap();

        // 1. Buscar avanza generación e invalida vídeo y audio anteriores.
        let gen2 = host.media_playback_seek(s1.id(), pb, 1_500).unwrap();
        assert_eq!(gen2, MediaGeneration(2));
        let after_seek = host.media_playback_info(s1.id(), pb).unwrap();
        assert_eq!(after_seek.pending_video_frames, 0);
        assert_eq!(after_seek.pending_audio_bytes, 0);
        assert_eq!(after_seek.last_presented_pts_ms, None);
        assert_ne!(after_seek.audio_stream.unwrap(), old_stream);

        // Salida tardía de generación 1 rechazada para vídeo y audio.
        assert_eq!(
            host.media_playback_submit_video(
                s1.id(),
                pb,
                MediaGeneration(1),
                nav1,
                synthetic_yuv_frame(s1.id(), 3, MediaGeneration(1), w, h, 66, 20),
            ),
            Err(MediaError::StaleGeneration)
        );
        assert_eq!(
            host.media_playback_submit_audio(
                s1.id(),
                pb,
                MediaGeneration(1),
                nav1,
                synthetic_pcm_chunk(s1.id(), 4, MediaGeneration(1), 1_600, 33),
            ),
            Err(MediaError::StaleGeneration)
        );
        let rejected = host.media_playback_info(s1.id(), pb).unwrap();
        assert_eq!(rejected.stale_outputs_rejected, 2);

        // Salida de generación 2 aceptada y presentada en su posición (1500 ms).
        host.media_playback_submit_video(
            s1.id(),
            pb,
            gen2,
            nav1,
            synthetic_yuv_frame(s1.id(), 5, gen2, w, h, 1_500, 42),
        )
        .unwrap();
        let after_v2 = host.media_playback_tick(s1.id(), pb).unwrap();
        assert_eq!(after_v2.last_presented_pts_ms, Some(1_500));
        assert_eq!(after_v2.frames_presented, 1);

        // 2. Navegar invalida el playback y libera GPU y audio inmediatamente.
        let nav2 = host
            .host_navigate(s1.id(), origin, AppRoute::parse("/b").unwrap())
            .unwrap()
            .generation;
        assert_ne!(nav2, nav1);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(host.media_playback_stats().active_plane_textures, 0);
        assert_eq!(host.media_playback_stats().active_audio_streams, 0);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);

        // Salida tardía tras navegación rechazada sin recrear recursos.
        assert_eq!(
            host.media_playback_submit_video(
                s1.id(),
                pb,
                gen2,
                nav1,
                synthetic_yuv_frame(s1.id(), 6, gen2, w, h, 1_533, 55),
            ),
            Err(MediaError::DecoderNotFound)
        );
        assert_eq!(
            host.media_playback_tick(s1.id(), pb),
            Err(MediaError::DecoderNotFound)
        );

        // 3. Reapertura y cierre tras retirada de audio/gpu sin fugas ni pánicos.
        let pb2 = host
            .media_playback_open(s1.id(), nav2, w, h, Some(audio_fmt))
            .unwrap();
        assert!(host.remove_audio());
        assert!(host.remove_gpu());
        assert!(host.remove_media());
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        assert_eq!(
            host.media_playback_open(s1.id(), NavGeneration(nav2.0), w, h, Some(audio_fmt)),
            Err(MediaError::Unavailable)
        );
        assert_eq!(
            host.media_playback_close(s1.id(), pb2),
            Err(MediaError::DecoderNotFound)
        );

        host.shutdown();
    }
}

#[cfg(all(
    feature = "media",
    feature = "audio",
    feature = "gpu",
    feature = "abi",
    unix
))]
mod wasm_media_tests {
    use wasos_abi::AbiStatus;
    use wasos_protocol::{
        AppRoute, AudioFormat, AudioSampleFormat, MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES,
        MediaAbiFrameMeta, MediaAbiInfo, MediaBufferLease, MediaDecoderId, MediaError,
        MediaFrameLeaseId, MediaGeneration, MediaLimits, MediaPixelFormat, MediaPlaneLayout,
        MediaPollStatus, MediaTrackId, MediaTrackKind, MediaVideoFrame, VerifiedOrigin,
    };

    const MEDIA_V1_HELPERS: &str = r#"
                (global $next_req (mut i64) (i64.const 1))
                (func $m_open (param $src i64) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 40))
                    (i64.store (i32.const 8208) (local.get $src))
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
    "#;

    fn compile(wat_src: &str) -> Vec<u8> {
        wat::parse_str(wat_src).unwrap()
    }

    fn synthetic_yuv_frame(
        session: wasos_protocol::SessionId,
        lease_id: u64,
        generation: MediaGeneration,
        w: u32,
        h: u32,
        pts_ms: u64,
        fill: u8,
    ) -> wasos_app::DecodedVideoFrame {
        let y_len = (w * h) as usize;
        let uv_len = ((w / 2) * (h / 2)) as usize;
        let total = y_len + uv_len * 2;
        let data = vec![fill; total];
        let lease = MediaBufferLease::new(
            MediaFrameLeaseId(lease_id),
            session,
            MediaDecoderId(1),
            generation,
            MediaTrackId(1),
            total,
        )
        .unwrap();
        let y = MediaPlaneLayout::new(0, w as usize, w as usize, h).unwrap();
        let u = MediaPlaneLayout::new(y_len, (w / 2) as usize, (w / 2) as usize, h / 2).unwrap();
        let v = MediaPlaneLayout::new(y_len + uv_len, (w / 2) as usize, (w / 2) as usize, h / 2)
            .unwrap();
        let meta = MediaVideoFrame::new(
            lease,
            MediaPixelFormat::Yuv420p,
            w,
            h,
            pts_ms as i64,
            pts_ms,
            33,
            3,
            [y, u, v],
            &MediaLimits::default(),
        )
        .unwrap();
        wasos_app::DecodedVideoFrame { meta, data }
    }

    fn synthetic_pcm_chunk(
        session: wasos_protocol::SessionId,
        lease_id: u64,
        generation: MediaGeneration,
        frames: u32,
    ) -> wasos_app::DecodedAudioFrame {
        let format = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let byte_len = frames as usize * format.bytes_per_frame();
        let mut data = Vec::with_capacity(byte_len);
        for i in 0..frames {
            let s = ((i as f32) * 0.01).sin() * 0.1;
            data.extend_from_slice(&s.to_le_bytes());
            data.extend_from_slice(&s.to_le_bytes());
        }
        let lease = MediaBufferLease::new(
            MediaFrameLeaseId(lease_id),
            session,
            MediaDecoderId(1),
            generation,
            MediaTrackId(2),
            byte_len,
        )
        .unwrap();
        let meta = wasos_protocol::MediaAudioFrame::new(
            lease,
            format,
            frames,
            0,
            byte_len,
            0,
            0,
            frames as u64,
            &MediaLimits::default(),
        )
        .unwrap();
        wasos_app::DecodedAudioFrame { meta, data }
    }

    fn read_info_log(logs: &[String], key: &str) -> i64 {
        for line in logs {
            if let Some(rest) = line.strip_prefix(key) {
                return rest.parse().unwrap();
            }
        }
        panic!("falta log {key} en {logs:?}");
    }

    #[test]
    fn wasm_media_texture_clock() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let nav_gen = host
            .host_navigate(s1.id(), origin, AppRoute::parse("/").unwrap())
            .unwrap()
            .generation;

        let audio_fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let (w, h) = (64u32, 64u32);
        let frame_bytes = (w * h * 3 / 2) as usize;
        let pb = host
            .media_playback_open(s1.id(), nav_gen, w, h, Some(audio_fmt))
            .unwrap();
        let stream = host
            .media_playback_info(s1.id(), pb)
            .unwrap()
            .audio_stream
            .unwrap();
        let src_token = host.media_grant_source(s1.id(), nav_gen, pb).unwrap();

        host.media_playback_submit_video(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav_gen,
            synthetic_yuv_frame(s1.id(), 1, MediaGeneration(1), w, h, 0, 11),
        )
        .unwrap();
        host.media_playback_submit_video(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav_gen,
            synthetic_yuv_frame(s1.id(), 2, MediaGeneration(1), w, h, 33, 22),
        )
        .unwrap();
        host.media_playback_submit_audio(
            s1.id(),
            pb,
            MediaGeneration(1),
            nav_gen,
            synthetic_pcm_chunk(s1.id(), 3, MediaGeneration(1), 4_800),
        )
        .unwrap();

        // Módulo WAT mínimo que usa únicamente referencias opacas (sin rutas ni píxeles).
        // Layout en memoria lineal:
        //   0..48: MediaAbiInfo
        //   64..96: MediaAbiFrameMeta
        //   128..160: etiqueta de log
        let ok = AbiStatus::Ok.as_i32();
        let wasm = compile(&format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
                (import "wasos_v1" "handle_close" (func $m_close (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (global $src i64 (i64.const {src_token}))
                (global $handle (mut i64) (i64.const 0))
                (global $step (mut i32) (i32.const 0))
                (global $last_lease (mut i64) (i64.const 0))
                (global $last_gen (mut i64) (i64.const 0))
                {MEDIA_V1_HELPERS}
                (func $m_info (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 1) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_pause (param $h i64) (param $p i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 2) (i64.extend_i32_s (local.get $p)) (i32.const 0) (i32.const 0))
                )
                (func $m_seek (param $h i64) (param $pos i64) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 43))
                    (i64.store (i32.const 8208) (local.get $h))
                    (i64.store (i32.const 8224) (local.get $pos))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -5)))
                    )
                    (i32.load (i32.const 8264))
                )
                (func $m_poll (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 5) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_rel (param $h i64) (param $lease i64) (param $gen i64) (result i32)
                    (i64.store (i32.const 8320) (local.get $gen))
                    (call $media_ctrl (local.get $h) (i32.const 6) (local.get $lease) (i32.const 8320) (i32.const 8))
                )
                (data (i32.const 128) "open_ok")
                (data (i32.const 140) "info_ok")
                (data (i32.const 152) "poll_ok")
                (data (i32.const 164) "rel_ok")
                (data (i32.const 176) "close_ok")
                (data (i32.const 188) "seek_ok")
                (data (i32.const 200) "pause_ok")
                (data (i32.const 212) "pending")
                (func (export "wasos_init") (param i32 i32)
                    (local $h i64)
                    (local.set $h (call $m_open (global.get $src)))
                    (if (i64.le_s (local.get $h) (i64.const 0)) (then unreachable))
                    (global.set $handle (local.get $h))
                    (drop (call $log (i32.const 128) (i32.const 7)))
                )
                (func (export "wasos_frame") (param i32)
                    (local $rc i32)
                    (local $st i32)
                    (local.set $st (global.get $step))
                    (global.set $step (i32.add (local.get $st) (i32.const 1)))

                    (if (i32.eq (local.get $st) (i32.const 0)) (then
                        ;; Frame 0: leer info (reloj 0 ms) y sondear frame listo 0.
                        (local.set $rc (call $m_info (global.get $handle) (i32.const 0) (i32.const {MEDIA_ABI_INFO_BYTES})))
                        (if (i32.ne (local.get $rc) (i32.const {MEDIA_ABI_INFO_BYTES})) (then unreachable))
                        (drop (call $log (i32.const 140) (i32.const 7)))
                        (local.set $rc (call $m_poll (global.get $handle) (i32.const 64) (i32.const {MEDIA_ABI_FRAME_META_BYTES})))
                        (if (i32.ne (local.get $rc) (i32.const 1)) (then unreachable))
                        (global.set $last_lease (i64.load (i32.const 64)))
                        (global.set $last_gen (i64.load (i32.const 80)))
                        (drop (call $log (i32.const 152) (i32.const 7)))
                        ;; Segundo sondeo sin liberar debe devolver Pending (0).
                        (local.set $rc (call $m_poll (global.get $handle) (i32.const 256) (i32.const {MEDIA_ABI_FRAME_META_BYTES})))
                        (if (i32.ne (local.get $rc) (i32.const 0)) (then unreachable))
                        (drop (call $log (i32.const 212) (i32.const 7)))
                        ;; Liberar lease 1.
                        (local.set $rc (call $m_rel (global.get $handle) (global.get $last_lease) (global.get $last_gen)))
                        (if (i32.ne (local.get $rc) (i32.const {ok})) (then unreachable))
                        (drop (call $log (i32.const 164) (i32.const 6)))
                        (return)
                    ))

                    (if (i32.eq (local.get $st) (i32.const 1)) (then
                        ;; Frame 1 (reloj PCM avanzado a 33 ms): consultar info + poll frame 33 ms + pause.
                        (local.set $rc (call $m_info (global.get $handle) (i32.const 0) (i32.const {MEDIA_ABI_INFO_BYTES})))
                        (if (i32.ne (local.get $rc) (i32.const {MEDIA_ABI_INFO_BYTES})) (then unreachable))
                        (if (i64.ne (i64.load (i32.const 24)) (i64.const 33)) (then unreachable))
                        (local.set $rc (call $m_poll (global.get $handle) (i32.const 64) (i32.const {MEDIA_ABI_FRAME_META_BYTES})))
                        (if (i32.ne (local.get $rc) (i32.const 1)) (then unreachable))
                        (if (i64.ne (i64.load (i32.const 72)) (i64.const 33)) (then unreachable))
                        (local.set $rc (call $m_rel (global.get $handle) (i64.load (i32.const 64)) (i64.load (i32.const 80))))
                        (if (i32.ne (local.get $rc) (i32.const {ok})) (then unreachable))
                        (local.set $rc (call $m_pause (global.get $handle) (i32.const 1)))
                        (if (i32.ne (local.get $rc) (i32.const {ok})) (then unreachable))
                        (drop (call $log (i32.const 200) (i32.const 8)))
                        (return)
                    ))

                    (if (i32.eq (local.get $st) (i32.const 2)) (then
                        ;; Frame 2: seek avanza generación y close libera GPU + audio.
                        (local.set $rc (call $m_seek (global.get $handle) (i64.const 500)))
                        (if (i32.ne (local.get $rc) (i32.const {ok})) (then unreachable))
                        (drop (call $log (i32.const 188) (i32.const 7)))
                        ;; Liberar lease viejo tras seek devuelve STALE_GEN o INVALID_ARG.
                        (local.set $rc (call $m_rel (global.get $handle) (global.get $last_lease) (global.get $last_gen)))
                        (if (i32.ge_s (local.get $rc) (i32.const 0)) (then unreachable))
                        (local.set $rc (call $m_close (global.get $handle)))
                        (if (i32.ne (local.get $rc) (i32.const {ok})) (then unreachable))
                        (drop (call $log (i32.const 176) (i32.const 8)))
                        (return)
                    ))
                )
            )"#
        ));

        let id = host.spawn_abi_app(s1.id(), &wasm, 64, 64).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, frame_bytes);

        let r0 = host.step_abi_app(s1.id(), id, 16, 0, vec![]).unwrap();
        assert!(r0.logs.iter().any(|l| l == "info_ok"));
        assert!(r0.logs.iter().any(|l| l == "poll_ok"));
        assert!(r0.logs.iter().any(|l| l == "pending"));
        assert!(r0.logs.iter().any(|l| l == "rel_ok"));
        let info_after_0 = host.media_playback_info(s1.id(), pb).unwrap();
        assert_eq!(info_after_0.clock_ms, 0);
        assert_eq!(info_after_0.last_presented_pts_ms, Some(0));
        assert_eq!(info_after_0.video_bytes_copied, frame_bytes as u64);

        // Avanzar reloj PCM real 33 ms (1600 muestras @ 48 kHz).
        host.audio_drain_stream(stream, 1_600).unwrap();
        let r1 = host.step_abi_app(s1.id(), id, 16, 33, vec![]).unwrap();
        assert!(r1.logs.iter().any(|l| l == "pause_ok"));
        let info_after_1 = host.media_playback_info(s1.id(), pb).unwrap();
        assert!(info_after_1.paused);
        assert_eq!(info_after_1.clock_ms, 33);
        assert_eq!(info_after_1.last_presented_pts_ms, Some(33));
        assert_eq!(info_after_1.video_bytes_copied, (frame_bytes as u64) * 2);

        // Seek + close liberan texturas GPU y stream de audio.
        let r2 = host.step_abi_app(s1.id(), id, 16, 50, vec![]).unwrap();
        assert!(r2.logs.iter().any(|l| l == "seek_ok"));
        assert!(r2.logs.iter().any(|l| l == "close_ok"));
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);

        host.destroy_abi_app(s1.id(), id).unwrap();
        // Comprobar también round-trip de encode/decode de los bloques ABI fijos.
        let encoded_info = MediaAbiInfo {
            state: wasos_protocol::MediaStreamState::Playing,
            has_video: true,
            has_audio: true,
            eof: false,
            width: w,
            height: h,
            sample_rate_hz: 48_000,
            channels: 2,
            position_ms: 33,
            duration_ms: Some(3_000),
            generation: MediaGeneration(2),
        }
        .encode();
        assert_eq!(MediaAbiInfo::decode(&encoded_info).unwrap().position_ms, 33);
        let encoded_meta = MediaAbiFrameMeta {
            lease_id: MediaFrameLeaseId(1),
            pts_ms: 33,
            generation: MediaGeneration(2),
            kind: MediaTrackKind::Video,
            status: MediaPollStatus::Ready,
        }
        .encode();
        assert_eq!(MediaAbiFrameMeta::decode(&encoded_meta).unwrap().pts_ms, 33);

        host.shutdown();
    }

    #[test]
    fn wasm_media_foreign_frame() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let nav1 = host
            .host_navigate(s1.id(), origin.clone(), AppRoute::parse("/a").unwrap())
            .unwrap()
            .generation;
        let nav2 = host
            .host_navigate(s2.id(), origin, AppRoute::parse("/b").unwrap())
            .unwrap()
            .generation;

        let audio_fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let pb1 = host
            .media_playback_open(s1.id(), nav1, 64, 64, Some(audio_fmt))
            .unwrap();
        let src1 = host.media_grant_source(s1.id(), nav1, pb1).unwrap();
        host.media_playback_submit_video(
            s1.id(),
            pb1,
            MediaGeneration(1),
            nav1,
            synthetic_yuv_frame(s1.id(), 1, MediaGeneration(1), 64, 64, 0, 7),
        )
        .unwrap();

        // 1. Sesión 2 intenta abrir la referencia opaca de sesión 1 y una ruta falsa en memoria.
        let path_bytes = b"/etc/passwd";
        let _ = path_bytes;
        let ok = AbiStatus::Ok.as_i32();
        let inv = AbiStatus::InvalidArg.as_i32();
        let perm = AbiStatus::PermissionDenied.as_i32();
        let not_found = AbiStatus::NotFound.as_i32();
        let quota = AbiStatus::QuotaExceeded.as_i32();
        let mem_fault = AbiStatus::MemoryFault.as_i32();
        let stale = AbiStatus::StaleGeneration.as_i32();
        let unavail = AbiStatus::Unavailable.as_i32();
        let wasm_atk = compile(&format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
                (import "wasos_v1" "handle_close" (func $m_close (param i64) (result i32)))
                (memory (export "memory") 1)
                {MEDIA_V1_HELPERS}
                (func $m_info (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 1) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_poll (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 5) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_rel (param $h i64) (param $lease i64) (param $gen i64) (result i32)
                    (i64.store (i32.const 8320) (local.get $gen))
                    (call $media_ctrl (local.get $h) (i32.const 6) (local.get $lease) (i32.const 8320) (i32.const 8))
                )
                (data (i32.const 16) "/etc/passwd\00")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    ;; Intentar abrir source_handle ajeno (de s1) -> PermissionDenied (-2).
                    (if (i64.ne (call $m_open (i64.const {src1})) (i64.const {perm}))
                        (then unreachable))
                    ;; Intentar pasar un puntero de ruta de memoria lineal como source_handle -> InvalidArg (-1).
                    (if (i64.ne (call $m_open (i64.const 16)) (i64.const {inv}))
                        (then unreachable))
                    ;; Intentar usar handle ajeno en info, poll, release y close.
                    (if (i32.ne (call $m_info (i64.const {pb1}) (i32.const 0) (i32.const {MEDIA_ABI_INFO_BYTES}))
                        (i32.const {inv})) (then unreachable))
                    (if (i32.ne (call $m_poll (i64.const {pb1}) (i32.const 0) (i32.const {MEDIA_ABI_FRAME_META_BYTES}))
                        (i32.const {inv})) (then unreachable))
                    (if (i32.ne (call $m_rel (i64.const {pb1}) (i64.const 1) (i64.const 1))
                        (i32.const {inv})) (then unreachable))
                    (if (i32.ne (call $m_close (i64.const {pb1}))
                        (i32.const {not_found})) (then unreachable))
                )
            )"#
        ));
        let atk_id = host.spawn_abi_app(s2.id(), &wasm_atk, 64, 64).unwrap();
        host.step_abi_app(s2.id(), atk_id, 16, 0, vec![]).unwrap();
        host.destroy_abi_app(s2.id(), atk_id).unwrap();

        // 2. Sesión 1 prueba memoria fuera de rango, capacidad insuficiente, stale gen tras seek y uso tras close.
        let wasm_bounds = compile(&format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
                (import "wasos_v1" "handle_close" (func $m_close (param i64) (result i32)))
                (memory (export "memory") 1)
                (global $h (mut i64) (i64.const 0))
                {MEDIA_V1_HELPERS}
                (func $m_info (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 1) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_poll (param $h i64) (param $ptr i32) (param $cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 5) (i64.const 0) (local.get $ptr) (local.get $cap))
                )
                (func $m_seek (param $h i64) (param $pos i64) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 43))
                    (i64.store (i32.const 8208) (local.get $h))
                    (i64.store (i32.const 8224) (local.get $pos))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -5)))
                    )
                    (i32.load (i32.const 8264))
                )
                (func $m_rel (param $h i64) (param $lease i64) (param $gen i64) (result i32)
                    (i64.store (i32.const 8320) (local.get $gen))
                    (call $media_ctrl (local.get $h) (i32.const 6) (local.get $lease) (i32.const 8320) (i32.const 8))
                )
                (func (export "wasos_init") (param i32 i32)
                    (local $handle i64)
                    (local.set $handle (call $m_open (i64.const {src1})))
                    (if (i64.le_s (local.get $handle) (i64.const 0)) (then unreachable))
                    (global.set $h (local.get $handle))
                )
                (func (export "wasos_frame") (param i32)
                    (local $lease i64)
                    (local $gen i64)
                    ;; OOB en media_info y media_poll_frame -> MemoryFault (-10).
                    (if (i32.ne (call $m_info (global.get $h) (i32.const 65520) (i32.const {MEDIA_ABI_INFO_BYTES}))
                        (i32.const {mem_fault})) (then unreachable))
                    (if (i32.ne (call $m_poll (global.get $h) (i32.const -4) (i32.const {MEDIA_ABI_FRAME_META_BYTES}))
                        (i32.const {mem_fault})) (then unreachable))
                    ;; Capacidad insuficiente -> QuotaExceeded (-4).
                    (if (i32.ne (call $m_info (global.get $h) (i32.const 0) (i32.const 8))
                        (i32.const {quota})) (then unreachable))
                    (if (i32.ne (call $m_poll (global.get $h) (i32.const 0) (i32.const 8))
                        (i32.const {quota})) (then unreachable))
                    ;; Obtener frame válido (1 = Ready), hacer seek y comprobar STALE_GEN al liberar el lease anterior.
                    (if (i32.ne (call $m_poll (global.get $h) (i32.const 0) (i32.const {MEDIA_ABI_FRAME_META_BYTES}))
                        (i32.const 1)) (then unreachable))
                    (local.set $lease (i64.load (i32.const 0)))
                    (local.set $gen (i64.load (i32.const 16)))
                    (if (i32.ne (call $m_seek (global.get $h) (i64.const 100))
                        (i32.const {ok})) (then unreachable))
                    (if (i32.ne (call $m_rel (global.get $h) (local.get $lease) (local.get $gen))
                        (i32.const {stale})) (then unreachable))
                    ;; Cerrar y denegar cualquier uso posterior -> InvalidArg (-1).
                    (if (i32.ne (call $m_close (global.get $h))
                        (i32.const {ok})) (then unreachable))
                    (if (i32.ne (call $m_info (global.get $h) (i32.const 0) (i32.const {MEDIA_ABI_INFO_BYTES}))
                        (i32.const {inv})) (then unreachable))
                    (if (i32.ne (call $m_poll (global.get $h) (i32.const 0) (i32.const {MEDIA_ABI_FRAME_META_BYTES}))
                        (i32.const {inv})) (then unreachable))
                )
            )"#
        ));
        let b_id = host.spawn_abi_app(s1.id(), &wasm_bounds, 64, 64).unwrap();
        host.step_abi_app(s1.id(), b_id, 16, 0, vec![]).unwrap();
        host.destroy_abi_app(s1.id(), b_id).unwrap();

        // 3. Revocación explícita de fuente deniega reapertura -> PermissionDenied (-2).
        let pb2 = host
            .media_playback_open(s2.id(), nav2, 64, 64, Some(audio_fmt))
            .unwrap();
        let src2 = host.media_grant_source(s2.id(), nav2, pb2).unwrap();
        assert!(host.media_revoke_source(s2.id(), src2));
        let wasm_revoked = compile(&format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                {MEDIA_V1_HELPERS}
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (if (i64.ne (call $m_open (i64.const {src2})) (i64.const {perm}))
                        (then unreachable))
                )
            )"#
        ));
        let r_id = host.spawn_abi_app(s2.id(), &wasm_revoked, 64, 64).unwrap();
        host.step_abi_app(s2.id(), r_id, 16, 0, vec![]).unwrap();
        host.destroy_abi_app(s2.id(), r_id).unwrap();

        // 4. Ausencia del proveedor media devuelve Unavailable (-8).
        assert!(host.remove_media());
        let wasm_unavail = compile(&format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                {MEDIA_V1_HELPERS}
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (if (i64.ne (call $m_open (i64.const 1)) (i64.const {unavail}))
                        (then unreachable))
                )
            )"#
        ));
        let u_id = host.spawn_abi_app(s2.id(), &wasm_unavail, 64, 64).unwrap();
        host.step_abi_app(s2.id(), u_id, 16, 0, vec![]).unwrap();
        host.destroy_abi_app(s2.id(), u_id).unwrap();

        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.media_playback_stats().active_playbacks, 0);
        let _ = (
            read_info_log as fn(&[String], &str) -> i64,
            MediaError::Unavailable,
        );
        host.shutdown();
    }

    #[cfg(unix)]
    fn mpk01_write_helper(
        tag: &str,
        reply_version: u16,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("wasos-mpk01-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("helper.py");
        let py = if std::path::Path::new("/usr/bin/python3").is_file() {
            "/usr/bin/python3"
        } else {
            "/bin/python3"
        };
        let body = format!(
            r#"#!{py}
import struct, sys
while True:
    hdr = sys.stdin.buffer.read(20)
    if len(hdr) < 20:
        break
    magic, ver, tag, _res, corr, plen = struct.unpack("<4sHBBQI", hdr)
    if plen:
        sys.stdin.buffer.read(plen)
    if tag == 1:
        payload = struct.pack("<HI", {reply_version}, 65536)
        out = struct.pack("<4sHBBQI", b"WM01", {reply_version}, 2, 0, corr, len(payload)) + payload
        sys.stdout.buffer.write(out)
        sys.stdout.buffer.flush()
    elif tag == 5:
        out = struct.pack("<4sHBBQI", b"WM01", 1, 6, 0, corr, 0)
        sys.stdout.buffer.write(out)
        sys.stdout.buffer.flush()
        break
"#
        );
        std::fs::write(&path, body).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        (dir, path)
    }

    #[cfg(unix)]
    #[test]
    fn media_optional_package() {
        let host = wasos_app::boot().unwrap();
        let blog_wasm = include_bytes!("../../../www/blog.wasm");

        // 1. Con auxiliar instalado en directorio temporal.
        let (dir, helper) = mpk01_write_helper("opt", 1);
        host.configure_media_helper(&helper, std::time::Duration::from_secs(2), 64 * 1024)
            .unwrap();
        assert!(host.media_stats().unwrap().helper_configured);
        let s1 = host.open_session().unwrap();
        let inst1 = host.spawn_abi_app(s1.id(), blog_wasm, 320, 200).unwrap();
        host.step_abi_app(s1.id(), inst1, 16, 0, vec![]).unwrap();
        host.destroy_abi_app(s1.id(), inst1).unwrap();
        drop(s1);

        // 2. Retirar el paquete auxiliar: el mismo Wasm sigue funcionando.
        let _ = std::fs::remove_dir_all(&dir);
        assert!(host.remove_media());
        assert_eq!(host.media_stats(), Err(MediaError::Unavailable));
        let s2 = host.open_session().unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), blog_wasm, 320, 200).unwrap();
        host.step_abi_app(s2.id(), inst2, 16, 16, vec![]).unwrap();
        host.destroy_abi_app(s2.id(), inst2).unwrap();
        drop(s2);

        host.shutdown();
    }

    #[cfg(unix)]
    #[test]
    fn media_incompatible_helper() {
        let host = wasos_app::boot().unwrap();
        // 1. Auxiliar con versión incompatible debe rechazarse con error legible.
        let (dir, bad) = mpk01_write_helper("badver", 99);
        host.configure_media_helper(&bad, std::time::Duration::from_secs(2), 64 * 1024)
            .unwrap();
        let s = host.open_session().unwrap();
        let err = host.media_open_helper_session(s.id()).unwrap_err();
        assert_eq!(err, MediaError::Unsupported);
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Ruta relativa elegida fuera del host se rechaza.
        assert_eq!(
            host.configure_media_helper("helper.py", std::time::Duration::from_secs(2), 64 * 1024),
            Err(MediaError::InvalidConfig)
        );
        drop(s);
        host.shutdown();
    }
}

#[cfg(all(
    unix,
    feature = "abi",
    feature = "https",
    feature = "net",
    feature = "media",
    feature = "gpu",
    feature = "nav"
))]
#[path = "media/stream.rs"]
mod stream_tests;

#[cfg(all(
    unix,
    feature = "abi",
    feature = "fs",
    feature = "https",
    feature = "net",
    feature = "media",
    feature = "nav"
))]
#[path = "media/reader_parity.rs"]
mod reader_parity_tests;

#[cfg(all(
    unix,
    feature = "abi",
    feature = "https",
    feature = "net",
    feature = "media",
    feature = "gpu",
    feature = "nav"
))]
#[path = "media/red03.rs"]
mod red03;
