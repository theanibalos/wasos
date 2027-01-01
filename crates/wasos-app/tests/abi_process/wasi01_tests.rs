use super::*;
use wasos_protocol::{
    SessionId, WASI_ERRNO_BADF, WASI_ERRNO_FAULT, WASI_ERRNO_INVAL, WASI_ERRNO_SUCCESS,
};
use wasos_worker::ProcessAbiManager;

fn wasi_lite_roundtrip_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "clock_time_get" (func $clock (param i32 i64 i32) (result i32)))
                (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "args_sizes_get" (func $args_sizes (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "args_get" (func $args_get (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "environ_sizes_get" (func $env_sizes (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "environ_get" (func $env_get (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

                (memory (export "memory") 2)
                ;; 100..: strings for multi-iov stdout and stderr
                (data (i32.const 100) "hola-")
                (data (i32.const 110) "stdout\n")
                (data (i32.const 120) "aviso-stderr\n")
                ;; 200..216: 2 ciovecs for stdout
                (data (i32.const 200) "\64\00\00\00\05\00\00\00\6e\00\00\00\07\00\00\00")
                ;; 224..232: 1 ciovec for stderr
                (data (i32.const 224) "\78\00\00\00\0d\00\00\00")
                ;; 300: nwritten, 316: clock_rt, 324: clock_mono
                ;; 340: argc, 344: argv_buf, 348: envc, 352: env_buf
                ;; 400..432: rand1, 440..472: rand2
                ;; 500..: scratch for hex logging

                (func $log_u64 (param $v i64)
                    (local $pos i32)
                    (local $n i64)
                    (local.set $pos (i32.const 600))
                    (local.set $n (local.get $v))
                    (if (i64.eqz (local.get $n))
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 48))
                        )
                        (else
                            (block $done
                                (loop $lp
                                    (br_if $done (i64.eqz (local.get $n)))
                                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                                    (i32.store8
                                        (local.get $pos)
                                        (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10))))
                                    )
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 600) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $rc i32)
                    (local $i i32)
                    (local $same i32)
                    (local $nz i32)

                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            ;; 1) clock_time_get REALTIME (0) & MONOTONIC (1)
                            (local.set $rc (call $clock (i32.const 0) (i64.const 0) (i32.const 316)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (call $log_u64 (i64.load (i32.const 316)))
                            (local.set $rc (call $clock (i32.const 1) (i64.const 0) (i32.const 324)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (call $log_u64 (i64.load (i32.const 324)))

                            ;; 2) fd_write stdout (multi-iov) & stderr
                            (local.set $rc (call $fd_write (i32.const 1) (i32.const 200) (i32.const 2) (i32.const 300)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (call $log_u64 (i64.extend_i32_u (i32.load (i32.const 300))))
                            (local.set $rc (call $fd_write (i32.const 2) (i32.const 224) (i32.const 1) (i32.const 300)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (call $log_u64 (i64.extend_i32_u (i32.load (i32.const 300))))

                            ;; 3) args / environ siempre vacíos
                            (i32.store (i32.const 340) (i32.const 99))
                            (i32.store (i32.const 344) (i32.const 99))
                            (i32.store (i32.const 348) (i32.const 99))
                            (i32.store (i32.const 352) (i32.const 99))
                            (call $log_u64 (i64.extend_i32_u (call $args_sizes (i32.const 340) (i32.const 344))))
                            (call $log_u64 (i64.extend_i32_u (call $args_get (i32.const 700) (i32.const 704))))
                            (call $log_u64 (i64.extend_i32_u (call $env_sizes (i32.const 348) (i32.const 352))))
                            (call $log_u64 (i64.extend_i32_u (call $env_get (i32.const 708) (i32.const 712))))
                            (call $log_u64 (i64.extend_i32_u
                                (i32.or
                                    (i32.or (i32.load (i32.const 340)) (i32.load (i32.const 344)))
                                    (i32.or (i32.load (i32.const 348)) (i32.load (i32.const 352)))
                                )
                            ))
                        )
                    )

                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            ;; 4) random_get: dos bloques de 32 bytes distintos y no nulos
                            (local.set $rc (call $random_get (i32.const 400) (i32.const 32)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (local.set $rc (call $random_get (i32.const 440) (i32.const 32)))
                            (call $log_u64 (i64.extend_i32_u (local.get $rc)))
                            (local.set $i (i32.const 0))
                            (local.set $same (i32.const 1))
                            (local.set $nz (i32.const 0))
                            (block $end
                                (loop $cmp
                                    (br_if $end (i32.ge_u (local.get $i) (i32.const 32)))
                                    (if (i32.ne (i32.load8_u (i32.add (i32.const 400) (local.get $i))) (i32.const 0))
                                        (then (local.set $nz (i32.const 1)))
                                    )
                                    (if (i32.ne
                                            (i32.load8_u (i32.add (i32.const 400) (local.get $i)))
                                            (i32.load8_u (i32.add (i32.const 440) (local.get $i)))
                                        )
                                        (then (local.set $same (i32.const 0)))
                                    )
                                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                    (br $cmp)
                                )
                            )
                            (call $log_u64 (i64.extend_i32_u (local.get $nz)))
                            (call $log_u64 (i64.extend_i32_u (local.get $same)))
                        )
                    )

                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            ;; 5) proc_exit controlado: nunca debe continuar al log siguiente
                            (call $proc_exit (i32.const 42))
                            (drop (call $log (i32.const 100) (i32.const 5)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn wasi_lite_runtime_attack_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "clock_time_get" (func $clock (param i32 i64 i32) (result i32)))
                (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "args_sizes_get" (func $args_sizes (param i32 i32) (result i32)))
                (import "wasi_snapshot_preview1" "environ_sizes_get" (func $env_sizes (param i32 i32) (result i32)))

                (memory (export "memory") 2)
                ;; ANSI escape attack payload
                (data (i32.const 100) "ok\1b[31m")
                ;; ciovec pointing to ANSI payload
                (data (i32.const 200) "\64\00\00\00\07\00\00\00")
                ;; ciovec pointing out of bounds (ptr=0x7fff0000, len=4)
                (data (i32.const 216) "\00\00\ff\7f\04\00\00\00")

                (func $log_u32 (param $v i32)
                    (local $pos i32)
                    (local $n i32)
                    (local.set $pos (i32.const 600))
                    (local.set $n (local.get $v))
                    (if (i32.eqz (local.get $n))
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 48))
                        )
                        (else
                            (block $done
                                (loop $lp
                                    (br_if $done (i32.eqz (local.get $n)))
                                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                                    (i32.store8
                                        (local.get $pos)
                                        (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10)))
                                    )
                                    (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 600) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    ;; fd_write stdin (0) y fd arbitrario (3) -> BADF (8)
                    (call $log_u32 (call $fd_write (i32.const 0) (i32.const 200) (i32.const 1) (i32.const 300)))
                    (call $log_u32 (call $fd_write (i32.const 3) (i32.const 200) (i32.const 1) (i32.const 300)))
                    ;; ANSI escape -> INVAL (28)
                    (call $log_u32 (call $fd_write (i32.const 1) (i32.const 200) (i32.const 1) (i32.const 300)))
                    ;; iovs_len > 16 -> INVAL (28)
                    (call $log_u32 (call $fd_write (i32.const 1) (i32.const 200) (i32.const 17) (i32.const 300)))
                    ;; OOB ciovec -> FAULT (21)
                    (call $log_u32 (call $fd_write (i32.const 1) (i32.const 216) (i32.const 1) (i32.const 300)))
                    ;; random_get > 64 KiB -> INVAL (28), OOB -> FAULT (21)
                    (call $log_u32 (call $random_get (i32.const 400) (i32.const 65537)))
                    (call $log_u32 (call $random_get (i32.const 131070) (i32.const 8)))
                    ;; clock_time_get reloj inválido -> INVAL (28)
                    (call $log_u32 (call $clock (i32.const 2) (i64.const 0) (i32.const 320)))
                    ;; args_sizes_get / environ_sizes_get OOB -> FAULT (21)
                    (call $log_u32 (call $args_sizes (i32.const 131070) (i32.const 320)))
                    (call $log_u32 (call $env_sizes (i32.const 320) (i32.const 131070)))
                )
            )"#,
        )
        .unwrap()
}

#[test]
fn abi_wasi_lite_roundtrip() {
    supervised("wasi01_tests::abi_wasi_lite_roundtrip", || {
        assert!(live_children().is_empty());
        let limits = AbiLimits::default().with_wasi_lite(true);
        let mut mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            limits,
        )
        .unwrap();

        let safe_s = SessionId(801);
        let safe_id = mgr.spawn(safe_s, &interactive_wasm(), 4, 4).unwrap();

        let wasi_s = SessionId(802);
        let wasi_id = mgr
            .spawn(wasi_s, &wasi_lite_roundtrip_wasm(), 4, 4)
            .unwrap();
        let wasi_pid = mgr.child_pid(wasi_s, wasi_id).unwrap();

        // Confirmar confinamiento Linux intacto (sin relajar seccomp ni capacidades).
        let parent_status = fs::read_to_string("/proc/self/status").unwrap();
        let parent_filters = seccomp_filter_count(&parent_status).unwrap();
        let status_text = fs::read_to_string(format!("/proc/{wasi_pid}/status")).unwrap();
        verify_seccomp_inheritance(parent_filters, &status_text).unwrap();
        assert_eq!(
            status_field(&status_text, "CapEff:"),
            Some("0000000000000000")
        );

        // Frame 1: reloj del host, fd_write multi-iov stdout/stderr y args/environ vacíos.
        let rep1 = mgr.step_frame(wasi_s, wasi_id, 1, 12_345, vec![]).unwrap();
        assert_eq!(
            rep1.logs,
            vec![
                WASI_ERRNO_SUCCESS.to_string(),
                "12345000000".to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                "12345000000".to_string(),
                "hola-stdout".to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                "12".to_string(),
                "aviso-stderr".to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                "13".to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                "0".to_string(),
            ]
        );

        // Frame 2: random_get usa CSPRNG real acotado (no nulo y dos llamadas distintas).
        let rep2 = mgr.step_frame(wasi_s, wasi_id, 2, 12_361, vec![]).unwrap();
        assert_eq!(
            rep2.logs,
            vec![
                WASI_ERRNO_SUCCESS.to_string(),
                WASI_ERRNO_SUCCESS.to_string(),
                "1".to_string(),
                "0".to_string(),
            ]
        );

        // Frame 3: proc_exit(42) controlado sin matar el host ni pestañas vecinas.
        let exit_err = mgr
            .step_frame(wasi_s, wasi_id, 3, 12_377, vec![])
            .unwrap_err();
        assert_eq!(exit_err, AbiError::Exited(42));
        mgr.destroy(wasi_s, wasi_id).unwrap();
        wait_no_pid(wasi_pid);

        // La pestaña vecina sigue intacta.
        assert!(mgr.step_frame(safe_s, safe_id, 16, 12_393, vec![]).is_ok());

        mgr.clear_all();
        assert!(live_children().is_empty());
    });
}

#[test]
fn abi_wasi_lite_ambient_escape_attack() {
    supervised("wasi01_tests::abi_wasi_lite_ambient_escape_attack", || {
        assert!(live_children().is_empty());

        // 1) Por defecto (wasi_lite == false), incluso el subconjunto inocuo sigue prohibido.
        let mut default_mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            AbiLimits::default(),
        )
        .unwrap();
        assert_eq!(
            default_mgr.spawn(SessionId(810), &wasi_lite_roundtrip_wasm(), 4, 4),
            Err(AbiError::ForbiddenImport)
        );
        default_mgr.clear_all();

        // 2) Con wasi_lite == true, imports ambientales de FS, red o firmas erróneas se rechazan.
        let limits = AbiLimits::default().with_wasi_lite(true);
        let mut mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            limits,
        )
        .unwrap();

        for (module, name, sig) in [
            (
                "wasi_snapshot_preview1",
                "path_open",
                "(param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "path_create_directory",
                "(param i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "path_unlink_file",
                "(param i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "path_rename",
                "(param i32 i32 i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "path_filestat_get",
                "(param i32 i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_read",
                "(param i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_close",
                "(param i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_readdir",
                "(param i32 i32 i32 i64 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_prestat_get",
                "(param i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_prestat_dir_name",
                "(param i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "sock_open",
                "(param i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "sock_accept",
                "(param i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "sock_recv",
                "(param i32 i32 i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "sock_send",
                "(param i32 i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "poll_oneoff",
                "(param i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "proc_raise",
                "(param i32) (result i32)",
            ),
            (
                "wasi_unstable",
                "fd_write",
                "(param i32 i32 i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "fd_write",
                "(param i32 i32) (result i32)",
            ),
            (
                "wasi_snapshot_preview1",
                "proc_exit",
                "(param i32) (result i32)",
            ),
        ] {
            let wasm = wat::parse_str(format!(
                r#"(module
                        (import "{module}" "{name}" (func $bad {sig}))
                        (memory (export "memory") 1)
                        (func (export "wasos_init") (param i32 i32))
                        (func (export "wasos_frame") (param i32))
                    )"#
            ))
            .unwrap();
            assert_eq!(
                mgr.spawn(SessionId(811), &wasm, 4, 4),
                Err(AbiError::ForbiddenImport),
                "debe rechazar {module}::{name} {sig}"
            );
        }

        // 3) Ataques en tiempo de ejecución dentro de wasos-abi-child.
        let atk_s = SessionId(812);
        let atk_id = mgr
            .spawn(atk_s, &wasi_lite_runtime_attack_wasm(), 4, 4)
            .unwrap();
        let atk_pid = mgr.child_pid(atk_s, atk_id).unwrap();
        let rep = mgr.step_frame(atk_s, atk_id, 16, 500, vec![]).unwrap();
        assert_eq!(
            rep.logs,
            vec![
                WASI_ERRNO_BADF.to_string(),
                WASI_ERRNO_BADF.to_string(),
                WASI_ERRNO_INVAL.to_string(),
                WASI_ERRNO_INVAL.to_string(),
                WASI_ERRNO_FAULT.to_string(),
                WASI_ERRNO_INVAL.to_string(),
                WASI_ERRNO_FAULT.to_string(),
                WASI_ERRNO_INVAL.to_string(),
                WASI_ERRNO_FAULT.to_string(),
                WASI_ERRNO_FAULT.to_string(),
            ]
        );
        mgr.destroy(atk_s, atk_id).unwrap();
        wait_no_pid(atk_pid);

        // 4) proc_exit(0) durante wasos_init se contiene limpiamente sin procesos huérfanos.
        let init_exit_wasm = wat::parse_str(
            r#"(module
                    (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
                    (memory (export "memory") 1)
                    (func (export "wasos_init") (param i32 i32)
                        (call $proc_exit (i32.const 0))
                    )
                    (func (export "wasos_frame") (param i32))
                )"#,
        )
        .unwrap();
        assert_eq!(
            mgr.spawn(SessionId(813), &init_exit_wasm, 4, 4),
            Err(AbiError::Exited(0))
        );

        mgr.clear_all();
        assert!(live_children().is_empty());
    });
}

#[test]
fn random_get_process_without_wasi() {
    supervised("wasi01_tests::random_get_process_without_wasi", || {
        let limits = AbiLimits::default();
        assert!(!limits.wasi_lite_enabled());
        let mut mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            limits,
        )
        .unwrap();
        let wasm=wat::parse_str(r#"(module
        (import "wasos_v1" "random_get" (func $rand (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            (if (i32.ne (call $rand (i32.const 0) (i32.const 65536)) (i32.const 65536)) (then unreachable))
            (if (i32.ne (call $rand (i32.const 0) (i32.const 65537)) (i32.const -4)) (then unreachable))
            (if (i32.ne (call $rand (i32.const 65535) (i32.const 2)) (i32.const -10)) (then unreachable))))"#).unwrap();
        let session = SessionId(803);
        let id = mgr.spawn(session, &wasm, 4, 4).unwrap();
        let report = mgr.step_frame(session, id, 16, 0, vec![]).unwrap();
        assert_eq!(report.memory_bytes, 65536);
        mgr.destroy(session, id).unwrap();
    });
}
