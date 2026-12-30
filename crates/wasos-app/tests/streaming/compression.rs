use super::common::{
    BarrierTransport, PerBlockRangeTransport, TempCacheDir, make_lz4_rle_bomb_frame,
    structured_block, wait_ready,
};
use std::sync::Arc;
use wasos_blocks::{
    BLOCK_FRAME_HEADER_LEN, StaticIndex, encode_block_frame, publish_bao, publish_bao_compressed,
};
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, Blake3Hash, BlockError, ByteRange, NetUrl, RangeTransport, VerifiedOrigin,
};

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

#[test]
fn compressed_block_verified_stream() {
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
    let (raw_idx_bytes, raw_root) = publish_bao(&url_raw, &payload, &mut raw_pack_check).unwrap();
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

#[test]
fn compressed_block_expansion_attack() {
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
    let (comp_idx_bytes, comp_root) = publish_bao_compressed(&url, &data, &mut comp_pack).unwrap();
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
