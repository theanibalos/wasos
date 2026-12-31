#![cfg(feature = "nav")]

use wasos_protocol::{AppRoute, Blake3Hash, VerifiedOrigin};

fn entry(host: &wasos_app::Host, sid: wasos_protocol::SessionId) -> wasos_protocol::HistoryEntry {
    host.host_navigate(
        sid,
        VerifiedOrigin::https("media.example", None).unwrap(),
        AppRoute::parse("/app.wasm").unwrap(),
    )
    .unwrap()
}

fn row(name: &str, url: &str, size: u64, index: &str) -> String {
    format!("{name}\t{url}\t{}\t{size}\t{index}\n", "ab".repeat(32))
}

fn manifest(rows: &str) -> Vec<u8> {
    format!("WASMAN01\t{}\tMedia\n{rows}", rows.lines().count()).into_bytes()
}

#[test]
fn manifest_parse_and_bind() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let generation = wasos_protocol::NavGeneration(0);
    assert!(host.bind_manifest(sid, generation, None).unwrap().is_none());
    assert!(
        host.bind_manifest(sid, generation, Some(&manifest(&row("x", "/a", 1, "/i"))))
            .is_err()
    );
    let nav = entry(&host, sid);
    assert!(
        host.bind_manifest(sid, nav.generation, None)
            .unwrap()
            .is_none()
    );
    let bytes = manifest(
        &(row(
            "video",
            "https://media.example:443/video.bin",
            12,
            "/video.idx",
        ) + &row("poster", "/poster.png", 1, "/poster.idx")),
    );
    let parsed = host
        .bind_manifest(sid, nav.generation, Some(&bytes))
        .unwrap()
        .unwrap();
    assert_eq!(parsed.origin(), &nav.origin);
    assert_eq!(parsed.generation(), nav.generation);
    assert_eq!(parsed.title(), "Media");
    assert_eq!(parsed.resources().len(), 2);
    let video = &parsed.resources()[0];
    assert_eq!(video.name, "video");
    assert_eq!(video.url.path_and_query(), "/video.bin");
    assert_eq!(video.index_url.host(), "media.example");
    assert_eq!(video.root_blake3, Blake3Hash([0xab; 32]));
    assert_eq!(video.size, 12);
    assert_eq!(parsed.resources()[1].name, "poster");
    assert_eq!(host.nav_current(sid).unwrap().unwrap(), nav);

    // Repartir el espacio de las 16 KiB entre las 32 rutas.
    let mut full = format!("WASMAN01\t16\t{}\n", "á".repeat(128));
    for n in 0..16 {
        full.push_str(&row(&format!("{n:064}"), "/v", 1 << 32, "/i"));
    }
    let padding = 16 * 1024 - full.len();
    let mut paths = 0;
    let mut padded = String::new();
    for c in full.chars() {
        padded.push(c);
        if c == '/' {
            padded.push_str(&"a".repeat(padding / 32 + usize::from(paths < padding % 32)));
            paths += 1;
        }
    }
    assert_eq!(padded.len(), 16 * 1024);
    let bind = |data: &str| host.bind_manifest(sid, nav.generation, Some(data.as_bytes()));
    assert_eq!(bind(&padded).unwrap().unwrap().resources().len(), 16);
    assert_eq!(
        bind(&padded.replacen("/a", "/aa", 1)).unwrap_err(),
        wasos_protocol::ManifestError::LimitExceeded
    );

    let local = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap(),
            AppRoute::parse("/app.wasm").unwrap(),
        )
        .unwrap();
    let data = manifest(&row("x", "/v", 1, "http://localhost:8080/i"));
    let app = host
        .bind_manifest(sid, local.generation, Some(&data))
        .unwrap()
        .unwrap();
    assert!(app.resources()[0].url.is_plain_loopback());
    assert_eq!(app.resources()[0].url.port(), 8080);
    let wrong = manifest(&row("x", "https://localhost:8080/v", 1, "/i"));
    assert!(
        host.bind_manifest(sid, local.generation, Some(&wrong))
            .is_err()
    );
}

