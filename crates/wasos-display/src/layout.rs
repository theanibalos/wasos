use wasos_protocol::{
    DisplayConfig, DisplayError, DisplayEvent, InputEvent, KEY_MOD_ALT, KEY_MOD_CTRL,
    KEY_MOD_SHIFT, KeyAction, MOUSE_BUTTON_LEFT, MOUSE_BUTTON_MIDDLE, MOUSE_BUTTON_RIGHT,
    MOUSE_BUTTON_X1, MOUSE_BUTTON_X2,
};

pub const SCANCODE_A: u32 = 4;
pub const SCANCODE_B: u32 = 5;
pub const SCANCODE_C: u32 = 6;
pub const SCANCODE_D: u32 = 7;
pub const SCANCODE_E: u32 = 8;
pub const SCANCODE_F: u32 = 9;
pub const SCANCODE_G: u32 = 10;
pub const SCANCODE_H: u32 = 11;
pub const SCANCODE_I: u32 = 12;
pub const SCANCODE_J: u32 = 13;
pub const SCANCODE_K: u32 = 14;
pub const SCANCODE_L: u32 = 15;
pub const SCANCODE_M: u32 = 16;
pub const SCANCODE_N: u32 = 17;
pub const SCANCODE_O: u32 = 18;
pub const SCANCODE_P: u32 = 19;
pub const SCANCODE_Q: u32 = 20;
pub const SCANCODE_R: u32 = 21;
pub const SCANCODE_S: u32 = 22;
pub const SCANCODE_T: u32 = 23;
pub const SCANCODE_U: u32 = 24;
pub const SCANCODE_V: u32 = 25;
pub const SCANCODE_W: u32 = 26;
pub const SCANCODE_X: u32 = 27;
pub const SCANCODE_Y: u32 = 28;
pub const SCANCODE_Z: u32 = 29;
pub const SCANCODE_1: u32 = 30;
pub const SCANCODE_2: u32 = 31;
pub const SCANCODE_3: u32 = 32;
pub const SCANCODE_4: u32 = 33;
pub const SCANCODE_5: u32 = 34;
pub const SCANCODE_6: u32 = 35;
pub const SCANCODE_7: u32 = 36;
pub const SCANCODE_8: u32 = 37;
pub const SCANCODE_9: u32 = 38;
pub const SCANCODE_0: u32 = 39;
pub const SCANCODE_RETURN: u32 = 40;
pub const SCANCODE_ESCAPE: u32 = 41;
pub const SCANCODE_BACKSPACE: u32 = 42;
pub const SCANCODE_TAB: u32 = 43;
pub const SCANCODE_SPACE: u32 = 44;
pub const SCANCODE_MINUS: u32 = 45;
pub const SCANCODE_EQUALS: u32 = 46;
pub const SCANCODE_LEFTBRACKET: u32 = 47;
pub const SCANCODE_RIGHTBRACKET: u32 = 48;
pub const SCANCODE_BACKSLASH: u32 = 49;
pub const SCANCODE_SEMICOLON: u32 = 51;
pub const SCANCODE_APOSTROPHE: u32 = 52;
pub const SCANCODE_GRAVE: u32 = 53;
pub const SCANCODE_COMMA: u32 = 54;
pub const SCANCODE_PERIOD: u32 = 55;
pub const SCANCODE_SLASH: u32 = 56;
pub const SCANCODE_F1: u32 = 58;
pub const SCANCODE_F2: u32 = 59;
pub const SCANCODE_F3: u32 = 60;
pub const SCANCODE_F4: u32 = 61;
pub const SCANCODE_F5: u32 = 62;
pub const SCANCODE_F6: u32 = 63;
pub const SCANCODE_F7: u32 = 64;
pub const SCANCODE_F8: u32 = 65;
pub const SCANCODE_F9: u32 = 66;
pub const SCANCODE_F10: u32 = 67;
pub const SCANCODE_F11: u32 = 68;
pub const SCANCODE_F12: u32 = 69;
pub const SCANCODE_INSERT: u32 = 73;
pub const SCANCODE_HOME: u32 = 74;
pub const SCANCODE_PAGEUP: u32 = 75;
pub const SCANCODE_DELETE: u32 = 76;
pub const SCANCODE_END: u32 = 77;
pub const SCANCODE_PAGEDOWN: u32 = 78;
pub const SCANCODE_RIGHT: u32 = 79;
pub const SCANCODE_LEFT: u32 = 80;
pub const SCANCODE_DOWN: u32 = 81;
pub const SCANCODE_UP: u32 = 82;
pub const SCANCODE_LCTRL: u32 = 224;
pub const SCANCODE_LSHIFT: u32 = 225;
pub const SCANCODE_LALT: u32 = 226;
pub const SCANCODE_RCTRL: u32 = 228;
pub const SCANCODE_RSHIFT: u32 = 229;
pub const SCANCODE_RALT: u32 = 230;

