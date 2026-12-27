use wasos_input::InputRouter;
use wasos_protocol::{
    FocusTarget, InputError, InputEvent, InputLimits, KeyAction, PointerAction, SessionId,
};

#[test]
fn input_routing() {
    let default_router = InputRouter::default();
    assert_eq!(default_router.focus(), FocusTarget::None);
    assert_eq!(default_router.total_queued(), 0);

    let limits = InputLimits::new(3, 6, 16).unwrap();
    let mut router = InputRouter::with_limits(limits).unwrap();
    let s1 = SessionId(1);

    router.focus_session(s1).unwrap();
    assert_eq!(router.focus(), FocusTarget::Session(s1));

    let e1 = InputEvent::key(65, KeyAction::Down).unwrap();
    let e2 = InputEvent::pointer(12, 64, PointerAction::Move);
    let e3 = InputEvent::text("ok").unwrap();

    assert_eq!(router.dispatch(e1.clone()), Ok(s1));
    assert_eq!(router.dispatch(e2.clone()), Ok(s1));
    assert_eq!(router.dispatch(e3.clone()), Ok(s1));
    assert_eq!(router.queued_for(s1), 3);
    assert_eq!(router.total_queued(), 3);

    assert_eq!(router.poll(s1), Ok(Some(e1.clone())));
    assert_eq!(router.poll(s1), Ok(Some(e2)));
    assert_eq!(router.poll(s1), Ok(Some(e3)));
    assert_eq!(router.poll(s1), Ok(None));
    assert_eq!(router.queued_for(s1), 0);
    assert_eq!(router.total_queued(), 0);

    assert_eq!(router.dispatch(e1.clone()), Ok(s1));
    assert_eq!(router.poll(s1), Ok(Some(e1)));
}

#[test]
fn input_limits() {
    let invalid = InputLimits {
        max_queue_per_session: 4,
        max_total_queued: 2,
        max_text_chars: 16,
    };
    assert!(matches!(
        InputRouter::with_limits(invalid),
        Err(InputError::InvalidLimits)
    ));

    let limits = InputLimits::new(2, 2, 4).unwrap();
    let mut router = InputRouter::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    assert_eq!(
        router.dispatch(InputEvent::key(1, KeyAction::Down).unwrap()),
        Err(InputError::NoFocus)
    );
    assert_eq!(router.poll(s1), Err(InputError::NotFocused));

    router.focus_session(s1).unwrap();
    assert_eq!(
        router.dispatch(InputEvent::Key {
            code: 0,
            action: KeyAction::Down,
            scancode: 0,
            mods: 0,
        }),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        router.dispatch(InputEvent::Text("12345".to_owned())),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(
        router.dispatch(InputEvent::Text("\u{202E}a".to_owned())),
        Err(InputError::InvalidEvent)
    );
    assert_eq!(router.total_queued(), 0);

    let k1 = InputEvent::key(10, KeyAction::Down).unwrap();
    let k2 = InputEvent::key(11, KeyAction::Up).unwrap();
    let k3 = InputEvent::key(12, KeyAction::Down).unwrap();
    assert_eq!(router.dispatch(k1.clone()), Ok(s1));
    assert_eq!(router.dispatch(k2.clone()), Ok(s1));
    assert_eq!(router.dispatch(k3), Err(InputError::QueueFull));
    assert_eq!(router.queued_for(s1), 2);
    assert_eq!(router.total_queued(), 2);

    assert_eq!(router.poll(s2), Err(InputError::NotFocused));
    assert_eq!(router.queued_for(s1), 2);
    assert_eq!(router.poll(s1), Ok(Some(k1)));
    assert_eq!(router.poll(s1), Ok(Some(k2)));

    router.clear_focus();
    assert_eq!(router.focus(), FocusTarget::None);
    assert_eq!(router.poll(s1), Err(InputError::NotFocused));
}
