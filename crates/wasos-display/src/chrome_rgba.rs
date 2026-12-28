use crate::font::{
    FontWeight, char_advance, draw_text_weighted_aa, measure_text, measure_text_weighted,
};
use crate::layout::{
    CHROME_AIRGAP_WIDTH, CHROME_BG_PIN_WIDTH, CHROME_DISMISS_ALERT_WIDTH, CHROME_NEW_TAB_WIDTH,
    CHROME_TAB_CLOSE_MIN_TAB_WIDTH, CHROME_TAB_CLOSE_WIDTH, CHROME_TABS_START_X, ChromeHit,
    address_text_origin_x, airgap_button_x, bg_pin_button_x, chrome_addr_rect,
    chrome_tab_slot_width, chrome_top_row_height, dismiss_alert_button_x, new_tab_button_x,
    security_pill_rect,
};
use crate::theme::{DARK_THEME, Theme, clamp_ui_scale, with_alpha};
use std::f32::consts::PI;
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

pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

pub(crate) fn blend_color(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let u = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * u).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * u).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * u).round() as u8,
        (a[3] as f32 + (b[3] as f32 - a[3] as f32) * u).round() as u8,
    ]
}

pub(crate) fn brighten(col: [u8; 4], delta: i16) -> [u8; 4] {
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

pub(crate) fn clip_text_with_ellipsis(text: &str, size_px: f32, max_w: f32) -> String {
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
        let cw = char_advance(ch, size_px);
        if used + cw + ell_w > max_w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push_str(ell);
    out
}

pub(crate) fn wrap_text(text: &str, size_px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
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

/// Divide una URL en `(prefijo_atenuado, host_efectivo, sufijo_atenuado)` evitando spoofing
/// con `userinfo@host`: todo antes del último `@` en la autoridad queda atenuado.
pub fn split_url_for_display(raw: &str) -> (&str, &str, &str) {
    if let Some(scheme_pos) = raw.find("://") {
        let auth_start = scheme_pos + 3;
        let rest = &raw[auth_start..];
        let auth_end_rel = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let auth = &rest[..auth_end_rel];
        let (host_start, host_end) = if let Some(at_rel) = auth.rfind('@') {
            (auth_start + at_rel + 1, auth_start + auth_end_rel)
        } else {
            (auth_start, auth_start + auth_end_rel)
        };
        return (
            &raw[..host_start],
            &raw[host_start..host_end],
            &raw[host_end..],
        );
    }
    if let Some(stripped) = raw.strip_prefix("local:") {
        return (&raw[..6], stripped, "");
    }
    if let Some(slash) = raw.rfind('/') {
        return (&raw[..=slash], &raw[slash + 1..], "");
    }
    ("", raw, "")
}

/// Limpia caracteres de control y bidi de títulos no confiables antes de dibujarlos en pestañas.
pub fn sanitize_tab_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        {
            continue;
        }
        out.push(ch);
        if out.len() >= 96 {
            break;
        }
    }
    out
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

    #[allow(clippy::too_many_arguments)]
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

    /// Icono de mundo/globo para modo de red abierto (Internet).
    fn draw_icon_globe(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        let steps = 16usize;
        let mut px = cx + r;
        let mut py = cy;
        for i in 1..=steps {
            let ang = 2.0 * PI * (i as f32 / steps as f32);
            let nx = cx + r * ang.cos();
            let ny = cy + r * ang.sin();
            self.draw_line_aa(px, py, nx, ny, 1.15, col);
            px = nx;
            py = ny;
        }
        self.draw_line_aa(cx - r * 0.92, cy, cx + r * 0.92, cy, 1.0, col);
        let mx = r * 0.46;
        let mut ex = cx + mx;
        let mut ey = cy;
        for i in 1..=steps {
            let ang = 2.0 * PI * (i as f32 / steps as f32);
            let nx = cx + mx * ang.cos();
            let ny = cy + r * ang.sin();
            self.draw_line_aa(ex, ey, nx, ny, 1.0, col);
            ex = nx;
            ey = ny;
        }
    }

    /// Icono de casa para modo solo local (`127.0.0.1`).
    fn draw_icon_house(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        let peak_y = cy - r * 0.92;
        let eave_y = cy - r * 0.08;
        let base_y = cy + r * 0.88;
        let hw = r * 0.68;
        self.draw_line_aa(cx - r * 0.95, eave_y, cx, peak_y, 1.25, col);
        self.draw_line_aa(cx, peak_y, cx + r * 0.95, eave_y, 1.25, col);
        self.draw_line_aa(cx - hw, eave_y, cx - hw, base_y, 1.15, col);
        self.draw_line_aa(cx + hw, eave_y, cx + hw, base_y, 1.15, col);
        self.draw_line_aa(cx - hw, base_y, cx + hw, base_y, 1.15, col);
        self.fill_rounded_rect(cx - 1.4, base_y - r * 0.56, 2.8, r * 0.56, 0.7, col);
    }

    /// Icono de chincheta (tachuela/pushpin) para fijar o pausar en segundo plano.
    fn draw_icon_pushpin(&mut self, cx: f32, cy: f32, pinned: bool, col: [u8; 4]) {
        if pinned {
            self.fill_rounded_rect(cx - 3.3, cy - 4.7, 6.6, 2.1, 0.9, col);
            self.fill_rounded_rect(cx - 1.9, cy - 2.9, 3.8, 2.7, 0.6, col);
            self.fill_rounded_rect(cx - 3.8, cy - 0.5, 7.6, 1.8, 0.8, col);
            self.draw_line_aa(cx, cy + 1.0, cx, cy + 5.0, 1.25, col);
        } else {
            let cos_a = 0.80_f32;
            let sin_a = 0.60_f32;
            let rot = |lx: f32, ly: f32| -> (f32, f32) {
                (cx + lx * cos_a - ly * sin_a, cy + lx * sin_a + ly * cos_a)
            };
            let (h0x, h0y) = rot(-2.8, -3.9);
            let (h1x, h1y) = rot(2.8, -3.9);
            let (c0x, c0y) = rot(-3.2, 0.0);
            let (c1x, c1y) = rot(3.2, 0.0);
            let (n0x, n0y) = rot(0.0, 0.2);
            let (n1x, n1y) = rot(0.0, 4.6);
            let (b0x, b0y) = rot(-1.6, -3.6);
            let (b1x, b1y) = rot(-1.9, -0.1);
            let (b2x, b2y) = rot(1.6, -3.6);
            let (b3x, b3y) = rot(1.9, -0.1);
            self.draw_line_aa(h0x, h0y, h1x, h1y, 1.25, col);
            self.draw_line_aa(c0x, c0y, c1x, c1y, 1.25, col);
            self.draw_line_aa(b0x, b0y, b1x, b1y, 1.05, col);
            self.draw_line_aa(b2x, b2y, b3x, b3y, 1.05, col);
            self.draw_line_aa(n0x, n0y, n1x, n1y, 1.15, col);
        }
    }

    fn draw_icon_lock(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
        // Arco superior del candado.
        let steps = 8usize;
        let mut px = cx - 2.6;
        let mut py = cy - 1.2;
        for i in 1..=steps {
            let ang = PI + PI * (i as f32 / steps as f32);
            let nx = cx + 2.6 * ang.cos();
            let ny = cy - 1.2 + 2.8 * ang.sin();
            self.draw_line_aa(px, py, nx, ny, 1.25, col);
            px = nx;
            py = ny;
        }
        self.fill_rounded_rect(cx - 4.0, cy - 0.8, 8.0, 5.8, 1.4, col);
    }

    fn draw_icon_file(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
        self.stroke_rounded_rect(cx - 3.6, cy - 4.6, 7.2, 9.2, 1.2, 1.2, col);
        self.draw_line_aa(cx - 1.8, cy - 1.2, cx + 1.8, cy - 1.2, 1.0, col);
        self.draw_line_aa(cx - 1.8, cy + 1.4, cx + 1.8, cy + 1.4, 1.0, col);
    }

    fn draw_icon_pin_dot(&mut self, cx: f32, cy: f32, active: bool, col: [u8; 4]) {
        if active {
            self.fill_rounded_rect(cx - 3.2, cy - 3.2, 6.4, 6.4, 3.2, col);
        } else {
            self.fill_rounded_rect(cx - 2.6, cy - 3.2, 1.8, 6.4, 0.7, col);
            self.fill_rounded_rect(cx + 0.8, cy - 3.2, 1.8, 6.4, 0.7, col);
        }
    }

    fn draw_icon_muted(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
        self.fill_rounded_rect(cx - 3.2, cy - 1.6, 2.6, 3.2, 0.6, col);
        self.draw_line_aa(cx - 0.6, cy - 1.6, cx + 1.4, cy - 3.2, 1.15, col);
        self.draw_line_aa(cx - 0.6, cy + 1.6, cx + 1.4, cy + 3.2, 1.15, col);
        self.draw_line_aa(cx + 1.4, cy - 3.2, cx + 1.4, cy + 3.2, 1.15, col);
        self.draw_line_aa(cx - 3.6, cy + 3.4, cx + 3.6, cy - 3.4, 1.25, col);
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
        self.draw_text_w(
            x,
            y,
            text,
            size_px,
            FontWeight::Regular,
            col,
            clip_min,
            clip_max,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_w(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size_px: f32,
        weight: FontWeight,
        col: [u8; 4],
        clip_min: f32,
        clip_max: f32,
    ) {
        draw_text_weighted_aa(
            self.px, self.w, self.h, x, y, text, size_px, weight, col, clip_min, clip_max,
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
    } else if let Some(prog) = ui.loading_progress {
        let clamped = prog.clamp(0.05, 1.0);
        let pw = (w as f32 * clamped).round().max(16.0) as i32;
        c.fill_rect(0, (h as i32) - 2, pw, 2, p.accent);
    } else if bar.egress_mode == EgressMode::Airgap {
        c.fill_rect(0, (h as i32) - 2, w as i32, 2, p.danger_bg);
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
    let t = &DARK_THEME;
    let p = &t.palette;

    c.fill_rect(0, 0, w as i32, h as i32, p.backdrop);
    let layout = confirm_modal_layout(w, h);
    let card = layout.card;
    let cancel_btn = layout.accept_btn;

    for (pad, alpha) in [(10.0, 44u8), (5.0, 68u8)] {
        c.fill_rounded_rect(
            card.x - pad * 0.5,
            card.y + pad * 0.45,
            card.w + pad,
            card.h + pad,
            t.radii.xl + 2.0,
            [0, 0, 0, alpha],
        );
    }
    c.fill_rounded_rect(
        card.x,
        card.y,
        card.w,
        card.h,
        t.radii.xl,
        with_alpha(p.card_bg, 252),
    );
    c.stroke_rounded_rect(
        card.x,
        card.y,
        card.w,
        card.h,
        t.radii.xl,
        1.3,
        with_alpha(p.accent, 150),
    );

    let badge_w =
        (measure_text_weighted(&spec.badge, 10.2, FontWeight::SemiBold) + 18.0).min(card.w - 44.0);
    c.fill_rounded_rect(
        card.x + 22.0,
        card.y + 18.0,
        badge_w,
        20.0,
        t.radii.sm,
        with_alpha(p.accent, 52),
    );
    c.draw_text_w(
        card.x + 31.0,
        card.y + 22.8,
        &spec.badge,
        10.2,
        FontWeight::SemiBold,
        p.accent_soft,
        card.x + 24.0,
        card.x + 22.0 + badge_w - 4.0,
    );

    let title = clip_text_with_ellipsis(&spec.title, 17.0, card.w - 44.0);
    c.draw_text_w(
        card.x + 22.0,
        card.y + 46.0,
        &title,
        17.0,
        FontWeight::SemiBold,
        p.text_primary,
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
        t.radii.md,
        p.inset_bg,
    );
    c.stroke_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        t.radii.md,
        1.0,
        p.inset_border,
    );
    let sub = clip_text_with_ellipsis(&spec.subtitle, 12.2, sub_box_w - 18.0);
    c.draw_text(
        card.x + 31.0,
        sub_box_y + 7.5,
        &sub,
        12.2,
        p.text_secondary,
        card.x + 26.0,
        card.x + 22.0 + sub_box_w - 6.0,
    );

    let bar_x = card.x + 22.0;
    let bar_y = sub_box_y + 46.0;
    let bar_w = card.w - 44.0;
    let bar_h = 10.0;
    c.fill_rounded_rect(bar_x, bar_y, bar_w, bar_h, 5.0, p.inset_bg);
    c.stroke_rounded_rect(bar_x, bar_y, bar_w, bar_h, 5.0, 1.0, p.inset_border);
    match spec.progress {
        Some(prog) => {
            let fill_w = (bar_w * prog.clamp(0.04, 1.0)).max(10.0);
            c.fill_rounded_rect(bar_x, bar_y, fill_w, bar_h, 5.0, p.accent);
        }
        None => {
            let pill_w = (bar_w * 0.28).max(48.0);
            let cycle = ((spec.elapsed_ms % 1400) as f32) / 1400.0;
            let u = 0.5 - 0.5 * (cycle * 2.0 * PI).cos();
            let px = bar_x + (bar_w - pill_w) * u;
            c.fill_rounded_rect(px, bar_y, pill_w, bar_h, 5.0, p.accent);
            c.fill_rounded_rect(
                px + 4.0,
                bar_y + 2.0,
                (pill_w - 8.0).max(8.0),
                3.0,
                1.5,
                with_alpha(p.accent_soft, 210),
            );
        }
    }

    let status = clip_text_with_ellipsis(&spec.status, 11.8, bar_w);
    c.draw_text(
        bar_x,
        bar_y + 20.0,
        &status,
        11.8,
        p.text_secondary,
        bar_x,
        bar_x + bar_w,
    );

    let secs = (spec.elapsed_ms as f32) / 1000.0;
    let timer_text = format!("{secs:.1} s · Esc para cancelar");
    c.draw_text(
        card.x + 22.0,
        cancel_btn.y + 10.5,
        &timer_text,
        11.0,
        p.text_muted,
        card.x + 20.0,
        cancel_btn.x - 10.0,
    );

    let btn_bg = if pressed_cancel {
        p.control_pressed
    } else if hover_cancel {
        p.control_hover
    } else {
        p.control_bg
    };
    let btn_dy = if pressed_cancel { 1.0 } else { 0.0 };
    c.fill_rounded_rect(
        cancel_btn.x,
        cancel_btn.y + btn_dy,
        cancel_btn.w,
        cancel_btn.h,
        t.radii.md,
        btn_bg,
    );
    c.stroke_rounded_rect(
        cancel_btn.x,
        cancel_btn.y + btn_dy,
        cancel_btn.w,
        cancel_btn.h,
        t.radii.md,
        1.0,
        p.card_border,
    );
    let label_w = measure_text_weighted("Cancelar", 12.2, FontWeight::SemiBold);
    c.draw_text_w(
        cancel_btn.x + (cancel_btn.w - label_w) * 0.5,
        cancel_btn.y + btn_dy + (cancel_btn.h - 12.2) * 0.5,
        "Cancelar",
        12.2,
        FontWeight::SemiBold,
        p.text_primary,
        cancel_btn.x + 4.0,
        cancel_btn.x + cancel_btn.w - 4.0,
    );

    buf
}

/// Rasteriza el overlay modal confiable sin anillo de foco explícito.
pub fn render_confirm_modal_rgba(
    win_w: u32,
    content_h: u32,
    spec: &ConfirmModalSpec,
    ui: &ModalUiState,
) -> Vec<u8> {
    render_confirm_modal_rgba_focused(win_w, content_h, spec, ui, None)
}

/// Rasteriza el overlay modal confiable con anillo de foco por teclado (`UX12`).
pub fn render_confirm_modal_rgba_focused(
    win_w: u32,
    content_h: u32,
    spec: &ConfirmModalSpec,
    ui: &ModalUiState,
    focused: Option<ModalHit>,
) -> Vec<u8> {
    let w = win_w.max(1);
    let h = content_h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut c = Canvas { w, h, px: &mut buf };
    let t = &DARK_THEME;
    let p = &t.palette;

    let enter = ease_out_cubic(ui.enter_t);
    let backdrop_a = (p.backdrop[3] as f32 * enter).round().clamp(0.0, 220.0) as u8;
    c.fill_rect(0, 0, w as i32, h as i32, with_alpha(p.backdrop, backdrop_a));

    let base_layout = confirm_modal_layout(w, h);
    let slide_y = 12.0 * (1.0 - enter);
    let nudge_x = if ui.nudge_t > 0.001 {
        let u = ui.nudge_t.clamp(0.0, 1.0);
        (u * PI * 3.0).sin() * 3.5 * (1.0 - u)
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
        ModalAccent::Amber => (p.warn_bg, p.warn_fg, p.warn_soft),
        ModalAccent::Blue => (p.accent, p.text_primary, p.accent_soft),
        ModalAccent::Red => (p.danger_bg, p.danger_fg, p.danger_soft),
    };

    for (pad, alpha) in [(10.0, 44u8), (5.0, 68u8)] {
        c.fill_rounded_rect(
            card.x - pad * 0.5,
            card.y + pad * 0.45,
            card.w + pad,
            card.h + pad,
            t.radii.xl + 2.0,
            [0, 0, 0, alpha],
        );
    }

    c.fill_rounded_rect(
        card.x,
        card.y,
        card.w,
        card.h,
        t.radii.xl,
        with_alpha(p.card_bg, 252),
    );
    let border_col = blend_color(p.card_border, accent_soft, ui.nudge_t);
    c.stroke_rounded_rect(card.x, card.y, card.w, card.h, t.radii.xl, 1.3, border_col);

    let badge_w =
        (measure_text_weighted(&spec.badge, 10.2, FontWeight::SemiBold) + 18.0).min(card.w - 44.0);
    c.fill_rounded_rect(
        card.x + 22.0,
        card.y + 18.0,
        badge_w,
        20.0,
        t.radii.sm,
        with_alpha(accent_bg, 56),
    );
    c.draw_text_w(
        card.x + 31.0,
        card.y + 22.8,
        &spec.badge,
        10.2,
        FontWeight::SemiBold,
        accent_soft,
        card.x + 24.0,
        card.x + 22.0 + badge_w - 4.0,
    );

    let title = clip_text_with_ellipsis(&spec.title, 17.0, card.w - 44.0);
    c.draw_text_w(
        card.x + 22.0,
        card.y + 46.0,
        &title,
        17.0,
        FontWeight::SemiBold,
        p.text_primary,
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
        t.radii.md,
        p.inset_bg,
    );
    c.stroke_rounded_rect(
        card.x + 22.0,
        sub_box_y,
        sub_box_w,
        28.0,
        t.radii.md,
        1.0,
        p.inset_border,
    );
    let sub = clip_text_with_ellipsis(&spec.subtitle, 12.2, sub_box_w - 18.0);
    c.draw_text(
        card.x + 31.0,
        sub_box_y + 7.5,
        &sub,
        12.2,
        p.text_secondary,
        card.x + 26.0,
        card.x + 22.0 + sub_box_w - 6.0,
    );

    let body_lines = wrap_text(&spec.body, 12.4, card.w - 44.0, 3);
    for (i, line) in body_lines.iter().enumerate() {
        c.draw_text(
            card.x + 22.0,
            sub_box_y + 40.0 + (i as f32) * 19.0,
            line,
            12.4,
            p.text_secondary,
            card.x + 20.0,
            card.x + card.w - 20.0,
        );
    }

    c.draw_text(
        card.x + 22.0,
        accept_btn.y + 10.5,
        "Tab · Enter · Esc",
        10.6,
        p.text_muted,
        card.x + 20.0,
        deny_btn.x - 8.0,
    );

    // Botón secundario (Cancelar / Rechazar).
    let deny_bg = if ui.pressed == Some(ModalHit::Deny) {
        p.control_pressed
    } else if ui.hover == Some(ModalHit::Deny) {
        p.control_hover
    } else {
        p.control_bg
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
        t.radii.md,
        deny_bg,
    );
    c.stroke_rounded_rect(
        deny_btn.x,
        deny_btn.y + deny_dy,
        deny_btn.w,
        deny_btn.h,
        t.radii.md,
        1.0,
        p.card_border,
    );
    if focused == Some(ModalHit::Deny) {
        c.stroke_rounded_rect(
            deny_btn.x - 2.0,
            deny_btn.y + deny_dy - 2.0,
            deny_btn.w + 4.0,
            deny_btn.h + 4.0,
            t.radii.md + 2.0,
            2.0,
            p.focus_ring,
        );
    }
    let deny_tw = measure_text_weighted(&spec.deny_label, 12.6, FontWeight::SemiBold);
    c.draw_text_w(
        deny_btn.x + (deny_btn.w - deny_tw) * 0.5,
        deny_btn.y + deny_dy + (deny_btn.h - 12.6) * 0.5,
        &spec.deny_label,
        12.6,
        FontWeight::SemiBold,
        p.text_primary,
        deny_btn.x + 4.0,
        deny_btn.x + deny_btn.w - 4.0,
    );

    // Botón primario / destructivo (Aceptar).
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
        t.radii.md,
        acc_bg,
    );
    if focused == Some(ModalHit::Accept) {
        c.stroke_rounded_rect(
            accept_btn.x - 2.0,
            accept_btn.y + acc_dy - 2.0,
            accept_btn.w + 4.0,
            accept_btn.h + 4.0,
            t.radii.md + 2.0,
            2.0,
            p.focus_ring,
        );
    }
    let acc_tw = measure_text_weighted(&spec.accept_label, 12.6, FontWeight::SemiBold);
    c.draw_text_w(
        accept_btn.x + (accept_btn.w - acc_tw) * 0.5,
        accept_btn.y + acc_dy + (accept_btn.h - 12.6) * 0.5,
        &spec.accept_label,
        12.6,
        FontWeight::SemiBold,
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

/// Rasteriza la tarjeta de pestaña vacía o de error con tokens, tipografía real y botones clicables.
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
    let t = &DARK_THEME;
    let p = &t.palette;

    c.fill_rect(0, 0, cw as i32, ch as i32, p.canvas_bg);
    let layout = error_card_layout(cw, ch, is_error, show_allow_net);
    let card = layout.card;

    c.fill_rounded_rect(
        card.x,
        card.y + 4.0,
        card.w,
        card.h,
        t.radii.xl,
        [0, 0, 0, 68],
    );
    c.fill_rounded_rect(card.x, card.y, card.w, card.h, t.radii.xl, p.card_bg);
    let border = if is_error {
        p.danger_border
    } else {
        p.card_border
    };
    c.stroke_rounded_rect(card.x, card.y, card.w, card.h, t.radii.xl, 1.2, border);

    let title_col = if is_error {
        p.danger_soft
    } else {
        p.text_primary
    };
    let clipped_title = clip_text_with_ellipsis(title, 17.5, card.w - 48.0);
    c.draw_text_w(
        card.x + 24.0,
        card.y + 22.0,
        &clipped_title,
        17.5,
        FontWeight::SemiBold,
        title_col,
        card.x + 20.0,
        card.x + card.w - 20.0,
    );
    c.fill_rect(
        (card.x + 24.0) as i32,
        (card.y + 50.0) as i32,
        (card.w - 48.0).max(16.0) as i32,
        1,
        p.chrome_border,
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
        let clipped = clip_text_with_ellipsis(line, 12.6, card.w - 48.0);
        c.draw_text(
            card.x + 24.0,
            y,
            &clipped,
            12.6,
            p.text_secondary,
            card.x + 20.0,
            card.x + card.w - 20.0,
        );
    }

    if let Some(btn) = layout.retry_btn {
        let bg = if hover == Some(ErrorCardHit::Retry) {
            p.accent_hover
        } else {
            p.accent
        };
        c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, t.radii.md, bg);
        let label = "Reintentar";
        let tw = measure_text_weighted(label, 12.4, FontWeight::SemiBold);
        c.draw_text_w(
            btn.x + (btn.w - tw) * 0.5,
            btn.y + (btn.h - 12.4) * 0.5,
            label,
            12.4,
            FontWeight::SemiBold,
            p.text_primary,
            btn.x + 4.0,
            btn.x + btn.w - 4.0,
        );
    }

    if let Some(btn) = layout.allow_net_btn {
        let bg = if hover == Some(ErrorCardHit::AllowNetwork) {
            p.control_hover
        } else {
            p.control_bg
        };
        c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, t.radii.md, bg);
        c.stroke_rounded_rect(btn.x, btn.y, btn.w, btn.h, t.radii.md, 1.0, p.card_border);
        let label = clip_text_with_ellipsis("Cambiar a RED OK", 12.2, btn.w - 14.0);
        let tw = measure_text_weighted(&label, 12.2, FontWeight::SemiBold);
        c.draw_text_w(
            btn.x + (btn.w - tw) * 0.5,
            btn.y + (btn.h - 12.2) * 0.5,
            &label,
            12.2,
            FontWeight::SemiBold,
            p.text_primary,
            btn.x + 4.0,
            btn.x + btn.w - 4.0,
        );
    }

    buf
}
