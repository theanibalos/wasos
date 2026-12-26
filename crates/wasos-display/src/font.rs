//! Rasterizador tipográfico vectorial proporcional con antialiasing por SDF (0 deps, 0 `unsafe`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;

#[derive(Clone, Copy)]
enum Stroke {
    Line(f32, f32, f32, f32),
    /// Arco elíptico: centro `(cx, cy)`, radios `(rx, ry)`, ángulos en grados `(start, end)`.
    Arc(f32, f32, f32, f32, f32, f32),
}

const fn ln(x0: f32, y0: f32, x1: f32, y1: f32) -> Stroke {
    Stroke::Line(x0, y0, x1, y1)
}

const fn arc(cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32) -> Stroke {
    Stroke::Arc(cx, cy, rx, ry, a0, a1)
}

struct CachedGlyph {
    w: usize,
    h: usize,
    off_x: i32,
    off_y: i32,
    alpha: Vec<u8>,
}

thread_local! {
    static GLYPH_CACHE: RefCell<HashMap<(char, u16), CachedGlyph>> = RefCell::new(HashMap::new());
}

fn dist_to_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let wx = px - x0;
    let wy = py - y0;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        return (wx * wx + wy * wy).sqrt();
    }
    let t = ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0);
    let dx = px - (x0 + t * vx);
    let dy = py - (y0 + t * vy);
    (dx * dx + dy * dy).sqrt()
}

fn char_advance_norm(ch: char) -> f32 {
    match ch {
        ' ' => 0.30,
        'i' | 'l' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '¡' | '·' => 0.28,
        'I' | 'j' | 't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '{' | '}' => 0.36,
        '-' | '_' | '/' | '\\' | '`' | '^' | '"' | '¿' => 0.42,
        'm' | 'w' | 'M' | 'W' | '@' | '%' | '—' => 0.74,
        'A'..='Z' | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú' | 'Ñ' | 'Ü' | '&' | '#' | '$' => 0.62,
        '0'..='9' | '+' | '=' | '<' | '>' | '?' | '~' | '×' => 0.54,
        '…' => 0.68,
        _ => 0.52,
    }
}

/// Ancho de avance en píxeles de un carácter al tamaño indicado.
pub fn char_advance(ch: char, size_px: f32) -> f32 {
    let s = size_px.clamp(6.0, 64.0);
    char_advance_norm(ch) * s
}

/// Ancho total en píxeles de `text` al tamaño `size_px`.
pub fn measure_text(text: &str, size_px: f32) -> f32 {
    text.chars().map(|ch| char_advance(ch, size_px)).sum()
}

/// Devuelve el índice de carácter (en `chars()`) más cercano a `rel_x`.
pub fn hit_test_text_char(text: &str, size_px: f32, rel_x: f32) -> usize {
    if rel_x <= 0.0 {
        return 0;
    }
    let mut x = 0.0_f32;
    for (idx, ch) in text.chars().enumerate() {
        let adv = char_advance(ch, size_px);
        if rel_x < x + adv * 0.5 {
            return idx;
        }
        x += adv;
    }
    text.chars().count()
}

