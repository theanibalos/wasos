use wasos_blocks::{BlockReader, SimRangeServer};
use wasos_protocol::{
    BlockError, BlockLimits, ByteRange, NetUrl, RangeResponse, SessionId, sha256,
};

fn build_dataset() -> Vec<u8> {
    (0..65_536u32)
        .map(|i| ((i * 31 + 7) & 0xFF) as u8)
        .collect()
}

#[test]
fn block_range_read() {
    let dataset = build_dataset();
    let head = ByteRange::new(0, 1023).unwrap();
    let tail = ByteRange::new(64_512, 65_535).unwrap();
    let head_hash = sha256(&dataset[0..1024]);
    let tail_hash = sha256(&dataset[64_512..65_536]);

    let server = SimRangeServer::new(dataset.clone());
    let mut reader = BlockReader::new();
    let s1 = SessionId(1);
    let url = NetUrl::parse_https("https://data.example/archive.bin").unwrap();

    let got_head = reader
        .read_block(s1, &url, head, head_hash, &server)
        .unwrap();
    let got_tail = reader
        .read_block(s1, &url, tail, tail_hash, &server)
        .unwrap();

    assert_eq!(got_head, &dataset[0..1024]);
    assert_eq!(got_tail, &dataset[64_512..65_536]);
    assert_eq!(server.requests(), vec![head, tail]);
    assert_eq!(server.served_bytes(), 2048);
    assert_eq!(reader.session_bytes(s1), 2048);
    assert_eq!(reader.total_bytes(), 2048);
}

#[test]
fn block_range_reject() {
    let dataset = vec![0x42u8; 4096];
    let r = ByteRange::new(100, 199).unwrap();
    let expected_hash = sha256(&dataset[100..=199]);
    let server = SimRangeServer::new(dataset);
    let mut reader = BlockReader::with_limits(BlockLimits::new(128, 512, 1024).unwrap()).unwrap();
    let s1 = SessionId(1);
    let url = NetUrl::parse_https("https://data.example/archive.bin").unwrap();

    // 1. Estado distinto de 206 Partial Content rechazado.
    server.set_next_override(RangeResponse {
        status: 200,
        content_range: "bytes 100-199/4096".to_owned(),
        body: vec![0x42; 100],
    });
    assert_eq!(
        reader.read_block(s1, &url, r, expected_hash, &server),
        Err(BlockError::InvalidContentRange)
    );

    // 2. Content-Range desplazado rechazado antes de aceptar cuerpo.
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 101-200/4096".to_owned(),
        body: vec![0x42; 100],
    });
    assert_eq!(
        reader.read_block(s1, &url, r, expected_hash, &server),
        Err(BlockError::InvalidContentRange)
    );

    // 3. Longitud devuelta distinta al rango solicitado.
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 100-199/4096".to_owned(),
        body: vec![0x42; 99],
    });
    assert_eq!(
        reader.read_block(s1, &url, r, expected_hash, &server),
        Err(BlockError::SizeMismatch)
    );

    // 4. Hash adulterado rechazado antes de entregar datos.
    let mut tampered = vec![0x42; 100];
    tampered[0] = 0x99;
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 100-199/4096".to_owned(),
        body: tampered,
    });
    assert_eq!(
        reader.read_block(s1, &url, r, expected_hash, &server),
        Err(BlockError::HashMismatch)
    );

    // 5. Bloque por encima de max_block_bytes rechazado sin consultar al servidor.
    let reqs_before = server.requests().len();
    let too_big = ByteRange::new(0, 255).unwrap();
    assert_eq!(
        reader.read_block(s1, &url, too_big, expected_hash, &server),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(server.requests().len(), reqs_before);
    assert_eq!(reader.total_bytes(), 0);
}