const SDLK_SCANCODE_MASK: u32 = 0x4000_0000;

pub const TAB_MAX_SLOT_WIDTH: u32 = 220;
pub const CHROME_TABS_START_X: u32 = 92;
pub const CHROME_TAB_MAX_SLOT_WIDTH: u32 = 180;
pub const CHROME_NEW_TAB_WIDTH: u32 = 24;
pub const CHROME_TAB_CLOSE_WIDTH: u32 = 18;
pub const CHROME_TAB_CLOSE_MIN_TAB_WIDTH: u32 = 40;
pub const CHROME_AIRGAP_WIDTH: u32 = 82;
pub const CHROME_BG_PIN_WIDTH: u32 = 68;
pub const CHROME_DISMISS_ALERT_WIDTH: u32 = 24;
pub const CHROME_SECURITY_PILL_WIDTH: u32 = 26;
pub const ADDRESS_MAX_BYTES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeHit {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Airgap,
    BackgroundPin,
    SecurityPill,
    Back,
    Forward,
    Reload,
    AddressBar,
    DismissAlert,
}

/// Altura de la fila superior (navegación y pestañas) en función de `chrome_h`.
/// Para `chrome_h <= 56` mantiene 26 px para compatibilidad con tests existentes.
pub const fn chrome_top_row_height(chrome_h: u32) -> u32 {
    if chrome_h <= 56 { 26 } else { chrome_h / 2 }
}

/// Rectángulo `(x, y, w, h)` de la barra de direcciones (y botones de modo alineados a su fila).
pub fn chrome_addr_rect(win_w: u32, chrome_h: u32) -> (i32, i32, i32, i32) {
    let top_h = chrome_top_row_height(chrome_h);
    let addr_y = (top_h + 2) as i32;
    let addr_h = (chrome_h as i32 - addr_y - 4).max(18);
    let airgap_x = airgap_button_x(win_w);
    let bg_pin_x = bg_pin_button_x(win_w);
    let addr_w = match bg_pin_x.or(airgap_x) {
        Some(bx) => (bx as i32 - 8).max(8),
        None => (win_w as i32 - 8).max(8),
    };
    (4, addr_y, addr_w, addr_h)
}

/// Rectángulo `(x, y, w, h)` de la píldora de identidad/seguridad dentro del omnibox.
pub fn security_pill_rect(win_w: u32, chrome_h: u32) -> Option<(i32, i32, i32, i32)> {
    let (ax, ay, aw, ah) = chrome_addr_rect(win_w, chrome_h);
    (aw >= 140).then_some((
        ax + 3,
        ay + 3,
        CHROME_SECURITY_PILL_WIDTH as i32,
        (ah - 6).max(12),
    ))
}

/// Coordenada X donde comienza el texto de la URL dentro de la barra de direcciones.
pub fn address_text_origin_x(win_w: u32, chrome_h: u32) -> f32 {
    if let Some((sx, _, sw, _)) = security_pill_rect(win_w, chrome_h) {
        (sx + sw + 7) as f32
    } else {
        14.0
    }
}

