use super::*;
use wasos_protocol::{
    ABI_DEFAULT_MAX_INSTANCES, ABI_DEFAULT_MEMORY_BYTES, ABI_DEFAULT_MODULE_BYTES,
    ABI_HEAVY_MEMORY_BYTES, ABI_MAX_MODULE_BYTES, AbiError, AbiLimits, MultiTabMemoryBudget,
    SessionId,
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

fn minimal_v0_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32))
            )"#,
    )
    .unwrap()
}

#[test]
fn abi_modern_defaults_and_heavy_profile_consent() {
    supervised(
        "rt02_process::abi_modern_defaults_and_heavy_profile_consent",
        || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();

            let defaults = host.abi_limits().unwrap();
            assert_eq!(defaults.max_instances, ABI_DEFAULT_MAX_INSTANCES);
            assert_eq!(defaults.max_memory_bytes, ABI_DEFAULT_MEMORY_BYTES);
            assert_eq!(defaults.max_module_bytes, ABI_DEFAULT_MODULE_BYTES);

            let origin = wasos_protocol::VerifiedOrigin::https("rt02.wasos.local", None).unwrap();
            let tab = host.open_tab(origin).unwrap();
            let s = host.tab_session(tab).unwrap();

            // Defaults modernos en subproceso aislado: módulo de 2 MiB y 32 MiB RAM.
            let base = minimal_v0_wasm();
            let mod_2m = padded_wasm(&base, 2 * 1024 * 1024);
            let inst_mod = host.spawn_abi_app(s, &mod_2m, 16, 16).unwrap();
            host.step_abi_app(s, inst_mod, 16, 1, Vec::new()).unwrap();

            let mem_32m = grow_memory_wasm(511, 20 * 1024 * 1024);
            let inst_mem = host.spawn_abi_app(s, &mem_32m, 16, 16).unwrap();
            host.step_abi_app(s, inst_mem, 16, 2, Vec::new()).unwrap();

            // Perfil pesado consentido en subproceso aislado: módulo de 9 MiB y 72 MiB RAM.
            let heavy_mod = padded_wasm(&base, 9 * 1024 * 1024);
            let heavy_mem = grow_memory_wasm(1280, 72 * 1024 * 1024);
            assert_eq!(
                host.spawn_abi_app(s, &heavy_mod, 16, 16),
                Err(AbiError::InvalidModule)
            );
            assert_eq!(
                host.spawn_abi_app(s, &heavy_mem, 16, 16),
                Err(AbiError::ExecutionFailed)
            );

            let granted = host.grant_session_heavy_profile(s, None).unwrap();
            assert_eq!(granted.max_memory_bytes, ABI_HEAVY_MEMORY_BYTES);
            assert_eq!(granted.max_module_bytes, ABI_MAX_MODULE_BYTES);
            let inst_hm = host.spawn_abi_app(s, &heavy_mod, 16, 16).unwrap();
            host.step_abi_app(s, inst_hm, 16, 3, Vec::new()).unwrap();
            let inst_hr = host.spawn_abi_app(s, &heavy_mem, 16, 16).unwrap();
            host.step_abi_app(s, inst_hr, 16, 4, Vec::new()).unwrap();

            // Verificar que seccomp-bpf sigue activo en el hijo pesado.
            let pid = host.abi_child_pid(s, inst_hr).unwrap().unwrap();
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            let seccomp = status
                .lines()
                .find_map(|l| l.strip_prefix("Seccomp:").map(str::trim));
            assert_eq!(seccomp, Some("2"));

            host.destroy_abi_app(s, inst_mod).unwrap();
            host.destroy_abi_app(s, inst_mem).unwrap();
            host.destroy_abi_app(s, inst_hm).unwrap();
            host.destroy_abi_app(s, inst_hr).unwrap();
            host.shutdown();
            assert!(live_children().is_empty());
        },
    );
}

#[test]
fn abi_multi_tab_memory_exhaustion_and_unconsented_escalation_attack() {
    supervised(
        "rt02_process::abi_multi_tab_memory_exhaustion_and_unconsented_escalation_attack",
        || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();

            let base = minimal_v0_wasm();
            let heavy_mod = padded_wasm(&base, 9 * 1024 * 1024);

            let tab_ok = host
                .open_tab(wasos_protocol::VerifiedOrigin::https("ok.rt02.local", None).unwrap())
                .unwrap();
            let s_ok = host.tab_session(tab_ok).unwrap();
            let _ = host.grant_session_heavy_profile(s_ok, None).unwrap();

            let tab_att = host
                .open_tab(wasos_protocol::VerifiedOrigin::https("att.rt02.local", None).unwrap())
                .unwrap();
            let s_att = host.tab_session(tab_att).unwrap();
            assert_eq!(
                host.spawn_abi_app(s_att, &heavy_mod, 16, 16),
                Err(AbiError::InvalidModule)
            );

            // Cambiar de origen en una sesión consentida revoca el perfil pesado.
            let loaded_1 = host
                .load_local_wasm(
                    s_ok,
                    wasos_protocol::VerifiedOrigin::local("one.wasm").unwrap(),
                    &base,
                    16,
                    16,
                    None,
                )
                .unwrap();
            let _ = host.grant_session_heavy_profile(s_ok, None).unwrap();
            assert_eq!(
                host.session_abi_limits(s_ok).unwrap().max_memory_bytes,
                ABI_HEAVY_MEMORY_BYTES
            );
            let _loaded_2 = host
                .load_local_wasm(
                    s_ok,
                    wasos_protocol::VerifiedOrigin::local("two.wasm").unwrap(),
                    &base,
                    16,
                    16,
                    Some(loaded_1.instance),
                )
                .unwrap();
            assert_eq!(
                host.session_abi_limits(s_ok).unwrap().max_memory_bytes,
                ABI_DEFAULT_MEMORY_BYTES
            );
            assert_eq!(
                host.grant_session_heavy_profile(SessionId(888_888), None),
                Err(AbiError::WrongOwner)
            );

            // Presupuesto multi-pestaña: suspende la inactiva más antigua, nunca la activa ni [FONDO].
            let mut budget = MultiTabMemoryBudget::new(192, 96).unwrap();
            budget.record(tab_att, 128, 32);
            budget.record(tab_ok, 64, 32);
            let victims = budget
                .plan_evictions(Some(tab_ok), |_| false, 64, 0)
                .unwrap();
            assert_eq!(victims, vec![tab_att]);
            assert_eq!(AbiLimits::default().max_instances, 32);

            host.shutdown();
            assert!(live_children().is_empty());
        },
    );
}
