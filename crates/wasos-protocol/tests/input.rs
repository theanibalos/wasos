use wasos_protocol::{
    FocusTarget, InputError, InputEvent, InputLimits, KeyAction, MAX_INPUT_TEXT, PointerAction,
    SessionId,
};

#[test]
fn input_types() {
    assert_eq!(MAX_INPUT_TEXT, 64);

    let key = InputEvent::key(65, KeyAction::Down).unwrap();
    let ptr = InputEvent::pointer(10, 20, PointerAction::Move);
    let txt = InputEvent::text("hola").unwrap();
    assert_ne!(key, ptr);
    assert_ne!(ptr, txt);

    assert_eq!(FocusTarget::None, FocusTarget::None);
    assert_ne!(FocusTarget::Session(SessionId(1)), FocusTarget::HostDialog);

    let defaults = InputLimits::default();
    assert_eq!(defaults.max_queue_per_session, 64);
    assert_eq!(defaults.max_total_queued, 256);
    assert_eq!(defaults.max_text_chars, MAX_INPUT_TEXT);

    let custom = InputLimits::new(8, 16, 32).unwrap();
    assert!(key.validate(custom.max_text_chars).is_ok());
    assert!(ptr.validate(custom.max_text_chars).is_ok());
    assert!(txt.validate(custom.max_text_chars).is_ok());
    assert_eq!(
        InputEvent::text(&"a".repeat(32)).unwrap().validate(32),
        Ok(())
    );
}

