use wasos_protocol::{
    AppRoute, HistoryEntry, MAX_ROUTE_LEN, NavError, NavGeneration, NavLimits, NavMode,
    VerifiedOrigin,
};

#[test]
fn nav_types() {
    assert_eq!(MAX_ROUTE_LEN, 512);
    let r = AppRoute::parse("/articles/wasos?lang=es&view=full#sec-2").unwrap();
    assert_eq!(r.path(), "/articles/wasos");
    assert_eq!(r.query(), Some("lang=es&view=full"));
    assert_eq!(r.fragment(), Some("sec-2"));
    assert_eq!(
        r.as_relative_url(),
        "/articles/wasos?lang=es&view=full#sec-2"
    );

    let root = AppRoute::parse("/").unwrap();
    assert_eq!(root.path(), "/");
    assert_eq!(root.query(), None);
    assert_eq!(root.fragment(), None);

    let limits = NavLimits::default();
    assert_eq!(limits.max_history_per_session, 64);
    assert_eq!(limits.max_sessions, 32);

    let custom = NavLimits::new(8, 4).unwrap();
    assert_eq!(custom.max_history_per_session, 8);
    assert_eq!(custom.max_sessions, 4);

    let entry = HistoryEntry {
        origin: VerifiedOrigin::https("blog.example", None).unwrap(),
        route: r,
        generation: NavGeneration(1),
    };
    assert_eq!(entry.generation, NavGeneration(1));
    assert_ne!(NavMode::Push, NavMode::Replace);
}

#[test]
fn malformed_route() {
    assert_eq!(
        AppRoute::parse("https://evil.example/article"),
        Err(NavError::OriginSpoofAttempt)
    );
    assert_eq!(
        AppRoute::parse("//evil.example/article"),
        Err(NavError::OriginSpoofAttempt)
    );
    assert_eq!(
        AppRoute::parse("javascript:alert(1)"),
        Err(NavError::OriginSpoofAttempt)
    );
    assert_eq!(
        AppRoute::parse("/@evil.example/secret"),
        Err(NavError::OriginSpoofAttempt)
    );
    assert_eq!(
        AppRoute::parse("/host:8080/admin"),
        Err(NavError::OriginSpoofAttempt)
    );

    assert_eq!(AppRoute::parse(""), Err(NavError::InvalidRoute));
    assert_eq!(
        AppRoute::parse("articles/no-slash"),
        Err(NavError::InvalidRoute)
    );
    assert_eq!(AppRoute::parse("/a/../secret"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a/./b"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a/%2e%2e/b"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a/%2fb"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a\\b"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a//b"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a\nb"), Err(NavError::InvalidRoute));
    assert_eq!(AppRoute::parse("/a\u{202e}b"), Err(NavError::InvalidRoute));

    let too_long = format!("/{}", "a".repeat(MAX_ROUTE_LEN));
    assert_eq!(AppRoute::parse(&too_long), Err(NavError::InvalidRoute));

    assert_eq!(NavLimits::new(0, 4), Err(NavError::InvalidLimits));
    assert_eq!(NavLimits::new(4, 0), Err(NavError::InvalidLimits));
}
