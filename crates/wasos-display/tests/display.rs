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
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(27, KeyAction::Down, SCANCODE_ESCAPE, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_ESCAPE, false),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(27, KeyAction::Up, SCANCODE_ESCAPE, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_1, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'1' as u32, KeyAction::Down, SCANCODE_1, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_2, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'2' as u32, KeyAction::Down, SCANCODE_2, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_H, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'h' as u32, KeyAction::Down, SCANCODE_H, 0).unwrap()
        ))
    );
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
            InputEvent::key_with_meta(1, KeyAction::Down, SCANCODE_LEFT, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_A, false),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(1, KeyAction::Up, SCANCODE_A, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_RIGHT, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(2, KeyAction::Down, SCANCODE_RIGHT, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_UP, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(3, KeyAction::Down, SCANCODE_UP, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_W, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(3, KeyAction::Down, SCANCODE_W, 0).unwrap()
        ))
    );
    assert_eq!(
        map_scancode(SCANCODE_DOWN, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(4, KeyAction::Down, SCANCODE_DOWN, 0).unwrap()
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

    assert_eq!(
        map_scancode(SCANCODE_L, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'l' as u32, KeyAction::Down, SCANCODE_L, 0).unwrap()
        ))
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_L, true, true),
        Some(DisplayEvent::FocusAddressBar)
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode(SCANCODE_L, false, true),
        None
    );
    assert_eq!(
        map_scancode(SCANCODE_R, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'r' as u32, KeyAction::Down, SCANCODE_R, 0).unwrap()
        ))
    );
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
    assert_eq!(
        map_scancode(SCANCODE_3, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b'3' as u32, KeyAction::Down, SCANCODE_3, 0).unwrap()
        ))
    );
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
            InputEvent::key_with_meta(3, KeyAction::Down, SCANCODE_W, 0).unwrap()
        ))
    );
    assert_eq!(
        map_shortcut_scancode(SCANCODE_T, true, false),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(b't' as u32, KeyAction::Down, SCANCODE_T, 0).unwrap()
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
            InputEvent::key_with_meta(b'e' as u32, KeyAction::Down, SCANCODE_E, 0).unwrap()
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

#[test]
fn ux01_confirm_modal_render_and_hit_test() {
    use wasos_display::{
        ConfirmModalSpec, ModalAccent, ModalHit, ModalUiState, compose_rgba_over,
        confirm_modal_layout, hit_test_confirm_modal, render_confirm_modal_rgba,
    };

    let win_w = 800u32;
    let win_h = 608u32;
    let chrome_h = 68u32;
    let content_h = win_h - chrome_h;
    let layout = confirm_modal_layout(win_w, content_h);
    assert!(layout.card.w >= 280.0 && layout.card.w <= 480.0);
    assert!(layout.accept_btn.x > layout.deny_btn.x);

    let spec = ConfirmModalSpec {
        badge: "RED LOCAL".to_owned(),
        title: "¿Autorizar servicio local?".to_owned(),
        subtitle: "127.0.0.1:8080".to_owned(),
        body: "Esta pestaña pasará a MODO LOCAL hasta que pulses Ctrl+E.".to_owned(),
        accept_label: "Autorizar".to_owned(),
        deny_label: "Rechazar".to_owned(),
        accent: ModalAccent::Amber,
    };
    let modal = render_confirm_modal_rgba(
        win_w,
        content_h,
        &spec,
        &ModalUiState {
            hover: Some(ModalHit::Accept),
            pressed: None,
            enter_t: 1.0,
            nudge_t: 0.25,
        },
    );
    assert_eq!(modal.len(), (win_w * content_h * 4) as usize);
    // El backdrop oscurecido tiene alfa semitransparente (> 0 y < 255).
    assert!(modal[3] > 100 && modal[3] < 240);
    // Composición sobre fondo sólido no falla y cambia el píxel.
    let mut dst = vec![20u8; 4 * 4];
    let src = [
        200u8, 100, 50, 128, 0, 0, 0, 0, 255, 255, 255, 255, 10, 20, 30, 255,
    ];
    compose_rgba_over(&mut dst, &src);
    assert!(dst[0] > 80);
    assert_eq!(&dst[4..8], &[20, 20, 20, 20]);
    assert_eq!(&dst[8..12], &[255, 255, 255, 255]);

    // Hit-test exacto para Accept, Deny, Card y Backdrop.
    let acc_cx = layout.accept_btn.x + layout.accept_btn.w * 0.5;
    let acc_cy = chrome_h as f32 + layout.accept_btn.y + layout.accept_btn.h * 0.5;
    let deny_cx = layout.deny_btn.x + layout.deny_btn.w * 0.5;
    let deny_cy = chrome_h as f32 + layout.deny_btn.y + layout.deny_btn.h * 0.5;
    assert_eq!(
        hit_test_confirm_modal(win_w, win_h, chrome_h, acc_cx, acc_cy),
        Some(ModalHit::Accept)
    );
    assert_eq!(
        hit_test_confirm_modal(win_w, win_h, chrome_h, deny_cx, deny_cy),
        Some(ModalHit::Deny)
    );
    assert_eq!(
        hit_test_confirm_modal(
            win_w,
            win_h,
            chrome_h,
            layout.card.x + 10.0,
            chrome_h as f32 + layout.card.y + 10.0
        ),
        Some(ModalHit::Card)
    );
    assert_eq!(
        hit_test_confirm_modal(win_w, win_h, chrome_h, 10.0, chrome_h as f32 + 10.0),
        Some(ModalHit::Backdrop)
    );
}

#[test]
fn ux01_confirm_modal_blocks_guest_and_preserves_chrome_attack() {
    use wasos_display::{
        ChromeHit, ModalHit, SCANCODE_ESCAPE, SCANCODE_L, SCANCODE_RETURN, hit_test_chrome,
        hit_test_confirm_modal, map_confirm_scancode,
    };

    let cfg = DisplayConfig::new(800, 540, 68, 1).unwrap();
    // Clics en la barra superior siguen alcanzables aunque el modal esté abierto.
    assert_eq!(hit_test_confirm_modal(800, 608, 68, 12.0, 12.0), None);
    assert_eq!(
        hit_test_chrome(cfg, 800, 1, 12.0, 12.0),
        Some(ChromeHit::Back)
    );

    // Clics inválidos / NaN / fuera de ventana jamás devuelven Accept.
    for (x, y) in [
        (-5.0, 200.0),
        (f32::NAN, 200.0),
        (900.0, 200.0),
        (400.0, 700.0),
    ] {
        assert_ne!(
            hit_test_confirm_modal(800, 608, 68, x, y),
            Some(ModalHit::Accept)
        );
    }

    // Teclado bajo confirmación: Enter confirma, Esc deniega, otras teclas bloqueadas.
    assert_eq!(
        map_confirm_scancode(SCANCODE_RETURN, true),
        Some(DisplayEvent::HostConfirm)
    );
    assert_eq!(
        map_confirm_scancode(SCANCODE_ESCAPE, true),
        Some(DisplayEvent::HostDeny)
    );
    assert_eq!(map_confirm_scancode(SCANCODE_L, true), None);
}

#[test]
fn ux02_address_editor_mouse_drag_selection_and_shortcuts() {
    use wasos_display::{
        AddressEditor, SCANCODE_A, SCANCODE_LEFT, SCANCODE_RIGHT, SCANCODE_TAB,
        map_address_scancode_full, map_shortcut_scancode_with_mods,
    };

    let mut ed = AddressEditor::new();
    ed.set_text_and_select_all("http://localhost:8080/index.wasm");
    assert_eq!(ed.selected_text(), Some("http://localhost:8080/index.wasm"));

    // Reemplazar selección al escribir.
    ed.insert_text("https://example.com/app.wasm");
    assert_eq!(ed.text, "https://example.com/app.wasm");
    assert_eq!(ed.selected_range(), None);

    // Arrastre con el ratón desde x=0 hasta ~60 px selecciona prefijo.
    ed.mouse_down(0.0, 1, 13.5);
    ed.mouse_drag(60.0, 13.5);
    ed.mouse_up();
    let dragged = ed.selected_text().expect("arrastre debe crear selección");
    assert!(dragged.starts_with("http"));

    // Doble clic selecciona palabra y triple clic / Ctrl+A selecciona todo.
    ed.mouse_down(120.0, 2, 13.5);
    assert!(ed.selected_text().is_some());
    ed.mouse_down(10.0, 3, 13.5);
    assert_eq!(ed.selected_text(), Some(ed.text.as_str()));

    // Copy y Cut respetan selección (salto por palabra consume el separador "://").
    ed.move_home(false);
    ed.move_word_right(true);
    assert_eq!(ed.selected_text(), Some("https://"));
    assert_eq!(ed.copy_text(), Some("https://"));
    assert_eq!(ed.cut_text().as_deref(), Some("https://"));
    assert_eq!(ed.text, "example.com/app.wasm");

    // Atajos completos de edición y pestañas.
    assert_eq!(
        map_address_scancode_full(SCANCODE_A, true, true, false, false),
        Some(DisplayEvent::AddressSelectAll)
    );
    assert_eq!(
        map_address_scancode_full(SCANCODE_LEFT, true, false, true, false),
        Some(DisplayEvent::AddressCursorLeftSelect)
    );
    assert_eq!(
        map_address_scancode_full(SCANCODE_RIGHT, true, true, true, false),
        Some(DisplayEvent::AddressWordRight { select: true })
    );
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_TAB, true, true, false, false),
        Some(DisplayEvent::SwitchTabNext)
    );
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_TAB, true, true, true, false),
        Some(DisplayEvent::SwitchTabPrev)
    );
}

