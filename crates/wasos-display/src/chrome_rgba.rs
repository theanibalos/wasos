use crate::font::{draw_text_aa, measure_text};
use crate::layout::{
    CHROME_AIRGAP_WIDTH, CHROME_BG_PIN_WIDTH, CHROME_DISMISS_ALERT_WIDTH, CHROME_NEW_TAB_WIDTH,
    CHROME_TAB_CLOSE_MIN_TAB_WIDTH, CHROME_TAB_CLOSE_WIDTH, CHROME_TABS_START_X, ChromeHit,
    address_text_origin_x, airgap_button_x, bg_pin_button_x, chrome_addr_rect,
    chrome_tab_slot_width, chrome_top_row_height, dismiss_alert_button_x, new_tab_button_x,
};
use std::f32::consts::PI;
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, EgressMode};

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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalAccent {
    Amber,
    Blue,
    Red,
}

/// Especificación estructurada del popup modal confiable del host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmModalSpec {
    pub badge: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub accept_label: String,
    pub deny_label: String,
    pub accent: ModalAccent,
}

/// Especificación del overlay de carga con barra de progreso animada y botón Cancelar.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadingModalSpec {
    pub badge: String,
    pub title: String,
    pub subtitle: String,
    pub status: String,
    pub elapsed_ms: u64,
    pub progress: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalHit {
    Accept,
    Deny,
    Card,
    Backdrop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalUiState {
    pub hover: Option<ModalHit>,
    pub pressed: Option<ModalHit>,
    pub enter_t: f32,
    pub nudge_t: f32,
}

impl Default for ModalUiState {
    fn default() -> Self {
        Self {
            hover: None,
            pressed: None,
            enter_t: 1.0,
            nudge_t: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCardHit {
    Retry,
    AllowNetwork,
}

#[derive(Clone, Copy, Debug)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ConfirmModalLayout {
    pub card: RectF,
    pub accept_btn: RectF,
    pub deny_btn: RectF,
}

#[derive(Clone, Copy, Debug)]
pub struct ErrorCardLayout {
    pub card: RectF,
    pub retry_btn: Option<RectF>,
    pub allow_net_btn: Option<RectF>,
}

fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

fn blend_color(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let u = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * u).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * u).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * u).round() as u8,
        (a[3] as f32 + (b[3] as f32 - a[3] as f32) * u).round() as u8,
    ]
}

fn brighten(col: [u8; 4], delta: i16) -> [u8; 4] {
    [
        (col[0] as i16 + delta).clamp(0, 255) as u8,
        (col[1] as i16 + delta).clamp(0, 255) as u8,
        (col[2] as i16 + delta).clamp(0, 255) as u8,
        col[3],
    ]
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(idx, _)| idx)
}

fn clip_text_with_ellipsis(text: &str, size_px: f32, max_w: f32) -> String {
    if max_w <= 6.0 || text.is_empty() {
        return String::new();
    }
    if measure_text(text, size_px) <= max_w {
        return text.to_owned();
    }
    let ell = "…";
    let ell_w = measure_text(ell, size_px);
    if ell_w >= max_w {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0.0_f32;
    for ch in text.chars() {
        let cw = crate::font::char_advance(ch, size_px);
        if used + cw + ell_w > max_w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push_str(ell);
    out
}

fn wrap_text(text: &str, size_px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    if max_lines == 0 || max_w <= 12.0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut current = String::new();
        for word in para.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if measure_text(&candidate, size_px) <= max_w {
                current = candidate;
            } else {
                if !current.is_empty() {
                    lines.push(current);
                    if lines.len() >= max_lines {
                        return lines;
                    }
                }
                if measure_text(word, size_px) <= max_w {
                    current = word.to_owned();
                } else {
                    current = clip_text_with_ellipsis(word, size_px, max_w);
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
            if lines.len() >= max_lines {
                return lines;
            }
        }
    }
    lines
}

fn rounded_rect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let rad = r.max(0.0).min(hw.min(hh));
    let dx = (px - (x + hw)).abs() - (hw - rad);
    let dy = (py - (y + hh)).abs() - (hh - rad);
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - rad
}

fn dist_to_seg(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        return ((px - x0).powi(2) + (py - y0).powi(2)).sqrt();
    }
    let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
    ((px - (x0 + t * vx)).powi(2) + (py - (y0 + t * vy)).powi(2)).sqrt()
}

struct Canvas<'a> {
    w: u32,
    h: u32,
    px: &'a mut [u8],
}

