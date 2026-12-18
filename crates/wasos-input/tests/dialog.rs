use wasos_input::{INPUT_PROVIDER_ID, InputRouter};
use wasos_protocol::{FocusTarget, InputError, InputEvent, KeyAction, Provider, SessionId};

#[test]
fn dialog_focus() {
    assert_eq!(INPUT_PROVIDER_ID, 8);

    let mut router = InputRouter::default();
    assert_eq!(Provider::id(&router), 8);

    let s1 = SessionId(1);
    let s2 = SessionId(2);

    router.focus_session(s1).unwrap();
    router.enter_host_dialog();
    router.enter_host_dialog();
    assert_eq!(router.focus(), FocusTarget::HostDialog);

    router.leave_host_dialog(Some(s1));
    assert_eq!(router.focus(), FocusTarget::Session(s1));
    let ev = InputEvent::key(65, KeyAction::Down).unwrap();
    assert_eq!(router.dispatch(ev.clone()), Ok(s1));
    assert_eq!(router.poll(s1), Ok(Some(ev.clone())));

    router.enter_host_dialog();
    router.leave_host_dialog(None);
    assert_eq!(router.focus(), FocusTarget::None);

    router.focus_session(s1).unwrap();
    assert_eq!(router.dispatch(ev.clone()), Ok(s1));
    router.close_session(s1);
    router.close_session(s1);
    assert_eq!(router.focus(), FocusTarget::None);
    assert_eq!(router.total_queued(), 0);

    router.focus_session(s2).unwrap();
    assert_eq!(router.dispatch(ev), Ok(s2));
    Provider::stop(&mut router);
    assert_eq!(router.focus(), FocusTarget::None);
    assert_eq!(router.total_queued(), 0);
}

#[test]
fn queued_theft() {
    let mut router = InputRouter::default();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    let e1 = InputEvent::key(65, KeyAction::Down).unwrap();
    let e2 = InputEvent::text("secret").unwrap();
    let e3 = InputEvent::key(66, KeyAction::Up).unwrap();

    router.focus_session(s1).unwrap();
    assert_eq!(router.dispatch(e1.clone()), Ok(s1));
    assert_eq!(router.dispatch(e2.clone()), Ok(s1));
    assert_eq!(router.queued_for(s1), 2);

    router.focus_session(s2).unwrap();
    assert_eq!(router.queued_for(s1), 0);
    assert_eq!(router.total_queued(), 0);
    assert_eq!(router.poll(s1), Err(InputError::NotFocused));
    assert_eq!(router.poll(s2), Ok(None));

    assert_eq!(router.dispatch(e1), Ok(s2));
    assert_eq!(router.dispatch(e2), Ok(s2));
    router.enter_host_dialog();
    assert_eq!(router.queued_for(s2), 0);
    assert_eq!(router.total_queued(), 0);

    assert_eq!(
        router.dispatch(e3.clone()),
        Err(InputError::HostDialogActive)
    );
    assert_eq!(router.total_queued(), 0);
    assert_eq!(router.poll(s1), Err(InputError::HostDialogActive));
    assert_eq!(router.poll(s2), Err(InputError::HostDialogActive));
    assert_eq!(router.focus_session(s1), Err(InputError::HostDialogActive));
    assert_eq!(router.focus_session(s2), Err(InputError::HostDialogActive));

    router.leave_host_dialog(Some(s2));
    assert_eq!(router.poll(s2), Ok(None));
    assert_eq!(router.dispatch(e3.clone()), Ok(s2));
    assert_eq!(router.poll(s1), Err(InputError::NotFocused));
    assert_eq!(router.poll(s2), Ok(Some(e3)));
}
