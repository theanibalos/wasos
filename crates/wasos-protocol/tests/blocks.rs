use std::sync::atomic::AtomicBool;
use wasos_protocol::{
    AsyncBlockLimits, BLOCK_COMPRESSION_MAX_BYTES, BLOCK_COMPRESSION_MAX_RATIO,
    BLOCK_PREFETCH_MAX_BLOCKS, BLOCK_PREFETCH_MAX_BYTES, BLOCK_PREFETCH_MAX_INFLIGHT, Blake3Hash,
    BlockCompressionCodec, BlockCompressionLimits, BlockDiskCacheLimits, BlockDiskCacheStats,
    BlockError, BlockLimits, BlockPrefetchLimits, BlockPrefetchStats, ByteRange, ContentRange,
    NetUrl, PrefetchRequestId, RangeResponse, RangeTransport, ReadPoll, ReadRequestId, ResourceId,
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
    assert_eq!(def.max_block_bytes, 1024 * 1024);
    assert_eq!(def.max_bytes_per_session, 64 * 1024 * 1024);
    assert_eq!(def.max_total_bytes, 256 * 1024 * 1024);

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

    let b3 = Blake3Hash([0xAB; 32]);
    assert_eq!(b3.0[0], 0xAB);
    assert_eq!(ResourceId(1), ResourceId(1));
    assert_ne!(ReadRequestId(1), ReadRequestId(2));
    assert_eq!(ReadPoll::Pending, ReadPoll::Pending);
    assert_eq!(ReadPoll::Ready(vec![1, 2]), ReadPoll::Ready(vec![1, 2]));

    let adev = AsyncBlockLimits::default();
    assert_eq!(adev.max_resources_per_session, 16);
    assert_eq!(adev.max_inflight_per_session, 4);
    assert_eq!(adev.max_inflight_total, 16);
    assert!(AsyncBlockLimits::new(2, 1, 3).is_ok());

    let ddef = BlockDiskCacheLimits::default();
    assert_eq!(ddef.max_entry_bytes, 128 * 1024);
    assert_eq!(ddef.max_bytes_per_origin, 8 * 1024 * 1024);
    assert_eq!(ddef.max_total_bytes, 32 * 1024 * 1024);
    assert_eq!(ddef.max_entries_per_origin, 128);
    assert_eq!(ddef.max_total_entries, 512);
    assert!(BlockDiskCacheLimits::new(1024, 2048, 4096, 2, 4).is_ok());

    let dstats = BlockDiskCacheStats::default();
    assert_eq!(dstats.entries, 0);
    assert_eq!(dstats.total_bytes, 0);
    assert_eq!(dstats.origins, 0);
    assert_eq!(dstats.hits, 0);
    assert_eq!(dstats.misses, 0);
    assert_eq!(dstats.evictions, 0);
    assert_eq!(dstats.revalidation_failures, 0);

    assert_eq!(
        BlockCompressionCodec::from_u8(0),
        Some(BlockCompressionCodec::Raw)
    );
    assert_eq!(
        BlockCompressionCodec::from_u8(1),
        Some(BlockCompressionCodec::Lz4)
    );
    assert_eq!(BlockCompressionCodec::from_u8(2), None);
    assert_eq!(BlockCompressionCodec::from_u8(255), None);

    let cdef = BlockCompressionLimits::default();
    assert_eq!(cdef.max_compressed_bytes, 80 * 1024);
    assert_eq!(cdef.max_uncompressed_bytes, 80 * 1024);
    assert_eq!(cdef.max_expansion_ratio, 16);
    assert!(BlockCompressionLimits::new(1024, 2048, 4).is_ok());
    assert!(
        BlockCompressionLimits::new(
            BLOCK_COMPRESSION_MAX_BYTES,
            BLOCK_COMPRESSION_MAX_BYTES,
            BLOCK_COMPRESSION_MAX_RATIO
        )
        .is_ok()
    );

    assert_eq!(PrefetchRequestId(7), PrefetchRequestId(7));
    assert_ne!(PrefetchRequestId(7), PrefetchRequestId(8));
    let pdef = BlockPrefetchLimits::default();
    assert_eq!(pdef.max_blocks_per_request, 4);
    assert_eq!(pdef.max_bytes_per_session, 512 * 1024);
    assert_eq!(pdef.max_total_bytes, 2 * 1024 * 1024);
    assert_eq!(pdef.max_inflight_per_session, 1);
    assert_eq!(pdef.max_inflight_total, 2);
    assert!(
        BlockPrefetchLimits::new(
            BLOCK_PREFETCH_MAX_BLOCKS,
            BLOCK_PREFETCH_MAX_BYTES,
            BLOCK_PREFETCH_MAX_BYTES,
            BLOCK_PREFETCH_MAX_INFLIGHT,
            BLOCK_PREFETCH_MAX_INFLIGHT,
        )
        .is_ok()
    );
    let pstats = BlockPrefetchStats::default();
    assert!(!pstats.enabled);
    assert_eq!(pstats.cached_blocks, 0);
    assert_eq!(pstats.cached_bytes, 0);
    assert_eq!(pstats.inflight_jobs, 0);
    assert_eq!(pstats.reserved_bytes, 0);
    assert_eq!(pstats.completed_blocks, 0);
    assert_eq!(pstats.cache_hits, 0);
    assert_eq!(pstats.cancelled_jobs, 0);
    assert_eq!(pstats.preempted_jobs, 0);
    assert_eq!(pstats.rejected_blocks, 0);
    assert_eq!(pstats.evictions, 0);

    let cancel = AtomicBool::new(false);
    assert_eq!(
        DummyTransport
            .fetch_range_cancellable(&url, r, &cancel)
            .unwrap()
            .status,
        206
    );
    cancel.store(true, std::sync::atomic::Ordering::Release);
    assert_eq!(
        DummyTransport.fetch_range_cancellable(&url, r, &cancel),
        Err(BlockError::Cancelled)
    );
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
    assert_eq!(
        AsyncBlockLimits::new(0, 1, 2),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        AsyncBlockLimits::new(1, 0, 2),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        AsyncBlockLimits::new(1, 1, 0),
        Err(BlockError::InvalidLimits)
    );
    assert_eq!(
        AsyncBlockLimits::new(1, 3, 2),
        Err(BlockError::InvalidLimits)
    );
    for (entry, per_origin, total, entries_per_origin, total_entries) in [
        (0, 1024, 2048, 2, 4),
        (512, 0, 2048, 2, 4),
        (512, 1024, 0, 2, 4),
        (512, 1024, 2048, 0, 4),
        (512, 1024, 2048, 2, 0),
        (2048, 1024, 4096, 2, 4),
        (512, 4096, 2048, 2, 4),
        (512, 1024, 2048, 5, 4),
    ] {
        assert_eq!(
            BlockDiskCacheLimits::new(entry, per_origin, total, entries_per_origin, total_entries),
            Err(BlockError::InvalidLimits)
        );
    }
    for (max_comp, max_uncomp, max_ratio) in [
        (0, 1024, 4),
        (1024, 0, 4),
        (1024, 1024, 0),
        (BLOCK_COMPRESSION_MAX_BYTES + 1, 1024, 4),
        (1024, BLOCK_COMPRESSION_MAX_BYTES + 1, 4),
        (1024, 1024, BLOCK_COMPRESSION_MAX_RATIO + 1),
    ] {
        assert_eq!(
            BlockCompressionLimits::new(max_comp, max_uncomp, max_ratio),
            Err(BlockError::InvalidLimits)
        );
    }
    for (max_blocks, per_session, total_bytes, inflight_session, inflight_total) in [
        (0, 1024, 2048, 1, 2),
        (1, 0, 2048, 1, 2),
        (1, 1024, 0, 1, 2),
        (1, 1024, 2048, 0, 2),
        (1, 1024, 2048, 1, 0),
        (BLOCK_PREFETCH_MAX_BLOCKS + 1, 1024, 2048, 1, 2),
        (1, 4096, 2048, 1, 2),
        (1, 1024, BLOCK_PREFETCH_MAX_BYTES + 1, 1, 2),
        (1, 1024, 2048, 3, 2),
        (1, 1024, 2048, 1, BLOCK_PREFETCH_MAX_INFLIGHT + 1),
    ] {
        assert_eq!(
            BlockPrefetchLimits::new(
                max_blocks,
                per_session,
                total_bytes,
                inflight_session,
                inflight_total,
            ),
            Err(BlockError::InvalidLimits)
        );
    }
    assert_ne!(BlockError::WrongOwner, BlockError::StaleGeneration);
    assert_ne!(BlockError::NotFound, BlockError::Cancelled);
}
