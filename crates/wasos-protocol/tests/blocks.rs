use wasos_protocol::{
    BlockError, BlockLimits, ByteRange, ContentRange, NetUrl, RangeResponse, RangeTransport,
};

#[test]
fn block_types() {
    let r = ByteRange::new(1024, 2047).unwrap();
    assert_eq!(r.len(), 1024);
    assert_eq!(r.to_header_value(), "bytes=1024-2047");

    let cr = ContentRange::parse("bytes 1024-2047/65536").unwrap();
    assert_eq!(cr.start, 1024);
    assert_eq!(cr.end, 2047);
    assert_eq!(cr.total, 65536);
    assert_eq!(cr.len(), 1024);
    assert!(cr.matches(r));

    let def = BlockLimits::default();
    assert_eq!(def.max_block_bytes, 256 * 1024);
    assert_eq!(def.max_bytes_per_session, 4 * 1024 * 1024);
    assert_eq!(def.max_total_bytes, 16 * 1024 * 1024);

    struct DummyTransport;
    impl RangeTransport for DummyTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {}-{}/4096", range.start, range.end),
                body: vec![0; range.len() as usize],
            })
        }
    }
    let url = NetUrl::parse_https("https://data.example/set.bin").unwrap();
    assert_eq!(DummyTransport.fetch_range(&url, r).unwrap().status, 206);
}

#[test]
fn malformed_content_range() {
    assert_eq!(ByteRange::new(100, 99), Err(BlockError::InvalidRange));
    assert_eq!(ByteRange::new(0, u64::MAX), Err(BlockError::InvalidRange));

    for bad in [
        "",
        "items 0-10/20",
        "bytes 0-10",
        "bytes 10-5/20",
        "bytes 0-20/20",
        "bytes 0-10/0",
        "bytes */100",
        "bytes 0-18446744073709551615/18446744073709551615",
        "bytes +0-10/20",
    ] {
        assert_eq!(
            ContentRange::parse(bad),
            Err(BlockError::InvalidContentRange),
            "debió rechazar {bad}"
        );
    }

    assert_eq!(
        BlockLimits::new(0, 4096, 8192),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        BlockLimits::new(1024, 0, 8192),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        BlockLimits::new(1024, 4096, 0),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        BlockLimits::new(8192, 4096, 8192),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        BlockLimits::new(1024, 16384, 8192),
        Err(BlockError::InvalidLimits)
    );
}
