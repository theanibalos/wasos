use wasos_protocol::AbiError;

#[cfg(feature = "abi")]
const MINIMAL_V0_WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
    0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f, 0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, // types
    0x03, 0x03, 0x02, 0x00, 0x01, // funcs
    0x05, 0x03, 0x01, 0x00, 0x01, // memory (1 page)
    0x07, 0x25, 0x03, // exports
    0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, // memory
    0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00,
    0x00, // wasos_init
    0x0b, b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00,
    0x01, // wasos_frame
    0x0a, 0x07, 0x02, 0x02, 0x00, 0x0b, 0x02, 0x00, 0x0b, // code
];

#[cfg(feature = "abi")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn abi_feature() {
    #[cfg(not(feature = "abi"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&15));
        assert_eq!(host.abi_stats(), Err(AbiError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.abi_session_instances(s.id()),
            Err(AbiError::Unavailable)
        );
    }

    #[cfg(feature = "abi")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("abi", "WasOS: 1 providers\nprovider 15\n"),
            ("alpha,abi", "WasOS: 2 providers\nprovider 1\nprovider 15\n"),
            ("beta,abi", "WasOS: 2 providers\nprovider 2\nprovider 15\n"),
            (
                "alpha,beta,abi",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 15\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }

        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs",
            feature = "net",
            feature = "https",
            feature = "nav",
            feature = "cache",
            feature = "blocks"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav,cache,blocks,abi"
                ),
                "WasOS: 14 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\nprovider 13\nprovider 14\nprovider 15\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.abi_stats(), Err(AbiError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&15));
        assert!(host.install_abi().is_err());

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        let inst = host.spawn_abi_app(s1_id, MINIMAL_V0_WASM, 32, 32).unwrap();
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );
        assert_eq!(host.abi_session_instances(s1_id), Ok(1));
        assert!(host.step_abi_app(s1_id, inst, 16, 1, Vec::new()).is_ok());

        drop(s1);
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 0
            })
        );
        assert_eq!(host.abi_session_instances(s1_id), Ok(0));
        assert_eq!(
            host.spawn_abi_app(s1_id, MINIMAL_V0_WASM, 32, 32),
            Err(AbiError::WrongOwner)
        );
    }
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod interactive_suite {
    use std::path::Path;
    use wasos_protocol::{
        AbiError, ColorRgba, InputEvent, KeyAction, PointerAction, Rect, SurfaceError,
        VerifiedOrigin,
    };

    fn wasm_fixture(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{name}.wasm"));
        std::fs::read(path).unwrap()
    }

    pub fn run_interactive_app() {
        let host = wasos_app::boot().unwrap();
        let app_bytes = include_bytes!("../../../www/cursor.wasm").as_slice();

        let tab_a = host
            .open_tab(VerifiedOrigin::https("app-a.example", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();

        assert_eq!(
            host.create_tab_surface(tab_a, Rect::new(0, 0, 32, 32).unwrap()),
            Err(SurfaceError::ChromeOverlap)
        );
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("app-b.example", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();

        let inst_a = host.spawn_abi_app(s_a, app_bytes, 32, 32).unwrap();
        let inst_b = host.spawn_abi_app(s_b, app_bytes, 32, 32).unwrap();

        host.activate_tab(tab_a).unwrap();
        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        host.dispatch_input(InputEvent::key(4, KeyAction::Down).unwrap())
            .unwrap();

        let rep_a = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 100)
            .unwrap();
        assert_eq!(rep_a.events_consumed, 2);
        let rep_b = host
            .step_interactive_session(s_b, inst_b, surf_b, 16, 100)
            .unwrap();
        assert_eq!(rep_b.events_consumed, 0);

        let bg = ColorRgba::new(16, 24, 32, 255);
        let green = ColorRgba::new(0, 255, 80, 255);
        let yellow = ColorRgba::new(255, 220, 0, 255);

        assert_eq!(host.surface_pixel(s_a, surf_a, 4, 4), Ok(Some(bg)));
        assert_eq!(host.surface_pixel(s_a, surf_a, 6, 6), Ok(Some(green)));
        assert_eq!(host.surface_pixel(s_b, surf_b, 4, 4), Ok(Some(green)));

        host.dispatch_input(InputEvent::pointer(18, 12, PointerAction::Down))
            .unwrap();
        let rep_a2 = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 116)
            .unwrap();
        assert_eq!(rep_a2.events_consumed, 1);
        assert_eq!(host.surface_pixel(s_a, surf_a, 18, 12), Ok(Some(yellow)));

        assert_eq!(host.close_tab(tab_a), Ok(true));
        assert_eq!(host.abi_session_instances(s_a), Ok(0));
        assert_eq!(host.abi_session_instances(s_b), Ok(1));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );
        assert!(
            host.step_interactive_session(s_b, inst_b, surf_b, 16, 132)
                .is_ok()
        );
        assert_eq!(host.surface_pixel(s_b, surf_b, 4, 4), Ok(Some(green)));
    }

    pub fn run_sandbox_attack() {
        let host = wasos_app::boot().unwrap();
        let healthy = include_bytes!("../../../www/cursor.wasm").as_slice();
        let oob = wasm_fixture("abi_oob");
        let loop_wasm = wasm_fixture("abi_loop");
        let import_wasm = wasm_fixture("import");
        let answer_wasm = wasm_fixture("answer");

        let tab_ok = host
            .open_tab(VerifiedOrigin::https("good.example", None).unwrap())
            .unwrap();
        let s_ok = host.tab_session(tab_ok).unwrap();
        let surf_ok = host
            .create_tab_surface(tab_ok, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();

        let tab_bad = host
            .open_tab(VerifiedOrigin::https("bad.example", None).unwrap())
            .unwrap();
        let s_bad = host.tab_session(tab_bad).unwrap();
        let surf_bad = host
            .create_tab_surface(tab_bad, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();

        assert_eq!(
            host.spawn_abi_app(s_bad, &import_wasm, 32, 32),
            Err(AbiError::ForbiddenImport)
        );
        assert_eq!(
            host.spawn_abi_app(s_bad, &answer_wasm, 32, 32),
            Err(AbiError::MissingExport)
        );

        let inst_ok = host.spawn_abi_app(s_ok, healthy, 32, 32).unwrap();
        let inst_oob = host.spawn_abi_app(s_bad, &oob, 32, 32).unwrap();
        let inst_loop = host.spawn_abi_app(s_bad, &loop_wasm, 32, 32).unwrap();

        host.activate_tab(tab_bad).unwrap();
        host.dispatch_input(InputEvent::key(1, KeyAction::Down).unwrap())
            .unwrap();
        let oob_rep = host
            .step_interactive_session(s_bad, inst_oob, surf_bad, 16, 10)
            .unwrap();
        assert_eq!(oob_rep.presented, None);
        assert_eq!(oob_rep.events_consumed, 0);

        assert_eq!(
            host.step_interactive_session(s_bad, inst_loop, surf_bad, 16, 20),
            Err(AbiError::Timeout)
        );

        host.activate_tab(tab_ok).unwrap();
        host.enter_host_dialog().unwrap();
        assert!(
            host.dispatch_input(InputEvent::key(99, KeyAction::Down).unwrap())
                .is_err()
        );
        let dialog_rep = host
            .step_interactive_session(s_ok, inst_ok, surf_ok, 16, 30)
            .unwrap();
        assert_eq!(dialog_rep.events_consumed, 0);
        assert_eq!(
            host.surface_pixel(s_ok, surf_ok, 4, 4),
            Ok(Some(ColorRgba::new(0, 255, 80, 255)))
        );

        assert_eq!(
            host.step_abi_app(s_bad, inst_ok, 16, 40, Vec::new()),
            Err(AbiError::WrongOwner)
        );
        assert_eq!(
            host.destroy_abi_app(s_bad, inst_ok),
            Err(AbiError::WrongOwner)
        );
    }
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn interactive_app() {
    interactive_suite::run_interactive_app();
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn abi_sandbox_attack() {
    interactive_suite::run_sandbox_attack();
}

#[cfg(feature = "abi")]
mod abi04_tests {
    use super::MINIMAL_V0_WASM;
    use wasos_protocol::{ABI_MAX_MEMORY_BYTES, ABI_MAX_MODULE_BYTES, AbiError, AbiLimits};

    fn push_leb_u32(out: &mut Vec<u8>, mut val: usize) {
        loop {
            let mut byte = (val & 0x7f) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    fn padded_wasm(base: &[u8], target_len: usize) -> Vec<u8> {
        let mut out = base.to_vec();
        let name = b"pad";
        // Custom section id=0, payload = name_len(1) + name + padding bytes
        let mut payload_len = 1 + name.len();
        let extra = target_len.saturating_sub(out.len() + 1 + 4 + payload_len);
        payload_len += extra;
        out.push(0);
        push_leb_u32(&mut out, payload_len);
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        out.resize(out.len() + extra, 0x41);
        out
    }

    fn grow_memory_wasm(grow_pages: u32, check_offset: u32) -> Vec<u8> {
        let src = format!(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32)
                    (if (i32.eq (memory.grow (i32.const {grow_pages})) (i32.const -1))
                        (then (unreachable)))
                    (i32.store (i32.const {check_offset}) (i32.const 0x12345678)))
                (func (export "wasos_frame") (param i32)
                    (if (i32.ne (i32.load (i32.const {check_offset})) (i32.const 0x12345678))
                        (then (unreachable))))
            )"#
        );
        wat::parse_str(&src).unwrap()
    }

    fn infinite_loop_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (loop $l (br $l)))
            )"#,
        )
        .unwrap()
    }

    #[test]
    fn abi_heavy_profile_limits() {
        let large_mod = padded_wasm(MINIMAL_V0_WASM, 9 * 1024 * 1024);
        let mem_mod = grow_memory_wasm(1100, 68 * 1024 * 1024);

        // Perfil moderno por defecto (8 MiB .wasm / 64 MiB RAM) rechaza módulo > 8 MiB y crecimiento > 64 MiB.
        let default_host = wasos_app::Host::default();
        default_host.install_abi().unwrap();
        let s_def = default_host.open_session().unwrap();
        assert_eq!(
            default_host.spawn_abi_app(s_def.id(), &large_mod, 64, 64),
            Err(AbiError::InvalidModule)
        );
        assert_eq!(
            default_host.spawn_abi_app(s_def.id(), &mem_mod, 64, 64),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(default_host.abi_stats().unwrap().active_instances, 0);

        // Perfil pesado asignado por el host admite ambos y libera memoria al cerrar.
        let heavy = AbiLimits::heavy_app_profile();
        let host = wasos_app::Host::default();
        host.install_abi_with_limits(heavy).unwrap();
        assert_eq!(host.abi_limits().unwrap(), heavy);
        #[cfg(feature = "gpu")]
        host.install_gpu_with_limits(wasos_protocol::GpuLimits::heavy_app_profile())
            .unwrap();

        let s = host.open_session().unwrap();
        let inst_large = host.spawn_abi_app(s.id(), &large_mod, 64, 64).unwrap();
        host.step_abi_app(s.id(), inst_large, 16, 1, Vec::new())
            .unwrap();

        let inst_mem = host.spawn_abi_app(s.id(), &mem_mod, 64, 64).unwrap();
        host.step_abi_app(s.id(), inst_mem, 16, 2, Vec::new())
            .unwrap();

        assert_eq!(host.abi_stats().unwrap().active_instances, 2);
        host.destroy_abi_app(s.id(), inst_large).unwrap();
        drop(s);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
        #[cfg(feature = "gpu")]
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn abi_heavy_profile_escape_attack() {
        let custom = AbiLimits::new(4, 12 * 1024 * 1024, 500_000, 500_000, 64, 64, 256, 8)
            .unwrap()
            .with_max_module_bytes(2 * 1024 * 1024)
            .unwrap();
        assert_eq!(
            AbiLimits::new(1, ABI_MAX_MEMORY_BYTES + 1, 100, 100, 64, 64, 64, 1),
            Err(AbiError::InvalidLimits)
        );
        assert_eq!(
            custom.with_max_module_bytes(ABI_MAX_MODULE_BYTES + 1),
            Err(AbiError::InvalidLimits)
        );

        let host = wasos_app::Host::default();
        host.install_abi_with_limits(custom).unwrap();
        let attacker = host.open_session().unwrap();
        let victim = host.open_session().unwrap();

        let inst_ok = host
            .spawn_abi_app(victim.id(), MINIMAL_V0_WASM, 64, 64)
            .unwrap();
        host.step_abi_app(victim.id(), inst_ok, 16, 1, Vec::new())
            .unwrap();

        // Ataque 1: módulo > 2 MiB rechazado.
        let oversize = padded_wasm(MINIMAL_V0_WASM, 2 * 1024 * 1024 + 64);
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &oversize, 64, 64),
            Err(AbiError::InvalidModule)
        );

        // Ataque 2: crecimiento a 16 MiB (> 12 MiB) bloqueado.
        let over_mem = grow_memory_wasm(255, 64);
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &over_mem, 64, 64),
            Err(AbiError::ExecutionFailed)
        );

        // Ataque 3: bucle infinito cortado por epoch/timeout.
        let loop_mod = infinite_loop_wasm();
        let inst_loop = host
            .spawn_abi_app(attacker.id(), &loop_mod, 64, 64)
            .unwrap();
        assert_eq!(
            host.step_abi_app(attacker.id(), inst_loop, 16, 2, Vec::new()),
            Err(AbiError::Timeout)
        );

        // La pestaña vecina sigue intacta y al cerrar se libera todo.
        host.step_abi_app(victim.id(), inst_ok, 16, 3, Vec::new())
            .unwrap();
        drop(attacker);
        drop(victim);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }
}