/// Coordenada X del botón `×` para descartar una alerta dentro de la barra de direcciones.
pub fn dismiss_alert_button_x(win_w: u32, chrome_h: u32) -> Option<i32> {
    let (ax, _, aw, _) = chrome_addr_rect(win_w, chrome_h);
    (aw >= 80).then_some(ax + aw - CHROME_DISMISS_ALERT_WIDTH as i32 - 4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub fn content_viewport(cfg: DisplayConfig, win_w: u32, win_h: u32) -> Option<ViewportRect> {
    let avail_h = win_h.checked_sub(cfg.chrome_height)?;
    if win_w == 0 || avail_h == 0 || cfg.width == 0 || cfg.height == 0 {
        return None;
    }
    let lhs = (win_w as u64).checked_mul(cfg.height as u64)?;
    let rhs = (avail_h as u64).checked_mul(cfg.width as u64)?;
    let (w, h) = if lhs >= rhs {
        let scaled_w = ((avail_h as u64) * (cfg.width as u64) / (cfg.height as u64))
            .max(1)
            .min(win_w as u64) as u32;
        (scaled_w, avail_h)
    } else {
        let scaled_h = ((win_w as u64) * (cfg.height as u64) / (cfg.width as u64))
            .max(1)
            .min(avail_h as u64) as u32;
        (win_w, scaled_h)
    };
    let x = (win_w - w) / 2;
    let y = cfg.chrome_height + (avail_h - h) / 2;
    Some(ViewportRect { x, y, w, h })
}

pub fn tab_slot_width_in_window(win_w: u32, tab_count: usize) -> u32 {
    if tab_count == 0 || win_w == 0 {
        return 0;
    }
    (win_w / tab_count as u32).min(TAB_MAX_SLOT_WIDTH).max(1)
}

pub fn tab_slot_width(cfg: DisplayConfig, tab_count: usize) -> u32 {
    tab_slot_width_in_window(cfg.window_width(), tab_count)
}

pub fn airgap_button_x(win_w: u32) -> Option<u32> {
    let min_w = CHROME_TABS_START_X + CHROME_NEW_TAB_WIDTH + CHROME_AIRGAP_WIDTH + 12;
    (win_w >= min_w).then_some(win_w - CHROME_AIRGAP_WIDTH - 4)
}

pub fn bg_pin_button_x(win_w: u32) -> Option<u32> {
    let ax = airgap_button_x(win_w)?;
    let min_w =
        CHROME_TABS_START_X + CHROME_NEW_TAB_WIDTH + CHROME_AIRGAP_WIDTH + CHROME_BG_PIN_WIDTH + 16;
    (win_w >= min_w).then_some(ax - CHROME_BG_PIN_WIDTH - 4)
}

pub fn chrome_tab_slot_width(win_w: u32, tab_count: usize) -> u32 {
    let reserve = CHROME_TABS_START_X + CHROME_NEW_TAB_WIDTH + 8;
    if tab_count == 0 || win_w <= reserve {
        return 0;
    }
    ((win_w - reserve) / tab_count as u32)
        .min(CHROME_TAB_MAX_SLOT_WIDTH)
        .max(1)
}

pub fn new_tab_button_x(win_w: u32, tab_count: usize) -> Option<u32> {
    if win_w < CHROME_TABS_START_X + CHROME_NEW_TAB_WIDTH + 4 {
        return None;
    }
    if tab_count == 0 {
        return Some(CHROME_TABS_START_X);
    }
    let slot = chrome_tab_slot_width(win_w, tab_count);
    if slot == 0 {
        return None;
    }
    let offset = slot.checked_mul(tab_count as u32)?;
    let x = CHROME_TABS_START_X.checked_add(offset)?;
    (x.checked_add(CHROME_NEW_TAB_WIDTH)? <= win_w).then_some(x)
}

pub fn hit_test_chrome(
    cfg: DisplayConfig,
    win_w: u32,
    tab_count: usize,
    win_x: f32,
    win_y: f32,
) -> Option<ChromeHit> {
    hit_test_chrome_with_alert(cfg, win_w, tab_count, false, win_x, win_y)
}

pub fn hit_test_chrome_with_alert(
    cfg: DisplayConfig,
    win_w: u32,
    tab_count: usize,
    has_alert: bool,
    win_x: f32,
    win_y: f32,
) -> Option<ChromeHit> {
    if !win_x.is_finite() || !win_y.is_finite() || win_x < 0.0 || win_y < 0.0 {
        return None;
    }
    if win_x >= win_w as f32 || win_y >= cfg.chrome_height as f32 {
        return None;
    }
    let top_h = chrome_top_row_height(cfg.chrome_height) as f32;
    if win_y < top_h {
        if win_y < 4.0 || win_y >= (top_h - 2.0) {
            return None;
        }
        if (4.0..28.0).contains(&win_x) {
            return Some(ChromeHit::Back);
        }
        if (32.0..56.0).contains(&win_x) {
            return Some(ChromeHit::Forward);
        }
        if (60.0..84.0).contains(&win_x) {
            return Some(ChromeHit::Reload);
        }
        if let Some(plus_x) = new_tab_button_x(win_w, tab_count) {
            let plus_end = plus_x + CHROME_NEW_TAB_WIDTH;
            if win_x >= plus_x as f32 && win_x < plus_end as f32 {
                return Some(ChromeHit::NewTab);
            }
        }
        if win_x >= CHROME_TABS_START_X as f32 && tab_count > 0 {
            let slot = chrome_tab_slot_width(win_w, tab_count);
            if slot == 0 {
                return None;
            }
            let rel = (win_x as u32) - CHROME_TABS_START_X;
            let idx = (rel / slot) as usize;
            if idx >= tab_count {
                return None;
            }
            let tab_w = slot.saturating_sub(4).max(8);
            let local_x = rel % slot;
            if tab_w >= CHROME_TAB_CLOSE_MIN_TAB_WIDTH
                && local_x >= tab_w - CHROME_TAB_CLOSE_WIDTH
                && local_x < tab_w
            {
                return Some(ChromeHit::CloseTab(idx));
            }
            return Some(ChromeHit::Tab(idx));
        }
        return None;
    }
    if let Some(airgap_x) = airgap_button_x(win_w) {
        let airgap_end = airgap_x + CHROME_AIRGAP_WIDTH;
        if win_x >= airgap_x as f32 && win_x < airgap_end as f32 {
            return Some(ChromeHit::Airgap);
        }
    }
    if let Some(bg_pin_x) = bg_pin_button_x(win_w) {
        let bg_pin_end = bg_pin_x + CHROME_BG_PIN_WIDTH;
        if win_x >= bg_pin_x as f32 && win_x < bg_pin_end as f32 {
            return Some(ChromeHit::BackgroundPin);
        }
    }
    if let Some((sx, sy, sw, sh)) = security_pill_rect(win_w, cfg.chrome_height)
        && win_x >= sx as f32
        && win_x < (sx + sw) as f32
        && win_y >= sy as f32
        && win_y < (sy + sh) as f32
    {
        return Some(ChromeHit::SecurityPill);
    }
    if has_alert
        && let Some(dx) = dismiss_alert_button_x(win_w, cfg.chrome_height)
        && win_x >= dx as f32
        && win_x < (dx + CHROME_DISMISS_ALERT_WIDTH as i32) as f32
    {
        return Some(ChromeHit::DismissAlert);
    }
    Some(ChromeHit::AddressBar)
}

pub fn sanitize_address_text(raw: &str) -> Option<String> {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() || ch == '\0' {
            continue;
        }
        if out.len() + ch.len_utf8() > 64 {
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
}

pub fn sanitize_address_paste(raw: &str, max_bytes: usize) -> Option<String> {
    if max_bytes == 0 {
        return None;
    }
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() || ch == '\0' {
            continue;
        }
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
}

pub fn map_address_scancode_with_mods(
    scancode: u32,
    down: bool,
    ctrl_held: bool,
) -> Option<DisplayEvent> {
    map_address_scancode_full(scancode, down, ctrl_held, false, false)
}

pub fn map_address_scancode_full(
    scancode: u32,
    down: bool,
    ctrl_held: bool,
    shift_held: bool,
    _alt_held: bool,
) -> Option<DisplayEvent> {
    if !down {
        return None;
    }
    if ctrl_held {
        return match scancode {
            SCANCODE_A => Some(DisplayEvent::AddressSelectAll),
            SCANCODE_C => Some(DisplayEvent::AddressCopy),
            SCANCODE_X => Some(DisplayEvent::AddressCut),
            SCANCODE_V => Some(DisplayEvent::AddressPaste),
            SCANCODE_LEFT => Some(DisplayEvent::AddressWordLeft { select: shift_held }),
            SCANCODE_RIGHT => Some(DisplayEvent::AddressWordRight { select: shift_held }),
            SCANCODE_HOME => Some(if shift_held {
                DisplayEvent::AddressHomeSelect
            } else {
                DisplayEvent::AddressHome
            }),
            SCANCODE_END => Some(if shift_held {
                DisplayEvent::AddressEndSelect
            } else {
                DisplayEvent::AddressEnd
            }),
            _ => None,
        };
    }
    if shift_held {
        return match scancode {
            SCANCODE_LEFT => Some(DisplayEvent::AddressCursorLeftSelect),
            SCANCODE_RIGHT => Some(DisplayEvent::AddressCursorRightSelect),
            SCANCODE_HOME => Some(DisplayEvent::AddressHomeSelect),
            SCANCODE_END => Some(DisplayEvent::AddressEndSelect),
            _ => map_address_scancode(scancode, down),
        };
    }
    map_address_scancode(scancode, down)
}

pub fn map_address_scancode(scancode: u32, down: bool) -> Option<DisplayEvent> {
    if !down {
        return None;
    }
    match scancode {
        SCANCODE_RETURN => Some(DisplayEvent::AddressSubmit),
        SCANCODE_BACKSPACE => Some(DisplayEvent::AddressBackspace),
        SCANCODE_DELETE => Some(DisplayEvent::AddressDelete),
        SCANCODE_LEFT => Some(DisplayEvent::AddressCursorLeft),
        SCANCODE_RIGHT => Some(DisplayEvent::AddressCursorRight),
        SCANCODE_HOME => Some(DisplayEvent::AddressHome),
        SCANCODE_END => Some(DisplayEvent::AddressEnd),
        SCANCODE_ESCAPE => Some(DisplayEvent::AddressCancel),
        _ => None,
    }
}

pub fn map_confirm_scancode_with_mods(
    scancode: u32,
    down: bool,
    shift_held: bool,
) -> Option<DisplayEvent> {
    if !down {
        return None;
    }
    match scancode {
        SCANCODE_RETURN => Some(DisplayEvent::HostConfirm),
        SCANCODE_ESCAPE => Some(DisplayEvent::HostDeny),
        SCANCODE_TAB => Some(if shift_held {
            DisplayEvent::ModalFocusPrev
        } else {
            DisplayEvent::ModalFocusNext
        }),
        _ => None,
    }
}

pub fn map_confirm_scancode(scancode: u32, down: bool) -> Option<DisplayEvent> {
    if !down {
        return None;
    }
    match scancode {
        SCANCODE_RETURN => Some(DisplayEvent::HostConfirm),
        SCANCODE_ESCAPE => Some(DisplayEvent::HostDeny),
        _ => None,
    }
}

pub fn format_address_with_cursor(text: &str, cursor_chars: usize) -> String {
    let total = text.chars().count();
    let clamped = cursor_chars.min(total);
    let byte_idx = text
        .char_indices()
        .nth(clamped)
        .map_or(text.len(), |(idx, _)| idx);
    let mut out = String::with_capacity(text.len() + 1);
    out.push_str(&text[..byte_idx]);
    out.push('|');
    out.push_str(&text[byte_idx..]);
    out
}

pub fn map_wheel(y: f32, direction: u32) -> Option<InputEvent> {
    if !y.is_finite() || y == 0.0 {
        return None;
    }
    let adjusted = if direction == 1 { -y } else { y };
    let rounded = if adjusted > 0.0 {
        adjusted.ceil()
    } else {
        adjusted.floor()
    };
    let dy = rounded.clamp(-120.0, 120.0) as i32;
    InputEvent::wheel(dy).ok()
}

pub fn map_pointer_in_window(
    cfg: DisplayConfig,
    win_w: u32,
    win_h: u32,
    win_x: f32,
    win_y: f32,
) -> Option<(u32, u32)> {
    if !win_x.is_finite() || !win_y.is_finite() || win_x < 0.0 || win_y < 0.0 {
        return None;
    }
    let vp = content_viewport(cfg, win_w, win_h)?;
    let x0 = vp.x as f32;
    let y0 = vp.y as f32;
    let x1 = (vp.x + vp.w) as f32;
    let y1 = (vp.y + vp.h) as f32;
    if win_x < x0 || win_x >= x1 || win_y < y0 || win_y >= y1 {
        return None;
    }
    let gx = (((win_x - x0) * (cfg.width as f32)) / (vp.w as f32)) as u32;
    let gy = (((win_y - y0) * (cfg.height as f32)) / (vp.h as f32)) as u32;
    Some((gx.min(cfg.width - 1), gy.min(cfg.height - 1)))
}

pub fn map_pointer(cfg: DisplayConfig, win_x: f32, win_y: f32) -> Option<(u32, u32)> {
    map_pointer_in_window(cfg, cfg.window_width(), cfg.window_height(), win_x, win_y)
}

pub fn hit_test_tab_in_window(
    cfg: DisplayConfig,
    win_w: u32,
    tab_count: usize,
    win_x: f32,
    win_y: f32,
) -> Option<usize> {
    if tab_count == 0 || !win_x.is_finite() || !win_y.is_finite() || win_x < 0.0 || win_y < 0.0 {
        return None;
    }
    if win_x >= win_w as f32 || win_y >= cfg.chrome_height as f32 {
        return None;
    }
    let slot = tab_slot_width_in_window(win_w, tab_count);
    let idx = ((win_x as u32) / slot) as usize;
    (idx < tab_count).then_some(idx)
}

pub fn hit_test_tab(cfg: DisplayConfig, tab_count: usize, win_x: f32, win_y: f32) -> Option<usize> {
    hit_test_tab_in_window(cfg, cfg.window_width(), tab_count, win_x, win_y)
}

pub fn map_mouse_button(sdl_button: u8) -> Option<u8> {
    match sdl_button {
        1 => Some(MOUSE_BUTTON_LEFT),
        2 => Some(MOUSE_BUTTON_MIDDLE),
        3 => Some(MOUSE_BUTTON_RIGHT),
        4 => Some(MOUSE_BUTTON_X1),
        5 => Some(MOUSE_BUTTON_X2),
        _ => None,
    }
}

pub fn map_shortcut_scancode(scancode: u32, down: bool, ctrl_held: bool) -> Option<DisplayEvent> {
    map_shortcut_scancode_with_mods(scancode, down, ctrl_held, false, false)
}

pub fn map_shortcut_scancode_with_mods(
    scancode: u32,
    down: bool,
    ctrl_held: bool,
    shift_held: bool,
    alt_held: bool,
) -> Option<DisplayEvent> {
    let mods = (if shift_held { KEY_MOD_SHIFT } else { 0 })
        | (if ctrl_held { KEY_MOD_CTRL } else { 0 })
        | (if alt_held { KEY_MOD_ALT } else { 0 });
    if ctrl_held {
        let shortcut = match scancode {
            SCANCODE_TAB => Some(if shift_held {
                DisplayEvent::SwitchTabPrev
            } else {
                DisplayEvent::SwitchTabNext
            }),
            SCANCODE_B => Some(DisplayEvent::ToggleBackgroundPin),
            SCANCODE_D => Some(DisplayEvent::DuplicateTab),
            SCANCODE_E => Some(DisplayEvent::ToggleAirgap),
            SCANCODE_I => Some(DisplayEvent::ToggleSecurityPopover),
            SCANCODE_T => Some(DisplayEvent::NewTab),
            SCANCODE_U if shift_held => Some(DisplayEvent::ToggleWasiLite),
            SCANCODE_G if shift_held => Some(DisplayEvent::ToggleComputeGpu),
            SCANCODE_W => Some(DisplayEvent::CloseActiveTab),
            SCANCODE_X if shift_held => Some(DisplayEvent::PurgeAotCache),
            SCANCODE_L => Some(DisplayEvent::FocusAddressBar),
            SCANCODE_R => Some(DisplayEvent::NavReload),
            SCANCODE_H => Some(DisplayEvent::ToggleHostDialog),
            SCANCODE_1 => Some(DisplayEvent::SwitchTab(0)),
            SCANCODE_2 => Some(DisplayEvent::SwitchTab(1)),
            SCANCODE_3 => Some(DisplayEvent::SwitchTab(2)),
            _ => None,
        };
        if let Some(ev) = shortcut {
            return down.then_some(ev);
        }
    }
    if alt_held && scancode == SCANCODE_D {
        return down.then_some(DisplayEvent::FocusAddressBar);
    }
    map_scancode_with_meta(scancode, down, mods)
}

pub fn map_scancode(scancode: u32, down: bool) -> Option<DisplayEvent> {
    map_scancode_with_meta(scancode, down, 0)
}

pub fn map_scancode_with_meta(scancode: u32, down: bool, mods: u32) -> Option<DisplayEvent> {
    let action = if down { KeyAction::Down } else { KeyAction::Up };
    let key_code = match scancode {
        SCANCODE_ESCAPE => 27,
        // Compatibilidad con apps previas: `a` conserva 1..=4, `b` distingue scancode físico.
        SCANCODE_LEFT | SCANCODE_A => 1,
        SCANCODE_RIGHT | SCANCODE_D => 2,
        SCANCODE_UP | SCANCODE_W => 3,
        SCANCODE_DOWN | SCANCODE_S => 4,
        SCANCODE_B => b'b' as u32,
        SCANCODE_C => b'c' as u32,
        SCANCODE_E => b'e' as u32,
        SCANCODE_F => b'f' as u32,
        SCANCODE_G => b'g' as u32,
        SCANCODE_H => b'h' as u32,
        SCANCODE_I => b'i' as u32,
        SCANCODE_J => b'j' as u32,
        SCANCODE_K => b'k' as u32,
        SCANCODE_L => b'l' as u32,
        SCANCODE_M => b'm' as u32,
        SCANCODE_N => b'n' as u32,
        SCANCODE_O => b'o' as u32,
        SCANCODE_P => b'p' as u32,
        SCANCODE_Q => b'q' as u32,
        SCANCODE_R => b'r' as u32,
        SCANCODE_T => b't' as u32,
        SCANCODE_U => b'u' as u32,
        SCANCODE_V => b'v' as u32,
        SCANCODE_X => b'x' as u32,
        SCANCODE_Y => b'y' as u32,
        SCANCODE_Z => b'z' as u32,
        SCANCODE_1..=SCANCODE_9 => b'1' as u32 + (scancode - SCANCODE_1),
        SCANCODE_0 => b'0' as u32,
        SCANCODE_SPACE => 32,
        SCANCODE_BACKSPACE => 8,
        SCANCODE_TAB => 9,
        SCANCODE_RETURN => 13,
        SCANCODE_DELETE => 127,
        SCANCODE_MINUS => b'-' as u32,
        SCANCODE_EQUALS => b'=' as u32,
        SCANCODE_LEFTBRACKET => b'[' as u32,
        SCANCODE_RIGHTBRACKET => b']' as u32,
        SCANCODE_BACKSLASH => b'\\' as u32,
        SCANCODE_SEMICOLON => b';' as u32,
        SCANCODE_APOSTROPHE => b'\'' as u32,
        SCANCODE_GRAVE => b'`' as u32,
        SCANCODE_COMMA => b',' as u32,
        SCANCODE_PERIOD => b'.' as u32,
        SCANCODE_SLASH => b'/' as u32,
        SCANCODE_F1..=SCANCODE_F12
        | SCANCODE_INSERT
        | SCANCODE_HOME
        | SCANCODE_PAGEUP
        | SCANCODE_END
        | SCANCODE_PAGEDOWN
        | SCANCODE_LCTRL
        | SCANCODE_LSHIFT
        | SCANCODE_LALT
        | SCANCODE_RCTRL
        | SCANCODE_RSHIFT
        | SCANCODE_RALT => SDLK_SCANCODE_MASK | scancode,
        _ => return None,
    };
    InputEvent::key_with_meta(key_code, action, scancode, mods)
        .ok()
        .map(DisplayEvent::Input)
}

pub const MAX_DROPPED_PATH_BYTES: usize = 4096;

/// Valida una ruta recibida por arrastrar y soltar (`SDL_EVENT_DROP_FILE`):
/// absoluta, sin `..`, sin bytes de control/bidi, y con extensión `.wasm`.
pub fn validate_dropped_wasm_path(raw: &str) -> Result<String, DisplayError> {
    if raw.is_empty() || raw.len() > MAX_DROPPED_PATH_BYTES {
        return Err(DisplayError::InvalidConfig);
    }
    if raw.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
    }) {
        return Err(DisplayError::InvalidConfig);
    }
    let path = std::path::Path::new(raw);
    if !path.is_absolute()
        || path
            .components()
            .any(|comp| matches!(comp, std::path::Component::ParentDir))
    {
        return Err(DisplayError::InvalidConfig);
    }
    let is_wasm = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"));
    if !is_wasm {
        return Err(DisplayError::InvalidConfig);
    }
    Ok(raw.to_owned())
}

pub fn validate_present_buffer(cfg: DisplayConfig, byte_len: usize) -> Result<(), DisplayError> {
    if byte_len == cfg.framebuffer_bytes() {
        Ok(())
    } else {
        Err(DisplayError::RenderFailed)
    }
}

pub fn validate_sized_buffer(width: u32, height: u32, byte_len: usize) -> Result<(), DisplayError> {
    if width == 0 || height == 0 || width > 2048 || height > 2048 {
        return Err(DisplayError::RenderFailed);
    }
    let Some(pixels) = (width as usize).checked_mul(height as usize) else {
        return Err(DisplayError::RenderFailed);
    };
    let Some(expected) = pixels.checked_mul(4) else {
        return Err(DisplayError::RenderFailed);
    };
    if byte_len == expected {
        Ok(())
    } else {
        Err(DisplayError::RenderFailed)
    }
}

/// Limpia una composición IME temporal (OS04) y ajusta el cursor a un límite UTF-8 válido.
pub fn sanitize_ime_preedit(raw: &str, cursor_chars: i32) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut char_count = 0usize;
    let target_chars = cursor_chars.max(0) as usize;
    let mut cursor_bytes = 0usize;
    for ch in raw.chars() {
        if ch.is_control() || ch == '\0' {
            continue;
        }
        if char_count >= wasos_protocol::MAX_INPUT_TEXT
            || out.len() + ch.len_utf8() > wasos_protocol::MAX_IME_BYTES
        {
            break;
        }
        out.push(ch);
        char_count += 1;
        if char_count <= target_chars {
            cursor_bytes = out.len();
        }
    }
    if out.is_empty() {
        None
    } else {
        debug_assert!(out.is_char_boundary(cursor_bytes));
        Some((out, cursor_bytes))
    }
}

