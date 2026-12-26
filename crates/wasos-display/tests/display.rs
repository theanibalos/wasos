use wasos_display::{
    ChromeHit, DISPLAY_PROVIDER_ID, DisplayProvider, SCANCODE_1, SCANCODE_2, SCANCODE_3,
    SCANCODE_A, SCANCODE_BACKSPACE, SCANCODE_DELETE, SCANCODE_DOWN, SCANCODE_END, SCANCODE_ESCAPE,
    SCANCODE_H, SCANCODE_HOME, SCANCODE_L, SCANCODE_LEFT, SCANCODE_R, SCANCODE_RETURN,
    SCANCODE_RIGHT, SCANCODE_UP, SCANCODE_W, SdlWindow, ViewportRect, content_viewport,
    format_address_with_cursor, hit_test_chrome, hit_test_tab, hit_test_tab_in_window,
    map_address_scancode, map_confirm_scancode, map_pointer, map_pointer_in_window, map_scancode,
    map_wheel, sanitize_address_text, validate_present_buffer, validate_sized_buffer,
};
use wasos_protocol::{DisplayConfig, DisplayError, DisplayEvent, InputEvent, KeyAction, Provider};

#[test]
fn display_mapping() {
    let provider = DisplayProvider;
    assert_eq!(provider.id(), DISPLAY_PROVIDER_ID);
    assert_eq!(DISPLAY_PROVIDER_ID, 16);

    let cfg = DisplayConfig::default();
    assert_eq!(map_pointer(cfg, 0.0, 48.0), Some((0, 0)));
    assert_eq!(map_pointer(cfg, 19.0, 55.0), Some((4, 1)));
    assert_eq!(map_pointer(cfg, 639.0, 447.0), Some((159, 99)));

    assert_eq!(hit_test_tab(cfg, 2, 10.0, 20.0), Some(0));
    assert_eq!(hit_test_tab(cfg, 2, 230.0, 20.0), Some(1));
    assert_eq!(hit_test_tab(cfg, 2, 500.0, 20.0), None);

    assert_eq!(
        map_scancode(SCANCODE_ESCAPE, true),
        Some(DisplayEvent::Quit)
    );
    assert_eq!(map_scancode(SCANCODE_ESCAPE, false), None);
    assert_eq!(map_scancode(SCANCODE_1, true), None);
    assert_eq!(map_scancode(SCANCODE_2, true), None);
    assert_eq!(map_scancode(SCANCODE_H, true), None);
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_1, true, true),
        Some(DisplayEvent::SwitchTab(0))
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_2, true, true),
        Some(DisplayEvent::SwitchTab(1))
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_H, true, true),
        Some(DisplayEvent::ToggleHostDialog)
    );
    assert_eq!(
        map_scancode(SCANCODE_LEFT, true),
        Some(DisplayEvent::Input(
            InputEvent::key(1, KeyAction::Down).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_A, false),
        Some(DisplayEvent::Input(
            InputEvent::key(1, KeyAction::Up).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_RIGHT, true),
        Some(DisplayEvent::Input(
            InputEvent::key(2, KeyAction::Down).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_UP, true),
        Some(DisplayEvent::Input(
            InputEvent::key(3, KeyAction::Down).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_W, true),
        Some(DisplayEvent::Input(
            InputEvent::key(3, KeyAction::Down).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_DOWN, true),
        Some(DisplayEvent::Input(
            InputEvent::key(4, KeyAction::Down).unwrap()
        ))
    );

    assert_eq!(SdlWindow::sdl_event_size(), 128);
}

#[test]
fn display_chrome_guard() {
    let cfg = DisplayConfig::default();

    for (x, y) in [
        (10.0, 0.0),
        (10.0, 47.9),
        (-1.0, 60.0),
        (640.0, 60.0),
        (10.0, 448.0),
        (f32::NAN, 60.0),
        (10.0, f32::INFINITY),
    ] {
        assert_eq!(map_pointer(cfg, x, y), None, "({x}, {y}) no debe entrar");
    }

    assert_eq!(hit_test_tab(cfg, 0, 10.0, 10.0), None);
    assert_eq!(hit_test_tab(cfg, 2, 10.0, 48.0), None);
    assert_eq!(hit_test_tab(cfg, 2, -5.0, 10.0), None);

    assert_eq!(validate_present_buffer(cfg, 160 * 100 * 4), Ok(()));
    assert_eq!(
        validate_present_buffer(cfg, 160 * 100 * 4 - 1),
        Err(DisplayError::RenderFailed)
    );
    assert_eq!(
        validate_present_buffer(cfg, 160 * 100 * 4 + 4),
        Err(DisplayError::RenderFailed)
    );
}

#[test]
fn display_resize_mapping() {
    let cfg = DisplayConfig::default();

    let doubled = content_viewport(cfg, 1280, 848).unwrap();
    assert_eq!(
        doubled,
        ViewportRect {
            x: 0,
            y: 48,
            w: 1280,
            h: 800,
        }
    );
    assert_eq!(
        map_pointer_in_window(cfg, 1280, 848, 0.0, 48.0),
        Some((0, 0))
    );
    assert_eq!(
        map_pointer_in_window(cfg, 1280, 848, 640.0, 448.0),
        Some((80, 50))
    );
    assert_eq!(
        map_pointer_in_window(cfg, 1280, 848, 1279.0, 847.0),
        Some((159, 99))
    );

    let wide = content_viewport(cfg, 1920, 1080).unwrap();
    assert_eq!(wide.y, 48);
    assert_eq!(wide.h, 1032);
    assert_eq!(wide.w, 1651);
    assert_eq!(wide.x, (1920 - 1651) / 2);
    assert_eq!(
        map_pointer_in_window(cfg, 1920, 1080, wide.x as f32, 48.0),
        Some((0, 0))
    );
    assert_eq!(
        map_pointer_in_window(cfg, 1920, 1080, (wide.x + wide.w - 1) as f32, 1079.0),
        Some((159, 99))
    );

    assert_eq!(hit_test_tab_in_window(cfg, 1280, 2, 10.0, 20.0), Some(0));
    assert_eq!(hit_test_tab_in_window(cfg, 1280, 2, 230.0, 20.0), Some(1));
}

#[test]
fn display_resize_guard() {
    let cfg = DisplayConfig::default();

    assert_eq!(content_viewport(cfg, 640, 48), None);
    assert_eq!(content_viewport(cfg, 0, 500), None);

    let wide = content_viewport(cfg, 1920, 1080).unwrap();
    for (x, y) in [
        (0.0, 100.0),
        ((wide.x - 1) as f32, 100.0),
        ((wide.x + wide.w) as f32, 100.0),
        (500.0, 47.0),
        (f32::NAN, 100.0),
    ] {
        assert_eq!(
            map_pointer_in_window(cfg, 1920, 1080, x, y),
            None,
            "({x}, {y}) fuera de viewport"
        );
    }

    let tall = content_viewport(cfg, 640, 1048).unwrap();
    assert_eq!(tall.w, 640);
    assert_eq!(tall.h, 400);
    assert_eq!(tall.y, 48 + 300);
    assert_eq!(map_pointer_in_window(cfg, 640, 1048, 100.0, 49.0), None);
    assert_eq!(map_pointer_in_window(cfg, 640, 1048, 100.0, 900.0), None);
    assert_eq!(
        map_pointer_in_window(cfg, 640, 1048, 0.0, tall.y as f32),
        Some((0, 0))
    );
}

#[test]
fn display_browser_chrome() {
    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 12.0, 12.0),
        Some(ChromeHit::Back)
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 40.0, 12.0),
        Some(ChromeHit::Forward)
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 70.0, 12.0),
        Some(ChromeHit::Reload)
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 100.0, 12.0),
        Some(ChromeHit::Tab(0))
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 280.0, 12.0),
        Some(ChromeHit::Tab(1))
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, 200.0, 36.0),
        Some(ChromeHit::AddressBar)
    );

    assert_eq!(map_scancode(SCANCODE_L, true), None);
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_L, true, true),
        Some(DisplayEvent::FocusAddressBar)
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_L, false, true),
        None
    );
    assert_eq!(map_scancode(SCANCODE_R, true), None);
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_R, true, true),
        Some(DisplayEvent::NavReload)
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_R, false, true),
        None
    );

    assert_eq!(
        sanitize_address_text("https://a.local/x\n"),
        Some("https://a.local/x".to_owned())
    );
}

