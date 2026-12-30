mod canvas;
mod modals;
mod text;

use canvas::Canvas;
pub use canvas::compose_rgba_over;
pub(crate) use canvas::{blend_color, brighten};
pub use modals::{
    ConfirmModalLayout, ConfirmModalSpec, ErrorCardHit, ErrorCardLayout, LoadingModalSpec,
    ModalAccent, ModalHit, ModalUiState, RectF, confirm_modal_layout, error_card_layout,
    hit_test_confirm_modal, hit_test_error_card, hit_test_loading_modal, render_confirm_modal_rgba,
    render_confirm_modal_rgba_focused, render_empty_content_rgba,
    render_empty_content_rgba_with_state, render_loading_modal_rgba,
};
use text::char_to_byte;
pub(crate) use text::{clip_text_with_ellipsis, wrap_text};
pub use text::{sanitize_tab_label, split_url_for_display};

use crate::font::{FontWeight, measure_text, measure_text_weighted};
use crate::layout::{
    CHROME_AIRGAP_WIDTH, CHROME_BG_PIN_WIDTH, CHROME_DISMISS_ALERT_WIDTH, CHROME_NEW_TAB_WIDTH,
    CHROME_TAB_CLOSE_MIN_TAB_WIDTH, CHROME_TAB_CLOSE_WIDTH, CHROME_TABS_START_X, ChromeHit,
    address_text_origin_x, airgap_button_x, bg_pin_button_x, chrome_addr_rect,
    chrome_tab_slot_width, chrome_top_row_height, dismiss_alert_button_x, new_tab_button_x,
    security_pill_rect,
};
use crate::theme::{DARK_THEME, Theme, clamp_ui_scale, with_alpha};
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

/// Metadatos visuales estructurados por pestaña (UX08), evitando etiquetas de texto plano.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabMeta {
    pub egress_mode: EgressMode,
    pub background_pinned: bool,
    pub suspended: bool,
    pub muted: bool,
    pub local_port_active: bool,
}

impl Default for TabMeta {
    fn default() -> Self {
        Self {
            egress_mode: EgressMode::Standard,
            background_pinned: false,
            suspended: false,
            muted: false,
            local_port_active: false,
        }
    }
}

/// Estado visual enriquecido de la barra superior (no altera `ChromeBarState`).
#[derive(Clone, Debug, PartialEq)]
pub struct ChromeUiState {
    pub address_selection: Option<(usize, usize)>,
    pub address_scroll_x: f32,
    pub caret_alpha: f32,
    pub hover: Option<ChromeHit>,
    pub pressed: Option<ChromeHit>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading_progress: Option<f32>,
    pub aot_flash: f32,
    pub ui_scale: f32,
    pub tab_meta: Vec<TabMeta>,
    pub popover_open: bool,
}

impl Default for ChromeUiState {
    fn default() -> Self {
        Self {
            address_selection: None,
            address_scroll_x: 0.0,
            caret_alpha: 1.0,
            hover: None,
            pressed: None,
            can_go_back: true,
            can_go_forward: true,
            loading_progress: None,
            aot_flash: 0.0,
            ui_scale: 1.0,
            tab_meta: Vec::new(),
            popover_open: false,
        }
    }
}

/// Clave compacta para evitar re-rasterizar la textura del cromo cuando nada cambió (UX07).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeRenderKey {
    pub width: u32,
    pub height: u32,
    pub tabs: Vec<ChromeTabBarItem>,
    pub bar: ChromeBarState,
    pub selection: Option<(usize, usize)>,
    pub scroll_q: i32,
    pub caret_q: u8,
    pub hover: Option<ChromeHit>,
    pub pressed: Option<ChromeHit>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading_q: Option<u8>,
    pub aot_flash_q: u8,
    pub ui_scale_q: u16,
    pub tab_meta: Vec<TabMeta>,
    pub popover_open: bool,
}