impl<'a> Canvas<'a> {
    fn blend_pixel(&mut self, x: i32, y: i32, col: [u8; 4], cov: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let sa = (col[3] as f32 / 255.0) * cov.clamp(0.0, 1.0);
        if sa <= 0.001 {
            return;
        }
        let idx = ((y as usize) * (self.w as usize) + (x as usize)) * 4;
        if sa >= 0.999 {
            self.px[idx] = col[0];
            self.px[idx + 1] = col[1];
            self.px[idx + 2] = col[2];
            self.px[idx + 3] = 255;
            return;
        }
        let dr = self.px[idx] as f32;
        let dg = self.px[idx + 1] as f32;
        let db = self.px[idx + 2] as f32;
        let da = self.px[idx + 3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a > 0.0001 {
            self.px[idx] = ((col[0] as f32 * sa + dr * da * (1.0 - sa)) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            self.px[idx + 1] = ((col[1] as f32 * sa + dg * da * (1.0 - sa)) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            self.px[idx + 2] = ((col[2] as f32 * sa + db * da * (1.0 - sa)) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            self.px[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    fn fill_rect(&mut self, x: i32, y: i32, rw: i32, rh: i32, col: [u8; 4]) {
        let x0 = x.max(0).min(self.w as i32) as u32;
        let y0 = y.max(0).min(self.h as i32) as u32;
        let x1 = (x + rw).max(0).min(self.w as i32) as u32;
        let y1 = (y + rh).max(0).min(self.h as i32) as u32;
        if col[3] == 255 {
            for py in y0..y1 {
                let row = (py as usize) * (self.w as usize);
                for px in x0..x1 {
                    let idx = (row + (px as usize)) * 4;
                    self.px[idx..idx + 4].copy_from_slice(&col);
                }
            }
        } else {
            for py in y0..y1 {
                for px in x0..x1 {
                    self.blend_pixel(px as i32, py as i32, col, 1.0);
                }
            }
        }
    }

    fn fill_rounded_rect(&mut self, x: f32, y: f32, rw: f32, rh: f32, r: f32, col: [u8; 4]) {
        if rw <= 0.0 || rh <= 0.0 || col[3] == 0 {
            return;
        }
        let x0 = (x.floor() as i32 - 1).max(0);
        let y0 = (y.floor() as i32 - 1).max(0);
        let x1 = ((x + rw).ceil() as i32 + 1).min(self.w as i32);
        let y1 = ((y + rh).ceil() as i32 + 1).min(self.h as i32);
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let d = rounded_rect_sdf(fx, fy, x, y, rw, rh, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, col, cov);
                }
            }
        }
    }

    fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        rw: f32,
        rh: f32,
        r: f32,
        thickness: f32,
        col: [u8; 4],
    ) {
        if rw <= 0.0 || rh <= 0.0 || thickness <= 0.0 || col[3] == 0 {
            return;
        }
        let half = thickness * 0.5;
        let x0 = (x.floor() as i32 - 2).max(0);
        let y0 = (y.floor() as i32 - 2).max(0);
        let x1 = ((x + rw).ceil() as i32 + 2).min(self.w as i32);
        let y1 = ((y + rh).ceil() as i32 + 2).min(self.h as i32);
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let d = rounded_rect_sdf(fx, fy, x, y, rw, rh, r).abs() - half;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, col, cov);
                }
            }
        }
    }

    fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, col: [u8; 4]) {
        let half = thickness * 0.5;
        let pad = half + 1.5;
        let min_x = (x0.min(x1) - pad).floor() as i32;
        let max_x = (x0.max(x1) + pad).ceil() as i32;
        let min_y = (y0.min(y1) - pad).floor() as i32;
        let max_y = (y0.max(y1) + pad).ceil() as i32;
        for py in min_y.max(0)..max_y.min(self.h as i32) {
            let fy = py as f32 + 0.5;
            for px in min_x.max(0)..max_x.min(self.w as i32) {
                let fx = px as f32 + 0.5;
                let d = dist_to_seg(fx, fy, x0, y0, x1, y1) - half;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, col, cov);
                }
            }
        }
    }

    fn draw_icon_arrow_left(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx + r * 0.45, cy - r, cx - r * 0.45, cy, 1.6, col);
        self.draw_line_aa(cx - r * 0.45, cy, cx + r * 0.45, cy + r, 1.6, col);
    }

    fn draw_icon_arrow_right(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r * 0.45, cy - r, cx + r * 0.45, cy, 1.6, col);
        self.draw_line_aa(cx + r * 0.45, cy, cx - r * 0.45, cy + r, 1.6, col);
    }

    fn draw_icon_reload(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        let steps = 12usize;
        let a0 = -40.0_f32;
        let a1 = 275.0_f32;
        let mut px = cx + r * (a0 * PI / 180.0).cos();
        let mut py = cy + r * (a0 * PI / 180.0).sin();
        for i in 1..=steps {
            let ang = (a0 + (a1 - a0) * (i as f32 / steps as f32)) * PI / 180.0;
            let nx = cx + r * ang.cos();
            let ny = cy + r * ang.sin();
            self.draw_line_aa(px, py, nx, ny, 1.5, col);
            px = nx;
            py = ny;
        }
        // Punta de flecha.
        self.draw_line_aa(px, py, px - 3.2, py - 0.8, 1.5, col);
        self.draw_line_aa(px, py, px + 0.6, py + 3.2, 1.5, col);
    }

    fn draw_icon_plus(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r, cy, cx + r, cy, 1.6, col);
        self.draw_line_aa(cx, cy - r, cx, cy + r, 1.6, col);
    }

    fn draw_icon_close(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r, cy - r, cx + r, cy + r, 1.5, col);
        self.draw_line_aa(cx + r, cy - r, cx - r, cy + r, 1.5, col);
    }

    fn draw_icon_shield(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        let top = cy - r;
        let bot = cy + r;
        let mid = cy + r * 0.1;
        let lw = r * 0.78;
        self.draw_line_aa(cx, top, cx + lw, top + r * 0.32, 1.35, col);
        self.draw_line_aa(cx + lw, top + r * 0.32, cx + lw * 0.85, mid, 1.35, col);
        self.draw_line_aa(cx + lw * 0.85, mid, cx, bot, 1.35, col);
        self.draw_line_aa(cx, bot, cx - lw * 0.85, mid, 1.35, col);
        self.draw_line_aa(cx - lw * 0.85, mid, cx - lw, top + r * 0.32, 1.35, col);
        self.draw_line_aa(cx - lw, top + r * 0.32, cx, top, 1.35, col);
    }

    fn draw_icon_pin_dot(&mut self, cx: f32, cy: f32, active: bool, col: [u8; 4]) {
        if active {
            self.fill_rounded_rect(cx - 3.2, cy - 3.2, 6.4, 6.4, 3.2, col);
        } else {
            self.fill_rounded_rect(cx - 2.6, cy - 3.2, 1.8, 6.4, 0.7, col);
            self.fill_rounded_rect(cx + 0.8, cy - 3.2, 1.8, 6.4, 0.7, col);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size_px: f32,
        col: [u8; 4],
        clip_min: f32,
        clip_max: f32,
    ) {
        draw_text_aa(
            self.px, self.w, self.h, x, y, text, size_px, col, clip_min, clip_max,
        );
    }
}