#[test]
fn malformed_input() {
    assert_eq!(InputLimits::new(0, 16, 32), Err(InputError::InvalidLimits));
    assert_eq!(InputLimits::new(8, 0, 32), Err(InputError::InvalidLimits));
    assert_eq!(InputLimits::new(8, 16, 0), Err(InputError::InvalidLimits));
    assert_eq!(InputLimits::new(8, 7, 32), Err(InputError::InvalidLimits));
    assert_eq!(
        InputLimits::new(8, 16, MAX_INPUT_TEXT + 1),
        Err(InputError::InvalidLimits)
    );

    assert_eq!(
        InputEvent::key(0, KeyAction::Down),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::Key {
            code: 0,
            action: KeyAction::Up,
            scancode: 0,
            mods: 0,
        }
        .validate(MAX_INPUT_TEXT),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(InputEvent::text(""), Err(InputError::InvalidEvent));
    assert_eq!(InputEvent::text("a\nb"), Err(InputError::InvalidEvent));
    assert_eq!(InputEvent::text("a\0b"), Err(InputError::InvalidEvent));
    assert_eq!(
        InputEvent::text("ok\u{202E}evil"),
        Err(InputError::InvalidEvent)
    );
    let over = "x".repeat(MAX_INPUT_TEXT + 1);
    assert_eq!(InputEvent::text(&over), Err(InputError::InvalidEvent));
    assert_eq!(
        InputEvent::Text("abcde".to_owned()).validate(4),
        Err(InputError::InvalidEvent)
    );
}

#[test]
fn ime_and_clipboard_contract_valid() {
    use wasos_protocol::{
        AbiEvent, AbiEventKind, ClipboardLimits, MAX_CLIPBOARD_BYTES, MAX_IME_BYTES,
        validate_clipboard_text,
    };

    assert_eq!(MAX_IME_BYTES, 256);
    assert_eq!(MAX_CLIPBOARD_BYTES, 64 * 1024);

    let clear = InputEvent::ime_preedit("", 0).unwrap();
    assert_eq!(
        AbiEvent::from_input_event(&clear),
        vec![AbiEvent {
            kind: AbiEventKind::ImePreedit,
            a: 0,
            b: 0,
            c: 0,
        }]
    );

    let pre = InputEvent::ime_preedit("かな", 3).unwrap();
    let encoded = AbiEvent::from_input_event(&pre);
    assert_eq!(
        encoded,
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
    for ev in encoded {
        let raw = ev.encode();
        assert_eq!(AbiEvent::decode(&raw), Ok(ev));
    }

    let cancel = InputEvent::ime_cancel();
    let c_ev = AbiEvent::from_input_event(&cancel);
    assert_eq!(
        c_ev,
        vec![AbiEvent {
            kind: AbiEventKind::ImeCancel,
            a: 0,
            b: 0,
            c: 0,
        }]
    );
    assert_eq!(AbiEvent::decode(&c_ev[0].encode()), Ok(c_ev[0]));

    let commit = InputEvent::ime_commit("café🚀").unwrap();
    let text_events = AbiEvent::from_input_event(&commit);
    assert_eq!(text_events.len(), 5);
    assert!(text_events.iter().all(|e| e.kind == AbiEventKind::Text));
    assert_eq!(text_events[4].c, '🚀' as u32);

    let limits = ClipboardLimits::default();
    assert_eq!(limits.max_bytes, MAX_CLIPBOARD_BYTES);
    assert_eq!(ClipboardLimits::new(128).unwrap().max_bytes, 128);
    assert_eq!(validate_clipboard_text("", limits.max_bytes), Ok(()));
    assert_eq!(
        validate_clipboard_text("línea 1\tvalor\nlínea 2 🚀", limits.max_bytes),
        Ok(())
    );
}

#[test]
fn malformed_ime_and_clipboard_rejected() {
    use wasos_protocol::{ClipboardLimits, MAX_CLIPBOARD_BYTES, validate_clipboard_text};

    // Cursor fuera de rango o en medio de carácter multibyte UTF-8.
    assert_eq!(
        InputEvent::ime_preedit("かな", 1),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::ime_preedit("かな", 7),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::ime_preedit("", 1),
        Err(InputError::InvalidEvent)
    );
    // Caracteres de control y bidi/ZWSP prohibidos en IME.
    assert_eq!(
        InputEvent::ime_preedit("a\nb", 0),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::ime_preedit("a\u{202E}b", 0),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(InputEvent::ime_commit(""), Err(InputError::InvalidEvent));
    assert_eq!(
        InputEvent::ime_commit("a\u{200B}b"),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::ime_commit("a\0b"),
        Err(InputError::InvalidEvent)
    );
    // Exceso de bytes UTF-8 (64 emojis * 4 bytes = 256 OK; 65 * 4 = 260 rechazado; también > 256 bytes con chars <= 64).
    let too_many_chars = "a".repeat(MAX_INPUT_TEXT + 1);
    assert_eq!(
        InputEvent::ime_commit(&too_many_chars),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::ime_preedit(&too_many_chars, 0),
        Err(InputError::InvalidEvent)
    );

    // Límites y contenido del portapapeles.
    assert_eq!(ClipboardLimits::new(0), Err(InputError::InvalidLimits));
    assert_eq!(
        ClipboardLimits::new(MAX_CLIPBOARD_BYTES + 1),
        Err(InputError::InvalidLimits)
    );
    assert_eq!(
        validate_clipboard_text(&"a".repeat(MAX_CLIPBOARD_BYTES + 1), MAX_CLIPBOARD_BYTES),
        Err(InputError::InvalidEvent)
    );
    for bad in [
        "a\0b",
        "a\x1b[31mb",
        "a\rb",
        "ok\u{202E}evil",
        "ok\u{200B}zero",
        "\u{FEFF}bom",
    ] {
        assert_eq!(
            validate_clipboard_text(bad, MAX_CLIPBOARD_BYTES),
            Err(InputError::InvalidEvent),
            "debe rechazar {bad:?}"
        );
    }
}

#[test]
fn background_policy_and_gamepad_contract_valid() {
    use wasos_protocol::{
        AbiEvent, AbiEventKind, BackgroundTabPolicy, BackgroundTabScheduler,
        DEFAULT_BACKGROUND_THROTTLE_MS, GamepadEvent, MAX_BACKGROUND_THROTTLE_MS, MAX_GAMEPAD_AXIS,
        MAX_GAMEPAD_AXIS_MILLI, MAX_GAMEPAD_BUTTON, MAX_GAMEPAD_INDEX, TabId,
    };

    assert_eq!(DEFAULT_BACKGROUND_THROTTLE_MS, 1_000);
    assert_eq!(MAX_BACKGROUND_THROTTLE_MS, 60_000);
    assert_eq!(MAX_GAMEPAD_INDEX, 3);
    assert_eq!(MAX_GAMEPAD_BUTTON, 31);
    assert_eq!(MAX_GAMEPAD_AXIS, 7);
    assert_eq!(MAX_GAMEPAD_AXIS_MILLI, 1_000);

    let t1 = TabId(1);
    let t2 = TabId(2);
    let mut paused = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
    assert!(paused.should_step(t1, true, 100));
    assert!(!paused.should_step(t2, false, 100));
    assert!(!paused.should_step(t2, false, 10_000));

    let mut throttled =
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle { interval_ms: 500 }).unwrap();
    assert!(throttled.should_step(t1, true, 1_000));
    // Al pasar a segundo plano respeta el intervalo desde el último frame activo
    assert!(!throttled.should_step(t1, false, 1_200));
    assert!(!throttled.should_step(t1, false, 1_499));
    assert!(throttled.should_step(t1, false, 1_500));
    assert!(!throttled.should_step(t1, false, 1_900));
    assert!(throttled.should_step(t1, false, 2_000));
    // Una pestaña en segundo plano nunca vista obtiene su primer tick y luego espera
    assert!(throttled.should_step(t2, false, 2_000));
    assert!(!throttled.should_step(t2, false, 2_100));
    throttled.forget_tab(t2);
    assert!(throttled.should_step(t2, false, 2_100));

    let btn = InputEvent::gamepad_button(2, 5, true).unwrap();
    assert_eq!(
        btn,
        InputEvent::Gamepad(GamepadEvent::Button {
            pad: 2,
            button: 5,
            pressed: true,
        })
    );
    let btn_ev = AbiEvent::from_input_event(&btn);
    assert_eq!(
        btn_ev,
        vec![AbiEvent {
            kind: AbiEventKind::GamepadButton,
            a: 2,
            b: 5,
            c: 1,
        }]
    );
    assert_eq!(AbiEvent::decode(&btn_ev[0].encode()), Ok(btn_ev[0]));

    let axis = InputEvent::gamepad_axis(0, 1, -750).unwrap();
    let axis_ev = AbiEvent::from_input_event(&axis);
    assert_eq!(
        axis_ev,
        vec![AbiEvent {
            kind: AbiEventKind::GamepadAxis,
            a: 0,
            b: 1,
            c: (-750i32) as u32,
        }]
    );
    assert_eq!(AbiEvent::decode(&axis_ev[0].encode()), Ok(axis_ev[0]));
    assert_eq!(axis_ev[0].c as i32, -750);
}

#[test]
fn malformed_background_policy_and_gamepad_rejected() {
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, MAX_BACKGROUND_THROTTLE_MS, ShellError, TabId,
    };

    assert_eq!(
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle { interval_ms: 0 }).unwrap_err(),
        ShellError::InvalidPolicy
    );
    assert_eq!(
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle {
            interval_ms: MAX_BACKGROUND_THROTTLE_MS + 1,
        })
        .unwrap_err(),
        ShellError::InvalidPolicy
    );

    let mut throttled =
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle { interval_ms: 1_000 }).unwrap();
    let t = TabId(7);
    assert!(throttled.should_step(t, true, 5_000));
    // Retroceso de reloj no debe disparar ejecución adelantada
    assert!(!throttled.should_step(t, false, 4_000));
    assert!(!throttled.should_step(t, false, 5_999));
    assert!(throttled.should_step(t, false, 6_000));

    assert_eq!(
        InputEvent::gamepad_button(4, 0, true),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::gamepad_button(0, 32, false),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::gamepad_axis(4, 0, 0),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::gamepad_axis(0, 8, 0),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::gamepad_axis(0, 0, 1_001),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        InputEvent::gamepad_axis(0, 0, -1_001),
        Err(InputError::InvalidEvent)
    );
}