#[test]
fn display_address_guard() {
    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();

    assert_eq!(hit_test_chrome(cfg, 640, 2, 29.0, 12.0), None);
    assert_eq!(hit_test_chrome(cfg, 640, 2, 200.0, 56.0), None);
    assert_eq!(hit_test_chrome(cfg, 640, 2, 600.0, 12.0), None);

    assert_eq!(
        map_address_scancode(SCANCODE_RETURN, true),
        Some(DisplayEvent::AddressSubmit)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_BACKSPACE, true),
        Some(DisplayEvent::AddressBackspace)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_ESCAPE, true),
        Some(DisplayEvent::AddressCancel)
    );
    for code in [SCANCODE_A, SCANCODE_W, SCANCODE_1, SCANCODE_L, SCANCODE_R] {
        assert_eq!(map_address_scancode(code, true), None);
        assert_eq!(map_address_scancode(code, false), None);
    }

    assert_eq!(sanitize_address_text("\x00\n\t"), None);
}

#[test]
fn display_cursor_and_wheel() {
    assert_eq!(map_scancode(SCANCODE_3, true), None);
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_3, true, true),
        Some(DisplayEvent::SwitchTab(2))
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_3, false, true),
        None
    );

    assert_eq!(
        map_address_scancode(SCANCODE_LEFT, true),
        Some(DisplayEvent::AddressCursorLeft)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_RIGHT, true),
        Some(DisplayEvent::AddressCursorRight)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_DELETE, true),
        Some(DisplayEvent::AddressDelete)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_HOME, true),
        Some(DisplayEvent::AddressHome)
    );
    assert_eq!(
        map_address_scancode(SCANCODE_END, true),
        Some(DisplayEvent::AddressEnd)
    );
    for code in [
        SCANCODE_LEFT,
        SCANCODE_RIGHT,
        SCANCODE_DELETE,
        SCANCODE_HOME,
        SCANCODE_END,
    ] {
        assert_eq!(map_address_scancode(code, false), None);
    }

    assert_eq!(format_address_with_cursor("https://a", 0), "|https://a");
    assert_eq!(format_address_with_cursor("https://a", 5), "https|://a");
    assert_eq!(format_address_with_cursor("https://a", 99), "https://a|");

    assert_eq!(map_wheel(1.0, 0), Some(InputEvent::Wheel { dy: 1 }));
    assert_eq!(map_wheel(-2.0, 0), Some(InputEvent::Wheel { dy: -2 }));
    assert_eq!(map_wheel(1.0, 1), Some(InputEvent::Wheel { dy: -1 }));
    assert_eq!(map_wheel(500.0, 0), Some(InputEvent::Wheel { dy: 120 }));
    assert_eq!(validate_sized_buffer(800, 600, 800 * 600 * 4), Ok(()));
    assert_eq!(SdlWindow::sdl_event_size(), 128);
}