/// Compone `src` (RGBA8 con alfa recto) sobre `dst` (RGBA8) del mismo tamaño.
pub fn compose_rgba_over(dst: &mut [u8], src: &[u8]) {
    let n = dst.len().min(src.len()) / 4;
    for i in 0..n {
        let idx = i * 4;
        let sa = src[idx + 3] as u32;
        if sa == 0 {
            continue;
        }
        if sa == 255 {
            dst[idx..idx + 4].copy_from_slice(&src[idx..idx + 4]);
            continue;
        }
        let inv = 255 - sa;
        dst[idx] = ((src[idx] as u32 * sa + dst[idx] as u32 * inv + 127) / 255) as u8;
        dst[idx + 1] = ((src[idx + 1] as u32 * sa + dst[idx + 1] as u32 * inv + 127) / 255) as u8;
        dst[idx + 2] = ((src[idx + 2] as u32 * sa + dst[idx + 2] as u32 * inv + 127) / 255) as u8;
        dst[idx + 3] = (sa + (dst[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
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

/// Rasteriza la barra superior confiable con tipografía antialiaseada, iconos, selección y gamefeel.
pub fn render_chrome_rgba_with_ui(
    win_w: u32,
    chrome_h: u32,
    tabs: &[ChromeTabBarItem],
    bar: &ChromeBarState,
    ui: &ChromeUiState,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = chrome_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };

    let top_h = chrome_top_row_height(h) as f32;
    let btn_y = 4.0_f32;
    let btn_h = (top_h - 6.0).clamp(18.0, 26.0);
    let scale = ui.ui_scale.clamp(0.85, 2.0);
    let tab_font = (if h >= 64 { 12.8 } else { 11.5 } * scale).clamp(10.0, 22.0);
    let url_font = (if h >= 64 { 13.5 } else { 12.0 } * scale).clamp(10.0, 24.0);
    let pill_font = (if h >= 64 { 11.0 } else { 10.2 } * scale).clamp(9.0, 18.0);

    // Fondo pizarra profundo con línea divisoria sutil.
    c.fill_rect(0, 0, w as i32, h as i32, [17, 22, 31, 255]);
    c.fill_rect(0, (h as i32) - 1, w as i32, 1, [34, 45, 63, 255]);

    // Botones de navegación <, >, R con hover / pressed / disabled.
    for (x, hit, enabled) in [
        (4.0_f32, ChromeHit::Back, ui.can_go_back),
        (32.0_f32, ChromeHit::Forward, ui.can_go_forward),
        (60.0_f32, ChromeHit::Reload, true),
    ] {
        let is_hover = enabled && ui.hover == Some(hit);
        let is_pressed = enabled && ui.pressed == Some(hit);
        let bg = if is_pressed {
            [49, 64, 86, 255]
        } else if is_hover {
            [39, 51, 69, 255]
        } else {
            [27, 35, 48, 255]
        };
        let fg = if !enabled {
            [92, 106, 128, 255]
        } else if is_hover || is_pressed {
            [244, 248, 255, 255]
        } else {
            [205, 219, 236, 255]
        };
        let dy = if is_pressed { 1.0 } else { 0.0 };
        c.fill_rounded_rect(x, btn_y + dy, 24.0, btn_h, 5.0, bg);
        let cx = x + 12.0;
        let cy = btn_y + dy + btn_h * 0.5;
        match hit {
            ChromeHit::Back => c.draw_icon_arrow_left(cx, cy, 4.4, fg),
            ChromeHit::Forward => c.draw_icon_arrow_right(cx, cy, 4.4, fg),
            ChromeHit::Reload => c.draw_icon_reload(cx, cy, 4.6, fg),
            _ => {}
        }
    }

    // Pestañas con línea superior de acento en la pestaña activa y botón × suave.
    let slot_w = chrome_tab_slot_width(w, tabs.len()) as f32;
    for (idx, item) in tabs.iter().enumerate() {
        let tx = CHROME_TABS_START_X as f32 + (idx as f32) * slot_w;
        let tw = (slot_w - 4.0).max(8.0);
        let tab_hover = ui.hover == Some(ChromeHit::Tab(idx));
        let close_hover = ui.hover == Some(ChromeHit::CloseTab(idx));
        let tab_pressed = ui.pressed == Some(ChromeHit::Tab(idx));
        let dy = if tab_pressed { 1.0 } else { 0.0 };

        let bg = if item.active {
            [33, 44, 62, 255]
        } else if tab_hover || close_hover {
            [26, 35, 49, 255]
        } else {
            [21, 28, 40, 255]
        };
        c.fill_rounded_rect(tx, btn_y + dy, tw, btn_h, 5.5, bg);
        if item.active {
            c.stroke_rounded_rect(tx, btn_y + dy, tw, btn_h, 5.5, 1.0, [58, 80, 112, 255]);
            c.fill_rounded_rect(
                tx + 8.0,
                btn_y + dy + 0.5,
                (tw - 16.0).max(4.0),
                2.0,
                1.0,
                [59, 130, 246, 255],
            );
        }

        let show_close = tw >= CHROME_TAB_CLOSE_MIN_TAB_WIDTH as f32;
        let label_avail = if show_close {
            (tw - CHROME_TAB_CLOSE_WIDTH as f32 - 12.0).max(0.0)
        } else {
            (tw - 12.0).max(0.0)
        };
        if label_avail > 8.0 {
            let clipped = clip_text_with_ellipsis(&item.label, tab_font, label_avail);
            let ty = btn_y + dy + (btn_h - tab_font) * 0.5;
            let fg = if item.active {
                [242, 247, 255, 255]
            } else {
                [172, 187, 209, 255]
            };
            c.draw_text(
                tx + 8.0,
                ty,
                &clipped,
                tab_font,
                fg,
                tx + 4.0,
                tx + 8.0 + label_avail,
            );
        }
        if show_close {
            let close_x = tx + tw - CHROME_TAB_CLOSE_WIDTH as f32 - 1.0;
            let close_y = btn_y + dy + (btn_h - 15.0) * 0.5;
            if close_hover || ui.pressed == Some(ChromeHit::CloseTab(idx)) {
                c.fill_rounded_rect(close_x, close_y, 15.0, 15.0, 4.0, [196, 62, 62, 230]);
            } else if item.active || tab_hover {
                c.fill_rounded_rect(close_x, close_y, 15.0, 15.0, 4.0, [48, 61, 82, 180]);
            }
            let x_col = if close_hover {
                [255, 255, 255, 255]
            } else if item.active {
                [210, 222, 238, 255]
            } else {
                [140, 156, 178, 255]
            };
            c.draw_icon_close(close_x + 7.5, close_y + 7.5, 3.1, x_col);
        }
    }

    if let Some(plus_x) = new_tab_button_x(w, tabs.len()) {
        let is_hover = ui.hover == Some(ChromeHit::NewTab);
        let is_pressed = ui.pressed == Some(ChromeHit::NewTab);
        let dy = if is_pressed { 1.0 } else { 0.0 };
        let bg = if is_pressed {
            [49, 64, 86, 255]
        } else if is_hover {
            [39, 51, 69, 255]
        } else {
            [27, 35, 48, 255]
        };
        c.fill_rounded_rect(
            plus_x as f32,
            btn_y + dy,
            CHROME_NEW_TAB_WIDTH as f32,
            btn_h,
            5.0,
            bg,
        );
        c.draw_icon_plus(
            plus_x as f32 + CHROME_NEW_TAB_WIDTH as f32 * 0.5,
            btn_y + dy + btn_h * 0.5,
            4.6,
            if is_hover {
                [245, 250, 255, 255]
            } else {
                [202, 217, 236, 255]
            },
        );
    }

    // Fila inferior: barra de direcciones y píldoras de seguridad / segundo plano.
    let (addr_x, addr_y, addr_w, addr_h) = chrome_addr_rect(w, h);
    let addr_xf = addr_x as f32;
    let addr_yf = addr_y as f32;
    let addr_wf = addr_w as f32;
    let addr_hf = addr_h as f32;
    let airgap_x = airgap_button_x(w);
    let bg_pin_x = bg_pin_button_x(w);

    if let Some(ax) = airgap_x {
        let (base_bg, fg, label) = match bar.egress_mode {
            EgressMode::Standard => ([28, 38, 52, 255], [186, 214, 244, 255], "RED OK"),
            EgressMode::LoopbackOnly => ([196, 132, 24, 255], [18, 18, 20, 255], "LOCAL"),
            EgressMode::Airgap => ([186, 56, 48, 255], [255, 255, 255, 255], "ESTANCO"),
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
            4.0,
            bg,
        );
        c.draw_icon_shield(ax as f32 + 12.0, addr_yf + dy + addr_hf * 0.5, 4.6, fg);
        let ty = addr_yf + dy + (addr_hf - pill_font) * 0.5;
        c.draw_text(
            ax as f32 + 21.0,
            ty,
            label,
            pill_font,
            fg,
            ax as f32 + 2.0,
            (ax + CHROME_AIRGAP_WIDTH) as f32 - 2.0,
        );
    }

    if let Some(bx) = bg_pin_x {
        let (base_bg, fg, label) = if bar.background_pinned {
            ([30, 132, 90, 255], [255, 255, 255, 255], "FONDO")
        } else {
            ([28, 38, 52, 255], [186, 214, 244, 255], "PAUSA")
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
            4.0,
            bg,
        );
        c.draw_icon_pin_dot(
            bx as f32 + 11.0,
            addr_yf + dy + addr_hf * 0.5,
            bar.background_pinned,
            fg,
        );
        let ty = addr_yf + dy + (addr_hf - pill_font) * 0.5;
        c.draw_text(
            bx as f32 + 19.0,
            ty,
            label,
            pill_font,
            fg,
            bx as f32 + 2.0,
            (bx + CHROME_BG_PIN_WIDTH) as f32 - 2.0,
        );
    }

    // Fondo y borde de la barra de direcciones.
    let addr_hover = ui.hover == Some(ChromeHit::AddressBar);
    let addr_bg = if bar.address_editing {
        [10, 15, 24, 255]
    } else if addr_hover {
        [14, 20, 30, 255]
    } else {
        [11, 15, 23, 255]
    };
    let addr_border = if bar.address_editing {
        [59, 130, 246, 255]
    } else if bar.confirm_prompt.is_some() {
        [214, 152, 24, 220]
    } else if bar.alert.is_some() {
        [196, 126, 40, 200]
    } else if addr_hover {
        [52, 68, 94, 255]
    } else {
        [34, 45, 64, 255]
    };
    c.fill_rounded_rect(addr_xf, addr_yf, addr_wf, addr_hf, 6.0, addr_bg);
    c.stroke_rounded_rect(
        addr_xf,
        addr_yf,
        addr_wf,
        addr_hf,
        6.0,
        if bar.address_editing { 1.5 } else { 1.0 },
        addr_border,
    );

    let text_origin_x = address_text_origin_x(w, h);
    let url_ty = addr_yf + (addr_hf - url_font) * 0.5;

    if bar.address_editing {
        let clip_max = (addr_xf + addr_wf - 10.0).max(text_origin_x + 4.0);
        let draw_x = text_origin_x - ui.address_scroll_x.max(0.0);

        // Resaltado de selección.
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
                        [59, 130, 246, 128],
                    );
                }
            }
        }

        c.draw_text(
            draw_x,
            url_ty,
            &bar.address_text,
            url_font,
            [244, 248, 255, 255],
            text_origin_x,
            clip_max,
        );

        // Caret vertical fino con pulso suave.
        let cursor_b = char_to_byte(&bar.address_text, bar.address_cursor);
        let caret_x = draw_x + measure_text(&bar.address_text[..cursor_b], url_font);
        if caret_x >= text_origin_x - 1.0 && caret_x <= clip_max + 1.0 {
            let ca = (ui.caret_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            c.fill_rounded_rect(
                caret_x,
                addr_yf + 5.0,
                1.8,
                (addr_hf - 10.0).max(10.0),
                0.9,
                [147, 197, 253, ca],
            );
        }
    } else if bar.confirm_prompt.is_some() {
        let pill_w = 188.0_f32.min((addr_wf - 18.0).max(60.0));
        c.fill_rounded_rect(
            addr_xf + 6.0,
            addr_yf + 4.0,
            pill_w,
            (addr_hf - 8.0).max(12.0),
            4.0,
            [214, 152, 24, 52],
        );
        c.draw_text(
            text_origin_x,
            url_ty,
            "Esperando confirmación...",
            pill_font + 0.8,
            [251, 191, 36, 255],
            addr_xf + 8.0,
            addr_xf + addr_wf - 8.0,
        );
    } else {
        let mut right_edge = addr_xf + addr_wf - 6.0;

        // Botón × para descartar alerta si hay aviso activo.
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
                4.0,
                if hover_x {
                    [196, 62, 62, 230]
                } else {
                    [72, 52, 28, 220]
                },
            );
            c.draw_icon_close(
                bx + (CHROME_DISMISS_ALERT_WIDTH as f32 - 4.0) * 0.5,
                by + 9.0,
                3.2,
                [255, 244, 228, 255],
            );
            right_edge = bx - 6.0;
        }

        // Badge redondeado a la derecha (AOT HIT, 3D, INICIO, etc.).
        if !bar.badge.is_empty() && right_edge > text_origin_x + 80.0 {
            let bw =
                (measure_text(&bar.badge, pill_font) + 14.0).min(right_edge - text_origin_x - 36.0);
            if bw > 24.0 {
                let bx = right_edge - bw;
                let bh = (addr_hf - 8.0).max(14.0);
                let by = addr_yf + (addr_hf - bh) * 0.5;
                let bg = if bar.badge.contains("HIT") {
                    [22, 101, 52, 255]
                } else if bar.badge.contains("ERROR") {
                    [153, 27, 27, 255]
                } else if bar.badge.contains("3D") || bar.badge.contains("GPU") {
                    [76, 48, 138, 255]
                } else {
                    [30, 58, 96, 255]
                };
                c.fill_rounded_rect(bx, by, bw, bh, 4.0, bg);
                let bty = by + (bh - pill_font) * 0.5;
                c.draw_text(
                    bx + 7.0,
                    bty,
                    &bar.badge,
                    pill_font,
                    [238, 246, 255, 255],
                    bx + 2.0,
                    bx + bw - 2.0,
                );
                right_edge = bx - 8.0;
            }
        }

        if let Some(alert) = &bar.alert {
            let max_w = (right_edge - text_origin_x).max(0.0);
            let clipped = clip_text_with_ellipsis(alert, url_font - 0.5, max_w);
            c.draw_text(
                text_origin_x,
                url_ty,
                &clipped,
                url_font - 0.5,
                [253, 186, 116, 255],
                text_origin_x,
                right_edge,
            );
        } else if bar.host_dialog {
            let msg = "Host dialog activo (teclado bloqueado para app) · [H] cerrar";
            let max_w = (right_edge - text_origin_x).max(0.0);
            let clipped = clip_text_with_ellipsis(msg, url_font - 0.5, max_w);
            c.draw_text(
                text_origin_x,
                url_ty,
                &clipped,
                url_font - 0.5,
                [251, 191, 36, 255],
                text_origin_x,
                right_edge,
            );
        } else {
            let max_w = (right_edge - text_origin_x).max(0.0);
            let clipped = clip_text_with_ellipsis(&bar.address_text, url_font, max_w);
            c.draw_text(
                text_origin_x,
                url_ty,
                &clipped,
                url_font,
                [206, 222, 244, 255],
                text_origin_x,
                right_edge,
            );
        }
    }

    // Barra de progreso / destello AOT HIT de 2 px en el borde inferior del cromo.
    if ui.aot_flash > 0.01 {
        let a = (ui.aot_flash.clamp(0.0, 1.0) * 230.0).round() as u8;
        c.fill_rect(0, (h as i32) - 2, w as i32, 2, [52, 211, 153, a]);
    } else if let Some(p) = ui.loading_progress {
        let clamped = p.clamp(0.05, 1.0);
        let pw = (w as f32 * clamped).round().max(16.0) as i32;
        c.fill_rect(0, (h as i32) - 2, pw, 2, [59, 130, 246, 255]);
    }

    buf
}

