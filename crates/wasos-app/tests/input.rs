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
            (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
            (import "wasos_v1" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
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

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface"
))]
#[test]
fn desktop_background_frame_counts() {
    use wasos_protocol::{BackgroundTabPolicy, BackgroundTabScheduler, Rect, VerifiedOrigin};

    // Módulo mínimo que cuenta cuántas veces se llama a wasos_frame en memoria y lo expone vía log.
    let wasm = wat::parse_str(
        r#"(module
            (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (global $frames (mut i32) (i32.const 0))
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (global.set $frames (i32.add (global.get $frames) (i32.const 1)))
                (i32.store8 (i32.const 0) (global.get $frames))
                (i32.store8 (i32.const 3) (i32.const 255))
                (drop (call $present (i32.const 0) (i32.const 160) (i32.const 100)))
            )
        )"#,
    )
    .unwrap();

    let host = wasos_app::boot().unwrap();
    let tab_a = host
        .open_tab(VerifiedOrigin::https("active.wasos.local", None).unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::https("bg.wasos.local", None).unwrap())
        .unwrap();
    let s_a = host.tab_session(tab_a).unwrap();
    let s_b = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_a).unwrap();
    let _surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    host.activate_tab(tab_b).unwrap();
    let _surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst_a = host.spawn_abi_app(s_a, &wasm, 160, 100).unwrap();
    let inst_b = host.spawn_abi_app(s_b, &wasm, 160, 100).unwrap();
    host.activate_tab(tab_a).unwrap();

    // 1) Política por defecto: Pause -> activa avanza, oculta no avanza.
    let mut pause_sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
    let mut active_frames = 0u8;
    let mut bg_frames = 0u8;
    for now in [100u64, 200, 300] {
        if pause_sched.should_step(tab_a, true, now) {
            let r = host.step_abi_app(s_a, inst_a, 16, now, vec![]).unwrap();
            active_frames = r.presented.unwrap().2[0];
        }
        if pause_sched.should_step(tab_b, false, now) {
            let r = host.step_abi_app(s_b, inst_b, 16, now, vec![]).unwrap();
            bg_frames = r.presented.unwrap().2[0];
        }
    }
    assert_eq!(active_frames, 3);
    assert_eq!(bg_frames, 0);

    // 2) Política Throttle(500 ms): borde anterior (599) y retroceso (50) no avanzan; exacto (600) sí.
    let mut throttle_sched =
        BackgroundTabScheduler::new(BackgroundTabPolicy::Throttle { interval_ms: 500 }).unwrap();
    let mut bg_steps = 0u64;
    for now in [100u64, 599, 50, 600, 1_099, 1_100] {
        if throttle_sched.should_step(tab_b, false, now) {
            let r = host.step_abi_app(s_b, inst_b, 16, now, vec![]).unwrap();
            bg_frames = r.presented.unwrap().2[0];
            bg_steps += 1;
        }
    }
    assert_eq!(bg_steps, 3);
    assert_eq!(bg_frames, 3);

    // Al cerrar tab_b se libera la entrada del planificador.
    assert_eq!(host.close_tab(tab_b), Ok(true));
    throttle_sched.forget_tab(tab_b);
    host.shutdown();
}

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface"
))]
#[test]
fn desktop_background_focus_attack() {
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, InputError, InputEvent, KeyAction,
        VerifiedOrigin,
    };

    let host = wasos_app::boot().unwrap();
    let tab_active = host
        .open_tab(VerifiedOrigin::https("active.wasos.local", None).unwrap())
        .unwrap();
    let tab_bg = host
        .open_tab(VerifiedOrigin::https("bg.wasos.local", None).unwrap())
        .unwrap();

    host.activate_tab(tab_active).unwrap();
    let key = InputEvent::key(65, KeyAction::Down).unwrap();
    let routed = host.dispatch_input(key.clone()).unwrap();
    assert_eq!(routed, host.tab_session(tab_active).unwrap());

    // La pestaña en segundo plano no recibe entrada ni puede sondear cola ajena.
    assert_eq!(host.poll_tab_input(tab_bg), Err(InputError::NotFocused));
    assert_eq!(host.poll_tab_input(tab_active), Ok(Some(key)));

    // Aunque se use Pause y luego se cierre tab_bg, no retiene foco ni entrada.
    let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
    assert!(!sched.should_step(tab_bg, false, 1_000));
    assert_eq!(host.close_tab(tab_bg), Ok(true));
    sched.forget_tab(tab_bg);
    assert_eq!(host.poll_tab_input(tab_bg), Err(InputError::NotFocused));
    assert_eq!(host.active_tab_id(), Ok(Some(tab_active)));

    host.shutdown();
}

