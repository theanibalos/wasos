use super::canvas::{Canvas, blend_color, brighten, ease_out_cubic};
use super::text::{clip_text_with_ellipsis, wrap_text};
use crate::font::{FontWeight, measure_text_weighted};
use crate::theme::{DARK_THEME, with_alpha};
use std::f32::consts::PI;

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