/// Calcula la geometría exacta del popup modal dentro del área de contenido `(win_w, content_h)`.
pub fn confirm_modal_layout(win_w: u32, content_h: u32) -> ConfirmModalLayout {
    let cw = win_w.max(1) as f32;
    let ch = content_h.max(1) as f32;
    let card_w = (cw - 48.0).clamp(280.0_f32.min(cw - 8.0), 480.0);
    let card_h = (ch - 48.0).clamp(180.0_f32.min(ch - 8.0), 252.0);
    let x = ((cw - card_w) * 0.5).max(4.0);
    let y = ((ch - card_h) * 0.5).max(4.0);
    let btn_h = 34.0_f32;
    let btn_w = 112.0_f32.min((card_w - 56.0) * 0.5);
    let btn_y = y + card_h - btn_h - 18.0;
    let accept_btn = RectF {
        x: x + card_w - 22.0 - btn_w,
        y: btn_y,
        w: btn_w,
        h: btn_h,
    };
    let deny_btn = RectF {
        x: accept_btn.x - 10.0 - btn_w,
        y: btn_y,
        w: btn_w,
        h: btn_h,
    };
    ConfirmModalLayout {
        card: RectF {
            x,
            y,
            w: card_w,
            h: card_h,
        },
        accept_btn,
        deny_btn,
    }
}

