//! Rasterizador tipográfico real (`skrifa` + `ab_glyph_rasterizer`, sin `ttf-parser`)
//! con fuentes Open Sans embebidas (OFL 1.1) y caché de glifos estrictamente acotada a 1 MiB.
//! Ninguna fuente del guest entra al host.

use ab_glyph_rasterizer::{Rasterizer, point};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

const OPEN_SANS_REGULAR_TTF: &[u8] = include_bytes!("../assets/OpenSans-Regular.ttf");
const OPEN_SANS_SEMIBOLD_TTF: &[u8] = include_bytes!("../assets/OpenSans-SemiBold.ttf");

/// Tope estricto en bytes de píxeles almacenados en la caché de glifos por hilo.
pub const MAX_GLYPH_CACHE_BYTES: usize = 1024 * 1024;
/// Límite de caracteres inspeccionados en una sola llamada de medición o dibujo.
pub const MAX_TEXT_CHARS: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontWeight {
    #[default]
    Regular,
    SemiBold,
}

fn font_for(weight: FontWeight) -> &'static FontRef<'static> {
    static REGULAR: OnceLock<FontRef<'static>> = OnceLock::new();
    static SEMIBOLD: OnceLock<FontRef<'static>> = OnceLock::new();
    match weight {
        FontWeight::Regular => REGULAR.get_or_init(|| {
            FontRef::from_index(OPEN_SANS_REGULAR_TTF, 0).expect("OpenSans-Regular.ttf válida")
        }),
        FontWeight::SemiBold => SEMIBOLD.get_or_init(|| {
            FontRef::from_index(OPEN_SANS_SEMIBOLD_TTF, 0).expect("OpenSans-SemiBold.ttf válida")
        }),
    }
}

fn clamp_size(size_px: f32) -> f32 {
    if !size_px.is_finite() || size_px <= 0.0 {
        return 12.0;
    }
    size_px.clamp(6.0, 64.0)
}

fn scaled_px(size_px: f32) -> f32 {
    // Open Sans tiene `cap-height ≈ 0.71 em`; escalar ligeramente para paridad óptica con el layout.
    clamp_size(size_px) * 1.18
}

/// Kerning horizontal desde tabla `kern` clásica si existe (Open Sans v3 incluye `GPOS`/`kern`).
fn kern_pair(font: &FontRef<'static>, left: GlyphId, right: GlyphId, px: f32) -> f32 {
    let Ok(head) = font.head() else {
        return 0.0;
    };
    let upem = head.units_per_em() as f32;
    if upem <= 0.0 {
        return 0.0;
    }
    let Ok(kern) = font.kern() else {
        return 0.0;
    };
    for sub in kern.subtables().flatten() {
        if let Ok(skrifa::raw::tables::kern::SubtableKind::Format0(f0)) = sub.kind()
            && let Some(val) = f0.kerning(left, right)
        {
            return (val as f32) * px / upem;
        }
    }
    0.0
}

struct CachedGlyph {
    w: usize,
    h: usize,
    off_x: i32,
    off_y: i32,
    alpha: Vec<u8>,
}

struct GlyphCache {
    entries: HashMap<(FontWeight, u32, u16), CachedGlyph>,
    bytes: usize,
}

impl GlyphCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    fn get_or_insert(&mut self, weight: FontWeight, gid: GlyphId, size_q: u16) -> &CachedGlyph {
        let key = (weight, gid.to_u32(), size_q);
        if self.entries.contains_key(&key) {
            return self.entries.get(&key).expect("entrada presente");
        }
        let glyph = rasterize_glyph(weight, gid, size_q as f32 * 0.25);
        let cost = glyph.alpha.len() + 48;
        if self.bytes.saturating_add(cost) > MAX_GLYPH_CACHE_BYTES || self.entries.len() >= 2048 {
            self.clear();
        }
        self.bytes = self.bytes.saturating_add(cost);
        self.entries.entry(key).or_insert(glyph)
    }
}

thread_local! {
    static GLYPH_CACHE: RefCell<GlyphCache> = RefCell::new(GlyphCache::new());
}

/// Bytes actualmente ocupados por la caché de glifos del hilo actual.
pub fn glyph_cache_bytes() -> usize {
    GLYPH_CACHE.with(|cache| cache.borrow().bytes)
}

/// Libera la caché de glifos del hilo actual.
pub fn clear_glyph_cache() {
    GLYPH_CACHE.with(|cache| cache.borrow_mut().clear());
}

struct BoundsPen {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    has_pts: bool,
}

impl BoundsPen {
    fn new() -> Self {
        Self {
            min_x: f32::INFINITY,
            min_y: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            max_y: f32::NEG_INFINITY,
            has_pts: false,
        }
    }

