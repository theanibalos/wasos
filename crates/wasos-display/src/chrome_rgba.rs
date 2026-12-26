use crate::layout::{
    CHROME_AIRGAP_WIDTH, CHROME_BG_PIN_WIDTH, CHROME_NEW_TAB_WIDTH, CHROME_TAB_CLOSE_MIN_TAB_WIDTH,
    CHROME_TAB_CLOSE_WIDTH, CHROME_TABS_START_X, airgap_button_x, bg_pin_button_x,
    chrome_tab_slot_width, format_address_with_cursor, new_tab_button_x,
};
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

struct Canvas<'a> {
    w: u32,
    h: u32,
    px: &'a mut [u8],
}

impl<'a> Canvas<'a> {
    fn fill_rect(&mut self, x: i32, y: i32, rw: i32, rh: i32, col: [u8; 4]) {
        let x0 = x.max(0).min(self.w as i32) as u32;
        let y0 = y.max(0).min(self.h as i32) as u32;
        let x1 = (x + rw).max(0).min(self.w as i32) as u32;
        let y1 = (y + rh).max(0).min(self.h as i32) as u32;
        for py in y0..y1 {
            let row = (py as usize) * (self.w as usize);
            for px in x0..x1 {
                let idx = (row + (px as usize)) * 4;
                self.px[idx..idx + 4].copy_from_slice(&col);
            }
        }
    }

    fn draw_text(&mut self, mut x: i32, y: i32, text: &str, col: [u8; 4]) {
        for ch in text.chars() {
            let glyph = glyph_8x8(ch);
            for (row_idx, bits) in glyph.iter().enumerate() {
                let py = y + row_idx as i32;
                if py < 0 || py >= self.h as i32 {
                    continue;
                }
                for col_idx in 0..8 {
                    if (bits & (0x80 >> col_idx)) != 0 {
                        let px = x + col_idx;
                        if px >= 0 && px < self.w as i32 {
                            let idx = ((py as usize) * (self.w as usize) + (px as usize)) * 4;
                            self.px[idx..idx + 4].copy_from_slice(&col);
                        }
                    }
                }
            }
            x += 8;
            if x >= self.w as i32 {
                break;
            }
        }
    }
}

