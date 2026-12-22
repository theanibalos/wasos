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

fn supervised(name: &str, test: impl FnOnce()) {
    if env::var_os("WASOS_IS01_CHILD").is_none() {
        let status = Command::new("timeout")
            .args(["--signal=KILL", "15s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env("WASOS_IS01_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    test();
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

        for pid in [pid_a, pid_b] {
            let status_text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            assert_eq!(status_field(&status_text, "NoNewPrivs:"), Some("1"));
            assert_eq!(status_field(&status_text, "Seccomp:"), Some("2"));
            assert_eq!(status_field(&status_text, "Seccomp_filters:"), Some("1"));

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
            Err(AbiError::OutOfFuel)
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
