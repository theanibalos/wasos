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
