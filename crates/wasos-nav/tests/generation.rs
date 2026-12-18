use wasos_nav::{NAV_PROVIDER_ID, NavManager};
use wasos_protocol::{AppRoute, NavError, NavMode, Provider, SessionId, VerifiedOrigin};

#[test]
fn nav_generation_lifecycle() {
    assert_eq!(NAV_PROVIDER_ID, 12);
    let mut nav = NavManager::new();
    assert_eq!(nav.id(), 12);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let origin_a = VerifiedOrigin::https("a.example", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.example", None).unwrap();

    let e1 = nav
        .host_navigate(s1, origin_a, AppRoute::parse("/one").unwrap())
        .unwrap();
    let e2 = nav
        .host_navigate(s2, origin_b, AppRoute::parse("/two").unwrap())
        .unwrap();
    assert!(e2.generation > e1.generation);
    assert_eq!(nav.validate_generation(s1, e1.generation), Ok(()));
    assert_eq!(nav.validate_generation(s2, e2.generation), Ok(()));

    let reloaded = nav.reload(s1).unwrap();
    assert!(reloaded.generation > e2.generation);
    assert_eq!(nav.validate_generation(s1, reloaded.generation), Ok(()));

    nav.close_session(s1);
    nav.close_session(s1);
    assert_eq!(nav.active_sessions(), 1);
    assert_eq!(nav.current(s1), None);
    assert_eq!(nav.validate_generation(s2, e2.generation), Ok(()));

    nav.stop();
    assert_eq!(nav.active_sessions(), 0);
    let e3 = nav
        .host_navigate(
            s1,
            VerifiedOrigin::https("c.example", None).unwrap(),
            AppRoute::parse("/fresh").unwrap(),
        )
        .unwrap();
    assert!(e3.generation > reloaded.generation);
}

#[test]
fn nav_stale_generation() {
    let mut nav = NavManager::new();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let origin_a = VerifiedOrigin::https("a.example", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.example", None).unwrap();

    let old = nav
        .host_navigate(s1, origin_a, AppRoute::parse("/old").unwrap())
        .unwrap();
    let healthy = nav
        .host_navigate(s2, origin_b.clone(), AppRoute::parse("/ok").unwrap())
        .unwrap();

    let newer = nav
        .host_navigate(
            s1,
            VerifiedOrigin::https("next.example", None).unwrap(),
            AppRoute::parse("/new").unwrap(),
        )
        .unwrap();
    assert!(newer.generation > old.generation);

    assert_eq!(
        nav.validate_generation(s1, old.generation),
        Err(NavError::StaleGeneration)
    );
    assert_eq!(
        nav.app_route(s1, old.generation, NavMode::Push, "/late"),
        Err(NavError::StaleGeneration)
    );
    assert_eq!(
        nav.current(s1).unwrap().origin,
        VerifiedOrigin::https("next.example", None).unwrap()
    );

    nav.close_session(s1);
    assert_eq!(
        nav.validate_generation(s1, newer.generation),
        Err(NavError::StaleGeneration)
    );
    assert_eq!(
        nav.app_route(s1, newer.generation, NavMode::Replace, "/closed"),
        Err(NavError::SessionNotFound)
    );

    // Sesión sana intacta.
    assert_eq!(nav.validate_generation(s2, healthy.generation), Ok(()));
    assert_eq!(
        nav.app_route(s2, healthy.generation, NavMode::Push, "/next")
            .unwrap()
            .origin,
        origin_b
    );
}