#[test]
fn malformed_manifest_and_origin_spoof() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let nav = entry(&host, sid);
    let line = row("a", "/media.bin", 1, "/a.idx");
    let valid = manifest(&line);
    let reject =
        |data: &[u8]| assert!(host.bind_manifest(sid, nav.generation, Some(data)).is_err());
    for end in 0..valid.len() {
        reject(&valid[..end]);
    }
    reject(&[valid.as_slice(), b"x"].concat());
    reject(&[0xff]);
    reject(&vec![b'x'; 16 * 1024 + 1]);
    for title in ["", "a\u{202e}b", "a\0b", "a\tb", &"a".repeat(129)] {
        reject(format!("WASMAN01\t1\t{title}\n{line}").as_bytes());
    }
    for name in ["", "../x", "a\tb", &"x".repeat(65)] {
        reject(&manifest(&row(name, "/a", 1, "/i")));
    }
    reject(format!("WASMAN01\t2\tMedia\n{line}").as_bytes());
    reject(format!("WASMAN01\t1\tMedia\torigin=evil\n{line}").as_bytes());
    reject(&manifest(&line.replace("ab", "AB")));
    reject(&manifest(
        &line.replace("\t1\t", "\t18446744073709551616\t"),
    ));
    reject(&manifest(&line.repeat(2)));
    reject(&manifest(&line.replace("ab", "gg")));
    reject(&manifest(&format!("{line}permissions\tall\n")));
    let rows: String = (0..17)
        .map(|i| row(&format!("r{i}"), "/a", 1, "/i"))
        .collect();
    reject(&manifest(&rows));
    for size in [0, (1u64 << 32) + 1] {
        reject(&manifest(&row("x", "/a", size, "/i")));
    }
    for url in [
        "https://media.example.evil/x",
        "https://media.example:444/x",
        "https://user@media.example/x",
        "//evil.test/x",
        "http://localhost/x",
        "file:///tmp/x",
        "/x?token=secret",
        "/x#fragment",
        "/%252e%252e/x",
        "/../x",
        "/%2e%2e/x",
    ] {
        reject(&manifest(&row("x", url, 1, "/i")));
        reject(&manifest(&row("x", "/a", 1, url)));
    }
    assert_eq!(host.nav_current(sid).unwrap().unwrap().origin, nav.origin);
    host.nav_reload(sid).unwrap();
    reject(&valid);
    let file = host
        .host_navigate(
            sid,
            VerifiedOrigin::local("app.wasm").unwrap(),
            AppRoute::parse("/app.wasm").unwrap(),
        )
        .unwrap();
    assert!(
        host.bind_manifest(sid, file.generation, Some(&valid))
            .is_err()
    );
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "cache"
))]
mod mount_tests {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_blocks::{publish_bao, publish_bao_compressed};
    use wasos_protocol::{
        AppRoute, Blake3Hash, BlockError, ByteRange, NetUrl, ReadPoll, ReadRequestId, SessionId,
        VerifiedOrigin,
    };

    struct LoopbackServer {
        addr: SocketAddr,
        routes: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl LoopbackServer {
        fn start(routes: BTreeMap<String, Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let routes = Arc::new(Mutex::new(routes));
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

        fn addr(&self) -> SocketAddr {
            self.addr
        }

        fn port(&self) -> u16 {
            self.addr.port()
        }

        fn set(&self, path: &str, body: Vec<u8>) {
            self.routes.lock().unwrap().insert(path.to_owned(), body);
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

    fn payload(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| seed.wrapping_add(((i.wrapping_mul(37) ^ (i >> 5)) & 0xff) as u8))
            .collect()
    }

    fn wait_ready(
        host: &wasos_app::Host,
        sid: SessionId,
        req: ReadRequestId,
    ) -> Result<Vec<u8>, BlockError> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match host.poll_verified_read(sid, req)? {
                ReadPoll::Pending => {
                    assert!(Instant::now() < deadline, "lectura excedió plazo");
                    thread::sleep(Duration::from_millis(2));
                }
                ReadPoll::Ready(bytes) => return Ok(bytes),
            }
        }
    }

