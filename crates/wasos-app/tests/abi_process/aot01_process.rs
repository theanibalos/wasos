use super::{live_children, supervised};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use wasos_app::Host;
use wasos_protocol::{AotCacheLimits, VerifiedOrigin};

fn temp_cache_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "wasos-aot01-proc-{tag}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn heavy_compile_wasm(func_count: usize, tag: u32) -> Vec<u8> {
    let mut wat = String::from(
        r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
            "#,
    );
    for i in 0..func_count {
        let k = tag.wrapping_add(i as u32 * 37 + 11);
        let mut body = String::new();
        body.push_str(&format!(
            "(func $f{i} (param $x i32) (result i32) (local.get $x) "
        ));
        for step in 0..6u32 {
            body.push_str(&format!(
                "(i32.const {}) (i32.mul) (i32.const {}) (i32.xor) (i32.const {}) (i32.rotl) ",
                k.wrapping_add(step * 17) | 1,
                k.wrapping_mul(step + 3),
                (i as u32 + step) % 29 + 1,
            ));
        }
        body.push_str(")\n");
        wat.push_str(&body);
    }
    wat.push_str("(func (export \"wasos_frame\") (param i32) (local $acc i32) ");
    wat.push_str(&format!("(local.set $acc (i32.const {tag})) "));
    for i in 0..func_count {
        wat.push_str(&format!("(local.set $acc (call $f{i} (local.get $acc))) "));
    }
    // Escribir el primer píxel RGBA determinista con alpha 255.
    wat.push_str(
            "(i32.store (i32.const 0) (i32.or (i32.const 0xff000000) (i32.and (local.get $acc) (i32.const 0x00ffffff)))) ",
        );
    wat.push_str("(drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))\n");
    wat::parse_str(&wat).expect("WAT válido para AOT01")
}

fn dir_cwasm_bytes(root: &Path) -> u64 {
    fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("cwasm") {
                fs::symlink_metadata(&p).ok().map(|m| m.len())
            } else {
                None
            }
        })
        .sum()
}

fn boot_with_aot(cache_dir: &Path, limits: AotCacheLimits) -> Host {
    let host = Host::default();
    host.install_shell().unwrap();
    host.install_cache().unwrap();
    host.install_abi_process().unwrap();
    host.enable_aot_cache(cache_dir, limits).unwrap();
    host
}

fn boot_with_aot_and_key(cache_dir: &Path, key_path: &Path, limits: AotCacheLimits) -> Host {
    let host = Host::default();
    host.install_shell().unwrap();
    host.install_cache().unwrap();
    host.install_abi_process().unwrap();
    host.enable_aot_cache_with_key(cache_dir, key_path, limits)
        .unwrap();
    host
}

