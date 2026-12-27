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