/// Determina qué parte del modal confiable recibió un clic en coordenadas de ventana `(win_x, win_y)`.
/// Devuelve `None` si el punto cae en la barra superior (`win_y < chrome_h`).
pub fn hit_test_confirm_modal(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    win_x: f32,
    win_y: f32,
) -> Option<ModalHit> {
    if !win_x.is_finite() || !win_y.is_finite() || win_x < 0.0 || win_y < chrome_h as f32 {
        return None;
    }
    if win_x >= win_w as f32 || win_y >= win_h as f32 {
        return None;
    }
    let content_h = win_h.saturating_sub(chrome_h);
    let ly = win_y - chrome_h as f32;
    let layout = confirm_modal_layout(win_w, content_h);
    if layout.accept_btn.contains(win_x, ly) {
        Some(ModalHit::Accept)
    } else if layout.deny_btn.contains(win_x, ly) {
        Some(ModalHit::Deny)
    } else if layout.card.contains(win_x, ly) {
        Some(ModalHit::Card)
    } else {
        Some(ModalHit::Backdrop)
    }
}

/// Hit-test del overlay de carga (solo expone el botón Cancelar en la posición de acción principal).
pub fn hit_test_loading_modal(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    win_x: f32,
    win_y: f32,
) -> Option<ModalHit> {
    if !win_x.is_finite() || !win_y.is_finite() || win_x < 0.0 || win_y < chrome_h as f32 {
        return None;
    }
    if win_x >= win_w as f32 || win_y >= win_h as f32 {
        return None;
    }
    let content_h = win_h.saturating_sub(chrome_h);
    let ly = win_y - chrome_h as f32;
    let layout = confirm_modal_layout(win_w, content_h);
    if layout.accept_btn.contains(win_x, ly) {
        Some(ModalHit::Deny)
    } else if layout.card.contains(win_x, ly) {
        Some(ModalHit::Card)
    } else {
        Some(ModalHit::Backdrop)
    }
}

