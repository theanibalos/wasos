//! Overlays confiables acotados a su propio rectángulo: toasts de aviso (UX10)
//! y popover de seguridad de la pestaña (UX11). Nunca reservan un buffer a pantalla completa.

use crate::chrome_rgba::{RectF, blend_color, brighten, clip_text_with_ellipsis, wrap_text};
use crate::font::{FontWeight, draw_text_weighted_aa, measure_text_weighted};
use crate::theme::{DARK_THEME, Theme, with_alpha};
use wasos_protocol::EgressMode;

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

struct MiniCanvas<'a> {
    w: u32,
    h: u32,
    px: &'a mut [u8],
}

impl<'a> MiniCanvas<'a> {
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

    fn draw_icon_close(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r, cy - r, cx + r, cy + r, 1.5, col);
        self.draw_line_aa(cx + r, cy - r, cx - r, cy + r, 1.5, col);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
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

// =============================================================================
// UX10 · Toast flotante separado de la barra de direcciones
// =============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastSpec {
    pub severity: ToastSeverity,
    pub message: String,
    pub action_label: Option<String>,
    pub persistent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastHit {
    Body,
    Action,
    Close,
}

#[derive(Clone, Copy, Debug)]
pub struct ToastLayout {
    /// Rectángulo del toast en coordenadas de ventana.
    pub rect: RectF,
    /// Botón de acción en coordenadas locales al rectángulo del toast.
    pub action_btn: Option<RectF>,
    /// Botón cerrar en coordenadas locales al rectángulo del toast.
    pub close_btn: RectF,
}

pub fn toast_layout(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    has_action: bool,
) -> Option<ToastLayout> {
    let content_h = win_h.saturating_sub(chrome_h);
    if win_w < 240 || content_h < 72 {
        return None;
    }
    let tw = (win_w as f32 - 24.0).clamp(216.0, 420.0);
    let th = 50.0_f32;
    let tx = (win_w as f32 - tw - 12.0).max(8.0);
    let ty = chrome_h as f32 + 10.0;
    let close_btn = RectF {
        x: tw - 28.0,
        y: (th - 22.0) * 0.5,
        w: 22.0,
        h: 22.0,
    };
    let action_btn = has_action.then_some(RectF {
        x: close_btn.x - 98.0,
        y: (th - 26.0) * 0.5,
        w: 92.0,
        h: 26.0,
    });
    Some(ToastLayout {
        rect: RectF {
            x: tx,
            y: ty,
            w: tw,
            h: th,
        },
        action_btn,
        close_btn,
    })
}

pub fn hit_test_toast(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    has_action: bool,
    win_x: f32,
    win_y: f32,
) -> Option<ToastHit> {
    if !win_x.is_finite() || !win_y.is_finite() {
        return None;
    }
    let layout = toast_layout(win_w, win_h, chrome_h, has_action)?;
    if !layout.rect.contains(win_x, win_y) {
        return None;
    }
    let lx = win_x - layout.rect.x;
    let ly = win_y - layout.rect.y;
    if layout.close_btn.contains(lx, ly) {
        Some(ToastHit::Close)
    } else if layout.action_btn.is_some_and(|b| b.contains(lx, ly)) {
        Some(ToastHit::Action)
    } else {
        Some(ToastHit::Body)
    }
}

/// Rasteriza únicamente el rectángulo del toast (`w * h * 4` bytes).
pub fn render_toast_rgba(
    w: u32,
    h: u32,
    spec: &ToastSpec,
    hover: Option<ToastHit>,
    theme: &Theme,
) -> Vec<u8> {
    let tw = w.max(1);
    let th = h.max(1);
    let mut buf = vec![0u8; (tw as usize) * (th as usize) * 4];
    let mut c = MiniCanvas {
        w: tw,
        h: th,
        px: &mut buf,
    };
    let p = &theme.palette;
    let accent = match spec.severity {
        ToastSeverity::Info => p.accent_soft,
        ToastSeverity::Success => p.ok_soft,
        ToastSeverity::Warning => p.warn_soft,
        ToastSeverity::Error => p.danger_soft,
    };
    let border = blend_color(p.card_border, accent, 0.45);
    c.fill_rounded_rect(
        0.0,
        0.0,
        tw as f32,
        th as f32,
        theme.radii.lg,
        with_alpha(p.card_bg, 248),
    );
    c.stroke_rounded_rect(0.0, 0.0, tw as f32, th as f32, theme.radii.lg, 1.2, border);
    // Franja lateral semántica.
    c.fill_rounded_rect(4.0, 10.0, 3.0, (th as f32 - 20.0).max(8.0), 1.5, accent);

    let close_x = tw as f32 - 28.0;
    let close_y = (th as f32 - 22.0) * 0.5;
    let mut text_right = close_x - 8.0;

    if let Some(ref action) = spec.action_label {
        let bx = close_x - 98.0;
        let by = (th as f32 - 26.0) * 0.5;
        let bg = if hover == Some(ToastHit::Action) {
            brighten(p.control_hover, 10)
        } else {
            p.control_bg
        };
        c.fill_rounded_rect(bx, by, 92.0, 26.0, theme.radii.sm, bg);
        c.stroke_rounded_rect(bx, by, 92.0, 26.0, theme.radii.sm, 1.0, p.card_border);
        let label = clip_text_with_ellipsis(action, 11.2, 82.0);
        let lw = measure_text_weighted(&label, 11.2, FontWeight::SemiBold);
        c.draw_text(
            bx + (92.0 - lw) * 0.5,
            by + (26.0 - 11.2) * 0.5,
            &label,
            11.2,
            FontWeight::SemiBold,
            p.text_primary,
            bx + 2.0,
            bx + 90.0,
        );
        text_right = bx - 8.0;
    }

    let close_bg = if hover == Some(ToastHit::Close) {
        with_alpha(p.danger_bg, 220)
    } else {
        with_alpha(p.control_bg, 160)
    };
    c.fill_rounded_rect(close_x, close_y, 22.0, 22.0, theme.radii.sm, close_bg);
    c.draw_icon_close(
        close_x + 11.0,
        close_y + 11.0,
        3.4,
        if hover == Some(ToastHit::Close) {
            p.danger_fg
        } else {
            p.text_secondary
        },
    );

    let text_x = 14.0_f32;
    let max_w = (text_right - text_x).max(20.0);
    let lines = wrap_text(&spec.message, 11.8, max_w, 2);
    if lines.len() == 1 {
        c.draw_text(
            text_x,
            (th as f32 - 11.8) * 0.5,
            &lines[0],
            11.8,
            FontWeight::Regular,
            p.text_primary,
            text_x,
            text_right,
        );
    } else {
        let start_y = ((th as f32 - 30.0) * 0.5).max(6.0);
        for (i, line) in lines.iter().enumerate() {
            c.draw_text(
                text_x,
                start_y + i as f32 * 15.5,
                line,
                11.4,
                FontWeight::Regular,
                p.text_primary,
                text_x,
                text_right,
            );
        }
    }
    buf
}

pub fn render_toast_rgba_default(
    w: u32,
    h: u32,
    spec: &ToastSpec,
    hover: Option<ToastHit>,
) -> Vec<u8> {
    render_toast_rgba(w, h, spec, hover, &DARK_THEME)
}

// =============================================================================
// UX11 · Popover confiable de "Seguridad y pestaña"
// =============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityPopoverSpec {
    pub origin_display: String,
    pub connection_label: String,
    pub hash_short: String,
    pub egress_mode: EgressMode,
    pub background_pinned: bool,
    pub local_ports: Vec<u16>,
    pub fs_grants: usize,
    pub wasi_lite_enabled: bool,
    pub compute_gpu_enabled: bool,
    /// Límite de VRAM por sesión del perfil GPU Compute (0 => fallback 16 GiB).
    pub compute_gpu_vram_bytes: u64,
    pub aot_cache_enabled: bool,
    pub block_cache_enabled: bool,
    pub tab_ram_used_bytes: u64,
    pub tab_ram_bytes: u64,
    pub tab_vram_bytes: u64,
    pub origin_cache_bytes: u64,
    pub gpu_available: bool,
    pub network_available: bool,
    pub network_rows: Option<Vec<String>>,
    pub gpu_rows: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityPopoverHit {
    Card,
    Close,
    Egress(EgressMode),
    ToggleBackgroundPin,
    ToggleWasiLite,
    ToggleComputeGpu,
    PurgeAot,
    PurgeOriginCache,
    OpenNetworkMenu,
    NetworkRow(usize),
    OpenGpuMenu,
    GpuRow(usize),
    Outside,
}

#[derive(Clone, Copy, Debug)]
pub struct SecurityPopoverLayout {
    pub rect: RectF,
    pub close_btn: RectF,
    pub egress_standard: RectF,
    pub egress_local: RectF,
    pub egress_airgap: RectF,
    pub bg_pin_btn: RectF,
    pub wasi_lite_btn: RectF,
    pub compute_gpu_btn: RectF,
    pub purge_aot_btn: RectF,
    pub purge_origin_cache_btn: RectF,
    pub gpu_btn: RectF,
}

pub const SECURITY_POPOVER_W: f32 = 324.0;
pub const SECURITY_POPOVER_H: f32 = 434.0;

pub fn security_popover_layout(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
) -> Option<SecurityPopoverLayout> {
    let content_h = win_h.saturating_sub(chrome_h);
    if win_w < 260 || content_h < 220 {
        return None;
    }
    let pw = SECURITY_POPOVER_W.min((win_w as f32 - 16.0).max(240.0));
    let ph = SECURITY_POPOVER_H.min((content_h as f32 - 16.0).max(200.0));
    let px = 8.0_f32.min((win_w as f32 - pw).max(0.0));
    let py = chrome_h as f32 + 6.0;
    let pad = 16.0_f32;
    let inner_w = pw - pad * 2.0;

    let close_btn = RectF {
        x: pw - pad - 22.0,
        y: 12.0,
        w: 22.0,
        h: 22.0,
    };

    let seg_y = 104.0_f32;
    let seg_h = 28.0_f32;
    let seg_gap = 4.0_f32;
    let seg_w = (inner_w - seg_gap * 2.0) / 3.0;
    let egress_standard = RectF {
        x: pad,
        y: seg_y,
        w: seg_w,
        h: seg_h,
    };
    let egress_local = RectF {
        x: pad + seg_w + seg_gap,
        y: seg_y,
        w: seg_w,
        h: seg_h,
    };
    let egress_airgap = RectF {
        x: pad + (seg_w + seg_gap) * 2.0,
        y: seg_y,
        w: seg_w,
        h: seg_h,
    };

    let bg_pin_btn = RectF {
        x: pad,
        y: 148.0,
        w: inner_w,
        h: 34.0,
    };
    let wasi_lite_btn = RectF {
        x: pad,
        y: 248.0,
        w: inner_w,
        h: 34.0,
    };
    let compute_gpu_btn = RectF {
        x: pad,
        y: 288.0,
        w: inner_w,
        h: 34.0,
    };
    let footer_y = (ph - 44.0).max(384.0);
    let footer_gap = 8.0_f32;
    let footer_w = (inner_w - footer_gap) * 0.5;
    let purge_aot_btn = RectF {
        x: pad,
        y: footer_y,
        w: footer_w,
        h: 30.0,
    };
    let purge_origin_cache_btn = RectF {
        x: pad + footer_w + footer_gap,
        y: footer_y,
        w: footer_w,
        h: 30.0,
    };

    Some(SecurityPopoverLayout {
        rect: RectF {
            x: px,
            y: py,
            w: pw,
            h: ph,
        },
        close_btn,
        egress_standard,
        egress_local,
        egress_airgap,
        bg_pin_btn,
        wasi_lite_btn,
        compute_gpu_btn,
        purge_aot_btn,
        purge_origin_cache_btn,
        gpu_btn: RectF {
            x: close_btn.x - 89.0,
            y: 10.0,
            w: 81.0,
            h: 26.0,
        },
    })
}

pub fn hit_test_security_popover(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    win_x: f32,
    win_y: f32,
) -> SecurityPopoverHit {
    if !win_x.is_finite() || !win_y.is_finite() {
        return SecurityPopoverHit::Outside;
    }
    let Some(layout) = security_popover_layout(win_w, win_h, chrome_h) else {
        return SecurityPopoverHit::Outside;
    };
    if !layout.rect.contains(win_x, win_y) {
        return SecurityPopoverHit::Outside;
    }
    let lx = win_x - layout.rect.x;
    let ly = win_y - layout.rect.y;
    if layout.close_btn.contains(lx, ly) {
        SecurityPopoverHit::Close
    } else if layout.egress_standard.contains(lx, ly) {
        SecurityPopoverHit::Egress(EgressMode::Standard)
    } else if layout.egress_local.contains(lx, ly) {
        SecurityPopoverHit::Egress(EgressMode::LoopbackOnly)
    } else if layout.egress_airgap.contains(lx, ly) {
        SecurityPopoverHit::Egress(EgressMode::Airgap)
    } else if layout.bg_pin_btn.contains(lx, ly) {
        SecurityPopoverHit::ToggleBackgroundPin
    } else if layout.wasi_lite_btn.contains(lx, ly) {
        SecurityPopoverHit::ToggleWasiLite
    } else if layout.compute_gpu_btn.contains(lx, ly) {
        SecurityPopoverHit::ToggleComputeGpu
    } else if layout.purge_aot_btn.contains(lx, ly) {
        SecurityPopoverHit::PurgeAot
    } else if layout.purge_origin_cache_btn.contains(lx, ly) {
        SecurityPopoverHit::PurgeOriginCache
    } else {
        SecurityPopoverHit::Card
    }
}

fn gpu_row(layout: &SecurityPopoverLayout, index: usize) -> RectF {
    let step = ((layout.rect.h - 70.0) / 6.0).min(46.0);
    RectF {
        x: 16.0,
        y: 56.0 + index as f32 * step,
        w: layout.rect.w - 32.0,
        h: step - 4.0,
    }
}

fn network_button(layout: &SecurityPopoverLayout) -> RectF {
    RectF {
        x: layout.gpu_btn.x - 51.0,
        w: 46.0,
        ..layout.gpu_btn
    }
}
impl SecurityPopoverSpec {
    pub fn hit(&self, w: u32, h: u32, chrome: u32, x: f32, y: f32) -> SecurityPopoverHit {
        let hit = hit_test_security_popover(w, h, chrome, x, y);
        if matches!(hit, SecurityPopoverHit::Outside | SecurityPopoverHit::Close) {
            return hit;
        }
        let Some(layout) = security_popover_layout(w, h, chrome) else {
            return SecurityPopoverHit::Outside;
        };
        let (x, y) = (x - layout.rect.x, y - layout.rect.y);
        if let Some(rows) = &self.network_rows {
            return (0..rows.len().min(6))
                .find(|&i| gpu_row(&layout, i).contains(x, y))
                .map_or(SecurityPopoverHit::Card, SecurityPopoverHit::NetworkRow);
        }
        if self.network_available
            && self.gpu_rows.is_none()
            && network_button(&layout).contains(x, y)
        {
            return SecurityPopoverHit::OpenNetworkMenu;
        }
        if let Some(rows) = &self.gpu_rows {
            return (0..rows.len().min(6))
                .find(|&i| gpu_row(&layout, i).contains(x, y))
                .map_or(SecurityPopoverHit::Card, SecurityPopoverHit::GpuRow);
        }
        if self.gpu_available && layout.gpu_btn.contains(x, y) {
            return SecurityPopoverHit::OpenGpuMenu;
        }
        hit
    }
}

/// Rasteriza únicamente el rectángulo del popover (`w * h * 4` bytes).
pub fn render_security_popover_rgba(
    layout: &SecurityPopoverLayout,
    spec: &SecurityPopoverSpec,
    hover: Option<SecurityPopoverHit>,
    theme: &Theme,
) -> Vec<u8> {
    let pw = layout.rect.w.round().max(1.0) as u32;
    let ph = layout.rect.h.round().max(1.0) as u32;
    let mut buf = vec![0u8; (pw as usize) * (ph as usize) * 4];
    let mut c = MiniCanvas {
        w: pw,
        h: ph,
        px: &mut buf,
    };
    let p = &theme.palette;
    let pad = 16.0_f32;
    let inner_w = pw as f32 - pad * 2.0;

    c.fill_rounded_rect(
        0.0,
        0.0,
        pw as f32,
        ph as f32,
        theme.radii.lg,
        with_alpha(p.card_bg, 252),
    );
    c.stroke_rounded_rect(
        0.0,
        0.0,
        pw as f32,
        ph as f32,
        theme.radii.lg,
        1.2,
        p.card_border,
    );

    let show_buttons = spec.network_rows.is_none() && spec.gpu_rows.is_none();
    let show_gpu = spec.gpu_available && show_buttons;
    let show_net = spec.network_available && show_buttons;
    if show_net {
        let r = network_button(layout);
        c.fill_rounded_rect(
            r.x,
            r.y,
            r.w,
            r.h,
            theme.radii.md,
            if hover == Some(SecurityPopoverHit::OpenNetworkMenu) {
                p.control_hover
            } else {
                p.control_bg
            },
        );
        c.draw_text(
            r.x + 10.0,
            r.y + 7.0,
            "Red",
            11.4,
            FontWeight::SemiBold,
            p.text_primary,
            r.x,
            r.x + r.w,
        );
    }
    if show_gpu {
        let r = layout.gpu_btn;
        let bg = if hover == Some(SecurityPopoverHit::OpenGpuMenu) {
            p.control_hover
        } else {
            p.ok_bg
        };
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, theme.radii.md, bg);
        let text = "Elegir GPU";
        let width = measure_text_weighted(text, 11.4, FontWeight::SemiBold);
        c.draw_text(
            r.x + (r.w - width) * 0.5,
            r.y + 7.0,
            text,
            11.4,
            FontWeight::SemiBold,
            p.ok_fg,
            r.x,
            r.x + r.w,
        );
    }
    // Cabecera: título + botón cerrar.
    c.draw_text(
        pad,
        14.0,
        if spec.network_rows.is_some() {
            "Red de esta pestaña"
        } else if spec.gpu_rows.is_some() {
            "Tarjeta gráfica del host"
        } else if show_gpu {
            "Seguridad"
        } else {
            "Seguridad de la pestaña"
        },
        13.2,
        FontWeight::SemiBold,
        p.text_primary,
        pad,
        if show_net {
            network_button(layout).x - 4.0
        } else if show_gpu {
            layout.gpu_btn.x - 4.0
        } else {
            layout.close_btn.x - 6.0
        },
    );
    let close_bg = if hover == Some(SecurityPopoverHit::Close) {
        with_alpha(p.danger_bg, 220)
    } else {
        p.control_bg
    };
    c.fill_rounded_rect(
        layout.close_btn.x,
        layout.close_btn.y,
        layout.close_btn.w,
        layout.close_btn.h,
        theme.radii.sm,
        close_bg,
    );
    c.draw_icon_close(
        layout.close_btn.x + 11.0,
        layout.close_btn.y + 11.0,
        3.4,
        if hover == Some(SecurityPopoverHit::Close) {
            p.danger_fg
        } else {
            p.text_secondary
        },
    );