#[cfg(feature = "abi")]
mod rt01_suite {
    use wasos_protocol::{AbiError, AbiLimits};

    fn simd_heavy_frame_wasm(iterations: u32) -> Vec<u8> {
        // 64 páginas = 4 MiB de memoria lineal (comprueba lazy COW en RT01).
        // Cada iteración ejecuta operaciones SIMD 128-bit y bucle > 20M de fuel.
        wat::parse_str(format!(
            r#"(module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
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

    #[test]
    fn abi_epoch_simd_heavy_frame_completes() {
        let iterations: u32 = 5_000_000;
        let wasm = simd_heavy_frame_wasm(iterations);
        let host = wasos_app::Host::default();
        host.install_abi_with_limits(AbiLimits::default()).unwrap();
        let s = host.open_session().unwrap();
        let inst = host.spawn_abi_app(s.id(), &wasm, 1, 1).unwrap();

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

        // Espera breve en reposo: el siguiente frame sigue completando limpio sin interrupción espúrea.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let rep2 = host.step_abi_app(s.id(), inst, 16, 81, Vec::new()).unwrap();
        assert_eq!(rep2.presented.unwrap().2, px);
        assert_eq!(host.destroy_abi_app(s.id(), inst), Ok(()));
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

    fn frame_hang_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) (loop br 0)))"#,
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
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "\10\c0\40\ff")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))"#,
        )
        .unwrap()
    }

    #[test]
    fn abi_epoch_infinite_loop_and_init_hang_attack() {
        let limits = AbiLimits::default().with_timeouts(200, 100).unwrap();
        let host = wasos_app::Host::default();
        host.install_abi_with_limits(limits).unwrap();
        let attacker = host.open_session().unwrap();
        let victim = host.open_session().unwrap();

        let ok = host
            .spawn_abi_app(victim.id(), &healthy_pixel_wasm(), 1, 1)
            .unwrap();

        // Ataque A: bucle infinito en wasos_init.
        let t0 = std::time::Instant::now();
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &init_hang_wasm(), 1, 1),
            Err(AbiError::Timeout)
        );
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(2),
            "init hang excedió el plazo: {:?}",
            t0.elapsed()
        );
        assert_eq!(host.abi_session_instances(attacker.id()), Ok(0));

        // Ataque B: bucle infinito en (start ...).
        let t1 = std::time::Instant::now();
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &start_hang_wasm(), 1, 1),
            Err(AbiError::Timeout)
        );
        assert!(t1.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(host.abi_session_instances(attacker.id()), Ok(0));

        // Ataque C: bucle infinito en wasos_frame.
        let inst_hang = host
            .spawn_abi_app(attacker.id(), &frame_hang_wasm(), 1, 1)
            .unwrap();
        let t2 = std::time::Instant::now();
        assert_eq!(
            host.step_abi_app(attacker.id(), inst_hang, 16, 1, Vec::new()),
            Err(AbiError::Timeout)
        );
        assert!(t2.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(host.destroy_abi_app(attacker.id(), inst_hang), Ok(()));

        // La pestaña vecina sana sigue intacta.
        let rep = host
            .step_abi_app(victim.id(), ok, 16, 2, Vec::new())
            .unwrap();
        assert_eq!(rep.presented.unwrap().2, vec![0x10, 0xc0, 0x40, 0xff]);
        drop(attacker);
        drop(victim);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }
}