    fn extend(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
        self.has_pts = true;
    }
}

impl OutlinePen for BoundsPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.extend(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.extend(x, y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.extend(cx0, cy0);
        self.extend(x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.extend(cx0, cy0);
        self.extend(cx1, cy1);
        self.extend(x, y);
    }
    fn close(&mut self) {}
}

struct RastPen<'a> {
    rast: &'a mut Rasterizer,
    ox: f32,
    oy: f32,
    cur: (f32, f32),
    start: (f32, f32),
}

impl<'a> RastPen<'a> {
    fn map(&self, x: f32, y: f32) -> ab_glyph_rasterizer::Point {
        // `skrifa` usa eje Y positivo hacia arriba; el framebuffer usa Y hacia abajo.
        point(x - self.ox, self.oy - y)
    }
}

impl OutlinePen for RastPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cur = (x, y);
        self.start = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p0 = self.map(self.cur.0, self.cur.1);
        let p1 = self.map(x, y);
        self.rast.draw_line(p0, p1);
        self.cur = (x, y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let p0 = self.map(self.cur.0, self.cur.1);
        let p1 = self.map(cx0, cy0);
        let p2 = self.map(x, y);
        self.rast.draw_quad(p0, p1, p2);
        self.cur = (x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let p0 = self.map(self.cur.0, self.cur.1);
        let p1 = self.map(cx0, cy0);
        let p2 = self.map(cx1, cy1);
        let p3 = self.map(x, y);
        self.rast.draw_cubic(p0, p1, p2, p3);
        self.cur = (x, y);
    }
    fn close(&mut self) {
        if self.cur != self.start {
            let p0 = self.map(self.cur.0, self.cur.1);
            let p1 = self.map(self.start.0, self.start.1);
            self.rast.draw_line(p0, p1);
            self.cur = self.start;
        }
    }
}

fn rasterize_glyph(weight: FontWeight, gid: GlyphId, size_px: f32) -> CachedGlyph {
    let font = font_for(weight);
    let px = scaled_px(size_px);
    let Some(outline) = font.outline_glyphs().get(gid) else {
        return CachedGlyph {
            w: 0,
            h: 0,
            off_x: 0,
            off_y: 0,
            alpha: Vec::new(),
        };
    };
    let mut bpen = BoundsPen::new();
    if outline
        .draw(
            DrawSettings::unhinted(Size::new(px), LocationRef::default()),
            &mut bpen,
        )
        .is_err()
        || !bpen.has_pts
    {
        return CachedGlyph {
            w: 0,
            h: 0,
            off_x: 0,
            off_y: 0,
            alpha: Vec::new(),
        };
    }
    let min_x = bpen.min_x.floor() - 1.0;
    let max_x = bpen.max_x.ceil() + 1.0;
    let min_y = bpen.min_y.floor() - 1.0;
    let max_y = bpen.max_y.ceil() + 1.0;
    let w = (max_x - min_x).ceil().clamp(0.0, 160.0) as usize;
    let h = (max_y - min_y).ceil().clamp(0.0, 160.0) as usize;
    if w == 0 || h == 0 {
        return CachedGlyph {
            w: 0,
            h: 0,
            off_x: 0,
            off_y: 0,
            alpha: Vec::new(),
        };
    }
    let mut rast = Rasterizer::new(w, h);
    let mut rpen = RastPen {
        rast: &mut rast,
        ox: min_x,
        oy: max_y,
        cur: (0.0, 0.0),
        start: (0.0, 0.0),
    };
    let _ = outline.draw(
        DrawSettings::unhinted(Size::new(px), LocationRef::default()),
        &mut rpen,
    );
    let mut alpha = vec![0u8; w * h];
    rast.for_each_pixel_2d(|x, y, cov| {
        let xi = x as usize;
        let yi = y as usize;
        if xi < w && yi < h {
            alpha[yi * w + xi] = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    });
    CachedGlyph {
        w,
        h,
        off_x: min_x as i32,
        off_y: -(max_y as i32),
        alpha,
    }
}

/// Ancho de avance en píxeles de un carácter al tamaño indicado (`Regular`).
pub fn char_advance(ch: char, size_px: f32) -> f32 {
    char_advance_weighted(ch, size_px, FontWeight::Regular)
}

/// Ancho de avance en píxeles de un carácter al tamaño y peso indicados.
pub fn char_advance_weighted(ch: char, size_px: f32, weight: FontWeight) -> f32 {
    if ch.is_control() {
        return 0.0;
    }
    let font = font_for(weight);
    let px = scaled_px(size_px);
    let gid = font.charmap().map(ch).unwrap_or_default();
    font.glyph_metrics(Size::new(px), LocationRef::default())
        .advance_width(gid)
        .unwrap_or(0.0)
}

/// Ancho total en píxeles de `text` con kerning (`Regular`).
pub fn measure_text(text: &str, size_px: f32) -> f32 {
    measure_text_weighted(text, size_px, FontWeight::Regular)
}

/// Ancho total en píxeles de `text` con kerning al tamaño y peso indicados.
pub fn measure_text_weighted(text: &str, size_px: f32, weight: FontWeight) -> f32 {
    let font = font_for(weight);
    let px = scaled_px(size_px);
    let metrics = font.glyph_metrics(Size::new(px), LocationRef::default());
    let charmap = font.charmap();
    let mut width = 0.0_f32;
    let mut prev: Option<GlyphId> = None;
    for ch in text.chars().take(MAX_TEXT_CHARS) {
        if ch.is_control() {
            continue;
        }
        let gid = charmap.map(ch).unwrap_or_default();
        if let Some(p) = prev {
            width += kern_pair(font, p, gid, px);
        }
        width += metrics.advance_width(gid).unwrap_or(0.0);
        prev = Some(gid);
    }
    width.max(0.0)
}

/// Devuelve el índice de carácter (en `chars()`) más cercano a `rel_x`.
pub fn hit_test_text_char(text: &str, size_px: f32, rel_x: f32) -> usize {
    if !rel_x.is_finite() || rel_x <= 0.0 {
        return 0;
    }
    let font = font_for(FontWeight::Regular);
    let px = scaled_px(size_px);
    let metrics = font.glyph_metrics(Size::new(px), LocationRef::default());
    let charmap = font.charmap();
    let mut x = 0.0_f32;
    let mut prev: Option<GlyphId> = None;
    let mut count = 0usize;
    for ch in text.chars().take(MAX_TEXT_CHARS) {
        let adv = if ch.is_control() {
            0.0
        } else {
            let gid = charmap.map(ch).unwrap_or_default();
            let k = prev.map_or(0.0, |p| kern_pair(font, p, gid, px));
            prev = Some(gid);
            k + metrics.advance_width(gid).unwrap_or(0.0)
        };
        if rel_x < x + adv * 0.5 {
            return count;
        }
        x += adv;
        count += 1;
    }
    count
}

/// Dibuja `text` (`Regular`) con antialiasing real en el buffer RGBA8 `px` de tamaño `(w, h)`.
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
    draw_text_weighted_aa(
        px,
        w,
        h,
        x,
        y,
        text,
        size_px,
        FontWeight::Regular,
        col,
        clip_x_min,
        clip_x_max,
    );
}

