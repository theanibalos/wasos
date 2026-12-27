use wasos_protocol::NavError;

#[cfg(feature = "nav")]
fn boot_output(features: &str) -> String {
    let isolated_target = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("nav-boot");
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_remove("CARGO_TARGET_DIR")
        .args(["run", "--quiet", "--offline", "--locked", "--target-dir"])
        .arg(&isolated_target)
        .args(["--no-default-features", "--features", features])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(feature = "nav")]
fn file_fingerprint(path: &std::path::Path) -> (u64, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::io::Read;

    let mut file = std::fs::File::open(path).expect("abrir CARGO_BIN_EXE_wasos-app");
    let len = file.metadata().expect("metadata").len();
    let mut hasher = DefaultHasher::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).expect("leer binario");
        if n == 0 {
            break;
        }
        buf[..n].hash(&mut hasher);
    }
    (len, hasher.finish())
}

#[test]
fn nav_feature() {
    #[cfg(not(feature = "nav"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&12));
        assert_eq!(host.nav_stats(), Err(NavError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(host.nav_current(s.id()), Err(NavError::Unavailable));
    }

    #[cfg(feature = "nav")]
    {
        use wasos_protocol::{AppRoute, VerifiedOrigin};

        let bin_path = std::path::Path::new(env!("CARGO_BIN_EXE_wasos-app"));
        let before = file_fingerprint(bin_path);
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("nav", "WasOS: 1 providers\nprovider 12\n"),
            ("alpha,nav", "WasOS: 2 providers\nprovider 1\nprovider 12\n"),
            ("beta,nav", "WasOS: 2 providers\nprovider 2\nprovider 12\n"),
            (
                "alpha,beta,nav",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 12\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
            assert_eq!(
                file_fingerprint(bin_path),
                before,
                "boot_output({features:?}) sobrescribió CARGO_BIN_EXE_wasos-app"
            );
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs",
            feature = "net",
            feature = "https"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav"
                ),
                "WasOS: 11 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\n"
            );
            assert_eq!(
                file_fingerprint(bin_path),
                before,
                "boot_output con 11 features sobrescribió CARGO_BIN_EXE_wasos-app"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.nav_stats(), Err(NavError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&12));
        assert!(host.install_nav().is_err());

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        let entry = host
            .host_navigate(
                s1_id,
                VerifiedOrigin::https("blog.example", None).unwrap(),
                AppRoute::parse("/post").unwrap(),
            )
            .unwrap();
        assert_eq!(
            host.nav_stats(),
            Ok(wasos_app::NavStats { active_sessions: 1 })
        );
        assert_eq!(
            host.nav_validate_generation(s1_id, entry.generation),
            Ok(())
        );

        drop(s1);
        assert_eq!(
            host.nav_stats(),
            Ok(wasos_app::NavStats { active_sessions: 0 })
        );
        assert_eq!(
            host.nav_validate_generation(s1_id, entry.generation),
            Err(NavError::StaleGeneration)
        );
    }
}

