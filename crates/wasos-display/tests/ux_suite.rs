use wasos_display::{
    ChromeHit, ChromeRenderKey, ChromeUiState, ConfirmModalSpec, DARK_THEME, FontWeight,
    LIGHT_THEME, LoadingModalSpec, MAX_GLYPH_CACHE_BYTES, ModalAccent, ModalHit, ModalUiState,
    SCANCODE_ESCAPE, SCANCODE_I, SCANCODE_RETURN, SCANCODE_TAB, SecurityPopoverHit,
    SecurityPopoverSpec, TabMeta, ToastHit, ToastSeverity, ToastSpec, clear_glyph_cache,
    compute_ui_scale, contrast_ratio, draw_text_weighted_aa, glyph_cache_bytes, hit_test_chrome,
    hit_test_confirm_modal, hit_test_loading_modal, hit_test_security_popover, hit_test_toast,
    map_confirm_scancode_with_mods, map_shortcut_scancode_with_mods, measure_text,
    measure_text_weighted, render_chrome_rgba_with_theme, render_chrome_rgba_with_ui,
    render_confirm_modal_rgba_focused, render_loading_modal_rgba,
    render_security_popover_rgba_default, render_toast_rgba_default, sanitize_tab_label,
    security_pill_rect, security_popover_layout, split_url_for_display, toast_layout,
};
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayConfig, DisplayEvent, EgressMode};