/// Rasteriza el overlay de carga confiable con barra de progreso y botón Cancelar.
pub fn render_loading_modal_rgba(
    win_w: u32,
    content_h: u32,
    spec: &LoadingModalSpec,
    hover_cancel: bool,
    pressed_cancel: bool,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = content_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };

    c.fill_rect(0, 0, w as i32, h as i32, [6, 10, 17, 186]);
    let layout = confirm_modal_layout(w, h);
    let card = layout.card;
    let cancel_btn = layout.accept_btn;

    for (pad, alpha) in [(10.0, 48u8), (5.0, 74u8)] {
        c.fill_rounded_rect(
            card.x - pad * 0.5,
            card.y + pad * 0.45,
            card.w + pad,
            card.h + pad,
            14.0,
            [0, 0, 0, alpha],
        );
    }
    c.fill_rounded_rect(card.x, card.y, card.w, card.h, 11.0, [22, 30, 43, 252]);
    c.stroke_rounded_rect(
        card.x,
        card.y,
        card.w,
        card.h,
        11.0,
        1.4,
        [59, 130, 246, 160],
    );

    let badge_w = (measure_text(&spec.badge, 10.5) + 18.0).min(card.w - 44.0);
    c.fill_rounded_rect(
        card.x + 22.0,
        card.y + 18.0,
        badge_w,
        20.0,
        4.5,
        [37, 99, 235, 64],
    );
    c.draw_text(
        card.x + 31.0,
        card.y + 22.5,
        &spec.badge,
        10.5,
        [96, 165, 250, 255],
        card.x + 24.0,
        card.x + 22.0 + badge_w - 4.0,
    );

    let title = clip_text_with_ellipsis(&spec.title, 17.5, card.w - 44.0);
    c.draw_text(
        card.x + 22.0,
        card.y + 46.0,
        &title,
        17.5,
        [244, 248, 255, 255],
        card.x + 20.0,
        card.x + card.w - 20.0,
    );

    let sub_box_y = card.y + 74.0;
    let sub_box_w = card.w - 44.0;
    c.fill_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        6.0,
        [13, 18, 28, 255],
    );
    c.stroke_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        6.0,
        1.0,
        [36, 48, 68, 255],
    );
    let sub = clip_text_with_ellipsis(&spec.subtitle, 12.5, sub_box_w - 18.0);
    c.draw_text(
        card.x + 31.0,
        sub_box_y + 7.5,
        &sub,
        12.5,
        [186, 214, 248, 255],
        card.x + 26.0,
        card.x + 22.0 + sub_box_w - 6.0,
    );

    // Pista de barra de progreso (indeterminada animada o exacta 0..=1).
    let bar_x = card.x + 22.0;
    let bar_y = sub_box_y + 46.0;
    let bar_w = card.w - 44.0;
    let bar_h = 10.0;
    c.fill_rounded_rect(bar_x, bar_y, bar_w, bar_h, 5.0, [12, 18, 28, 255]);
    c.stroke_rounded_rect(bar_x, bar_y, bar_w, bar_h, 5.0, 1.0, [48, 64, 88, 255]);
    match spec.progress {
        Some(p) => {
            let fill_w = (bar_w * p.clamp(0.04, 1.0)).max(10.0);
            c.fill_rounded_rect(bar_x, bar_y, fill_w, bar_h, 5.0, [59, 130, 246, 255]);
        }
        None => {
            let pill_w = (bar_w * 0.28).max(48.0);
            let cycle = ((spec.elapsed_ms % 1400) as f32) / 1400.0;
            // Oscilación ida y vuelta suave (seno).
            let t = 0.5 - 0.5 * (cycle * 2.0 * PI).cos();
            let px = bar_x + (bar_w - pill_w) * t;
            c.fill_rounded_rect(px, bar_y, pill_w, bar_h, 5.0, [59, 130, 246, 255]);
            c.fill_rounded_rect(
                px + 4.0,
                bar_y + 2.0,
                (pill_w - 8.0).max(8.0),
                3.0,
                1.5,
                [147, 197, 253, 210],
            );
        }
    }

    let status = clip_text_with_ellipsis(&spec.status, 12.2, bar_w);
    c.draw_text(
        bar_x,
        bar_y + 20.0,
        &status,
        12.2,
        [176, 192, 214, 255],
        bar_x,
        bar_x + bar_w,
    );

    let secs = (spec.elapsed_ms as f32) / 1000.0;
    let timer_text = format!("{secs:.1} s · Esc para cancelar");
    c.draw_text(
        card.x + 22.0,
        cancel_btn.y + 10.5,
        &timer_text,
        11.2,
        [130, 148, 172, 255],
        card.x + 20.0,
        cancel_btn.x - 10.0,
    );

    let btn_bg = if pressed_cancel {
        [52, 66, 86, 255]
    } else if hover_cancel {
        [42, 54, 72, 255]
    } else {
        [30, 41, 56, 255]
    };
    let btn_dy = if pressed_cancel { 1.0 } else { 0.0 };
    c.fill_rounded_rect(
        cancel_btn.x,
        cancel_btn.y + btn_dy,
        cancel_btn.w,
        cancel_btn.h,
        6.0,
        btn_bg,
    );
    c.stroke_rounded_rect(
        cancel_btn.x,
        cancel_btn.y + btn_dy,
        cancel_btn.w,
        cancel_btn.h,
        6.0,
        1.0,
        [71, 85, 105, 255],
    );
    let label_w = measure_text("Cancelar", 12.5);
    c.draw_text(
        cancel_btn.x + (cancel_btn.w - label_w) * 0.5,
        cancel_btn.y + btn_dy + 10.0,
        "Cancelar",
        12.5,
        [226, 232, 240, 255],
        cancel_btn.x + 4.0,
        cancel_btn.x + cancel_btn.w - 4.0,
    );

    buf
}