impl ChromeRenderKey {
    pub fn from_state(
        width: u32,
        height: u32,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        ui: &ChromeUiState,
    ) -> Self {
        Self {
            width,
            height,
            tabs: tabs.to_vec(),
            bar: bar.clone(),
            selection: ui.address_selection,
            scroll_q: (ui.address_scroll_x * 4.0).round() as i32,
            caret_q: (ui.caret_alpha.clamp(0.0, 1.0) * 32.0).round() as u8,
            hover: ui.hover,
            pressed: ui.pressed,
            can_go_back: ui.can_go_back,
            can_go_forward: ui.can_go_forward,
            loading_q: ui
                .loading_progress
                .map(|p| (p.clamp(0.0, 1.0) * 100.0).round() as u8),
            aot_flash_q: (ui.aot_flash.clamp(0.0, 1.0) * 64.0).round() as u8,
            ui_scale_q: (clamp_ui_scale(ui.ui_scale) * 100.0).round() as u16,
            tab_meta: ui.tab_meta.clone(),
            popover_open: ui.popover_open,
        }
    }
}

/// Rasteriza la barra superior confiable del host usando el estado visual por defecto.
pub fn render_chrome_rgba(
    win_w: u32,
    chrome_h: u32,
    tabs: &[ChromeTabBarItem],
    bar: &ChromeBarState,
) -> Vec<u8> {
    render_chrome_rgba_with_ui(win_w, chrome_h, tabs, bar, &ChromeUiState::default())
}

/// Rasteriza la barra superior confiable usando tokens, tipografía real, micro-iconos y omnibox en 3 zonas.
pub fn render_chrome_rgba_with_ui(
    win_w: u32,
    chrome_h: u32,
    tabs: &[ChromeTabBarItem],
    bar: &ChromeBarState,
    ui: &ChromeUiState,
) -> Vec<u8> {
    render_chrome_rgba_with_theme(win_w, chrome_h, tabs, bar, ui, &DARK_THEME)
}

