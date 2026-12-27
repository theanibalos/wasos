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
