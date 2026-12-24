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
            Err(AbiError::OutOfFuel)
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
        let large_mod = padded_wasm(MINIMAL_V0_WASM, 1_200_000);
        let mem_mod = grow_memory_wasm(199, 12 * 1024 * 1024);

        // Perfil conservador por defecto rechaza módulo > 1 MiB y crecimiento > 8 MiB.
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

        // Ataque 3: bucle infinito agotado por fuel.
        let loop_mod = infinite_loop_wasm();
        let inst_loop = host
            .spawn_abi_app(attacker.id(), &loop_mod, 64, 64)
            .unwrap();
        assert_eq!(
            host.step_abi_app(attacker.id(), inst_loop, 16, 2, Vec::new()),
            Err(AbiError::OutOfFuel)
        );

        // La pestaña vecina sigue intacta y al cerrar se libera todo.
        host.step_abi_app(victim.id(), inst_ok, 16, 3, Vec::new())
            .unwrap();
        drop(attacker);
        drop(victim);
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }
}
