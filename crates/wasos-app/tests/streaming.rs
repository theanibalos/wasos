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
#[path = "streaming/common.rs"]
mod common;

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[path = "streaming/async_read.rs"]
mod async_read;

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[path = "streaming/disk_cache.rs"]
mod disk_cache;

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[path = "streaming/compression.rs"]
mod compression;

#[cfg(all(feature = "blocks", feature = "https", feature = "nav"))]
#[path = "streaming/prefetch.rs"]
mod prefetch;

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[path = "streaming/wasm_progressive.rs"]
mod wasm_progressive;

#[cfg(all(
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[path = "streaming/desktop.rs"]
mod desktop;