/// Variante parametrizada por `Theme` (UX05).
pub fn render_chrome_rgba_with_theme(
    win_w: u32,
    chrome_h: u32,
    tabs: &[ChromeTabBarItem],
    bar: &ChromeBarState,
    ui: &ChromeUiState,
    theme: &Theme,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = chrome_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };
    let p = &theme.palette;

    let top_h = chrome_top_row_height(h) as f32;
    let btn_y = 4.0_f32;
    let btn_h = (top_h - 6.0).clamp(18.0, 26.0);
    let scale = clamp_ui_scale(ui.ui_scale);
    let tab_font = (if h >= 64 { 12.2 } else { 11.2 } * scale).clamp(10.0, 22.0);
    let url_font = (if h >= 64 { 12.8 } else { 11.5 } * scale).clamp(10.0, 24.0);
    let pill_font = (if h >= 64 { 10.6 } else { 10.0 } * scale).clamp(9.0, 18.0);

    // Superficie base del cromo y divisor sutil.
    c.fill_rect(0, 0, w as i32, h as i32, p.chrome_bg);
    c.fill_rect(0, (h as i32) - 1, w as i32, 1, p.chrome_border);

    // Botones de navegación <, >, R con estado real de historial.
    for (x, hit, enabled) in [
        (4.0_f32, ChromeHit::Back, ui.can_go_back),
        (32.0_f32, ChromeHit::Forward, ui.can_go_forward),
        (60.0_f32, ChromeHit::Reload, true),
    ] {
        let is_hover = enabled && ui.hover == Some(hit);
        let is_pressed = enabled && ui.pressed == Some(hit);
        let bg = if is_pressed {
            p.control_pressed
        } else if is_hover {
            p.control_hover
        } else {
            p.control_bg
        };
        let fg = if !enabled {
            p.text_disabled
        } else if is_hover || is_pressed {
            p.text_primary
        } else {
            p.text_secondary
        };
        let dy = if is_pressed { 1.0 } else { 0.0 };
        c.fill_rounded_rect(x, btn_y + dy, 24.0, btn_h, theme.radii.md - 1.0, bg);
        let cx = x + 12.0;
        let cy = btn_y + dy + btn_h * 0.5;
        match hit {
            ChromeHit::Back => c.draw_icon_arrow_left(cx, cy, 4.3, fg),
            ChromeHit::Forward => c.draw_icon_arrow_right(cx, cy, 4.3, fg),
            ChromeHit::Reload if ui.loading_progress.is_some() => {
                c.draw_icon_close(cx, cy, 4.0, fg)
            }
            ChromeHit::Reload => c.draw_icon_reload(cx, cy, 4.5, fg),
            _ => {}
        }
    }

    // Pestañas con micro-iconos estructurados (UX08).
    let slot_w = chrome_tab_slot_width(w, tabs.len()) as f32;
    for (idx, item) in tabs.iter().enumerate() {
        let meta = ui.tab_meta.get(idx).copied().unwrap_or_default();
        let tx = CHROME_TABS_START_X as f32 + (idx as f32) * slot_w;
        let tw = (slot_w - 4.0).max(8.0);
        let tab_hover = ui.hover == Some(ChromeHit::Tab(idx));
        let close_hover = ui.hover == Some(ChromeHit::CloseTab(idx));
        let tab_pressed = ui.pressed == Some(ChromeHit::Tab(idx));
        let dy = if tab_pressed { 1.0 } else { 0.0 };

        let bg = if item.active {
            p.tab_active
        } else if tab_hover || close_hover {
            p.tab_hover
        } else {
            p.tab_idle
        };
        c.fill_rounded_rect(tx, btn_y + dy, tw, btn_h, theme.radii.md, bg);
        if item.active {
            let active_is_isolated = bar.egress_mode == EgressMode::Airgap;
            let active_border = if active_is_isolated {
                with_alpha(p.danger_soft, 200)
            } else {
                p.tab_active_border
            };
            let active_accent = if active_is_isolated {
                p.danger_soft
            } else {
                p.accent
            };
            c.stroke_rounded_rect(
                tx,
                btn_y + dy,
                tw,
                btn_h,
                theme.radii.md,
                1.1,
                active_border,
            );
            c.fill_rounded_rect(
                tx + 10.0,
                btn_y + dy + 0.5,
                (tw - 20.0).max(4.0),
                2.0,
                1.0,
                active_accent,
            );
        }

        let show_close = tw >= CHROME_TAB_CLOSE_MIN_TAB_WIDTH as f32;
        let mut left_cursor = tx + 8.0;
        let mut right_cursor = if show_close {
            tx + tw - CHROME_TAB_CLOSE_WIDTH as f32 - 4.0
        } else {
            tx + tw - 6.0
        };

        // Indicador izquierdo de red / puerto local (sin texto [LOCAL]/[AISLADO]).
        let status_dot = match meta.egress_mode {
            EgressMode::Airgap => Some(p.danger_soft),
            EgressMode::LoopbackOnly => Some(p.warn_soft),
            EgressMode::Standard if meta.local_port_active => Some(p.ok_soft),
            EgressMode::Standard => None,
        };
        if let Some(dot_col) = status_dot
            && tw >= 32.0
        {
            let cy = btn_y + dy + btn_h * 0.5;
            c.fill_rounded_rect(left_cursor, cy - 3.0, 6.0, 6.0, 3.0, dot_col);
            left_cursor += 10.0;
        }

        // Micro-iconos derechos: audio muteado, suspendida, chincheta (fijada en segundo plano).
        if tw >= 76.0 {
            let cy = btn_y + dy + btn_h * 0.5;
            if meta.muted {
                c.draw_icon_muted(right_cursor - 5.0, cy, p.text_muted);
                right_cursor -= 13.0;
            }
            if meta.suspended {
                c.draw_icon_pin_dot(right_cursor - 5.0, cy, false, p.text_disabled);
                right_cursor -= 11.0;
            } else if meta.background_pinned {
                c.draw_icon_pushpin(right_cursor - 5.5, cy, true, p.ok_soft);
                right_cursor -= 13.0;
            }
        }

        let label_avail = (right_cursor - left_cursor).max(0.0);
        if label_avail > 8.0 {
            let clean = sanitize_tab_label(&item.label);
            let clipped = clip_text_with_ellipsis(&clean, tab_font, label_avail);
            let ty = btn_y + dy + (btn_h - tab_font) * 0.5;
            let fg = if item.active {
                p.text_primary
            } else if meta.suspended {
                p.text_disabled
            } else {
                p.text_secondary
            };
            let weight = if item.active {
                FontWeight::SemiBold
            } else {
                FontWeight::Regular
            };
            c.draw_text_w(
                left_cursor,
                ty,
                &clipped,
                tab_font,
                weight,
                fg,
                tx + 4.0,
                right_cursor,
            );
        }
        if show_close {
            let close_x = tx + tw - CHROME_TAB_CLOSE_WIDTH as f32 - 1.0;
            let close_y = btn_y + dy + (btn_h - 15.0) * 0.5;
            if close_hover || ui.pressed == Some(ChromeHit::CloseTab(idx)) {
                c.fill_rounded_rect(
                    close_x,
                    close_y,
                    15.0,
                    15.0,
                    4.0,
                    with_alpha(p.danger_bg, 232),
                );
            } else if item.active || tab_hover {
                c.fill_rounded_rect(
                    close_x,
                    close_y,
                    15.0,
                    15.0,
                    4.0,
                    with_alpha(p.control_hover, 180),
                );
            }
            let x_col = if close_hover {
                p.danger_fg
            } else if item.active {
                p.text_secondary
            } else {
                p.text_muted
            };
            c.draw_icon_close(close_x + 7.5, close_y + 7.5, 3.0, x_col);
        }
    }

    if let Some(plus_x) = new_tab_button_x(w, tabs.len()) {
        let is_hover = ui.hover == Some(ChromeHit::NewTab);
        let is_pressed = ui.pressed == Some(ChromeHit::NewTab);
        let dy = if is_pressed { 1.0 } else { 0.0 };
        let bg = if is_pressed {
            p.control_pressed
        } else if is_hover {
            p.control_hover
        } else {
            p.control_bg
        };
        c.fill_rounded_rect(
            plus_x as f32,
            btn_y + dy,
            CHROME_NEW_TAB_WIDTH as f32,
            btn_h,
            theme.radii.md - 1.0,
            bg,
        );
        c.draw_icon_plus(
            plus_x as f32 + CHROME_NEW_TAB_WIDTH as f32 * 0.5,
            btn_y + dy + btn_h * 0.5,
            4.5,
            if is_hover {
                p.text_primary
            } else {
                p.text_secondary
            },
        );
    }

    // Fila inferior: omnibox en 3 zonas + controles rápidos de red y segundo plano.
    let (addr_x, addr_y, addr_w, addr_h) = chrome_addr_rect(w, h);
    let addr_xf = addr_x as f32;
    let addr_yf = addr_y as f32;
    let addr_wf = addr_w as f32;
    let addr_hf = addr_h as f32;
    let airgap_x = airgap_button_x(w);
    let bg_pin_x = bg_pin_button_x(w);

    if let Some(ax) = airgap_x {
        let (base_bg, fg, label) = match bar.egress_mode {
            EgressMode::Standard => (p.neutral_pill_bg, p.neutral_pill_fg, "RED"),
            EgressMode::LoopbackOnly => (p.warn_bg, p.warn_fg, "LOCAL"),
            EgressMode::Airgap => (p.danger_bg, p.danger_fg, "AISLADO"),
        };
        let is_hover = ui.hover == Some(ChromeHit::Airgap);
        let is_pressed = ui.pressed == Some(ChromeHit::Airgap);
        let bg = if is_pressed {
            brighten(base_bg, 22)
        } else if is_hover {
            brighten(base_bg, 12)
        } else {
            base_bg
        };
        let dy = if is_pressed { 1.0 } else { 0.0 };
        c.fill_rounded_rect(
            ax as f32,
            addr_yf + dy,
            CHROME_AIRGAP_WIDTH as f32,
            addr_hf,
            theme.radii.sm,
            bg,
        );
        let icx = ax as f32 + 12.5;
        let icy = addr_yf + dy + addr_hf * 0.5;
        match bar.egress_mode {
            EgressMode::Standard => c.draw_icon_globe(icx, icy, 4.9, fg),
            EgressMode::LoopbackOnly => c.draw_icon_house(icx, icy, 4.8, fg),
            EgressMode::Airgap => c.draw_icon_lock(icx, icy + 0.3, fg),
        }
        let ty = addr_yf + dy + (addr_hf - pill_font) * 0.5;
        let label_x = if bar.egress_mode == EgressMode::Standard {
            ax as f32 + 25.0
        } else {
            ax as f32 + 22.0
        };
        c.draw_text_w(
            label_x,
            ty,
            label,
            pill_font,
            FontWeight::SemiBold,
            fg,
            ax as f32 + 2.0,
            (ax + CHROME_AIRGAP_WIDTH) as f32 - 2.0,
        );
    }

    if let Some(bx) = bg_pin_x {
        let (base_bg, fg, label) = if bar.background_pinned {
            (p.ok_bg, p.ok_fg, "FONDO")
        } else {
            (p.neutral_pill_bg, p.neutral_pill_fg, "PAUSA")
        };
        let is_hover = ui.hover == Some(ChromeHit::BackgroundPin);
        let is_pressed = ui.pressed == Some(ChromeHit::BackgroundPin);
        let bg = if is_pressed {
            brighten(base_bg, 22)
        } else if is_hover {
            brighten(base_bg, 12)
        } else {
            base_bg
        };
        let dy = if is_pressed { 1.0 } else { 0.0 };
        c.fill_rounded_rect(
            bx as f32,
            addr_yf + dy,
            CHROME_BG_PIN_WIDTH as f32,
            addr_hf,
            theme.radii.sm,
            bg,
        );
        c.draw_icon_pushpin(
            bx as f32 + 12.0,
            addr_yf + dy + addr_hf * 0.5,
            bar.background_pinned,
            fg,
        );
        let ty = addr_yf + dy + (addr_hf - pill_font) * 0.5;
        c.draw_text_w(
            bx as f32 + 21.0,
            ty,
            label,
            pill_font,
            FontWeight::SemiBold,
            fg,
            bx as f32 + 2.0,
            (bx + CHROME_BG_PIN_WIDTH) as f32 - 2.0,
        );
    }

    // Omnibox: fondo y borde.
    let addr_hover = ui.hover == Some(ChromeHit::AddressBar);
    let addr_bg = if bar.address_editing {
        p.omnibox_focus_bg
    } else if addr_hover {
        p.omnibox_hover
    } else {
        p.omnibox_bg
    };
    let addr_border = if bar.address_editing {
        p.accent
    } else if bar.confirm_prompt.is_some() {
        p.warn_soft
    } else if bar.egress_mode == EgressMode::Airgap {
        with_alpha(p.danger_soft, 215)
    } else if bar.alert.is_some() {
        with_alpha(p.warn_soft, 150)
    } else if addr_hover || ui.popover_open {
        p.omnibox_border_hover
    } else {
        p.omnibox_border
    };
    c.fill_rounded_rect(addr_xf, addr_yf, addr_wf, addr_hf, theme.radii.md, addr_bg);
    c.stroke_rounded_rect(
        addr_xf,
        addr_yf,
        addr_wf,
        addr_hf,
        theme.radii.md,
        if bar.address_editing || bar.egress_mode == EgressMode::Airgap {
            1.5
        } else {
            1.0
        },
        addr_border,
    );

    // Zona 1 (izquierda): píldora clicable de identidad/seguridad.
    if let Some((sx, sy, sw, sh)) = security_pill_rect(w, h) {
        let s_hover = ui.hover == Some(ChromeHit::SecurityPill) || ui.popover_open;
        let is_https = bar.address_text.starts_with("https://");
        let is_loopback = bar.address_text.starts_with("http://localhost")
            || bar.address_text.starts_with("http://127.0.0.1");
        let (pill_bg, icon_col) = match bar.egress_mode {
            EgressMode::Airgap => (with_alpha(p.danger_bg, 86), p.danger_soft),
            EgressMode::LoopbackOnly => (with_alpha(p.warn_bg, 68), p.warn_soft),
            EgressMode::Standard if is_https => (with_alpha(p.ok_bg, 56), p.ok_soft),
            EgressMode::Standard if is_loopback => (with_alpha(p.warn_bg, 44), p.warn_soft),
            EgressMode::Standard => (p.control_bg, p.text_secondary),
        };
        let bg = if s_hover {
            brighten(pill_bg, 18)
        } else {
            pill_bg
        };
        c.fill_rounded_rect(
            sx as f32,
            sy as f32,
            sw as f32,
            sh as f32,
            theme.radii.sm,
            bg,
        );
        let cx = sx as f32 + sw as f32 * 0.5;
        let cy = sy as f32 + sh as f32 * 0.5;
        match bar.egress_mode {
            EgressMode::Airgap => c.draw_icon_lock(cx, cy + 0.3, icon_col),
            EgressMode::LoopbackOnly => c.draw_icon_house(cx, cy, 4.7, icon_col),
            EgressMode::Standard if is_https => c.draw_icon_globe(cx, cy, 4.8, icon_col),
            EgressMode::Standard if is_loopback => c.draw_icon_house(cx, cy, 4.7, icon_col),
            _ => c.draw_icon_file(cx, cy, icon_col),
        }
    }

    let text_origin_x = address_text_origin_x(w, h);
    let url_ty = addr_yf + (addr_hf - url_font) * 0.5;

    // Zona 2 (centro) y Zona 3 (derecha).
    if bar.address_editing {
        let clip_max = (addr_xf + addr_wf - 10.0).max(text_origin_x + 4.0);
        let draw_x = text_origin_x - ui.address_scroll_x.max(0.0);

        if let Some((sel_s, sel_e)) = ui.address_selection {
            let total = bar.address_text.chars().count();
            let s = sel_s.min(sel_e).min(total);
            let e = sel_s.max(sel_e).min(total);
            if s < e {
                let sb = char_to_byte(&bar.address_text, s);
                let eb = char_to_byte(&bar.address_text, e);
                let x0 =
                    (draw_x + measure_text(&bar.address_text[..sb], url_font)).max(text_origin_x);
                let x1 = (draw_x + measure_text(&bar.address_text[..eb], url_font)).min(clip_max);
                if x1 > x0 {
                    c.fill_rounded_rect(
                        x0,
                        addr_yf + 4.0,
                        x1 - x0,
                        (addr_hf - 8.0).max(10.0),
                        2.5,
                        p.selection,
                    );
                }
            }
        }

        c.draw_text(
            draw_x,
            url_ty,
            &bar.address_text,
            url_font,
            p.text_primary,
            text_origin_x,
            clip_max,
        );

        let cursor_b = char_to_byte(&bar.address_text, bar.address_cursor);
        let caret_x = draw_x + measure_text(&bar.address_text[..cursor_b], url_font);
        if caret_x >= text_origin_x - 1.0 && caret_x <= clip_max + 1.0 {
            let ca = (ui.caret_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            c.fill_rounded_rect(
                caret_x,
                addr_yf + 5.0,
                1.6,
                (addr_hf - 10.0).max(10.0),
                0.8,
                with_alpha(p.accent_soft, ca),
            );
        }
    } else {
        let mut right_edge = addr_xf + addr_wf - 6.0;

        // Botón × opcional para descartar alerta cuando no se usa toast externo.
        if bar.alert.is_some()
            && let Some(dx) = dismiss_alert_button_x(w, h)
        {
            let hover_x = ui.hover == Some(ChromeHit::DismissAlert);
            let bx = dx as f32;
            let by = addr_yf + (addr_hf - 18.0) * 0.5;
            c.fill_rounded_rect(
                bx,
                by,
                CHROME_DISMISS_ALERT_WIDTH as f32 - 4.0,
                18.0,
                theme.radii.sm - 0.5,
                if hover_x {
                    with_alpha(p.danger_bg, 232)
                } else {
                    with_alpha(p.warn_bg, 90)
                },
            );
            c.draw_icon_close(
                bx + (CHROME_DISMISS_ALERT_WIDTH as f32 - 4.0) * 0.5,
                by + 9.0,
                3.0,
                p.text_primary,
            );
            right_edge = bx - 6.0;
        }

        // Badge compacto a la derecha (HIT, DL, 3D, ERROR, INICIO, PAD).
        if !bar.badge.is_empty() && right_edge > text_origin_x + 80.0 {
            let bw = (measure_text_weighted(&bar.badge, pill_font, FontWeight::SemiBold) + 14.0)
                .min(right_edge - text_origin_x - 36.0);
            if bw > 24.0 {
                let bx = right_edge - bw;
                let bh = (addr_hf - 8.0).max(14.0);
                let by = addr_yf + (addr_hf - bh) * 0.5;
                let (bg, fg) = if bar.badge.contains("HIT") {
                    (p.ok_bg, p.ok_fg)
                } else if bar.badge.contains("ERROR") {
                    (p.danger_bg, p.danger_fg)
                } else if bar.badge.contains("3D") || bar.badge.contains("GPU") {
                    (p.gpu_bg, p.gpu_fg)
                } else {
                    (p.neutral_pill_bg, p.neutral_pill_fg)
                };
                c.fill_rounded_rect(bx, by, bw, bh, theme.radii.sm - 0.5, bg);
                let bty = by + (bh - pill_font) * 0.5;
                c.draw_text_w(
                    bx + 7.0,
                    bty,
                    &bar.badge,
                    pill_font,
                    FontWeight::SemiBold,
                    fg,
                    bx + 2.0,
                    bx + bw - 2.0,
                );
                right_edge = bx - 8.0;
            }
        }

        // UX10: La URL/origen verificado permanece SIEMPRE visible aunque exista `bar.alert`.
        let max_w = (right_edge - text_origin_x).max(0.0);
        if bar.host_dialog && !ui.popover_open {
            let msg = if bar.confirm_prompt.is_some() {
                "Esperando confirmación del host · "
            } else {
                "Diálogo del host activo · "
            };
            let mw = measure_text_weighted(msg, pill_font + 0.2, FontWeight::SemiBold);
            let show_prefix = mw < max_w * 0.6;
            let mut cur_x = text_origin_x;
            if show_prefix {
                c.draw_text_w(
                    cur_x,
                    url_ty,
                    msg,
                    pill_font + 0.2,
                    FontWeight::SemiBold,
                    p.warn_soft,
                    text_origin_x,
                    right_edge,
                );
                cur_x += mw;
            }
            let clipped =
                clip_text_with_ellipsis(&bar.address_text, url_font, (right_edge - cur_x).max(0.0));
            c.draw_text(
                cur_x,
                url_ty,
                &clipped,
                url_font,
                p.text_secondary,
                cur_x,
                right_edge,
            );
        } else {
            // UX09: Jerarquía visual anti-spoofing — esquema/userinfo y ruta atenuados, host efectivo en SemiBold.
            let (prefix, host, suffix) = split_url_for_display(&bar.address_text);
            let mut cur_x = text_origin_x;
            if !prefix.is_empty() && cur_x < right_edge {
                let pw = measure_text(prefix, url_font);
                c.draw_text(
                    cur_x,
                    url_ty,
                    prefix,
                    url_font,
                    p.text_muted,
                    text_origin_x,
                    right_edge,
                );
                cur_x += pw;
            }
            if !host.is_empty() && cur_x < right_edge {
                let hw = measure_text_weighted(host, url_font, FontWeight::SemiBold);
                c.draw_text_w(
                    cur_x,
                    url_ty,
                    host,
                    url_font,
                    FontWeight::SemiBold,
                    p.text_primary,
                    text_origin_x,
                    right_edge,
                );
                cur_x += hw;
            }
            if !suffix.is_empty() && cur_x < right_edge {
                let clipped_suf =
                    clip_text_with_ellipsis(suffix, url_font, (right_edge - cur_x).max(0.0));
                c.draw_text(
                    cur_x,
                    url_ty,
                    &clipped_suf,
                    url_font,
                    p.text_muted,
                    text_origin_x,
                    right_edge,
                );
            }
        }
    }

    // Barra de progreso / destello AOT HIT / borde rojo de aislamiento en el borde inferior del cromo.
    if ui.aot_flash > 0.01 {
        let a = (ui.aot_flash.clamp(0.0, 1.0) * 230.0).round() as u8;
        c.fill_rect(0, (h as i32) - 2, w as i32, 2, with_alpha(p.ok_soft, a));
    } else if let Some(progress) = ui.loading_progress {
        // Segmento indeterminado, sin simular un porcentaje de descarga.
        let phase = progress.clamp(0.0, 1.0);
        let width = (w as f32 * 0.24).round().max(16.0) as i32;
        let x = ((w as i32 + width) as f32 * phase) as i32 - width;
        let left = x.max(0);
        let right = (x + width).min(w as i32);
        c.fill_rect(0, h as i32 - 2, w as i32, 2, p.control_hover);
        if right > left {
            c.fill_rect(left, h as i32 - 2, right - left, 2, p.accent);
        }
    } else if bar.egress_mode == EgressMode::Airgap {
        c.fill_rect(0, (h as i32) - 2, w as i32, 2, p.danger_bg);
    }

    buf
}
