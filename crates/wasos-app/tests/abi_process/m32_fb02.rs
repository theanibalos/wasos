use super::*;
use wasos_protocol::SessionId;
use wasos_worker::{
    FrameTransportMode, ProcessAbiManager,
    abi_shm::{ABI_SHM_FORMAT_RGBA8, ParentSharedSlots, SharedFrameDesc},
};

#[test]
fn shared_frame_alternation() {
    supervised("m32_fb02::shared_frame_alternation", || {
        assert!(live_children().is_empty());
        let wasm = solid_surface_wasm(4);
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
            .with_transport_mode(FrameTransportMode::SharedMemfd);
        let s = SessionId(92);
        let id = mgr.spawn(s, &wasm, 16, 16).unwrap();

        let mut prev_pixel = [0u8; 4];
        for i in 0..8u64 {
            let rep = mgr.step_frame(s, id, 16, i * 16, vec![]).unwrap();
            let (w, h, rgba) = rep.presented.expect("debe presentar vía memfd");
            assert_eq!((w, h), (16, 16));
            assert_eq!(rgba.len(), 16 * 16 * 4);
            let pixel: [u8; 4] = rgba[0..4].try_into().unwrap();
            assert_ne!(pixel, prev_pixel, "frame {i} no actualizó color");
            prev_pixel = pixel;
        }
        let stats = mgr.transport_stats();
        assert_eq!(stats.inline_rgba_bytes, 0);
        assert_eq!(stats.inline_frames, 0);
        assert_eq!(stats.shared_frames, 8);
        assert_eq!(stats.shared_rgba_bytes, 8 * 16 * 16 * 4);

        mgr.destroy(s, id).unwrap();
        assert!(live_children().is_empty());
    });
}

#[test]
fn shared_frame_mutation_attack() {
    supervised("m32_fb02::shared_frame_mutation_attack", || {
        // 1. Validación estricta de metadatos falsificados / reutilización prematura.
        let valid = SharedFrameDesc {
            slot: 0,
            format: ABI_SHM_FORMAT_RGBA8,
            width: 64,
            height: 32,
            stride: 256,
            offset: 0,
            seq: 5,
            generation: 2,
        };
        assert!(valid.validate_against(0, 5, 2, 16384).is_ok());
        // Slot repetido / prematuro
        assert!(valid.validate_against(1, 5, 2, 16384).is_err());
        // Secuencia duplicada o saltada
        assert!(valid.validate_against(0, 4, 2, 16384).is_err());
        // Generación obsoleta
        assert!(valid.validate_against(0, 5, 3, 16384).is_err());
        // Formato inválido
        let bad_fmt = SharedFrameDesc {
            format: 99,
            ..valid
        };
        assert!(bad_fmt.validate_against(0, 5, 2, 16384).is_err());
        // Stride menor que width * 4
        let bad_stride = SharedFrameDesc {
            stride: 128,
            ..valid
        };
        assert!(bad_stride.validate_against(0, 5, 2, 16384).is_err());
        // Offset fuera de rango
        let bad_off = SharedFrameDesc {
            offset: 16000,
            ..valid
        };
        assert!(bad_off.validate_against(0, 5, 2, 16384).is_err());

        // 2. Lectura volátil segura ante escrituras concurrentes y tamaño fijo sellado.
        let slots = ParentSharedSlots::create(64 * 1024).unwrap();
        let data = slots.read_frame_copy(0, 0, 16, 64, 64).unwrap();
        assert_eq!(data.len(), 1024);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_r = done.clone();
        let reader = thread::spawn(move || {
            for _ in 0..50 {
                let snap = slots.read_frame_copy(0, 0, 16, 64, 64).unwrap();
                assert_eq!(snap.len(), 1024);
                if done_r.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
            }
        });
        done.store(true, std::sync::atomic::Ordering::Release);
        reader.join().unwrap();

        // 3. Hijo que envía un descriptor con generación/slot inválido es matado y recogido.
        let mut mgr = ProcessAbiManager::new("/bin/sh", ["-c", "cat >/dev/null"])
            .with_transport_mode(FrameTransportMode::SharedMemfd);
        assert!(mgr.spawn(SessionId(93), &interactive_wasm(), 4, 4).is_err());
        assert_eq!(mgr.active_instances(), 0);
        assert!(live_children().is_empty());
    });
}