    if let Some(rows) = spec.network_rows.as_ref().or(spec.gpu_rows.as_ref()) {
        c.draw_text(
            pad,
            35.0,
            if spec.network_rows.is_some() {
                "Actividad de red · Datos temporales"
            } else {
                "El cambio requiere reiniciar WasOS"
            },
            10.8,
            FontWeight::Regular,
            p.text_secondary,
            pad,
            pad + inner_w,
        );
        for (i, label) in rows.iter().take(6).enumerate() {
            let r = gpu_row(layout, i);
            let selected = label.starts_with("Actual · ");
            let bg = if hover == Some(SecurityPopoverHit::GpuRow(i))
                || hover == Some(SecurityPopoverHit::NetworkRow(i))
            {
                p.control_hover
            } else if selected {
                p.ok_bg
            } else {
                p.control_bg
            };
            c.fill_rounded_rect(r.x, r.y, r.w, r.h, theme.radii.md, bg);
            if let Some((name, stats)) = label.split_once('\n') {
                for (line, y, color) in [
                    (name, r.y + 3.0, p.text_primary),
                    (stats, r.y + 18.0, p.text_secondary),
                ] {
                    c.draw_text(
                        r.x + 9.0,
                        y,
                        &clip_text_with_ellipsis(line, 10.8, r.w - 18.0),
                        10.8,
                        FontWeight::Regular,
                        color,
                        r.x + 6.0,
                        r.x + r.w - 6.0,
                    );
                }
                continue;
            }
            c.draw_text(
                r.x + 9.0,
                r.y + (r.h - 11.4) * 0.5,
                &clip_text_with_ellipsis(label, 11.4, r.w - 18.0),
                11.4,
                FontWeight::SemiBold,
                if selected { p.ok_fg } else { p.text_primary },
                r.x + 6.0,
                r.x + r.w - 6.0,
            );
        }
        return buf;
    }

