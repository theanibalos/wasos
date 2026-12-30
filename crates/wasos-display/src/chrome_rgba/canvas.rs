use crate::font::{FontWeight, draw_text_weighted_aa};
use std::f32::consts::PI;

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

pub(crate) struct Canvas<'a> {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) px: &'a mut [u8],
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

    pub(crate) fn fill_rect(&mut self, x: i32, y: i32, rw: i32, rh: i32, col: [u8; 4]) {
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

    pub(crate) fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        rw: f32,
        rh: f32,
        r: f32,
        col: [u8; 4],
    ) {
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
    pub(crate) fn stroke_rounded_rect(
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

    pub(crate) fn draw_icon_arrow_left(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx + r * 0.45, cy - r, cx - r * 0.45, cy, 1.6, col);
        self.draw_line_aa(cx - r * 0.45, cy, cx + r * 0.45, cy + r, 1.6, col);
    }

    pub(crate) fn draw_icon_arrow_right(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r * 0.45, cy - r, cx + r * 0.45, cy, 1.6, col);
        self.draw_line_aa(cx + r * 0.45, cy, cx - r * 0.45, cy + r, 1.6, col);
    }

    pub(crate) fn draw_icon_reload(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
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

    pub(crate) fn draw_icon_plus(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r, cy, cx + r, cy, 1.6, col);
        self.draw_line_aa(cx, cy - r, cx, cy + r, 1.6, col);
    }

    pub(crate) fn draw_icon_close(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
        self.draw_line_aa(cx - r, cy - r, cx + r, cy + r, 1.5, col);
        self.draw_line_aa(cx + r, cy - r, cx - r, cy + r, 1.5, col);
    }

    /// Icono de mundo/globo para modo de red abierto (Internet).
    pub(crate) fn draw_icon_globe(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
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
    pub(crate) fn draw_icon_house(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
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
    pub(crate) fn draw_icon_pushpin(&mut self, cx: f32, cy: f32, pinned: bool, col: [u8; 4]) {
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

    pub(crate) fn draw_icon_lock(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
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

    pub(crate) fn draw_icon_file(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
        self.stroke_rounded_rect(cx - 3.6, cy - 4.6, 7.2, 9.2, 1.2, 1.2, col);
        self.draw_line_aa(cx - 1.8, cy - 1.2, cx + 1.8, cy - 1.2, 1.0, col);
        self.draw_line_aa(cx - 1.8, cy + 1.4, cx + 1.8, cy + 1.4, 1.0, col);
    }

    pub(crate) fn draw_icon_pin_dot(&mut self, cx: f32, cy: f32, active: bool, col: [u8; 4]) {
        if active {
            self.fill_rounded_rect(cx - 3.2, cy - 3.2, 6.4, 6.4, 3.2, col);
        } else {
            self.fill_rounded_rect(cx - 2.6, cy - 3.2, 1.8, 6.4, 0.7, col);
            self.fill_rounded_rect(cx + 0.8, cy - 3.2, 1.8, 6.4, 0.7, col);
        }
    }

    pub(crate) fn draw_icon_muted(&mut self, cx: f32, cy: f32, col: [u8; 4]) {
        self.fill_rounded_rect(cx - 3.2, cy - 1.6, 2.6, 3.2, 0.6, col);
        self.draw_line_aa(cx - 0.6, cy - 1.6, cx + 1.4, cy - 3.2, 1.15, col);
        self.draw_line_aa(cx - 0.6, cy + 1.6, cx + 1.4, cy + 3.2, 1.15, col);
        self.draw_line_aa(cx + 1.4, cy - 3.2, cx + 1.4, cy + 3.2, 1.15, col);
        self.draw_line_aa(cx - 3.6, cy + 3.4, cx + 3.6, cy - 3.4, 1.25, col);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_text(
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
    pub(crate) fn draw_text_w(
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