#[cfg(all(feature = "input", feature = "shell", feature = "display"))]
#[test]
fn desktop_gamepad_hotplug() {
    use wasos_display::normalize_gamepad_axis;
    use wasos_protocol::{GamepadEvent, InputEvent, MAX_GAMEPAD_AXIS_MILLI, VerifiedOrigin};

    assert_eq!(normalize_gamepad_axis(0), 0);
    assert_eq!(
        normalize_gamepad_axis(i16::MAX),
        MAX_GAMEPAD_AXIS_MILLI as i16
    );
    assert_eq!(
        normalize_gamepad_axis(i16::MIN),
        -(MAX_GAMEPAD_AXIS_MILLI as i16)
    );

    let host = wasos_app::boot().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::https("game.wasos.local", None).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // Botón y extremos de eje acotados al rango IS02.
    let btn_down = InputEvent::gamepad_button(0, 0, true).unwrap();
    let axis_min = InputEvent::gamepad_axis(0, 0, normalize_gamepad_axis(i16::MIN)).unwrap();
    let axis_max = InputEvent::gamepad_axis(0, 0, normalize_gamepad_axis(i16::MAX)).unwrap();
    let btn_up = InputEvent::gamepad_button(0, 0, false).unwrap();

    host.dispatch_input(btn_down.clone()).unwrap();
    host.dispatch_input(axis_min.clone()).unwrap();
    assert_eq!(host.poll_tab_input(tab), Ok(Some(btn_down)));
    assert_eq!(host.poll_tab_input(tab), Ok(Some(axis_min)));
    host.dispatch_input(axis_max.clone()).unwrap();
    host.dispatch_input(btn_up.clone()).unwrap();
    assert_eq!(host.poll_tab_input(tab), Ok(Some(axis_max)));
    assert_eq!(host.poll_tab_input(tab), Ok(Some(btn_up)));

    // Índices o ejes fuera de rango IS02 son rechazados.
    assert!(InputEvent::gamepad_button(4, 0, true).is_err());
    assert!(InputEvent::gamepad_button(0, 32, true).is_err());
    assert!(InputEvent::gamepad_axis(0, 8, 0).is_err());
    assert!(InputEvent::gamepad_axis(0, 0, 1_001).is_err());
    let _ = GamepadEvent::Button {
        pad: 0,
        button: 0,
        pressed: false,
    };

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[cfg(all(feature = "input", feature = "shell", feature = "display"))]
#[test]
fn desktop_gamepad_activation_attack() {
    use wasos_protocol::{InputError, InputEvent, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::https("game.wasos.local", None).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // Un mando no puede activar diálogo de host ni colarse cuando hay diálogo abierto.
    let btn = InputEvent::gamepad_button(0, 0, true).unwrap();
    host.enter_host_dialog().unwrap();
    assert_eq!(
        host.dispatch_input(btn.clone()),
        Err(InputError::HostDialogActive)
    );
    host.leave_host_dialog().unwrap();

    // Si el botón quedó pulsado y se pierde el foco, no se mantiene ni se entrega tras volver.
    host.dispatch_input(btn).unwrap();
    host.clear_input_focus().unwrap();
    host.activate_tab(tab).unwrap();
    assert_eq!(host.poll_tab_input(tab), Ok(None));

    // Portapapeles exige gesto; el mando no lo arma.
    host.set_require_clipboard_gesture(true).unwrap();
    host.host_set_clipboard("secreto").unwrap();
    let sid = host.tab_session(tab).unwrap();
    assert!(host.read_clipboard_with_gesture(sid).is_err());

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface",
    feature = "audio"
))]
#[test]
fn background_pin_explicit_tab_execution() {
    use wasos_protocol::{
        AUDIO_DEFAULT_SAMPLE_RATE_HZ, AudioError, AudioFormat, AudioSampleFormat,
        BackgroundTabPolicy, BackgroundTabScheduler, Rect, VerifiedOrigin,
    };

    let host = wasos_app::boot().unwrap();
    let audio_wasm = wat::parse_str(
        r#"(module
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (import "wasos_v1" "audio_write_pcm" (func $write (param i64 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (global $stream (mut i64) (i64.const 0))
            (func $open (param $rate i32) (param $ch i32) (param $fmt i32) (param $ring i32) (result i64)
                (local $rc i32)
                (i32.store (i32.const 1024) (local.get $rate))
                (i32.store (i32.const 1028) (local.get $ch))
                (i32.store (i32.const 1032) (local.get $fmt))
                (i32.store (i32.const 1036) (local.get $ring))
                (memory.fill (i32.const 1040) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 1040) (i64.const 1))
                (i32.store16 (i32.const 1048) (i32.const 30))
                (i32.store (i32.const 1088) (i32.const 1024))
                (i32.store (i32.const 1092) (i32.const 16))
                (local.set $rc (call $io_submit (i32.const 1040) (i32.const 1)))
                (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                (local.set $rc (call $io_poll (i32.const 1104) (i32.const 1)))
                (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.const -5))))
                (local.set $rc (i32.load (i32.const 1112)))
                (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
                (i64.load (i32.const 1120))
            )
            (func (export "wasos_init") (param i32 i32)
                ;; AudioSampleFormat::PcmI16 (1) / 2 canales / 48000 Hz / buffer 4800 frames -> stream_id
                (global.set $stream (call $open (i32.const 48000) (i32.const 2) (i32.const 1) (i32.const 4800)))
            )
            (func (export "wasos_frame") (param i32)
                (local $res i32)
                ;; Escribe 4 frames estéreo i16 (16 bytes) en cada paso si el stream está abierto
                (if (i64.gt_s (global.get $stream) (i64.const 0))
                    (then
                        (local.set $res (call $write (global.get $stream) (i32.const 64) (i32.const 16)))
                    )
                )
            )
        )"#,
    )
    .unwrap();
    let _ = (
        AUDIO_DEFAULT_SAMPLE_RATE_HZ,
        AudioError::Unavailable,
        AudioFormat::new(AUDIO_DEFAULT_SAMPLE_RATE_HZ, 2, AudioSampleFormat::PcmI16),
    );

    let tab_a = host
        .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
        .unwrap();
    let _s_a = host.tab_session(tab_a).unwrap();
    let _surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();

    let tab_b = host
        .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
        .unwrap();
    let s_b = host.tab_session(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();
    let inst_b = host.spawn_abi_app(s_b, &audio_wasm, 8, 8).unwrap();

    host.activate_tab(tab_a).unwrap();
    let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();

    // Por defecto la pestaña en segundo plano está pausada.
    assert!(!sched.is_pinned(tab_b));
    assert!(!sched.has_pinned());
    assert!(!sched.has_other_pinned(tab_a));
    assert!(!sched.should_step(tab_b, false, 16));

    // Al fijar tab_b explícitamente (Ctrl+B / FONDO), avanza en segundo plano y drena audio.
    assert!(sched.toggle_pinned(tab_b));
    assert!(sched.is_pinned(tab_b));
    assert!(sched.has_pinned());
    assert!(sched.has_other_pinned(tab_a));
    assert!(!sched.has_other_pinned(tab_b));
    assert!(sched.should_step(tab_b, false, 32));

    let _rep = host
        .step_interactive_session(s_b, inst_b, surf_b, 16, 32)
        .unwrap();
    let before = host.audio_stats().unwrap();
    assert_eq!(before.buffered_bytes, 16);
    let drained = host.audio_drain_all(64).unwrap();
    assert!(drained > 0);
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);

    // Al desactivar la fijación vuelve a pausarse en segundo plano.
    assert!(!sched.toggle_pinned(tab_b));
    assert!(!sched.is_pinned(tab_b));
    assert!(!sched.has_other_pinned(tab_a));
    assert!(!sched.should_step(tab_b, false, 48));

    host.close_tab(tab_b).unwrap();
    host.close_tab(tab_a).unwrap();
    host.shutdown();
}

