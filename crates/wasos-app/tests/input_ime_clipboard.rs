#[cfg(all(
    feature = "abi",
    feature = "input",
    feature = "shell",
    feature = "surface"
))]
mod st03_tests {
    use wasos_protocol::{AbiEvent, AbiEventKind, InputError, InputEvent, MAX_CLIPBOARD_BYTES};

    fn clipboard_wat(body: &str, data_section: &str) -> Vec<u8> {
        let src = format!(
            r#"(module
  (import "wasos_v0" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v0" "clipboard_read" (func $clip_read (param i32 i32) (result i32)))
  (import "wasos_v0" "clipboard_write" (func $clip_write (param i32 i32) (result i32)))
  (memory (export "memory") 2)
  {data_section}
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
    {body}
  )
)"#
        );
        wat::parse_str(&src).expect("WAT válido")
    }

    #[test]
    fn wasm_ime_and_clipboard_with_gesture() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();

        // Eventos IME pasan por InputRouter y conservan composición, cancelación y commit Unicode.
        host.dispatch_input(InputEvent::ime_preedit("かな", 3).unwrap())
            .unwrap();
        host.dispatch_input(InputEvent::ime_cancel()).unwrap();
        host.dispatch_input(InputEvent::ime_commit("café🚀").unwrap())
            .unwrap();

        let e1 = host.poll_input(s1.id()).unwrap().unwrap();
        assert_eq!(
            AbiEvent::from_input_event(&e1),
            vec![
                AbiEvent {
                    kind: AbiEventKind::ImePreedit,
                    a: 3,
                    b: 0,
                    c: 'か' as u32,
                },
                AbiEvent {
                    kind: AbiEventKind::ImePreedit,
                    a: 3,
                    b: 1,
                    c: 'な' as u32,
                },
            ]
        );
        let e2 = host.poll_input(s1.id()).unwrap().unwrap();
        assert_eq!(
            AbiEvent::from_input_event(&e2),
            vec![AbiEvent {
                kind: AbiEventKind::ImeCancel,
                a: 0,
                b: 0,
                c: 0,
            }]
        );
        let e3 = host.poll_input(s1.id()).unwrap().unwrap();
        let committed = AbiEvent::from_input_event(&e3);
        assert_eq!(committed.len(), 5);
        assert!(committed.iter().all(|e| e.kind == AbiEventKind::Text));
        assert_eq!(committed[4].c, '🚀' as u32);

        let body = r#"
    (local $n i32)
    (drop (call $input_poll (i32.const 0)))
    ;; dt=1: s1 escribe texto multilínea con tab y Unicode en el portapapeles bajo KeyDown
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i32 (call $clip_write (i32.const 512) (i32.const 17)))
      )
    )
    ;; dt=2: s2 (ahora con foco) lee bajo MouseDown
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (local.set $n (call $clip_read (i32.const 1024) (i32.const 64)))
        (call $log_i32 (local.get $n))
        ;; Verifica que el byte 10 es '\n' (0x0A); log no permite '\n', así que lo sustituye por '|' al emitir.
        (if (i32.eq (i32.load8_u (i32.const 1034)) (i32.const 10))
          (then
            (i32.store8 (i32.const 1034) (i32.const 124))
          )
        )
        (drop (call $log (i32.const 1024) (local.get $n)))
      )
    )
    ;; dt=3: leer portapapeles vacío -> 0
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
      )
    )