#[test]
fn display_wheel_guard() {
    assert_eq!(map_wheel(0.0, 0), None);
    assert_eq!(map_wheel(f32::NAN, 0), None);
    assert_eq!(map_wheel(f32::INFINITY, 0), None);
    assert_eq!(
        validate_sized_buffer(0, 600, 0),
        Err(DisplayError::RenderFailed)
    );
    assert_eq!(
        validate_sized_buffer(2049, 600, 2049 * 600 * 4),
        Err(DisplayError::RenderFailed)
    );
    assert_eq!(
        validate_sized_buffer(800, 600, 800 * 600 * 4 - 4),
        Err(DisplayError::RenderFailed)
    );
}

#[test]
fn display_confirm_chrome() {
    assert_eq!(
        map_confirm_scancode(SCANCODE_RETURN, true),
        Some(DisplayEvent::HostConfirm)
    );
    assert_eq!(
        map_confirm_scancode(SCANCODE_ESCAPE, true),
        Some(DisplayEvent::HostDeny)
    );
}

#[test]
fn display_confirm_guard() {
    for code in [
        SCANCODE_RETURN,
        SCANCODE_ESCAPE,
        SCANCODE_A,
        SCANCODE_1,
        SCANCODE_L,
        SCANCODE_R,
        SCANCODE_H,
    ] {
        assert_eq!(map_confirm_scancode(code, false), None);
    }
    for code in [SCANCODE_A, SCANCODE_1, SCANCODE_L, SCANCODE_R, SCANCODE_H] {
        assert_eq!(map_confirm_scancode(code, true), None);
    }
}

