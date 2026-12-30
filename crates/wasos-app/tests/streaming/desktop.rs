use super::common::{
    BarrierTransport, PerBlockRangeTransport, TempCacheDir, make_lz4_rle_bomb_frame,
    wait_prefetch_idle,
};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::{StaticIndex, publish_bao, publish_bao_compressed};
use wasos_https::test_support::{TestPki, TestTlsServer};
use wasos_protocol::{
    AppRoute, Blake3Hash, BlockError, ByteRange, ColorRgba, NetUrl, RangeResponse, RangeTransport,
    Rect, VerifiedOrigin,
};

fn build_banded_dataset() -> Vec<u8> {
    const BAND_BYTES: usize = 160 * 20 * 4;
    let mut data = vec![0u8; 65536 * 4];
    let colors = [
        [230u8, 100, 80, 255], // banda 0: coral
        [240u8, 195, 50, 255], // banda 1: oro
        [140u8, 95, 225, 255], // banda 2: violeta
        [60u8, 200, 145, 255], // banda 3: esmeralda
    ];
    for (band, col) in colors.iter().enumerate() {
        let base = band * 65536;
        for i in 0..(BAND_BYTES / 4) {
            let off = base + i * 4;
            data[off..off + 4].copy_from_slice(col);
        }
        // Patrón estructurado en el resto del bloque para compresión efectiva WASBAO02.
        for off in (base + BAND_BYTES)..(base + 65536) {
            data[off] = b"wasos-t09-desktop-band-payload\n"[(off - base) % 31];
        }
    }
    data
}