/// Limpia un texto confirmado por IME (OS04) respetando `MAX_INPUT_TEXT` y `MAX_IME_BYTES`.
pub fn sanitize_ime_commit(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut char_count = 0usize;
    for ch in raw.chars() {
        if ch.is_control() || ch == '\0' {
            continue;
        }
        if char_count >= wasos_protocol::MAX_INPUT_TEXT
            || out.len() + ch.len_utf8() > wasos_protocol::MAX_IME_BYTES
        {
            break;
        }
        out.push(ch);
        char_count += 1;
    }
    (!out.is_empty()).then_some(out)
}

/// Normaliza un eje SDL3 (`-32768..=32767`) al rango acotado `IS02` (`-1000..=1000`).
pub fn normalize_gamepad_axis(raw: i16) -> i16 {
    let scaled = (raw as i32) * wasos_protocol::MAX_GAMEPAD_AXIS_MILLI / 32_767;
    scaled.clamp(
        -wasos_protocol::MAX_GAMEPAD_AXIS_MILLI,
        wasos_protocol::MAX_GAMEPAD_AXIS_MILLI,
    ) as i16
}

/// Cola de cierres de un mismo lote resueltos por identidad en lugar de índice (TB02).
///
/// Resuelve cada índice sobre la lista actual al recibir el evento y deduplica por `id`,
/// preservando el orden de llegada para que un segundo cierre o un duplicado no alcance
/// a la pestaña que ocupa la posición liberada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabCloseBatch<Id: Copy + PartialEq> {
    targets: Vec<Id>,
}

