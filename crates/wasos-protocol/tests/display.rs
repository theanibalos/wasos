use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use wasos_protocol::{
    AbiError, AbiInstanceId, ChromeBarState, ChromeTabBarItem, DISPLAY_CHROME_HEIGHT,
    DisplayConfig, DisplayError, DisplayEvent, EgressMode, InputEvent, KeyAction, LoadError,
    LoadSource, LoadedWasmApp, NetUrl, VerifiedOrigin, is_public_ip, sha256,
};

#[test]
fn display_types() {
    assert_eq!(DISPLAY_CHROME_HEIGHT, 48);

    let def = DisplayConfig::default();
    assert_eq!(def.width, 160);
    assert_eq!(def.height, 100);
    assert_eq!(def.chrome_height, 48);
    assert_eq!(def.scale, 4);
    assert_eq!(def.window_width(), 640);
    assert_eq!(def.window_height(), 448);
    assert_eq!(def.framebuffer_bytes(), 160 * 100 * 4);

    let custom = DisplayConfig::new(320, 200, 64, 2).unwrap();
    assert_eq!(custom.window_width(), 640);
    assert_eq!(custom.window_height(), 464);
    assert_eq!(custom.framebuffer_bytes(), 320 * 200 * 4);

    let ev = DisplayEvent::Input(InputEvent::key(1, KeyAction::Down).unwrap());
    assert_ne!(ev, DisplayEvent::Quit);
    assert_ne!(DisplayEvent::SwitchTab(0), DisplayEvent::ToggleHostDialog);
    assert_ne!(DisplayEvent::ToggleAirgap, DisplayEvent::ToggleHostDialog);
    assert_ne!(
        DisplayEvent::ToggleBackgroundPin,
        DisplayEvent::ToggleHostDialog
    );
    assert_ne!(
        DisplayEvent::ToggleBackgroundPin,
        DisplayEvent::ToggleAirgap
    );

    let tab = ChromeTabBarItem {
        label: "tab-1".to_owned(),
        active: true,
    };
    assert!(tab.active);
    assert_eq!(tab.label, "tab-1");

    let browser_evs = [
        DisplayEvent::NavBack,
        DisplayEvent::NavForward,
        DisplayEvent::NavReload,
        DisplayEvent::FocusAddressBar,
        DisplayEvent::AddressText("https://".to_owned()),
        DisplayEvent::AddressBackspace,
        DisplayEvent::AddressSubmit,
        DisplayEvent::AddressCancel,
    ];
    assert_eq!(browser_evs.len(), 8);

    let bar = ChromeBarState {
        address_text: "https://apps.wasos.local/canvas.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Airgap,
        background_pinned: true,
        badge: "TLS·DL".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    assert_eq!(bar.egress_mode, EgressMode::Airgap);
    assert!(bar.background_pinned);
    assert_eq!(EgressMode::Standard.next_cycle(), EgressMode::LoopbackOnly);
    assert_eq!(EgressMode::LoopbackOnly.next_cycle(), EgressMode::Airgap);
    assert_eq!(EgressMode::Airgap.next_cycle(), EgressMode::Standard);
    assert_eq!(bar.badge, "TLS·DL");

    let loaded = LoadedWasmApp {
        origin: VerifiedOrigin::https("apps.wasos.local", None).unwrap(),
        url: NetUrl::parse_https("https://apps.wasos.local/canvas.wasm").unwrap(),
        hash: sha256(b"wasm"),
        source: LoadSource::Downloaded,
        instance: AbiInstanceId(1),
        bytes_len: 4,
    };
    assert_eq!(loaded.source, LoadSource::Downloaded);
    assert_ne!(
        LoadError::DnsFailed,
        LoadError::Abi(AbiError::ForbiddenImport)
    );

    assert!(is_public_ip(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
    assert!(is_public_ip(IpAddr::V6(
        "2606:2800:220:1::1".parse::<Ipv6Addr>().unwrap()
    )));
}

#[test]
fn malformed_display() {
    let invalid = [
        DisplayConfig::new(0, 100, 48, 4),
        DisplayConfig::new(160, 0, 48, 4),
        DisplayConfig::new(160, 100, 47, 4),
        DisplayConfig::new(160, 100, 48, 0),
        DisplayConfig::new(160, 100, 48, 9),
        DisplayConfig::new(1025, 100, 48, 4),
        DisplayConfig::new(160, 1025, 48, 4),
        DisplayConfig::new(u32::MAX, 100, 48, 2),
        DisplayConfig::new(4096, 4096, 48, 1),
    ];
    for case in invalid {
        assert_eq!(case, Err(DisplayError::InvalidConfig));
    }

    for raw_ip in [
        "127.0.0.1",
        "10.0.0.1",
        "192.168.1.1",
        "172.16.0.5",
        "169.254.1.1",
        "100.64.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "::1",
        "::ffff:127.0.0.1",
        "fc00::1",
        "fd00::1",
        "fe80::1",
        "fec0::1",
        "feff::1",
        "0100::1",
        "64:ff9b:1::1",
        "2001:2::1",
        "2001::1",
        "2002:7f00:1::",
    ] {
        let ip: IpAddr = raw_ip.parse().unwrap();
        assert!(
            !is_public_ip(ip),
            "{raw_ip} debe rechazarse como no pública"
        );
    }
}