/// Dibuja `text` con antialiasing real, kerning y peso seleccionable (`Regular` / `SemiBold`).
#[allow(clippy::too_many_arguments)]
pub fn draw_text_weighted_aa(
    px: &mut [u8],
    w: u32,
    h: u32,
    x: f32,
    y: f32,
    text: &str,
    size_px: f32,
    weight: FontWeight,
    col: [u8; 4],
    clip_x_min: f32,
    clip_x_max: f32,
) {
    if col[3] == 0 || w == 0 || h == 0 || text.is_empty() {
        return;
    }
    let size = clamp_size(size_px);
    let size_q = (size * 4.0).round() as u16;
    let spx = scaled_px(size);
    let font = font_for(weight);
    let metrics = font.glyph_metrics(Size::new(spx), LocationRef::default());
    let charmap = font.charmap();
    let baseline_y = (y + size * 0.84).round() as i32;
    let c_min = clip_x_min.max(0.0).floor() as i32;
    let c_max = clip_x_max.min(w as f32).ceil() as i32;
    if c_max <= c_min {
        return;
    }

    let mut cur_x = x;
    let mut prev: Option<GlyphId> = None;
    GLYPH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        for ch in text.chars().take(MAX_TEXT_CHARS) {
            if ch.is_control() {
                continue;
            }
            let gid = charmap.map(ch).unwrap_or_default();
            if let Some(p) = prev {
                cur_x += kern_pair(font, p, gid, spx);
            }
            let adv = metrics.advance_width(gid).unwrap_or(0.0);
            if cur_x > c_max as f32 + 2.0 {
                break;
            }
            if cur_x + adv >= c_min as f32 - 2.0 && !ch.is_whitespace() {
                let glyph = cache.get_or_insert(weight, gid, size_q);
                let gx0 = cur_x.round() as i32 + glyph.off_x;
                let gy0 = baseline_y + glyph.off_y;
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
                        if idx + 3 >= px.len() {
                            continue;
                        }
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
            prev = Some(gid);
        }
    });
}