    #[test]
    fn host_manifest_progressive_mount() {
        let wasm = include_bytes!("fixtures/progressive_v0.wasm").to_vec();
        let clip_data = payload(140_000, 11);
        let meta_data = payload(4_096, 73);
        let server = LoopbackServer::start(BTreeMap::new());
        let port = server.port();

        let clip_url = NetUrl::parse_https_or_loopback_http(&format!(
            "http://localhost:{port}/assets/clip.bao"
        ))
        .unwrap();
        let meta_url = NetUrl::parse_https_or_loopback_http(&format!(
            "http://localhost:{port}/assets/meta.bao"
        ))
        .unwrap();

        let mut clip_pack = Vec::new();
        let (clip_idx, clip_root) =
            publish_bao_compressed(&clip_url, &clip_data, &mut clip_pack).unwrap();
        let clip_root = Blake3Hash(*clip_root.as_bytes());

        let mut meta_pack = Vec::new();
        let (meta_idx, meta_root) = publish_bao(&meta_url, &meta_data, &mut meta_pack).unwrap();
        let meta_root = Blake3Hash(*meta_root.as_bytes());

        let manifest_text = format!(
            "WASMAN01\t2\tReproductor\nclip\t/assets/clip.bao\t{}\t{}\t/assets/clip.idx\nmeta\thttp://localhost:{port}/assets/meta.bao\t{}\t{}\t/assets/meta.idx\n",
            hex(clip_root),
            clip_data.len(),
            hex(meta_root),
            meta_data.len()
        );
        server.set("/app.wasm", wasm.clone());
        server.set("/app.wasm.wasman", manifest_text.into_bytes());
        server.set("/assets/clip.bao", clip_pack);
        server.set("/assets/clip.idx", clip_idx);
        server.set("/assets/meta.bao", meta_pack);
        server.set("/assets/meta.idx", meta_idx.to_vec());
        server.set("/nomani.wasm", wasm);

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();
        let tab1 = host.open_tab(origin.clone()).unwrap();
        let sid1 = host.tab_session(tab1).unwrap();
        let tab2 = host.open_tab(origin).unwrap();
        let sid2 = host.tab_session(tab2).unwrap();

        let app_url_raw = format!("http://localhost:{port}/app.wasm?v=1");
        let loaded = host
            .navigate_and_load_wasm(sid1, server.addr(), &app_url_raw, 160, 100, None, None)
            .unwrap();
        let nav1 = host.nav_current(sid1).unwrap().unwrap();
        assert_eq!(
            wasos_app::Host::manifest_url_for_app(&loaded.url)
                .unwrap()
                .path_and_query(),
            "/app.wasm.wasman"
        );
        let ids1 = host
            .auto_mount_manifest(sid1, server.addr(), &loaded.url, nav1.generation)
            .unwrap();
        assert_eq!(ids1.len(), 2);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 2);

        let clip_range = ByteRange::new(65_500, 66_000).unwrap();
        let req_clip = host.start_verified_read(sid1, ids1[0], clip_range).unwrap();
        assert_eq!(
            wait_ready(&host, sid1, req_clip).unwrap(),
            &clip_data[65_500..=66_000]
        );
        let meta_range = ByteRange::new(100, 511).unwrap();
        let req_meta = host.start_verified_read(sid1, ids1[1], meta_range).unwrap();
        assert_eq!(
            wait_ready(&host, sid1, req_meta).unwrap(),
            &meta_data[100..=511]
        );

