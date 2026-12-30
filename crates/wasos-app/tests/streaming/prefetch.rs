use super::common::{
    BarrierTransport, PerBlockRangeTransport, TempCacheDir, make_lz4_rle_bomb_frame,
    structured_block, wait_prefetch_idle, wait_ready,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use wasos_blocks::{StaticIndex, publish_bao, publish_bao_compressed};
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, Blake3Hash, BlockError, ByteRange, NetUrl, RangeTransport, VerifiedOrigin,
};

#[test]
fn contiguous_prefetch_verified_reuse() {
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
    let url_raw = NetUrl::parse_https(&format!("https://localhost:{raw_port}/pf_v1.bao")).unwrap();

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

#[test]
fn prefetch_revocation_and_demand_priority() {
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
            let idx = StaticIndex::open(&raw_idx_bytes, &url, root, payload.len() as u64).unwrap();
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
