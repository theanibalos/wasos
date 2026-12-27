use super::*;
use wasos_protocol::SessionId;
use wasos_worker::ProcessAbiManager;

fn simd_heavy_frame_wasm(iterations: u32) -> Vec<u8> {
    wat::parse_str(format!(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 64)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (local $i i32)
                    (local $acc v128)
                    (local $r i32)
                    (local.set $acc (v128.const i32x4 0 0 0 0))
                    (local.set $i (i32.const 0))
                    (loop $lp
                        (local.set $acc
                            (i32x4.add
                                (local.get $acc)
                                (v128.const i32x4 1 2 3 4)))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $lp (i32.lt_u (local.get $i) (i32.const {iterations}))))
                    (local.set $r (i32x4.extract_lane 0 (local.get $acc)))
                    (i32.store8 (i32.const 0) (i32.and (local.get $r) (i32.const 255)))
                    (i32.store8 (i32.const 1) (i32.and (i32x4.extract_lane 1 (local.get $acc)) (i32.const 255)))
                    (i32.store8 (i32.const 2) (i32.and (i32x4.extract_lane 2 (local.get $acc)) (i32.const 255)))
                    (i32.store8 (i32.const 3) (i32.const 255))
                    (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))"#
        ))
        .unwrap()
}

fn init_hang_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32) (loop br 0))
                (func (export "wasos_frame") (param i32)))"#,
    )
    .unwrap()
}

fn start_hang_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (memory (export "memory") 1)
                (func $s (loop br 0))
                (start $s)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
    )
    .unwrap()
}

fn healthy_pixel_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "\10\c0\40\ff")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))"#,
        )
        .unwrap()
}

#[test]
fn abi_epoch_simd_heavy_frame_completes() {
    supervised("rt01_process::abi_epoch_simd_heavy_frame_completes", || {
        assert!(live_children().is_empty());
        let iterations: u32 = 5_000_000;
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        let s = host.open_session().unwrap();
        let inst = host
            .spawn_abi_app(s.id(), &simd_heavy_frame_wasm(iterations), 1, 1)
            .unwrap();

        let rep = host.step_abi_app(s.id(), inst, 16, 1, Vec::new()).unwrap();
        let (w, h, px) = rep.presented.expect("debe presentar píxel");
        assert_eq!((w, h), (1, 1));
        assert_eq!(
            px,
            vec![
                (iterations & 255) as u8,
                (iterations.wrapping_mul(2) & 255) as u8,
                (iterations.wrapping_mul(3) & 255) as u8,
                255
            ]
        );

        std::thread::sleep(Duration::from_millis(80));
        let rep2 = host.step_abi_app(s.id(), inst, 16, 81, Vec::new()).unwrap();
        assert_eq!(rep2.presented.unwrap().2, px);
        assert_eq!(host.destroy_abi_app(s.id(), inst), Ok(()));
        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn abi_epoch_infinite_loop_and_init_hang_attack() {
    supervised(
        "rt01_process::abi_epoch_infinite_loop_and_init_hang_attack",
        || {
            assert!(live_children().is_empty());
            let limits = AbiLimits::default().with_timeouts(200, 100).unwrap();
            let mut mgr = ProcessAbiManager::with_limits(
                env!("CARGO_BIN_EXE_wasos-app"),
                ["--abi-child"],
                limits,
            )
            .unwrap()
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(2));

            let s_ok = SessionId(9001);
            let s_bad = SessionId(9002);
            let ok = mgr.spawn(s_ok, &healthy_pixel_wasm(), 1, 1).unwrap();

            // Ataque A: bucle infinito en wasos_init.
            let t0 = std::time::Instant::now();
            assert_eq!(
                mgr.spawn(s_bad, &init_hang_wasm(), 1, 1),
                Err(AbiError::Timeout)
            );
            assert!(t0.elapsed() < Duration::from_secs(2));
            assert_eq!(mgr.session_instances(s_bad), 0);

            // Ataque B: bucle infinito en (start ...).
            let t1 = std::time::Instant::now();
            assert_eq!(
                mgr.spawn(s_bad, &start_hang_wasm(), 1, 1),
                Err(AbiError::Timeout)
            );
            assert!(t1.elapsed() < Duration::from_secs(2));
            assert_eq!(mgr.session_instances(s_bad), 0);

            // Ataque C: bucle infinito en wasos_frame.
            let bad = mgr.spawn(s_bad, &loop_wasm(), 1, 1).unwrap();
            let pid_bad = mgr.child_pid(s_bad, bad).unwrap();
            let t2 = std::time::Instant::now();
            assert_eq!(
                mgr.step_frame(s_bad, bad, 16, 1, Vec::new()),
                Err(AbiError::Timeout)
            );
            assert!(t2.elapsed() < Duration::from_secs(2));
            assert_eq!(mgr.destroy(s_bad, bad), Ok(()));
            wait_no_pid(pid_bad);

            // La pestaña vecina sana sigue intacta.
            let rep = mgr.step_frame(s_ok, ok, 16, 2, Vec::new()).unwrap();
            assert_eq!(rep.presented.unwrap().2, vec![0x10, 0xc0, 0x40, 0xff]);
            assert_eq!(mgr.destroy(s_ok, ok), Ok(()));
            assert!(live_children().is_empty());
        },
    );
}