fn glyph_strokes(ch: char) -> (Vec<Stroke>, f32) {
    // Coordenadas normalizadas: x in [0.0..adv], y in [0.0..1.0] (baseline = 0.78, cap = 0.14, x-height = 0.34).
    let mut s = Vec::with_capacity(8);
    let adv = char_advance_norm(ch);
    let cx = adv * 0.5;
    let l = 0.09_f32;
    let r = (adv - 0.09).max(l + 0.04);

    match ch {
        ' ' => {}
        '!' | '¡' => {
            if ch == '!' {
                s.push(ln(cx, 0.14, cx, 0.58));
                s.push(ln(cx, 0.76, cx, 0.78));
            } else {
                s.push(ln(cx, 0.16, cx, 0.18));
                s.push(ln(cx, 0.34, cx, 0.80));
            }
        }
        '"' => {
            s.push(ln(cx - 0.07, 0.14, cx - 0.07, 0.30));
            s.push(ln(cx + 0.07, 0.14, cx + 0.07, 0.30));
        }
        '\'' => {
            s.push(ln(cx, 0.14, cx, 0.30));
        }
        '#' => {
            s.push(ln(l + 0.08, 0.16, l + 0.02, 0.78));
            s.push(ln(r - 0.02, 0.16, r - 0.08, 0.78));
            s.push(ln(l, 0.36, r, 0.36));
            s.push(ln(l - 0.02, 0.58, r - 0.02, 0.58));
        }
        '$' => {
            s.push(ln(cx, 0.08, cx, 0.84));
            s.push(arc(cx, 0.31, 0.16, 0.15, 330.0, 90.0));
            s.push(arc(cx, 0.61, 0.16, 0.15, -90.0, 150.0));
        }
        '%' => {
            s.push(arc(l + 0.10, 0.25, 0.08, 0.09, 0.0, 360.0));
            s.push(arc(r - 0.10, 0.67, 0.08, 0.09, 0.0, 360.0));
            s.push(ln(r - 0.04, 0.16, l + 0.04, 0.78));
        }
        '&' => {
            s.push(arc(cx - 0.02, 0.28, 0.12, 0.13, 0.0, 360.0));
            s.push(arc(cx - 0.02, 0.61, 0.15, 0.16, 30.0, 270.0));
            s.push(ln(l + 0.06, 0.44, r, 0.78));
        }
        '(' => {
            s.push(arc(cx + 0.14, 0.48, 0.18, 0.36, 130.0, 230.0));
        }
        ')' => {
            s.push(arc(cx - 0.14, 0.48, 0.18, 0.36, -50.0, 50.0));
        }
        '*' => {
            s.push(ln(cx, 0.18, cx, 0.46));
            s.push(ln(cx - 0.12, 0.25, cx + 0.12, 0.39));
            s.push(ln(cx + 0.12, 0.25, cx - 0.12, 0.39));
        }
        '+' => {
            s.push(ln(cx, 0.30, cx, 0.66));
            s.push(ln(l + 0.01, 0.48, r - 0.01, 0.48));
        }
        ',' => {
            s.push(ln(cx + 0.01, 0.72, cx - 0.03, 0.88));
        }
        '-' => {
            s.push(ln(l + 0.02, 0.48, r - 0.02, 0.48));
        }
        '—' => {
            s.push(ln(0.04, 0.48, adv - 0.04, 0.48));
        }
        '.' | '·' => {
            let y = if ch == '.' { 0.76 } else { 0.48 };
            s.push(ln(cx, y, cx, y + 0.015));
        }
        '…' => {
            for ox in [0.14, 0.34, 0.54] {
                s.push(ln(ox, 0.76, ox, 0.775));
            }
        }
        '/' => {
            s.push(ln(r - 0.02, 0.12, l + 0.02, 0.84));
        }
        '\\' => {
            s.push(ln(l + 0.02, 0.12, r - 0.02, 0.84));
        }
        ':' => {
            s.push(ln(cx, 0.40, cx, 0.415));
            s.push(ln(cx, 0.76, cx, 0.775));
        }
        ';' => {
            s.push(ln(cx, 0.40, cx, 0.415));
            s.push(ln(cx + 0.01, 0.72, cx - 0.03, 0.88));
        }
        '<' => {
            s.push(ln(r - 0.04, 0.28, l + 0.04, 0.48));
            s.push(ln(l + 0.04, 0.48, r - 0.04, 0.68));
        }
        '>' => {
            s.push(ln(l + 0.04, 0.28, r - 0.04, 0.48));
            s.push(ln(r - 0.04, 0.48, l + 0.04, 0.68));
        }
        '=' => {
            s.push(ln(l + 0.02, 0.40, r - 0.02, 0.40));
            s.push(ln(l + 0.02, 0.56, r - 0.02, 0.56));
        }
        '?' => {
            s.push(arc(cx, 0.29, 0.14, 0.14, 195.0, 380.0));
            s.push(ln(cx + 0.13, 0.34, cx, 0.52));
            s.push(ln(cx, 0.52, cx, 0.60));
            s.push(ln(cx, 0.76, cx, 0.775));
        }
        '¿' => {
            s.push(ln(cx, 0.16, cx, 0.175));
            s.push(ln(cx, 0.34, cx, 0.42));
            s.push(arc(cx, 0.64, 0.14, 0.14, 15.0, 200.0));
        }
        '@' => {
            s.push(arc(cx, 0.48, 0.12, 0.13, 0.0, 360.0));
            s.push(arc(cx, 0.48, 0.26, 0.30, 30.0, 330.0));
            s.push(ln(cx + 0.12, 0.36, cx + 0.12, 0.60));
        }
        '[' => {
            s.push(ln(cx + 0.06, 0.12, cx - 0.05, 0.12));
            s.push(ln(cx - 0.05, 0.12, cx - 0.05, 0.84));
            s.push(ln(cx - 0.05, 0.84, cx + 0.06, 0.84));
        }
        ']' => {
            s.push(ln(cx - 0.06, 0.12, cx + 0.05, 0.12));
            s.push(ln(cx + 0.05, 0.12, cx + 0.05, 0.84));
            s.push(ln(cx + 0.05, 0.84, cx - 0.06, 0.84));
        }
        '{' => {
            s.push(ln(cx + 0.06, 0.12, cx, 0.18));
            s.push(ln(cx, 0.18, cx, 0.42));
            s.push(ln(cx, 0.42, cx - 0.06, 0.48));
            s.push(ln(cx - 0.06, 0.48, cx, 0.54));
            s.push(ln(cx, 0.54, cx, 0.78));
            s.push(ln(cx, 0.78, cx + 0.06, 0.84));
        }
        '}' => {
            s.push(ln(cx - 0.06, 0.12, cx, 0.18));
            s.push(ln(cx, 0.18, cx, 0.42));
            s.push(ln(cx, 0.42, cx + 0.06, 0.48));
            s.push(ln(cx + 0.06, 0.48, cx, 0.54));
            s.push(ln(cx, 0.54, cx, 0.78));
            s.push(ln(cx, 0.78, cx - 0.06, 0.84));
        }
        '^' => {
            s.push(ln(l + 0.04, 0.34, cx, 0.16));
            s.push(ln(cx, 0.16, r - 0.04, 0.34));
        }
        '_' => {
            s.push(ln(0.03, 0.84, adv - 0.03, 0.84));
        }
        '`' => {
            s.push(ln(cx - 0.04, 0.14, cx + 0.04, 0.26));
        }
        '|' => {
            s.push(ln(cx, 0.10, cx, 0.86));
        }
        '~' => {
            s.push(arc(cx - 0.08, 0.49, 0.08, 0.06, 180.0, 360.0));
            s.push(arc(cx + 0.08, 0.49, 0.08, 0.06, 0.0, 180.0));
        }
        '×' => {
            s.push(ln(l + 0.04, 0.32, r - 0.04, 0.66));
            s.push(ln(r - 0.04, 0.32, l + 0.04, 0.66));
        }
        '0' => {
            s.push(arc(cx, 0.46, 0.17, 0.32, 0.0, 360.0));
        }
        '1' => {
            s.push(ln(cx - 0.10, 0.26, cx + 0.02, 0.14));
            s.push(ln(cx + 0.02, 0.14, cx + 0.02, 0.78));
            s.push(ln(cx - 0.12, 0.78, cx + 0.14, 0.78));
        }
        '2' => {
            s.push(arc(cx, 0.30, 0.16, 0.16, 195.0, 390.0));
            s.push(ln(cx + 0.14, 0.38, l + 0.02, 0.78));
            s.push(ln(l + 0.02, 0.78, r, 0.78));
        }
        '3' => {
            s.push(arc(cx - 0.01, 0.30, 0.15, 0.15, 200.0, 450.0));
            s.push(arc(cx - 0.01, 0.61, 0.16, 0.17, -90.0, 165.0));
        }
        '4' => {
            s.push(ln(r - 0.05, 0.78, r - 0.05, 0.14));
            s.push(ln(r - 0.05, 0.14, l, 0.58));
            s.push(ln(l, 0.58, r + 0.01, 0.58));
        }
        '5' => {
            s.push(ln(r - 0.02, 0.14, l + 0.03, 0.14));
            s.push(ln(l + 0.03, 0.14, l + 0.02, 0.44));
            s.push(arc(cx, 0.59, 0.17, 0.19, -125.0, 165.0));
        }
        '6' => {
            s.push(arc(cx + 0.01, 0.46, 0.17, 0.32, 110.0, 315.0));
            s.push(arc(cx, 0.59, 0.16, 0.19, 0.0, 360.0));
        }
        '7' => {
            s.push(ln(l, 0.14, r, 0.14));
            s.push(ln(r, 0.14, cx - 0.04, 0.78));
        }
        '8' => {
            s.push(arc(cx, 0.30, 0.14, 0.15, 0.0, 360.0));
            s.push(arc(cx, 0.61, 0.16, 0.17, 0.0, 360.0));
        }
        '9' => {
            s.push(arc(cx, 0.33, 0.16, 0.19, 0.0, 360.0));
            s.push(arc(cx - 0.01, 0.46, 0.17, 0.32, -70.0, 135.0));
        }
        'A' | 'Á' => {
            s.push(ln(l, 0.78, cx, 0.14));
            s.push(ln(cx, 0.14, r, 0.78));
            s.push(ln(l + 0.08, 0.56, r - 0.08, 0.56));
            if ch == 'Á' {
                s.push(ln(cx - 0.02, 0.08, cx + 0.09, -0.02));
            }
        }
        'B' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, cx + 0.04, 0.14));
            s.push(arc(cx + 0.04, 0.30, 0.14, 0.16, -90.0, 90.0));
            s.push(ln(l, 0.46, cx + 0.06, 0.46));
            s.push(arc(cx + 0.06, 0.62, 0.16, 0.16, -90.0, 90.0));
            s.push(ln(l, 0.78, cx + 0.06, 0.78));
        }
        'C' => {
            s.push(arc(cx + 0.02, 0.46, 0.21, 0.32, 42.0, 318.0));
        }
        'D' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, cx - 0.02, 0.14));
            s.push(ln(l, 0.78, cx - 0.02, 0.78));
            s.push(arc(cx - 0.02, 0.46, 0.22, 0.32, -90.0, 90.0));
        }
        'E' | 'É' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, r - 0.02, 0.14));
            s.push(ln(l, 0.46, r - 0.08, 0.46));
            s.push(ln(l, 0.78, r - 0.02, 0.78));
            if ch == 'É' {
                s.push(ln(cx - 0.02, 0.08, cx + 0.09, -0.02));
            }
        }
        'F' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, r - 0.02, 0.14));
            s.push(ln(l, 0.46, r - 0.08, 0.46));
        }
        'G' => {
            s.push(arc(cx + 0.02, 0.46, 0.21, 0.32, 40.0, 360.0));
            s.push(ln(cx + 0.04, 0.48, r, 0.48));
            s.push(ln(r, 0.48, r, 0.76));
        }
        'H' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(r, 0.14, r, 0.78));
            s.push(ln(l, 0.46, r, 0.46));
        }
        'I' | 'Í' => {
            s.push(ln(cx, 0.14, cx, 0.78));
            if ch == 'Í' {
                s.push(ln(cx - 0.02, 0.08, cx + 0.08, -0.02));
            }
        }
        'J' => {
            s.push(ln(r - 0.02, 0.14, r - 0.02, 0.62));
            s.push(arc(cx - 0.02, 0.62, 0.10, 0.16, 0.0, 170.0));
        }
        'K' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(r, 0.14, l + 0.02, 0.48));
            s.push(ln(l + 0.10, 0.40, r, 0.78));
        }
        'L' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.78, r - 0.02, 0.78));
        }
        'M' => {
            s.push(ln(l, 0.78, l, 0.14));
            s.push(ln(l, 0.14, cx, 0.56));
            s.push(ln(cx, 0.56, r, 0.14));
            s.push(ln(r, 0.14, r, 0.78));
        }
        'N' | 'Ñ' => {
            s.push(ln(l, 0.78, l, 0.14));
            s.push(ln(l, 0.14, r, 0.78));
            s.push(ln(r, 0.78, r, 0.14));
            if ch == 'Ñ' {
                s.push(arc(cx - 0.07, 0.04, 0.07, 0.04, 180.0, 360.0));
                s.push(arc(cx + 0.07, 0.04, 0.07, 0.04, 0.0, 180.0));
            }
        }
        'O' | 'Ó' => {
            s.push(arc(cx, 0.46, 0.21, 0.32, 0.0, 360.0));
            if ch == 'Ó' {
                s.push(ln(cx - 0.02, 0.08, cx + 0.09, -0.02));
            }
        }
        'P' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, cx + 0.04, 0.14));
            s.push(arc(cx + 0.04, 0.31, 0.15, 0.17, -90.0, 90.0));
            s.push(ln(l, 0.48, cx + 0.04, 0.48));
        }
        'Q' => {
            s.push(arc(cx, 0.46, 0.21, 0.32, 0.0, 360.0));
            s.push(ln(cx + 0.04, 0.60, r, 0.82));
        }
        'R' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(l, 0.14, cx + 0.04, 0.14));
            s.push(arc(cx + 0.04, 0.31, 0.15, 0.17, -90.0, 90.0));
            s.push(ln(l, 0.48, cx + 0.04, 0.48));
            s.push(ln(cx + 0.02, 0.48, r, 0.78));
        }
        'S' => {
            s.push(arc(cx, 0.30, 0.17, 0.16, 320.0, 90.0));
            s.push(arc(cx, 0.62, 0.18, 0.16, -90.0, 140.0));
        }
        'T' => {
            s.push(ln(l - 0.02, 0.14, r + 0.02, 0.14));
            s.push(ln(cx, 0.14, cx, 0.78));
        }
        'U' | 'Ú' | 'Ü' => {
            s.push(ln(l, 0.14, l, 0.56));
            s.push(ln(r, 0.14, r, 0.56));
            s.push(arc(cx, 0.56, (r - l) * 0.5, 0.22, 0.0, 180.0));
            if ch == 'Ú' {
                s.push(ln(cx - 0.02, 0.08, cx + 0.09, -0.02));
            } else if ch == 'Ü' {
                s.push(ln(cx - 0.08, 0.04, cx - 0.08, 0.06));
                s.push(ln(cx + 0.08, 0.04, cx + 0.08, 0.06));
            }
        }
        'V' => {
            s.push(ln(l, 0.14, cx, 0.78));
            s.push(ln(cx, 0.78, r, 0.14));
        }
        'W' => {
            s.push(ln(l, 0.14, l + 0.12, 0.78));
            s.push(ln(l + 0.12, 0.78, cx, 0.38));
            s.push(ln(cx, 0.38, r - 0.12, 0.78));
            s.push(ln(r - 0.12, 0.78, r, 0.14));
        }
        'X' => {
            s.push(ln(l, 0.14, r, 0.78));
            s.push(ln(r, 0.14, l, 0.78));
        }
        'Y' => {
            s.push(ln(l, 0.14, cx, 0.48));
            s.push(ln(r, 0.14, cx, 0.48));
            s.push(ln(cx, 0.48, cx, 0.78));
        }
        'Z' => {
            s.push(ln(l, 0.14, r, 0.14));
            s.push(ln(r, 0.14, l, 0.78));
            s.push(ln(l, 0.78, r, 0.78));
        }
        'a' | 'á' => {
            s.push(arc(cx, 0.45, 0.14, 0.11, 200.0, 360.0));
            s.push(ln(r, 0.45, r, 0.78));
            s.push(arc(cx, 0.65, 0.15, 0.13, 0.0, 360.0));
            if ch == 'á' {
                s.push(ln(cx - 0.02, 0.24, cx + 0.09, 0.13));
            }
        }
        'b' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(arc(cx + 0.01, 0.56, 0.16, 0.22, 0.0, 360.0));
        }
        'c' => {
            s.push(arc(cx + 0.02, 0.56, 0.16, 0.22, 42.0, 318.0));
        }
        'd' => {
            s.push(ln(r, 0.14, r, 0.78));
            s.push(arc(cx - 0.01, 0.56, 0.16, 0.22, 0.0, 360.0));
        }
        'e' | 'é' => {
            s.push(ln(l + 0.01, 0.55, r - 0.01, 0.55));
            s.push(arc(cx, 0.56, 0.16, 0.22, 35.0, 360.0));
            if ch == 'é' {
                s.push(ln(cx - 0.02, 0.24, cx + 0.09, 0.13));
            }
        }
        'f' => {
            s.push(arc(cx + 0.07, 0.26, 0.09, 0.12, 180.0, 325.0));
            s.push(ln(cx - 0.02, 0.26, cx - 0.02, 0.78));
            s.push(ln(l, 0.36, r, 0.36));
        }
        'g' => {
            s.push(arc(cx - 0.01, 0.55, 0.15, 0.20, 0.0, 360.0));
            s.push(ln(r, 0.35, r, 0.80));
            s.push(arc(cx, 0.80, 0.15, 0.14, 0.0, 160.0));
        }
        'h' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(arc(cx, 0.48, 0.16, 0.14, 180.0, 360.0));
            s.push(ln(r, 0.48, r, 0.78));
        }
        'i' | 'í' => {
            s.push(ln(cx, 0.36, cx, 0.78));
            if ch == 'i' {
                s.push(ln(cx, 0.19, cx, 0.21));
            } else {
                s.push(ln(cx - 0.02, 0.24, cx + 0.08, 0.13));
            }
        }
        'j' => {
            s.push(ln(cx + 0.04, 0.36, cx + 0.04, 0.80));
            s.push(arc(cx - 0.04, 0.80, 0.08, 0.12, 0.0, 150.0));
            s.push(ln(cx + 0.04, 0.19, cx + 0.04, 0.21));
        }
        'k' => {
            s.push(ln(l, 0.14, l, 0.78));
            s.push(ln(r, 0.36, l + 0.03, 0.58));
            s.push(ln(l + 0.10, 0.52, r, 0.78));
        }
        'l' => {
            s.push(ln(cx, 0.14, cx, 0.78));
        }
        'm' => {
            let m = cx;
            s.push(ln(l, 0.35, l, 0.78));
            s.push(arc((l + m) * 0.5, 0.48, (m - l) * 0.5, 0.13, 180.0, 360.0));
            s.push(ln(m, 0.48, m, 0.78));
            s.push(arc((m + r) * 0.5, 0.48, (r - m) * 0.5, 0.13, 180.0, 360.0));
            s.push(ln(r, 0.48, r, 0.78));
        }
        'n' | 'ñ' => {
            s.push(ln(l, 0.35, l, 0.78));
            s.push(arc(cx, 0.48, (r - l) * 0.5, 0.14, 180.0, 360.0));
            s.push(ln(r, 0.48, r, 0.78));
            if ch == 'ñ' {
                s.push(arc(cx - 0.06, 0.22, 0.06, 0.035, 180.0, 360.0));
                s.push(arc(cx + 0.06, 0.22, 0.06, 0.035, 0.0, 180.0));
            }
        }
        'o' | 'ó' => {
            s.push(arc(cx, 0.56, 0.16, 0.22, 0.0, 360.0));
            if ch == 'ó' {
                s.push(ln(cx - 0.02, 0.24, cx + 0.09, 0.13));
            }
        }
        'p' => {
            s.push(ln(l, 0.35, l, 0.94));
            s.push(arc(cx + 0.01, 0.56, 0.16, 0.22, 0.0, 360.0));
        }
        'q' => {
            s.push(ln(r, 0.35, r, 0.94));
            s.push(arc(cx - 0.01, 0.56, 0.16, 0.22, 0.0, 360.0));
        }
        'r' => {
            s.push(ln(l + 0.02, 0.35, l + 0.02, 0.78));
            s.push(arc(cx + 0.06, 0.48, 0.12, 0.13, 180.0, 315.0));
        }
        's' => {
            s.push(arc(cx, 0.45, 0.14, 0.11, 320.0, 90.0));
            s.push(arc(cx, 0.67, 0.15, 0.11, -90.0, 140.0));
        }
        't' => {
            s.push(ln(cx, 0.20, cx, 0.68));
            s.push(arc(cx + 0.07, 0.68, 0.07, 0.10, 90.0, 180.0));
            s.push(ln(l, 0.36, r, 0.36));
        }
        'u' | 'ú' | 'ü' => {
            s.push(ln(l, 0.35, l, 0.64));
            s.push(ln(r, 0.35, r, 0.78));
            s.push(arc(cx, 0.64, (r - l) * 0.5, 0.14, 0.0, 180.0));
            if ch == 'ú' {
                s.push(ln(cx - 0.02, 0.24, cx + 0.09, 0.13));
            } else if ch == 'ü' {
                s.push(ln(cx - 0.07, 0.22, cx - 0.07, 0.24));
                s.push(ln(cx + 0.07, 0.22, cx + 0.07, 0.24));
            }
        }
        'v' => {
            s.push(ln(l, 0.35, cx, 0.78));
            s.push(ln(cx, 0.78, r, 0.35));
        }
        'w' => {
            s.push(ln(l, 0.35, l + 0.12, 0.78));
            s.push(ln(l + 0.12, 0.78, cx, 0.48));
            s.push(ln(cx, 0.48, r - 0.12, 0.78));
            s.push(ln(r - 0.12, 0.78, r, 0.35));
        }
        'x' => {
            s.push(ln(l, 0.35, r, 0.78));
            s.push(ln(r, 0.35, l, 0.78));
        }
        'y' => {
            s.push(ln(l, 0.35, cx, 0.76));
            s.push(ln(r, 0.35, cx - 0.05, 0.94));
        }
        'z' => {
            s.push(ln(l, 0.35, r, 0.35));
            s.push(ln(r, 0.35, l, 0.78));
            s.push(ln(l, 0.78, r, 0.78));
        }
        _ => {
            s.push(ln(l, 0.22, r, 0.22));
            s.push(ln(r, 0.22, r, 0.76));
            s.push(ln(r, 0.76, l, 0.76));
            s.push(ln(l, 0.76, l, 0.22));
        }
    }

    (s, adv)
}

