use wasos_protocol::BlockError;

#[test]
fn streaming_unavailable() {
    #[cfg(not(all(feature = "blocks", feature = "https", feature = "nav")))]
    {
        use wasos_protocol::{Blake3Hash, NavGeneration, NetUrl, VerifiedOrigin};

        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
        let url = NetUrl::parse_https("https://cdn.example/data.bao").unwrap();
        let addr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(
            host.register_verified_resource(
                s.id(),
                &origin,
                NavGeneration(1),
                url,
                addr,
                Blake3Hash([0; 32]),
                1,
                &[0; 80],
            ),
            Err(BlockError::Unavailable)
        );
        if cfg!(not(feature = "blocks")) {
            assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
            assert_eq!(host.blocks_disk_cache_stats(), Err(BlockError::Unavailable));
            assert_eq!(
                host.blocks_compression_limits(),
                Err(BlockError::Unavailable)
            );
            assert_eq!(
                host.set_blocks_compression_limits(
                    wasos_protocol::BlockCompressionLimits::default()
                ),
                Err(BlockError::Unavailable)
            );
            assert_eq!(host.blocks_prefetch_limits(), Err(BlockError::Unavailable));
            assert_eq!(
                host.set_blocks_prefetch_limits(wasos_protocol::BlockPrefetchLimits::default()),
                Err(BlockError::Unavailable)
            );
            assert_eq!(host.blocks_prefetch_stats(), Err(BlockError::Unavailable));
            assert_eq!(
                host.revoke_blocks_prefetch_budget(),
                Err(BlockError::Unavailable)
            );
            assert_eq!(
                host.enable_blocks_disk_cache(
                    std::path::Path::new("."),
                    wasos_protocol::BlockDiskCacheLimits::default()
                ),
                Err(BlockError::Unavailable)
            );
        }
    }

    #[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
    {
        use wasos_protocol::{Blake3Hash, NavGeneration, NetUrl, VerifiedOrigin};

        let empty = wasos_app::Host::default();
        assert_eq!(empty.blocks_async_stats(), Err(BlockError::Unavailable));
        assert_eq!(
            empty.blocks_disk_cache_stats(),
            Err(BlockError::Unavailable)
        );
        let host = wasos_app::boot().unwrap();
        assert_eq!(host.blocks_disk_cache_stats(), Ok(None));
        assert_eq!(host.clear_blocks_disk_cache(), Err(BlockError::Unavailable));
        assert_eq!(
            host.blocks_compression_limits(),
            Ok(wasos_protocol::BlockCompressionLimits::default())
        );
        assert_eq!(
            host.blocks_prefetch_limits(),
            Ok(wasos_protocol::BlockPrefetchLimits::default())
        );
        assert!(host.blocks_prefetch_stats().unwrap().enabled);
        host.revoke_blocks_prefetch_budget().unwrap();
        assert!(!host.blocks_prefetch_stats().unwrap().enabled);
        host.set_blocks_prefetch_limits(wasos_protocol::BlockPrefetchLimits::default())
            .unwrap();
        let s = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
        let url = NetUrl::parse_https("https://cdn.example/data.bao").unwrap();
        let addr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(
            host.register_verified_resource(
                s.id(),
                &origin,
                NavGeneration(1),
                url,
                addr,
                Blake3Hash([0; 32]),
                1,
                &[0; 80],
            ),
            Err(BlockError::StaleGeneration)
        );
    }

    #[cfg(all(feature = "abi", not(all(feature = "blocks", feature = "nav"))))]
    {
        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();
        let wasm = include_bytes!("fixtures/progressive_v0.wasm");
        let inst = host.spawn_abi_app(s.id(), wasm, 4, 4).unwrap();
        let report = host.step_abi_app(s.id(), inst, 16, 16, Vec::new()).unwrap();
        let (w, h, rgba) = report.presented.expect("fallback frame");
        assert_eq!((w, h), (4, 4));
        assert_eq!(&rgba[0..4], &[80, 80, 80, 255]);

        let desktop_wasm = include_bytes!("../../../www/progressive.wasm");
        assert!(desktop_wasm.len() < 8192);
        let d_inst = host.spawn_abi_app(s.id(), desktop_wasm, 160, 100).unwrap();
        let d_rep = host
            .step_abi_app(s.id(), d_inst, 16, 32, Vec::new())
            .unwrap();
        let (dw, dh, drgba) = d_rep.presented.expect("standalone desktop frame");
        assert_eq!((dw, dh), (160, 100));
        let p44 = (4 * 160 + 4) * 4;
        assert_eq!(&drgba[p44..p44 + 4], &[40, 170, 180, 255]);
    }
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
mod streaming_suite {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_blocks::{
        BLOCK_FRAME_HEADER_LEN, StaticIndex, encode_block_frame, publish_bao,
        publish_bao_compressed,
    };
    use wasos_https::test_support::{TestPki, TestTlsServer};
    use wasos_protocol::{
        AppRoute, AsyncBlockLimits, Blake3Hash, BlockError, BlockLimits, ByteRange, NavMode,
        NetUrl, RangeResponse, RangeTransport, ReadPoll, ReadRequestId, SessionId, VerifiedOrigin,
    };

    fn sample_payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| {
                let x = i as u32;
                ((x.wrapping_mul(37) ^ (x >> 5) ^ (x >> 11)) & 0xFF) as u8
            })
            .collect()
    }

    fn wait_ready(
        host: &wasos_app::Host,
        session: SessionId,
        req: ReadRequestId,
    ) -> Result<Vec<u8>, BlockError> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match host.poll_verified_read(session, req)? {
                ReadPoll::Pending => {
                    assert!(Instant::now() < deadline, "lectura asíncrona excedió plazo");
                    thread::sleep(Duration::from_millis(2));
                }
                ReadPoll::Ready(bytes) => return Ok(bytes),
            }
        }
    }

    fn start_http_range_server(
        pack: Vec<u8>,
    ) -> (
        SocketAddr,
        Arc<AtomicUsize>,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let req_c = Arc::clone(&requests);
        let stop_c = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_c.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut head = Vec::new();
                        let mut b = [0u8; 1];
                        while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
                            if stream.read_exact(&mut b).is_err() {
                                break;
                            }
                            head.push(b[0]);
                        }
                        let text = String::from_utf8_lossy(&head);
                        let mut range_pair = None;
                        for line in text.lines() {
                            if let Some((name, val)) = line.split_once(':')
                                && name.eq_ignore_ascii_case("range")
                                && let Some(spec) = val.trim().strip_prefix("bytes=")
                                && let Some((s, e)) = spec.split_once('-')
                                && let (Ok(start), Ok(end)) = (s.parse::<u64>(), e.parse::<u64>())
                            {
                                range_pair = Some((start, end));
                            }
                        }
                        if let Some((start, end)) = range_pair
                            && start <= end
                            && (end as usize) < pack.len()
                        {
                            req_c.fetch_add(1, Ordering::AcqRel);
                            let slice = &pack[start as usize..=end as usize];
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                pack.len(),
                                slice.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.write_all(slice);
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (addr, requests, stop, handle)
    }

    struct BarrierTransport {
        pack: Vec<u8>,
        entered: Mutex<usize>,
        released: Mutex<bool>,
        cv: Condvar,
        requests: AtomicUsize,
        corrupt_first_byte: AtomicBool,
        status_override: AtomicUsize,
    }

    impl BarrierTransport {
        fn new(pack: Vec<u8>) -> Self {
            Self {
                pack,
                entered: Mutex::new(0),
                released: Mutex::new(false),
                cv: Condvar::new(),
                requests: AtomicUsize::new(0),
                corrupt_first_byte: AtomicBool::new(false),
                status_override: AtomicUsize::new(206),
            }
        }

        fn wait_entered(&self, target: usize) {
            let mut guard = self.entered.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while *guard < target {
                let rem = deadline.saturating_duration_since(Instant::now());
                assert!(!rem.is_zero(), "transporte no entró a la barrera a tiempo");
                let (g, _) = self.cv.wait_timeout(guard, rem).unwrap();
                guard = g;
            }
        }

        fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    impl RangeTransport for BarrierTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            self.requests.fetch_add(1, Ordering::AcqRel);
            {
                let mut e = self.entered.lock().unwrap();
                *e += 1;
                self.cv.notify_all();
            }
            {
                let mut rel = self.released.lock().unwrap();
                while !*rel {
                    rel = self.cv.wait(rel).unwrap();
                }
            }
            let total = self.pack.len() as u64;
            let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
            if self.corrupt_first_byte.load(Ordering::Acquire)
                && let Some(last) = body.last_mut()
            {
                *last ^= 0xFF;
            }
            Ok(RangeResponse {
                status: self.status_override.load(Ordering::Acquire) as u16,
                content_range: format!("bytes {}-{}/{total}", range.start, range.end),
                body,
            })
        }
    }

    pub fn run_host_async_verified_read() {
        let original = sample_payload(200_123);
        let pki = TestPki::generate("localhost");

        // Primero verificamos vía HTTPS TLS real usando TestTlsServer::start_ranges.
        // Como StaticIndex liga la URL con puerto exacto, creamos un servidor TLS real
        // con un puerto asignado por start_ranges y reconstruimos el paquete sobre ese mismo puerto.
        let mut pack_dummy = Vec::new();
        let dummy_url = NetUrl::parse_https("https://localhost:443/data.bao").unwrap();
        let _ = publish_bao(&dummy_url, &original, &mut pack_dummy).unwrap();
        let tls_server = TestTlsServer::start_ranges(&pki, pack_dummy);
        let tls_port = tls_server.addr().port();
        let tls_url =
            NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
        let mut pack_tls = Vec::new();
        let (index_tls, root_tls) = publish_bao(&tls_url, &original, &mut pack_tls).unwrap();
        let root_tls = Blake3Hash(*root_tls.as_bytes());

        // También un servidor HTTP loopback real para verificar ambos modos.
        let (http_addr, http_reqs, http_stop, http_task) =
            start_http_range_server(pack_tls.clone());
        let http_url = NetUrl::parse_https_or_loopback_http(&format!(
            "http://127.0.0.1:{}/data.bao",
            http_addr.port()
        ))
        .unwrap();
        let mut pack_http = Vec::new();
        let (index_http, root_http) = publish_bao(&http_url, &original, &mut pack_http).unwrap();
        let root_http = Blake3Hash(*root_http.as_bytes());
        assert_eq!(pack_tls, pack_http);
        assert_eq!(root_tls, root_http);

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("localhost", Some(tls_port)).unwrap();
        let entry = host
            .host_navigate(s1.id(), origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let gen1 = entry.generation;

        let res_tls = host
            .register_verified_resource(
                s1.id(),
                &origin,
                gen1,
                tls_url,
                tls_server.addr(),
                root_tls,
                original.len() as u64,
                &index_tls,
            )
            .unwrap();

        // Inicio (bloque 0), cruce de frontera 64 KiB (bloques 0 y 1) y cola (bloque 3).
        // El bloque 2 (131_072..=196_607) nunca se solicita.
        let r_head = ByteRange::new(0, 15).unwrap();
        let r_cross = ByteRange::new(65_500, 65_600).unwrap();
        let r_tail = ByteRange::new(199_900, 200_122).unwrap();

        let q1 = host.start_verified_read(s1.id(), res_tls, r_head).unwrap();
        let q2 = host.start_verified_read(s1.id(), res_tls, r_cross).unwrap();
        let q3 = host.start_verified_read(s1.id(), res_tls, r_tail).unwrap();

        let b1 = wait_ready(&host, s1.id(), q1).unwrap();
        let b2 = wait_ready(&host, s1.id(), q2).unwrap();
        let b3 = wait_ready(&host, s1.id(), q3).unwrap();

        assert_eq!(b1, &original[0..=15]);
        assert_eq!(b2, &original[65_500..=65_600]);
        assert_eq!(b3, &original[199_900..=200_122]);

        // Entrega única: un segundo poll devuelve NotFound.
        assert_eq!(
            host.poll_verified_read(s1.id(), q1),
            Err(BlockError::NotFound)
        );

        let expected_bytes = (r_head.len() + r_cross.len() + r_tail.len()) as usize;
        assert_eq!(host.blocks_session_bytes(s1.id()), Ok(expected_bytes));
        assert_eq!(
            host.blocks_async_stats(),
            Ok(wasos_app::AsyncBlocksStats {
                active_resources: 1,
                inflight_reads: 0,
                reserved_bytes: 0,
            })
        );

        // El servidor TLS solo sirvió las porciones pedidas (sin el paquete completo).
        let served: u64 = tls_server
            .served_ranges()
            .iter()
            .map(|(s, e)| e - s + 1)
            .sum();
        assert!(served > 0);
        // Al pedir bloque 0 dos veces (r_head y r_cross), se piden 4 porciones: 0, 0, 1, 3.
        assert_eq!(tls_server.served_ranges().len(), 4);

        // app_route dentro del mismo origen conserva gen1 y el recurso sigue operativo.
        let pushed = host
            .app_route(s1.id(), gen1, NavMode::Push, "/p/2")
            .unwrap();
        assert_eq!(pushed.generation, gen1);

        let r_mid = ByteRange::new(100, 115).unwrap();
        let q4 = host.start_verified_read(s1.id(), res_tls, r_mid).unwrap();
        assert_eq!(
            wait_ready(&host, s1.id(), q4).unwrap(),
            &original[100..=115]
        );

        // También validamos loopback HTTP real en una segunda sesión.
        let s2 = host.open_session().unwrap();
        let http_origin =
            VerifiedOrigin::http_loopback("127.0.0.1", Some(http_addr.port())).unwrap();
        let entry2 = host
            .host_navigate(s2.id(), http_origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let res_http = host
            .register_verified_resource(
                s2.id(),
                &http_origin,
                entry2.generation,
                http_url,
                http_addr,
                root_http,
                original.len() as u64,
                &index_http,
            )
            .unwrap();
        let q5 = host
            .start_verified_read(s2.id(), res_http, ByteRange::new(10, 25).unwrap())
            .unwrap();
        assert_eq!(wait_ready(&host, s2.id(), q5).unwrap(), &original[10..=25]);
        assert_eq!(http_reqs.load(Ordering::Acquire), 1);

        http_stop.store(true, Ordering::Release);
        let _ = http_task.join();

        drop(s1);
        drop(s2);
        assert_eq!(
            host.blocks_stats(),
            Ok(wasos_app::BlocksStats { total_bytes: 0 })
        );
        assert_eq!(
            host.blocks_async_stats(),
            Ok(wasos_app::AsyncBlocksStats {
                active_resources: 0,
                inflight_reads: 0,
                reserved_bytes: 0,
            })
        );
    }

    pub fn run_host_async_read_isolation() {
        let original = sample_payload(140_000);
        let pki = TestPki::generate("localhost");
        let untrusted_pki = TestPki::generate("localhost");
        let url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root_raw) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root_raw.as_bytes());

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let o1 = VerifiedOrigin::https("assets.example", None).unwrap();
        let o2 = VerifiedOrigin::https("other.example", None).unwrap();
        let e1 = host
            .host_navigate(s1.id(), o1.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let e2 = host
            .host_navigate(s2.id(), o2.clone(), AppRoute::parse("/").unwrap())
            .unwrap();

        let barrier = Arc::new(BarrierTransport::new(pack.clone()));

        // Validaciones en registro.
        assert_eq!(
            host.register_verified_resource_with_transport(
                s1.id(),
                &o2,
                e1.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                barrier.clone(),
            ),
            Err(BlockError::WrongOwner)
        );
        assert_eq!(
            host.register_verified_resource_with_transport(
                s1.id(),
                &o1,
                wasos_protocol::NavGeneration(999),
                url.clone(),
                root,
                original.len() as u64,
                &index,
                barrier.clone(),
            ),
            Err(BlockError::StaleGeneration)
        );
        let mut bad_index = index;
        bad_index[79] ^= 1;
        assert_eq!(
            host.register_verified_resource_with_transport(
                s1.id(),
                &o1,
                e1.generation,
                url.clone(),
                root,
                original.len() as u64,
                &bad_index,
                barrier.clone(),
            ),
            Err(BlockError::HashMismatch)
        );
        let bad_ip_url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
        assert!(
            host.register_verified_resource(
                s1.id(),
                &o1,
                e1.generation,
                bad_ip_url,
                "127.0.0.1:443".parse().unwrap(),
                root,
                original.len() as u64,
                &index,
            )
            .is_err()
        );
        // CA no confiable rechazada en registro/lectura sin filtrar datos.
        let untrusted_host = wasos_app::boot().unwrap();
        let impostor = TestTlsServer::start_ranges(&untrusted_pki, pack.clone());
        let imp_url = NetUrl::parse_https(&format!(
            "https://localhost:{}/data.bao",
            impostor.addr().port()
        ))
        .unwrap();
        let mut imp_pack = Vec::new();
        let (imp_idx, imp_root) = publish_bao(&imp_url, &original, &mut imp_pack).unwrap();
        let su = untrusted_host.open_session().unwrap();
        let ou = VerifiedOrigin::https("localhost", Some(impostor.addr().port())).unwrap();
        let eu = untrusted_host
            .host_navigate(su.id(), ou.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        assert!(
            untrusted_host
                .register_verified_resource(
                    su.id(),
                    &ou,
                    eu.generation,
                    imp_url,
                    impostor.addr(),
                    Blake3Hash(*imp_root.as_bytes()),
                    original.len() as u64,
                    &imp_idx,
                )
                .is_err()
        );
        assert_eq!(impostor.request_count(), 0);
        assert_eq!(
            untrusted_host
                .blocks_async_stats()
                .unwrap()
                .active_resources,
            0
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);

        let r1 = host
            .register_verified_resource_with_transport(
                s1.id(),
                &o1,
                e1.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                barrier.clone(),
            )
            .unwrap();
        let r2 = host
            .register_verified_resource_with_transport(
                s2.id(),
                &o2,
                e2.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                Arc::new(BarrierTransport::new(pack.clone())),
            )
            .unwrap();

        // Aislamiento entre sesiones.
        assert_eq!(
            host.start_verified_read(s2.id(), r1, ByteRange::new(0, 15).unwrap()),
            Err(BlockError::WrongOwner)
        );
        assert_eq!(
            host.revoke_verified_resource(s2.id(), r1),
            Err(BlockError::WrongOwner)
        );

        // Cancelación explícita con transporte bloqueado en barrera.
        let range = ByteRange::new(0, 31).unwrap();
        let q1 = host.start_verified_read(s1.id(), r1, range).unwrap();
        barrier.wait_entered(1);
        assert_eq!(host.poll_verified_read(s1.id(), q1), Ok(ReadPoll::Pending));
        assert_eq!(host.blocks_session_inflight(s1.id()), Ok(1));
        assert_eq!(host.blocks_session_reserved_bytes(s1.id()), Ok(32));

        // Otra sesión no puede leer ni cancelar q1.
        assert_eq!(
            host.poll_verified_read(s2.id(), q1),
            Err(BlockError::WrongOwner)
        );
        assert_eq!(
            host.cancel_verified_read(s2.id(), q1),
            Err(BlockError::WrongOwner)
        );

        assert_eq!(host.cancel_verified_read(s1.id(), q1), Ok(true));
        assert_eq!(host.blocks_session_inflight(s1.id()), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s1.id()), Ok(0));
        barrier.release();
        thread::sleep(Duration::from_millis(20));
        assert_eq!(
            host.poll_verified_read(s1.id(), q1),
            Err(BlockError::NotFound)
        );
        assert_eq!(host.blocks_session_bytes(s1.id()), Ok(0));

        // Cambio de generación (nav_reload) cancela lectura de s1 y revoca r1 mientras s2 progresa.
        let b_reload = Arc::new(BarrierTransport::new(pack.clone()));
        let r1_reload = host
            .register_verified_resource_with_transport(
                s1.id(),
                &o1,
                e1.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b_reload.clone(),
            )
            .unwrap();
        let b_s2 = Arc::new(BarrierTransport::new(pack.clone()));
        let r2_ok = host
            .register_verified_resource_with_transport(
                s2.id(),
                &o2,
                e2.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b_s2.clone(),
            )
            .unwrap();
        let q_reload = host.start_verified_read(s1.id(), r1_reload, range).unwrap();
        let q_s2 = host.start_verified_read(s2.id(), r2_ok, range).unwrap();
        b_reload.wait_entered(1);
        b_s2.wait_entered(1);

        let reloaded = host.nav_reload(s1.id()).unwrap();
        assert!(reloaded.generation.0 > e1.generation.0);
        assert_eq!(host.blocks_session_inflight(s1.id()), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s1.id()), Ok(0));
        assert_eq!(
            host.start_verified_read(s1.id(), r1_reload, range),
            Err(BlockError::NotFound)
        );
        b_reload.release();
        b_s2.release();
        assert_eq!(wait_ready(&host, s2.id(), q_s2).unwrap(), &original[0..=31]);
        assert_eq!(
            host.poll_verified_read(s1.id(), q_reload),
            Err(BlockError::NotFound)
        );
        assert_eq!(host.blocks_session_bytes(s1.id()), Ok(0));
        let _ = r2;

        // Aborto rápido de socket TCP real colgado.
        let hang_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let hang_addr = hang_listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicBool::new(false));
        let client_eof = Arc::new(AtomicBool::new(false));
        let accepted_c = Arc::clone(&accepted);
        let eof_c = Arc::clone(&client_eof);
        let hang_thread = thread::spawn(move || {
            let (mut sock, _) = hang_listener.accept().unwrap();
            accepted_c.store(true, Ordering::Release);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(1500)));
            let mut buf = [0u8; 256];
            loop {
                match sock.read(&mut buf) {
                    Ok(0) => {
                        eof_c.store(true, Ordering::Release);
                        break;
                    }
                    Ok(_) => continue,
                    Err(_) => break,
                }
            }
        });
        let hang_url = NetUrl::parse_https_or_loopback_http(&format!(
            "http://127.0.0.1:{}/hang.bao",
            hang_addr.port()
        ))
        .unwrap();
        let mut hang_pack = Vec::new();
        let (hang_index, hang_root) = publish_bao(&hang_url, &original, &mut hang_pack).unwrap();
        let hang_origin =
            VerifiedOrigin::http_loopback("127.0.0.1", Some(hang_addr.port())).unwrap();
        let eh = host
            .host_navigate(s1.id(), hang_origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let rh = host
            .register_verified_resource(
                s1.id(),
                &hang_origin,
                eh.generation,
                hang_url,
                hang_addr,
                Blake3Hash(*hang_root.as_bytes()),
                original.len() as u64,
                &hang_index,
            )
            .unwrap();
        let qh = host.start_verified_read(s1.id(), rh, range).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !accepted.load(Ordering::Acquire) {
            assert!(
                Instant::now() < deadline,
                "servidor colgado no aceptó conexión"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let cancel_start = Instant::now();
        assert_eq!(host.cancel_verified_read(s1.id(), qh), Ok(true));
        assert!(cancel_start.elapsed() < Duration::from_millis(200));
        hang_thread.join().unwrap();
        assert!(
            client_eof.load(Ordering::Acquire),
            "el socket colgado debió cerrarse rápidamente tras cancelar"
        );

        // Prueba Bao alterada y respuesta HTTP 200 en vez de 206.
        let bad_t = Arc::new(BarrierTransport::new(pack.clone()));
        bad_t.corrupt_first_byte.store(true, Ordering::Release);
        bad_t.release();
        let r_bad = host
            .register_verified_resource_with_transport(
                s1.id(),
                &hang_origin,
                eh.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                bad_t.clone(),
            )
            .unwrap();
        let q_bad = host.start_verified_read(s1.id(), r_bad, range).unwrap();
        assert_eq!(
            wait_ready(&host, s1.id(), q_bad),
            Err(BlockError::HashMismatch)
        );
        assert_eq!(host.blocks_session_bytes(s1.id()), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s1.id()), Ok(0));

        bad_t.corrupt_first_byte.store(false, Ordering::Release);
        bad_t.status_override.store(200, Ordering::Release);
        let q_200 = host.start_verified_read(s1.id(), r_bad, range).unwrap();
        assert_eq!(
            wait_ready(&host, s1.id(), q_200),
            Err(BlockError::InvalidContentRange)
        );
        assert_eq!(host.blocks_session_bytes(s1.id()), Ok(0));

        // Reserva de bytes impide superar max_bytes_per_session con dos vuelos concurrentes.
        assert!(host.remove_blocks());
        host.install_blocks_with_limits(BlockLimits::new(64, 64, 128).unwrap())
            .unwrap();
        host.set_blocks_async_limits(AsyncBlockLimits::new(4, 2, 2).unwrap())
            .unwrap();
        let s5 = host.open_session().unwrap();
        let o5 = VerifiedOrigin::https("q5.example", None).unwrap();
        let e5 = host
            .host_navigate(s5.id(), o5.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let b_q5 = Arc::new(BarrierTransport::new(pack.clone()));
        let r5 = host
            .register_verified_resource_with_transport(
                s5.id(),
                &o5,
                e5.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b_q5.clone(),
            )
            .unwrap();
        let q5a = host
            .start_verified_read(s5.id(), r5, ByteRange::new(0, 47).unwrap())
            .unwrap();
        b_q5.wait_entered(1);
        let reqs_before_b = b_q5.requests.load(Ordering::Acquire);
        assert_eq!(
            host.start_verified_read(s5.id(), r5, ByteRange::new(0, 31).unwrap()),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(b_q5.requests.load(Ordering::Acquire), reqs_before_b);
        b_q5.release();
        assert_eq!(wait_ready(&host, s5.id(), q5a).unwrap(), &original[0..=47]);
        drop(s5);

        // Cuotas concurrentes y de bytes con reserva en admisión.
        assert!(host.remove_blocks());
        host.install_blocks_with_limits(BlockLimits::new(64, 64, 128).unwrap())
            .unwrap();
        host.set_blocks_async_limits(AsyncBlockLimits::new(4, 1, 2).unwrap())
            .unwrap();

        let s3 = host.open_session().unwrap();
        let s4 = host.open_session().unwrap();
        let o3 = VerifiedOrigin::https("q3.example", None).unwrap();
        let o4 = VerifiedOrigin::https("q4.example", None).unwrap();
        let e3 = host
            .host_navigate(s3.id(), o3.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let e4 = host
            .host_navigate(s4.id(), o4.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let b_q = Arc::new(BarrierTransport::new(pack.clone()));
        let r3 = host
            .register_verified_resource_with_transport(
                s3.id(),
                &o3,
                e3.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b_q.clone(),
            )
            .unwrap();
        let b_q4 = Arc::new(BarrierTransport::new(pack));
        let r4 = host
            .register_verified_resource_with_transport(
                s4.id(),
                &o4,
                e4.generation,
                url,
                root,
                original.len() as u64,
                &index,
                b_q4.clone(),
            )
            .unwrap();

        let q3a = host
            .start_verified_read(s3.id(), r3, ByteRange::new(0, 63).unwrap())
            .unwrap();
        b_q.wait_entered(1);
        let reqs_before = b_q.requests.load(Ordering::Acquire);
        assert_eq!(
            host.start_verified_read(s3.id(), r3, ByteRange::new(0, 0).unwrap()),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(b_q.requests.load(Ordering::Acquire), reqs_before);

        // s4 sigue progresando mientras s3 está saturada.
        let q4a = host
            .start_verified_read(s4.id(), r4, ByteRange::new(0, 63).unwrap())
            .unwrap();
        b_q4.wait_entered(1);

        // Cierre bajo carga en s3 libera sus cuotas sin dañar s4.
        drop(s3);
        b_q.release();
        b_q4.release();
        assert_eq!(wait_ready(&host, s4.id(), q4a).unwrap(), &original[0..=63]);
        assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
        let _ = q3a;

        // remove_blocks limpia todo y deja Unavailable.
        assert!(host.remove_blocks());
        assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
    }

    struct TempCacheDir(std::path::PathBuf);

    impl TempCacheDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(1);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("wasos-t06-app-{label}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempCacheDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct CountingRangeTransport {
        pack: Vec<u8>,
        offline: AtomicBool,
        calls: AtomicUsize,
    }

    impl CountingRangeTransport {
        fn new(pack: Vec<u8>, offline: bool) -> Self {
            Self {
                pack,
                offline: AtomicBool::new(offline),
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl RangeTransport for CountingRangeTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            if self.offline.load(Ordering::Acquire) {
                return Err(BlockError::TransportFailed);
            }
            let total = self.pack.len() as u64;
            let body = self.pack[range.start as usize..=range.end as usize].to_vec();
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {}-{}/{total}", range.start, range.end),
                body,
            })
        }
    }

    pub fn run_disk_block_cache_verified_reuse() {
        let dir = TempCacheDir::new("reuse");
        let original = sample_payload(200_123); // 4 bloques: 0..=3
        let pki = TestPki::generate("localhost");

        let mut pack_dummy = Vec::new();
        let dummy_url = NetUrl::parse_https("https://localhost:443/data.bao").unwrap();
        let _ = publish_bao(&dummy_url, &original, &mut pack_dummy).unwrap();
        let tls_server = TestTlsServer::start_ranges(&pki, pack_dummy);
        let tls_port = tls_server.addr().port();
        let tls_url =
            NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
        let mut pack_tls = Vec::new();
        let (index_tls, root_tls) = publish_bao(&tls_url, &original, &mut pack_tls).unwrap();
        let root_tls = Blake3Hash(*root_tls.as_bytes());

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        host.enable_blocks_disk_cache(dir.path(), wasos_protocol::BlockDiskCacheLimits::default())
            .unwrap();

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("localhost", Some(tls_port)).unwrap();
        let e1 = host
            .host_navigate(s1.id(), origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let res1 = host
            .register_verified_resource(
                s1.id(),
                &origin,
                e1.generation,
                tls_url.clone(),
                tls_server.addr(),
                root_tls,
                original.len() as u64,
                &index_tls,
            )
            .unwrap();

        // Leer cabeza (bloque 0), cruce 64 KiB (bloques 0 y 1) y cola (bloque 3).
        // Bloque 0 debe descargarse una sola vez; bloque 2 nunca se consulta.
        let r_head = ByteRange::new(0, 15).unwrap();
        let r_cross = ByteRange::new(65_500, 65_600).unwrap();
        let r_tail = ByteRange::new(199_900, 200_122).unwrap();

        let q1 = host.start_verified_read(s1.id(), res1, r_head).unwrap();
        assert_eq!(wait_ready(&host, s1.id(), q1).unwrap(), &original[0..=15]);
        let q2 = host.start_verified_read(s1.id(), res1, r_cross).unwrap();
        assert_eq!(
            wait_ready(&host, s1.id(), q2).unwrap(),
            &original[65_500..=65_600]
        );
        let q3 = host.start_verified_read(s1.id(), res1, r_tail).unwrap();
        assert_eq!(
            wait_ready(&host, s1.id(), q3).unwrap(),
            &original[199_900..=200_122]
        );

        assert_eq!(tls_server.served_ranges().len(), 3);
        let st = host.blocks_disk_cache_stats().unwrap().unwrap();
        assert_eq!(st.entries, 3);
        assert_eq!(st.misses, 3);
        assert!(st.hits >= 1);

        // Segunda sesión en el mismo origen reutiliza disco sin tocar TLS.
        let s2 = host.open_session().unwrap();
        let e2 = host
            .host_navigate(s2.id(), origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let res2 = host
            .register_verified_resource(
                s2.id(),
                &origin,
                e2.generation,
                tls_url.clone(),
                tls_server.addr(),
                root_tls,
                original.len() as u64,
                &index_tls,
            )
            .unwrap();
        for range in [r_head, r_cross, r_tail] {
            let q = host.start_verified_read(s2.id(), res2, range).unwrap();
            assert_eq!(
                wait_ready(&host, s2.id(), q).unwrap(),
                &original[range.start as usize..=range.end as usize]
            );
        }
        assert_eq!(tls_server.served_ranges().len(), 3);

        drop(s1);
        drop(s2);
        drop(host);
        drop(tls_server);

        // Reinicio en frío con transporte offline: todo sale de disco tras revalidación Bao.
        let cold_host = wasos_app::boot().unwrap();
        cold_host
            .enable_blocks_disk_cache(dir.path(), wasos_protocol::BlockDiskCacheLimits::default())
            .unwrap();
        let sc = cold_host.open_session().unwrap();
        let ec = cold_host
            .host_navigate(sc.id(), origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let offline = Arc::new(CountingRangeTransport::new(pack_tls, true));
        let res_cold = cold_host
            .register_verified_resource_with_transport(
                sc.id(),
                &origin,
                ec.generation,
                tls_url.clone(),
                root_tls,
                original.len() as u64,
                &index_tls,
                offline.clone(),
            )
            .unwrap();
        for range in [r_head, r_cross, r_tail] {
            let q = cold_host
                .start_verified_read(sc.id(), res_cold, range)
                .unwrap();
            assert_eq!(
                wait_ready(&cold_host, sc.id(), q).unwrap(),
                &original[range.start as usize..=range.end as usize]
            );
        }
        assert_eq!(offline.calls.load(Ordering::Acquire), 0);

        // Nueva versión v2 (distinta raíz confiable) no reutiliza v1 obsoleta.
        let mut v2 = original.clone();
        v2[0] ^= 0x5A;
        let mut pack_v2 = Vec::new();
        let (index_v2, root_v2) = publish_bao(&tls_url, &v2, &mut pack_v2).unwrap();
        let root_v2 = Blake3Hash(*root_v2.as_bytes());
        let online_v2 = Arc::new(CountingRangeTransport::new(pack_v2, false));
        let res_v2 = cold_host
            .register_verified_resource_with_transport(
                sc.id(),
                &origin,
                ec.generation,
                tls_url,
                root_v2,
                v2.len() as u64,
                &index_v2,
                online_v2.clone(),
            )
            .unwrap();
        let qv2 = cold_host
            .start_verified_read(sc.id(), res_v2, r_head)
            .unwrap();
        assert_eq!(wait_ready(&cold_host, sc.id(), qv2).unwrap(), &v2[0..=15]);
        assert_eq!(online_v2.calls.load(Ordering::Acquire), 1);
    }

    pub fn run_disk_block_cache_tamper_and_isolation() {
        let dir = TempCacheDir::new("tamper");
        let ext = TempCacheDir::new("tamper_ext");
        let original = sample_payload(200_123); // 4 bloques: 0..=3
        let url = NetUrl::parse_https("https://shared.example/data.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root_raw) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root_raw.as_bytes());

        let host = wasos_app::boot().unwrap();

        // Raíz symlink rechazada.
        #[cfg(unix)]
        {
            let link = ext.path().join("root-link");
            std::os::unix::fs::symlink(dir.path(), &link).unwrap();
            assert_eq!(
                host.enable_blocks_disk_cache(
                    &link,
                    wasos_protocol::BlockDiskCacheLimits::default()
                ),
                Err(BlockError::InvalidLimits)
            );
        }

        // Cuotas pequeñas: 2 entradas por origen, 4 entradas globales.
        let limits = wasos_protocol::BlockDiskCacheLimits::new(
            128 * 1024,
            2 * 128 * 1024,
            4 * 128 * 1024,
            2,
            4,
        )
        .unwrap();
        host.enable_blocks_disk_cache(dir.path(), limits).unwrap();

        let sa = host.open_session().unwrap();
        let sb = host.open_session().unwrap();
        let sc = host.open_session().unwrap();
        let oa = VerifiedOrigin::https("a.example", None).unwrap();
        let ob = VerifiedOrigin::https("b.example", None).unwrap();
        let oc = VerifiedOrigin::https("c.example", None).unwrap();
        let ea = host
            .host_navigate(sa.id(), oa.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let eb = host
            .host_navigate(sb.id(), ob.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let ec = host
            .host_navigate(sc.id(), oc.clone(), AppRoute::parse("/").unwrap())
            .unwrap();

        let ta = Arc::new(CountingRangeTransport::new(pack.clone(), false));
        let tb = Arc::new(CountingRangeTransport::new(pack.clone(), false));
        let tc = Arc::new(CountingRangeTransport::new(pack.clone(), false));
        let ra = host
            .register_verified_resource_with_transport(
                sa.id(),
                &oa,
                ea.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                ta.clone(),
            )
            .unwrap();
        let rb = host
            .register_verified_resource_with_transport(
                sb.id(),
                &ob,
                eb.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                tb.clone(),
            )
            .unwrap();
        let rc = host
            .register_verified_resource_with_transport(
                sc.id(),
                &oc,
                ec.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                tc.clone(),
            )
            .unwrap();

        let b0 = ByteRange::new(0, 15).unwrap();
        let b1 = ByteRange::new(65_536, 65_551).unwrap();
        let b2 = ByteRange::new(131_072, 131_087).unwrap();
        let b3 = ByteRange::new(196_608, 196_623).unwrap();

        // 1. Aislamiento de origen: A cachea bloques 0 y 1; B no debe reutilizarlos.
        for r in [b0, b1] {
            let q = host.start_verified_read(sa.id(), ra, r).unwrap();
            assert_eq!(
                wait_ready(&host, sa.id(), q).unwrap(),
                &original[r.start as usize..=r.end as usize]
            );
        }
        assert_eq!(ta.calls.load(Ordering::Acquire), 2);
        let qb0 = host.start_verified_read(sb.id(), rb, b0).unwrap();
        assert_eq!(wait_ready(&host, sb.id(), qb0).unwrap(), &original[0..=15]);
        assert_eq!(tb.calls.load(Ordering::Acquire), 1);

        // 2. Desalojo aislado por cuota de origen: A pide bloque 2 y desaloja su LRU (b0);
        //    B sigue acertando en disco en modo offline.
        let qa2 = host.start_verified_read(sa.id(), ra, b2).unwrap();
        assert_eq!(
            wait_ready(&host, sa.id(), qa2).unwrap(),
            &original[131_072..=131_087]
        );
        tb.offline.store(true, Ordering::Release);
        let qb0_hit = host.start_verified_read(sb.id(), rb, b0).unwrap();
        assert_eq!(
            wait_ready(&host, sb.id(), qb0_hit).unwrap(),
            &original[0..=15]
        );
        assert_eq!(tb.calls.load(Ordering::Acquire), 1);

        // 3. Cuota global: C añade 2 bloques y el total permanece <= 4.
        for r in [b2, b3] {
            let q = host.start_verified_read(sc.id(), rc, r).unwrap();
            assert_eq!(
                wait_ready(&host, sc.id(), q).unwrap(),
                &original[r.start as usize..=r.end as usize]
            );
        }
        let st = host.blocks_disk_cache_stats().unwrap().unwrap();
        assert!(st.entries <= limits.max_total_entries);
        assert!(st.total_bytes <= limits.max_total_bytes);
        assert!(st.evictions > 0);

        // 4. Corrupción en disco: rechazo en offline y autorreparación en online.
        let path_a2 = host
            .blocks_disk_cache_path(&oa, root, original.len() as u64, 2)
            .unwrap();
        if !path_a2.exists() {
            let q = host.start_verified_read(sa.id(), ra, b2).unwrap();
            let _ = wait_ready(&host, sa.id(), q).unwrap();
        }
        let mut raw_a2 = std::fs::read(&path_a2).unwrap();
        let last = raw_a2.len() - 1;
        raw_a2[last] ^= 0xFF;
        std::fs::write(&path_a2, &raw_a2).unwrap();

        let ta_offline = Arc::new(CountingRangeTransport::new(pack.clone(), true));
        let ra_off = host
            .register_verified_resource_with_transport(
                sa.id(),
                &oa,
                ea.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                ta_offline,
            )
            .unwrap();
        let bytes_before = host.blocks_session_bytes(sa.id()).unwrap();
        let fail_before = host
            .blocks_disk_cache_stats()
            .unwrap()
            .unwrap()
            .revalidation_failures;
        let q_bad = host.start_verified_read(sa.id(), ra_off, b2).unwrap();
        assert_eq!(
            wait_ready(&host, sa.id(), q_bad),
            Err(BlockError::TransportFailed)
        );
        assert_eq!(host.blocks_session_bytes(sa.id()).unwrap(), bytes_before);
        assert!(!path_a2.exists());
        assert!(
            host.blocks_disk_cache_stats()
                .unwrap()
                .unwrap()
                .revalidation_failures
                > fail_before
        );

        // Repoblar, corromper otra vez y autorreparar vía transporte online.
        let q_repop = host.start_verified_read(sa.id(), ra, b2).unwrap();
        let _ = wait_ready(&host, sa.id(), q_repop).unwrap();
        let calls_before = ta.calls.load(Ordering::Acquire);
        let mut raw_a2 = std::fs::read(&path_a2).unwrap();
        let last = raw_a2.len() - 1;
        raw_a2[last] ^= 0x0F;
        std::fs::write(&path_a2, &raw_a2).unwrap();
        let q_heal = host.start_verified_read(sa.id(), ra, b2).unwrap();
        assert_eq!(
            wait_ready(&host, sa.id(), q_heal).unwrap(),
            &original[131_072..=131_087]
        );
        assert_eq!(ta.calls.load(Ordering::Acquire), calls_before + 1);
        let q_healed_hit = host.start_verified_read(sa.id(), ra, b2).unwrap();
        assert_eq!(
            wait_ready(&host, sa.id(), q_healed_hit).unwrap(),
            &original[131_072..=131_087]
        );
        assert_eq!(ta.calls.load(Ordering::Acquire), calls_before + 1);

        // 5. Copia de archivo de A en la ruta de B: B rechaza sin filtrar bytes.
        let path_b1 = host
            .blocks_disk_cache_path(&ob, root, original.len() as u64, 1)
            .unwrap();
        let valid_a2 = std::fs::read(&path_a2).unwrap();
        std::fs::create_dir_all(path_b1.parent().unwrap()).unwrap();
        std::fs::write(&path_b1, &valid_a2).unwrap();
        let fail_swap = host
            .blocks_disk_cache_stats()
            .unwrap()
            .unwrap()
            .revalidation_failures;
        let q_swap = host.start_verified_read(sb.id(), rb, b1).unwrap();
        assert_eq!(
            wait_ready(&host, sb.id(), q_swap),
            Err(BlockError::TransportFailed)
        );
        assert!(!path_b1.exists());
        assert!(
            host.blocks_disk_cache_stats()
                .unwrap()
                .unwrap()
                .revalidation_failures
                > fail_swap
        );

        // 6. Sustitución de archivo cacheado por symlink a archivo secreto externo.
        #[cfg(unix)]
        {
            let secret = ext.path().join("secret.dat");
            std::fs::write(&secret, b"NO-LEAK").unwrap();
            std::fs::create_dir_all(path_b1.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&secret, &path_b1).unwrap();
            let fail_sym = host
                .blocks_disk_cache_stats()
                .unwrap()
                .unwrap()
                .revalidation_failures;
            let q_sym = host.start_verified_read(sb.id(), rb, b1).unwrap();
            assert_eq!(
                wait_ready(&host, sb.id(), q_sym),
                Err(BlockError::TransportFailed)
            );
            assert!(std::fs::symlink_metadata(&path_b1).is_err());
            assert_eq!(std::fs::read(&secret).unwrap(), b"NO-LEAK");
            assert!(
                host.blocks_disk_cache_stats()
                    .unwrap()
                    .unwrap()
                    .revalidation_failures
                    > fail_sym
            );
        }

        // 7. Limpieza selectiva por origen y retirada en caliente.
        let qb_clean = host.start_verified_read(sb.id(), rb, b0).unwrap();
        // Asegurar que B tiene bloque 0 antes de limpiar A.
        if wait_ready(&host, sb.id(), qb_clean).is_err() {
            tb.offline.store(false, Ordering::Release);
            let q = host.start_verified_read(sb.id(), rb, b0).unwrap();
            assert_eq!(wait_ready(&host, sb.id(), q).unwrap(), &original[0..=15]);
            tb.offline.store(true, Ordering::Release);
        }
        assert!(host.clear_blocks_disk_cache_origin(&oa).unwrap() >= 1);
        assert_eq!(host.blocks_disk_cache_origin_bytes(&oa), Ok(0));
        let qb_still = host.start_verified_read(sb.id(), rb, b0).unwrap();
        assert_eq!(
            wait_ready(&host, sb.id(), qb_still).unwrap(),
            &original[0..=15]
        );

        assert!(host.remove_blocks());
        assert_eq!(host.blocks_disk_cache_stats(), Err(BlockError::Unavailable));
    }

    fn structured_block(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| b"wasos-progressive-compressed-block-0123456789\n"[i % 46])
            .collect()
    }

    fn entropy_block(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed ^ 0xD6E8_FEB8_6659_FD93;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 20) as u8
            })
            .collect()
    }

    fn make_lz4_rle_bomb_frame(expected_raw_len: usize) -> Vec<u8> {
        let mut match_extra = (expected_raw_len - 1) - 4;
        let mut payload = vec![0x1F, 0x00, 0x01, 0x00];
        while match_extra >= 255 {
            payload.push(255);
            match_extra -= 255;
        }
        payload.push(match_extra as u8);
        let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
        frame.push(1); // Lz4
        frame.extend_from_slice(&(expected_raw_len as u32).to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&payload);
        frame
    }

    fn make_lz4_midstream_bomb_frame(expected_raw_len: usize, overflow: usize) -> Vec<u8> {
        let lit_len = expected_raw_len.div_ceil(8).max(16);
        let mut payload = Vec::new();
        payload.push((lit_len.min(15) as u8) << 4 | 0x0F);
        if lit_len >= 15 {
            let mut rem = lit_len - 15;
            while rem >= 255 {
                payload.push(255);
                rem -= 255;
            }
            payload.push(rem as u8);
        }
        payload.extend(std::iter::repeat_n(0x5Au8, lit_len));
        payload.extend_from_slice(&1u16.to_le_bytes());
        let mut match_extra = (expected_raw_len - lit_len + overflow) - 4;
        while match_extra >= 255 {
            payload.push(255);
            match_extra -= 255;
        }
        payload.push(match_extra as u8);
        let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
        frame.push(1); // Lz4
        frame.extend_from_slice(&(expected_raw_len as u32).to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&payload);
        frame
    }

    struct PerBlockRangeTransport {
        pack_size: u64,
        blocks: Vec<(ByteRange, Vec<u8>)>,
    }

    impl RangeTransport for PerBlockRangeTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            for (r, body) in &self.blocks {
                if *r == range {
                    return Ok(RangeResponse {
                        status: 206,
                        content_range: format!("bytes {}-{}/{}", r.start, r.end, self.pack_size),
                        body: body.clone(),
                    });
                }
            }
            Err(BlockError::InvalidRange)
        }
    }

    pub fn run_compressed_block_verified_stream() {
        let pki = TestPki::generate("localhost");
        let dummy_comp = NetUrl::parse_https("https://localhost:443/pack_v2.bao").unwrap();
        let dummy_raw = NetUrl::parse_https("https://localhost:443/pack_v1.bao").unwrap();

        let mut payload = Vec::with_capacity(65536 * 3 + 20_000);
        payload.extend(structured_block(65536));
        payload.extend(structured_block(65536));
        payload.extend(entropy_block(65536, 0x1234_ABCD_5678_90EF));
        payload.extend(structured_block(20_000));

        let mut raw_pack = Vec::new();
        let _ = publish_bao(&dummy_raw, &payload, &mut raw_pack).unwrap();
        let mut comp_pack = Vec::new();
        let (_, comp_root_dummy) =
            publish_bao_compressed(&dummy_comp, &payload, &mut comp_pack).unwrap();
        assert!(comp_pack.len() < raw_pack.len());

        let tls_comp = TestTlsServer::start_ranges(&pki, comp_pack);
        let tls_raw = TestTlsServer::start_ranges(&pki, raw_pack);
        let comp_port = tls_comp.addr().port();
        let raw_port = tls_raw.addr().port();
        let origin_comp = VerifiedOrigin::https("localhost", Some(comp_port)).unwrap();
        let url_comp =
            NetUrl::parse_https(&format!("https://localhost:{comp_port}/pack_v2.bao")).unwrap();
        let url_raw =
            NetUrl::parse_https(&format!("https://localhost:{raw_port}/pack_v1.bao")).unwrap();

        let mut raw_pack_check = Vec::new();
        let (raw_idx_bytes, raw_root) =
            publish_bao(&url_raw, &payload, &mut raw_pack_check).unwrap();
        let mut comp_pack_check = Vec::new();
        let (comp_idx_bytes, comp_root) =
            publish_bao_compressed(&url_comp, &payload, &mut comp_pack_check).unwrap();
        assert_eq!(comp_root_dummy, comp_root);
        assert_eq!(raw_root, comp_root);

        let comp_index =
            StaticIndex::open(&comp_idx_bytes, &url_comp, comp_root, payload.len() as u64).unwrap();
        let raw_index =
            StaticIndex::open(&raw_idx_bytes, &url_raw, raw_root, payload.len() as u64).unwrap();
        assert!(comp_index.is_compressed());
        assert!(!raw_index.is_compressed());

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let s = host.open_session().unwrap();
        let nav = host
            .host_navigate(
                s.id(),
                origin_comp.clone(),
                AppRoute::parse("/index.wasm").unwrap(),
            )
            .unwrap();

        let res_comp = host
            .register_verified_resource(
                s.id(),
                &origin_comp,
                nav.generation,
                url_comp.clone(),
                tls_comp.addr(),
                Blake3Hash(*comp_root.as_bytes()),
                payload.len() as u64,
                &comp_idx_bytes,
            )
            .unwrap();
        let res_raw = host
            .register_verified_resource(
                s.id(),
                &origin_comp,
                nav.generation,
                url_raw.clone(),
                tls_raw.addr(),
                Blake3Hash(*raw_root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
            )
            .unwrap();

        // Leer rango cruzando frontera entre bloque 1 (Lz4) y bloque 2 (Raw) + bloque 3 final.
        let cross_range = ByteRange::new(65536 * 2 - 128, 65536 * 2 + 127).unwrap();
        let req_cross = host
            .start_verified_read(s.id(), res_comp, cross_range)
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), req_cross).unwrap(),
            payload[cross_range.start as usize..=cross_range.end as usize]
        );
        let tail_range = ByteRange::new(65536 * 3 + 100, payload.len() as u64 - 1).unwrap();
        let req_tail = host
            .start_verified_read(s.id(), res_comp, tail_range)
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), req_tail).unwrap(),
            payload[tail_range.start as usize..=tail_range.end as usize]
        );

        let served_comp_bytes: u64 = tls_comp
            .served_ranges()
            .iter()
            .map(|&(start, end)| (end - start) + 1)
            .sum();
        let equiv_raw_bytes = raw_index.proof_range(65536).unwrap().len()
            + raw_index.proof_range(65536 * 2).unwrap().len()
            + raw_index.proof_range(65536 * 3).unwrap().len();
        assert!(
            served_comp_bytes < equiv_raw_bytes,
            "comp={served_comp_bytes} raw={equiv_raw_bytes}"
        );

        // Activar caché en disco y verificar hit + 0 peticiones TLS adicionales con WASBAO02.
        let cache_dir = TempCacheDir::new("t07-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();
        let req_seed = host
            .start_verified_read(s.id(), res_comp, cross_range)
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), req_seed).unwrap(),
            payload[cross_range.start as usize..=cross_range.end as usize]
        );
        let reqs_before_cache = tls_comp.served_ranges().len();
        let req_hit = host
            .start_verified_read(s.id(), res_comp, cross_range)
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), req_hit).unwrap(),
            payload[cross_range.start as usize..=cross_range.end as usize]
        );
        assert_eq!(tls_comp.served_ranges().len(), reqs_before_cache);
        let st = host.blocks_disk_cache_stats().unwrap().unwrap();
        assert!(st.hits >= 2, "hits={}", st.hits);

        // Recurso WASBAO01 en paralelo sigue funcionando intacto.
        let req_v1 = host
            .start_verified_read(s.id(), res_raw, cross_range)
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), req_v1).unwrap(),
            payload[cross_range.start as usize..=cross_range.end as usize]
        );
    }

    pub fn run_compressed_block_expansion_attack() {
        let host = wasos_app::boot().unwrap();
        assert_eq!(
            host.set_blocks_compression_limits(wasos_protocol::BlockCompressionLimits {
                max_compressed_bytes: 0,
                max_uncompressed_bytes: 80 * 1024,
                max_expansion_ratio: 16,
            }),
            Err(BlockError::InvalidLimits)
        );

        let cache_dir = TempCacheDir::new("t07-attack-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();

        let s = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("evil.test", None).unwrap();
        let nav = host
            .host_navigate(
                s.id(),
                origin.clone(),
                AppRoute::parse("/app.wasm").unwrap(),
            )
            .unwrap();
        let url = NetUrl::parse_https("https://evil.test/asset.bao").unwrap();
        let data = structured_block(131072);
        let mut raw_pack = Vec::new();
        let (raw_idx_bytes, root) = publish_bao(&url, &data, &mut raw_pack).unwrap();
        let raw_idx = StaticIndex::open(&raw_idx_bytes, &url, root, data.len() as u64).unwrap();
        let raw_p0_len = raw_idx.raw_proof_len(0).unwrap();
        let raw_p1_len = raw_idx.raw_proof_len(1).unwrap();
        let mut comp_pack = Vec::new();
        let (comp_idx_bytes, comp_root) =
            publish_bao_compressed(&url, &data, &mut comp_pack).unwrap();
        assert_eq!(root, comp_root);
        let comp_idx = StaticIndex::open(&comp_idx_bytes, &url, root, data.len() as u64).unwrap();
        let c0 = comp_idx.proof_range(0).unwrap();
        let valid_b0 = comp_pack[c0.start as usize..=c0.end as usize].to_vec();

        let make_evil_resource = |wire0: Vec<u8>, wire1: Vec<u8>| -> wasos_protocol::ResourceId {
            let mut idx_bytes = comp_idx_bytes.clone();
            idx_bytes[88..92].copy_from_slice(&(wire0.len() as u32).to_le_bytes());
            idx_bytes[92..96].copy_from_slice(&(wire1.len() as u32).to_le_bytes());
            let r0 = ByteRange::new(0, wire0.len() as u64 - 1).unwrap();
            let r1 = ByteRange::new(
                wire0.len() as u64,
                wire0.len() as u64 + wire1.len() as u64 - 1,
            )
            .unwrap();
            let pack_size = r1.end + 1;
            let tr = Arc::new(PerBlockRangeTransport {
                pack_size,
                blocks: vec![(r0, wire0), (r1, wire1)],
            });
            host.register_verified_resource_with_transport(
                s.id(),
                &origin,
                nav.generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                data.len() as u64,
                &idx_bytes,
                tr,
            )
            .unwrap()
        };

        let limits = wasos_protocol::BlockCompressionLimits::default();
        let c1 = comp_idx.proof_range(65536).unwrap();
        let valid_b1 = comp_pack[c1.start as usize..=c1.end as usize].to_vec();

        // Ataque 1: bomba de ratio (>16x).
        let bomb_ratio = make_lz4_rle_bomb_frame(raw_p0_len);
        let res1 = make_evil_resource(bomb_ratio, valid_b1.clone());
        let q1 = host
            .start_verified_read(s.id(), res1, ByteRange::new(0, 63).unwrap())
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), q1),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
        assert_eq!(host.blocks_async_stats().unwrap().reserved_bytes, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        // Ataque 2: bomba de desbordamiento mid-stream.
        let bomb_mid = make_lz4_midstream_bomb_frame(raw_p0_len, 256);
        let res2 = make_evil_resource(bomb_mid, valid_b1.clone());
        let q2 = host
            .start_verified_read(s.id(), res2, ByteRange::new(0, 63).unwrap())
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), q2),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        // Ataque 3: payload válidamente comprimido con 1 bit alterado en la prueba Bao.
        let rp0 = raw_idx.proof_range(0).unwrap();
        let mut tampered_proof = raw_pack[rp0.start as usize..=rp0.end as usize].to_vec();
        let last = tampered_proof.len() - 1;
        tampered_proof[last] ^= 0x01;
        let (tampered_wire, _) = encode_block_frame(&tampered_proof, limits).unwrap();
        let res3 = make_evil_resource(tampered_wire, valid_b1);
        let q3 = host
            .start_verified_read(s.id(), res3, ByteRange::new(0, 63).unwrap())
            .unwrap();
        assert_eq!(wait_ready(&host, s.id(), q3), Err(BlockError::HashMismatch));
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        // Ataque 4: lectura multi-bloque donde bloque 0 es válido y bloque 1 es bomba -> sin prefijo.
        let bomb_b1 = make_lz4_rle_bomb_frame(raw_p1_len);
        let res4 = make_evil_resource(valid_b0.clone(), bomb_b1);
        let q4 = host
            .start_verified_read(s.id(), res4, ByteRange::new(65500, 65600).unwrap())
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), q4),
            Err(BlockError::QuotaExceeded)
        );
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
        assert_eq!(host.blocks_async_stats().unwrap().reserved_bytes, 0);

        // Ataque 5: cancelación en vuelo + retirada en caliente de blocks.
        // Limpiar el bloque 0 válido cacheado durante el ataque 4 para forzar transporte.
        host.clear_blocks_disk_cache().unwrap();
        let mut two_valid = valid_b0.clone();
        two_valid.extend_from_slice(&valid_b0);
        let gate = Arc::new(BarrierTransport::new(two_valid));
        let mut gate_idx = comp_idx_bytes.clone();
        gate_idx[88..92].copy_from_slice(&(valid_b0.len() as u32).to_le_bytes());
        gate_idx[92..96].copy_from_slice(&(valid_b0.len() as u32).to_le_bytes());
        let res5 = host
            .register_verified_resource_with_transport(
                s.id(),
                &origin,
                nav.generation,
                url,
                Blake3Hash(*root.as_bytes()),
                data.len() as u64,
                &gate_idx,
                Arc::clone(&gate) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let q5 = host
            .start_verified_read(s.id(), res5, ByteRange::new(0, 63).unwrap())
            .unwrap();
        gate.wait_entered(1);
        assert_eq!(host.cancel_verified_read(s.id(), q5), Ok(true));
        gate.release();
        assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
        assert_eq!(host.blocks_async_stats().unwrap().reserved_bytes, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        assert!(host.remove_blocks());
        assert_eq!(
            host.blocks_compression_limits(),
            Err(BlockError::Unavailable)
        );
    }

    fn wait_prefetch_idle(host: &wasos_app::Host) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while host.blocks_prefetch_stats().unwrap().inflight_jobs > 0 {
            assert!(Instant::now() < deadline, "precarga del host agotó plazo");
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn run_contiguous_prefetch_verified_reuse() {
        let pki = TestPki::generate("localhost");
        let payload = structured_block(65536 * 4);
        let dummy_comp = NetUrl::parse_https("https://localhost:443/pf_v2.bao").unwrap();
        let dummy_raw = NetUrl::parse_https("https://localhost:443/pf_v1.bao").unwrap();

        let mut comp_pack = Vec::new();
        let (_, comp_root_dummy) =
            publish_bao_compressed(&dummy_comp, &payload, &mut comp_pack).unwrap();
        let mut raw_pack = Vec::new();
        let _ = publish_bao(&dummy_raw, &payload, &mut raw_pack).unwrap();

        let tls_comp = TestTlsServer::start_ranges(&pki, comp_pack);
        let tls_raw = TestTlsServer::start_ranges(&pki, raw_pack);
        let comp_port = tls_comp.addr().port();
        let raw_port = tls_raw.addr().port();
        let origin = VerifiedOrigin::https("localhost", Some(comp_port)).unwrap();
        let url_comp =
            NetUrl::parse_https(&format!("https://localhost:{comp_port}/pf_v2.bao")).unwrap();
        let url_raw =
            NetUrl::parse_https(&format!("https://localhost:{raw_port}/pf_v1.bao")).unwrap();

        let mut comp_check = Vec::new();
        let (comp_idx_bytes, comp_root) =
            publish_bao_compressed(&url_comp, &payload, &mut comp_check).unwrap();
        assert_eq!(comp_root_dummy, comp_root);
        let mut raw_check = Vec::new();
        let (raw_idx_bytes, raw_root) = publish_bao(&url_raw, &payload, &mut raw_check).unwrap();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let cache_dir = TempCacheDir::new("t08-prefetch-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();

        let s = host.open_session().unwrap();
        let nav = host
            .host_navigate(
                s.id(),
                origin.clone(),
                AppRoute::parse("/stream.wasm").unwrap(),
            )
            .unwrap();
        let res_comp = host
            .register_verified_resource(
                s.id(),
                &origin,
                nav.generation,
                url_comp,
                tls_comp.addr(),
                Blake3Hash(*comp_root.as_bytes()),
                payload.len() as u64,
                &comp_idx_bytes,
            )
            .unwrap();
        let res_raw = host
            .register_verified_resource(
                s.id(),
                &origin,
                nav.generation,
                url_raw,
                tls_raw.addr(),
                Blake3Hash(*raw_root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
            )
            .unwrap();

        // Leer bloque 0 por TLS.
        let r0 = host
            .start_verified_read(s.id(), res_comp, ByteRange::new(0, 1023).unwrap())
            .unwrap();
        assert_eq!(wait_ready(&host, s.id(), r0).unwrap(), payload[..1024]);
        let reqs_after_b0 = tls_comp.served_ranges().len();
        assert_eq!(reqs_after_b0, 1);

        // Precargar bloques contiguos 1..=2 sobre TLS real.
        let pf_range = ByteRange::new(65536, 65536 * 3 - 1).unwrap();
        let pf_id = host
            .start_verified_prefetch(s.id(), res_comp, pf_range)
            .unwrap()
            .expect("debe admitir precarga TLS");
        assert!(pf_id.0 > 0);
        wait_prefetch_idle(&host);
        let st = host.blocks_prefetch_stats().unwrap();
        assert!(st.enabled);
        assert_eq!(st.cached_blocks, 2);
        assert_eq!(st.completed_blocks, 2);
        assert_eq!(st.reserved_bytes, 0);
        let reqs_after_pf = tls_comp.served_ranges().len();
        assert_eq!(reqs_after_pf, 3);

        // Lectura explícita cruzando bloques 1..=2 -> 0 peticiones TLS adicionales.
        let cross = ByteRange::new(65536 + 500, 65536 * 2 + 500).unwrap();
        let r_hit = host.start_verified_read(s.id(), res_comp, cross).unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), r_hit).unwrap(),
            payload[cross.start as usize..=cross.end as usize]
        );
        assert_eq!(tls_comp.served_ranges().len(), reqs_after_pf);
        assert!(host.blocks_prefetch_stats().unwrap().cache_hits >= 2);

        // Compatibilidad con WASBAO01 sobre TLS: bloques 0..=1 ya están verificados en DiskBlockCache
        // (0 peticiones TLS adicionales), y tras limpiar caché de disco, bloque 3 llega por TLS real.
        let pf_raw = host
            .start_verified_prefetch(s.id(), res_raw, ByteRange::new(0, 65536 * 2 - 1).unwrap())
            .unwrap()
            .expect("precarga WASBAO01 desde DiskBlockCache");
        assert!(pf_raw.0 > pf_id.0);
        wait_prefetch_idle(&host);
        assert_eq!(tls_raw.served_ranges().len(), 0);
        let r_raw = host
            .start_verified_read(s.id(), res_raw, ByteRange::new(100, 65536 + 100).unwrap())
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), r_raw).unwrap(),
            payload[100..=65536 + 100]
        );
        assert_eq!(tls_raw.served_ranges().len(), 0);

        host.clear_blocks_disk_cache().unwrap();
        let pf_raw_net = host
            .start_verified_prefetch(
                s.id(),
                res_raw,
                ByteRange::new(65536 * 3, 65536 * 4 - 1).unwrap(),
            )
            .unwrap()
            .expect("precarga WASBAO01 por TLS");
        assert!(pf_raw_net.0 > pf_raw.0);
        wait_prefetch_idle(&host);
        assert_eq!(tls_raw.served_ranges().len(), 1);
        let r_raw_net = host
            .start_verified_read(
                s.id(),
                res_raw,
                ByteRange::new(65536 * 3 + 16, 65536 * 3 + 200).unwrap(),
            )
            .unwrap();
        assert_eq!(
            wait_ready(&host, s.id(), r_raw_net).unwrap(),
            payload[65536 * 3 + 16..=65536 * 3 + 200]
        );
        assert_eq!(tls_raw.served_ranges().len(), 1);

        // Diferimiento de precarga detrás de una demanda activa.
        let s2 = host.open_session().unwrap();
        let nav2 = host
            .host_navigate(
                s2.id(),
                origin.clone(),
                AppRoute::parse("/deferred.wasm").unwrap(),
            )
            .unwrap();
        let gate_d = Arc::new(BarrierTransport::new(raw_check.clone()));
        let url_d = NetUrl::parse_https("https://localhost/deferred.bao").unwrap();
        let (idx_d, root_d) = publish_bao(&url_d, &payload, &mut Vec::new()).unwrap();
        let res_d = host
            .register_verified_resource_with_transport(
                s2.id(),
                &origin,
                nav2.generation,
                url_d,
                Blake3Hash(*root_d.as_bytes()),
                payload.len() as u64,
                &idx_d,
                Arc::clone(&gate_d) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let gate_p = Arc::new(BarrierTransport::new(raw_check));
        let url_p = NetUrl::parse_https("https://localhost/pref.bao").unwrap();
        let (idx_p, root_p) = publish_bao(&url_p, &payload, &mut Vec::new()).unwrap();
        let res_p = host
            .register_verified_resource_with_transport(
                s2.id(),
                &origin,
                nav2.generation,
                url_p,
                Blake3Hash(*root_p.as_bytes()),
                payload.len() as u64,
                &idx_p,
                Arc::clone(&gate_p) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        host.clear_blocks_disk_cache().unwrap();
        let req_d = host
            .start_verified_read(s2.id(), res_d, ByteRange::new(0, 63).unwrap())
            .unwrap();
        gate_d.wait_entered(1);
        let _pf_def = host
            .start_verified_prefetch(
                s2.id(),
                res_p,
                ByteRange::new(65536, 65536 * 2 - 1).unwrap(),
            )
            .unwrap()
            .expect("precarga diferida");
        thread::sleep(Duration::from_millis(60));
        assert_eq!(gate_p.requests.load(Ordering::Acquire), 0);
        gate_p.release();
        gate_d.release();
        assert_eq!(wait_ready(&host, s2.id(), req_d).unwrap(), payload[..64]);
        wait_prefetch_idle(&host);
        assert_eq!(gate_p.requests.load(Ordering::Acquire), 1);
    }

    pub fn run_prefetch_revocation_and_demand_priority() {
        let host = wasos_app::boot().unwrap();
        assert_eq!(
            host.set_blocks_prefetch_limits(wasos_protocol::BlockPrefetchLimits {
                max_blocks_per_request: 0,
                max_bytes_per_session: 65536,
                max_total_bytes: 131072,
                max_inflight_per_session: 1,
                max_inflight_total: 2,
            }),
            Err(BlockError::InvalidLimits)
        );
        let cache_dir = TempCacheDir::new("t08-attack-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("evil.test", None).unwrap();
        let nav1 = host
            .host_navigate(
                s1.id(),
                origin.clone(),
                AppRoute::parse("/app1.wasm").unwrap(),
            )
            .unwrap();
        let nav2 = host
            .host_navigate(
                s2.id(),
                origin.clone(),
                AppRoute::parse("/app2.wasm").unwrap(),
            )
            .unwrap();

        let payload = structured_block(65536 * 3);
        let url = NetUrl::parse_https("https://evil.test/asset.bao").unwrap();
        let mut raw_pack = Vec::new();
        let (raw_idx_bytes, root) = publish_bao(&url, &payload, &mut raw_pack).unwrap();

        // 1. Preempción de precarga por demanda explícita en la misma sesión.
        let gate_preempt = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let res1 = host
            .register_verified_resource_with_transport(
                s1.id(),
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate_preempt) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let _pf1 = host
            .start_verified_prefetch(s1.id(), res1, ByteRange::new(65536, 65536 * 3 - 1).unwrap())
            .unwrap()
            .unwrap();
        gate_preempt.wait_entered(1);
        let demand = host
            .start_verified_read(s1.id(), res1, ByteRange::new(0, 127).unwrap())
            .unwrap();
        let st_pre = host.blocks_prefetch_stats().unwrap();
        assert!(st_pre.preempted_jobs >= 1);
        assert_eq!(st_pre.inflight_jobs, 0);
        assert_eq!(st_pre.reserved_bytes, 0);
        gate_preempt.release();
        assert_eq!(wait_ready(&host, s1.id(), demand).unwrap(), payload[..128]);

        // 2. Revocación global con precarga en vuelo descarta respuesta tardía.
        host.clear_blocks_disk_cache().unwrap();
        let gate_rev = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let res_rev = host
            .register_verified_resource_with_transport(
                s1.id(),
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate_rev) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let _pf_rev = host
            .start_verified_prefetch(s1.id(), res_rev, ByteRange::new(0, 65535).unwrap())
            .unwrap()
            .unwrap();
        gate_rev.wait_entered(1);
        host.revoke_blocks_prefetch_budget().unwrap();
        assert!(!host.blocks_prefetch_stats().unwrap().enabled);
        assert_eq!(host.blocks_prefetch_stats().unwrap().inflight_jobs, 0);
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
        assert_eq!(
            host.start_verified_prefetch(s1.id(), res_rev, ByteRange::new(0, 63).unwrap()),
            Err(BlockError::Unavailable)
        );
        gate_rev.release();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        // Re-habilitar y probar aislamiento entre sesiones + WrongOwner.
        host.set_blocks_prefetch_limits(
            wasos_protocol::BlockPrefetchLimits::new(2, 65536, 131072, 1, 2).unwrap(),
        )
        .unwrap();
        let gate_own = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let res_own = host
            .register_verified_resource_with_transport(
                s1.id(),
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate_own) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let pf_own = host
            .start_verified_prefetch(s1.id(), res_own, ByteRange::new(0, 65535).unwrap())
            .unwrap()
            .unwrap();
        gate_own.wait_entered(1);
        assert_eq!(
            host.cancel_verified_prefetch(s2.id(), pf_own),
            Err(BlockError::WrongOwner)
        );
        assert_eq!(host.cancel_verified_prefetch(s1.id(), pf_own), Ok(true));
        gate_own.release();

        // 3. Bomba LZ4 en precarga rechazada sin ensuciar caché en memoria ni en disco.
        let mut comp_pack = Vec::new();
        let (comp_idx_bytes, comp_root) =
            publish_bao_compressed(&url, &payload[..65536], &mut comp_pack).unwrap();
        let raw_len = StaticIndex::open(&comp_idx_bytes, &url, comp_root, 65536)
            .unwrap()
            .raw_proof_len(0)
            .unwrap();
        let bomb = make_lz4_rle_bomb_frame(raw_len);
        let mut bomb_idx = comp_idx_bytes;
        bomb_idx[88..92].copy_from_slice(&(bomb.len() as u32).to_le_bytes());
        let tr_bomb = Arc::new(PerBlockRangeTransport {
            pack_size: bomb.len() as u64,
            blocks: vec![(ByteRange::new(0, bomb.len() as u64 - 1).unwrap(), bomb)],
        });
        let res_bomb = host
            .register_verified_resource_with_transport(
                s1.id(),
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*comp_root.as_bytes()),
                65536,
                &bomb_idx,
                tr_bomb,
            )
            .unwrap();
        host.clear_blocks_disk_cache().unwrap();
        let rej_before = host.blocks_prefetch_stats().unwrap().rejected_blocks;
        host.start_verified_prefetch(s1.id(), res_bomb, ByteRange::new(0, 65535).unwrap())
            .unwrap();
        wait_prefetch_idle(&host);
        assert!(host.blocks_prefetch_stats().unwrap().rejected_blocks > rej_before);
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);

        // 4. revoke_session_prefetch, cambio de generación, revoke_verified_resource y retirada en caliente.
        let tr_s2 = Arc::new(PerBlockRangeTransport {
            pack_size: raw_pack.len() as u64,
            blocks: {
                let idx =
                    StaticIndex::open(&raw_idx_bytes, &url, root, payload.len() as u64).unwrap();
                let r0 = idx.proof_range(0).unwrap();
                vec![(r0, raw_pack[r0.start as usize..=r0.end as usize].to_vec())]
            },
        });
        let res2 = host
            .register_verified_resource_with_transport(
                s2.id(),
                &origin,
                nav2.generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                payload.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&tr_s2) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        host.start_verified_prefetch(s2.id(), res2, ByteRange::new(0, 65535).unwrap())
            .unwrap();
        wait_prefetch_idle(&host);
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 1);
        host.revoke_session_prefetch(s1.id()).unwrap();
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 1); // s2 intacto
        host.nav_reload(s2.id()).unwrap();
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);

        // Retirada en caliente de https, nav y blocks.
        let pki = TestPki::generate("localhost");
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let tls = TestTlsServer::start_ranges(&pki, raw_pack.clone());
        let tls_port = tls.addr().port();
        let tls_origin = VerifiedOrigin::https("localhost", Some(tls_port)).unwrap();
        let tls_url = NetUrl::parse_https(&format!("https://localhost:{tls_port}/rm.bao")).unwrap();
        let (tls_idx, tls_root) = publish_bao(&tls_url, &payload, &mut Vec::new()).unwrap();
        let nav_tls = host
            .host_navigate(
                s1.id(),
                tls_origin.clone(),
                AppRoute::parse("/rm.wasm").unwrap(),
            )
            .unwrap();
        let res_tls = host
            .register_verified_resource(
                s1.id(),
                &tls_origin,
                nav_tls.generation,
                tls_url,
                tls.addr(),
                Blake3Hash(*tls_root.as_bytes()),
                payload.len() as u64,
                &tls_idx,
            )
            .unwrap();
        host.start_verified_prefetch(s1.id(), res_tls, ByteRange::new(0, 65535).unwrap())
            .unwrap();
        wait_prefetch_idle(&host);
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 1);
        assert!(host.remove_https());
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);

        assert!(host.remove_nav());
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
        assert!(host.remove_blocks());
        assert_eq!(host.blocks_prefetch_limits(), Err(BlockError::Unavailable));
        assert_eq!(host.blocks_prefetch_stats(), Err(BlockError::Unavailable));
        assert_eq!(
            host.revoke_blocks_prefetch_budget(),
            Err(BlockError::Unavailable)
        );
    }
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn contiguous_prefetch_verified_reuse() {
    streaming_suite::run_contiguous_prefetch_verified_reuse();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn prefetch_revocation_and_demand_priority() {
    streaming_suite::run_prefetch_revocation_and_demand_priority();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn compressed_block_verified_stream() {
    streaming_suite::run_compressed_block_verified_stream();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn compressed_block_expansion_attack() {
    streaming_suite::run_compressed_block_expansion_attack();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn host_async_verified_read() {
    streaming_suite::run_host_async_verified_read();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn host_async_read_isolation() {
    streaming_suite::run_host_async_read_isolation();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn disk_block_cache_verified_reuse() {
    streaming_suite::run_disk_block_cache_verified_reuse();
}

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[test]
fn disk_block_cache_tamper_and_isolation() {
    streaming_suite::run_disk_block_cache_tamper_and_isolation();
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod wasm_streaming_suite {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_blocks::{BLOCK_FRAME_HEADER_LEN, StaticIndex, publish_bao, publish_bao_compressed};
    use wasos_https::test_support::{TestPki, TestTlsServer};
    use wasos_protocol::{
        AppRoute, AsyncBlockLimits, Blake3Hash, BlockError, ByteRange, ColorRgba, NetUrl,
        RangeResponse, RangeTransport, Rect, VerifiedOrigin,
    };

    fn sample_payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| {
                let x = i as u32;
                ((x.wrapping_mul(37) ^ (x >> 5) ^ (x >> 11)) & 0xFF) as u8
            })
            .collect()
    }

    struct BarrierTransport {
        pack: Vec<u8>,
        entered: Mutex<usize>,
        released: Mutex<bool>,
        cv: Condvar,
        requests: AtomicUsize,
        corrupt_last_byte: AtomicBool,
    }

    impl BarrierTransport {
        fn new(pack: Vec<u8>) -> Self {
            Self {
                pack,
                entered: Mutex::new(0),
                released: Mutex::new(false),
                cv: Condvar::new(),
                requests: AtomicUsize::new(0),
                corrupt_last_byte: AtomicBool::new(false),
            }
        }

        fn wait_entered(&self, target: usize) {
            let mut guard = self.entered.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while *guard < target {
                let rem = deadline.saturating_duration_since(Instant::now());
                assert!(!rem.is_zero(), "transporte no entró a la barrera a tiempo");
                let (g, _) = self.cv.wait_timeout(guard, rem).unwrap();
                guard = g;
            }
        }

        fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    impl RangeTransport for BarrierTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            self.requests.fetch_add(1, Ordering::AcqRel);
            {
                let mut e = self.entered.lock().unwrap();
                *e += 1;
                self.cv.notify_all();
            }
            {
                let mut rel = self.released.lock().unwrap();
                while !*rel {
                    rel = self.cv.wait(rel).unwrap();
                }
            }
            let total = self.pack.len() as u64;
            let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
            if self.corrupt_last_byte.load(Ordering::Acquire)
                && let Some(last) = body.last_mut()
            {
                *last ^= 0xFF;
            }
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {}-{}/{total}", range.start, range.end),
                body,
            })
        }
    }

    pub fn run_wasm_progressive_resource_read() {
        let original = sample_payload(200_123);
        let wasm = include_bytes!("fixtures/progressive_v0.wasm");
        let pki = TestPki::generate("localhost");

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

        // 1. Pestaña sin recurso externo: renderiza fallback gris sin fallar.
        let origin_none = VerifiedOrigin::https("offline.example", None).unwrap();
        let tab_none = host.open_tab(origin_none.clone()).unwrap();
        let s_none = host.tab_session(tab_none).unwrap();
        host.host_navigate(s_none, origin_none, AppRoute::parse("/").unwrap())
            .unwrap();
        let surf_none = host
            .create_tab_surface(tab_none, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_none = host.spawn_abi_app(s_none, wasm, 4, 4).unwrap();
        host.step_interactive_session(s_none, inst_none, surf_none, 16, 16)
            .unwrap();
        assert_eq!(
            host.surface_pixel(s_none, surf_none, 0, 0),
            Ok(Some(ColorRgba::new(80, 80, 80, 255)))
        );
        assert_eq!(
            host.surface_pixel(s_none, surf_none, 1, 0),
            Ok(Some(ColorRgba::new(1, 0, 0, 255)))
        );

        // 2. Pestaña con BarrierTransport retenido: 3 frames no bloquean (< 50 ms) y avanzan.
        let url_mem = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
        let mut pack_mem = Vec::new();
        let (index_mem, root_mem) = publish_bao(&url_mem, &original, &mut pack_mem).unwrap();
        let root_mem = Blake3Hash(*root_mem.as_bytes());
        let origin_mem = VerifiedOrigin::https("assets.example", None).unwrap();
        let tab_mem = host.open_tab(origin_mem.clone()).unwrap();
        let s_mem = host.tab_session(tab_mem).unwrap();
        let e_mem = host
            .host_navigate(s_mem, origin_mem.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let surf_mem = host
            .create_tab_surface(tab_mem, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let barrier = Arc::new(BarrierTransport::new(pack_mem));
        let _res_mem = host
            .register_verified_resource_with_transport(
                s_mem,
                &origin_mem,
                e_mem.generation,
                url_mem,
                root_mem,
                original.len() as u64,
                &index_mem,
                barrier.clone(),
            )
            .unwrap();
        let inst_mem = host.spawn_abi_app(s_mem, wasm, 4, 4).unwrap();

        for frame in 1u8..=3u8 {
            let t0 = Instant::now();
            host.step_interactive_session(s_mem, inst_mem, surf_mem, 16, u64::from(frame) * 16)
                .unwrap();
            assert!(
                t0.elapsed() < Duration::from_millis(50),
                "frame {frame} bloqueó: {:?}",
                t0.elapsed()
            );
            assert_eq!(
                host.surface_pixel(s_mem, surf_mem, 0, 0),
                Ok(Some(ColorRgba::new(0, 0, 200, 255)))
            );
            assert_eq!(
                host.surface_pixel(s_mem, surf_mem, 1, 0),
                Ok(Some(ColorRgba::new(frame, 0, 0, 255)))
            );
        }
        barrier.wait_entered(2);
        assert_eq!(host.blocks_session_inflight(s_mem), Ok(2));

        barrier.release();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ready = false;
        while Instant::now() < deadline {
            host.step_interactive_session(s_mem, inst_mem, surf_mem, 16, 100)
                .unwrap();
            if host.surface_pixel(s_mem, surf_mem, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255)))
            {
                ready = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(ready, "la lectura progresiva no completó a tiempo");
        assert_eq!(
            host.surface_pixel(s_mem, surf_mem, 2, 0),
            Ok(Some(ColorRgba::new(
                original[0],
                original[1],
                original[2],
                original[3]
            )))
        );
        assert_eq!(
            host.surface_pixel(s_mem, surf_mem, 3, 0),
            Ok(Some(ColorRgba::new(
                original[65532],
                original[65533],
                original[65534],
                original[65535]
            )))
        );
        assert_eq!(host.blocks_session_inflight(s_mem), Ok(0));

        // 3. Pestaña sobre TLS real (sin descargar el bloque 2 intermedio).
        let mut pack_dummy = Vec::new();
        let dummy_url = NetUrl::parse_https("https://localhost:443/data.bao").unwrap();
        let _ = publish_bao(&dummy_url, &original, &mut pack_dummy).unwrap();
        let tls_server = TestTlsServer::start_ranges(&pki, pack_dummy);
        let tls_port = tls_server.addr().port();
        let tls_url =
            NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
        let mut pack_tls = Vec::new();
        let (index_tls, root_tls) = publish_bao(&tls_url, &original, &mut pack_tls).unwrap();
        let root_tls = Blake3Hash(*root_tls.as_bytes());
        let origin_tls = VerifiedOrigin::https("localhost", Some(tls_port)).unwrap();
        let tab_tls = host.open_tab(origin_tls.clone()).unwrap();
        let s_tls = host.tab_session(tab_tls).unwrap();
        let e_tls = host
            .host_navigate(s_tls, origin_tls.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let surf_tls = host
            .create_tab_surface(tab_tls, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let _res_tls = host
            .register_verified_resource(
                s_tls,
                &origin_tls,
                e_tls.generation,
                tls_url,
                tls_server.addr(),
                root_tls,
                original.len() as u64,
                &index_tls,
            )
            .unwrap();
        let inst_tls = host.spawn_abi_app(s_tls, wasm, 4, 4).unwrap();
        let deadline_tls = Instant::now() + Duration::from_secs(5);
        let mut ready_tls = false;
        while Instant::now() < deadline_tls {
            host.step_interactive_session(s_tls, inst_tls, surf_tls, 16, 200)
                .unwrap();
            if host.surface_pixel(s_tls, surf_tls, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255)))
            {
                ready_tls = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(ready_tls, "la lectura progresiva TLS no completó a tiempo");
        assert_eq!(
            host.surface_pixel(s_tls, surf_tls, 2, 0),
            Ok(Some(ColorRgba::new(
                original[0],
                original[1],
                original[2],
                original[3]
            )))
        );
        assert_eq!(
            host.surface_pixel(s_tls, surf_tls, 3, 0),
            Ok(Some(ColorRgba::new(
                original[65532],
                original[65533],
                original[65534],
                original[65535]
            )))
        );
        // req_a pide bloque 0; req_b cruza frontera 64 KiB (bloques 0 y 1). Bloque 2 nunca se pide.
        assert_eq!(tls_server.served_ranges().len(), 3);

        // Cierre de pestañas libera todas las cuotas e instancias.
        assert_eq!(host.close_tab(tab_none), Ok(true));
        assert_eq!(host.close_tab(tab_mem), Ok(true));
        assert_eq!(host.close_tab(tab_tls), Ok(true));
        assert_eq!(
            host.blocks_stats(),
            Ok(wasos_app::BlocksStats { total_bytes: 0 })
        );
        assert_eq!(
            host.blocks_async_stats(),
            Ok(wasos_app::AsyncBlocksStats {
                active_resources: 0,
                inflight_reads: 0,
                reserved_bytes: 0,
            })
        );
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 0
            })
        );
    }

    pub fn run_wasm_resource_sandbox_attack() {
        let original = sample_payload(140_000);
        let url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root_raw) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root_raw.as_bytes());
        let atk_wasm = include_bytes!("fixtures/abi_resource_attack.wasm");
        let prog_wasm = include_bytes!("fixtures/progressive_v0.wasm");

        let host = wasos_app::boot().unwrap();
        host.set_blocks_async_limits(AsyncBlockLimits::new(4, 2, 4).unwrap())
            .unwrap();

        let o1 = VerifiedOrigin::https("assets.example", None).unwrap();
        let o2 = VerifiedOrigin::https("attacker.example", None).unwrap();
        let t1 = host.open_tab(o1.clone()).unwrap();
        let surf1 = host
            .create_tab_surface(t1, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let t2 = host.open_tab(o2.clone()).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let s2 = host.tab_session(t2).unwrap();
        let e1 = host
            .host_navigate(s1, o1.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let e2 = host
            .host_navigate(s2, o2.clone(), AppRoute::parse("/").unwrap())
            .unwrap();

        let b1 = Arc::new(BarrierTransport::new(pack.clone()));
        let _r1 = host
            .register_verified_resource_with_transport(
                s1,
                &o1,
                e1.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b1.clone(),
            )
            .unwrap();
        let inst_prog = host.spawn_abi_app(s1, prog_wasm, 4, 4).unwrap();
        let inst_atk = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();

        // Arranca lectura sana en s1.
        host.step_interactive_session(s1, inst_prog, surf1, 16, 16)
            .unwrap();
        b1.wait_entered(2);

        // Modo 1: s2 intenta leer/sondear/cancelar IDs de s1 -> -5 (WrongOwner).
        let rep1 = host.step_abi_app(s2, inst_atk, 1, 20, Vec::new()).unwrap();
        assert_eq!(rep1.logs, vec!["ok1"]);

        // Modo 2: sobre recurso corrupto propio de s2 -> OOB, rangos inválidos y out_cap pequeño.
        let b2 = Arc::new(BarrierTransport::new(pack.clone()));
        b2.corrupt_last_byte.store(true, Ordering::Release);
        let _r2 = host
            .register_verified_resource_with_transport(
                s2,
                &o2,
                e2.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b2.clone(),
            )
            .unwrap();
        let rep2 = host.step_abi_app(s2, inst_atk, 2, 30, Vec::new()).unwrap();
        assert_eq!(rep2.logs, vec!["ok2"]);
        b2.release();

        // Modo 3: tras soltar transporte corrupto -> -3 sin tocar buffer centinela ni cobrar bytes.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_corrupt = false;
        while Instant::now() < deadline {
            let rep3 = host.step_abi_app(s2, inst_atk, 3, 40, Vec::new()).unwrap();
            if rep3.logs == vec!["corrupt_clean"] {
                saw_corrupt = true;
                break;
            }
            assert_eq!(rep3.logs, vec!["pending"]);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_corrupt, "no se reportó fallo corrupt_clean");
        assert_eq!(host.blocks_session_bytes(s2), Ok(0));

        // Modo 2 + nav_reload -> modo 3 reporta stale_clean.
        let b2_stale = Arc::new(BarrierTransport::new(pack.clone()));
        let _r2_stale = host
            .register_verified_resource_with_transport(
                s2,
                &o2,
                e2.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b2_stale.clone(),
            )
            .unwrap();
        // Registrar un segundo recurso en s2: revocamos el corrupto para que índice 0 sea el sano.
        assert_eq!(host.revoke_verified_resource(s2, _r2), Ok(true));
        let rep2b = host.step_abi_app(s2, inst_atk, 2, 50, Vec::new()).unwrap();
        assert_eq!(rep2b.logs, vec!["ok2"]);
        b2_stale.wait_entered(1);
        let e2_new = host.nav_reload(s2).unwrap();
        assert_eq!(host.blocks_session_inflight(s2), Ok(0));
        let rep3b = host.step_abi_app(s2, inst_atk, 3, 60, Vec::new()).unwrap();
        assert_eq!(rep3b.logs, vec!["stale_clean"]);
        assert_eq!(host.blocks_session_bytes(s2), Ok(0));
        b2_stale.release();

        // Modo 4: inundación de cuota con max_inflight_per_session = 2 -> quota_hit.
        let b2_quota = Arc::new(BarrierTransport::new(pack.clone()));
        let _r2_quota = host
            .register_verified_resource_with_transport(
                s2,
                &o2,
                e2_new.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                b2_quota.clone(),
            )
            .unwrap();
        let inst_atk2 = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();
        let rep4 = host.step_abi_app(s2, inst_atk2, 4, 70, Vec::new()).unwrap();
        assert_eq!(rep4.logs, vec!["quota_hit"]);
        assert_eq!(host.blocks_session_inflight(s2), Ok(2));

        // destroy_abi_app cancela automáticamente las lecturas de inst_atk2.
        host.destroy_abi_app(s2, inst_atk2).unwrap();
        assert_eq!(host.blocks_session_inflight(s2), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s2), Ok(0));
        b2_quota.release();

        // Modo 5: cancelación propia desde Wasm.
        let inst_atk3 = host.spawn_abi_app(s2, atk_wasm, 4, 4).unwrap();
        let rep5 = host.step_abi_app(s2, inst_atk3, 5, 80, Vec::new()).unwrap();
        assert_eq!(rep5.logs, vec!["cancel_ok"]);
        assert_eq!(host.blocks_session_inflight(s2), Ok(0));

        // s1 sigue sana y completa al soltar su barrera.
        b1.release();
        let deadline_s1 = Instant::now() + Duration::from_secs(5);
        let mut s1_ok = false;
        while Instant::now() < deadline_s1 {
            host.step_interactive_session(s1, inst_prog, surf1, 16, 90)
                .unwrap();
            if host.surface_pixel(s1, surf1, 0, 0) == Ok(Some(ColorRgba::new(0, 200, 0, 255))) {
                s1_ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(s1_ok, "la sesión sana s1 debió completar sin daño");

        // Retirada en caliente de blocks con instancia viva: siguiente paso no falla ni hace trap.
        assert!(host.remove_blocks());
        assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
        let inst_prog2 = host.spawn_abi_app(s1, prog_wasm, 4, 4).unwrap();
        let rep_fb = host
            .step_interactive_session(s1, inst_prog2, surf1, 16, 100)
            .unwrap();
        assert!(rep_fb.presented.is_some());
        assert_eq!(
            host.surface_pixel(s1, surf1, 0, 0),
            Ok(Some(ColorRgba::new(80, 80, 80, 255)))
        );
    }

    struct TempCacheDir(std::path::PathBuf);

    impl TempCacheDir {
        fn new(label: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("wasos-{label}-{}-{stamp}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempCacheDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct PerBlockRangeTransport {
        pack_size: u64,
        blocks: Vec<(ByteRange, Vec<u8>)>,
    }

    impl RangeTransport for PerBlockRangeTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            for (r, body) in &self.blocks {
                if *r == range {
                    return Ok(RangeResponse {
                        status: 206,
                        content_range: format!("bytes {}-{}/{}", r.start, r.end, self.pack_size),
                        body: body.clone(),
                    });
                }
            }
            Err(BlockError::InvalidRange)
        }
    }

    fn make_lz4_rle_bomb_frame(expected_raw_len: usize) -> Vec<u8> {
        let mut match_extra = (expected_raw_len - 1) - 4;
        let mut payload = vec![0x1F, 0x00, 0x01, 0x00];
        while match_extra >= 255 {
            payload.push(255);
            match_extra -= 255;
        }
        payload.push(match_extra as u8);
        let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
        frame.push(1); // Lz4
        frame.extend_from_slice(&(expected_raw_len as u32).to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&payload);
        frame
    }

    fn build_banded_dataset() -> Vec<u8> {
        const BAND_BYTES: usize = 160 * 20 * 4;
        let mut data = vec![0u8; 65536 * 4];
        let colors = [
            [230u8, 100, 80, 255], // banda 0: coral
            [240u8, 195, 50, 255], // banda 1: oro
            [140u8, 95, 225, 255], // banda 2: violeta
            [60u8, 200, 145, 255], // banda 3: esmeralda
        ];
        for (band, col) in colors.iter().enumerate() {
            let base = band * 65536;
            for i in 0..(BAND_BYTES / 4) {
                let off = base + i * 4;
                data[off..off + 4].copy_from_slice(col);
            }
            // Patrón estructurado en el resto del bloque para compresión efectiva WASBAO02.
            for off in (base + BAND_BYTES)..(base + 65536) {
                data[off] = b"wasos-t09-desktop-band-payload\n"[(off - base) % 31];
            }
        }
        data
    }

    fn wait_prefetch_idle(host: &wasos_app::Host) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while host.blocks_prefetch_stats().unwrap().inflight_jobs > 0 {
            assert!(
                Instant::now() < deadline,
                "precarga en escritorio agotó plazo"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn run_desktop_progressive_and_standalone_boot() {
        use wasos_protocol::{InputEvent, KeyAction, PointerAction, sha256};

        let desktop_wasm = include_bytes!("../../../www/progressive.wasm");
        assert!(desktop_wasm.len() < 8192, "wasm={} B", desktop_wasm.len());

        // 1. Arranque autocontenido sin recursos externos y sin blocks.
        let host = wasos_app::boot().unwrap();
        assert!(host.has_blocks_backend());
        let local_origin = VerifiedOrigin::local("standalone").unwrap();
        let tab0 = host.open_tab(local_origin).unwrap();
        let s0 = host.tab_session(tab0).unwrap();
        let surf0 = host
            .create_tab_surface(tab0, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab0).unwrap();
        let inst0 = host.spawn_abi_app(s0, desktop_wasm, 160, 100).unwrap();
        let rep1 = host
            .step_interactive_session(s0, inst0, surf0, 16, 16)
            .unwrap();
        assert!(rep1.presented.is_some());
        assert_eq!(
            host.surface_pixel(s0, surf0, 4, 4),
            Ok(Some(ColorRgba::new(40, 170, 180, 255)))
        );
        let c1 = host.surface_pixel(s0, surf0, 10, 4).unwrap().unwrap().r;
        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        let _ = host
            .step_interactive_session(s0, inst0, surf0, 16, 32)
            .unwrap();
        let c2 = host.surface_pixel(s0, surf0, 10, 4).unwrap().unwrap().r;
        assert!(c2 > c1);
        // Cursor movido de (16, 10) a (20, 10).
        assert_eq!(
            host.surface_pixel(s0, surf0, 20, 10),
            Ok(Some(ColorRgba::new(255, 255, 255, 255)))
        );

        // Retirada en caliente de blocks no interrumpe la app autocontenida.
        assert!(host.remove_blocks());
        assert!(!host.has_blocks_backend());
        let rep3 = host
            .step_interactive_session(s0, inst0, surf0, 16, 48)
            .unwrap();
        assert!(rep3.presented.is_some());
        assert_eq!(
            host.surface_pixel(s0, surf0, 4, 4),
            Ok(Some(ColorRgba::new(40, 170, 180, 255)))
        );
        host.install_blocks().unwrap();
        assert!(host.has_blocks_backend());

        // 2. Carga progresiva real sobre TLS + WASBAO02 + DiskBlockCache + precarga contigua.
        let pki = TestPki::generate("localhost");
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let cache_dir = TempCacheDir::new("t09-desktop-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();

        let dataset = build_banded_dataset();
        let dummy_url = NetUrl::parse_https("https://localhost:443/bands.bao").unwrap();
        let mut comp_pack = Vec::new();
        let (_, root_dummy) = publish_bao_compressed(&dummy_url, &dataset, &mut comp_pack).unwrap();
        let tls = TestTlsServer::start_ranges(&pki, comp_pack);
        let port = tls.addr().port();
        let origin = VerifiedOrigin::https("localhost", Some(port)).unwrap();
        let url = NetUrl::parse_https(&format!("https://localhost:{port}/bands.bao")).unwrap();
        let (idx_bytes, root) = publish_bao_compressed(&url, &dataset, &mut Vec::new()).unwrap();
        assert_eq!(root_dummy, root);

        let tab1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab1).unwrap();
        let nav1 = host
            .host_navigate(
                s1,
                origin.clone(),
                AppRoute::parse("/progressive.wasm").unwrap(),
            )
            .unwrap();
        let res = host
            .register_verified_resource(
                s1,
                &origin,
                nav1.generation,
                url.clone(),
                tls.addr(),
                Blake3Hash(*root.as_bytes()),
                dataset.len() as u64,
                &idx_bytes,
            )
            .unwrap();
        let inst1 = host.spawn_abi_app(s1, desktop_wasm, 160, 100).unwrap();

        let mut loaded_0_3 = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut t = 64u64;
        let mut first_status = None;
        while Instant::now() < deadline {
            let rep = host
                .step_interactive_session(s1, inst1, surf1, 16, t)
                .unwrap();
            assert!(rep.presented.is_some());
            t += 16;
            let px = host.surface_pixel(s1, surf1, 4, 4).unwrap().unwrap();
            if first_status.is_none() {
                first_status = Some(px);
            }
            if px == ColorRgba::new(40, 210, 90, 255) {
                loaded_0_3 = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            matches!(
                first_status,
                Some(ColorRgba {
                    r: 40,
                    g: 110,
                    b: 230,
                    a: 255
                }) | Some(ColorRgba {
                    r: 40,
                    g: 210,
                    b: 90,
                    a: 255
                })
            ),
            "primer frame inesperado: {first_status:?}"
        );
        assert!(loaded_0_3, "bandas 0 y 3 debieron completarse por TLS");
        assert_eq!(
            host.surface_pixel(s1, surf1, 10, 25),
            Ok(Some(ColorRgba::new(230, 100, 80, 255)))
        );
        assert_eq!(
            host.surface_pixel(s1, surf1, 10, 85),
            Ok(Some(ColorRgba::new(60, 200, 145, 255)))
        );
        assert_eq!(
            tls.served_ranges().len(),
            2,
            "solo debieron descargarse bloques 0 y 3"
        );

        // Precargar contiguamente bloques 1..=2 y luego pedirlos por clic sin peticiones TLS extra.
        host.start_verified_prefetch(s1, res, ByteRange::new(65536, 65536 * 3 - 1).unwrap())
            .unwrap()
            .expect("precarga contigua de bandas 1 y 2");
        wait_prefetch_idle(&host);
        assert_eq!(tls.served_ranges().len(), 4);
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 2);

        host.dispatch_input(InputEvent::pointer(40, 50, PointerAction::Down))
            .unwrap();
        host.dispatch_input(InputEvent::pointer(40, 70, PointerAction::Down))
            .unwrap();
        let mut loaded_1_2 = false;
        let deadline2 = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline2 {
            let _ = host
                .step_interactive_session(s1, inst1, surf1, 16, t)
                .unwrap();
            t += 16;
            if host.surface_pixel(s1, surf1, 10, 45) == Ok(Some(ColorRgba::new(240, 195, 50, 255)))
                && host.surface_pixel(s1, surf1, 10, 65)
                    == Ok(Some(ColorRgba::new(140, 95, 225, 255)))
            {
                loaded_1_2 = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(loaded_1_2, "bandas 1 y 2 debieron cargarse desde precarga");
        assert_eq!(
            tls.served_ranges().len(),
            4,
            "cero peticiones TLS extra tras clic sobre bandas precargadas"
        );
        assert!(host.blocks_prefetch_stats().unwrap().cache_hits >= 2);
        assert!(host.blocks_stats().unwrap().total_bytes >= 12_800 * 4);

        // Ruta SHA-256 de M12 sigue intacta en el mismo Host.
        let m12_data = b"wasos-m12-sha256-intact-check".to_vec();
        struct MemRange(Vec<u8>);
        impl RangeTransport for MemRange {
            fn fetch_range(
                &self,
                _url: &NetUrl,
                range: ByteRange,
            ) -> Result<RangeResponse, BlockError> {
                Ok(RangeResponse {
                    status: 206,
                    content_range: format!("bytes {}-{}/{}", range.start, range.end, self.0.len()),
                    body: self.0[range.start as usize..=range.end as usize].to_vec(),
                })
            }
        }
        let m12_range = ByteRange::new(0, m12_data.len() as u64 - 1).unwrap();
        let m12_got = host
            .read_block(
                s1,
                &url,
                m12_range,
                sha256(&m12_data),
                &MemRange(m12_data.clone()),
            )
            .unwrap();
        assert_eq!(m12_got, m12_data);

        #[cfg(feature = "display")]
        {
            use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayConfig};
            let cfg = DisplayConfig::new(800, 540, 56, 1).unwrap();
            let tabs = [ChromeTabBarItem {
                label: "[1] Progresivo".to_owned(),
                active: true,
            }];
            let bar = ChromeBarState {
                address_text: "www/progressive.wasm".to_owned(),
                address_editing: false,
                address_cursor: 0,
                host_dialog: false,
                egress_mode: wasos_protocol::EgressMode::Standard,
                background_pinned: false,
                badge: "TLS·BAO".to_owned(),
                alert: None,
                confirm_prompt: None,
            };
            let chrome =
                wasos_display::render_chrome_rgba(cfg.width, cfg.chrome_height, &tabs, &bar);
            assert_eq!(chrome.len(), (cfg.width * cfg.chrome_height * 4) as usize);
            assert!(wasos_display::content_viewport(cfg, 800, 596).is_some());
        }
    }

    pub fn run_desktop_shutdown_under_load_and_tamper() {
        let desktop_wasm = include_bytes!("../../../www/progressive.wasm");
        let host = wasos_app::boot().unwrap();
        let cache_dir = TempCacheDir::new("t09-attack-cache");
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();

        let dataset = build_banded_dataset();
        let origin = VerifiedOrigin::https("evil.test", None).unwrap();
        let url = NetUrl::parse_https("https://evil.test/asset.bao").unwrap();
        let mut comp_pack = Vec::new();
        let (comp_idx_bytes, comp_root) =
            publish_bao_compressed(&url, &dataset, &mut comp_pack).unwrap();
        let comp_idx =
            StaticIndex::open(&comp_idx_bytes, &url, comp_root, dataset.len() as u64).unwrap();

        // 1. Bomba LZ4 en escritorio: estado rojo sin crash, cero bytes cobrados ni cacheados.
        let bomb0 = make_lz4_rle_bomb_frame(comp_idx.raw_proof_len(0).unwrap());
        let mut evil_idx = comp_idx_bytes.clone();
        let mut blocks = Vec::new();
        let mut off = 0u64;
        for b in 0..4u64 {
            let wire = if b == 0 {
                bomb0.clone()
            } else {
                let r = comp_idx.proof_range(b * 65536).unwrap();
                comp_pack[r.start as usize..=r.end as usize].to_vec()
            };
            let idx_off = 88 + (b as usize) * 4;
            evil_idx[idx_off..idx_off + 4].copy_from_slice(&(wire.len() as u32).to_le_bytes());
            let r = ByteRange::new(off, off + wire.len() as u64 - 1).unwrap();
            off = r.end + 1;
            blocks.push((r, wire));
        }
        let tr_bomb = Arc::new(PerBlockRangeTransport {
            pack_size: off,
            blocks,
        });
        let tab_bomb = host.open_tab(origin.clone()).unwrap();
        let s_bomb = host.tab_session(tab_bomb).unwrap();
        let surf_bomb = host
            .create_tab_surface(tab_bomb, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab_bomb).unwrap();
        let nav_bomb = host
            .host_navigate(
                s_bomb,
                origin.clone(),
                AppRoute::parse("/bomb.wasm").unwrap(),
            )
            .unwrap();
        host.register_verified_resource_with_transport(
            s_bomb,
            &origin,
            nav_bomb.generation,
            url.clone(),
            Blake3Hash(*comp_root.as_bytes()),
            dataset.len() as u64,
            &evil_idx,
            tr_bomb,
        )
        .unwrap();
        let inst_bomb = host.spawn_abi_app(s_bomb, desktop_wasm, 160, 100).unwrap();
        let mut saw_red = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut t = 16u64;
        while Instant::now() < deadline {
            let _ = host
                .step_interactive_session(s_bomb, inst_bomb, surf_bomb, 16, t)
                .unwrap();
            t += 16;
            if host.surface_pixel(s_bomb, surf_bomb, 4, 4)
                == Ok(Some(ColorRgba::new(210, 50, 50, 255)))
            {
                saw_red = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_red, "la app debió mostrar error rojo ante bomba LZ4");
        // El bloque 0 (bomba LZ4) jamás debe persistirse en DiskBlockCache.
        let bomb_cache_path = host
            .blocks_disk_cache_path(
                &origin,
                Blake3Hash(*comp_root.as_bytes()),
                dataset.len() as u64,
                0,
            )
            .unwrap();
        assert!(
            !bomb_cache_path.exists(),
            "el bloque bomba 0 no debió escribirse en DiskBlockCache"
        );
        assert!(host.close_tab(tab_bomb).unwrap());
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);

        // 2. Cierre bajo carga con dos pestañas, lecturas Wasm y precargas bloqueadas.
        host.clear_blocks_disk_cache().unwrap();
        let mut raw_pack = Vec::new();
        let (raw_idx_bytes, raw_root) = publish_bao(&url, &dataset, &mut raw_pack).unwrap();
        let gate1 = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let gate2 = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let gate_pf1 = Arc::new(BarrierTransport::new(raw_pack.clone()));
        let gate_pf2 = Arc::new(BarrierTransport::new(raw_pack.clone()));

        let tab1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        let nav1 = host
            .host_navigate(s1, origin.clone(), AppRoute::parse("/t1.wasm").unwrap())
            .unwrap();
        let _r1 = host
            .register_verified_resource_with_transport(
                s1,
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*raw_root.as_bytes()),
                dataset.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate1) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let pf_res1 = host
            .register_verified_resource_with_transport(
                s1,
                &origin,
                nav1.generation,
                url.clone(),
                Blake3Hash(*raw_root.as_bytes()),
                dataset.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate_pf1) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();

        let tab2 = host.open_tab(origin.clone()).unwrap();
        let s2 = host.tab_session(tab2).unwrap();
        let surf2 = host
            .create_tab_surface(tab2, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        let nav2 = host
            .host_navigate(s2, origin.clone(), AppRoute::parse("/t2.wasm").unwrap())
            .unwrap();
        let _r2 = host
            .register_verified_resource_with_transport(
                s2,
                &origin,
                nav2.generation,
                url.clone(),
                Blake3Hash(*raw_root.as_bytes()),
                dataset.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate2) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();
        let pf_res2 = host
            .register_verified_resource_with_transport(
                s2,
                &origin,
                nav2.generation,
                url.clone(),
                Blake3Hash(*raw_root.as_bytes()),
                dataset.len() as u64,
                &raw_idx_bytes,
                Arc::clone(&gate_pf2) as Arc<dyn RangeTransport + Send + Sync>,
            )
            .unwrap();

        host.activate_tab(tab1).unwrap();
        let inst1 = host.spawn_abi_app(s1, desktop_wasm, 160, 100).unwrap();
        host.activate_tab(tab2).unwrap();
        let inst2 = host.spawn_abi_app(s2, desktop_wasm, 160, 100).unwrap();
        // Lanza lecturas Wasm (bloques 0 y 3) en ambas pestañas.
        let _ = host
            .step_interactive_session(s1, inst1, surf1, 16, 16)
            .unwrap();
        let _ = host
            .step_interactive_session(s2, inst2, surf2, 16, 16)
            .unwrap();
        gate1.wait_entered(1);
        gate2.wait_entered(1);

        // Admite precargas en ambas sesiones (quedan diferidas o en espera tras demanda activa).
        let _ = host
            .start_verified_prefetch(s1, pf_res1, ByteRange::new(65536, 65536 * 2 - 1).unwrap())
            .unwrap()
            .unwrap();
        let _ = host
            .start_verified_prefetch(s2, pf_res2, ByteRange::new(65536, 65536 * 2 - 1).unwrap())
            .unwrap()
            .unwrap();

        assert!(host.blocks_async_stats().unwrap().inflight_reads >= 2);
        assert!(host.blocks_prefetch_stats().unwrap().inflight_jobs >= 2);
        assert!(host.blocks_async_stats().unwrap().reserved_bytes > 0);
        assert_eq!(host.abi_stats().unwrap().active_instances, 2);

        // Cerrar tab1 libera solo tab1 y mantiene viva tab2.
        assert!(host.close_tab(tab1).unwrap());
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);
        assert!(host.blocks_session_inflight(s1).unwrap() == 0);
        assert!(host.blocks_session_inflight(s2).unwrap() >= 2);

        // Cierre del host bajo carga cancela todo inmediatamente.
        host.shutdown();
        let ast = host.blocks_async_stats().unwrap();
        let pst = host.blocks_prefetch_stats().unwrap();
        assert_eq!(ast.active_resources, 0);
        assert_eq!(ast.inflight_reads, 0);
        assert_eq!(ast.reserved_bytes, 0);
        assert_eq!(pst.inflight_jobs, 0);
        assert_eq!(pst.cached_blocks, 0);
        assert_eq!(pst.reserved_bytes, 0);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);

        // Liberar barreras: respuestas tardías descartadas e idempotencia de shutdown.
        gate1.release();
        gate2.release();
        gate_pf1.release();
        gate_pf2.release();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
        assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
        assert_eq!(host.blocks_disk_cache_stats(), Ok(None));
        host.enable_blocks_disk_cache(
            cache_dir.path(),
            wasos_protocol::BlockDiskCacheLimits::default(),
        )
        .unwrap();
        assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);
        host.shutdown();

        // Retirada en caliente de blocks bajo carga y posterior arranque autocontenido.
        let gate3 = Arc::new(BarrierTransport::new(raw_pack));
        let tab3 = host.open_tab(origin.clone()).unwrap();
        let s3 = host.tab_session(tab3).unwrap();
        let surf3 = host
            .create_tab_surface(tab3, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab3).unwrap();
        let nav3 = host
            .host_navigate(s3, origin.clone(), AppRoute::parse("/t3.wasm").unwrap())
            .unwrap();
        host.register_verified_resource_with_transport(
            s3,
            &origin,
            nav3.generation,
            url,
            Blake3Hash(*raw_root.as_bytes()),
            dataset.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate3) as Arc<dyn RangeTransport + Send + Sync>,
        )
        .unwrap();
        let inst3 = host.spawn_abi_app(s3, desktop_wasm, 160, 100).unwrap();
        let _ = host
            .step_interactive_session(s3, inst3, surf3, 16, 16)
            .unwrap();
        gate3.wait_entered(1);
        assert!(host.remove_blocks());
        assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
        gate3.release();
        thread::sleep(Duration::from_millis(30));

        let inst_sa = host.spawn_abi_app(s3, desktop_wasm, 160, 100).unwrap();
        let rep_sa = host
            .step_interactive_session(s3, inst_sa, surf3, 16, 32)
            .unwrap();
        assert!(rep_sa.presented.is_some());
        assert_eq!(
            host.surface_pixel(s3, surf3, 4, 4),
            Ok(Some(ColorRgba::new(40, 170, 180, 255)))
        );
    }
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn desktop_progressive_and_standalone_boot() {
    wasm_streaming_suite::run_desktop_progressive_and_standalone_boot();
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn desktop_shutdown_under_load_and_tamper() {
    wasm_streaming_suite::run_desktop_shutdown_under_load_and_tamper();
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn wasm_progressive_resource_read() {
    wasm_streaming_suite::run_wasm_progressive_resource_read();
}

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn wasm_resource_sandbox_attack() {
    wasm_streaming_suite::run_wasm_resource_sandbox_attack();
}