#[test]
fn display_chrome_rgba() {
    use wasos_display::{render_chrome_rgba, render_empty_content_rgba};
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem};

    let tabs = [ChromeTabBarItem {
        label: "[1] 3D".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "http://localhost:8080/scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "3D·DL".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let chrome = render_chrome_rgba(400, 56, &tabs, &bar);
    assert_eq!(chrome.len(), 400 * 56 * 4);
    assert!(chrome.chunks_exact(4).any(|px| px[2] > 100));

    let empty = render_empty_content_rgba(400, 300, "WasOS", &["Sin app"]);
    assert_eq!(empty.len(), 400 * 300 * 4);
    assert!(empty.chunks_exact(4).any(|px| px != &empty[0..4]));
}

#[test]
fn display_tab_controls() {
    use wasos_display::{
        CHROME_NEW_TAB_WIDTH, CHROME_TAB_CLOSE_WIDTH, CHROME_TABS_START_X, SCANCODE_T,
        chrome_tab_slot_width, map_shortcut_scancode, new_tab_button_x,
    };

    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();
    let slot = chrome_tab_slot_width(640, 2);
    assert_eq!(slot, 180);

    // Zona principal de cada pestaña sigue siendo Tab(idx)
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (CHROME_TABS_START_X + 8) as f32, 12.0),
        Some(ChromeHit::Tab(0))
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (CHROME_TABS_START_X + slot + 8) as f32, 12.0),
        Some(ChromeHit::Tab(1))
    );

    // Botón 'x' en el extremo derecho de cada pestaña
    let close0_x = CHROME_TABS_START_X + slot - 4 - CHROME_TAB_CLOSE_WIDTH + 2;
    let close1_x = CHROME_TABS_START_X + 2 * slot - 4 - CHROME_TAB_CLOSE_WIDTH + 2;
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, close0_x as f32, 12.0),
        Some(ChromeHit::CloseTab(0))
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, close1_x as f32, 12.0),
        Some(ChromeHit::CloseTab(1))
    );

    // Botón '+' inmediatamente después de la última pestaña
    let plus_x = new_tab_button_x(640, 2).unwrap();
    assert_eq!(plus_x, CHROME_TABS_START_X + 2 * slot);
    assert_eq!(
        hit_test_chrome(
            cfg,
            640,
            2,
            (plus_x + CHROME_NEW_TAB_WIDTH / 2) as f32,
            12.0
        ),
        Some(ChromeHit::NewTab)
    );

    // Atajos con Ctrl: no roban la tecla W de los juegos sin Ctrl
    assert_eq!(
        map_shortcut_scancode(SCANCODE_T, true, true),
        Some(DisplayEvent::NewTab)
    );
    assert_eq!(
        map_shortcut_scancode(SCANCODE_W, true, true),
        Some(DisplayEvent::CloseActiveTab)
    );
    assert_eq!(
        map_shortcut_scancode(SCANCODE_L, true, true),
        Some(DisplayEvent::FocusAddressBar)
    );
    assert_eq!(
        map_shortcut_scancode(SCANCODE_W, true, false),
        Some(DisplayEvent::Input(
            InputEvent::key(3, KeyAction::Down).unwrap()
        ))
    );
    assert_eq!(
        map_shortcut_scancode(SCANCODE_T, true, false),
        Some(DisplayEvent::Input(
            InputEvent::key(b't' as u32, KeyAction::Down).unwrap()
        ))
    );

    // Renderizado RGBA con dos pestañas no falla y pinta '+' y 'x'
    let tabs = [
        wasos_protocol::ChromeTabBarItem {
            label: "[1] AppA muy larga para recortar".to_owned(),
            active: true,
        },
        wasos_protocol::ChromeTabBarItem {
            label: "[2] AppB".to_owned(),
            active: false,
        },
    ];
    let bar = wasos_protocol::ChromeBarState {
        address_text: "http://localhost:8080/index.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "DEV".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let chrome = wasos_display::render_chrome_rgba(640, 56, &tabs, &bar);
    assert_eq!(chrome.len(), 640 * 56 * 4);
}

