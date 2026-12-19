#[test]
fn browser_loader_feature_boundary() {
    #[cfg(not(all(feature = "https", feature = "nav", feature = "cache", feature = "abi")))]
    {
        use wasos_protocol::{LoadError, sha256};
        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();
        let addr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(
            host.navigate_and_load_wasm(
                s.id(),
                addr,
                "https://apps.wasos.local/canvas.wasm",
                160,
                100,
                None,
                None,
            ),
            Err(LoadError::Unavailable)
        );
        assert_ne!(sha256(b"a"), sha256(b"b"));
    }
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod browser_suite {
    use std::collections::BTreeMap;
    use std::path::Path;
    use wasos_https::local_server::LocalDirTlsServer;
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::{
        AbiError, AbiEvent, AbiEventKind, AbiNavRequest, ColorRgba, HttpsError, InputError,
        InputEvent, LoadError, LoadSource, NavDecision, NavMode, PointerAction, Rect,
        VerifiedOrigin,
    };

    fn fixture(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{name}.wasm"));
        std::fs::read(path).unwrap()
    }

    pub fn run_navigate_cache() {
        let pki = TestPki::generate("apps.wasos.local");
        let canvas_bytes = include_bytes!("../../../www/canvas.wasm").to_vec();
        let paddle_bytes = include_bytes!("../../../www/paddle.wasm").to_vec();

        let mut routes = BTreeMap::new();
        routes.insert(
            "/canvas.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: canvas_bytes,
            },
        );
        routes.insert(
            "/paddle.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: paddle_bytes,
            },
        );
        let server = TestTlsServer::start_router(&pki, routes);
        let port = server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("apps.wasos.local", Some(port)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();

        let canvas_url = format!("https://apps.wasos.local:{port}/canvas.wasm");
        let paddle_url = format!("https://apps.wasos.local:{port}/paddle.wasm");

        let first = host
            .navigate_and_load_wasm(sid, server.addr(), &canvas_url, 160, 100, None, None)
            .unwrap();
        assert_eq!(first.source, LoadSource::Downloaded);
        assert_eq!(server.request_count(), 1);
        host.step_interactive_session(sid, first.instance, surf, 16, 100)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 77, 47),
            Ok(Some(ColorRgba::new(0, 235, 140, 255)))
        );

        let second = host
            .navigate_and_load_wasm(
                sid,
                server.addr(),
                &paddle_url,
                160,
                100,
                None,
                Some(first.instance),
            )
            .unwrap();
        assert_eq!(second.source, LoadSource::Downloaded);
        assert_eq!(server.request_count(), 2);
        assert_eq!(
            host.destroy_abi_app(sid, first.instance),
            Err(AbiError::InstanceNotFound)
        );
        host.step_interactive_session(sid, second.instance, surf, 16, 116)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 70, 91),
            Ok(Some(ColorRgba::new(70, 225, 255, 255)))
        );

        let back_entry = host.nav_back(sid).unwrap().unwrap();
        assert_eq!(back_entry.route.path(), "/canvas.wasm");
        let cached = host
            .load_wasm_without_nav(
                sid,
                server.addr(),
                &canvas_url,
                160,
                100,
                Some(first.hash),
                Some(second.instance),
            )
            .unwrap();
        assert_eq!(cached.source, LoadSource::CacheHit);
        assert_eq!(cached.hash, first.hash);
        assert_eq!(server.request_count(), 2);
        host.step_interactive_session(sid, cached.instance, surf, 16, 132)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 77, 47),
            Ok(Some(ColorRgba::new(0, 235, 140, 255)))
        );

        let fwd_entry = host.nav_forward(sid).unwrap().unwrap();
        assert_eq!(fwd_entry.route.path(), "/paddle.wasm");
        let cached_fwd = host
            .load_wasm_without_nav(
                sid,
                server.addr(),
                &paddle_url,
                160,
                100,
                Some(second.hash),
                Some(cached.instance),
            )
            .unwrap();
        assert_eq!(cached_fwd.source, LoadSource::CacheHit);
        assert_eq!(cached_fwd.hash, second.hash);
        assert_eq!(server.request_count(), 2);
        host.step_interactive_session(sid, cached_fwd.instance, surf, 16, 148)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 70, 91),
            Ok(Some(ColorRgba::new(70, 225, 255, 255)))
        );
    }

    pub fn run_attack() {
        let pki = TestPki::generate("apps.wasos.local");
        let untrusted_pki = TestPki::generate("apps.wasos.local");
        let canvas_bytes = include_bytes!("../../../www/canvas.wasm").to_vec();
        let evil_bytes = fixture("import");

        let mut routes = BTreeMap::new();
        routes.insert(
            "/canvas.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: canvas_bytes,
            },
        );
        routes.insert(
            "/evil.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: evil_bytes,
            },
        );
        let server = TestTlsServer::start_router(&pki, routes);
        let rogue_server = TestTlsServer::start(
            &untrusted_pki,
            vec![TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: include_bytes!("../../../www/paddle.wasm").to_vec(),
            }],
        );
        let port = server.addr().port();
        let rogue_port = rogue_server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("apps.wasos.local", Some(port)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();

        let canvas_url = format!("https://apps.wasos.local:{port}/canvas.wasm");
        let healthy = host
            .navigate_and_load_wasm(sid, server.addr(), &canvas_url, 160, 100, None, None)
            .unwrap();

        assert_eq!(
            host.navigate_and_load_wasm(
                sid,
                server.addr(),
                "http://apps.wasos.local/canvas.wasm",
                160,
                100,
                None,
                Some(healthy.instance),
            ),
            Err(LoadError::InvalidUrl)
        );
        assert_eq!(
            host.navigate_and_load_wasm(
                sid,
                rogue_server.addr(),
                &format!("https://apps.wasos.local:{rogue_port}/paddle.wasm"),
                160,
                100,
                None,
                Some(healthy.instance),
            ),
            Err(LoadError::Https(HttpsError::InvalidCertificate))
        );
        assert_eq!(
            host.navigate_and_load_wasm(
                sid,
                server.addr(),
                &format!("https://apps.wasos.local:{port}/missing.wasm"),
                160,
                100,
                None,
                Some(healthy.instance),
            ),
            Err(LoadError::Https(HttpsError::HttpStatus(404)))
        );
        assert_eq!(
            host.navigate_and_load_wasm(
                sid,
                server.addr(),
                &format!("https://apps.wasos.local:{port}/evil.wasm"),
                160,
                100,
                None,
                Some(healthy.instance),
            ),
            Err(LoadError::Abi(AbiError::ForbiddenImport))
        );

        host.step_interactive_session(sid, healthy.instance, surf, 16, 200)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 77, 47),
            Ok(Some(ColorRgba::new(0, 235, 140, 255)))
        );
    }

    pub fn run_blog_responsive_reflow() {
        let dir = std::env::temp_dir().join(format!("wasos-blog-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("blog.wasm"),
            include_bytes!("../../../www/blog.wasm").to_vec(),
        )
        .unwrap();

        let server = LocalDirTlsServer::start(dir.clone(), "wasos.local", &[], 0, false).unwrap();
        let port = server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(server.ca_der().to_vec()).unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("wasos.local", Some(port)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 520).unwrap())
            .unwrap();

        let url = format!("https://wasos.local:{port}/blog.wasm");
        let app = host
            .navigate_and_load_wasm(sid, server.addr(), &url, 800, 520, None, None)
            .unwrap();
        host.step_interactive_session(sid, app.instance, surf, 16, 100)
            .unwrap();

        assert_eq!(host.surface_dimensions(sid, surf), Ok((800, 520)));
        // Escritorio >= 620px: barra lateral oscura en x=4, fondo de papel en x=216.
        assert_eq!(
            host.surface_pixel(sid, surf, 4, 120),
            Ok(Some(ColorRgba::new(22, 27, 38, 255)))
        );
        assert_eq!(
            host.surface_pixel(sid, surf, 216, 120),
            Ok(Some(ColorRgba::new(247, 248, 250, 255)))
        );

        let resize = [AbiEvent {
            kind: AbiEventKind::Resize,
            a: 440,
            b: 520,
            c: 1000,
        }];
        let rep = host
            .step_interactive_session_with_events(sid, app.instance, surf, 16, 116, &resize)
            .unwrap();
        assert!(rep.presented.is_some());
        assert_eq!(host.surface_dimensions(sid, surf), Ok((440, 520)));

        // Móvil < 620px: cabecera arriba (y=16 oscuro) y lectura a ancho completo (y=120 papel).
        assert_eq!(
            host.surface_pixel(sid, surf, 4, 16),
            Ok(Some(ColorRgba::new(22, 27, 38, 255)))
        );
        assert_eq!(
            host.surface_pixel(sid, surf, 4, 120),
            Ok(Some(ColorRgba::new(247, 248, 250, 255)))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    pub fn run_blog_scroll_and_isolation() {
        let host = wasos_app::boot().unwrap();
        let blog_bytes = include_bytes!("../../../www/blog.wasm").to_vec();

        let tab = host
            .open_tab(VerifiedOrigin::https("wasos.local", None).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 760, 420).unwrap())
            .unwrap();
        let inst = host.spawn_abi_app(sid, &blog_bytes, 760, 420).unwrap();

        host.activate_tab(tab).unwrap();
        host.step_interactive_session(sid, inst, surf, 16, 100)
            .unwrap();
        let before_scroll = host.surface_framebuffer(sid, surf).unwrap().unwrap();

        host.dispatch_input(InputEvent::wheel(-3).unwrap()).unwrap();
        let rep = host
            .step_interactive_session(sid, inst, surf, 16, 116)
            .unwrap();
        assert_eq!(rep.events_consumed, 1);
        let after_scroll = host.surface_framebuffer(sid, surf).unwrap().unwrap();
        assert_ne!(before_scroll, after_scroll);

        // Clic en el segundo artículo dentro de la barra lateral (y=118..160).
        host.dispatch_input(InputEvent::pointer(60, 130, PointerAction::Down))
            .unwrap();
        host.step_interactive_session(sid, inst, surf, 16, 132)
            .unwrap();
        let after_article = host.surface_framebuffer(sid, surf).unwrap().unwrap();
        assert_ne!(after_scroll, after_article);

        // Diálogo del host retiene rueda y entrada sin filtrarse al blog.
        host.enter_host_dialog().unwrap();
        assert_eq!(
            host.dispatch_input(InputEvent::wheel(-2).unwrap()),
            Err(InputError::HostDialogActive)
        );
        let rep_blocked = host
            .step_interactive_session(sid, inst, surf, 16, 148)
            .unwrap();
        assert_eq!(rep_blocked.events_consumed, 0);
        assert!(rep_blocked.presented.is_none());
    }

    pub fn run_hyperlink_same_and_cross_origin() {
        let dir = std::env::temp_dir().join(format!("wasos-links-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("index.wasm"),
            include_bytes!("../../../www/index.wasm").to_vec(),
        )
        .unwrap();
        std::fs::write(
            dir.join("blog.wasm"),
            include_bytes!("../../../www/blog.wasm").to_vec(),
        )
        .unwrap();
        std::fs::write(
            dir.join("paddle.wasm"),
            include_bytes!("../../../www/paddle.wasm").to_vec(),
        )
        .unwrap();

        let server =
            LocalDirTlsServer::start(dir.clone(), "wasos.local", &["apps.wasos.local"], 0, false)
                .unwrap();
        let port = server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(server.ca_der().to_vec()).unwrap();
        let origin = VerifiedOrigin::https("wasos.local", Some(port)).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();

        let index_url = format!("https://wasos.local:{port}/index.wasm");
        let index_app = host
            .navigate_and_load_wasm(sid, server.addr(), &index_url, 800, 540, None, None)
            .unwrap();
        let rep_init = host
            .step_interactive_session(sid, index_app.instance, surf, 16, 100)
            .unwrap();
        assert_eq!(rep_init.nav_request, None);

        // Clic en tarjeta 0 ("Blog WasOS" -> "/blog.wasm", mismo origen).
        host.dispatch_input(InputEvent::pointer(100, 120, PointerAction::Down))
            .unwrap();
        let rep_click_blog = host
            .step_interactive_session(sid, index_app.instance, surf, 16, 116)
            .unwrap();
        assert_eq!(
            rep_click_blog.nav_request,
            Some(AbiNavRequest::parse("/blog.wasm", NavMode::Push).unwrap())
        );
        let decision_same = host
            .evaluate_nav_request(
                &index_app.origin,
                rep_click_blog.nav_request.as_ref().unwrap(),
            )
            .unwrap();
        let target_blog = match decision_same {
            NavDecision::LoadSameOrigin { target_url, .. } => target_url,
            other => panic!("esperaba LoadSameOrigin, recibí {other:?}"),
        };
        let blog_app = host
            .navigate_and_load_wasm(
                sid,
                server.addr(),
                &target_blog,
                800,
                540,
                None,
                Some(index_app.instance),
            )
            .unwrap();
        host.step_interactive_session(sid, blog_app.instance, surf, 16, 132)
            .unwrap();

        // Volver atrás con cache SHA-256 sin nueva descarga TLS.
        let reqs_before = server.request_count();
        let back = host.nav_back(sid).unwrap().unwrap();
        assert_eq!(back.route.path(), "/index.wasm");
        let index_cached = host
            .load_wasm_without_nav(
                sid,
                server.addr(),
                &index_url,
                800,
                540,
                Some(index_app.hash),
                Some(blog_app.instance),
            )
            .unwrap();
        assert_eq!(index_cached.source, LoadSource::CacheHit);
        assert_eq!(server.request_count(), reqs_before);

        // Dibujar tarjetas en index antes de clicar tarjeta 4 (fila 2, col 0 -> y ~ 340).
        host.step_interactive_session(sid, index_cached.instance, surf, 16, 148)
            .unwrap();
        host.dispatch_input(InputEvent::pointer(100, 340, PointerAction::Down))
            .unwrap();
        let rep_cross = host
            .step_interactive_session(sid, index_cached.instance, surf, 16, 164)
            .unwrap();
        let req_cross = rep_cross.nav_request.unwrap();
        assert_eq!(
            host.evaluate_nav_request(&index_cached.origin, &req_cross),
            Ok(NavDecision::RequireHostConfirmation {
                target_url: "http://127.0.0.1:8080/paddle.wasm".to_owned(),
                target_origin: VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).unwrap(),
            })
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    pub fn run_hyperlink_silent_redirect_attack() {
        let host = wasos_app::boot().unwrap();
        let attack_bytes = fixture("abi_nav_attack");

        let tab = host
            .open_tab(VerifiedOrigin::https("wasos.local", None).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
            .unwrap();
        let inst = host.spawn_abi_app(sid, &attack_bytes, 64, 64).unwrap();

        host.activate_tab(tab).unwrap();
        // Frame sin clic: intento de redirección automática bloqueado.
        let rep_silent = host
            .step_interactive_session(sid, inst, surf, 16, 100)
            .unwrap();
        assert_eq!(rep_silent.nav_request, None);

        // Clic válido, pero URL http:// prohibida: también rechazado.
        host.dispatch_input(InputEvent::pointer(10, 10, PointerAction::Down))
            .unwrap();
        let rep_http = host
            .step_interactive_session(sid, inst, surf, 16, 116)
            .unwrap();
        assert_eq!(rep_http.nav_request, None);
    }
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn https_wasm_navigate_cache() {
    browser_suite::run_navigate_cache();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn https_wasm_attack() {
    browser_suite::run_attack();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn blog_responsive_reflow() {
    browser_suite::run_blog_responsive_reflow();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn blog_scroll_and_isolation() {
    browser_suite::run_blog_scroll_and_isolation();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn hyperlink_same_and_cross_origin() {
    browser_suite::run_hyperlink_same_and_cross_origin();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn hyperlink_silent_redirect_attack() {
    browser_suite::run_hyperlink_silent_redirect_attack();
}