#[test]
fn desktop_progressive_and_standalone_boot() {
    use wasos_protocol::{InputEvent, KeyAction, PointerAction, sha256};

    let desktop_wasm = include_bytes!("../../../../www/progressive.wasm");
    assert!(desktop_wasm.len() < 8192, "wasm={} B", desktop_wasm.len());

    // 1. Arranque autocontenido sin recursos externos y sin blocks.
    let host = wasos_app::boot().unwrap();
    assert!(host.has_blocks_backend());
    let local_origin = VerifiedOrigin::local("standalone").unwrap();
    let tab0 = host.open_tab(local_origin).unwrap();
    let s0 = host.tab_session(tab0).unwrap();
    let surf0 = host
        .create_tab_surface(tab0, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    host.activate_tab(tab0).unwrap();
    let inst0 = host.spawn_abi_app(s0, desktop_wasm, 160, 100).unwrap();
    let rep1 = host
        .step_interactive_session(s0, inst0, surf0, 16, 16)
        .unwrap();
    assert!(rep1.presented.is_some());
    assert_eq!(
        host.surface_pixel(s0, surf0, 4, 4),
        Ok(Some(ColorRgba::new(40, 170, 180, 255)))
    );
    let c1 = host.surface_pixel(s0, surf0, 10, 4).unwrap().unwrap().r;
    host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
        .unwrap();
    let _ = host
        .step_interactive_session(s0, inst0, surf0, 16, 32)
        .unwrap();
    let c2 = host.surface_pixel(s0, surf0, 10, 4).unwrap().unwrap().r;
    assert!(c2 > c1);
    // Cursor movido de (16, 10) a (20, 10).
    assert_eq!(
        host.surface_pixel(s0, surf0, 20, 10),
        Ok(Some(ColorRgba::new(255, 255, 255, 255)))
    );

    // Retirada en caliente de blocks no interrumpe la app autocontenida.
    assert!(host.remove_blocks());
    assert!(!host.has_blocks_backend());
    let rep3 = host
        .step_interactive_session(s0, inst0, surf0, 16, 48)
        .unwrap();
    assert!(rep3.presented.is_some());
    assert_eq!(
        host.surface_pixel(s0, surf0, 4, 4),
        Ok(Some(ColorRgba::new(40, 170, 180, 255)))
    );
    host.install_blocks().unwrap();
    assert!(host.has_blocks_backend());

    // 2. Carga progresiva real sobre TLS + WASBAO02 + DiskBlockCache + precarga contigua.
    let pki = TestPki::generate("localhost");
    host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
    let cache_dir = TempCacheDir::new("t09-desktop-cache");
    host.enable_blocks_disk_cache(
        cache_dir.path(),
        wasos_protocol::BlockDiskCacheLimits::default(),
    )
    .unwrap();

    let dataset = build_banded_dataset();
    let dummy_url = NetUrl::parse_https("https://localhost:443/bands.bao").unwrap();
    let mut comp_pack = Vec::new();
    let (_, root_dummy) = publish_bao_compressed(&dummy_url, &dataset, &mut comp_pack).unwrap();
    let tls = TestTlsServer::start_ranges(&pki, comp_pack);
    let port = tls.addr().port();
    let origin = VerifiedOrigin::https("localhost", Some(port)).unwrap();
    let url = NetUrl::parse_https(&format!("https://localhost:{port}/bands.bao")).unwrap();
    let (idx_bytes, root) = publish_bao_compressed(&url, &dataset, &mut Vec::new()).unwrap();
    assert_eq!(root_dummy, root);

    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    host.activate_tab(tab1).unwrap();
    let nav1 = host
        .host_navigate(
            s1,
            origin.clone(),
            AppRoute::parse("/progressive.wasm").unwrap(),
        )
        .unwrap();
    let res = host
        .register_verified_resource(
            s1,
            &origin,
            nav1.generation,
            url.clone(),
            tls.addr(),
            Blake3Hash(*root.as_bytes()),
            dataset.len() as u64,
            &idx_bytes,
        )
        .unwrap();
    let inst1 = host.spawn_abi_app(s1, desktop_wasm, 160, 100).unwrap();

    let mut loaded_0_3 = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut t = 64u64;
    let mut first_status = None;
    while Instant::now() < deadline {
        let rep = host
            .step_interactive_session(s1, inst1, surf1, 16, t)
            .unwrap();
        assert!(rep.presented.is_some());
        t += 16;
        let px = host.surface_pixel(s1, surf1, 4, 4).unwrap().unwrap();
        if first_status.is_none() {
            first_status = Some(px);
        }
        if px == ColorRgba::new(40, 210, 90, 255) {
            loaded_0_3 = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(
        matches!(
            first_status,
            Some(ColorRgba {
                r: 40,
                g: 110,
                b: 230,
                a: 255
            }) | Some(ColorRgba {
                r: 40,
                g: 210,
                b: 90,
                a: 255
            })
        ),
        "primer frame inesperado: {first_status:?}"
    );
    assert!(loaded_0_3, "bandas 0 y 3 debieron completarse por TLS");
    assert_eq!(
        host.surface_pixel(s1, surf1, 10, 25),
        Ok(Some(ColorRgba::new(230, 100, 80, 255)))
    );
    assert_eq!(
        host.surface_pixel(s1, surf1, 10, 85),
        Ok(Some(ColorRgba::new(60, 200, 145, 255)))
    );
    assert_eq!(
        tls.served_ranges().len(),
        2,
        "solo debieron descargarse bloques 0 y 3"
    );

    // Precargar contiguamente bloques 1..=2 y luego pedirlos por clic sin peticiones TLS extra.
    host.start_verified_prefetch(s1, res, ByteRange::new(65536, 65536 * 3 - 1).unwrap())
        .unwrap()
        .expect("precarga contigua de bandas 1 y 2");
    wait_prefetch_idle(&host);
    assert_eq!(tls.served_ranges().len(), 4);
    assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 2);

    host.dispatch_input(InputEvent::pointer(40, 50, PointerAction::Down))
        .unwrap();
    host.dispatch_input(InputEvent::pointer(40, 70, PointerAction::Down))
        .unwrap();
    let mut loaded_1_2 = false;
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline2 {
        let _ = host
            .step_interactive_session(s1, inst1, surf1, 16, t)
            .unwrap();
        t += 16;
        if host.surface_pixel(s1, surf1, 10, 45) == Ok(Some(ColorRgba::new(240, 195, 50, 255)))
            && host.surface_pixel(s1, surf1, 10, 65) == Ok(Some(ColorRgba::new(140, 95, 225, 255)))
        {
            loaded_1_2 = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(loaded_1_2, "bandas 1 y 2 debieron cargarse desde precarga");
    assert_eq!(
        tls.served_ranges().len(),
        4,
        "cero peticiones TLS extra tras clic sobre bandas precargadas"
    );
    assert!(host.blocks_prefetch_stats().unwrap().cache_hits >= 2);
    assert!(host.blocks_stats().unwrap().total_bytes >= 12_800 * 4);

    // Ruta SHA-256 de M12 sigue intacta en el mismo Host.
    let m12_data = b"wasos-m12-sha256-intact-check".to_vec();
    struct MemRange(Vec<u8>);
    impl RangeTransport for MemRange {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {}-{}/{}", range.start, range.end, self.0.len()),
                body: self.0[range.start as usize..=range.end as usize].to_vec(),
            })
        }
    }
    let m12_range = ByteRange::new(0, m12_data.len() as u64 - 1).unwrap();
    let m12_got = host
        .read_block(
            s1,
            &url,
            m12_range,
            sha256(&m12_data),
            &MemRange(m12_data.clone()),
        )
        .unwrap();
    assert_eq!(m12_got, m12_data);

    #[cfg(feature = "display")]
    {
        use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayConfig};
        let cfg = DisplayConfig::new(800, 540, 56, 1).unwrap();
        let tabs = [ChromeTabBarItem {
            label: "[1] Progresivo".to_owned(),
            active: true,
        }];
        let bar = ChromeBarState {
            address_text: "www/progressive.wasm".to_owned(),
            address_editing: false,
            address_cursor: 0,
            host_dialog: false,
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            badge: "TLS·BAO".to_owned(),
            alert: None,
            confirm_prompt: None,
        };
        let chrome = wasos_display::render_chrome_rgba(cfg.width, cfg.chrome_height, &tabs, &bar);
        assert_eq!(chrome.len(), (cfg.width * cfg.chrome_height * 4) as usize);
        assert!(wasos_display::content_viewport(cfg, 800, 596).is_some());
    }
}