#[test]
fn abi_aot_cache_hit_and_fast_reopen() {
    supervised("aot01_process::abi_aot_cache_hit_and_fast_reopen", || {
        let cache_dir = temp_cache_dir("hit");
        let wasm = heavy_compile_wasm(400, 0x1357);
        let origin_a = VerifiedOrigin::https("aot-a.wasos.local", None).unwrap();
        let origin_b = VerifiedOrigin::https("aot-b.wasos.local", None).unwrap();

        let host = boot_with_aot(&cache_dir, AotCacheLimits::default());
        let tab_a = host.open_tab(origin_a).unwrap();
        let s_a = host.tab_session(tab_a).unwrap();

        // Cold spawn: cache miss -> compila con Cranelift y serializa a disco.
        let t0 = Instant::now();
        let inst_a = host.spawn_abi_app(s_a, &wasm, 1, 1).unwrap();
        let cold_ms = t0.elapsed();
        let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();
        let status_a = fs::read_to_string(format!("/proc/{pid_a}/status")).unwrap();
        assert!(
            status_a.lines().any(|l| l.trim() == "Seccomp:\t2"),
            "hijo AOT debe conservar Seccomp: 2"
        );
        let rep_a = host.step_abi_app(s_a, inst_a, 16, 16, vec![]).unwrap();
        let px_a = rep_a.presented.unwrap().2;
        let st_cold = host.aot_cache_stats().unwrap().unwrap();
        assert_eq!(st_cold.misses, 1);
        assert_eq!(st_cold.hits, 0);
        assert_eq!(st_cold.entries, 1);
        assert!(st_cold.total_bytes > 0);
        host.destroy_abi_app(s_a, inst_a).unwrap();

        // Warm reopens en otra sesión/origen: acierto de caché, PID distinto, mismo píxel, más rápido.
        let mut warm_times = Vec::with_capacity(3);
        let mut last_pid = pid_a;
        for i in 0..3u64 {
            let tab_b = host.open_tab(origin_b.clone()).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let tw = Instant::now();
            let inst_b = host.spawn_abi_app(s_b, &wasm, 1, 1).unwrap();
            warm_times.push(tw.elapsed());
            let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
            assert_ne!(pid_b, last_pid);
            last_pid = pid_b;
            let rep_b = host
                .step_abi_app(s_b, inst_b, 16, 32 + i * 16, vec![])
                .unwrap();
            assert_eq!(rep_b.presented.unwrap().2, px_a);
            host.destroy_abi_app(s_b, inst_b).unwrap();
            host.close_tab(tab_b).unwrap();
        }
        warm_times.sort();
        let warm_median = warm_times[1];
        eprintln!(
            "AOT01 timing: cold={:.2}ms warm_median={:.2}ms (samples={:?})",
            cold_ms.as_secs_f64() * 1000.0,
            warm_median.as_secs_f64() * 1000.0,
            warm_times
        );
        assert!(
            warm_median < cold_ms,
            "esperaba reapertura AOT ({warm_median:?}) más rápida que compilación en frío ({cold_ms:?})"
        );
        let st_warm = host.aot_cache_stats().unwrap().unwrap();
        assert_eq!(st_warm.hits, 3);
        assert_eq!(st_warm.misses, 1);

        host.shutdown();
        assert!(live_children().is_empty());
        let _ = fs::remove_dir_all(&cache_dir);
    });
}