/// Rasteriza el overlay modal confiable a RGBA8 con canal alfa para componer sobre el área de la app.
pub fn render_confirm_modal_rgba(
    win_w: u32,
    content_h: u32,
    spec: &ConfirmModalSpec,
    ui: &ModalUiState,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = content_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };

    let enter = ease_out_cubic(ui.enter_t);
    let backdrop_a = (182.0 * enter).round().clamp(0.0, 220.0) as u8;
    c.fill_rect(0, 0, w as i32, h as i32, [6, 10, 17, backdrop_a]);

    let base_layout = confirm_modal_layout(w, h);
    let slide_y = 12.0 * (1.0 - enter);
    let nudge_x = if ui.nudge_t > 0.001 {
        let t = ui.nudge_t.clamp(0.0, 1.0);
        (t * PI * 3.0).sin() * 3.5 * (1.0 - t)
    } else {
        0.0
    };
    let card = RectF {
        x: base_layout.card.x + nudge_x,
        y: base_layout.card.y + slide_y,
        w: base_layout.card.w,
        h: base_layout.card.h,
    };
    let accept_btn = RectF {
        x: base_layout.accept_btn.x + nudge_x,
        y: base_layout.accept_btn.y + slide_y,
        w: base_layout.accept_btn.w,
        h: base_layout.accept_btn.h,
    };
    let deny_btn = RectF {
        x: base_layout.deny_btn.x + nudge_x,
        y: base_layout.deny_btn.y + slide_y,
        w: base_layout.deny_btn.w,
        h: base_layout.deny_btn.h,
    };

    let (accent_bg, accent_fg, accent_soft) = match spec.accent {
        ModalAccent::Amber => (
            [217, 119, 6, 255],
            [255, 251, 235, 255],
            [251, 191, 36, 255],
        ),
        ModalAccent::Blue => (
            [37, 99, 235, 255],
            [239, 246, 255, 255],
            [96, 165, 250, 255],
        ),
        ModalAccent::Red => (
            [220, 38, 38, 255],
            [254, 242, 242, 255],
            [248, 113, 113, 255],
        ),
    };

    // Sombra suave multicapa.
    for (pad, alpha) in [(10.0, 48u8), (5.0, 74u8)] {
        c.fill_rounded_rect(
            card.x - pad * 0.5,
            card.y + pad * 0.45,
            card.w + pad,
            card.h + pad,
            14.0,
            [0, 0, 0, alpha],
        );
    }

    // Tarjeta principal y borde (brilla suavemente durante `nudge_t`).
    c.fill_rounded_rect(card.x, card.y, card.w, card.h, 11.0, [22, 30, 43, 252]);
    let border_col = blend_color([51, 65, 85, 255], accent_soft, ui.nudge_t);
    c.stroke_rounded_rect(card.x, card.y, card.w, card.h, 11.0, 1.4, border_col);

    // Píldora de categoría.
    let badge_w = (measure_text(&spec.badge, 10.5) + 18.0).min(card.w - 44.0);
    c.fill_rounded_rect(
        card.x + 22.0,
        card.y + 18.0,
        badge_w,
        20.0,
        4.5,
        [accent_bg[0], accent_bg[1], accent_bg[2], 64],
    );
    c.draw_text(
        card.x + 31.0,
        card.y + 22.5,
        &spec.badge,
        10.5,
        accent_soft,
        card.x + 24.0,
        card.x + 22.0 + badge_w - 4.0,
    );

    // Título.
    let title = clip_text_with_ellipsis(&spec.title, 17.5, card.w - 44.0);
    c.draw_text(
        card.x + 22.0,
        card.y + 46.0,
        &title,
        17.5,
        [244, 248, 255, 255],
        card.x + 20.0,
        card.x + card.w - 20.0,
    );

    // Caja con el origen/recurso exacto.
    let sub_box_y = card.y + 74.0;
    let sub_box_w = card.w - 44.0;
    c.fill_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        6.0,
        [13, 18, 28, 255],
    );
    c.stroke_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        6.0,
        1.0,
        [36, 48, 68, 255],
    );
    let sub = clip_text_with_ellipsis(&spec.subtitle, 12.5, sub_box_w - 18.0);
    c.draw_text(
        card.x + 31.0,
        sub_box_y + 7.5,
        &sub,
        12.5,
        [186, 214, 248, 255],
        card.x + 26.0,
        card.x + 22.0 + sub_box_w - 6.0,
    );

    // Cuerpo descriptivo con word-wrap.
    let body_lines = wrap_text(&spec.body, 12.8, card.w - 44.0, 3);
    for (i, line) in body_lines.iter().enumerate() {
        c.draw_text(
            card.x + 22.0,
            sub_box_y + 40.0 + (i as f32) * 19.0,
            line,
            12.8,
            [176, 192, 214, 255],
            card.x + 20.0,
            card.x + card.w - 20.0,
        );
    }

    // Hint de teclado discreto a la izquierda de los botones.
    c.draw_text(
        card.x + 22.0,
        accept_btn.y + 10.5,
        "Enter / Esc",
        11.0,
        [116, 134, 158, 255],
        card.x + 20.0,
        deny_btn.x - 8.0,
    );

    // Botón Cancelar.
    let deny_bg = if ui.pressed == Some(ModalHit::Deny) {
        [52, 66, 86, 255]
    } else if ui.hover == Some(ModalHit::Deny) {
        [42, 54, 72, 255]
    } else {
        [30, 41, 56, 255]
    };
    let deny_dy = if ui.pressed == Some(ModalHit::Deny) {
        1.0
    } else {
        0.0
    };
    c.fill_rounded_rect(
        deny_btn.x,
        deny_btn.y + deny_dy,
        deny_btn.w,
        deny_btn.h,
        6.0,
        deny_bg,
    );
    c.stroke_rounded_rect(
        deny_btn.x,
        deny_btn.y + deny_dy,
        deny_btn.w,
        deny_btn.h,
        6.0,
        1.0,
        [68, 84, 108, 255],
    );
    let deny_tw = measure_text(&spec.deny_label, 13.0);
    c.draw_text(
        deny_btn.x + (deny_btn.w - deny_tw) * 0.5,
        deny_btn.y + deny_dy + (deny_btn.h - 13.0) * 0.5,
        &spec.deny_label,
        13.0,
        [226, 234, 246, 255],
        deny_btn.x + 4.0,
        deny_btn.x + deny_btn.w - 4.0,
    );

    // Botón Aceptar.
    let acc_bg = if ui.pressed == Some(ModalHit::Accept) {
        brighten(accent_bg, 22)
    } else if ui.hover == Some(ModalHit::Accept) {
        brighten(accent_bg, 12)
    } else {
        accent_bg
    };
    let acc_dy = if ui.pressed == Some(ModalHit::Accept) {
        1.0
    } else {
        0.0
    };
    c.fill_rounded_rect(
        accept_btn.x,
        accept_btn.y + acc_dy,
        accept_btn.w,
        accept_btn.h,
        6.0,
        acc_bg,
    );
    let acc_tw = measure_text(&spec.accept_label, 13.0);
    c.draw_text(
        accept_btn.x + (accept_btn.w - acc_tw) * 0.5,
        accept_btn.y + acc_dy + (accept_btn.h - 13.0) * 0.5,
        &spec.accept_label,
        13.0,
        accent_fg,
        accept_btn.x + 4.0,
        accept_btn.x + accept_btn.w - 4.0,
    );

    buf
}

