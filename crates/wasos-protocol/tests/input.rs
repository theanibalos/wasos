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