#[test]
fn ux02_address_editor_unicode_and_oversize_paste_attack() {
    use wasos_display::{ADDRESS_MAX_BYTES, AddressEditor};

    let mut ed = AddressEditor::new();
    let payload = format!("\0\r\n\thttps://niño.local/{}", "á".repeat(400));
    ed.insert_text(&payload);
    assert!(ed.text.len() <= ADDRESS_MAX_BYTES);
    assert!(!ed.text.contains('\0'));
    assert!(!ed.text.contains('\n'));
    assert!(ed.text.is_char_boundary(ed.text.len()));

    // Índices invertidos o fuera de rango nunca provocan panic.
    ed.anchor = Some(9999);
    ed.cursor = 2;
    assert!(ed.selected_text().is_some());
    ed.delete_selection();
    ed.mouse_drag(-100.0, 13.5);
    ed.mouse_up();
    ed.ensure_cursor_visible(100.0, 13.5);
}

#[test]
fn ux03_antialiased_font_icons_and_error_card_hits() {
    use wasos_display::{
        ChromeUiState, ErrorCardHit, error_card_layout, hit_test_error_card, measure_text,
        render_chrome_rgba_with_ui, render_empty_content_rgba_with_state,
    };
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

    // Tipografía proporcional escala con el tamaño y distingue anchos ('i' < 'W').
    assert!(measure_text("W", 14.0) > measure_text("i", 14.0));
    assert!(measure_text("WasOS", 18.0) > measure_text("WasOS", 11.0));

    let tabs = [ChromeTabBarItem {
        label: "[1] Escena 3D".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "http://localhost:8080/scene3d.wasm".to_owned(),
        address_editing: true,
        address_cursor: 10,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "AOT HIT".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let chrome = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &bar,
        &ChromeUiState {
            address_selection: Some((0, 7)),
            aot_flash: 0.8,
            loading_progress: Some(0.5),
            ..ChromeUiState::default()
        },
    );
    assert_eq!(chrome.len(), 800 * 68 * 4);
    // La línea inferior de destello AOT HIT pinta verde brillante en y=67.
    let bottom_idx = (67 * 800 + 10) * 4;
    assert!(chrome[bottom_idx + 1] > chrome[bottom_idx]);

    // Tarjeta de error con botones clicables [Reintentar] y [Cambiar a RED OK].
    let err_img = render_empty_content_rgba_with_state(
        800,
        540,
        "WasOS · Error en pestana",
        &["MODO SOLO LOCAL: solo se permite 127.0.0.1"],
        true,
        true,
        Some(ErrorCardHit::Retry),
    );
    assert_eq!(err_img.len(), 800 * 540 * 4);
    let layout = error_card_layout(800, 540, true, true);
    let r = layout.retry_btn.unwrap();
    let a = layout.allow_net_btn.unwrap();
    assert_eq!(
        hit_test_error_card(
            800,
            608,
            68,
            true,
            true,
            r.x + r.w * 0.5,
            68.0 + r.y + r.h * 0.5
        ),
        Some(ErrorCardHit::Retry)
    );
    assert_eq!(
        hit_test_error_card(
            800,
            608,
            68,
            true,
            true,
            a.x + a.w * 0.5,
            68.0 + a.y + a.h * 0.5
        ),
        Some(ErrorCardHit::AllowNetwork)
    );
}

#[test]
fn display_full_keyboard_and_mouse_buttons() {
    use wasos_display::{
        SCANCODE_0, SCANCODE_4, SCANCODE_9, SCANCODE_F1, SCANCODE_F12, SCANCODE_INSERT,
        SCANCODE_LALT, SCANCODE_LCTRL, SCANCODE_LSHIFT, SCANCODE_MINUS, SCANCODE_PAGEDOWN,
        SCANCODE_PAGEUP, SCANCODE_RALT, SCANCODE_RCTRL, SCANCODE_RSHIFT, SCANCODE_S,
        SCANCODE_SLASH, SCANCODE_SPACE, SCANCODE_TAB, SCANCODE_Y, SCANCODE_Z, map_mouse_button,
        map_scancode_with_meta, map_shortcut_scancode_with_mods,
    };
    use wasos_protocol::{
        KEY_MOD_ALT, KEY_MOD_CTRL, KEY_MOD_SHIFT, MOUSE_BUTTON_LEFT, MOUSE_BUTTON_MIDDLE,
        MOUSE_BUTTON_RIGHT, MOUSE_BUTTON_X1, MOUSE_BUTTON_X2,
    };

    // A y Flecha izquierda conservan `a=1`, pero `b` distingue el scancode físico.
    let left_ev = map_scancode(SCANCODE_LEFT, true).unwrap();
    let a_ev = map_scancode(SCANCODE_A, true).unwrap();
    assert_ne!(left_ev, a_ev);
    assert_eq!(
        map_scancode(SCANCODE_S, true),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(4, KeyAction::Down, SCANCODE_S, 0).unwrap()
        ))
    );

    // Dígitos, letras faltantes, puntuación, navegación y teclas de función.
    for (sc, expected) in [
        (SCANCODE_0, b'0' as u32),
        (SCANCODE_4, b'4' as u32),
        (SCANCODE_9, b'9' as u32),
        (SCANCODE_Y, b'y' as u32),
        (SCANCODE_Z, b'z' as u32),
        (SCANCODE_TAB, 9),
        (SCANCODE_DELETE, 127),
        (SCANCODE_MINUS, b'-' as u32),
        (SCANCODE_SLASH, b'/' as u32),
        (SCANCODE_F1, 0x4000_0000 | SCANCODE_F1),
        (SCANCODE_F12, 0x4000_0000 | SCANCODE_F12),
        (SCANCODE_INSERT, 0x4000_0000 | SCANCODE_INSERT),
        (SCANCODE_PAGEUP, 0x4000_0000 | SCANCODE_PAGEUP),
        (SCANCODE_PAGEDOWN, 0x4000_0000 | SCANCODE_PAGEDOWN),
    ] {
        assert_eq!(
            map_scancode_with_meta(sc, true, KEY_MOD_SHIFT),
            Some(DisplayEvent::Input(
                InputEvent::key_with_meta(expected, KeyAction::Down, sc, KEY_MOD_SHIFT).unwrap()
            ))
        );
    }

    // Modificadores y teclas no reservadas con Ctrl llegan al guest (ej. Doom: Ctrl=disparar).
    for sc in [
        SCANCODE_LCTRL,
        SCANCODE_RCTRL,
        SCANCODE_LSHIFT,
        SCANCODE_RSHIFT,
        SCANCODE_LALT,
        SCANCODE_RALT,
    ] {
        let mods = match sc {
            SCANCODE_LCTRL | SCANCODE_RCTRL => KEY_MOD_CTRL,
            SCANCODE_LSHIFT | SCANCODE_RSHIFT => KEY_MOD_SHIFT,
            _ => KEY_MOD_ALT,
        };
        assert_eq!(
            map_shortcut_scancode_with_mods(
                sc,
                true,
                mods == KEY_MOD_CTRL,
                mods == KEY_MOD_SHIFT,
                mods == KEY_MOD_ALT,
            ),
            Some(DisplayEvent::Input(
                InputEvent::key_with_meta(0x4000_0000 | sc, KeyAction::Down, sc, mods).unwrap()
            ))
        );
    }
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_SPACE, true, true, false, false),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(32, KeyAction::Down, SCANCODE_SPACE, KEY_MOD_CTRL).unwrap()
        ))
    );
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_LEFT, true, true, true, false),
        Some(DisplayEvent::Input(
            InputEvent::key_with_meta(
                1,
                KeyAction::Down,
                SCANCODE_LEFT,
                KEY_MOD_CTRL | KEY_MOD_SHIFT
            )
            .unwrap()
        ))
    );
    // Atajos reservados siguen capturados por el host.
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_W, true, true, false, false),
        Some(DisplayEvent::CloseActiveTab)
    );
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_W, false, true, false, false),
        None
    );

    // Mapeo completo de botones de ratón SDL3 -> protocolo WasOS.
    assert_eq!(map_mouse_button(1), Some(MOUSE_BUTTON_LEFT));
    assert_eq!(map_mouse_button(2), Some(MOUSE_BUTTON_MIDDLE));
    assert_eq!(map_mouse_button(3), Some(MOUSE_BUTTON_RIGHT));
    assert_eq!(map_mouse_button(4), Some(MOUSE_BUTTON_X1));
    assert_eq!(map_mouse_button(5), Some(MOUSE_BUTTON_X2));
    assert_eq!(map_mouse_button(0), None);
    assert_eq!(map_mouse_button(6), None);
}
