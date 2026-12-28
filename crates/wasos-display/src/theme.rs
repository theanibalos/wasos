//! Tokens visuales y temas del cromo confiable de WasOS (0 deps, `Copy`).

pub type Rgba = [u8; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    // 3 niveles de superficie neutra.
    pub canvas_bg: Rgba,
    pub chrome_bg: Rgba,
    pub chrome_border: Rgba,

    pub control_bg: Rgba,
    pub control_hover: Rgba,
    pub control_pressed: Rgba,

    pub tab_idle: Rgba,
    pub tab_hover: Rgba,
    pub tab_active: Rgba,
    pub tab_active_border: Rgba,

    pub omnibox_bg: Rgba,
    pub omnibox_hover: Rgba,
    pub omnibox_focus_bg: Rgba,
    pub omnibox_border: Rgba,
    pub omnibox_border_hover: Rgba,

    pub card_bg: Rgba,
    pub card_border: Rgba,
    pub inset_bg: Rgba,
    pub inset_border: Rgba,
    pub backdrop: Rgba,

    // Jerarquía de texto.
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub text_disabled: Rgba,

    // Acento frío contenido.
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_pressed: Rgba,
    pub accent_soft: Rgba,
    pub selection: Rgba,
    pub focus_ring: Rgba,

    // Colores semánticos reservados a estado y seguridad.
    pub ok_bg: Rgba,
    pub ok_fg: Rgba,
    pub ok_soft: Rgba,

    pub warn_bg: Rgba,
    pub warn_fg: Rgba,
    pub warn_soft: Rgba,

    pub danger_bg: Rgba,
    pub danger_fg: Rgba,
    pub danger_soft: Rgba,
    pub danger_border: Rgba,

    pub gpu_bg: Rgba,
    pub gpu_fg: Rgba,

    pub neutral_pill_bg: Rgba,
    pub neutral_pill_fg: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    pub radii: Radii,
    pub spacing: Spacing,
}

pub const DARK_THEME: Theme = Theme {
    palette: Palette {
        canvas_bg: [11, 14, 20, 255],
        chrome_bg: [17, 21, 29, 255],
        chrome_border: [36, 45, 61, 255],

        control_bg: [26, 32, 44, 255],
        control_hover: [36, 45, 61, 255],
        control_pressed: [46, 58, 78, 255],

        tab_idle: [20, 25, 35, 255],
        tab_hover: [27, 34, 48, 255],
        tab_active: [31, 40, 56, 255],
        tab_active_border: [58, 76, 104, 255],

        omnibox_bg: [11, 15, 23, 255],
        omnibox_hover: [15, 20, 30, 255],
        omnibox_focus_bg: [9, 13, 20, 255],
        omnibox_border: [36, 45, 61, 255],
        omnibox_border_hover: [54, 68, 92, 255],

        card_bg: [20, 26, 37, 255],
        card_border: [46, 58, 78, 255],
        inset_bg: [12, 16, 24, 255],
        inset_border: [35, 46, 65, 255],
        backdrop: [6, 9, 15, 184],

        text_primary: [241, 245, 249, 255],
        text_secondary: [188, 203, 222, 255],
        text_muted: [142, 160, 184, 255],
        text_disabled: [96, 112, 134, 255],

        accent: [59, 130, 246, 255],
        accent_hover: [79, 146, 250, 255],
        accent_pressed: [37, 99, 235, 255],
        accent_soft: [147, 197, 253, 255],
        selection: [59, 130, 246, 118],
        focus_ring: [125, 182, 255, 230],

        ok_bg: [22, 101, 52, 255],
        ok_fg: [240, 253, 244, 255],
        ok_soft: [74, 222, 128, 255],

        warn_bg: [194, 120, 14, 255],
        warn_fg: [24, 18, 8, 255],
        warn_soft: [251, 191, 36, 255],

        danger_bg: [185, 48, 44, 255],
        danger_fg: [255, 245, 245, 255],
        danger_soft: [248, 113, 113, 255],
        danger_border: [148, 60, 52, 228],

        gpu_bg: [79, 54, 142, 255],
        gpu_fg: [245, 243, 255, 255],

        neutral_pill_bg: [27, 36, 51, 255],
        neutral_pill_fg: [196, 214, 238, 255],
    },
    radii: Radii {
        xs: 3.0,
        sm: 4.5,
        md: 6.0,
        lg: 9.0,
        xl: 12.0,
    },
    spacing: Spacing {
        xs: 4.0,
        sm: 8.0,
        md: 12.0,
        lg: 18.0,
        xl: 24.0,
    },
};

