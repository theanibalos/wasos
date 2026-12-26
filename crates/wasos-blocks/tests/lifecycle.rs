use wasos_blocks::{BLOCKS_PROVIDER_ID, BlockReader, SimRangeServer};
use wasos_protocol::{BlockError, BlockLimits, ByteRange, NetUrl, Provider, SessionId, sha256};

#[test]
fn block_lifecycle() {
    assert_eq!(BLOCKS_PROVIDER_ID, 14);
    let mut reader = BlockReader::new();
    assert_eq!(reader.id(), 14);

    let dataset: Vec<u8> = (0..1024u32).map(|i| (i & 0xFF) as u8).collect();
    let server = SimRangeServer::new(dataset.clone());
    let url = NetUrl::parse_https("https://data.example/chunks.bin").unwrap();

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let r1 = ByteRange::new(0, 127).unwrap();
    let r2 = ByteRange::new(256, 511).unwrap();

    reader
        .read_block(s1, &url, r1, sha256(&dataset[0..=127]), &server)
        .unwrap();
    reader
        .read_block(s2, &url, r2, sha256(&dataset[256..=511]), &server)
        .unwrap();
    assert_eq!(reader.session_bytes(s1), 128);
    assert_eq!(reader.session_bytes(s2), 256);
    assert_eq!(reader.total_bytes(), 384);

    reader.close_session(s1);
    reader.close_session(s1);
    assert_eq!(reader.session_bytes(s1), 0);
    assert_eq!(reader.session_bytes(s2), 256);
    assert_eq!(reader.total_bytes(), 256);

    reader.stop();
    assert_eq!(reader.session_bytes(s2), 0);
    assert_eq!(reader.total_bytes(), 0);
}

#[test]
fn block_quota_isolation() {
    let limits = BlockLimits::new(100, 150, 220).unwrap();
    let mut reader = BlockReader::with_limits(limits).unwrap();
    let dataset = vec![0x5Au8; 1024];
    let server = SimRangeServer::new(dataset.clone());
    let url = NetUrl::parse_https("https://data.example/set.bin").unwrap();

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let b100 = ByteRange::new(0, 99).unwrap();
    let h100 = sha256(&dataset[0..=99]);
    let b80 = ByteRange::new(100, 179).unwrap();
    let h80 = sha256(&dataset[100..=179]);

    reader.read_block(s1, &url, b100, h100, &server).unwrap();
    // s1 supera su cuota de sesión (100 + 80 = 180 > 150) sin consultar transporte.
    let reqs_before = server.requests().len();
    assert_eq!(
        reader.read_block(s1, &url, b80, h80, &server),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(server.requests().len(), reqs_before);

    // s2 sigue dentro de su propia cuota (100 + 80 <= 220 global).
    reader.read_block(s2, &url, b80, h80, &server).unwrap();
    assert_eq!(reader.total_bytes(), 180);

    // Límite global impide otro bloque de 80 (180 + 80 = 260 > 220).
    assert_eq!(
        reader.read_block(s2, &url, b80, h80, &server),
        Err(BlockError::QuotaExceeded)
    );

    // Al cerrar s1 se libera su cuota y s2 recupera capacidad global.
    reader.close_session(s1);
    assert_eq!(reader.total_bytes(), 80);
    assert_eq!(
        reader.read_block(s2, &url, b80, h80, &server),
        Err(BlockError::QuotaExceeded) // s2 80+80=160 > max_bytes_per_session 150
    );
    let b60 = ByteRange::new(200, 259).unwrap();
    let h60 = sha256(&dataset[200..=259]);
    reader.read_block(s2, &url, b60, h60, &server).unwrap();
    assert_eq!(reader.session_bytes(s2), 140);
    assert_eq!(reader.total_bytes(), 140);
}