#[test]
fn display_tab_controls_guard() {
    use wasos_display::{
        CHROME_NEW_TAB_WIDTH, CHROME_TABS_START_X, SCANCODE_T, chrome_tab_slot_width,
        map_shortcut_scancode, new_tab_button_x,
    };

    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();

    // Sin pestañas todavía se puede abrir una con '+' en x inicial
    assert_eq!(new_tab_button_x(640, 0), Some(CHROME_TABS_START_X));
    assert_eq!(
        hit_test_chrome(
            cfg,
            640,
            0,
            (CHROME_TABS_START_X + CHROME_NEW_TAB_WIDTH / 2) as f32,
            12.0
        ),
        Some(ChromeHit::NewTab)
    );

    // Al soltar teclas con Ctrl no se disparan eventos
    assert_eq!(map_shortcut_scancode(SCANCODE_T, false, true), None);
    assert_eq!(map_shortcut_scancode(SCANCODE_W, false, true), None);
    assert_eq!(map_shortcut_scancode(SCANCODE_L, false, true), None);

    // Con muchas pestañas en ventana estrecha, '+' sigue reservado y 'x' se oculta si tw < 40
    let narrow_slot = chrome_tab_slot_width(480, 16);
    assert!(narrow_slot > 0 && narrow_slot < 40);
    let plus_narrow = new_tab_button_x(480, 16).unwrap();
    assert!(plus_narrow + CHROME_NEW_TAB_WIDTH <= 480);
    assert_eq!(
        hit_test_chrome(
            cfg,
            480,
            16,
            (CHROME_TABS_START_X + narrow_slot - 6) as f32,
            12.0
        ),
        Some(ChromeHit::Tab(0))
    );
    assert_eq!(
        hit_test_chrome(cfg, 480, 16, (plus_narrow + 4) as f32, 12.0),
        Some(ChromeHit::NewTab)
    );
    // Fuera de la barra '+' no hay hit fantasma
    assert_eq!(
        hit_test_chrome(
            cfg,
            640,
            2,
            (new_tab_button_x(640, 2).unwrap() + CHROME_NEW_TAB_WIDTH + 8) as f32,
            12.0
        ),
        None
    );
}

#[test]
fn display_duplicate_and_address_clipboard_mapping() {
    use wasos_display::{
        SCANCODE_D, SCANCODE_X, map_address_scancode_with_mods, map_shortcut_scancode,
        sanitize_address_paste,
    };

    const SCANCODE_C: u32 = 6;
    const SCANCODE_V: u32 = 25;

    assert_eq!(
        map_shortcut_scancode(SCANCODE_D, true, true),
        Some(DisplayEvent::DuplicateTab)
    );
    assert_eq!(map_shortcut_scancode(SCANCODE_D, false, true), None);

    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_C, true, true),
        Some(DisplayEvent::AddressCopy)
    );
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_X, true, true),
        Some(DisplayEvent::AddressCut)
    );
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_V, true, true),
        Some(DisplayEvent::AddressPaste)
    );
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_C, false, true),
        None
    );
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_X, false, true),
        None
    );
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_V, false, true),
        None
    );
    assert_eq!(map_address_scancode_with_mods(SCANCODE_D, true, true), None);
    assert_eq!(
        map_address_scancode_with_mods(SCANCODE_RETURN, true, false),
        Some(DisplayEvent::AddressSubmit)
    );

    assert_eq!(
        sanitize_address_paste("https://example.com\r\n/a\0b\tc", 64),
        Some("https://example.com/abc".to_owned())
    );
    // Respeta frontera UTF-8 al truncar ('é' ocupa 2 bytes)
    assert_eq!(sanitize_address_paste("aé", 2), Some("a".to_owned()));
    assert_eq!(sanitize_address_paste("aé", 3), Some("aé".to_owned()));
    assert_eq!(sanitize_address_paste("\r\n\t", 64), None);
    assert_eq!(sanitize_address_paste("https://example.com", 0), None);
}