#[cfg(all(
    feature = "input",
    feature = "shell",
    feature = "abi",
    feature = "surface",
    feature = "net"
))]
#[test]
fn background_pin_isolation_and_reset_attack() {
    use wasos_protocol::{
        BackgroundTabPolicy, BackgroundTabScheduler, InputError, InputEvent, KeyAction, Rect,
        VerifiedOrigin,
    };

    let host = wasos_app::boot().unwrap();
    let tab_a = host
        .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
        .unwrap();
    let s_a = host.tab_session(tab_a).unwrap();
    let _surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();

    let tab_b = host
        .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
        .unwrap();
    let s_b = host.tab_session(tab_b).unwrap();
    let _surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();

    let tab_c = host
        .open_tab(VerifiedOrigin::https("c.wasos.local", None).unwrap())
        .unwrap();
    let s_c = host.tab_session(tab_c).unwrap();
    let _surf_c = host
        .create_tab_surface(tab_c, Rect::new(0, 48, 8, 8).unwrap())
        .unwrap();

    host.activate_tab(tab_a).unwrap();
    let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
    sched.set_pinned(tab_b, true);
    assert!(sched.should_step(tab_b, false, 16));

    // Una pestaña fijada en segundo plano NO recibe teclado ni portapapeles sin foco/gesto.
    let key = InputEvent::key(b'a' as u32, KeyAction::Down).unwrap();
    assert_eq!(host.dispatch_input(key), Ok(s_a));
    assert_eq!(host.poll_tab_input(tab_b), Err(InputError::NotFocused));

    host.set_require_clipboard_gesture(true).unwrap();
    host.host_set_clipboard("secreto-activo").unwrap();
    assert!(host.read_clipboard_with_gesture(s_b).is_err());

    // Una pestaña con puerto local autorizado (en MODO LOCAL) pero NO fijada sigue pausada.
    host.allow_local_port(s_c, 18092).unwrap();
    assert_eq!(
        host.session_egress_mode(s_c),
        wasos_protocol::EgressMode::LoopbackOnly
    );
    assert!(!sched.is_pinned(tab_c));
    assert!(!sched.should_step(tab_c, false, 64));

    // forget_tab y clear eliminan cualquier fijación previa.
    sched.forget_tab(tab_b);
    assert!(!sched.is_pinned(tab_b));
    assert!(!sched.should_step(tab_b, false, 80));

    sched.set_pinned(tab_c, true);
    assert!(sched.has_pinned());
    sched.clear();
    assert!(!sched.has_pinned());
    assert!(!sched.should_step(tab_c, false, 96));

    host.close_tab(tab_c).unwrap();
    host.close_tab(tab_b).unwrap();
    host.close_tab(tab_a).unwrap();
    host.shutdown();
}
