use wasos_protocol::InputError;

#[cfg(feature = "input")]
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
fn input_feature() {
    #[cfg(not(feature = "input"))]
    {
        use wasos_protocol::{InputEvent, KeyAction};

        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&8));
        assert_eq!(host.input_stats(), Err(InputError::Unavailable));
        assert_eq!(
            host.dispatch_input(InputEvent::key(65, KeyAction::Down).unwrap()),
            Err(InputError::Unavailable)
        );
    }

    #[cfg(feature = "input")]
    {
        use wasos_protocol::{FocusTarget, InputEvent, KeyAction};

        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("input", "WasOS: 1 providers\nprovider 8\n"),
            (
                "alpha,input",
                "WasOS: 2 providers\nprovider 1\nprovider 8\n",
            ),
            ("beta,input", "WasOS: 2 providers\nprovider 2\nprovider 8\n"),
            (
                "alpha,beta,input",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 8\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface"
        )) {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell,data-plane,surface,input"),
                "WasOS: 7 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.input_stats(), Err(InputError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&8));
        assert!(host.install_input().is_err());

        let s1 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();
        let key = InputEvent::key(65, KeyAction::Down).unwrap();
        assert_eq!(host.dispatch_input(key), Ok(s1.id()));
        assert_eq!(
            host.input_stats(),
            Ok(wasos_app::InputStats {
                focus: FocusTarget::Session(s1.id()),
                total_queued: 1,
            })
        );

        drop(s1);
        assert_eq!(
            host.input_stats(),
            Ok(wasos_app::InputStats {
                focus: FocusTarget::None,
                total_queued: 0,
            })
        );

        #[cfg(feature = "shell")]
        {
            use wasos_protocol::VerifiedOrigin;

            let tab = host
                .open_tab(VerifiedOrigin::local("tab-input.wasm").unwrap())
                .unwrap();
            let sid = host.tab_session(tab).unwrap();
            let key = InputEvent::key(66, KeyAction::Down).unwrap();
            assert_eq!(host.dispatch_input(key.clone()), Ok(sid));
            assert_eq!(host.poll_tab_input(tab), Ok(Some(key)));
            assert_eq!(host.close_tab(tab), Ok(true));
            assert_eq!(
                host.input_stats(),
                Ok(wasos_app::InputStats {
                    focus: FocusTarget::None,
                    total_queued: 0,
                })
            );
            assert_eq!(host.active_sessions(), 0);
        }
    }
}

#[cfg(all(feature = "input", feature = "shell"))]
#[test]
fn focused_input() {
    use wasos_protocol::{FocusTarget, InputEvent, KeyAction, PointerAction, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let t1 = host
        .open_tab(VerifiedOrigin::https("one.example", None).unwrap())
        .unwrap();
    let t2 = host
        .open_tab(VerifiedOrigin::https("two.example", None).unwrap())
        .unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let s2 = host.tab_session(t2).unwrap();

    let e1 = InputEvent::key(65, KeyAction::Down).unwrap();
    let e2 = InputEvent::pointer(10, 80, PointerAction::Move);
    let e3 = InputEvent::text("dos").unwrap();
    assert_eq!(host.dispatch_input(e1.clone()), Ok(s2));
    assert_eq!(host.dispatch_input(e2.clone()), Ok(s2));
    assert_eq!(host.dispatch_input(e3.clone()), Ok(s2));
    assert_eq!(host.poll_tab_input(t2), Ok(Some(e1.clone())));
    assert_eq!(host.poll_tab_input(t2), Ok(Some(e2)));
    assert_eq!(host.poll_tab_input(t2), Ok(Some(e3)));
    assert_eq!(host.poll_tab_input(t1), Err(InputError::NotFocused));

    host.activate_tab(t1).unwrap();
    let e4 = InputEvent::text("uno").unwrap();
    assert_eq!(host.dispatch_input(e4.clone()), Ok(s1));
    assert_eq!(host.poll_tab_input(t1), Ok(Some(e4)));
    assert_eq!(host.poll_tab_input(t2), Err(InputError::NotFocused));

    assert_eq!(host.close_tab(t1), Ok(true));
    assert_eq!(host.dispatch_input(e1.clone()), Ok(s2));
    assert_eq!(host.poll_tab_input(t2), Ok(Some(e1)));

    assert_eq!(host.close_tab(t2), Ok(true));
    assert_eq!(host.active_sessions(), 0);
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::None,
            total_queued: 0,
        })
    );
}

