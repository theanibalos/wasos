use super::common::{BarrierTransport, sample_payload, wait_ready};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::publish_bao;
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, AsyncBlockLimits, Blake3Hash, BlockError, BlockLimits, ByteRange, NavMode, NetUrl,
    ReadPoll, VerifiedOrigin,
};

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

#[test]
fn host_async_verified_read() {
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
    let tls_url = NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
    let mut pack_tls = Vec::new();
    let (index_tls, root_tls) = publish_bao(&tls_url, &original, &mut pack_tls).unwrap();
    let root_tls = Blake3Hash(*root_tls.as_bytes());

    // También un servidor HTTP loopback real para verificar ambos modos.
    let (http_addr, http_reqs, http_stop, http_task) = start_http_range_server(pack_tls.clone());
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
    let http_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(http_addr.port())).unwrap();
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

#[test]
fn host_async_read_isolation() {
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
    let hang_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(hang_addr.port())).unwrap();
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