#[test]
fn display_airgap_switch_chrome() {
    use wasos_display::{
        CHROME_AIRGAP_WIDTH, SCANCODE_E, airgap_button_x, bg_pin_button_x, map_shortcut_scancode,
        render_chrome_rgba,
    };
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();
    let ax = airgap_button_x(640).expect("botón estanco visible en 640px");
    let bx = bg_pin_button_x(640).expect("botón fondo visible en 640px");
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (ax + CHROME_AIRGAP_WIDTH / 2) as f32, 36.0),
        Some(ChromeHit::Airgap)
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (bx - 10) as f32, 36.0),
        Some(ChromeHit::AddressBar)
    );
    assert_eq!(airgap_button_x(160), None);

    assert_eq!(
        map_shortcut_scancode(SCANCODE_E, true, true),
        Some(DisplayEvent::ToggleAirgap)
    );
    assert_eq!(map_shortcut_scancode(SCANCODE_E, false, true), None);
    assert_eq!(
        map_shortcut_scancode(SCANCODE_E, true, false),
        Some(DisplayEvent::Input(
            InputEvent::key(b'e' as u32, KeyAction::Down).unwrap()
        ))
    );

    let tabs = [ChromeTabBarItem {
        label: "[1] Local".to_owned(),
        active: true,
    }];
    let bar_off = ChromeBarState {
        address_text: "local:secret.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "LOCAL".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let bar_local = ChromeBarState {
        egress_mode: EgressMode::LoopbackOnly,
        ..bar_off.clone()
    };
    let bar_on = ChromeBarState {
        egress_mode: EgressMode::Airgap,
        ..bar_off.clone()
    };
    let img_off = render_chrome_rgba(640, 56, &tabs, &bar_off);
    let img_local = render_chrome_rgba(640, 56, &tabs, &bar_local);
    let img_on = render_chrome_rgba(640, 56, &tabs, &bar_on);
    let sample_idx = (36 * 640 + (ax + 2) as usize) * 4;
    assert_ne!(
        &img_off[sample_idx..sample_idx + 4],
        &img_local[sample_idx..sample_idx + 4]
    );
    assert_ne!(
        &img_local[sample_idx..sample_idx + 4],
        &img_on[sample_idx..sample_idx + 4]
    );
    assert_ne!(
        &img_off[sample_idx..sample_idx + 4],
        &img_on[sample_idx..sample_idx + 4]
    );
    // El modo solo local pinta el botón en ámbar.
    assert!(img_local[sample_idx] > img_local[sample_idx + 2]);
    assert!(img_local[sample_idx + 1] > img_local[sample_idx + 2]);
    // El modo estanco pinta el botón en rojo de alto contraste.
    assert!(img_on[sample_idx] > img_on[sample_idx + 2]);
}

#[test]
fn display_bg_pin_switch_chrome() {
    use wasos_display::{
        CHROME_BG_PIN_WIDTH, SCANCODE_B, bg_pin_button_x, map_shortcut_scancode, render_chrome_rgba,
    };
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

    let cfg = DisplayConfig::new(160, 100, 56, 4).unwrap();
    let bx = bg_pin_button_x(640).expect("botón fondo visible en 640px");
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (bx + CHROME_BG_PIN_WIDTH / 2) as f32, 36.0),
        Some(ChromeHit::BackgroundPin)
    );
    assert_eq!(
        hit_test_chrome(cfg, 640, 2, (bx - 10) as f32, 36.0),
        Some(ChromeHit::AddressBar)
    );
    assert_eq!(bg_pin_button_x(160), None);

    assert_eq!(
        map_shortcut_scancode(SCANCODE_B, true, true),
        Some(DisplayEvent::ToggleBackgroundPin)
    );
    assert_eq!(map_shortcut_scancode(SCANCODE_B, false, true), None);
    assert_ne!(
        map_shortcut_scancode(SCANCODE_B, true, false),
        Some(DisplayEvent::ToggleBackgroundPin)
    );

    let tabs = [ChromeTabBarItem {
        label: "[1] Music [FONDO]".to_owned(),
        active: true,
    }];
    let bar_paused = ChromeBarState {
        address_text: "local:music.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "LOCAL".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let bar_pinned = ChromeBarState {
        background_pinned: true,
        ..bar_paused.clone()
    };
    let img_paused = render_chrome_rgba(640, 56, &tabs, &bar_paused);
    let img_pinned = render_chrome_rgba(640, 56, &tabs, &bar_pinned);
    let sample_idx = (36 * 640 + (bx + 2) as usize) * 4;
    assert_ne!(
        &img_paused[sample_idx..sample_idx + 4],
        &img_pinned[sample_idx..sample_idx + 4]
    );
    // El modo FONDO pinta el botón en verde de alto contraste.
    assert!(img_pinned[sample_idx + 1] > img_pinned[sample_idx]);
    assert!(img_pinned[sample_idx + 1] > img_pinned[sample_idx + 2]);
}