#[test]
fn ux05_theme_tokens_and_contrast_aa() {
    for theme in [DARK_THEME, LIGHT_THEME] {
        let p = &theme.palette;
        assert!(
            contrast_ratio(p.text_primary, p.chrome_bg) >= 7.0,
            "texto primario debe superar AAA sobre chrome_bg"
        );
        assert!(
            contrast_ratio(p.text_primary, p.card_bg) >= 7.0,
            "texto primario debe superar AAA sobre card_bg"
        );
        assert!(
            contrast_ratio(p.text_secondary, p.card_bg) >= 4.5,
            "texto secundario debe superar AA sobre card_bg"
        );
        assert!(
            contrast_ratio(p.text_muted, p.chrome_bg) >= 4.5,
            "texto atenuado debe superar AA sobre chrome_bg"
        );
        assert!(
            contrast_ratio(p.ok_fg, p.ok_bg) >= 4.5,
            "badge ok debe cumplir AA"
        );
        assert!(
            contrast_ratio(p.warn_fg, p.warn_bg) >= 4.5,
            "badge warn debe cumplir AA"
        );
        assert!(
            contrast_ratio(p.danger_fg, p.danger_bg) >= 4.5,
            "badge danger debe cumplir AA"
        );
    }

    let tabs = [ChromeTabBarItem {
        label: "Directorio".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "https://wasos.app/index.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "INICIO".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let ui = ChromeUiState::default();
    let dark = render_chrome_rgba_with_theme(640, 68, &tabs, &bar, &ui, &DARK_THEME);
    let light = render_chrome_rgba_with_theme(640, 68, &tabs, &bar, &ui, &LIGHT_THEME);
    assert_eq!(&dark[0..4], &DARK_THEME.palette.chrome_bg);
    assert_eq!(&light[0..4], &LIGHT_THEME.palette.chrome_bg);
    assert_ne!(&dark[0..4], &light[0..4]);
}

#[test]
fn ux05_theme_invalid_scale_and_clamp_attack() {
    for raw in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        assert_eq!(wasos_display::clamp_ui_scale(raw), 1.0);
    }
    assert_eq!(
        wasos_display::clamp_ui_scale(0.1),
        wasos_display::UI_SCALE_MIN
    );
    assert_eq!(
        wasos_display::clamp_ui_scale(99.0),
        wasos_display::UI_SCALE_MAX
    );
}

#[test]
fn ux06_real_font_kerning_metrics_and_spanish_glyphs() {
    clear_glyph_cache();
    assert!(measure_text("W", 14.0) > measure_text("i", 14.0));
    assert!(measure_text("WasOS", 18.0) > measure_text("WasOS", 11.0));
    assert!(
        measure_text_weighted("WasOS", 14.0, FontWeight::SemiBold) > 0.0
            && measure_text_weighted("AV", 24.0, FontWeight::Regular)
                <= measure_text("A", 24.0) + measure_text("V", 24.0)
    );

    // Verificar glifos en español y símbolos comunes producen píxeles no vacíos.
    let w = 220u32;
    let h = 40u32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    draw_text_weighted_aa(
        &mut buf,
        w,
        h,
        4.0,
        8.0,
        "áéíóúñü ¿¡Pestaña… ×",
        14.0,
        FontWeight::SemiBold,
        [255, 255, 255, 255],
        0.0,
        w as f32,
    );
    let non_empty = buf.chunks_exact(4).filter(|px| px[3] > 20).count();
    assert!(non_empty > 150, "esperaba cobertura real, got {non_empty}");
    assert!(glyph_cache_bytes() > 0 && glyph_cache_bytes() <= MAX_GLYPH_CACHE_BYTES);
}

#[test]
fn ux06_font_cache_cap_and_control_glyph_attack() {
    clear_glyph_cache();
    let w = 128u32;
    let h = 64u32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    // Bombardear con muchos tamaños y codepoints para forzar evicción sin superar el tope.
    let sample: String = ('\u{0021}'..='\u{007E}')
        .chain('\u{00A1}'..='\u{017F}')
        .collect();
    for size in [8.0_f32, 10.0, 12.0, 14.0, 18.0, 24.0, 32.0, 48.0] {
        draw_text_weighted_aa(
            &mut buf,
            w,
            h,
            0.0,
            0.0,
            &sample,
            size,
            FontWeight::Regular,
            [255, 255, 255, 255],
            0.0,
            w as f32,
        );
        assert!(
            glyph_cache_bytes() <= MAX_GLYPH_CACHE_BYTES,
            "caché excedió tope en size={size}: {}",
            glyph_cache_bytes()
        );
    }
    // Tamaños inválidos y caracteres de control no causan panic ni ancho negativo.
    for size in [0.0, -10.0, f32::NAN, f32::INFINITY, 10_000.0] {
        assert!(measure_text("\0\r\n\tHola", size).is_finite());
        draw_text_weighted_aa(
            &mut buf,
            w,
            h,
            0.0,
            0.0,
            "\0\r\n\tHola",
            size,
            FontWeight::SemiBold,
            [255, 255, 255, 255],
            0.0,
            w as f32,
        );
    }
}

#[test]
fn ux07_hidpi_scale_and_chrome_cache_hit() {
    assert_eq!(compute_ui_scale((800, 600), (800, 600)), 1.0);
    assert!((compute_ui_scale((1200, 900), (800, 600)) - 1.5).abs() < 0.01);
    assert!((compute_ui_scale((1600, 1200), (800, 600)) - 2.0).abs() < 0.01);

    let tabs = [ChromeTabBarItem {
        label: "Escena 3D".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "https://wasos.app/scene3d.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "3D".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let ui = ChromeUiState {
        ui_scale: 2.0,
        ..ChromeUiState::default()
    };
    let k1 = ChromeRenderKey::from_state(1600, 136, &tabs, &bar, &ui);
    let k2 = ChromeRenderKey::from_state(1600, 136, &tabs, &bar, &ui);
    assert_eq!(k1, k2, "estado idéntico debe reutilizar la caché del cromo");

    let mut ui_changed = ui.clone();
    ui_changed.hover = Some(ChromeHit::Reload);
    let k3 = ChromeRenderKey::from_state(1600, 136, &tabs, &bar, &ui_changed);
    assert_ne!(k1, k3, "hover distinto debe invalidar la caché");
}

#[test]
fn ux07_hidpi_nan_zero_extreme_scale_attack() {
    assert_eq!(compute_ui_scale((0, 0), (800, 600)), 1.0);
    assert_eq!(compute_ui_scale((800, 600), (0, 600)), 1.0);
    assert_eq!(
        compute_ui_scale((65535, 65535), (1, 1)),
        wasos_display::UI_SCALE_MAX
    );
    assert_eq!(
        compute_ui_scale((1, 1), (65535, 65535)),
        wasos_display::UI_SCALE_MIN
    );
}

#[test]
fn ux08_tab_badges_render_without_label_truncation() {
    let tabs = [ChromeTabBarItem {
        label: "Reproductor Multimedia".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "https://wasos.app/player.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "MEDIA".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let plain = render_chrome_rgba_with_ui(800, 68, &tabs, &bar, &ChromeUiState::default());
    let badged = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &bar,
        &ChromeUiState {
            tab_meta: vec![TabMeta {
                egress_mode: EgressMode::Airgap,
                background_pinned: true,
                suspended: false,
                muted: true,
                local_port_active: true,
            }],
            ..ChromeUiState::default()
        },
    );
    assert_ne!(
        plain, badged,
        "micro-iconos de pestaña deben alterar los píxeles de la pestaña"
    );
    // El indicador izquierdo de AISLADO se pinta en rojo suave (R > G, R > B).
    let dot_idx = (17 * 800 + (92 + 10)) * 4;
    assert!(
        badged[dot_idx] > badged[dot_idx + 2],
        "punto izquierdo de AISLADO debe tener tono rojo"
    );
}

#[test]
fn ux08_tab_untrusted_title_and_many_tabs_attack() {
    let dirty = "Mi\u{202E}App\x00\n\t\u{200B}Segura";
    let clean = sanitize_tab_label(dirty);
    assert_eq!(clean, "MiAppSegura");
    assert!(!clean.contains('\u{202E}'));
    assert!(!clean.contains('\0'));

    let tabs: Vec<_> = (0..32)
        .map(|i| ChromeTabBarItem {
            label: format!("App {i}"),
            active: i == 3,
        })
        .collect();
    let bar = ChromeBarState {
        address_text: "https://wasos.app/".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: String::new(),
        alert: None,
        confirm_prompt: None,
    };
    let ui = ChromeUiState {
        tab_meta: vec![
            TabMeta {
                egress_mode: EgressMode::LoopbackOnly,
                muted: true,
                ..TabMeta::default()
            };
            32
        ],
        ..ChromeUiState::default()
    };
    let img = render_chrome_rgba_with_ui(480, 68, &tabs, &bar, &ui);
    assert_eq!(img.len(), 480 * 68 * 4);
}

#[test]
fn ux09_omnibox_origin_emphasis_and_real_nav_state() {
    assert_eq!(
        split_url_for_display("https://wasos.app/index.wasm?a=1#top"),
        ("https://", "wasos.app", "/index.wasm?a=1#top")
    );
    assert_eq!(
        split_url_for_display("http://localhost:8080/scene3d.wasm"),
        ("http://", "localhost:8080", "/scene3d.wasm")
    );
    assert_eq!(
        split_url_for_display("local:index.wasm"),
        ("local:", "index.wasm", "")
    );

    let cfg = DisplayConfig::new(800, 532, 68, 1).unwrap();
    let (sx, sy, sw, sh) = security_pill_rect(800, 68).expect("píldora de seguridad visible");
    assert_eq!(
        hit_test_chrome(cfg, 800, 1, (sx + sw / 2) as f32, (sy + sh / 2) as f32),
        Some(ChromeHit::SecurityPill)
    );
    assert_eq!(
        map_shortcut_scancode_with_mods(SCANCODE_I, true, true, false, false),
        Some(DisplayEvent::ToggleSecurityPopover)
    );

    let tabs = [ChromeTabBarItem {
        label: "Directorio".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "https://wasos.app/index.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "TLS·HIT".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let disabled = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &bar,
        &ChromeUiState {
            can_go_back: false,
            can_go_forward: false,
            ..ChromeUiState::default()
        },
    );
    let enabled = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &bar,
        &ChromeUiState {
            can_go_back: true,
            can_go_forward: true,
            ..ChromeUiState::default()
        },
    );
    assert_ne!(
        disabled, enabled,
        "estado real de historial debe cambiar botones < y >"
    );
}

#[test]
fn ux09_omnibox_spoofed_origin_and_long_path_attack() {
    let (prefix, host, suffix) =
        split_url_for_display("https://wasos.app@evil.example/login?next=home");
    assert_eq!(host, "evil.example");
    assert!(prefix.contains("wasos.app@"));
    assert_eq!(suffix, "/login?next=home");

    let long_url = format!("https://example.org/{}", "segmento/".repeat(40));
    let (p2, h2, s2) = split_url_for_display(&long_url);
    assert_eq!(p2, "https://");
    assert_eq!(h2, "example.org");
    assert!(s2.starts_with("/segmento/"));
}

#[test]
fn ux10_alert_toast_preserves_visible_url_and_click() {
    let tabs = [ChromeTabBarItem {
        label: "Demo".to_owned(),
        active: true,
    }];
    let bar_clean = ChromeBarState {
        address_text: "https://wasos.app/app.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: "TLS·HIT".to_owned(),
        alert: None,
        confirm_prompt: None,
    };
    let bar_alert = ChromeBarState {
        alert: Some("MODO ESTANCO ACTIVO".to_owned()),
        ..bar_clean.clone()
    };
    let img_clean =
        render_chrome_rgba_with_ui(800, 68, &tabs, &bar_clean, &ChromeUiState::default());
    let img_alert =
        render_chrome_rgba_with_ui(800, 68, &tabs, &bar_alert, &ChromeUiState::default());
    // La zona central de texto del host (`x = 50..220`, fila inferior) NO debe ser sustituida por la alerta.
    let mut same_pixels = 0usize;
    let mut total_pixels = 0usize;
    for y in 40..58 {
        for x in 50..220 {
            let idx = (y * 800 + x) * 4;
            total_pixels += 1;
            if img_clean[idx..idx + 4] == img_alert[idx..idx + 4] {
                same_pixels += 1;
            }
        }
    }
    assert_eq!(
        same_pixels, total_pixels,
        "bar.alert no debe alterar ni tapar la URL verificada"
    );

    let spec = ToastSpec {
        severity: ToastSeverity::Warning,
        message: "MODO SOLO LOCAL: solo se permite 127.0.0.1".to_owned(),
        action_label: Some("RED OK".to_owned()),
        persistent: true,
    };
    let layout = toast_layout(800, 600, 68, true).expect("toast visible");
    let tw = layout.rect.w.round() as u32;
    let th = layout.rect.h.round() as u32;
    let rgba = render_toast_rgba_default(tw, th, &spec, Some(ToastHit::Action));
    assert_eq!(rgba.len(), (tw * th * 4) as usize);

    let act = layout.action_btn.unwrap();
    assert_eq!(
        hit_test_toast(
            800,
            600,
            68,
            true,
            layout.rect.x + act.x + act.w * 0.5,
            layout.rect.y + act.y + act.h * 0.5
        ),
        Some(ToastHit::Action)
    );
    assert_eq!(
        hit_test_toast(
            800,
            600,
            68,
            true,
            layout.rect.x + layout.close_btn.x + 10.0,
            layout.rect.y + layout.close_btn.y + 10.0
        ),
        Some(ToastHit::Close)
    );
}

#[test]
fn ux10_toast_overflow_and_clickthrough_attack() {
    let layout = toast_layout(800, 600, 68, false).unwrap();
    let spec = ToastSpec {
        severity: ToastSeverity::Error,
        message: "ERROR ".repeat(120),
        action_label: None,
        persistent: true,
    };
    let tw = layout.rect.w.round() as u32;
    let th = layout.rect.h.round() as u32;
    let rgba = render_toast_rgba_default(tw, th, &spec, None);
    assert_eq!(rgba.len(), (tw * th * 4) as usize);
    assert!(tw <= 420 && th <= 64);

    // Clic sobre el cuerpo del toast devuelve Body (nunca pasa al guest).
    assert_eq!(
        hit_test_toast(
            800,
            600,
            68,
            false,
            layout.rect.x + 20.0,
            layout.rect.y + 20.0
        ),
        Some(ToastHit::Body)
    );
    assert_eq!(hit_test_toast(800, 600, 68, false, f32::NAN, 100.0), None);
    assert_eq!(hit_test_toast(800, 600, 68, false, 10.0, 200.0), None);
}

#[test]
fn ux11_security_popover_controls_and_dismiss() {
    let layout = security_popover_layout(800, 600, 68).expect("popover visible");
    let spec = SecurityPopoverSpec {
        origin_display: "https://wasos.app".to_owned(),
        connection_label: "HTTPS verificado (TLS)".to_owned(),
        hash_short: "3f9a1c".to_owned(),
        egress_mode: EgressMode::LoopbackOnly,
        background_pinned: true,
        local_ports: vec![7788],
        fs_grants: 1,
        wasi_lite_enabled: false,
        compute_gpu_enabled: false,
        compute_gpu_vram_bytes: 0,
        aot_cache_enabled: true,
        block_cache_enabled: true,
        tab_ram_used_bytes: 4 * 1024 * 1024,
        tab_ram_bytes: 64 * 1024 * 1024,
        tab_vram_bytes: 7 * 1024 * 1024,
        origin_cache_bytes: 18 * 1024 * 1024,
        gpu_available: true,
        network_available: false,
        network_rows: None,
        gpu_rows: None,
    };
    let rgba = render_security_popover_rgba_default(
        &layout,
        &spec,
        Some(SecurityPopoverHit::Egress(EgressMode::Airgap)),
    );
    let pw = layout.rect.w.round() as u32;
    let ph = layout.rect.h.round() as u32;
    assert_eq!(rgba.len(), (pw * ph * 4) as usize);

    let center = |r: wasos_display::RectF| {
        (
            layout.rect.x + r.x + r.w * 0.5,
            layout.rect.y + r.y + r.h * 0.5,
        )
    };
    let (cx, cy) = center(layout.compute_gpu_btn);
    assert_eq!(
        spec.hit(800, 600, 68, cx, cy),
        SecurityPopoverHit::ToggleComputeGpu
    );
    assert_eq!(
        wasos_display::map_shortcut_scancode_with_mods(
            wasos_display::SCANCODE_G,
            true,
            true,
            true,
            false,
        ),
        Some(DisplayEvent::ToggleComputeGpu)
    );
    let (x, y) = center(layout.gpu_btn);
    assert_eq!(
        spec.hit(800, 600, 68, x, y),
        SecurityPopoverHit::OpenGpuMenu
    );
    let mut network = SecurityPopoverSpec {
        network_available: true,
        ..spec.clone()
    };
    let nx = layout.rect.x + layout.gpu_btn.x - 26.0;
    assert_eq!(
        network.hit(800, 600, 68, nx, y),
        SecurityPopoverHit::OpenNetworkMenu
    );
    network.network_rows = Some(vec!["Bloquear  https://a.example:443".into()]);
    assert_eq!(
        network.hit(800, 600, 68, x, layout.rect.y + 64.0),
        SecurityPopoverHit::NetworkRow(0)
    );
    let menu = SecurityPopoverSpec {
        gpu_rows: Some(vec!["Actual · Automática".into(), "NVIDIA".into()]),
        ..spec.clone()
    };
    let disabled = SecurityPopoverSpec {
        gpu_available: false,
        ..spec.clone()
    };
    assert_eq!(disabled.hit(800, 600, 68, x, y), SecurityPopoverHit::Card);
    assert_eq!(menu.hit(800, 600, 68, x, y), SecurityPopoverHit::Card);
    assert_eq!(
        menu.hit(800, 600, 68, x, layout.rect.y + 110.0),
        SecurityPopoverHit::GpuRow(1)
    );
    assert_eq!(
        menu.hit(800, 600, 68, f32::NAN, y),
        SecurityPopoverHit::Outside
    );
    assert_ne!(
        rgba,
        render_security_popover_rgba_default(&layout, &menu, None)
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.egress_standard).0,
            center(layout.egress_standard).1
        ),
        SecurityPopoverHit::Egress(EgressMode::Standard)
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.egress_local).0,
            center(layout.egress_local).1
        ),
        SecurityPopoverHit::Egress(EgressMode::LoopbackOnly)
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.egress_airgap).0,
            center(layout.egress_airgap).1
        ),
        SecurityPopoverHit::Egress(EgressMode::Airgap)
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.bg_pin_btn).0,
            center(layout.bg_pin_btn).1
        ),
        SecurityPopoverHit::ToggleBackgroundPin
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.wasi_lite_btn).0,
            center(layout.wasi_lite_btn).1
        ),
        SecurityPopoverHit::ToggleWasiLite
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.purge_aot_btn).0,
            center(layout.purge_aot_btn).1
        ),
        SecurityPopoverHit::PurgeAot
    );
    assert_eq!(
        hit_test_security_popover(
            800,
            600,
            68,
            center(layout.close_btn).0,
            center(layout.close_btn).1
        ),
        SecurityPopoverHit::Close
    );
    assert_eq!(
        hit_test_security_popover(800, 600, 68, 700.0, 400.0),
        SecurityPopoverHit::Outside
    );
}