#[cfg(feature = "abi")]
mod rt02_suite {
    use super::MINIMAL_V0_WASM;
    use wasos_protocol::{
        ABI_DEFAULT_MAX_INSTANCES, ABI_DEFAULT_MEMORY_BYTES, ABI_DEFAULT_MODULE_BYTES,
        ABI_HEAVY_MEMORY_BYTES, ABI_MAX_MEMORY_BYTES, ABI_MAX_MODULE_BYTES, AbiError, AbiLimits,
        MultiTabMemoryBudget, TabId,
    };

    fn push_leb_u32(out: &mut Vec<u8>, mut val: usize) {
        loop {
            let mut byte = (val & 0x7f) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    fn padded_wasm(base: &[u8], target_len: usize) -> Vec<u8> {
        let mut out = base.to_vec();
        let name = b"pad";
        let mut payload_len = 1 + name.len();
        let extra = target_len.saturating_sub(out.len() + 1 + 4 + payload_len);
        payload_len += extra;
        out.push(0);
        push_leb_u32(&mut out, payload_len);
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        out.resize(out.len() + extra, 0x41);
        out
    }

    fn grow_memory_wasm(grow_pages: u32, check_offset: u32) -> Vec<u8> {
        let src = format!(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32)
                    (if (i32.eq (memory.grow (i32.const {grow_pages})) (i32.const -1))
                        (then (unreachable)))
                    (i32.store (i32.const {check_offset}) (i32.const 0x52543032)))
                (func (export "wasos_frame") (param i32)
                    (if (i32.ne (i32.load (i32.const {check_offset})) (i32.const 0x52543032))
                        (then (unreachable))))
            )"#
        );
        wat::parse_str(&src).unwrap()
    }

    #[test]
    fn abi_modern_defaults_and_heavy_profile_consent() {
        let defaults = AbiLimits::default();
        assert_eq!(defaults.max_instances, ABI_DEFAULT_MAX_INSTANCES);
        assert_eq!(defaults.max_instances, 32);
        assert_eq!(defaults.max_memory_bytes, ABI_DEFAULT_MEMORY_BYTES);
        assert_eq!(defaults.max_memory_bytes, 64 * 1024 * 1024);
        assert_eq!(defaults.max_module_bytes, ABI_DEFAULT_MODULE_BYTES);
        assert_eq!(defaults.max_module_bytes, 8 * 1024 * 1024);

        let host = wasos_app::Host::default();
        host.install_abi().unwrap();
        let s = host.open_session().unwrap();

        // Defaults modernos: módulo de 2 MiB y crecimiento a 32 MiB corren sin consentimiento extra.
        let mod_2m = padded_wasm(MINIMAL_V0_WASM, 2 * 1024 * 1024);
        let inst_mod = host.spawn_abi_app(s.id(), &mod_2m, 16, 16).unwrap();
        host.step_abi_app(s.id(), inst_mod, 16, 1, Vec::new())
            .unwrap();

        let mem_32m = grow_memory_wasm(511, 20 * 1024 * 1024);
        let inst_mem = host.spawn_abi_app(s.id(), &mem_32m, 16, 16).unwrap();
        host.step_abi_app(s.id(), inst_mem, 16, 2, Vec::new())
            .unwrap();

        // Consentimiento explícito del host habilita perfil pesado (256 MiB RAM, 32 MiB .wasm).
        let heavy_mod = padded_wasm(MINIMAL_V0_WASM, 9 * 1024 * 1024);
        let heavy_mem = grow_memory_wasm(1280, 72 * 1024 * 1024);
        assert_eq!(
            host.spawn_abi_app(s.id(), &heavy_mod, 16, 16),
            Err(AbiError::InvalidModule)
        );
        assert_eq!(
            host.spawn_abi_app(s.id(), &heavy_mem, 16, 16),
            Err(AbiError::ExecutionFailed)
        );

        let granted = host.grant_session_heavy_profile(s.id(), None).unwrap();
        assert_eq!(granted.max_memory_bytes, ABI_HEAVY_MEMORY_BYTES);
        assert_eq!(granted.max_module_bytes, ABI_MAX_MODULE_BYTES);
        let inst_hm = host.spawn_abi_app(s.id(), &heavy_mod, 16, 16).unwrap();
        host.step_abi_app(s.id(), inst_hm, 16, 3, Vec::new())
            .unwrap();
        let inst_hr = host.spawn_abi_app(s.id(), &heavy_mem, 16, 16).unwrap();
        host.step_abi_app(s.id(), inst_hr, 16, 4, Vec::new())
            .unwrap();

        // También admite escalado hasta 1 GiB explícitamente solicitado por el host.
        let one_gib = host
            .grant_session_heavy_profile(s.id(), Some(ABI_MAX_MEMORY_BYTES))
            .unwrap();
        assert_eq!(one_gib.max_memory_bytes, ABI_MAX_MEMORY_BYTES);

        host.destroy_abi_app(s.id(), inst_mod).unwrap();
        host.destroy_abi_app(s.id(), inst_mem).unwrap();
        host.destroy_abi_app(s.id(), inst_hm).unwrap();
        host.destroy_abi_app(s.id(), inst_hr).unwrap();
        drop(s);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }

    #[test]
    fn abi_multi_tab_memory_exhaustion_and_unconsented_escalation_attack() {
        let host = wasos_app::Host::default();
        host.install_abi().unwrap();
        let consented = host.open_session().unwrap();
        let attacker = host.open_session().unwrap();

        let _ = host
            .grant_session_heavy_profile(consented.id(), None)
            .unwrap();

        // Ataque 1: sesión ajena sin consentimiento no hereda perfil pesado.
        let heavy_mod = padded_wasm(MINIMAL_V0_WASM, 9 * 1024 * 1024);
        let heavy_mem = grow_memory_wasm(1280, 72 * 1024 * 1024);
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &heavy_mod, 16, 16),
            Err(AbiError::InvalidModule)
        );
        assert_eq!(
            host.spawn_abi_app(attacker.id(), &heavy_mem, 16, 16),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(
            host.session_abi_limits(attacker.id())
                .unwrap()
                .max_memory_bytes,
            ABI_DEFAULT_MEMORY_BYTES
        );

        // Ataque 2: escalar por encima de 1 GiB o sobre sesión inexistente falla cerrado.
        assert_eq!(
            host.grant_session_heavy_profile(attacker.id(), Some(ABI_MAX_MEMORY_BYTES + 1)),
            Err(AbiError::InvalidLimits)
        );
        assert_eq!(
            host.grant_session_heavy_profile(wasos_protocol::SessionId(999_999), None),
            Err(AbiError::WrongOwner)
        );

        // Ataque 3: presupuesto global multi-pestaña respeta pestaña activa y [FONDO].
        let mut budget = MultiTabMemoryBudget::new(192, 96).unwrap();
        let t_active = TabId(1);
        let t_pinned = TabId(2);
        let t_old = TabId(3);
        let t_mid = TabId(4);
        budget.record(t_old, 64, 32);
        budget.record(t_pinned, 64, 32);
        budget.record(t_mid, 32, 16);
        budget.record(t_active, 32, 16);
        budget.touch(t_active);

        let victims = budget
            .plan_evictions(Some(t_active), |id| id == t_pinned, 64, 16)
            .unwrap();
        assert_eq!(victims, vec![t_old]);
        assert!(!victims.contains(&t_active));
        assert!(!victims.contains(&t_pinned));

        // Si activa + [FONDO] ocupan todo el presupuesto, no desaloja a ninguna.
        let mut tight = MultiTabMemoryBudget::new(128, 64).unwrap();
        tight.record(t_active, 64, 32);
        tight.record(t_pinned, 64, 32);
        assert_eq!(
            tight.plan_evictions(Some(t_active), |id| id == t_pinned, 64, 0),
            Err(AbiError::InstanceLimitExceeded)
        );

        drop(consented);
        drop(attacker);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod sdk01_m45_tests {
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use wasos_protocol::{
        ABI_DEFAULT_MAX_INSTANCES, ABI_DEFAULT_MEMORY_BYTES, AbiError, AbiLimits, ColorRgba,
        InputEvent, KeyAction, Rect, VerifiedOrigin,
    };

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
    }

    fn build_template_alloc_wasm() -> &'static [u8] {
        static WASM_BYTES: OnceLock<Vec<u8>> = OnceLock::new();
        WASM_BYTES
            .get_or_init(|| {
                let root = repo_root();
                let manifest = root.join("sdk/Cargo.toml");
                let target_dir = root.join("target/sdk-test");
                let output = std::process::Command::new(env!("CARGO"))
                    .args([
                        "build",
                        "--manifest-path",
                        manifest.to_str().unwrap(),
                        "-p",
                        "wasos-template-alloc",
                        "--target",
                        "wasm32-unknown-unknown",
                        "--release",
                        "--locked",
                        "--offline",
                        "--target-dir",
                        target_dir.to_str().unwrap(),
                    ])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "falló compilación de wasos-template-alloc:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let wasm_path =
                    target_dir.join("wasm32-unknown-unknown/release/wasos_template_alloc.wasm");
                std::fs::read(wasm_path).unwrap()
            })
            .as_slice()
    }

    fn read_uleb128(bytes: &[u8], pos: &mut usize) -> usize {
        let mut result = 0usize;
        let mut shift = 0u32;
        loop {
            let b = bytes[*pos];
            *pos += 1;
            result |= ((b & 0x7f) as usize) << shift;
            if (b & 0x80) == 0 {
                return result;
            }
            shift += 7;
        }
    }

    fn parse_wasm_import_modules(wasm: &[u8]) -> Vec<String> {
        assert!(wasm.starts_with(b"\0asm\x01\0\0\0"));
        let mut pos = 8;
        let mut modules = Vec::new();
        while pos < wasm.len() {
            let section_id = wasm[pos];
            pos += 1;
            let section_len = read_uleb128(wasm, &mut pos);
            let section_end = pos + section_len;
            if section_id == 2 {
                let count = read_uleb128(wasm, &mut pos);
                for _ in 0..count {
                    let mod_len = read_uleb128(wasm, &mut pos);
                    let module = std::str::from_utf8(&wasm[pos..pos + mod_len])
                        .unwrap()
                        .to_string();
                    pos += mod_len;
                    let name_len = read_uleb128(wasm, &mut pos);
                    pos += name_len;
                    let kind = wasm[pos];
                    pos += 1;
                    match kind {
                        0x00 => {
                            let _ = read_uleb128(wasm, &mut pos);
                        }
                        0x01 => {
                            pos += 1;
                            let flags = read_uleb128(wasm, &mut pos);
                            let _ = read_uleb128(wasm, &mut pos);
                            if flags & 1 != 0 {
                                let _ = read_uleb128(wasm, &mut pos);
                            }
                        }
                        0x02 => {
                            let flags = read_uleb128(wasm, &mut pos);
                            let _ = read_uleb128(wasm, &mut pos);
                            if flags & 1 != 0 {
                                let _ = read_uleb128(wasm, &mut pos);
                            }
                        }
                        0x03 => {
                            pos += 2;
                        }
                        _ => panic!("tipo de import inesperado: {kind}"),
                    }
                    modules.push(module);
                }
            }
            pos = section_end;
        }
        modules
    }

    fn runaway_alloc_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"
            (module
              (memory (export "memory") 1)
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (loop $grow
                  (if (i32.eq (memory.grow (i32.const 16)) (i32.const -1))
                    (then (unreachable))
                  )
                  (br $grow)
                )
              )
            )
            "#,
        )
        .unwrap()
    }

    #[test]
    fn sdk_alloc_and_fast_canvas_smoke() {
        // 1. La app plantilla con alloc no usa unsafe ni extern "C" en su código.
        let src_path = repo_root().join("sdk/template-alloc/src/lib.rs");
        let src = std::fs::read_to_string(src_path).unwrap();
        let code: String = src
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("unsafe"),
            "template-alloc no debe usar unsafe"
        );
        assert!(
            !code.contains("extern \"C\""),
            "template-alloc no debe usar extern \"C\""
        );

        // 2. Solo importa símbolos de wasos_v1 (cero WASI, cero env).
        let wasm = build_template_alloc_wasm();
        assert!(
            wasm.len() < ABI_DEFAULT_MEMORY_BYTES,
            "template-alloc debe ser compacto: {} B",
            wasm.len()
        );
        let imports = parse_wasm_import_modules(wasm);
        assert!(!imports.is_empty());
        for m in &imports {
            assert_eq!(m, "wasos_v1", "import prohibido detectado: {m}");
        }

        // 3. Ejecución en Host con Canvas rápido (scroll_y / copy_within) y alloc.
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("alloc-smoke.example", None).unwrap())
            .unwrap();
        let s = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 320, 200).unwrap())
            .unwrap();
        let inst = host.spawn_abi_app(s, wasm, 320, 200).unwrap();

        let bg = ColorRgba::new(18, 22, 30, 255);
        let band = ColorRgba::new(40, 200, 120, 255);

        // Frame 1: banda verde arriba (y = 0..8), fondo oscuro abajo.
        host.step_interactive_session(s, inst, surf, 16, 100)
            .unwrap();
        assert_eq!(host.surface_pixel(s, surf, 2, 2), Ok(Some(band)));
        assert_eq!(host.surface_pixel(s, surf, 2, 20), Ok(Some(bg)));

        // Frame 2: KeyDown(4) ejecuta scroll_y(+4) vía copy_within.
        host.activate_tab(tab).unwrap();
        host.dispatch_input(InputEvent::key(4, KeyAction::Down).unwrap())
            .unwrap();
        host.step_interactive_session(s, inst, surf, 16, 116)
            .unwrap();
        assert_eq!(host.surface_pixel(s, surf, 2, 2), Ok(Some(bg)));
        assert_eq!(host.surface_pixel(s, surf, 2, 6), Ok(Some(band)));
        assert_eq!(host.surface_pixel(s, surf, 2, 10), Ok(Some(band)));

        // Varios frames extra para comprobar reutilización del heap sin OOM.
        for t in 0..10u64 {
            host.step_interactive_session(s, inst, surf, 16, 132 + t * 16)
                .unwrap();
        }
        assert_eq!(host.surface_pixel(s, surf, 2, 6), Ok(Some(band)));

        assert_eq!(host.close_tab(tab), Ok(true));
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }

    #[test]
    fn sdk_forbidden_imports_and_oom_containment_attack() {
        let host = wasos_app::Host::default();
        host.install_abi().unwrap();
        let s = host.open_session().unwrap();

        // 1. Imports WASI, env y wasm-bindgen rechazados antes de wasos_init.
        for (module, name, sig) in [
            (
                "wasi_snapshot_preview1",
                "fd_write",
                "(param i32 i32 i32 i32) (result i32)",
            ),
            ("wasi_snapshot_preview1", "proc_exit", "(param i32)"),
            ("env", "malloc", "(param i32) (result i32)"),
            ("wbg", "__wbindgen_throw", "(param i32 i32)"),
        ] {
            let wasm = wat::parse_str(format!(
                r#"
                (module
                  (import "{module}" "{name}" (func $bad {sig}))
                  (memory (export "memory") 1)
                  (func (export "wasos_init") (param i32 i32))
                  (func (export "wasos_frame") (param i32))
                )
                "#
            ))
            .unwrap();
            assert_eq!(
                host.spawn_abi_app(s.id(), &wasm, 32, 32),
                Err(AbiError::ForbiddenImport),
                "debe rechazar {module}::{name}"
            );
        }
        drop(s);

        // 2. Contención de alloc desbocado (memory.grow -> -1 -> unreachable) sin afectar otra pestaña.
        let limits = AbiLimits::default()
            .with_max_memory_bytes(4 * 1024 * 1024)
            .unwrap();
        assert_eq!(limits.max_instances, ABI_DEFAULT_MAX_INSTANCES);
        let limited_host = wasos_app::boot().unwrap();
        let oom_tab = limited_host
            .open_tab(VerifiedOrigin::https("oom-attack.example", None).unwrap())
            .unwrap();
        let oom_s = limited_host.tab_session(oom_tab).unwrap();
        let oom_surf = limited_host
            .create_tab_surface(oom_tab, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();
        let ok_tab = limited_host
            .open_tab(VerifiedOrigin::https("healthy-alloc.example", None).unwrap())
            .unwrap();
        let ok_s = limited_host.tab_session(ok_tab).unwrap();
        let ok_surf = limited_host
            .create_tab_surface(ok_tab, Rect::new(0, 48, 320, 200).unwrap())
            .unwrap();

        let mut oom_inst = Some(
            limited_host
                .spawn_abi_app(oom_s, &runaway_alloc_wasm(), 32, 32)
                .unwrap(),
        );
        let ok_inst = limited_host
            .spawn_abi_app(ok_s, build_template_alloc_wasm(), 320, 200)
            .unwrap();

        // Atacante intenta crecer memoria sin freno; queda contenido por cuota + trap.
        let err = limited_host
            .step_tab_frame_isolated(oom_s, &mut oom_inst, oom_surf, 16, 100, &[])
            .unwrap_err();
        assert!(
            matches!(err, AbiError::ExecutionFailed | AbiError::MemoryOutOfBounds),
            "error inesperado ante OOM: {err:?}"
        );
        assert!(oom_inst.is_none());
        assert_eq!(limited_host.abi_session_instances(oom_s), Ok(0));

        // La pestaña vecina sana sigue ejecutando y presentando normalmente.
        let band = ColorRgba::new(40, 200, 120, 255);
        limited_host
            .step_interactive_session(ok_s, ok_inst, ok_surf, 16, 116)
            .unwrap();
        assert_eq!(
            limited_host.surface_pixel(ok_s, ok_surf, 2, 2),
            Ok(Some(band))
        );

        assert_eq!(limited_host.close_tab(oom_tab), Ok(true));
        assert_eq!(limited_host.close_tab(ok_tab), Ok(true));
        assert_eq!(limited_host.abi_stats().unwrap().active_instances, 0);
    }
}