#[test]
fn desktop_shutdown_under_load_and_tamper() {
    let desktop_wasm = include_bytes!("../../../../www/progressive.wasm");
    let host = wasos_app::boot().unwrap();
    let cache_dir = TempCacheDir::new("t09-attack-cache");
    host.enable_blocks_disk_cache(
        cache_dir.path(),
        wasos_protocol::BlockDiskCacheLimits::default(),
    )
    .unwrap();

    let dataset = build_banded_dataset();
    let origin = VerifiedOrigin::https("evil.test", None).unwrap();
    let url = NetUrl::parse_https("https://evil.test/asset.bao").unwrap();
    let mut comp_pack = Vec::new();
    let (comp_idx_bytes, comp_root) =
        publish_bao_compressed(&url, &dataset, &mut comp_pack).unwrap();
    let comp_idx =
        StaticIndex::open(&comp_idx_bytes, &url, comp_root, dataset.len() as u64).unwrap();

    // 1. Bomba LZ4 en escritorio: estado rojo sin crash, cero bytes cobrados ni cacheados.
    let bomb0 = make_lz4_rle_bomb_frame(comp_idx.raw_proof_len(0).unwrap());
    let mut evil_idx = comp_idx_bytes.clone();
    let mut blocks = Vec::new();
    let mut off = 0u64;
    for b in 0..4u64 {
        let wire = if b == 0 {
            bomb0.clone()
        } else {
            let r = comp_idx.proof_range(b * 65536).unwrap();
            comp_pack[r.start as usize..=r.end as usize].to_vec()
        };
        let idx_off = 88 + (b as usize) * 4;
        evil_idx[idx_off..idx_off + 4].copy_from_slice(&(wire.len() as u32).to_le_bytes());
        let r = ByteRange::new(off, off + wire.len() as u64 - 1).unwrap();
        off = r.end + 1;
        blocks.push((r, wire));
    }
    let tr_bomb = Arc::new(PerBlockRangeTransport {
        pack_size: off,
        blocks,
    });
    let tab_bomb = host.open_tab(origin.clone()).unwrap();
    let s_bomb = host.tab_session(tab_bomb).unwrap();
    let surf_bomb = host
        .create_tab_surface(tab_bomb, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    host.activate_tab(tab_bomb).unwrap();
    let nav_bomb = host
        .host_navigate(
            s_bomb,
            origin.clone(),
            AppRoute::parse("/bomb.wasm").unwrap(),
        )
        .unwrap();
    host.register_verified_resource_with_transport(
        s_bomb,
        &origin,
        nav_bomb.generation,
        url.clone(),
        Blake3Hash(*comp_root.as_bytes()),
        dataset.len() as u64,
        &evil_idx,
        tr_bomb,
    )
    .unwrap();
    let inst_bomb = host.spawn_abi_app(s_bomb, desktop_wasm, 160, 100).unwrap();
    let mut saw_red = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut t = 16u64;
    while Instant::now() < deadline {
        let _ = host
            .step_interactive_session(s_bomb, inst_bomb, surf_bomb, 16, t)
            .unwrap();
        t += 16;
        if host.surface_pixel(s_bomb, surf_bomb, 4, 4) == Ok(Some(ColorRgba::new(210, 50, 50, 255)))
        {
            saw_red = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_red, "la app debió mostrar error rojo ante bomba LZ4");
    // El bloque 0 (bomba LZ4) jamás debe persistirse en DiskBlockCache.
    let bomb_cache_path = host
        .blocks_disk_cache_path(
            &origin,
            Blake3Hash(*comp_root.as_bytes()),
            dataset.len() as u64,
            0,
        )
        .unwrap();
    assert!(
        !bomb_cache_path.exists(),
        "el bloque bomba 0 no debió escribirse en DiskBlockCache"
    );
    assert!(host.close_tab(tab_bomb).unwrap());
    assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);

    // 2. Cierre bajo carga con dos pestañas, lecturas Wasm y precargas bloqueadas.
    host.clear_blocks_disk_cache().unwrap();
    let mut raw_pack = Vec::new();
    let (raw_idx_bytes, raw_root) = publish_bao(&url, &dataset, &mut raw_pack).unwrap();
    let gate1 = Arc::new(BarrierTransport::new(raw_pack.clone()));
    let gate2 = Arc::new(BarrierTransport::new(raw_pack.clone()));
    let gate_pf1 = Arc::new(BarrierTransport::new(raw_pack.clone()));
    let gate_pf2 = Arc::new(BarrierTransport::new(raw_pack.clone()));

    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    let nav1 = host
        .host_navigate(s1, origin.clone(), AppRoute::parse("/t1.wasm").unwrap())
        .unwrap();
    let _r1 = host
        .register_verified_resource_with_transport(
            s1,
            &origin,
            nav1.generation,
            url.clone(),
            Blake3Hash(*raw_root.as_bytes()),
            dataset.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate1) as Arc<dyn RangeTransport + Send + Sync>,
        )
        .unwrap();
    let pf_res1 = host
        .register_verified_resource_with_transport(
            s1,
            &origin,
            nav1.generation,
            url.clone(),
            Blake3Hash(*raw_root.as_bytes()),
            dataset.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate_pf1) as Arc<dyn RangeTransport + Send + Sync>,
        )
        .unwrap();

    let tab2 = host.open_tab(origin.clone()).unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let surf2 = host
        .create_tab_surface(tab2, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    let nav2 = host
        .host_navigate(s2, origin.clone(), AppRoute::parse("/t2.wasm").unwrap())
        .unwrap();
    let _r2 = host
        .register_verified_resource_with_transport(
            s2,
            &origin,
            nav2.generation,
            url.clone(),
            Blake3Hash(*raw_root.as_bytes()),
            dataset.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate2) as Arc<dyn RangeTransport + Send + Sync>,
        )
        .unwrap();
    let pf_res2 = host
        .register_verified_resource_with_transport(
            s2,
            &origin,
            nav2.generation,
            url.clone(),
            Blake3Hash(*raw_root.as_bytes()),
            dataset.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate_pf2) as Arc<dyn RangeTransport + Send + Sync>,
        )
        .unwrap();

    host.activate_tab(tab1).unwrap();
    let inst1 = host.spawn_abi_app(s1, desktop_wasm, 160, 100).unwrap();
    host.activate_tab(tab2).unwrap();
    let inst2 = host.spawn_abi_app(s2, desktop_wasm, 160, 100).unwrap();
    // Lanza lecturas Wasm (bloques 0 y 3) en ambas pestañas.
    let _ = host
        .step_interactive_session(s1, inst1, surf1, 16, 16)
        .unwrap();
    let _ = host
        .step_interactive_session(s2, inst2, surf2, 16, 16)
        .unwrap();
    gate1.wait_entered(1);
    gate2.wait_entered(1);

    // Admite precargas en ambas sesiones (quedan diferidas o en espera tras demanda activa).
    let _ = host
        .start_verified_prefetch(s1, pf_res1, ByteRange::new(65536, 65536 * 2 - 1).unwrap())
        .unwrap()
        .unwrap();
    let _ = host
        .start_verified_prefetch(s2, pf_res2, ByteRange::new(65536, 65536 * 2 - 1).unwrap())
        .unwrap()
        .unwrap();

    assert!(host.blocks_async_stats().unwrap().inflight_reads >= 2);
    assert!(host.blocks_prefetch_stats().unwrap().inflight_jobs >= 2);
    assert!(host.blocks_async_stats().unwrap().reserved_bytes > 0);
    assert_eq!(host.abi_stats().unwrap().active_instances, 2);

    // Cerrar tab1 libera solo tab1 y mantiene viva tab2.
    assert!(host.close_tab(tab1).unwrap());
    assert_eq!(host.abi_stats().unwrap().active_instances, 1);
    assert!(host.blocks_session_inflight(s1).unwrap() == 0);
    assert!(host.blocks_session_inflight(s2).unwrap() >= 2);

    // Cierre del host bajo carga cancela todo inmediatamente.
    host.shutdown();
    let ast = host.blocks_async_stats().unwrap();
    let pst = host.blocks_prefetch_stats().unwrap();
    assert_eq!(ast.active_resources, 0);
    assert_eq!(ast.inflight_reads, 0);
    assert_eq!(ast.reserved_bytes, 0);
    assert_eq!(pst.inflight_jobs, 0);
    assert_eq!(pst.cached_blocks, 0);
    assert_eq!(pst.reserved_bytes, 0);
    assert_eq!(host.abi_stats().unwrap().active_instances, 0);

    // Liberar barreras: respuestas tardías descartadas e idempotencia de shutdown.
    gate1.release();
    gate2.release();
    gate_pf1.release();
    gate_pf2.release();
    thread::sleep(Duration::from_millis(50));
    assert_eq!(host.blocks_prefetch_stats().unwrap().cached_blocks, 0);
    assert_eq!(host.blocks_stats().unwrap().total_bytes, 0);
    assert_eq!(host.blocks_disk_cache_stats(), Ok(None));
    host.enable_blocks_disk_cache(
        cache_dir.path(),
        wasos_protocol::BlockDiskCacheLimits::default(),
    )
    .unwrap();
    assert_eq!(host.blocks_disk_cache_stats().unwrap().unwrap().entries, 0);
    host.shutdown();

    // Retirada en caliente de blocks bajo carga y posterior arranque autocontenido.
    let gate3 = Arc::new(BarrierTransport::new(raw_pack));
    let tab3 = host.open_tab(origin.clone()).unwrap();
    let s3 = host.tab_session(tab3).unwrap();
    let surf3 = host
        .create_tab_surface(tab3, Rect::new(0, 56, 800, 540).unwrap())
        .unwrap();
    host.activate_tab(tab3).unwrap();
    let nav3 = host
        .host_navigate(s3, origin.clone(), AppRoute::parse("/t3.wasm").unwrap())
        .unwrap();
    host.register_verified_resource_with_transport(
        s3,
        &origin,
        nav3.generation,
        url,
        Blake3Hash(*raw_root.as_bytes()),
        dataset.len() as u64,
        &raw_idx_bytes,
        Arc::clone(&gate3) as Arc<dyn RangeTransport + Send + Sync>,
    )
    .unwrap();
    let inst3 = host.spawn_abi_app(s3, desktop_wasm, 160, 100).unwrap();
    let _ = host
        .step_interactive_session(s3, inst3, surf3, 16, 16)
        .unwrap();
    gate3.wait_entered(1);
    assert!(host.remove_blocks());
    assert_eq!(host.blocks_async_stats(), Err(BlockError::Unavailable));
    gate3.release();
    thread::sleep(Duration::from_millis(30));

    let inst_sa = host.spawn_abi_app(s3, desktop_wasm, 160, 100).unwrap();
    let rep_sa = host
        .step_interactive_session(s3, inst_sa, surf3, 16, 32)
        .unwrap();
    assert!(rep_sa.presented.is_some());
    assert_eq!(
        host.surface_pixel(s3, surf3, 4, 4),
        Ok(Some(ColorRgba::new(40, 170, 180, 255)))
    );
}