impl<Id: Copy + PartialEq> Default for TabCloseBatch<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id: Copy + PartialEq> TabCloseBatch<Id> {
    pub fn new() -> Self {
        Self {
            targets: Vec::new(),
        }
    }

    pub fn push_index(&mut self, open_ids: &[Id], idx: usize) -> bool {
        let Some(&id) = open_ids.get(idx) else {
            return false;
        };
        if self.targets.contains(&id) {
            return false;
        }
        self.targets.push(id);
        true
    }

    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    /// Aplica los cierres pendientes por identidad y actualiza `active_idx`.
    /// Devuelve los identificadores cerrados en el orden de llegada.
    pub fn apply(&mut self, open_ids: &mut Vec<Id>, active_idx: &mut usize) -> Vec<Id> {
        let mut closed = Vec::new();
        for target in self.targets.drain(..) {
            if let Some(pos) = open_ids.iter().position(|&id| id == target) {
                open_ids.remove(pos);
                closed.push(target);
                if open_ids.is_empty() {
                    *active_idx = 0;
                } else if pos < *active_idx {
                    *active_idx -= 1;
                } else {
                    *active_idx = (*active_idx).min(open_ids.len() - 1);
                }
            }
        }
        closed
    }
}

/// Valida que un rectángulo de contenido quede estrictamente debajo de la barra confiable
/// del host (`y >= chrome_h`) y dentro de los límites de la ventana sin desbordamientos.
pub fn validate_content_rect(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    rect: ViewportRect,
) -> Result<ViewportRect, DisplayError> {
    if win_w == 0 || win_h < 2 || chrome_h == 0 || chrome_h >= win_h {
        return Err(DisplayError::RenderFailed);
    }
    if rect.w == 0 || rect.h == 0 || rect.y < chrome_h {
        return Err(DisplayError::RenderFailed);
    }
    if rect.x.checked_add(rect.w).is_none_or(|r| r > win_w)
        || rect.y.checked_add(rect.h).is_none_or(|b| b > win_h)
    {
        return Err(DisplayError::RenderFailed);
    }
    Ok(rect)
}