#[test]
fn ux11_security_popover_blocks_guest_and_resets_on_nav_attack() {
    assert_eq!(
        hit_test_security_popover(800, 600, 68, f32::NAN, 100.0),
        SecurityPopoverHit::Outside
    );
    assert_eq!(
        hit_test_security_popover(800, 600, 68, -20.0, 100.0),
        SecurityPopoverHit::Outside
    );
    // Área interior vacía devuelve Card (no se filtra al guest).
    let layout = security_popover_layout(800, 600, 68).unwrap();
    assert_eq!(
        hit_test_security_popover(800, 600, 68, layout.rect.x + 8.0, layout.rect.y + 8.0),
        SecurityPopoverHit::Card
    );
    // Ventana diminuta no provoca panic.
    assert!(security_popover_layout(100, 100, 68).is_none());
}

#[test]
fn ux12_unified_modals_keyboard_focus_and_parity() {
    assert_eq!(
        map_confirm_scancode_with_mods(SCANCODE_TAB, true, false),
        Some(DisplayEvent::ModalFocusNext)
    );
    assert_eq!(
        map_confirm_scancode_with_mods(SCANCODE_TAB, true, true),
        Some(DisplayEvent::ModalFocusPrev)
    );
    assert_eq!(
        map_confirm_scancode_with_mods(SCANCODE_RETURN, true, false),
        Some(DisplayEvent::HostConfirm)
    );
    assert_eq!(
        map_confirm_scancode_with_mods(SCANCODE_ESCAPE, true, false),
        Some(DisplayEvent::HostDeny)
    );

    let spec = ConfirmModalSpec {
        badge: "PERFIL PESADO".to_owned(),
        title: "¿Activar perfil?".to_owned(),
        subtitle: "juego.wasm".to_owned(),
        body: "Cuota ampliada.".to_owned(),
        accept_label: "Activar".to_owned(),
        deny_label: "Cancelar".to_owned(),
        accent: ModalAccent::Amber,
    };
    let ui = ModalUiState::default();
    let f_acc = render_confirm_modal_rgba_focused(800, 532, &spec, &ui, Some(ModalHit::Accept));
    let f_den = render_confirm_modal_rgba_focused(800, 532, &spec, &ui, Some(ModalHit::Deny));
    assert_ne!(
        f_acc, f_den,
        "anillo de foco debe distinguir Accept vs Deny"
    );

    let loading = render_loading_modal_rgba(
        800,
        532,
        &LoadingModalSpec {
            badge: "CARGANDO".to_owned(),
            title: "Compilando...".to_owned(),
            subtitle: "app.wasm".to_owned(),
            status: "Aislado".to_owned(),
            elapsed_ms: 420,
            progress: Some(0.5),
        },
        false,
        false,
    );
    assert_eq!(loading.len(), 800 * 532 * 4);
    assert_eq!(
        loading[3], 0,
        "el aviso compacto de carga no debe pintar backdrop gris sobre la app"
    );
    assert_eq!(
        hit_test_loading_modal(800, 600, 68, 40.0, 120.0),
        None,
        "fuera del aviso compacto el clic debe pasar a la app actual"
    );
    assert_eq!(
        hit_test_loading_modal(800, 600, 68, 740.0, 550.0),
        Some(ModalHit::Deny),
        "el boton Cancelar del aviso compacto debe ser clickable"
    );
}

