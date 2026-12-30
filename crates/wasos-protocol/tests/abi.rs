use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_LOG_BYTES, ABI_MAX_MEMORY_BYTES, ABI_MAX_MODULE_BYTES,
    ABI_MAX_NAV_BYTES, ABI_MODULE, ABI_RESOURCE_INFO_BYTES, AbiError, AbiEvent, AbiEventKind,
    AbiFrameReport, AbiInstanceId, AbiLimits, AbiNavRequest, AbiResourceInfo, BlockError,
    ByteRange, ChromeBarState, DisplayEvent, InputError, InputEvent, KeyAction, MAX_WHEEL_DELTA,
    NavDecision, NavMode, PointerAction, ReadPoll, ReadRequestId, ResourceBridge, ResourceId,
    SessionId, VerifiedOrigin,
};

#[test]
fn abi_types() {
    assert_eq!(ABI_MODULE, "wasos_v0");
    assert_eq!(ABI_EVENT_BYTES, 16);
    assert_eq!(ABI_MAX_LOG_BYTES, 256);

    let id = AbiInstanceId(7);
    assert_eq!(id.0, 7);

    let events = [
        AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 2,
            b: 0,
            c: 0,
        },
        AbiEvent {
            kind: AbiEventKind::KeyUp,
            a: 2,
            b: 1,
            c: 0,
        },
        AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 120,
            b: 240,
            c: 0,
        },
        AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 18,
            b: 12,
            c: 1,
        },
        AbiEvent {
            kind: AbiEventKind::MouseUp,
            a: 18,
            b: 12,
            c: 1,
        },
        AbiEvent {
            kind: AbiEventKind::Text,
            a: 0,
            b: 0,
            c: 'ñ' as u32,
        },
    ];
    for ev in events {
        let encoded = ev.encode();
        assert_eq!(AbiEvent::decode(&encoded), Ok(ev));
    }

    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::key(4, KeyAction::Down).unwrap()),
        vec![AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 4,
            b: 0,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::key(4, KeyAction::Up).unwrap()),
        vec![AbiEvent {
            kind: AbiEventKind::KeyUp,
            a: 4,
            b: 0,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::pointer(10, 20, PointerAction::Move)),
        vec![AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 10,
            b: 20,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::pointer(10, 20, PointerAction::Down)),
        vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 10,
            b: 20,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::pointer(10, 20, PointerAction::Up)),
        vec![AbiEvent {
            kind: AbiEventKind::MouseUp,
            a: 10,
            b: 20,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::from_input_event(&InputEvent::text("ab").unwrap()),
        vec![
            AbiEvent {
                kind: AbiEventKind::Text,
                a: 0,
                b: 0,
                c: 'a' as u32,
            },
            AbiEvent {
                kind: AbiEventKind::Text,
                a: 0,
                b: 0,
                c: 'b' as u32,
            },
        ]
    );

    let limits = AbiLimits::default();
    assert_eq!(limits.validate_surface_bytes(32, 32), Ok(32 * 32 * 4));
    assert_eq!(
        AbiLimits::new(2, 65536, 1000, 2000, 64, 64, 64, 4)
            .unwrap()
            .validate_surface_bytes(64, 64),
        Ok(64 * 64 * 4)
    );

    let report = AbiFrameReport {
        presented: Some((1, 1, vec![0, 1, 2, 255])),
        events_consumed: 1,
        logs: vec!["ok".to_owned()],
        nav_request: None,
        gpu_submitted: false,
        pointer_capture: None,
        on_demand: false,
        memory_bytes: 0,
    };
    assert_eq!(report.events_consumed, 1);

    assert_eq!(ABI_RESOURCE_INFO_BYTES, 16);
    let info = AbiResourceInfo {
        id: ResourceId(42),
        size: 5 * 1024 * 1024 * 1024u64 + 7,
    };
    let encoded_info = info.encode();
    assert_eq!(AbiResourceInfo::decode(&encoded_info), Ok(info));

    struct DummyResourceBridge(AbiResourceInfo);
    impl ResourceBridge for DummyResourceBridge {
        fn resource_info(
            &self,
            _session: SessionId,
            index: usize,
        ) -> Result<Option<AbiResourceInfo>, BlockError> {
            Ok((index == 0).then_some(self.0))
        }
        fn start_read(
            &mut self,
            _session: SessionId,
            _resource: ResourceId,
            _range: ByteRange,
        ) -> Result<ReadRequestId, BlockError> {
            Ok(ReadRequestId(9))
        }
        fn poll_read(
            &mut self,
            _session: SessionId,
            _request: ReadRequestId,
            _max_len: usize,
        ) -> Result<ReadPoll, BlockError> {
            Ok(ReadPoll::Pending)
        }
        fn cancel_read(
            &mut self,
            _session: SessionId,
            _request: ReadRequestId,
        ) -> Result<bool, BlockError> {
            Ok(true)
        }
    }
    let mut bridge = DummyResourceBridge(info);
    assert_eq!(bridge.resource_info(SessionId(1), 0), Ok(Some(info)));
    assert_eq!(bridge.resource_info(SessionId(1), 1), Ok(None));
    assert_eq!(
        bridge.start_read(SessionId(1), info.id, ByteRange::new(0, 7).unwrap()),
        Ok(ReadRequestId(9))
    );
    assert_eq!(
        bridge.poll_read(SessionId(1), ReadRequestId(9), 8),
        Ok(ReadPoll::Pending)
    );
    assert_eq!(bridge.cancel_read(SessionId(1), ReadRequestId(9)), Ok(true));
}