#[cfg(feature = "nav")]
#[test]
fn shared_article() {
    use wasos_protocol::{AppRoute, NavMode, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let blog = VerifiedOrigin::https("blog.example", None).unwrap();

    let s1 = host.open_session().unwrap();
    let s1_id = s1.id();

    let deep = AppRoute::parse("/articles/wasos?lang=es#intro").unwrap();
    let e0 = host.host_navigate(s1_id, blog.clone(), deep).unwrap();
    assert_eq!(e0.origin, blog);
    assert_eq!(e0.route.as_relative_url(), "/articles/wasos?lang=es#intro");

    let e1 = host
        .app_route(
            s1_id,
            e0.generation,
            NavMode::Push,
            "/articles/wasos?lang=es#comments",
        )
        .unwrap();
    assert_eq!(e1.origin, blog);
    assert_eq!(
        e1.route.as_relative_url(),
        "/articles/wasos?lang=es#comments"
    );
    assert_eq!(host.nav_history_len(s1_id), Ok(2));

    let e2 = host
        .app_route(
            s1_id,
            e0.generation,
            NavMode::Replace,
            "/articles/wasos?lang=es#summary",
        )
        .unwrap();
    assert_eq!(e2.origin, blog);
    assert_eq!(
        e2.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );
    assert_eq!(host.nav_history_len(s1_id), Ok(2));

    let reloaded = host.nav_reload(s1_id).unwrap();
    assert!(reloaded.generation > e0.generation);
    assert_eq!(reloaded.origin, blog);
    assert_eq!(
        reloaded.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );

    let back = host.nav_back(s1_id).unwrap().unwrap();
    assert!(back.generation > reloaded.generation);
    assert_eq!(
        back.route.as_relative_url(),
        "/articles/wasos?lang=es#intro"
    );
    assert_eq!(host.nav_back(s1_id), Ok(None));

    let forward = host.nav_forward(s1_id).unwrap().unwrap();
    assert!(forward.generation > back.generation);
    assert_eq!(
        forward.route.as_relative_url(),
        "/articles/wasos?lang=es#summary"
    );
    assert_eq!(host.nav_forward(s1_id), Ok(None));

    drop(s1);
    assert_eq!(
        host.nav_stats(),
        Ok(wasos_app::NavStats { active_sessions: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "nav")]
#[test]
fn navigation_race() {
    use wasos_protocol::{AppRoute, NavLimits, NavMode, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_nav());
    host.install_nav_with_limits(NavLimits::new(3, 4).unwrap())
        .unwrap();

    let s_race = host.open_session().unwrap();
    let s_other = host.open_session().unwrap();
    let race_id = s_race.id();
    let other_id = s_other.id();

    let blog = VerifiedOrigin::https("blog.example", None).unwrap();
    let docs = VerifiedOrigin::https("docs.example", None).unwrap();

    let e_old = host
        .host_navigate(race_id, blog.clone(), AppRoute::parse("/post/1").unwrap())
        .unwrap();
    let e_other = host
        .host_navigate(other_id, docs.clone(), AppRoute::parse("/guide").unwrap())
        .unwrap();

    // 1. Intento de suplantación de identidad desde ruta de la app.
    for (bad, expected) in [
        ("https://bank.example/login", NavError::OriginSpoofAttempt),
        ("//bank.example/x", NavError::OriginSpoofAttempt),
        ("javascript:alert(1)", NavError::OriginSpoofAttempt),
        ("/@bank.example", NavError::OriginSpoofAttempt),
    ] {
        assert_eq!(
            host.app_route(race_id, e_old.generation, NavMode::Push, bad),
            Err(expected)
        );
    }
    let cur = host.nav_current(race_id).unwrap().unwrap();
    assert_eq!(cur.origin, blog);
    assert_eq!(cur.route.as_relative_url(), "/post/1");

    // 2. Inundación de historial acotado.
    host.app_route(race_id, e_old.generation, NavMode::Push, "/p2")
        .unwrap();
    host.app_route(race_id, e_old.generation, NavMode::Push, "/p3")
        .unwrap();
    assert_eq!(
        host.app_route(race_id, e_old.generation, NavMode::Push, "/p4"),
        Err(NavError::HistoryLimitReached)
    );
    assert_eq!(host.nav_history_len(race_id), Ok(3));

    // 3. Cambio de origen por el host e invalidación de la generación anterior.
    host.nav_back(race_id).unwrap().unwrap();
    let news = VerifiedOrigin::https("news.example", None).unwrap();
    let e_new = host
        .host_navigate(race_id, news.clone(), AppRoute::parse("/top").unwrap())
        .unwrap();
    assert_eq!(
        host.app_route(race_id, e_old.generation, NavMode::Push, "/late"),
        Err(NavError::StaleGeneration)
    );
    assert_eq!(
        host.nav_validate_generation(race_id, e_old.generation),
        Err(NavError::StaleGeneration)
    );
    let active_after_race = host.nav_current(race_id).unwrap().unwrap();
    assert_eq!(active_after_race.origin, news);
    assert_eq!(active_after_race.route.as_relative_url(), "/top");

    // 4. Cierre de sesión deja obsoleta también la generación más reciente.
    drop(s_race);
    assert_eq!(
        host.nav_validate_generation(race_id, e_new.generation),
        Err(NavError::StaleGeneration)
    );
    assert_eq!(
        host.app_route(race_id, e_new.generation, NavMode::Replace, "/closed"),
        Err(NavError::SessionNotFound)
    );

    // 5. La otra pestaña/sesión sana continúa progresando sin interferencias.
    assert_eq!(
        host.nav_validate_generation(other_id, e_other.generation),
        Ok(())
    );
    let healthy_next = host
        .app_route(other_id, e_other.generation, NavMode::Push, "/guide#api")
        .unwrap();
    assert_eq!(healthy_next.origin, docs);
    assert_eq!(healthy_next.route.as_relative_url(), "/guide#api");

    drop(s_other);
    assert_eq!(
        host.nav_stats(),
        Ok(wasos_app::NavStats { active_sessions: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}
