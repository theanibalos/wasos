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
