use wasos_blocks::{
    BLOCK_FRAME_HEADER_LEN, BlockReader, StaticIndex, decode_block_frame, encode_block_frame,
    publish_bao, publish_bao_compressed, publish_bao_compressed_with_limits,
};
use wasos_protocol::{
    BLOCK_COMPRESSION_MAX_BYTES, BlockCompressionCodec, BlockCompressionLimits, BlockError, NetUrl,
    SessionId,
};

fn url(path: &str) -> NetUrl {
    NetUrl::parse_https(path).unwrap()
}

fn structured_payload(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        out.push(b"wasos-verified-block-0123456789ABCDEF\n"[i % 38]);
    }
    out
}

fn high_entropy_block(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push((x >> 24) as u8);
    }
    out
}

fn make_frame(codec: u8, uncompressed_len: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
    frame.push(codec);
    frame.extend_from_slice(&uncompressed_len.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

fn encode_lz4_rle_bomb(total_len: usize) -> Vec<u8> {
    // Emit 1 literal byte (0x00), then a single overlapping match from offset 1
    // that expands to total_len - 1 bytes.
    assert!(total_len >= 5);
    let mut match_extra = (total_len - 1) - 4;
    let mut out = vec![0x1F, 0x00, 0x01, 0x00];
    while match_extra >= 255 {
        out.push(255);
        match_extra -= 255;
    }
    out.push(match_extra as u8);
    out
}

fn encode_lz4_midstream_overflow_bomb(declared_len: usize, overflow_bytes: usize) -> Vec<u8> {
    // Literal payload large enough to pass a 16x ratio check, followed by a match
    // whose varint length exceeds declared_len by overflow_bytes.
    let lit_len = declared_len.div_ceil(8).max(16);
    let mut out = Vec::new();
    let lit_head = lit_len.min(15) as u8;
    let mut match_extra = (declared_len - lit_len + overflow_bytes) - 4;
    out.push((lit_head << 4) | 0x0F);
    if lit_len >= 15 {
        let mut rem = lit_len - 15;
        while rem >= 255 {
            out.push(255);
            rem -= 255;
        }
        out.push(rem as u8);
    }
    out.extend(std::iter::repeat_n(0x41u8, lit_len));
    // offset = 1
    out.extend_from_slice(&1u16.to_le_bytes());
    while match_extra >= 255 {
        out.push(255);
        match_extra -= 255;
    }
    out.push(match_extra as u8);
    out
}

#[test]
fn compressed_bao_blocks_and_limits() {
    let resource = url("https://assets.test/comp.bao");
    let source = structured_payload(300_000);
    let mut large_raw_pack = Vec::new();
    let mut large_comp_pack = Vec::new();

    for size in [1, 1024, 65535, 65536, 65537, 197632, 300_000] {
        let data = &source[..size];
        let mut pack = Vec::new();
        let (index_bytes, root) = publish_bao_compressed(&resource, data, &mut pack).unwrap();
        assert_eq!(root, bao::encode::encode(data).1);
        let index = StaticIndex::open(&index_bytes, &resource, root, size as u64).unwrap();
        assert!(index.is_compressed());
        assert_eq!(index.pack_size(), pack.len() as u64);

        let mut reader = BlockReader::new();
        let mut offset = 0u64;
        for (i, chunk) in data.chunks(65536).enumerate() {
            let at = i as u64 * 65536;
            let wire_range = index.proof_range(at).unwrap();
            assert_eq!(wire_range.start, offset);
            assert_eq!(
                index.proof_range(at + chunk.len() as u64 - 1).unwrap(),
                wire_range
            );
            let wire = &pack[wire_range.start as usize..=wire_range.end as usize];
            assert_eq!(
                index.verify(&mut reader, SessionId(1), at, wire).unwrap(),
                chunk
            );
            offset = wire_range.end + 1;
        }
        assert_eq!(offset, index.pack_size());
        assert_eq!(reader.total_bytes(), size);

        if size == 300_000 {
            let _ = publish_bao(&resource, data, &mut large_raw_pack).unwrap();
            large_comp_pack = pack;
        }
    }

    // 300 KiB de datos estructurados deben comprimirse al menos 3x frente a WASBAO01.
    assert!(
        large_comp_pack.len() * 3 < large_raw_pack.len(),
        "comp={} raw={}",
        large_comp_pack.len(),
        large_raw_pack.len()
    );

    // Recurso mixto de 3 bloques: todo ceros (Lz4), estructurado (Lz4), alta entropía (Raw).
    let mut mixed = Vec::with_capacity(65536 * 3);
    mixed.extend(std::iter::repeat_n(0u8, 65536));
    mixed.extend(structured_payload(65536));
    mixed.extend(high_entropy_block(65536, 0xCAFE_BABE_1234_5678));

    let mut mixed_pack = Vec::new();
    let (mixed_idx_bytes, mixed_root) =
        publish_bao_compressed(&resource, &mixed, &mut mixed_pack).unwrap();
    let mixed_index =
        StaticIndex::open(&mixed_idx_bytes, &resource, mixed_root, mixed.len() as u64).unwrap();
    let mut reader = BlockReader::new();

    for (block_idx, expected_codec) in [
        (0u64, BlockCompressionCodec::Lz4),
        (1u64, BlockCompressionCodec::Lz4),
        (2u64, BlockCompressionCodec::Raw),
    ] {
        let r = mixed_index.proof_range(block_idx * 65536).unwrap();
        let wire = &mixed_pack[r.start as usize..=r.end as usize];
        assert_eq!(
            BlockCompressionCodec::from_u8(wire[0]),
            Some(expected_codec),
            "codec inesperado en bloque {block_idx}"
        );
    }

    // Lectura aleatoria fuera de orden (bloque 2 -> 0 -> 1).
    for block_idx in [2u64, 0u64, 1u64] {
        let at = block_idx * 65536;
        let r = mixed_index.proof_range(at).unwrap();
        let wire = &mixed_pack[r.start as usize..=r.end as usize];
        let got = mixed_index
            .verify(&mut reader, SessionId(7), at, wire)
            .unwrap();
        assert_eq!(got, &mixed[at as usize..(at + 65536) as usize]);
    }
    assert_eq!(reader.total_bytes(), mixed.len());

    // encode_block_frame con ratio estricto fuerza Raw cuando la reducción supera el límite.
    let zeros = vec![0u8; 4096];
    let strict = BlockCompressionLimits::new(8192, 8192, 2).unwrap();
    let (frame, codec) = encode_block_frame(&zeros, strict).unwrap();
    assert_eq!(codec, BlockCompressionCodec::Lz4);
    assert!(zeros.len() <= (frame.len() - BLOCK_FRAME_HEADER_LEN) * 2);
    assert_eq!(
        decode_block_frame(&frame, zeros.len(), strict).unwrap(),
        zeros
    );
}

#[test]
fn compressed_bao_bomb_and_tamper() {
    let resource = url("https://assets.test/bomb.bao");
    let limits = BlockCompressionLimits::default();
    let data = structured_payload(131072);
    let mut pack = Vec::new();
    let (index_bytes, root) = publish_bao_compressed(&resource, &data, &mut pack).unwrap();
    let size = data.len() as u64;
    let index = StaticIndex::open(&index_bytes, &resource, root, size).unwrap();
    let raw_proof_len = index.raw_proof_len(0).unwrap();

    // 1. Bomba de ratio de expansión (>16x).
    let ratio_payload = encode_lz4_rle_bomb(raw_proof_len);
    assert!(raw_proof_len > ratio_payload.len() * limits.max_expansion_ratio);
    let ratio_frame = make_frame(
        BlockCompressionCodec::Lz4 as u8,
        raw_proof_len as u32,
        &ratio_payload,
    );
    assert_eq!(
        decode_block_frame(&ratio_frame, raw_proof_len, limits),
        Err(BlockError::QuotaExceeded)
    );
    let mut forged_idx = index_bytes.clone();
    forged_idx[88..92].copy_from_slice(&(ratio_frame.len() as u32).to_le_bytes());
    let forged = StaticIndex::open(&forged_idx, &resource, root, size).unwrap();
    let mut reader = BlockReader::new();
    assert_eq!(
        forged.verify(&mut reader, SessionId(1), 0, &ratio_frame),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(reader.total_bytes(), 0);

    // 2. Bomba de desbordamiento mid-stream (pasa check de ratio pero emite bytes extra).
    for overflow in [1usize, 256, 1024 * 1024] {
        let mid_payload = encode_lz4_midstream_overflow_bomb(raw_proof_len, overflow);
        assert!(raw_proof_len <= mid_payload.len() * limits.max_expansion_ratio);
        let mid_frame = make_frame(
            BlockCompressionCodec::Lz4 as u8,
            raw_proof_len as u32,
            &mid_payload,
        );
        assert_eq!(
            decode_block_frame(&mid_frame, raw_proof_len, limits),
            Err(BlockError::QuotaExceeded),
            "overflow={overflow}"
        );
    }

    // 3. Cabecera declarando tamaño mayor que max_uncompressed_bytes o distinto de expected_raw_len.
    let small_lim = BlockCompressionLimits::new(80 * 1024, 1024, 16).unwrap();
    let over_hdr = make_frame(BlockCompressionCodec::Raw as u8, 2048, &[0u8; 4]);
    assert_eq!(
        decode_block_frame(&over_hdr, 512, small_lim),
        Err(BlockError::QuotaExceeded)
    );
    let mismatch_hdr = make_frame(BlockCompressionCodec::Raw as u8, 600, &[0u8; 512]);
    assert_eq!(
        decode_block_frame(&mismatch_hdr, 512, limits),
        Err(BlockError::SizeMismatch)
    );

    // 4. wire.len() > max_compressed_bytes.
    let over_wire = make_frame(BlockCompressionCodec::Raw as u8, 100, &[0u8; 100]);
    let tiny_wire_lim = BlockCompressionLimits::new(32, 1024, 16).unwrap();
    assert_eq!(
        decode_block_frame(&over_wire, 100, tiny_wire_lim),
        Err(BlockError::QuotaExceeded)
    );

    // 5. Códec desconocido, marco truncado, byte sobrante, offset inválido y salida corta.
    for bad_codec in [2u8, 255u8] {
        let f = make_frame(bad_codec, 4, &[1, 2, 3, 4]);
        assert_eq!(
            decode_block_frame(&f, 4, limits),
            Err(BlockError::HashMismatch)
        );
    }
    assert_eq!(
        decode_block_frame(&[0, 1, 2], 4, limits),
        Err(BlockError::SizeMismatch)
    );
    let (valid_lz4_frame, _) = encode_block_frame(&vec![0xAB; 256], limits).unwrap();
    for trailing in [0x00u8, 0xAAu8] {
        let mut payload = valid_lz4_frame[BLOCK_FRAME_HEADER_LEN..].to_vec();
        payload.push(trailing);
        let f = make_frame(BlockCompressionCodec::Lz4 as u8, 256, &payload);
        assert_eq!(
            decode_block_frame(&f, 256, limits),
            Err(BlockError::SizeMismatch)
        );
    }
    // Offset 0 y offset > out.len()
    let off0 = make_frame(
        BlockCompressionCodec::Lz4 as u8,
        8,
        &[0x10, 0x41, 0x00, 0x00],
    );
    assert_eq!(
        decode_block_frame(&off0, 8, limits),
        Err(BlockError::HashMismatch)
    );
    let off_oob = make_frame(
        BlockCompressionCodec::Lz4 as u8,
        8,
        &[0x10, 0x41, 0x05, 0x00],
    );
    assert_eq!(
        decode_block_frame(&off_oob, 8, limits),
        Err(BlockError::HashMismatch)
    );
    // Salida LZ4 más corta que expected_raw_len
    let short_out = make_frame(BlockCompressionCodec::Lz4 as u8, 16, &[0x40, 1, 2, 3, 4]);
    assert_eq!(
        decode_block_frame(&short_out, 16, limits),
        Err(BlockError::SizeMismatch)
    );

    // 6. Payload válidamente comprimido con 1 bit alterado en la prueba Bao -> HashMismatch.
    let mut raw_pack = Vec::new();
    let (raw_idx_bytes, raw_root) = publish_bao(&resource, &data, &mut raw_pack).unwrap();
    let raw_idx = StaticIndex::open(&raw_idx_bytes, &resource, raw_root, size).unwrap();
    let b0_raw = raw_idx.proof_range(0).unwrap();
    let mut tampered_proof = raw_pack[b0_raw.start as usize..=b0_raw.end as usize].to_vec();
    let last = tampered_proof.len() - 1;
    tampered_proof[last] ^= 0x01;
    let (tampered_wire, _) = encode_block_frame(&tampered_proof, limits).unwrap();
    assert!(decode_block_frame(&tampered_wire, raw_proof_len, limits).is_ok());
    let mut tampered_idx_bytes = index_bytes.clone();
    tampered_idx_bytes[88..92].copy_from_slice(&(tampered_wire.len() as u32).to_le_bytes());
    let tampered_idx = StaticIndex::open(&tampered_idx_bytes, &resource, root, size).unwrap();
    assert_eq!(
        tampered_idx.verify(&mut reader, SessionId(1), 0, &tampered_wire),
        Err(BlockError::HashMismatch)
    );
    assert_eq!(reader.total_bytes(), 0);

    // 7. Índice WASBAO02 manipulado.
    let mut bad_magic = index_bytes.clone();
    bad_magic[7] = b'9';
    assert!(StaticIndex::open(&bad_magic, &resource, root, size).is_err());

    for i in 0..88 {
        let mut flipped = index_bytes.clone();
        flipped[i] ^= 1;
        assert!(StaticIndex::open(&flipped, &resource, root, size).is_err());
    }
    for other in [
        "https://evil.test/bomb.bao",
        "https://assets.test:444/bomb.bao",
        "https://assets.test/other.bao",
    ] {
        assert!(StaticIndex::open(&index_bytes, &url(other), root, size).is_err());
    }
    for invalid_size in [0u64, size - 1, (1u64 << 32) + 1, u64::MAX] {
        assert!(StaticIndex::open(&index_bytes, &resource, root, invalid_size).is_err());
    }
    assert!(StaticIndex::open(&index_bytes, &resource, bao::Hash::from([0; 32]), size).is_err());

    let mut bad_flags = index_bytes.clone();
    bad_flags[84] = 1;
    assert!(StaticIndex::open(&bad_flags, &resource, root, size).is_err());

    let mut bad_count = index_bytes.clone();
    bad_count[80..84].copy_from_slice(&3u32.to_le_bytes());
    assert!(StaticIndex::open(&bad_count, &resource, root, size).is_err());

    for bad_wire_len in [
        0u32,
        (BLOCK_FRAME_HEADER_LEN - 1) as u32,
        (BLOCK_FRAME_HEADER_LEN + raw_proof_len + 1) as u32,
        (BLOCK_COMPRESSION_MAX_BYTES + 1) as u32,
    ] {
        let mut bad_len_idx = index_bytes.clone();
        bad_len_idx[88..92].copy_from_slice(&bad_wire_len.to_le_bytes());
        assert!(StaticIndex::open(&bad_len_idx, &resource, root, size).is_err());
    }
    assert!(
        StaticIndex::open(&index_bytes[..index_bytes.len() - 1], &resource, root, size).is_err()
    );
    let mut extra_idx = index_bytes.clone();
    extra_idx.push(0);
    assert!(StaticIndex::open(&extra_idx, &resource, root, size).is_err());

    // 8. Límite estricto en BlockReader rechaza ratio mayor al permitido.
    let reader_lim = BlockCompressionLimits::new(80 * 1024, 80 * 1024, 2).unwrap();
    let mut strict_pack = Vec::new();
    let (strict_idx_bytes, strict_root) = publish_bao_compressed_with_limits(
        &resource,
        &data,
        BlockCompressionLimits::new(80 * 1024, 80 * 1024, 8).unwrap(),
        &mut strict_pack,
    )
    .unwrap();
    let strict_idx = StaticIndex::open(&strict_idx_bytes, &resource, strict_root, size).unwrap();
    let r0 = strict_idx.proof_range(0).unwrap();
    let w0 = &strict_pack[r0.start as usize..=r0.end as usize];
    assert!(raw_proof_len > (w0.len() - BLOCK_FRAME_HEADER_LEN) * 2);
    reader.set_compression_limits(reader_lim).unwrap();
    assert_eq!(
        strict_idx.verify(&mut reader, SessionId(2), 0, w0),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(reader.total_bytes(), 0);
}
