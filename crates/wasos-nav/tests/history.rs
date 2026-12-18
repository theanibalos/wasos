use wasos_nav::NavManager;
use wasos_protocol::{AppRoute, NavError, NavLimits, NavMode, SessionId, VerifiedOrigin};

#[test]
fn nav_history() {
    let mut nav = NavManager::new();
    let s1 = SessionId(1);
    let blog = VerifiedOrigin::https("blog.example", None).unwrap();
    let deep = AppRoute::parse("/articles/wasos?lang=es#intro").unwrap();

    let e0 = nav.host_navigate(s1, blog.clone(), deep).unwrap();
    assert_eq!(e0.origin, blog);
    assert_eq!(e0.route.as_relative_url(), "/articles/wasos?lang=es#intro");
    let g0 = e0.generation;

    let e1 = nav
        .app_route(s1, g0, NavMode::Push, "/articles/wasos?lang=es#comments")
        .unwrap();
    assert_eq!(e1.origin, blog);
    assert_eq!(
        e1.route.as_relative_url(),
        "/articles/wasos?lang=es#comments"
    );
    assert_eq!(nav.history_len(s1), 2);

    let e2 = nav
        .app_route(s1, g0, NavMode::Replace, "/articles/wasos?lang=es#summary")
        .unwrap();
    assert_eq!(e2.origin, blog);
    assert_eq!(
        e2.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );
    assert_eq!(nav.history_len(s1), 2);

    let reloaded = nav.reload(s1).unwrap();
    assert!(reloaded.generation > g0);
    assert_eq!(reloaded.origin, blog);
    assert_eq!(
        reloaded.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );

    let prev = nav.back(s1).unwrap().unwrap();
    assert!(prev.generation > reloaded.generation);
    assert_eq!(
        prev.route.as_relative_url(),
        "/articles/wasos?lang=es#intro"
    );
    assert_eq!(nav.back(s1).unwrap(), None);

    let next = nav.forward(s1).unwrap().unwrap();
    assert!(next.generation > prev.generation);
    assert_eq!(
        next.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );
    assert_eq!(nav.forward(s1).unwrap(), None);

    // Push después de retroceder descarta la rama futura.
    let after_back = nav.back(s1).unwrap().unwrap();
    let branch = nav
        .app_route(s1, after_back.generation, NavMode::Push, "/about")
        .unwrap();
    assert_eq!(branch.route.as_relative_url(), "/about");
    assert_eq!(nav.history_len(s1), 2);
    assert_eq!(nav.forward(s1).unwrap(), None);
}

#[test]
fn nav_origin_guard() {
    let limits = NavLimits::new(3, 2).unwrap();
    let mut nav = NavManager::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    let entry = nav
        .host_navigate(s1, origin.clone(), AppRoute::parse("/home").unwrap())
        .unwrap();

    for (malicious, expected) in [
        ("https://evil.example/a", NavError::OriginSpoofAttempt),
        ("//evil.example/a", NavError::OriginSpoofAttempt),
        ("javascript:alert(1)", NavError::OriginSpoofAttempt),
        ("/@evil.example", NavError::OriginSpoofAttempt),
        ("/a/../secret", NavError::InvalidRoute),
        ("/a//b", NavError::InvalidRoute),
    ] {
        assert_eq!(
            nav.app_route(s1, entry.generation, NavMode::Push, malicious),
            Err(expected)
        );
    }
    let current = nav.current(s1).unwrap();
    assert_eq!(current.origin, origin);
    assert_eq!(current.route.as_relative_url(), "/home");

    nav.app_route(s1, entry.generation, NavMode::Push, "/p2")
        .unwrap();
    nav.app_route(s1, entry.generation, NavMode::Push, "/p3")
        .unwrap();
    assert_eq!(
        nav.app_route(s1, entry.generation, NavMode::Push, "/p4"),
        Err(NavError::HistoryLimitReached)
    );
    assert_eq!(nav.history_len(s1), 3);

    // Límite de sesiones simultáneas acotado.
    let s2 = SessionId(2);
    let s3 = SessionId(3);
    nav.host_navigate(s2, origin.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    assert_eq!(
        nav.host_navigate(s3, origin, AppRoute::parse("/").unwrap()),
        Err(NavError::HistoryLimitReached)
    );
    assert_eq!(nav.active_sessions(), 2);
}