#[test]
fn malformed_abi() {
    for raw_kind in [0u32, 14u32, u32::MAX] {
        let mut bytes = [0u8; ABI_EVENT_BYTES];
        bytes[..4].copy_from_slice(&raw_kind.to_le_bytes());
        assert_eq!(AbiEvent::decode(&bytes), Err(AbiError::InvalidEvent));
    }

    let invalid_limits = [
        AbiLimits::new(0, 65536, 100, 100, 64, 64, 64, 1),
        AbiLimits::new(1, 65535, 100, 100, 64, 64, 64, 1),
        AbiLimits::new(1, ABI_MAX_MEMORY_BYTES + 1, 100, 100, 64, 64, 64, 1),
        AbiLimits::new(1, 65536, 0, 100, 64, 64, 64, 1),
        AbiLimits::new(1, 65536, 100, 0, 64, 64, 64, 1),
        AbiLimits::new(1, 65536, 100, 100, 0, 64, 64, 1),
        AbiLimits::new(1, 65536, 100, 100, 64, 0, 64, 1),
        AbiLimits::new(1, 65536, 100, 100, 64, 64, 0, 1),
        AbiLimits::new(1, 65536, 100, 100, 64, 64, ABI_MAX_LOG_BYTES + 1, 1),
        AbiLimits::new(1, 65536, 100, 100, 64, 64, 64, 0),
        AbiLimits::new(1, 65536, 100, 100, 100_000, 100_000, 64, 1),
        AbiLimits::new(1, 65536, 100, 100, 8192, 8192, 64, 1),
    ];
    for res in invalid_limits {
        assert_eq!(res, Err(AbiError::InvalidLimits));
    }

    let limits = AbiLimits::new(1, 65536, 100, 100, 64, 64, 64, 1).unwrap();
    assert_eq!(
        limits.with_max_module_bytes(0),
        Err(AbiError::InvalidLimits)
    );
    assert_eq!(
        limits.with_max_module_bytes(ABI_MAX_MODULE_BYTES + 1),
        Err(AbiError::InvalidLimits)
    );
    assert_eq!(
        limits
            .with_max_module_bytes(ABI_MAX_MODULE_BYTES)
            .unwrap()
            .max_module_bytes,
        ABI_MAX_MODULE_BYTES
    );
    assert!(AbiLimits::heavy_app_profile().validate().is_ok());
    for (w, h) in [(0, 32), (32, 0), (65, 32), (32, 65)] {
        assert_eq!(
            limits.validate_surface_bytes(w, h),
            Err(AbiError::InvalidSurfaceDimensions)
        );
    }

    for (id, size) in [(0u64, 16u64), (1u64, 0u64), (0u64, 0u64)] {
        let mut raw = [0u8; ABI_RESOURCE_INFO_BYTES];
        raw[..8].copy_from_slice(&id.to_le_bytes());
        raw[8..].copy_from_slice(&size.to_le_bytes());
        assert_eq!(AbiResourceInfo::decode(&raw), Err(AbiError::InvalidEvent));
    }
}