/// Geometría compartida de la tarjeta vacía/error y sus botones clicables.
pub fn error_card_layout(w: u32, h: u32, is_error: bool, show_allow_net: bool) -> ErrorCardLayout {
    let cw = w.max(1) as f32;
    let ch = h.max(1) as f32;
    let box_w = (cw - 64.0).clamp(260.0_f32.min(cw - 8.0), 620.0);
    let box_h = (ch - 48.0).clamp(180.0_f32.min(ch - 8.0), 268.0);
    let box_x = ((cw - box_w) * 0.5).max(4.0);
    let box_y = ((ch - box_h) * 0.5).max(4.0);
    let card = RectF {
        x: box_x,
        y: box_y,
        w: box_w,
        h: box_h,
    };
    if !is_error {
        return ErrorCardLayout {
            card,
            retry_btn: None,
            allow_net_btn: None,
        };
    }
    let btn_h = 32.0;
    let btn_y = box_y + box_h - btn_h - 18.0;
    let retry_btn = RectF {
        x: box_x + 24.0,
        y: btn_y,
        w: 118.0,
        h: btn_h,
    };
    let allow_net_btn = show_allow_net.then_some(RectF {
        x: retry_btn.x + retry_btn.w + 10.0,
        y: btn_y,
        w: 170.0_f32.min((box_w - 176.0).max(110.0)),
        h: btn_h,
    });
    ErrorCardLayout {
        card,
        retry_btn: Some(retry_btn),
        allow_net_btn,
    }
}

pub fn hit_test_error_card(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    is_error: bool,
    show_allow_net: bool,
    win_x: f32,
    win_y: f32,
) -> Option<ErrorCardHit> {
    if !is_error || !win_x.is_finite() || !win_y.is_finite() || win_y < chrome_h as f32 {
        return None;
    }
    let content_h = win_h.saturating_sub(chrome_h);
    let layout = error_card_layout(win_w, content_h, is_error, show_allow_net);
    let ly = win_y - chrome_h as f32;
    if let Some(btn) = layout.retry_btn
        && btn.contains(win_x, ly)
    {
        return Some(ErrorCardHit::Retry);
    }
    if let Some(btn) = layout.allow_net_btn
        && btn.contains(win_x, ly)
    {
        return Some(ErrorCardHit::AllowNetwork);
    }
    None
}

/// Rasteriza la tarjeta informativa de pestaña vacía en RGBA8 para composición GPU.
pub fn render_empty_content_rgba(w: u32, h: u32, title: &str, lines: &[&str]) -> Vec<u8> {
    render_empty_content_rgba_with_state(w, h, title, lines, false, false, None)
}

/// Rasteriza la tarjeta de pestaña vacía o de error con tipografía nítida y botones clicables.
pub fn render_empty_content_rgba_with_state(
    w: u32,
    h: u32,
    title: &str,
    lines: &[&str],
    is_error: bool,
    show_allow_net: bool,
    hover: Option<ErrorCardHit>,
) -> Vec<u8> {
    let cw = w.max(1);
    let ch = h.max(1);
    let mut buf = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let mut c = Canvas {
        w: cw,
        h: ch,
        px: &mut buf,
    };

    c.fill_rect(0, 0, cw as i32, ch as i32, [13, 17, 24, 255]);
    let layout = error_card_layout(cw, ch, is_error, show_allow_net);
    let card = layout.card;

    c.fill_rounded_rect(card.x, card.y + 4.0, card.w, card.h, 12.0, [0, 0, 0, 72]);
    c.fill_rounded_rect(card.x, card.y, card.w, card.h, 12.0, [22, 29, 41, 255]);
    let border = if is_error {
        [146, 64, 52, 220]
    } else {
        [52, 68, 94, 255]
    };
    c.stroke_rounded_rect(card.x, card.y, card.w, card.h, 12.0, 1.2, border);

    let title_col = if is_error {
        [254, 202, 202, 255]
    } else {
        [240, 246, 255, 255]
    };
    let clipped_title = clip_text_with_ellipsis(title, 18.0, card.w - 48.0);
    c.draw_text(
        card.x + 24.0,
        card.y + 22.0,
        &clipped_title,
        18.0,
        title_col,
        card.x + 20.0,
        card.x + card.w - 20.0,
    );
    c.fill_rect(
        (card.x + 24.0) as i32,
        (card.y + 50.0) as i32,
        (card.w - 48.0).max(16.0) as i32,
        1,
        [44, 56, 78, 255],
    );

    for (idx, line) in lines.iter().enumerate() {
        let y = card.y + 66.0 + (idx as f32) * 23.0;
        let max_y = if is_error {
            card.y + card.h - 62.0
        } else {
            card.y + card.h - 18.0
        };
        if y + 14.0 >= max_y {
            break;
        }
        let clipped = clip_text_with_ellipsis(line, 13.0, card.w - 48.0);
        c.draw_text(
            card.x + 24.0,
            y,
            &clipped,
            13.0,
            [176, 196, 222, 255],
            card.x + 20.0,
            card.x + card.w - 20.0,
        );
    }

    if let Some(btn) = layout.retry_btn {
        let bg = if hover == Some(ErrorCardHit::Retry) {
            [59, 130, 246, 255]
        } else {
            [37, 99, 235, 255]
        };
        c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 6.0, bg);
        let label = "Reintentar";
        let tw = measure_text(label, 12.8);
        c.draw_text(
            btn.x + (btn.w - tw) * 0.5,
            btn.y + (btn.h - 12.8) * 0.5,
            label,
            12.8,
            [244, 248, 255, 255],
            btn.x + 4.0,
            btn.x + btn.w - 4.0,
        );
    }

    if let Some(btn) = layout.allow_net_btn {
        let bg = if hover == Some(ErrorCardHit::AllowNetwork) {
            [44, 58, 78, 255]
        } else {
            [32, 42, 58, 255]
        };
        c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 6.0, bg);
        c.stroke_rounded_rect(btn.x, btn.y, btn.w, btn.h, 6.0, 1.0, [74, 92, 118, 255]);
        let label = clip_text_with_ellipsis("Cambiar a RED OK", 12.5, btn.w - 14.0);
        let tw = measure_text(&label, 12.5);
        c.draw_text(
            btn.x + (btn.w - tw) * 0.5,
            btn.y + (btn.h - 12.5) * 0.5,
            &label,
            12.5,
            [224, 234, 246, 255],
            btn.x + 4.0,
            btn.x + btn.w - 4.0,
        );
    }

    buf
}
