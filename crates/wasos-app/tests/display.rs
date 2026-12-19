use wasos_protocol::DisplayError;

#[cfg(feature = "display")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn display_feature() {
    #[cfg(not(feature = "display"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&16));
        assert_eq!(host.display_stats(), Err(DisplayError::Unavailable));
    }

    #[cfg(feature = "display")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("display", "WasOS: 1 providers\nprovider 16\n"),
            (
                "alpha,display",
                "WasOS: 2 providers\nprovider 1\nprovider 16\n",
            ),
            (
                "beta,display",
                "WasOS: 2 providers\nprovider 2\nprovider 16\n",
            ),
            (
                "alpha,beta,display",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 16\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }

        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs",
            feature = "net",
            feature = "https",
            feature = "nav",
            feature = "cache",
            feature = "blocks",
            feature = "abi"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav,cache,blocks,abi,display"
                ),
                "WasOS: 15 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\nprovider 13\nprovider 14\nprovider 15\nprovider 16\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.display_stats(), Err(DisplayError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&16));
        assert!(host.install_display().is_err());
        assert_eq!(
            host.display_stats(),
            Ok(wasos_app::DisplayStats { active: true })
        );
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
mod desktop_suite {
    use std::path::Path;
    use wasos_protocol::{
        ColorRgba, InputError, InputEvent, KeyAction, PointerAction, Rect, VerifiedOrigin,
    };