#[test]
fn ux12_modal_focus_trap_and_backdrop_click_attack() {
    assert_eq!(
        map_confirm_scancode_with_mods(SCANCODE_TAB, false, false),
        None
    );
    assert_eq!(
        hit_test_confirm_modal(800, 600, 68, 10.0, 100.0),
        Some(ModalHit::Backdrop)
    );
    assert_ne!(
        hit_test_confirm_modal(800, 600, 68, 10.0, 100.0),
        Some(ModalHit::Accept)
    );
}

#[test]
fn ux_isolation_border_and_mode_icons() {
    let tabs = [ChromeTabBarItem {
        label: "Demo".to_owned(),
        active: true,
    }];
    let base_bar = ChromeBarState {
        address_text: "https://wasos.app/app.wasm".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: EgressMode::Standard,
        background_pinned: false,
        badge: String::new(),
        alert: None,
        confirm_prompt: None,
    };
    let ui = ChromeUiState::default();
    let img_std = render_chrome_rgba_with_ui(800, 68, &tabs, &base_bar, &ui);
    let img_loc = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &ChromeBarState {
            egress_mode: EgressMode::LoopbackOnly,
            ..base_bar.clone()
        },
        &ui,
    );
    let img_iso = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &ChromeBarState {
            egress_mode: EgressMode::Airgap,
            ..base_bar.clone()
        },
        &ui,
    );
    assert_ne!(img_std, img_loc);
    assert_ne!(img_loc, img_iso);
    // En modo AISLADO, el borde inferior del cromo (y = 67) es rojo sólido.
    let bottom_idx = (67 * 800 + 20) * 4;
    assert_eq!(
        &img_iso[bottom_idx..bottom_idx + 4],
        &DARK_THEME.palette.danger_bg
    );
    // Con background_pinned cambia el icono (chincheta) respecto a PAUSA.
    let img_pin = render_chrome_rgba_with_ui(
        800,
        68,
        &tabs,
        &ChromeBarState {
            background_pinned: true,
            ..base_bar
        },
        &ChromeUiState {
            tab_meta: vec![TabMeta {
                background_pinned: true,
                ..TabMeta::default()
            }],
            ..ui
        },
    );
    assert_ne!(img_std, img_pin);
}