fn flatten_strokes(strokes: &[Stroke]) -> Vec<(f32, f32, f32, f32)> {
    let mut segs = Vec::with_capacity(strokes.len() * 6);
    for st in strokes {
        match *st {
            Stroke::Line(x0, y0, x1, y1) => segs.push((x0, y0, x1, y1)),
            Stroke::Arc(cx, cy, rx, ry, a0, a1) => {
                let sweep = a1 - a0;
                let steps = ((sweep.abs() / 22.0).ceil() as usize).clamp(4, 20);
                let mut px = cx + rx * (a0 * PI / 180.0).cos();
                let mut py = cy + ry * (a0 * PI / 180.0).sin();
                for i in 1..=steps {
                    let ang = (a0 + sweep * (i as f32 / steps as f32)) * PI / 180.0;
                    let nx = cx + rx * ang.cos();
                    let ny = cy + ry * ang.sin();
                    segs.push((px, py, nx, ny));
                    px = nx;
                    py = ny;
                }
            }
        }
    }
    segs
}

fn rasterize_glyph(ch: char, size_px: f32) -> CachedGlyph {
    let (strokes, adv_norm) = glyph_strokes(ch);
    if strokes.is_empty() {
        return CachedGlyph {
            w: 0,
            h: 0,
            off_x: 0,
            off_y: 0,
            alpha: Vec::new(),
        };
    }
    let segs = flatten_strokes(&strokes);
    let radius = (size_px * 0.068).clamp(0.62, 2.6);
    let pad = (radius + 1.5).ceil() as i32;
    let w_f = adv_norm * size_px;
    let off_x = -pad;
    let off_y = -pad - 2;
    let w = (w_f.ceil() as i32 + pad * 2).max(1) as usize;
    let h = (size_px.ceil() as i32 + pad * 2 + 4).max(1) as usize;
    let mut alpha = vec![0u8; w * h];

    let aa = 0.95_f32;
    for py in 0..h {
        let sy = py as f32 + off_y as f32 + 0.5;
        for px in 0..w {
            let sx = px as f32 + off_x as f32 + 0.5;
            let mut min_d = f32::INFINITY;
            for &(x0, y0, x1, y1) in &segs {
                let d = dist_to_segment(
                    sx,
                    sy,
                    x0 * size_px,
                    y0 * size_px,
                    x1 * size_px,
                    y1 * size_px,
                );
                if d < min_d {
                    min_d = d;
                }
            }
            let cov = ((radius + aa * 0.5 - min_d) / aa).clamp(0.0, 1.0);
            if cov > 0.0 {
                alpha[py * w + px] = (cov * 255.0 + 0.5) as u8;
            }
        }
    }

    CachedGlyph {
        w,
        h,
        off_x,
        off_y,
        alpha,
    }
}