    // Caja de origen verificado + estado de conexión/hash.
    c.fill_rounded_rect(pad, 42.0, inner_w, 40.0, theme.radii.md, p.inset_bg);
    c.stroke_rounded_rect(
        pad,
        42.0,
        inner_w,
        40.0,
        theme.radii.md,
        1.0,
        p.inset_border,
    );
    let origin = clip_text_with_ellipsis(&spec.origin_display, 11.8, inner_w - 18.0);
    c.draw_text(
        pad + 9.0,
        48.0,
        &origin,
        11.8,
        FontWeight::SemiBold,
        p.text_primary,
        pad + 6.0,
        pad + inner_w - 6.0,
    );
    let meta = if spec.hash_short.is_empty() {
        spec.connection_label.clone()
    } else {
        format!("{} · SHA-256 {}", spec.connection_label, spec.hash_short)
    };
    let meta_clipped = clip_text_with_ellipsis(&meta, 10.2, inner_w - 18.0);
    c.draw_text(
        pad + 9.0,
        65.0,
        &meta_clipped,
        10.2,
        FontWeight::Regular,
        p.text_muted,
        pad + 6.0,
        pad + inner_w - 6.0,
    );

    // Etiqueta sección red + control segmentado.
    c.draw_text(
        pad,
        89.0,
        "Política de red",
        10.6,
        FontWeight::SemiBold,
        p.text_muted,
        pad,
        pad + inner_w,
    );
    for (mode, rect, label, active_bg, active_fg) in [
        (
            EgressMode::Standard,
            layout.egress_standard,
            "Internet",
            p.ok_bg,
            p.ok_fg,
        ),
        (
            EgressMode::LoopbackOnly,
            layout.egress_local,
            "Local",
            p.warn_bg,
            p.warn_fg,
        ),
        (
            EgressMode::Airgap,
            layout.egress_airgap,
            "Aislado",
            p.danger_bg,
            p.danger_fg,
        ),
    ] {
        let active = spec.egress_mode == mode;
        let hovered = hover == Some(SecurityPopoverHit::Egress(mode));
        let bg = if active {
            active_bg
        } else if hovered {
            p.control_hover
        } else {
            p.control_bg
        };
        let fg = if active { active_fg } else { p.text_secondary };
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, theme.radii.sm, bg);
        if !active {
            c.stroke_rounded_rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                theme.radii.sm,
                1.0,
                p.inset_border,
            );
        }
        let lw = measure_text_weighted(label, 10.8, FontWeight::SemiBold);
        c.draw_text(
            rect.x + (rect.w - lw) * 0.5,
            rect.y + (rect.h - 10.8) * 0.5,
            label,
            10.8,
            FontWeight::SemiBold,
            fg,
            rect.x + 2.0,
            rect.x + rect.w - 2.0,
        );
    }

    // Toggle segundo plano.
    let draw_toggle_row = |c: &mut MiniCanvas<'_>,
                           rect: RectF,
                           title: &str,
                           state_label: &str,
                           on: bool,
                           hovered: bool| {
        let bg = if hovered {
            p.control_hover
        } else {
            p.control_bg
        };
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, theme.radii.md, bg);
        c.stroke_rounded_rect(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            theme.radii.md,
            1.0,
            p.inset_border,
        );
        c.draw_text(
            rect.x + 10.0,
            rect.y + (rect.h - 11.4) * 0.5,
            title,
            11.4,
            FontWeight::Regular,
            p.text_primary,
            rect.x + 6.0,
            rect.x + rect.w - 78.0,
        );
        let pill_w = 64.0_f32;
        let pill_x = rect.x + rect.w - pill_w - 6.0;
        let pill_y = rect.y + 6.0;
        let pill_h = rect.h - 12.0;
        let pill_bg = if on { p.ok_bg } else { p.inset_bg };
        let pill_fg = if on { p.ok_fg } else { p.text_muted };
        c.fill_rounded_rect(pill_x, pill_y, pill_w, pill_h, theme.radii.sm, pill_bg);
        let sw = measure_text_weighted(state_label, 10.2, FontWeight::SemiBold);
        c.draw_text(
            pill_x + (pill_w - sw) * 0.5,
            pill_y + (pill_h - 10.2) * 0.5,
            state_label,
            10.2,
            FontWeight::SemiBold,
            pill_fg,
            pill_x + 2.0,
            pill_x + pill_w - 2.0,
        );
    };

    draw_toggle_row(
        &mut c,
        layout.bg_pin_btn,
        "Ejecución en segundo plano",
        if spec.background_pinned {
            "FONDO"
        } else {
            "PAUSA"
        },
        spec.background_pinned,
        hover == Some(SecurityPopoverHit::ToggleBackgroundPin),
    );

    // Resumen de permisos activos.
    c.fill_rounded_rect(pad, 194.0, inner_w, 44.0, theme.radii.md, p.inset_bg);
    c.stroke_rounded_rect(
        pad,
        194.0,
        inner_w,
        44.0,
        theme.radii.md,
        1.0,
        p.inset_border,
    );
    let ports_text = if spec.local_ports.is_empty() {
        "Puertos locales: ninguno".to_owned()
    } else {
        let joined: Vec<String> = spec.local_ports.iter().map(|pt| pt.to_string()).collect();
        format!("127.0.0.1: {}", joined.join(", "))
    };
    let fs_text = format!("Permisos de archivo/carpeta activos: {}", spec.fs_grants);
    c.draw_text(
        pad + 10.0,
        201.0,
        &clip_text_with_ellipsis(&ports_text, 10.8, inner_w - 20.0),
        10.8,
        FontWeight::Regular,
        p.text_secondary,
        pad + 6.0,
        pad + inner_w - 6.0,
    );
    c.draw_text(
        pad + 10.0,
        218.0,
        &clip_text_with_ellipsis(&fs_text, 10.8, inner_w - 20.0),
        10.8,
        FontWeight::Regular,
        p.text_muted,
        pad + 6.0,
        pad + inner_w - 6.0,
    );

    draw_toggle_row(
        &mut c,
        layout.wasi_lite_btn,
        "Perfil wasi-lite (requiere R)",
        if spec.wasi_lite_enabled {
            "ACTIVO"
        } else {
            "OFF"
        },
        spec.wasi_lite_enabled,
        hover == Some(SecurityPopoverHit::ToggleWasiLite),
    );

    let compute_vram_bytes = if spec.compute_gpu_vram_bytes > 0 {
        spec.compute_gpu_vram_bytes
    } else {
        wasos_protocol::GPU_COMPUTE_MAX_SESSION_VRAM_BYTES as u64
    };
    let compute_label = format_compute_vram_label(compute_vram_bytes);
    draw_toggle_row(
        &mut c,
        layout.compute_gpu_btn,
        &compute_label,
        if spec.compute_gpu_enabled {
            "ACTIVO"
        } else {
            "OFF"
        },
        spec.compute_gpu_enabled,
        hover == Some(SecurityPopoverHit::ToggleComputeGpu),
    );

    // Resumen de recursos de la pestaña y caché en disco del origen.
    let fmt_bytes = |bytes: u64| -> String {
        if bytes >= 1024 * 1024 {
            format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
        } else if bytes >= 1024 {
            format!("{:.0} KiB", bytes as f64 / 1024.0)
        } else {
            format!("{bytes} B")
        }
    };
    c.fill_rounded_rect(pad, 330.0, inner_w, 44.0, theme.radii.md, p.inset_bg);
    c.stroke_rounded_rect(
        pad,
        330.0,
        inner_w,
        44.0,
        theme.radii.md,
        1.0,
        p.inset_border,
    );
    let ram_text = if spec.tab_ram_used_bytes > 0 {
        format!(
            "Memoria Wasm: {} / {}  ·  VRAM: {}",
            fmt_bytes(spec.tab_ram_used_bytes),
            fmt_bytes(spec.tab_ram_bytes),
            fmt_bytes(spec.tab_vram_bytes)
        )
    } else {
        format!(
            "Cuota Wasm: {}  ·  VRAM: {}",
            fmt_bytes(spec.tab_ram_bytes),
            fmt_bytes(spec.tab_vram_bytes)
        )
    };
    let cache_text = if spec.block_cache_enabled {
        format!("Caché de origen: {}", fmt_bytes(spec.origin_cache_bytes))
    } else {
        "Caché de origen: desactivada".to_owned()
    };
    c.draw_text(
        pad + 10.0,
        337.0,
        &clip_text_with_ellipsis(&ram_text, 10.6, inner_w - 20.0),
        10.6,
        FontWeight::SemiBold,
        p.text_primary,
        pad + 6.0,
        pad + inner_w - 6.0,
    );
    c.draw_text(
        pad + 10.0,
        354.0,
        &clip_text_with_ellipsis(&cache_text, 10.6, inner_w - 20.0),
        10.6,
        FontWeight::Regular,
        if spec.block_cache_enabled && spec.origin_cache_bytes > 0 {
            p.ok_fg
        } else {
            p.text_muted
        },
        pad + 6.0,
        pad + inner_w - 6.0,
    );

    // Botones discretos al pie: purgar AOT y purgar caché de bloques del origen.
    let draw_danger_btn =
        |c: &mut MiniCanvas<'_>, pb: RectF, label: &str, enabled: bool, hovered: bool| {
            let bg = if hovered && enabled {
                p.danger_bg
            } else {
                with_alpha(p.danger_bg, 46)
            };
            let fg = if hovered && enabled {
                p.danger_fg
            } else {
                p.danger_soft
            };
            c.fill_rounded_rect(pb.x, pb.y, pb.w, pb.h, theme.radii.md, bg);
            c.stroke_rounded_rect(
                pb.x,
                pb.y,
                pb.w,
                pb.h,
                theme.radii.md,
                1.0,
                with_alpha(p.danger_border, 180),
            );
            let tw = measure_text_weighted(label, 10.6, FontWeight::SemiBold);
            c.draw_text(
                pb.x + (pb.w - tw) * 0.5,
                pb.y + (pb.h - 10.6) * 0.5,
                label,
                10.6,
                FontWeight::SemiBold,
                if enabled { fg } else { p.text_disabled },
                pb.x + 4.0,
                pb.x + pb.w - 4.0,
            );
        };
    draw_danger_btn(
        &mut c,
        layout.purge_aot_btn,
        if spec.aot_cache_enabled {
            "Purgar AOT…"
        } else {
            "AOT off"
        },
        spec.aot_cache_enabled,
        hover == Some(SecurityPopoverHit::PurgeAot),
    );
    draw_danger_btn(
        &mut c,
        layout.purge_origin_cache_btn,
        if spec.block_cache_enabled {
            "Purgar caché"
        } else {
            "Caché off"
        },
        spec.block_cache_enabled,
        hover == Some(SecurityPopoverHit::PurgeOriginCache),
    );

    buf
}

pub fn format_compute_vram_bytes(bytes: u64) -> String {
    const GIB: f64 = (1024u64 * 1024 * 1024) as f64;
    let gib = bytes as f64 / GIB;
    if gib >= 10.0 || (gib - gib.round()).abs() < 0.05 {
        format!("{} GiB", gib.round() as u64)
    } else {
        format!("{gib:.1} GiB")
    }
}

fn format_compute_vram_label(bytes: u64) -> String {
    format!("Perfil GPU Compute ({})", format_compute_vram_bytes(bytes))
}

pub fn render_security_popover_rgba_default(
    layout: &SecurityPopoverLayout,
    spec: &SecurityPopoverSpec,
    hover: Option<SecurityPopoverHit>,
) -> Vec<u8> {
    render_security_popover_rgba(layout, spec, hover, &DARK_THEME)
}
