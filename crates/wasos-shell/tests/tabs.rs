use wasos_protocol::{SessionId, ShellError, TabId, VerifiedOrigin};
use wasos_shell::{TabManager, TabState};

#[test]
fn tab_lifecycle() {
    let mut tabs = TabManager::with_limit(3);
    assert_eq!(tabs.limit(), 3);
    assert!(tabs.is_empty());
    assert_eq!(tabs.active_id(), None);

    let o1 = VerifiedOrigin::local("a.wasm").unwrap();
    let o2 = VerifiedOrigin::https("example.com", None).unwrap();
    let o3 = VerifiedOrigin::local("c.wasm").unwrap();

    let t1 = tabs.open(SessionId(1), o1.clone()).unwrap();
    let t2 = tabs.open(SessionId(2), o2.clone()).unwrap();
    let t3 = tabs.open(SessionId(3), o3.clone()).unwrap();

    assert!(t1 < t2 && t2 < t3);
    assert_eq!(tabs.len(), 3);
    assert_eq!(tabs.active_id(), Some(t3));
    assert_eq!(tabs.state(t3), Some(TabState::Active));
    assert_eq!(tabs.state(t1), Some(TabState::Background));
    assert_eq!(tabs.state(t2), Some(TabState::Background));

    let active = tabs.active().unwrap();
    assert_eq!(active.id(), t3);
    assert_eq!(active.session(), SessionId(3));
    assert_eq!(active.origin(), &o3);

    tabs.activate(t1).unwrap();
    assert_eq!(tabs.active_id(), Some(t1));
    assert_eq!(tabs.state(t1), Some(TabState::Active));
    assert_eq!(tabs.state(t3), Some(TabState::Background));

    assert_eq!(tabs.close(t2), Some(SessionId(2)));
    assert_eq!(tabs.active_id(), Some(t1));
    assert_eq!(tabs.state(t2), Some(TabState::Closed));
    assert_eq!(tabs.len(), 2);

    assert_eq!(tabs.close(t1), Some(SessionId(1)));
    assert_eq!(tabs.active_id(), Some(t3));
    assert_eq!(tabs.state(t3), Some(TabState::Active));
    assert_eq!(tabs.len(), 1);

    let o4 = VerifiedOrigin::local("d.wasm").unwrap();
    let t4 = tabs.open(SessionId(4), o4).unwrap();
    assert!(t4 > t3);
    assert_eq!(tabs.active_id(), Some(t4));
    assert_eq!(tabs.len(), 2);

    assert_eq!(tabs.close(t4), Some(SessionId(4)));
    assert_eq!(tabs.close(t3), Some(SessionId(3)));
    assert_eq!(tabs.active_id(), None);
    assert!(tabs.is_empty());
}

#[test]
fn tab_limits() {
    let mut zero = TabManager::with_limit(0);
    let o1 = VerifiedOrigin::local("a.wasm").unwrap();
    assert_eq!(
        zero.open(SessionId(1), o1.clone()),
        Err(ShellError::TabLimitReached)
    );
    assert!(zero.is_empty());

    let mut tabs = TabManager::with_limit(2);
    let o2 = VerifiedOrigin::https("example.com", None).unwrap();
    let o3 = VerifiedOrigin::local("c.wasm").unwrap();

    let t1 = tabs.open(SessionId(1), o1).unwrap();
    let t2 = tabs.open(SessionId(2), o2).unwrap();
    assert_eq!(
        tabs.open(SessionId(3), o3.clone()),
        Err(ShellError::TabLimitReached)
    );
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active_id(), Some(t2));

    for missing in [TabId(0), TabId(99)] {
        assert_eq!(tabs.activate(missing), Err(ShellError::TabNotFound));
        assert_eq!(tabs.get(missing), Err(ShellError::TabNotFound));
        assert_eq!(tabs.state(missing), None);
        assert_eq!(tabs.close(missing), None);
    }

    assert_eq!(tabs.close(t1), Some(SessionId(1)));
    assert_eq!(tabs.close(t1), None);
    assert_eq!(tabs.active_id(), Some(t2));

    assert_eq!(tabs.activate(t1), Err(ShellError::TabClosed));
    assert_eq!(tabs.get(t1), Err(ShellError::TabClosed));
    assert_eq!(tabs.state(t1), Some(TabState::Closed));

    let t3 = tabs.open(SessionId(3), o3).unwrap();
    assert_ne!(t3, t1);
    assert!(t3 > t2);
    assert_eq!(tabs.get(t1), Err(ShellError::TabClosed));

    assert_eq!(tabs.close_all(), vec![SessionId(2), SessionId(3)]);
    assert_eq!(tabs.active_id(), None);
    assert!(tabs.is_empty());
    assert_eq!(tabs.close_all(), Vec::<SessionId>::new());
}