#[test]
fn responsive_abi_types() {
    assert_eq!(MAX_WHEEL_DELTA, 120);

    let wheel_up = InputEvent::wheel(3).unwrap();
    assert_eq!(wheel_up, InputEvent::Wheel { dy: 3 });
    let wheel_down = InputEvent::wheel(-120).unwrap();
    assert_eq!(wheel_down, InputEvent::Wheel { dy: -120 });

    let ev_wheel = AbiEvent {
        kind: AbiEventKind::Wheel,
        a: (-3i32) as u32,
        b: 0,
        c: 0,
    };
    let ev_resize = AbiEvent {
        kind: AbiEventKind::Resize,
        a: 860,
        b: 560,
        c: 1000,
    };
    assert_eq!(AbiEvent::decode(&ev_wheel.encode()), Ok(ev_wheel));
    assert_eq!(AbiEvent::decode(&ev_resize.encode()), Ok(ev_resize));

    assert_eq!(
        AbiEvent::from_input_event(&wheel_down),
        vec![AbiEvent {
            kind: AbiEventKind::Wheel,
            a: (-120i32) as u32,
            b: 0,
            c: 0,
        }]
    );

    let limits = AbiLimits::default();
    assert_eq!(
        limits.max_instances,
        wasos_protocol::ABI_DEFAULT_MAX_INSTANCES
    );
    assert_eq!(
        limits.max_memory_bytes,
        wasos_protocol::ABI_DEFAULT_MEMORY_BYTES
    );
    assert_eq!(
        limits.max_module_bytes,
        wasos_protocol::ABI_DEFAULT_MODULE_BYTES
    );
    assert_eq!(limits.max_fuel_per_frame, 20_000_000);
    assert_eq!(limits.max_init_ms, wasos_protocol::ABI_DEFAULT_INIT_MS);
    assert_eq!(limits.max_frame_ms, wasos_protocol::ABI_DEFAULT_FRAME_MS);
    assert!(limits.with_max_memory_bytes(ABI_MAX_MEMORY_BYTES).is_ok());
    assert_eq!(
        limits.with_max_memory_bytes(ABI_MAX_MEMORY_BYTES + 1),
        Err(AbiError::InvalidLimits)
    );
    let heavy = AbiLimits::heavy_app_profile();
    assert_eq!(
        heavy.max_memory_bytes,
        wasos_protocol::ABI_HEAVY_MEMORY_BYTES
    );
    assert_eq!(heavy.max_module_bytes, ABI_MAX_MODULE_BYTES);
    assert_eq!(heavy.max_instances, 32);
    assert!(AbiError::Timeout.diagnostic_es(&limits).contains("tiempo"));
    assert!(
        AbiError::InvalidModule
            .diagnostic_es(&limits)
            .contains("8 MiB")
    );
    assert!(limits.with_timeouts(500, 100).is_ok());
    assert_eq!(limits.with_timeouts(0, 100), Err(AbiError::InvalidLimits));
    assert_eq!(limits.with_timeouts(500, 0), Err(AbiError::InvalidLimits));
    assert_eq!(
        limits.with_timeouts(wasos_protocol::ABI_MAX_INIT_MS + 1, 100),
        Err(AbiError::InvalidLimits)
    );
    assert_eq!(
        limits.with_timeouts(500, wasos_protocol::ABI_MAX_FRAME_MS + 1),
        Err(AbiError::InvalidLimits)
    );

    let nav_evs = [
        DisplayEvent::AddressCursorLeft,
        DisplayEvent::AddressCursorRight,
        DisplayEvent::AddressDelete,
        DisplayEvent::AddressHome,
        DisplayEvent::AddressEnd,
        DisplayEvent::WindowResized {
            width: 860,
            height: 504,
        },
    ];
    assert_eq!(nav_evs.len(), 6);

    let bar = ChromeBarState {
        address_text: "https://wasos.local/blog.wasm".to_owned(),
        address_editing: true,
        address_cursor: 8,
        host_dialog: true,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "TLS·DL".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    assert_eq!(bar.address_cursor, 8);
}

#[test]
fn malformed_wheel_event() {
    for bad in [0, 121, -121, i32::MIN, i32::MAX] {
        assert_eq!(InputEvent::wheel(bad), Err(InputError::InvalidEvent));
        assert_eq!(
            InputEvent::Wheel { dy: bad }.validate(64),
            Err(InputError::InvalidEvent)
        );
    }
    let mut bytes = [0u8; ABI_EVENT_BYTES];
    bytes[..4].copy_from_slice(&14u32.to_le_bytes());
    assert_eq!(AbiEvent::decode(&bytes), Err(AbiError::InvalidEvent));
}

#[test]
fn nav_request_types() {
    assert_eq!(ABI_MAX_NAV_BYTES, 512);

    let same = AbiNavRequest::parse("/blog.wasm?post=2#top", NavMode::Push).unwrap();
    match &same {
        AbiNavRequest::SameOrigin { route, mode } => {
            assert_eq!(route.path(), "/blog.wasm");
            assert_eq!(route.as_relative_url(), "/blog.wasm?post=2#top");
            assert_eq!(*mode, NavMode::Push);
        }
        other => panic!("esperaba SameOrigin, recibí {other:?}"),
    }

    let cross = AbiNavRequest::parse(
        "https://apps.wasos.local:8443/paddle.wasm",
        NavMode::Replace,
    )
    .unwrap();
    match &cross {
        AbiNavRequest::CrossOrigin { url } => {
            assert_eq!(url.host(), "apps.wasos.local");
            assert_eq!(url.port(), 8443);
            assert_eq!(url.path_and_query(), "/paddle.wasm");
        }
        other => panic!("esperaba CrossOrigin, recibí {other:?}"),
    }

    let d1 = NavDecision::LoadSameOrigin {
        target_url: "https://wasos.local/blog.wasm".to_owned(),
        mode: NavMode::Push,
    };
    let d2 = NavDecision::RequireHostConfirmation {
        target_url: "https://apps.wasos.local:8443/paddle.wasm".to_owned(),
        target_origin: VerifiedOrigin::https("apps.wasos.local", Some(8443)).unwrap(),
    };
    assert_ne!(d1, d2);
    assert_ne!(DisplayEvent::HostConfirm, DisplayEvent::HostDeny);

    let report = AbiFrameReport {
        presented: None,
        events_consumed: 1,
        logs: Vec::new(),
        nav_request: Some(same),
        gpu_submitted: false,
        pointer_capture: None,
        on_demand: false,
        memory_bytes: 0,
    };
    assert!(report.nav_request.is_some());

    let bar = ChromeBarState {
        address_text: "https://wasos.local/index.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: true,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "TLS".to_owned(),
        alert: None,
        confirm_prompt: Some("CONFIRMAR?".to_owned()),
    };
    assert!(bar.confirm_prompt.is_some());
}

#[test]
fn malformed_nav_request() {
    let too_long = format!("/{}", "a".repeat(ABI_MAX_NAV_BYTES));
    for bad in [
        "",
        "relative.wasm",
        "http://evil.com/app.wasm",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "//evil.com/app.wasm",
        "/../secret.wasm",
        "/ok\n.wasm",
        "https://evil.com/../secret.wasm",
        &too_long,
    ] {
        assert_eq!(
            AbiNavRequest::parse(bad, NavMode::Push),
            Err(AbiError::InvalidNavTarget),
            "{bad} debe rechazarse"
        );
    }
    assert_ne!(AbiError::InvalidNavTarget, AbiError::UserActivationRequired);
}

#[test]
fn input_key_meta_and_mouse_buttons() {
    use wasos_protocol::{KEY_MOD_CTRL, KEY_MOD_SHIFT, MOUSE_BUTTON_RIGHT, MOUSE_BUTTON_X2};

    let key = InputEvent::key_with_meta(1, KeyAction::Down, 4, KEY_MOD_SHIFT | KEY_MOD_CTRL)
        .expect("tecla con scancode y mods válida");
    assert_eq!(
        AbiEvent::from_input_event(&key),
        vec![AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 1,
            b: 4,
            c: KEY_MOD_SHIFT | KEY_MOD_CTRL,
        }]
    );
    assert_eq!(
        InputEvent::key_with_meta(1, KeyAction::Down, 4, 1 << 7),
        Err(InputError::InvalidEvent)
    );

    let rclick = InputEvent::pointer_button(32, 64, PointerAction::Down, MOUSE_BUTTON_RIGHT)
        .expect("botón derecho válido");
    assert_eq!(
        AbiEvent::from_input_event(&rclick),
        vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 32,
            b: 64,
            c: MOUSE_BUTTON_RIGHT as u32,
        }]
    );
    assert_eq!(
        InputEvent::pointer_button(32, 64, PointerAction::Down, MOUSE_BUTTON_X2 + 1),
        Err(InputError::InvalidEvent)
    );

    let delta = InputEvent::pointer_delta(-12, 7);
    assert_eq!(
        AbiEvent::from_input_event(&delta),
        vec![AbiEvent {
            kind: AbiEventKind::MouseDelta,
            a: (-12i32) as u32,
            b: 7,
            c: 0,
        }]
    );
    assert_eq!(
        AbiEvent::decode(&AbiEvent::from_input_event(&delta)[0].encode()),
        Ok(AbiEvent::from_input_event(&delta)[0])
    );
}