/// Dibuja `text` con antialiasing real en el buffer RGBA8 `px` de tamaño `(w, h)`.
/// `y` es la coordenada superior de la caja em del texto.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_aa(
    px: &mut [u8],
    w: u32,
    h: u32,
    x: f32,
    y: f32,
    text: &str,
    size_px: f32,
    col: [u8; 4],
    clip_x_min: f32,
    clip_x_max: f32,
) {
    if col[3] == 0 || w == 0 || h == 0 || text.is_empty() {
        return;
    }
    let size = size_px.clamp(6.0, 64.0);
    let size_q = (size * 4.0).round() as u16;
    let base_y = y.round() as i32;
    let c_min = clip_x_min.max(0.0).floor() as i32;
    let c_max = clip_x_max.min(w as f32).ceil() as i32;
    if c_max <= c_min {
        return;
    }

    let mut cur_x = x;
    GLYPH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 2048 {
            cache.clear();
        }
        for ch in text.chars() {
            let adv = char_advance(ch, size);
            if cur_x > c_max as f32 + 2.0 {
                break;
            }
            if cur_x + adv >= c_min as f32 - 2.0 && ch != ' ' {
                let glyph = cache
                    .entry((ch, size_q))
                    .or_insert_with(|| rasterize_glyph(ch, size_q as f32 * 0.25));
                let gx0 = cur_x.round() as i32 + glyph.off_x;
                let gy0 = base_y + glyph.off_y;
                for gy in 0..glyph.h {
                    let dy = gy0 + gy as i32;
                    if dy < 0 || dy >= h as i32 {
                        continue;
                    }
                    let row_dst = (dy as usize) * (w as usize);
                    let row_src = gy * glyph.w;
                    for gx in 0..glyph.w {
                        let a_u8 = glyph.alpha[row_src + gx];
                        if a_u8 == 0 {
                            continue;
                        }
                        let dx = gx0 + gx as i32;
                        if dx < c_min || dx >= c_max || dx >= w as i32 {
                            continue;
                        }
                        let sa = (a_u8 as f32 / 255.0) * (col[3] as f32 / 255.0);
                        let idx = (row_dst + dx as usize) * 4;
                        let dr = px[idx] as f32;
                        let dg = px[idx + 1] as f32;
                        let db = px[idx + 2] as f32;
                        let da = px[idx + 3] as f32 / 255.0;
                        let out_a = sa + da * (1.0 - sa);
                        if out_a > 0.0001 {
                            px[idx] = ((col[0] as f32 * sa + dr * da * (1.0 - sa)) / out_a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            px[idx + 1] = ((col[1] as f32 * sa + dg * da * (1.0 - sa)) / out_a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            px[idx + 2] = ((col[2] as f32 * sa + db * da * (1.0 - sa)) / out_a)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            px[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
            cur_x += adv;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_char(ch: char, size_px: f32) -> (u32, u32, Vec<u8>) {
        let w = 64u32;
        let h = 64u32;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let mut s = [0u8; 4];
        let text = ch.encode_utf8(&mut s);
        draw_text_aa(
            &mut buf,
            w,
            h,
            4.0,
            4.0,
            text,
            size_px,
            [255, 255, 255, 255],
            0.0,
            w as f32,
        );
        (w, h, buf)
    }

    fn max_alpha(buf: &[u8], w: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> u8 {
        let mut best = 0u8;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let a = buf[((y * w + x) * 4 + 3) as usize];
                if a > best {
                    best = a;
                }
            }
        }
        best
    }

    #[test]
    fn font_arcs_orient_top_and_s_curves_correctly() {
        let size = 48.0_f32;
        for ch in ['2', '3', '?', 'S', 's', '$'] {
            let (w, _h, buf) = render_char(ch, size);
            let cx = (4.0 + char_advance_norm(ch) * 0.5 * size).round() as u32;
            let top_y = match ch {
                's' => (4.0 + 0.34 * size).round() as u32,
                '$' => (4.0 + 0.16 * size).round() as u32,
                _ => (4.0 + 0.14 * size).round() as u32,
            };
            let a_top = max_alpha(&buf, w, cx - 1, cx + 1, top_y - 1, top_y + 1);
            assert!(
                a_top > 128,
                "char '{ch}' missing top-center ink at ({cx}, {top_y}), max alpha={a_top}"
            );
        }

        // Verify 'S' and 's' have center spine ink and open right-upper / left-lower sides
        // opposite their closed left-upper / right-lower curves.
        for (ch, mid_yf, bot_yf, up_cy, lo_cy, rx_up, rx_lo) in [
            (
                'S', 0.46_f32, 0.78_f32, 0.30_f32, 0.62_f32, 0.17_f32, 0.18_f32,
            ),
            (
                's', 0.56_f32, 0.78_f32, 0.45_f32, 0.67_f32, 0.14_f32, 0.15_f32,
            ),
        ] {
            let (w, _h, buf) = render_char(ch, size);
            let adv = char_advance_norm(ch);
            let cx = (4.0 + adv * 0.5 * size).round() as u32;
            let mid_y = (4.0 + mid_yf * size).round() as u32;
            let bot_y = (4.0 + bot_yf * size).round() as u32;
            let a_mid = max_alpha(&buf, w, cx - 1, cx + 1, mid_y - 1, mid_y + 1);
            let a_bot = max_alpha(&buf, w, cx - 1, cx + 1, bot_y - 1, bot_y + 1);
            assert!(a_mid > 128, "char '{ch}' missing mid ink, alpha={a_mid}");
            assert!(a_bot > 128, "char '{ch}' missing bottom ink, alpha={a_bot}");

            let up_y = (4.0 + up_cy * size - 0.5).round() as u32;
            let lo_y = (4.0 + lo_cy * size - 0.5).round() as u32;
            let up_closed_x = (4.0 + (adv * 0.5 - rx_up) * size - 0.5).round() as u32;
            let up_open_x = (4.0 + (adv * 0.5 + rx_up) * size - 0.5).round() as u32;
            let lo_closed_x = (4.0 + (adv * 0.5 + rx_lo) * size - 0.5).round() as u32;
            let lo_open_x = (4.0 + (adv * 0.5 - rx_lo) * size - 0.5).round() as u32;

            let a_up_closed = max_alpha(&buf, w, up_closed_x, up_closed_x, up_y, up_y);
            let a_up_open = max_alpha(&buf, w, up_open_x, up_open_x, up_y, up_y);
            let a_lo_closed = max_alpha(&buf, w, lo_closed_x, lo_closed_x, lo_y, lo_y);
            let a_lo_open = max_alpha(&buf, w, lo_open_x, lo_open_x, lo_y, lo_y);

            assert!(
                a_up_closed > 180,
                "char '{ch}' upper-left should be closed, alpha={a_up_closed}"
            );
            assert!(
                a_up_open < 96,
                "char '{ch}' upper-right should be open, alpha={a_up_open}"
            );
            assert!(
                a_lo_closed > 180,
                "char '{ch}' lower-right should be closed, alpha={a_lo_closed}"
            );
            assert!(
                a_lo_open < 96,
                "char '{ch}' lower-left should be open, alpha={a_lo_open}"
            );
        }
    }
}
