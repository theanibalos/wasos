use super::*;
use wasos_protocol::SessionId;
use wasos_worker::{FrameTransportMode, MAX_ABI_IPC_BYTES, ProcessAbiManager};

#[test]
fn frame_transport_baseline() {
    supervised("m32_fb01::frame_transport_baseline", || {
        let wasm = solid_surface_wasm(80); // 5 MiB para cubrir 1280x720 (3.68 MiB)
        for (w, h) in [(640u32, 360u32), (1280u32, 720u32)] {
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
                .with_transport_mode(FrameTransportMode::InlinePipe);
            let s = SessionId(90);
            let id = mgr.spawn(s, &wasm, w, h).unwrap();
            let pid = mgr.child_pid(s, id).unwrap();

            for i in 0..3u64 {
                let _ = mgr.step_frame(s, id, 16, i * 16, vec![]).unwrap();
            }
            let before = mgr.transport_stats();
            let mut latencies = Vec::with_capacity(25);
            for i in 0..25u64 {
                let t0 = Instant::now();
                let rep = mgr.step_frame(s, id, 16, (i + 3) * 16, vec![]).unwrap();
                latencies.push(t0.elapsed().as_micros());
                assert_eq!(
                    rep.presented.as_ref().map(|(pw, ph, _)| (*pw, *ph)),
                    Some((w, h))
                );
            }
            let after = mgr.transport_stats();
            let bytes_delta = after.inline_rgba_bytes - before.inline_rgba_bytes;
            let expected = 25u64 * (w as u64) * (h as u64) * 4;
            assert_eq!(bytes_delta, expected);
            let p50 = percentile_us(&mut latencies, 50);
            let p95 = percentile_us(&mut latencies, 95);
            eprintln!(
                "FB01 baseline InlinePipe {w}x{h}: control_rgba_bytes={bytes_delta} p50={p50}us p95={p95}us parent_rss={}KiB child_rss={}KiB",
                proc_rss_kib(std::process::id()),
                proc_rss_kib(pid)
            );
            mgr.destroy(s, id).unwrap();
        }
        assert!(live_children().is_empty());
    });
}

#[test]
fn frame_oversize_rejected() {
    supervised("m32_fb01::frame_oversize_rejected", || {
        let mut hdr_bytes = [0u8; wasos_worker::abi_ipc::ABI_IPC_HEADER_BYTES];
        hdr_bytes[0..2].copy_from_slice(&wasos_worker::abi_ipc::ABI_IPC_VERSION.to_le_bytes());
        hdr_bytes[2] = 2; // BulkData
        hdr_bytes[3] = 2; // HostReply
        hdr_bytes[4..6].copy_from_slice(&wasos_worker::abi_ipc::OP_REP_FRAME_OK.to_le_bytes());
        hdr_bytes[8..16].copy_from_slice(&1u64.to_le_bytes());
        let huge = (MAX_ABI_IPC_BYTES as u32) + 1024;
        hdr_bytes[16..20].copy_from_slice(&huge.to_le_bytes());
        assert!(wasos_worker::abi_ipc::AbiRpcHeader::decode(&hdr_bytes).is_err());

        let limits = AbiLimits::default();
        // 2048x1080 RGBA = 8.847.360 bytes (> 8 MiB MAX_ABI_IPC_BYTES)
        let mut mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            limits,
        )
        .unwrap()
        .with_transport_mode(FrameTransportMode::InlinePipe);
        let s = SessionId(91);
        let wasm = solid_surface_wasm(140); // ~8.96 MiB para cubrir 2048x1080
        assert_eq!(
            mgr.spawn(s, &wasm, 2048, 1080),
            Err(AbiError::InvalidSurfaceDimensions)
        );
        assert!(live_children().is_empty());
    });
}