        // Segunda pestaña monta su propia instancia independiente.
        let loaded2 = host
            .navigate_and_load_wasm(
                sid2,
                server.addr(),
                &format!("http://localhost:{port}/app.wasm"),
                160,
                100,
                None,
                None,
            )
            .unwrap();
        let nav2 = host.nav_current(sid2).unwrap().unwrap();
        let ids2 = host
            .auto_mount_manifest(sid2, server.addr(), &loaded2.url, nav2.generation)
            .unwrap();
        assert_eq!(ids2.len(), 2);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 4);

        // Navegar a una app sin manifiesto (404) invalida los recursos previos y sigue funcionando.
        let nomani = host
            .navigate_and_load_wasm(
                sid1,
                server.addr(),
                &format!("http://localhost:{port}/nomani.wasm"),
                160,
                100,
                None,
                Some(loaded.instance),
            )
            .unwrap();
        let nav1_b = host.nav_current(sid1).unwrap().unwrap();
        assert!(
            host.auto_mount_manifest(sid1, server.addr(), &nomani.url, nav1_b.generation)
                .unwrap()
                .is_empty()
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 2);

        // Cerrar tab2 libera todos sus recursos montados.
        assert_eq!(host.close_tab(tab2), Ok(true));
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
        assert!(host.start_verified_read(sid2, ids2[0], meta_range).is_err());
    }

    #[test]
    fn host_manifest_tamper_and_stale_gen() {
        let wasm = include_bytes!("fixtures/progressive_v0.wasm").to_vec();
        let good_data = payload(2048, 5);
        let bad_data = payload(2048, 9);
        let server = LoopbackServer::start(BTreeMap::new());
        let port = server.port();

        let good_url =
            NetUrl::parse_https_or_loopback_http(&format!("http://localhost:{port}/good.bao"))
                .unwrap();
        let bad_url =
            NetUrl::parse_https_or_loopback_http(&format!("http://localhost:{port}/bad.bao"))
                .unwrap();
        let mut good_pack = Vec::new();
        let (good_idx, good_root) = publish_bao(&good_url, &good_data, &mut good_pack).unwrap();
        let good_root = Blake3Hash(*good_root.as_bytes());
        let mut bad_pack = Vec::new();
        let (bad_idx, bad_root) = publish_bao(&bad_url, &bad_data, &mut bad_pack).unwrap();
        let bad_root = Blake3Hash(*bad_root.as_bytes());

        let mut tampered_idx = bad_idx.to_vec();
        tampered_idx[45] ^= 0xff;

        server.set("/app.wasm", wasm);
        server.set("/good.bao", good_pack.clone());
        server.set("/good.idx", good_idx.to_vec());
        server.set("/bad.bao", bad_pack);
        server.set("/bad.idx", tampered_idx);

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let loaded = host
            .navigate_and_load_wasm(
                sid,
                server.addr(),
                &format!("http://localhost:{port}/app.wasm"),
                160,
                100,
                None,
                None,
            )
            .unwrap();
        let nav = host.nav_current(sid).unwrap().unwrap();

        // 1. Índice alterado en la segunda fila revierte la primera (montaje atómico).
        let mixed_manifest = format!(
            "WASMAN01\t2\tMixed\ngood\t/good.bao\t{}\t{}\t/good.idx\nbad\t/bad.bao\t{}\t{}\t/bad.idx\n",
            hex(good_root),
            good_data.len(),
            hex(bad_root),
            bad_data.len()
        );
        server.set("/app.wasm.wasman", mixed_manifest.into_bytes());
        assert_eq!(
            host.auto_mount_manifest(sid, server.addr(), &loaded.url, nav.generation),
            Err(BlockError::HashMismatch)
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);

        // 2. Raíz declarada distinta del índice válido.
        let wrong_root = Blake3Hash([0x55; 32]);
        let wrong_root_manifest = format!(
            "WASMAN01\t1\tWrongRoot\ngood\t/good.bao\t{}\t{}\t/good.idx\n",
            hex(wrong_root),
            good_data.len()
        );
        assert_eq!(
            host.mount_manifest_bytes(
                sid,
                nav.generation,
                server.addr(),
                Some(wrong_root_manifest.as_bytes())
            ),
            Err(BlockError::HashMismatch)
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);

        // 3. Intento de apuntar a otro origen rechazado sin alterar la identidad de la pestaña.
        let spoof_manifest = format!(
            "WASMAN01\t1\tSpoof\ngood\thttps://evil.example/good.bao\t{}\t{}\t/good.idx\n",
            hex(good_root),
            good_data.len()
        );
        server.set("/app.wasm.wasman", spoof_manifest.into_bytes());
        assert_eq!(
            host.auto_mount_manifest(sid, server.addr(), &loaded.url, nav.generation),
            Err(BlockError::WrongOwner)
        );
        assert_eq!(host.nav_current(sid).unwrap().unwrap().origin, origin);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);

        // 4. Manifiesto por encima de 16 KiB rechazado antes de montar.
        server.set(
            "/app.wasm.wasman",
            vec![b'x'; wasos_protocol::MAX_MANIFEST_BYTES + 1],
        );
        assert_eq!(
            host.auto_mount_manifest(sid, server.addr(), &loaded.url, nav.generation),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);

        // 5. Montaje válido seguido de recarga invalida lectura y montaje con generación obsoleta.
        let valid_manifest = format!(
            "WASMAN01\t1\tValid\ngood\t/good.bao\t{}\t{}\t/good.idx\n",
            hex(good_root),
            good_data.len()
        );
        server.set("/app.wasm.wasman", valid_manifest.as_bytes().to_vec());
        let ids = host
            .auto_mount_manifest(sid, server.addr(), &loaded.url, nav.generation)
            .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);

        let range = ByteRange::new(0, 63).unwrap();
        // Aislamiento entre sesiones.
        let other = host.open_session().unwrap();
        let _ = host
            .host_navigate(other.id(), origin, AppRoute::parse("/app.wasm").unwrap())
            .unwrap();
        assert!(host.start_verified_read(other.id(), ids[0], range).is_err());

        // Bloque de datos alterado rechazado al verificar Bao durante la lectura.
        let mut corrupt_pack = good_pack;
        corrupt_pack[10] ^= 0xaa;
        server.set("/good.bao", corrupt_pack);
        let req = host.start_verified_read(sid, ids[0], range).unwrap();
        assert_eq!(wait_ready(&host, sid, req), Err(BlockError::HashMismatch));

        // Recarga invalida los recursos anteriores y bloquea montaje tardío.
        let reloaded = host.nav_reload(sid).unwrap();
        assert_ne!(reloaded.generation, nav.generation);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
        assert!(host.start_verified_read(sid, ids[0], range).is_err());
        assert_eq!(
            host.auto_mount_manifest(sid, server.addr(), &loaded.url, nav.generation),
            Err(BlockError::StaleGeneration)
        );
        assert_eq!(
            host.mount_manifest_bytes(
                sid,
                nav.generation,
                server.addr(),
                Some(valid_manifest.as_bytes())
            ),
            Err(BlockError::StaleGeneration)
        );
    }

    struct MemoryManifestReader {
        indexes: BTreeMap<String, Result<Vec<u8>, BlockError>>,
        packs: BTreeMap<String, Arc<Vec<u8>>>,
    }

    impl wasos_app::ManifestResourceReader for MemoryManifestReader {
        fn read_index(&mut self, index_path: &str) -> Result<Vec<u8>, BlockError> {
            self.indexes
                .get(index_path)
                .cloned()
                .unwrap_or(Err(BlockError::NotFound))
        }

        fn open_bound_reader(
            &mut self,
            resource_path: &str,
            pack_size: u64,
        ) -> Result<wasos_app::BoundBlockReader, BlockError> {
            let data = self
                .packs
                .get(resource_path)
                .cloned()
                .ok_or(BlockError::NotFound)?;
            if data.len() as u64 != pack_size {
                return Err(BlockError::InvalidRange);
            }
            Ok(Arc::new(move |range, cancel| {
                if cancel.load(Ordering::Acquire) {
                    return Err(BlockError::Cancelled);
                }
                let start = range.start as usize;
                let end = range.end as usize;
                if start > end || end >= data.len() {
                    return Err(BlockError::InvalidRange);
                }
                Ok(data[start..=end].to_vec())
            }))
        }
    }

    #[test]
    fn manifest_reader_mount() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_https());

        let origin = VerifiedOrigin::https("media.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let nav = host
            .host_navigate(sid, origin, AppRoute::parse("/app.wasm").unwrap())
            .unwrap();

        let data = payload(8_192, 42);
        let url =
            NetUrl::parse_https_or_loopback_http("https://media.example/assets/clip.bao").unwrap();
        let mut pack = Vec::new();
        let (idx, root) = publish_bao(&url, &data, &mut pack).unwrap();
        let root = Blake3Hash(*root.as_bytes());

        let manifest_text = format!(
            "WASMAN01\t1\tOffline\nclip\t/assets/clip.bao\t{}\t{}\t/assets/clip.idx\n",
            hex(root),
            data.len()
        );
        let mut reader = MemoryManifestReader {
            indexes: BTreeMap::from([("/assets/clip.idx".to_owned(), Ok(idx.to_vec()))]),
            packs: BTreeMap::from([("/assets/clip.bao".to_owned(), Arc::new(pack))]),
        };

        let mounted = host
            .mount_manifest_with_reader(
                sid,
                nav.generation,
                Some(manifest_text.as_bytes()),
                &mut reader,
            )
            .unwrap();
        assert_eq!(mounted.len(), 1);
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 1);

        let range = ByteRange::new(100, 4_200).unwrap();
        let req = host.start_verified_read(sid, mounted[0], range).unwrap();
        assert_eq!(wait_ready(&host, sid, req).unwrap(), &data[100..=4_200]);
    }

    #[test]
    fn manifest_second_index_rollback() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_https());

        let origin = VerifiedOrigin::https("media.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let nav = host
            .host_navigate(sid, origin, AppRoute::parse("/app.wasm").unwrap())
            .unwrap();

        let data1 = payload(2_048, 7);
        let data2 = payload(2_048, 19);
        let url1 =
            NetUrl::parse_https_or_loopback_http("https://media.example/assets/one.bao").unwrap();
        let url2 =
            NetUrl::parse_https_or_loopback_http("https://media.example/assets/two.bao").unwrap();
        let mut pack1 = Vec::new();
        let (idx1, root1) = publish_bao(&url1, &data1, &mut pack1).unwrap();
        let root1 = Blake3Hash(*root1.as_bytes());
        let mut pack2 = Vec::new();
        let (_idx2, root2) = publish_bao(&url2, &data2, &mut pack2).unwrap();
        let root2 = Blake3Hash(*root2.as_bytes());

        let manifest_text = format!(
            "WASMAN01\t2\tRollback\none\t/assets/one.bao\t{}\t{}\t/assets/one.idx\ntwo\t/assets/two.bao\t{}\t{}\t/assets/two.idx\n",
            hex(root1),
            data1.len(),
            hex(root2),
            data2.len()
        );
        let mut reader = MemoryManifestReader {
            indexes: BTreeMap::from([
                ("/assets/one.idx".to_owned(), Ok(idx1.to_vec())),
                ("/assets/two.idx".to_owned(), Err(BlockError::NotFound)),
            ]),
            packs: BTreeMap::from([
                ("/assets/one.bao".to_owned(), Arc::new(pack1)),
                ("/assets/two.bao".to_owned(), Arc::new(pack2)),
            ]),
        };

        assert_eq!(
            host.mount_manifest_with_reader(
                sid,
                nav.generation,
                Some(manifest_text.as_bytes()),
                &mut reader,
            ),
            Err(BlockError::NotFound)
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
    }
}