/// Rasteriza la barra superior confiable del host a RGBA8 para composición GPU.
pub fn render_chrome_rgba(
    win_w: u32,
    chrome_h: u32,
    tabs: &[ChromeTabBarItem],
    bar: &ChromeBarState,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = chrome_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };

    c.fill_rect(0, 0, w as i32, h as i32, [24, 30, 40, 255]);

    for (x, label) in [(4, "<"), (32, ">"), (60, "R")] {
        c.fill_rect(x, 4, 24, 20, [44, 54, 68, 255]);
        c.draw_text(x + 8, 10, label, [225, 236, 248, 255]);
    }

    let slot_w = chrome_tab_slot_width(w, tabs.len()) as i32;
    for (idx, item) in tabs.iter().enumerate() {
        let tx = CHROME_TABS_START_X as i32 + (idx as i32) * slot_w;
        let tw = (slot_w - 4).max(8);
        let bg = if item.active {
            [54, 108, 168, 255]
        } else {
            [40, 48, 60, 255]
        };
        c.fill_rect(tx, 4, tw, 20, bg);
        let show_close = tw >= CHROME_TAB_CLOSE_MIN_TAB_WIDTH as i32;
        let label_avail = if show_close {
            (tw - CHROME_TAB_CLOSE_WIDTH as i32 - 8).max(0)
        } else {
            (tw - 8).max(0)
        };
        let max_chars = (label_avail / 8).max(0) as usize;
        if max_chars > 0 {
            let clipped: String = item.label.chars().take(max_chars).collect();
            c.draw_text(tx + 6, 10, &clipped, [238, 244, 250, 255]);
        }
        if show_close {
            let cx = tx + tw - CHROME_TAB_CLOSE_WIDTH as i32;
            let close_bg = if item.active {
                [76, 128, 186, 255]
            } else {
                [56, 66, 80, 255]
            };
            c.fill_rect(cx, 6, CHROME_TAB_CLOSE_WIDTH as i32 - 2, 16, close_bg);
            c.draw_text(cx + 4, 10, "x", [240, 246, 252, 255]);
        }
    }
    if let Some(plus_x) = new_tab_button_x(w, tabs.len()) {
        c.fill_rect(
            plus_x as i32,
            4,
            CHROME_NEW_TAB_WIDTH as i32,
            20,
            [44, 54, 68, 255],
        );
        c.draw_text(plus_x as i32 + 8, 10, "+", [225, 236, 248, 255]);
    }

    let addr_x = 4;
    let addr_y = 26;
    let airgap_x = airgap_button_x(w);
    let bg_pin_x = bg_pin_button_x(w);
    let addr_w = match bg_pin_x.or(airgap_x) {
        Some(bx) => (bx as i32 - 8).max(8),
        None => (w as i32 - 8).max(8),
    };
    let addr_h = (h as i32 - 30).max(18);
    let text_y = addr_y + ((addr_h - 8) / 2).max(2);

    if let Some(ax) = airgap_x {
        let (bg, fg, label) = match bar.egress_mode {
            EgressMode::Standard => ([44, 54, 68, 255], [185, 214, 240, 255], "RED OK"),
            EgressMode::LoopbackOnly => ([196, 132, 24, 255], [16, 18, 22, 255], "LOCAL"),
            EgressMode::Airgap => ([186, 56, 48, 255], [255, 255, 255, 255], "ESTANCO"),
        };
        c.fill_rect(ax as i32, addr_y, CHROME_AIRGAP_WIDTH as i32, addr_h, bg);
        let text_x = ax as i32 + ((CHROME_AIRGAP_WIDTH as i32 - label.len() as i32 * 8) / 2);
        c.draw_text(text_x, text_y, label, fg);
    }

    if let Some(bx) = bg_pin_x {
        let (bg, fg, label) = if bar.background_pinned {
            ([34, 134, 92, 255], [255, 255, 255, 255], "FONDO")
        } else {
            ([44, 54, 68, 255], [185, 214, 240, 255], "PAUSA")
        };
        c.fill_rect(bx as i32, addr_y, CHROME_BG_PIN_WIDTH as i32, addr_h, bg);
        let text_x = bx as i32 + ((CHROME_BG_PIN_WIDTH as i32 - label.len() as i32 * 8) / 2);
        c.draw_text(text_x, text_y, label, fg);
    }

    if let Some(prompt) = &bar.confirm_prompt {
        c.fill_rect(addr_x, addr_y, addr_w, addr_h, [214, 152, 24, 255]);
        c.draw_text(10, text_y, prompt, [16, 18, 22, 255]);
    } else if bar.address_editing {
        c.fill_rect(addr_x, addr_y, addr_w, addr_h, [30, 74, 128, 255]);
        let with_cursor = format_address_with_cursor(&bar.address_text, bar.address_cursor);
        let line = format!("URL> {with_cursor}");
        c.draw_text(10, text_y, &line, [255, 255, 255, 255]);
    } else if let Some(alert) = &bar.alert {
        c.fill_rect(addr_x, addr_y, addr_w, addr_h, [196, 118, 24, 255]);
        c.draw_text(10, text_y, alert, [16, 18, 22, 255]);
    } else if bar.host_dialog {
        c.fill_rect(addr_x, addr_y, addr_w, addr_h, [196, 132, 24, 255]);
        c.draw_text(
            10,
            text_y,
            "HOST DIALOG ACTIVO (teclado bloqueado para app) [H] cerrar",
            [16, 18, 22, 255],
        );
    } else {
        c.fill_rect(addr_x, addr_y, addr_w, addr_h, [14, 18, 26, 255]);
        let status = format!("{}  [L] URL [H] host", bar.address_text);
        c.draw_text(10, text_y, &status, [185, 214, 240, 255]);

        if !bar.badge.is_empty() {
            let badge_w = (bar.badge.len() as i32) * 8 + 12;
            let addr_right = addr_x + addr_w;
            if addr_right > badge_w + 16 {
                let bx = addr_right - badge_w - 2;
                let by = addr_y + 2;
                let bh = (addr_h - 4).max(12);
                let bg = if bar.badge.contains("HIT") {
                    [34, 118, 72, 255]
                } else if bar.badge.contains("3D") || bar.badge.contains("GPU") {
                    [88, 64, 152, 255]
                } else {
                    [46, 90, 140, 255]
                };
                c.fill_rect(bx, by, badge_w, bh, bg);
                c.draw_text(bx + 6, text_y, &bar.badge, [240, 248, 255, 255]);
            }
        }
    }

    buf
}