pub const LIGHT_THEME: Theme = Theme {
    palette: Palette {
        canvas_bg: [241, 245, 249, 255],
        chrome_bg: [248, 250, 252, 255],
        chrome_border: [203, 213, 225, 255],

        control_bg: [226, 232, 240, 255],
        control_hover: [212, 220, 232, 255],
        control_pressed: [198, 208, 224, 255],

        tab_idle: [236, 241, 247, 255],
        tab_hover: [226, 233, 242, 255],
        tab_active: [255, 255, 255, 255],
        tab_active_border: [186, 198, 214, 255],

        omnibox_bg: [255, 255, 255, 255],
        omnibox_hover: [252, 253, 255, 255],
        omnibox_focus_bg: [255, 255, 255, 255],
        omnibox_border: [203, 213, 225, 255],
        omnibox_border_hover: [148, 163, 184, 255],

        card_bg: [255, 255, 255, 255],
        card_border: [203, 213, 225, 255],
        inset_bg: [241, 245, 249, 255],
        inset_border: [203, 213, 225, 255],
        backdrop: [15, 23, 42, 128],

        text_primary: [15, 23, 42, 255],
        text_secondary: [51, 65, 85, 255],
        text_muted: [71, 85, 105, 255],
        text_disabled: [148, 163, 184, 255],

        accent: [37, 99, 235, 255],
        accent_hover: [29, 78, 216, 255],
        accent_pressed: [30, 64, 175, 255],
        accent_soft: [37, 99, 235, 255],
        selection: [37, 99, 235, 72],
        focus_ring: [37, 99, 235, 220],

        ok_bg: [22, 101, 52, 255],
        ok_fg: [240, 253, 244, 255],
        ok_soft: [21, 128, 61, 255],

        warn_bg: [180, 83, 9, 255],
        warn_fg: [255, 251, 235, 255],
        warn_soft: [180, 83, 9, 255],

        danger_bg: [185, 28, 28, 255],
        danger_fg: [254, 242, 242, 255],
        danger_soft: [185, 28, 28, 255],
        danger_border: [220, 38, 38, 200],

        gpu_bg: [91, 33, 182, 255],
        gpu_fg: [245, 243, 255, 255],

        neutral_pill_bg: [226, 232, 240, 255],
        neutral_pill_fg: [30, 41, 59, 255],
    },
    radii: DARK_THEME.radii,
    spacing: DARK_THEME.spacing,
};

impl Default for Theme {
    fn default() -> Self {
        DARK_THEME
    }
}

pub const UI_SCALE_MIN: f32 = 0.85;
pub const UI_SCALE_MAX: f32 = 2.5;

/// Acota la escala HiDPI rechazando `NaN`, infinitos y valores no positivos.
pub fn clamp_ui_scale(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    raw.clamp(UI_SCALE_MIN, UI_SCALE_MAX)
}

/// Calcula `ui_scale` seguro desde `(pixel_w, pixel_h)` y `(logical_w, logical_h)`.
pub fn compute_ui_scale(pixel_size: (u32, u32), logical_size: (u32, u32)) -> f32 {
    if pixel_size.0 == 0 || pixel_size.1 == 0 || logical_size.0 == 0 || logical_size.1 == 0 {
        return 1.0;
    }
    let sx = pixel_size.0 as f32 / logical_size.0 as f32;
    let sy = pixel_size.1 as f32 / logical_size.1 as f32;
    clamp_ui_scale((sx + sy) * 0.5)
}

fn srgb_to_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(col: Rgba) -> f32 {
    0.2126 * srgb_to_linear(col[0])
        + 0.7152 * srgb_to_linear(col[1])
        + 0.0722 * srgb_to_linear(col[2])
}

/// Ratio de contraste WCAG 2.1 entre dos colores opacos (rango `1.0..=21.0`).
pub fn contrast_ratio(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn with_alpha(col: Rgba, alpha: u8) -> Rgba {
    [col[0], col[1], col[2], alpha]
}