#[test]
fn abi_aot_cache_tamper_version_mismatch_and_quota_attack() {
    supervised(
        "aot01_process::abi_aot_cache_tamper_version_mismatch_and_quota_attack",
        || {
            let cache_dir = temp_cache_dir("attack");
            let sentinel = cache_dir
                .parent()
                .unwrap()
                .join(format!("wasos-aot01-sentinel-{}.txt", std::process::id()));
            fs::write(&sentinel, b"DO-NOT-TOUCH").unwrap();

            let w1 = heavy_compile_wasm(12, 101);
            let w2 = heavy_compile_wasm(12, 202);
            let w3 = heavy_compile_wasm(12, 303);
            let origin = VerifiedOrigin::https("aot-att.wasos.local", None).unwrap();

            let host = boot_with_aot(&cache_dir, AotCacheLimits::default());
            let tab = host.open_tab(origin.clone()).unwrap();
            let s = host.tab_session(tab).unwrap();
            let fp_default = host.abi_aot_engine_fingerprint(Some(s)).unwrap();

            // Primer arranque: genera artefacto válido en disco.
            let inst = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            let expected_px = host
                .step_abi_app(s, inst, 16, 16, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            host.destroy_abi_app(s, inst).unwrap();
            let path = host
                .aot_cache_artifact_path(&w1, fp_default)
                .unwrap()
                .unwrap();
            assert!(path.is_file());

            // 1) Corrupción de bytes en disco -> rechazo BLAKE3 + recompilación segura.
            let mut raw = fs::read(&path).unwrap();
            raw[108] ^= 0xFF;
            fs::write(&path, &raw).unwrap();
            let inst = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            assert_eq!(
                host.step_abi_app(s, inst, 16, 32, vec![])
                    .unwrap()
                    .presented
                    .unwrap()
                    .2,
                expected_px
            );
            host.destroy_abi_app(s, inst).unwrap();
            let st1 = host.aot_cache_stats().unwrap().unwrap();
            assert!(st1.rejections >= 1);

            // 2) Envoltorio forjado con MAC inválido ([0x55; 32]) sobre cuerpo basura ->
            //    AotDiskCache lo rechaza en parse_envelope (BLAKE3 con clave), incrementa
            //    rejections y recompila de forma segura desde el .wasm verificado.
            let garbage = b"NOT-A-VALID-CWASM-ELF-IMAGE";
            let mut forged = Vec::with_capacity(108 + garbage.len());
            forged.extend_from_slice(b"WASAO01\0");
            let mut raw_good = fs::read(&path).unwrap();
            forged.extend_from_slice(&raw_good[8..40]); // wasm_blake3 real
            forged.extend_from_slice(&fp_default); // engine_fp real
            forged.extend_from_slice(&(garbage.len() as u32).to_le_bytes());
            forged.extend_from_slice(&[0x55u8; 32]); // MAC con clave inválido
            forged.extend_from_slice(garbage);
            fs::write(&path, &forged).unwrap();
            let st_forged_before = host.aot_cache_stats().unwrap().unwrap();
            let inst = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            assert_eq!(
                host.step_abi_app(s, inst, 16, 48, vec![])
                    .unwrap()
                    .presented
                    .unwrap()
                    .2,
                expected_px
            );
            host.destroy_abi_app(s, inst).unwrap();
            let st_forged_after = host.aot_cache_stats().unwrap().unwrap();
            assert!(
                st_forged_after.rejections > st_forged_before.rejections,
                "debe incrementar rejections ante envoltorio forjado: before={st_forged_before:?}, after={st_forged_after:?}"
            );
            assert_eq!(
                st_forged_after.hits, st_forged_before.hits,
                "un envoltorio forjado nunca debe contabilizarse como hit"
            );

            // 3) Fingerprint distinto en cabecera -> rechazo fail-closed + recompilación.
            raw_good[40..72].fill(0x99);
            fs::write(&path, &raw_good).unwrap();
            let rej_before = host.aot_cache_stats().unwrap().unwrap().rejections;
            let inst = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            assert_eq!(
                host.step_abi_app(s, inst, 16, 64, vec![])
                    .unwrap()
                    .presented
                    .unwrap()
                    .2,
                expected_px
            );
            host.destroy_abi_app(s, inst).unwrap();
            assert!(host.aot_cache_stats().unwrap().unwrap().rejections > rej_before);

            // 4) Perfil pesado tiene huella distinta y no colisiona con el perfil por defecto.
            let _ = host.grant_session_heavy_profile(s, None).unwrap();
            let fp_heavy = host.abi_aot_engine_fingerprint(Some(s)).unwrap();
            assert_ne!(fp_heavy, fp_default);
            let hits_before = host.aot_cache_stats().unwrap().unwrap().hits;
            let inst_h1 = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            host.destroy_abi_app(s, inst_h1).unwrap();
            assert_eq!(host.aot_cache_stats().unwrap().unwrap().hits, hits_before);
            let inst_h2 = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            host.destroy_abi_app(s, inst_h2).unwrap();
            assert_eq!(
                host.aot_cache_stats().unwrap().unwrap().hits,
                hits_before + 1
            );
            host.revoke_session_abi_profile(s);

            // 5) Ataque symlink: reemplazar .cwasm por enlace simbólico a archivo externo.
            let _ = fs::remove_file(&path);
            std::os::unix::fs::symlink(&sentinel, &path).unwrap();
            let rej_sym = host.aot_cache_stats().unwrap().unwrap().rejections;
            let inst_s = host.spawn_abi_app(s, &w1, 1, 1).unwrap();
            assert_eq!(
                host.step_abi_app(s, inst_s, 16, 80, vec![])
                    .unwrap()
                    .presented
                    .unwrap()
                    .2,
                expected_px
            );
            host.destroy_abi_app(s, inst_s).unwrap();
            assert!(host.aot_cache_stats().unwrap().unwrap().rejections > rej_sym);
            assert_eq!(fs::read(&sentinel).unwrap(), b"DO-NOT-TOUCH");

            host.shutdown();

            // 6) Cuota y desalojo LRU en disco (máx 2 entradas).
            let quota_dir = temp_cache_dir("quota");
            let host_q = boot_with_aot(
                &quota_dir,
                AotCacheLimits::new(2, 16 * 1024 * 1024, 32 * 1024 * 1024).unwrap(),
            );
            let tab_q = host_q.open_tab(origin).unwrap();
            let s_q = host_q.tab_session(tab_q).unwrap();
            for w in [&w1, &w2, &w3] {
                let i = host_q.spawn_abi_app(s_q, w, 1, 1).unwrap();
                host_q.destroy_abi_app(s_q, i).unwrap();
            }
            let st_q = host_q.aot_cache_stats().unwrap().unwrap();
            assert!(st_q.evictions >= 1, "esperaba al menos 1 desalojo LRU");
            assert!(st_q.entries <= 2, "excedió max_entries=2: {}", st_q.entries);
            let on_disk = dir_cwasm_bytes(&quota_dir);
            assert_eq!(on_disk, st_q.total_bytes);
            assert!(on_disk <= 32 * 1024 * 1024);

            host_q.shutdown();
            assert!(live_children().is_empty());
            let _ = fs::remove_file(&sentinel);
            let _ = fs::remove_dir_all(&cache_dir);
            let _ = fs::remove_dir_all(&quota_dir);
        },
    );
}

#[test]
fn abi_aot_cache_swapped_module_rejected_on_restart() {
    supervised(
        "aot01_process::abi_aot_cache_swapped_module_rejected_on_restart",
        || {
            let cache_dir = temp_cache_dir("swap_e2e_cache");
            let state_dir = temp_cache_dir("swap_e2e_state");
            let key_path = state_dir.join("aot.key");
            let w_good = heavy_compile_wasm(16, 111);
            let w_other = heavy_compile_wasm(16, 222);
            let origin = VerifiedOrigin::https("aot-swap.wasos.local", None).unwrap();

            let host1 = boot_with_aot_and_key(&cache_dir, &key_path, AotCacheLimits::default());
            let tab = host1.open_tab(origin.clone()).unwrap();
            let s = host1.tab_session(tab).unwrap();
            let fp = host1.abi_aot_engine_fingerprint(Some(s)).unwrap();

            let inst_good = host1.spawn_abi_app(s, &w_good, 1, 1).unwrap();
            let px_good = host1
                .step_abi_app(s, inst_good, 16, 16, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            host1.destroy_abi_app(s, inst_good).unwrap();

            let inst_other = host1.spawn_abi_app(s, &w_other, 1, 1).unwrap();
            let px_other = host1
                .step_abi_app(s, inst_other, 16, 32, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            host1.destroy_abi_app(s, inst_other).unwrap();
            assert_ne!(px_good, px_other);

            let path_good = host1.aot_cache_artifact_path(&w_good, fp).unwrap().unwrap();
            let path_other = host1
                .aot_cache_artifact_path(&w_other, fp)
                .unwrap()
                .unwrap();
            let raw_good = fs::read(&path_good).unwrap();
            let raw_other = fs::read(&path_other).unwrap();
            host1.shutdown();

            // Ataque: sustituir el artefacto de w_good por el cuerpo real compilado de w_other
            // manteniendo la cabecera de w_good (y luego probando también copiar raw_other íntegro).
            let mut swapped = Vec::with_capacity(108 + raw_other.len() - 108);
            swapped.extend_from_slice(&raw_good[..72]);
            swapped.extend_from_slice(&raw_other[72..]); // len + mac + body reales de w_other
            fs::write(&path_good, &swapped).unwrap();

            let host2 = boot_with_aot_and_key(&cache_dir, &key_path, AotCacheLimits::default());
            let rej_after_open = host2.aot_cache_stats().unwrap().unwrap().rejections;
            assert!(
                rej_after_open >= 1,
                "debe rechazar w_good manipulado en scan_root"
            );
            assert!(!path_good.exists());

            let tab2 = host2.open_tab(origin.clone()).unwrap();
            let s2 = host2.tab_session(tab2).unwrap();
            let inst2 = host2.spawn_abi_app(s2, &w_good, 1, 1).unwrap();
            let px_got = host2
                .step_abi_app(s2, inst2, 16, 16, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            assert_eq!(
                px_got, px_good,
                "nunca debe ejecutarse w_other en lugar de w_good"
            );
            assert_ne!(px_got, px_other);
            host2.destroy_abi_app(s2, inst2).unwrap();

            // Copiar directamente el sobre íntegro válido de w_other sobre path_good también se rechaza.
            let host2_path_good = host2.aot_cache_artifact_path(&w_good, fp).unwrap().unwrap();
            host2.shutdown();
            fs::write(&host2_path_good, &raw_other).unwrap();

            let host3 = boot_with_aot_and_key(&cache_dir, &key_path, AotCacheLimits::default());
            assert!(host3.aot_cache_stats().unwrap().unwrap().rejections >= 1);
            let tab3 = host3.open_tab(origin).unwrap();
            let s3 = host3.tab_session(tab3).unwrap();
            let inst3 = host3.spawn_abi_app(s3, &w_good, 1, 1).unwrap();
            let px_got3 = host3
                .step_abi_app(s3, inst3, 16, 16, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            assert_eq!(px_got3, px_good);
            // w_other sigue siendo hit válido entre reinicios con la clave fuera de caché.
            let hits_before = host3.aot_cache_stats().unwrap().unwrap().hits;
            let inst_o3 = host3.spawn_abi_app(s3, &w_other, 1, 1).unwrap();
            let px_o3 = host3
                .step_abi_app(s3, inst_o3, 16, 32, vec![])
                .unwrap()
                .presented
                .unwrap()
                .2;
            assert_eq!(px_o3, px_other);
            assert_eq!(
                host3.aot_cache_stats().unwrap().unwrap().hits,
                hits_before + 1
            );
            host3.destroy_abi_app(s3, inst_o3).unwrap();
            host3.destroy_abi_app(s3, inst3).unwrap();
            host3.shutdown();

            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let key_mode = fs::symlink_metadata(&key_path).unwrap().mode() & 0o777;
                let dir_mode = fs::symlink_metadata(&cache_dir).unwrap().mode() & 0o777;
                assert_eq!(key_mode, 0o600);
                assert_eq!(dir_mode, 0o700);
            }

            assert!(live_children().is_empty());
            let _ = fs::remove_dir_all(&cache_dir);
            let _ = fs::remove_dir_all(&state_dir);
        },
    );
}

#[test]
fn abi_aot_zerocopy_fd_and_fast_reopen() {
    supervised("aot01_process::abi_aot_zerocopy_fd_and_fast_reopen", || {
        let cache_dir = temp_cache_dir("aot02_zc");
        let wasm = heavy_compile_wasm(400, 0x2468);
        let origin = VerifiedOrigin::https("aot02.wasos.local", None).unwrap();

        let host = boot_with_aot(&cache_dir, AotCacheLimits::default());
        let tab_a = host.open_tab(origin.clone()).unwrap();
        let s_a = host.tab_session(tab_a).unwrap();

        let inst_a = host.spawn_abi_app(s_a, &wasm, 1, 1).unwrap();
        let px_a = host
            .step_abi_app(s_a, inst_a, 16, 16, vec![])
            .unwrap()
            .presented
            .unwrap()
            .2;
        host.destroy_abi_app(s_a, inst_a).unwrap();

        // Reapertura cálida: `.cwasm` se entrega por `memfd` sellado (`ABI_AOT_FD = 5`),
        // `Seccomp: 2` sigue activo y el FD 5 ya está cerrado antes de ejecutar el guest.
        let tab_b = host.open_tab(origin).unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let inst_b = host.spawn_abi_app(s_b, &wasm, 1, 1).unwrap();
        let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
        let status_b = fs::read_to_string(format!("/proc/{pid_b}/status")).unwrap();
        assert!(
            status_b.lines().any(|l| l.trim() == "Seccomp:\t2"),
            "hijo AOT zero-copy debe conservar Seccomp: 2"
        );
        assert!(
            !Path::new(&format!("/proc/{pid_b}/fd/5")).exists(),
            "ABI_AOT_FD (fd 5) debe cerrarse tras mmap antes del sandbox"
        );
        let px_b = host
            .step_abi_app(s_b, inst_b, 16, 32, vec![])
            .unwrap()
            .presented
            .unwrap()
            .2;
        assert_eq!(px_b, px_a);
        assert_eq!(host.aot_cache_stats().unwrap().unwrap().hits, 1);

        host.destroy_abi_app(s_b, inst_b).unwrap();
        host.shutdown();
        assert!(live_children().is_empty());
        let _ = fs::remove_dir_all(&cache_dir);
    });
}

#[test]
fn abi_aot_zerocopy_tamper_and_writable_fd_attack() {
    supervised(
        "aot01_process::abi_aot_zerocopy_tamper_and_writable_fd_attack",
        || {
            use std::process::Command;
            use wasos_protocol::{AbiLimits, SessionId};
            use wasos_worker::ProcessAbiManager;
            // 1) Flags `--aot-fd` inválidos (duplicado o sin descriptor heredado) deben fallar cerrado.
            for bad_args in [
                vec!["--abi-child", "--aot-fd"],
                vec!["--abi-child", "--aot-fd", "--aot-fd"],
            ] {
                let out = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
                    .args(&bad_args)
                    .output()
                    .unwrap();
                assert!(!out.status.success(), "flag hostil aceptado: {bad_args:?}");
            }

            // 2) Artefacto corrupto enviado por `memfd` sellado (`ABI_AOT_FD`):
            //    `Module::deserialize` lo rechaza fail-closed y recompila desde el `.wasm`.
            let wasm = heavy_compile_wasm(120, 0x1359);
            let mut mgr = ProcessAbiManager::with_limits(
                env!("CARGO_BIN_EXE_wasos-app"),
                ["--abi-child"],
                AbiLimits::default(),
            )
            .unwrap();
            let bogus_cwasm = b"NOT-A-VALID-WASMTIME-CWASM-ARTIFACT";
            let (id, captured, aot_used) = mgr
                .spawn_with_limits_aot_and_dispatcher(
                    SessionId(880),
                    &wasm,
                    1,
                    1,
                    None,
                    Some(bogus_cwasm),
                    true,
                    None,
                )
                .unwrap();
            assert!(!aot_used, "no debe marcar aot_used ante artefacto corrupto");
            assert!(
                captured.is_some(),
                "debe recompilar y capturar artefacto limpio"
            );
            let pid = mgr.child_pid(SessionId(880), id).unwrap();
            assert!(!Path::new(&format!("/proc/{pid}/fd/5")).exists());
            let rep = mgr.step_frame(SessionId(880), id, 16, 10, vec![]).unwrap();
            assert!(rep.presented.is_some());
            mgr.destroy(SessionId(880), id).unwrap();
            assert!(live_children().is_empty());
        },
    );
}