"#;
        // "hola\tmundo\ncafé!" = 17 bytes UTF-8
        let data = r#"(data (i32.const 512) "hola\tmundo\ncaf\c3\a9!")"#;
        let wasm = clipboard_wat(body, data);
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let key = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 67,
            b: 0,
            c: 0,
        };
        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };

        let r1 = host.step_abi_app(s1.id(), inst1, 1, 10, vec![key]).unwrap();
        assert_eq!(r1.logs, vec!["17"]);
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("hola\tmundo\ncafé!")
        );

        // Cambiar foco a s2: el portapapeles persiste para pegar tras gesto explícito en s2.
        host.focus_session(s2.id()).unwrap();
        let r2 = host
            .step_abi_app(s2.id(), inst2, 2, 20, vec![click])
            .unwrap();
        assert_eq!(r2.logs, vec!["17", "hola\tmundo|café!"]);

        host.host_clear_clipboard().unwrap();
        let r3 = host
            .step_abi_app(s2.id(), inst2, 3, 30, vec![click])
            .unwrap();
        assert_eq!(r3.logs, vec!["0"]);

        host.destroy_abi_app(s1.id(), inst1).unwrap();
        host.destroy_abi_app(s2.id(), inst2).unwrap();
    }

    #[test]
    fn wasm_ime_clipboard_gesture_focus_and_bidi_attack() {
        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();

        // Host rechaza IME malformado y portapapeles con bidi/control/exceso.
        assert_eq!(
            host.dispatch_input(InputEvent::ime_preedit("かな", 1).unwrap_err().pipe(|_| {
                InputEvent::Ime(wasos_protocol::ImeEvent::Preedit {
                    text: "かな".to_owned(),
                    cursor_bytes: 1,
                })
            })),
            Err(InputError::InvalidEvent)
        );
        assert_eq!(
            host.host_set_clipboard("ok\u{202E}spoof"),
            Err(InputError::InvalidEvent)
        );
        assert_eq!(
            host.host_set_clipboard(&"x".repeat(MAX_CLIPBOARD_BYTES + 1)),
            Err(InputError::InvalidEvent)
        );
        host.host_set_clipboard("secreto-tab-1").unwrap();

        let body = r#"
    (drop (call $input_poll (i32.const 0)))
    ;; dt=1: sin gesto previo -> -9 tanto lectura como escritura
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
        (call $log_i32 (call $clip_write (i32.const 512) (i32.const 4)))
      )
    )
    ;; dt=2: MouseMove no activa -> -9
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
      )
    )
    ;; dt=3: un solo MouseDown -> primera lectura OK (13), segunda -9 (one-shot)
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
      )
    )
    ;; dt=4: sesión sin foco o HostDialog activo -> -5
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 64)))
      )
    )
    ;; dt=5: buffer demasiado pequeño -> -4 (sin truncamiento silencioso)
    (if (i32.eq (local.get $dt) (i32.const 5))
      (then
        (call $log_i32 (call $clip_read (i32.const 1024) (i32.const 4)))
      )
    )
    ;; dt=6: OOB memoria -> -2
    (if (i32.eq (local.get $dt) (i32.const 6))
      (then
        (call $log_i32 (call $clip_read (i32.const 131070) (i32.const 8)))
      )
    )
    ;; dt=7: bidi/control en escritura -> -3
    (if (i32.eq (local.get $dt) (i32.const 7))
      (then
        (call $log_i32 (call $clip_write (i32.const 544) (i32.const 7)))
      )
    )
    ;; dt=8: UTF-8 inválido en escritura -> -3
    (if (i32.eq (local.get $dt) (i32.const 8))
      (then
        (call $log_i32 (call $clip_write (i32.const 576) (i32.const 2)))
      )
    )
    ;; dt=9: exceso > 64 KiB -> -4
    (if (i32.eq (local.get $dt) (i32.const 9))
      (then
        (call $log_i32 (call $clip_write (i32.const 0) (i32.const 65537)))
      )
    )
"#;
        // 544: "a\u{202E}b" (1 + 3 + 1 = 5; padded with "xy" = 7 bytes)
        // 576: invalid UTF-8 0xFF 0xFE
        let data = r#"
  (data (i32.const 512) "evil")
  (data (i32.const 544) "a\e2\80\aebxy")
  (data (i32.const 576) "\ff\fe")
"#;
        let wasm = clipboard_wat(body, data);
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        };
        let move_ev = AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 2,
            b: 2,
            c: 0,
        };

        let r = host.step_abi_app(s1.id(), inst1, 1, 1, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-9", "-9"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 2, 2, vec![move_ev])
            .unwrap();
        assert_eq!(r.logs, vec!["-9"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 3, 3, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["13", "-9"]);

        // s2 no tiene foco aunque tenga un clic.
        let r = host
            .step_abi_app(s2.id(), inst2, 4, 4, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-5"]);

        // HostDialog bloquea incluso a la sesión enfocada.
        host.enter_host_dialog().unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 4, 5, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-5"]);
        host.leave_host_dialog_to(Some(s1.id())).unwrap();

        // Buffer insuficiente, OOB, bidi, UTF-8 inválido y exceso > 64 KiB.
        let r = host
            .step_abi_app(s1.id(), inst1, 5, 6, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-4"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 6, 7, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-2"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 7, 8, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-3"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 8, 9, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-3"]);

        let r = host
            .step_abi_app(s1.id(), inst1, 9, 10, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-4"]);

        // Portapapeles original no se corrompió.
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("secreto-tab-1")
        );

        host.shutdown();
        assert_eq!(host.host_clipboard_text().unwrap(), None);
    }

    trait PipeExt: Sized {
        fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
            f(self)
        }
    }
    impl<T> PipeExt for T {}
}
