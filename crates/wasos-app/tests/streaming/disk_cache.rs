use super::common::{TempCacheDir, sample_payload, wait_ready};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use wasos_blocks::publish_bao;
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, Blake3Hash, BlockError, ByteRange, NetUrl, RangeResponse, RangeTransport,
    VerifiedOrigin,
};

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
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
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

#[test]
fn disk_block_cache_verified_reuse() {
    let dir = TempCacheDir::new("reuse");
    let original = sample_payload(200_123); // 4 bloques: 0..=3
    let pki = TestPki::generate("localhost");

    let mut pack_dummy = Vec::new();
    let dummy_url = NetUrl::parse_https("https://localhost:443/data.bao").unwrap();
    let _ = publish_bao(&dummy_url, &original, &mut pack_dummy).unwrap();
    let tls_server = TestTlsServer::start_ranges(&pki, pack_dummy);
    let tls_port = tls_server.addr().port();
    let tls_url = NetUrl::parse_https(&format!("https://localhost:{tls_port}/data.bao")).unwrap();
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

#[test]
fn disk_block_cache_tamper_and_isolation() {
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
            host.enable_blocks_disk_cache(&link, wasos_protocol::BlockDiskCacheLimits::default()),
            Err(BlockError::InvalidLimits)
        );
    }

    // Cuotas pequeñas: 2 entradas por origen, 4 entradas globales.
    let limits =
        wasos_protocol::BlockDiskCacheLimits::new(128 * 1024, 2 * 128 * 1024, 4 * 128 * 1024, 2, 4)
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

#[test]
fn disk_block_cache_desktop_progressive_reopen() {
    // Mismo tamaño lógico que el paquete de prueba de 440 bloques. Datos sintéticos.
    let bytes = sample_payload(28_795_076);
    let url = NetUrl::parse_https("https://assets.example/level.bao").unwrap();
    let origin = VerifiedOrigin::https("assets.example", None).unwrap();
    let mut pack = Vec::new();
    let (index, root) = publish_bao(&url, &bytes, &mut pack).unwrap();
    let transport = Arc::new(CountingRangeTransport::new(pack, false));
    let dir = TempCacheDir::new("progressive-reopen");
    for offline in [false, true] {
        let host = wasos_app::boot().unwrap();
        host.enable_desktop_blocks_disk_cache(dir.path()).unwrap();
        let session = host.open_session().unwrap();
        let sid = session.id();
        let generation = host
            .host_navigate(sid, origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap()
            .generation;
        let resource = host
            .register_verified_resource_with_transport(
                sid,
                &origin,
                generation,
                url.clone(),
                Blake3Hash(*root.as_bytes()),
                bytes.len() as u64,
                &index,
                transport.clone(),
            )
            .unwrap();
        transport.offline.store(offline, Ordering::Release);
        transport.calls.store(0, Ordering::Release);
        const MIB: usize = 1024 * 1024;
        for start in (0..bytes.len()).step_by(4 * MIB) {
            let mut pending = Vec::new();
            for offset in (start..(start + 4 * MIB).min(bytes.len())).step_by(MIB) {
                let end = (offset + MIB).min(bytes.len());
                let range = ByteRange::new(offset as u64, end as u64 - 1).unwrap();
                pending.push((
                    host.start_verified_read(sid, resource, range).unwrap(),
                    offset,
                    end,
                ));
            }
            for (id, offset, end) in pending {
                assert_eq!(wait_ready(&host, sid, id).unwrap(), &bytes[offset..end]);
            }
        }
        let stats = host.blocks_disk_cache_stats().unwrap().unwrap();
        assert_eq!(stats.entries, 440);
        assert!(stats.total_bytes <= 30 * 1024 * 1024);
        assert_eq!(
            transport.calls.load(Ordering::Acquire),
            if offline { 0 } else { 28 }
        );
        assert_eq!(host.blocks_session_reserved_bytes(sid), Ok(0));
        assert_eq!(host.blocks_session_bytes(sid), Ok(bytes.len()));
    }
}