/// Rasteriza la tarjeta informativa de pestaña vacía en RGBA8 para composición GPU.
pub fn render_empty_content_rgba(w: u32, h: u32, title: &str, lines: &[&str]) -> Vec<u8> {
    let cw = w.max(1);
    let ch = h.max(1);
    let mut buf = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let mut c = Canvas {
        w: cw,
        h: ch,
        px: &mut buf,
    };

    c.fill_rect(0, 0, cw as i32, ch as i32, [18, 22, 28, 255]);
    let box_w = (cw as i32 - 64).clamp(240.min(cw as i32), 620);
    let box_h = (ch as i32 - 48).clamp(140.min(ch as i32), 260);
    let box_x = ((cw as i32 - box_w) / 2).max(4);
    let box_y = ((ch as i32 - box_h) / 2).max(4);

    c.fill_rect(box_x, box_y, box_w, box_h, [58, 74, 102, 255]);
    c.fill_rect(
        box_x + 2,
        box_y + 2,
        (box_w - 4).max(4),
        (box_h - 4).max(4),
        [26, 33, 46, 255],
    );
    c.draw_text(box_x + 22, box_y + 24, title, [240, 246, 255, 255]);
    c.fill_rect(
        box_x + 22,
        box_y + 42,
        (box_w - 44).max(8),
        1,
        [58, 74, 102, 255],
    );
    for (idx, line) in lines.iter().enumerate() {
        let y = box_y + 58 + (idx as i32) * 20;
        if y + 12 >= box_y + box_h {
            break;
        }
        c.draw_text(box_x + 22, y, line, [178, 202, 228, 255]);
    }

    buf
}

fn glyph_8x8(ch: char) -> [u8; 8] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        '"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x24, 0x7E, 0x24, 0x24, 0x7E, 0x24, 0x00, 0x00],
        '%' => [0x62, 0x64, 0x08, 0x10, 0x26, 0x46, 0x00, 0x00],
        '&' => [0x38, 0x44, 0x38, 0x4A, 0x44, 0x3A, 0x00, 0x00],
        '\'' => [0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '.' | '·' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        '/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        ';' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x30, 0x00],
        '<' => [0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x7E, 0x00, 0x7E, 0x00, 0x00, 0x00],
        '>' => [0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x00],
        '?' => [0x3C, 0x66, 0x06, 0x1C, 0x18, 0x00, 0x18, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        ']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '|' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        '0' => [0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C, 0x00],
        '1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        '2' => [0x3C, 0x66, 0x06, 0x1C, 0x30, 0x60, 0x7E, 0x00],
        '3' => [0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C, 0x00],
        '4' => [0x0C, 0x1C, 0x3C, 0x6C, 0x7E, 0x0C, 0x0C, 0x00],
        '5' => [0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C, 0x00],
        '6' => [0x3C, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x3C, 0x00],
        '7' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x00],
        '8' => [0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C, 0x00],
        '9' => [0x3C, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x3C, 0x00],
        'A' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        'E' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
        'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00],
        'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        'N' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00],
        'R' => [0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x00],
        'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x00],
        'Z' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00],
        'a' => [0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x3E, 0x00],
        'b' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x00],
        'c' => [0x00, 0x00, 0x3C, 0x66, 0x60, 0x66, 0x3C, 0x00],
        'd' => [0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'e' => [0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x3C, 0x00],
        'f' => [0x1C, 0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x00],
        'g' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'h' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'i' => [0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'j' => [0x0C, 0x00, 0x1C, 0x0C, 0x0C, 0x6C, 0x38, 0x00],
        'k' => [0x60, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0x00],
        'l' => [0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'm' => [0x00, 0x00, 0x66, 0x7F, 0x6B, 0x63, 0x63, 0x00],
        'n' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'o' => [0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'p' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60],
        'q' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x06],
        'r' => [0x00, 0x00, 0x7C, 0x66, 0x60, 0x60, 0x60, 0x00],
        's' => [0x00, 0x00, 0x3E, 0x60, 0x3C, 0x06, 0x7C, 0x00],
        't' => [0x30, 0x30, 0x7C, 0x30, 0x30, 0x34, 0x18, 0x00],
        'u' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'v' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'w' => [0x00, 0x00, 0x63, 0x63, 0x6B, 0x7F, 0x36, 0x00],
        'x' => [0x00, 0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x00],
        'y' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'z' => [0x00, 0x00, 0x7E, 0x0C, 0x18, 0x30, 0x7E, 0x00],
        _ => [0x00, 0x3C, 0x42, 0x42, 0x42, 0x3C, 0x00, 0x00],
    }
}