    fn demo_wasm() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/canvas.wasm");
        std::fs::read(path).unwrap()
    }

    pub fn run_demo_app() {
        let host = wasos_app::boot().unwrap();
        let bytes = demo_wasm();

        let tab_a = host
            .open_tab(VerifiedOrigin::https("canvas.wasos.local", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 160, 100).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("pad.wasos.local", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 160, 100).unwrap();

        let cursor_border = ColorRgba::new(245, 250, 255, 255);
        let cursor_green = ColorRgba::new(0, 235, 140, 255);
        let brush_magenta = ColorRgba::new(255, 80, 190, 255);

        host.activate_tab(tab_a).unwrap();
        host.step_interactive_session(s_a, inst_a, surf_a, 16, 100)
            .unwrap();
        host.step_interactive_session(s_b, inst_b, surf_b, 16, 100)
            .unwrap();

        assert_eq!(
            host.surface_pixel(s_a, surf_a, 76, 46),
            Ok(Some(cursor_border))
        );
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 77, 47),
            Ok(Some(cursor_green))
        );

        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        host.dispatch_input(InputEvent::key(4, KeyAction::Down).unwrap())
            .unwrap();
        let rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 116)
            .unwrap();
        assert_eq!(rep.events_consumed, 2);
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 81, 51),
            Ok(Some(cursor_green))
        );
        assert_eq!(
            host.surface_pixel(s_b, surf_b, 77, 47),
            Ok(Some(cursor_green))
        );

        host.dispatch_input(InputEvent::pointer(30, 20, PointerAction::Down))
            .unwrap();
        host.dispatch_input(InputEvent::pointer(45, 20, PointerAction::Move))
            .unwrap();
        host.dispatch_input(InputEvent::pointer(45, 20, PointerAction::Up))
            .unwrap();
        let rep_paint = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 132)
            .unwrap();
        assert_eq!(rep_paint.events_consumed, 3);
        let fb = host.surface_framebuffer(s_a, surf_a).unwrap().unwrap();
        assert_eq!(fb.len(), 160 * 100 * 4);
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 32, 22),
            Ok(Some(brush_magenta))
        );

        host.activate_tab(tab_b).unwrap();
        host.dispatch_input(InputEvent::key(1, KeyAction::Down).unwrap())
            .unwrap();
        let rep_b = host
            .step_interactive_session(s_b, inst_b, surf_b, 16, 148)
            .unwrap();
        assert_eq!(rep_b.events_consumed, 1);
        assert_eq!(
            host.surface_pixel(s_b, surf_b, 73, 47),
            Ok(Some(cursor_green))
        );
    }

    pub fn run_demo_isolation() {
        let host = wasos_app::boot().unwrap();
        let bytes = demo_wasm();

        let tab_a = host
            .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 160, 100).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 160, 100).unwrap();

        host.activate_tab(tab_a).unwrap();
        host.enter_host_dialog().unwrap();
        assert_eq!(
            host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap()),
            Err(InputError::HostDialogActive)
        );
        let locked_rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 200)
            .unwrap();
        assert_eq!(locked_rep.events_consumed, 0);

        host.leave_host_dialog().unwrap();
        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        let active_rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 216)
            .unwrap();
        assert_eq!(active_rep.events_consumed, 1);

        assert_eq!(host.close_tab(tab_a), Ok(true));
        assert_eq!(host.abi_session_instances(s_a), Ok(0));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );
        assert!(
            host.step_interactive_session(s_b, inst_b, surf_b, 16, 232)
                .is_ok()
        );
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_demo_app() {
    desktop_suite::run_demo_app();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_demo_isolation() {
    desktop_suite::run_demo_isolation();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_tab_open_close_lifecycle() {
    use std::path::Path;
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/canvas.wasm")).unwrap();

    let tab1 = host
        .open_tab(VerifiedOrigin::https("one.wasos.local", None).unwrap())
        .unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst1 = host.spawn_abi_app(s1, &bytes, 160, 100).unwrap();

    let tab2 = host
        .open_tab(VerifiedOrigin::https("two.wasos.local", None).unwrap())
        .unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let surf2 = host
        .create_tab_surface(tab2, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst2 = host.spawn_abi_app(s2, &bytes, 160, 100).unwrap();

    let tab3 = host
        .open_tab(VerifiedOrigin::https("three.wasos.local", None).unwrap())
        .unwrap();
    let s3 = host.tab_session(tab3).unwrap();
    let _surf3 = host
        .create_tab_surface(tab3, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let _inst3 = host.spawn_abi_app(s3, &bytes, 160, 100).unwrap();

    assert_eq!(host.active_tab_id(), Ok(Some(tab3)));
    host.activate_tab(tab2).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab2)));

    // Cerrar la pestaña activa (tab2) libera su instancia y permite reasignar foco a tab1
    assert_eq!(host.close_tab(tab2), Ok(true));
    assert_eq!(host.abi_session_instances(s2), Ok(0));
    assert!(
        host.step_interactive_session(s2, inst2, surf2, 16, 100)
            .is_err()
    );
    host.activate_tab(tab1).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab1)));
    assert!(
        host.step_interactive_session(s1, inst1, surf1, 16, 116)
            .is_ok()
    );

    assert_eq!(host.close_tab(tab3), Ok(true));
    assert_eq!(host.abi_session_instances(s3), Ok(0));
    assert_eq!(
        host.abi_stats(),
        Ok(wasos_app::AbiStats {
            active_instances: 1
        })
    );
    assert_eq!(host.close_tab(tab1), Ok(true));
    assert_eq!(host.active_tab_id(), Ok(None));
    assert_eq!(
        host.abi_stats(),
        Ok(wasos_app::AbiStats {
            active_instances: 0
        })
    );
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_tab_limit_and_stale_close_attack() {
    use wasos_protocol::{ShellError, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let mut tabs = Vec::new();
    for i in 0..16 {
        let origin = VerifiedOrigin::https(&format!("tab{i}.wasos.local"), None).unwrap();
        tabs.push(host.open_tab(origin).unwrap());
    }
    assert_eq!(
        host.open_tab(VerifiedOrigin::https("overflow.wasos.local", None).unwrap()),
        Err(ShellError::TabLimitReached)
    );

    let victim = tabs.pop().unwrap();
    assert_eq!(host.close_tab(victim), Ok(true));
    // Doble cierre y activación de pestaña cerrada fallan de forma segura
    assert_eq!(host.close_tab(victim), Ok(false));
    assert_eq!(host.activate_tab(victim), Err(ShellError::TabClosed));

    // Tras cerrar una, se puede volver a abrir dentro del límite
    let fresh = host
        .open_tab(VerifiedOrigin::https("reused.wasos.local", None).unwrap())
        .unwrap();
    assert_ne!(fresh, victim);
    tabs.push(fresh);

    for t in tabs {
        assert_eq!(host.close_tab(t), Ok(true));
    }
    assert_eq!(host.active_tab_id(), Ok(None));
    assert_eq!(host.active_sessions(), 0);
}