/// Valida un rectángulo de recorte (scissor) relativo a la superficie de la app.
pub fn validate_content_scissor(
    content_w: u32,
    content_h: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<ViewportRect, DisplayError> {
    if content_w == 0 || content_h == 0 || width == 0 || height == 0 {
        return Err(DisplayError::RenderFailed);
    }
    if x.checked_add(width).is_none_or(|r| r > content_w)
        || y.checked_add(height).is_none_or(|b| b > content_h)
    {
        return Err(DisplayError::RenderFailed);
    }
    Ok(ViewportRect {
        x,
        y,
        w: width,
        h: height,
    })
}

/// Compone un frame completo en CPU (RGBA8) separando la superficie de la app (`dst.y >= chrome_h`)
/// de la barra y confirmaciones confiables del host (`0..chrome_h`), sin requerir Vulkan.
#[allow(clippy::too_many_arguments)]
pub fn compose_cpu_frame(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    chrome_rgba: &[u8],
    content_w: u32,
    content_h: u32,
    content_rgba: &[u8],
    dst: ViewportRect,
) -> Result<Vec<u8>, DisplayError> {
    validate_content_rect(win_w, win_h, chrome_h, dst)?;
    if content_w == 0 || content_h == 0 {
        return Err(DisplayError::RenderFailed);
    }
    let expected_chrome = (win_w as usize)
        .checked_mul(chrome_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(DisplayError::RenderFailed)?;
    let expected_content = (content_w as usize)
        .checked_mul(content_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(DisplayError::RenderFailed)?;
    let total_bytes = (win_w as usize)
        .checked_mul(win_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(DisplayError::RenderFailed)?;
    if chrome_rgba.len() != expected_chrome || content_rgba.len() != expected_content {
        return Err(DisplayError::RenderFailed);
    }

    let mut out = vec![0u8; total_bytes];
    for px in out.chunks_exact_mut(4) {
        px.copy_from_slice(&[18, 22, 28, 255]);
    }

    let win_stride = (win_w as usize) * 4;
    let src_stride = (content_w as usize) * 4;
    if dst.w == content_w && dst.h == content_h {
        for row in 0..dst.h as usize {
            let dst_off = (dst.y as usize + row) * win_stride + (dst.x as usize) * 4;
            let src_off = row * src_stride;
            out[dst_off..dst_off + src_stride]
                .copy_from_slice(&content_rgba[src_off..src_off + src_stride]);
        }
    } else {
        for dy in 0..dst.h as usize {
            let sy = (dy * content_h as usize) / dst.h as usize;
            let dst_row = (dst.y as usize + dy) * win_stride;
            let src_row = sy * src_stride;
            for dx in 0..dst.w as usize {
                let sx = (dx * content_w as usize) / dst.w as usize;
                let dst_off = dst_row + (dst.x as usize + dx) * 4;
                let src_off = src_row + sx * 4;
                out[dst_off..dst_off + 4].copy_from_slice(&content_rgba[src_off..src_off + 4]);
            }
        }
    }

    // La barra confiable y confirmaciones se escriben al final para garantizar propiedad exclusiva del host.
    out[..expected_chrome].copy_from_slice(chrome_rgba);
    Ok(out)
}