#[cfg(all(feature = "input", feature = "shell"))]
#[test]
fn focus_theft() {
    use wasos_protocol::{FocusTarget, InputEvent, KeyAction, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let t_evil = host
        .open_tab(VerifiedOrigin::local("evil.wasm").unwrap())
        .unwrap();
    let t_bank = host
        .open_tab(VerifiedOrigin::https("bank.example", None).unwrap())
        .unwrap();
    let s_evil = host.tab_session(t_evil).unwrap();
    let s_bank = host.tab_session(t_bank).unwrap();

    host.activate_tab(t_evil).unwrap();
    let k1 = InputEvent::key(65, KeyAction::Down).unwrap();
    let secret = InputEvent::text("password").unwrap();
    let fresh = InputEvent::text("clean").unwrap();
    assert_eq!(host.dispatch_input(k1.clone()), Ok(s_evil));
    assert_eq!(host.dispatch_input(secret.clone()), Ok(s_evil));
    assert_eq!(host.input_queued_for(s_evil), Ok(2));

    host.activate_tab(t_bank).unwrap();
    assert_eq!(host.input_queued_for(s_evil), Ok(0));
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::Session(s_bank),
            total_queued: 0,
        })
    );
    assert_eq!(host.poll_tab_input(t_evil), Err(InputError::NotFocused));
    assert_eq!(host.poll_tab_input(t_bank), Ok(None));

    assert_eq!(host.dispatch_input(k1.clone()), Ok(s_bank));
    assert_eq!(host.dispatch_input(secret), Ok(s_bank));
    host.enter_host_dialog().unwrap();
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::HostDialog,
            total_queued: 0,
        })
    );
    assert_eq!(host.dispatch_input(k1), Err(InputError::HostDialogActive));
    assert_eq!(
        host.poll_tab_input(t_evil),
        Err(InputError::HostDialogActive)
    );
    assert_eq!(
        host.poll_tab_input(t_bank),
        Err(InputError::HostDialogActive)
    );
    assert_eq!(
        host.focus_session(s_evil),
        Err(InputError::HostDialogActive)
    );

    host.activate_tab(t_evil).unwrap();
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::HostDialog,
            total_queued: 0,
        })
    );
    let t_popup = host
        .open_tab(VerifiedOrigin::local("popup.wasm").unwrap())
        .unwrap();
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::HostDialog,
            total_queued: 0,
        })
    );

    host.leave_host_dialog().unwrap();
    host.activate_tab(t_bank).unwrap();
    assert_eq!(host.close_tab(t_popup), Ok(true));
    assert_eq!(host.close_tab(t_evil), Ok(true));
    assert_eq!(host.poll_tab_input(t_evil), Err(InputError::NotFocused));
    assert_eq!(host.poll_tab_input(t_bank), Ok(None));

    assert_eq!(host.dispatch_input(fresh.clone()), Ok(s_bank));
    assert_eq!(host.poll_tab_input(t_bank), Ok(Some(fresh)));

    assert_eq!(host.close_tab(t_bank), Ok(true));
    assert_eq!(host.active_sessions(), 0);
    assert_eq!(
        host.input_stats(),
        Ok(wasos_app::InputStats {
            focus: FocusTarget::None,
            total_queued: 0,
        })
    );
}

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface"
))]
#[test]
fn background_pause_and_gamepad_focus_isolation() {
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, InputError, InputEvent, Rect, VerifiedOrigin,
    };

    let host = wasos_app::boot().unwrap();
    let wasm = wat::parse_str(
        r#"(module
            (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
            (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 64) "/next")
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (loop $drain
                    i32.const 0
                    call $poll
                    i32.const 1
                    i32.eq
                    if
                        ;; Intenta navegar usando únicamente input de gamepad (debe rechazarse con -9)
                        i32.const 64
                        i32.const 5
                        i32.const 0
                        call $nav
                        drop
                        br $drain
                    end
                )
            )
        )"#,
    )
    .unwrap();

    let tab_a = host
        .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
        .unwrap();
    let s_a = host.tab_session(tab_a).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();
    let inst_a = host.spawn_abi_app(s_a, &wasm, 8, 8).unwrap();

    let tab_b = host
        .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
        .unwrap();
    let s_b = host.tab_session(tab_b).unwrap();
    let _surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();

    let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
    assert!(!sched.should_step(tab_a, false, 100));
    assert!(sched.should_step(tab_b, true, 100));

    // Con tab_b activa, el evento de gamepad va solo a tab_b y tab_a no lo recibe
    let gp_btn = InputEvent::gamepad_button(0, 1, true).unwrap();
    let gp_axis = InputEvent::gamepad_axis(0, 0, 500).unwrap();
    assert_eq!(host.dispatch_input(gp_btn.clone()), Ok(s_b));
    assert_eq!(host.poll_tab_input(tab_a), Err(InputError::NotFocused));
    assert_eq!(host.poll_tab_input(tab_b), Ok(Some(gp_btn)));

    // Cambiar foco a tab_a: gamepad llega al guest pero NO concede activación para nav_request
    host.activate_tab(tab_a).unwrap();
    assert!(sched.should_step(tab_a, true, 116));
    assert!(!sched.should_step(tab_b, false, 116));
    assert_eq!(host.dispatch_input(gp_axis), Ok(s_a));
    let rep = host
        .step_interactive_session(s_a, inst_a, surf_a, 16, 116)
        .unwrap();
    assert_eq!(rep.events_consumed, 1);
    assert_eq!(rep.nav_request, None);

    host.shutdown();
}

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface"
))]
#[test]
fn background_throttle_and_gamepad_spoof_attack() {
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, InputError, InputEvent, VerifiedOrigin,
    };

    let host = wasos_app::boot().unwrap();
    let tab_a = host
        .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
        .unwrap();

    // Throttle acotado: tab_a en segundo plano solo avanza tras interval_ms
    let mut sched =
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle { interval_ms: 500 }).unwrap();
    assert!(sched.should_step(tab_a, false, 100));
    assert!(!sched.should_step(tab_a, false, 400));
    assert!(!sched.should_step(tab_a, false, 50));
    assert!(sched.should_step(tab_a, false, 600));
    assert!(sched.should_step(tab_b, true, 200));

    // HostDialog bloquea gamepad igual que teclado/ratón
    host.enter_host_dialog().unwrap();
    let gp = InputEvent::gamepad_button(0, 0, true).unwrap();
    assert_eq!(host.dispatch_input(gp), Err(InputError::HostDialogActive));
    assert_eq!(
        host.poll_tab_input(tab_b),
        Err(InputError::HostDialogActive)
    );
    host.leave_host_dialog().unwrap();

    // Al cerrar tab_a se limpia su entrada del planificador y no hay eventos residuales
    assert_eq!(host.close_tab(tab_a), Ok(true));
    sched.forget_tab(tab_a);
    assert_eq!(host.poll_tab_input(tab_a), Err(InputError::NotFocused));
    assert!(sched.should_step(tab_a, false, 650));

    host.shutdown();
}
