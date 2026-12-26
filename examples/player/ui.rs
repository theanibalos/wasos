//! Fuente bitmap, dibujo 2D, barra de transporte y panel de lista de reproducción.

use core::cell::UnsafeCell;

use crate::abi::*;
use crate::playlist::{PLAYLIST_LENS, PLAYLIST_NAMES};
use crate::{STATE, State};

static GLYPH_MAP: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789:-/._+%";
static GLYPH_ROWS: &[[u8; 7]] = &[
    [0x18, 0x24, 0x42, 0x42, 0x7E, 0x42, 0x42], // A
    [0x7C, 0x42, 0x42, 0x7C, 0x42, 0x42, 0x7C], // B
    [0x3C, 0x42, 0x40, 0x40, 0x40, 0x42, 0x3C], // C
    [0x78, 0x44, 0x42, 0x42, 0x42, 0x44, 0x78], // D
    [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x7E], // E
    [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x40], // F
    [0x3C, 0x42, 0x40, 0x4E, 0x42, 0x42, 0x3C], // G
    [0x42, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x42], // H
    [0x3E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x3E], // I
    [0x1F, 0x04, 0x04, 0x04, 0x44, 0x44, 0x38], // J
    [0x42, 0x44, 0x48, 0x70, 0x48, 0x44, 0x42], // K
    [0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x7E], // L
    [0x42, 0x66, 0x5A, 0x42, 0x42, 0x42, 0x42], // M
    [0x42, 0x62, 0x52, 0x4A, 0x46, 0x42, 0x42], // N
    [0x3C, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C], // O
    [0x7C, 0x42, 0x42, 0x7C, 0x40, 0x40, 0x40], // P
    [0x3C, 0x42, 0x42, 0x42, 0x4A, 0x44, 0x3A], // Q
    [0x7C, 0x42, 0x42, 0x7C, 0x48, 0x44, 0x42], // R
    [0x3C, 0x42, 0x40, 0x3C, 0x02, 0x42, 0x3C], // S
    [0x7F, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08], // T
    [0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C], // U
    [0x42, 0x42, 0x42, 0x42, 0x24, 0x24, 0x18], // V
    [0x42, 0x42, 0x42, 0x42, 0x5A, 0x66, 0x42], // W
    [0x42, 0x42, 0x24, 0x18, 0x24, 0x42, 0x42], // X
    [0x41, 0x22, 0x14, 0x08, 0x08, 0x08, 0x08], // Y
    [0x7E, 0x02, 0x04, 0x18, 0x20, 0x40, 0x7E], // Z
    [0x3C, 0x46, 0x4A, 0x52, 0x62, 0x42, 0x3C], // 0
    [0x08, 0x18, 0x28, 0x08, 0x08, 0x08, 0x3E], // 1
    [0x3C, 0x42, 0x02, 0x0C, 0x30, 0x40, 0x7E], // 2
    [0x3C, 0x42, 0x02, 0x1C, 0x02, 0x42, 0x3C], // 3
    [0x04, 0x0C, 0x14, 0x24, 0x7E, 0x04, 0x04], // 4
    [0x7E, 0x40, 0x7C, 0x02, 0x02, 0x42, 0x3C], // 5
    [0x1C, 0x20, 0x40, 0x7C, 0x42, 0x42, 0x3C], // 6
    [0x7E, 0x02, 0x04, 0x08, 0x10, 0x20, 0x20], // 7
    [0x3C, 0x42, 0x42, 0x3C, 0x42, 0x42, 0x3C], // 8
    [0x3C, 0x42, 0x42, 0x3E, 0x02, 0x04, 0x38], // 9
    [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00], // :
    [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00], // -
    [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00], // /
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18], // .
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E], // _
    [0x00, 0x10, 0x10, 0x7C, 0x10, 0x10, 0x00], // +
    [0x62, 0x64, 0x08, 0x10, 0x26, 0x46, 0x00], // %
];

pub static UI_FB: Cell<[u32; MAX_UI_W * MAX_UI_H]> =
    Cell(UnsafeCell::new([0; MAX_UI_W * MAX_UI_H]));

fn glyph_for(ch: u8) -> &'static [u8; 7] {
    let up = ascii_upper(ch);
    let mut i = 0usize;
    let mp = GLYPH_MAP.as_ptr();
    let rp = GLYPH_ROWS.as_ptr();
    while i < GLYPH_MAP.len() {
        if unsafe { *mp.add(i) } == up {
            return unsafe { &*rp.add(i) };
        }
        i += 1;
    }
    &[0; 7]
}

#[inline(always)]
pub fn dims() -> (usize, usize) {
    let st = unsafe { &*STATE.0.get() };
    (st.ui_w, st.ui_h)
}

#[inline(never)]
pub fn fill_fb(color: u32) {
    let (w, h) = dims();
    let p = unsafe { (*UI_FB.0.get()).as_mut_ptr() };
    let n = (w * h).min(MAX_UI_W * MAX_UI_H);
    let mut i = 0usize;
    while i < n {
        unsafe { *p.add(i) = color };
        i += 1;
    }
}

#[inline(never)]
pub fn fill_rect(x: usize, y: usize, rw: usize, rh: usize, color: u32) {
    let (w, h) = dims();
    let p = unsafe { (*UI_FB.0.get()).as_mut_ptr() };
    let y_end = (y + rh).min(h);
    let x_end = (x + rw).min(w);
    let mut py = y;
    while py < y_end {
        let row = py * w;
        let mut px = x;
        while px < x_end {
            unsafe { *p.add(row + px) = color };
            px += 1;
        }
        py += 1;
    }
}

#[inline(never)]
pub fn draw_border(x: usize, y: usize, rw: usize, rh: usize, color: u32) {
    if rw == 0 || rh == 0 {
        return;
    }
    fill_rect(x, y, rw, 1, color);
    fill_rect(x, y + rh - 1, rw, 1, color);
    fill_rect(x, y, 1, rh, color);
    fill_rect(x + rw - 1, y, 1, rh, color);
}

#[inline(never)]
pub fn draw_text(x: usize, y: usize, text: &[u8], color: u32, scale: usize) {
    let mut cx = x;
    let mut i = 0usize;
    let tp = text.as_ptr();
    while i < text.len() {
        let g = glyph_for(unsafe { *tp.add(i) });
        let gp = g.as_ptr();
        let mut r = 0usize;
        while r < 7 {
            let bits = unsafe { *gp.add(r) };
            let mut c = 0usize;
            while c < 8 {
                if (bits & (0x80 >> c)) != 0 {
                    fill_rect(cx + c * scale, y + r * scale, scale, scale, color);
                }
                c += 1;
            }
            r += 1;
        }
        cx += 8 * scale;
        i += 1;
    }
}

#[inline(never)]
pub fn draw_centered(y: usize, text: &[u8], color: u32, scale: usize) {
    let (w, _) = dims();
    let tw = text.len() * 8 * scale;
    draw_text(w.saturating_sub(tw) / 2, y, text, color, scale);
}

#[inline(never)]
pub fn draw_btn_box(x: usize, y: usize, rw: usize, rh: usize, bg: u32, border: u32) {
    fill_rect(x, y, rw, rh, bg);
    draw_border(x, y, rw, rh, border);
}

#[inline(never)]
pub fn in_rect(px: usize, py: usize, x: usize, y: usize, rw: usize, rh: usize) -> bool {
    px >= x && px < x + rw && py >= y && py < y + rh
}

#[inline(never)]
pub fn draw_wasos_emblem(cx: usize, top: usize) {
    let bx = cx.saturating_sub(26);
    fill_rect(bx, top + 2, 52, 36, PANEL_BG);
    draw_border(bx, top + 2, 52, 36, ACCENT);
    draw_border(bx + 1, top + 3, 50, 34, ACCENT_DIM);

    // Onda simétrica izquierda
    fill_rect(cx.saturating_sub(19), top + 16, 2, 8, ACCENT_DIM);
    fill_rect(cx.saturating_sub(15), top + 12, 2, 16, ACCENT);
    fill_rect(cx.saturating_sub(11), top + 15, 2, 10, ACCENT_HI);

    // Triángulo Play central
    draw_tri(cx.saturating_sub(4), top + 20, 9, false, WHITE);

    // Onda simétrica derecha
    fill_rect(cx + 9, top + 15, 2, 10, ACCENT_HI);
    fill_rect(cx + 13, top + 12, 2, 16, ACCENT);
    fill_rect(cx + 17, top + 16, 2, 8, ACCENT_DIM);
}

#[inline(never)]
pub fn draw_tri(x: usize, cy: usize, half: usize, left: bool, color: u32) {
    let mut i = 0usize;
    while i < half {
        let hh = if left { i + 1 } else { half - i };
        fill_rect(x + i, cy.saturating_sub(hh), 1, hh * 2, color);
        i += 1;
    }
}

#[inline(never)]
pub fn draw_speaker(x: usize, cy: usize, vol: u8, active: bool) {
    let col = if !active { MUTED } else { WHITE };
    fill_rect(x, cy.saturating_sub(3), 4, 6, col);
    draw_tri(x + 4, cy, 6, true, col);
    if vol == 0 {
        let r = rgba(248, 113, 113, 255);
        let mut d = 0usize;
        while d <= 4 {
            fill_rect(x + 12 + d, cy - 3 + d, 2, 2, r);
            fill_rect(x + 16 - d, cy - 3 + d, 2, 2, r);
            d += 2;
        }
    } else {
        fill_rect(x + 12, cy - 2, 1, 4, if active { ACCENT } else { MUTED });
        if vol > 40 {
            fill_rect(x + 15, cy - 4, 1, 8, if active { ACCENT } else { MUTED });
        }
    }
}

pub struct Layout {
    pub w: usize,
    pub h: usize,
    pub bar_y: usize,
    pub by: usize,
    pub track_x: usize,
    pub track_y: usize,
    pub track_w: usize,
    pub open_x: usize,
    pub dir_x: usize,
    pub rep_x: usize,
    pub shuf_x: usize,
    pub list_x: usize,
    pub vol_x: usize,
    pub vol_w: usize,
    pub mute_x: usize,
}

#[inline(never)]
pub fn layout(w: usize, h: usize) -> Layout {
    let bar_y = h.saturating_sub(BAR_H);
    let by = bar_y + 28;
    let open_x = w.saturating_sub(74);
    let dir_x = if w >= 460 {
        open_x.saturating_sub(48)
    } else {
        open_x
    };
    let rep_x = dir_x.saturating_sub(44);
    let shuf_x = if w >= 520 {
        rep_x.saturating_sub(38)
    } else {
        rep_x
    };
    let list_x = if w >= 560 {
        shuf_x.saturating_sub(38)
    } else {
        shuf_x
    };
    let vol_w = if w >= 420 { 56 } else { 36 };
    let vol_x = list_x.saturating_sub(vol_w + 8);
    let mute_x = vol_x.saturating_sub(24);
    Layout {
        w,
        h,
        bar_y,
        by,
        track_x: 60,
        track_y: bar_y + 13,
        track_w: w.saturating_sub(120),
        open_x,
        dir_x,
        rep_x,
        shuf_x,
        list_x,
        vol_x,
        vol_w,
        mute_x,
    }
}

pub fn loop_label(mode: u8) -> &'static [u8] {
    match mode {
        LOOP_ONE => b"R:1",
        LOOP_ALL => b"R:A",
        _ => b"REP",
    }
}

pub fn format_index_badge(idx: usize, len: usize, out: &mut [u8; 5]) {
    let cur = (idx + 1).min(99);
    let tot = len.min(99);
    out[0] = b'0' + (cur / 10) as u8;
    out[1] = b'0' + (cur % 10) as u8;
    out[2] = b'/';
    out[3] = b'0' + (tot / 10) as u8;
    out[4] = b'0' + (tot % 10) as u8;
}

pub fn format_time(sec: u64, out: &mut [u8; 7]) -> usize {
    if sec >= 3600 {
        let hrs = (sec / 3600).min(9);
        let mins = (sec % 3600) / 60;
        let rem = sec % 60;
        out[0] = b'0' + hrs as u8;
        out[1] = b':';
        out[2] = b'0' + (mins / 10) as u8;
        out[3] = b'0' + (mins % 10) as u8;
        out[4] = b':';
        out[5] = b'0' + (rem / 10) as u8;
        out[6] = b'0' + (rem % 10) as u8;
        7
    } else {
        let mins = (sec / 60).min(99);
        let rem = sec % 60;
        out[0] = b'0' + (mins / 10) as u8;
        out[1] = b'0' + (mins % 10) as u8;
        out[2] = b':';
        out[3] = b'0' + (rem / 10) as u8;
        out[4] = b'0' + (rem % 10) as u8;
        5
    }
}

pub fn format_u32_dec(mut val: u32, out: &mut [u8; 10]) -> usize {
    if val == 0 {
        out[0] = b'0';
        return 1;
    }
    let mut tmp = [0u8; 10];
    let mut n = 0usize;
    while val > 0 && n < 10 {
        tmp[n] = b'0' + (val % 10) as u8;
        val /= 10;
        n += 1;
    }
    let mut i = 0usize;
    while i < n {
        out[i] = tmp[n - 1 - i];
        i += 1;
    }
    n
}

pub fn format_vol_pct(vol: u8, out: &mut [u8; 4]) -> usize {
    let mut num = [0u8; 10];
    let n = format_u32_dec(vol as u32, &mut num);
    let mut i = 0usize;
    while i < n && i < 3 {
        out[i] = num[i];
        i += 1;
    }
    out[i] = b'%';
    i + 1
}

pub fn has_duration(st: &State) -> bool {
    st.media_duration_ms > 0 && st.media_duration_ms != MEDIA_DURATION_UNKNOWN
}

pub fn x_to_ms(px: usize, l: &Layout, duration_ms: u64) -> u64 {
    if l.track_w == 0 {
        return 0;
    }
    let rel = px.saturating_sub(l.track_x).min(l.track_w) as u64;
    (rel.saturating_mul(duration_ms)) / (l.track_w as u64)
}

pub fn x_to_vol(px: usize, l: &Layout) -> u8 {
    if l.vol_w == 0 {
        return 0;
    }
    let rel = px.saturating_sub(l.vol_x).min(l.vol_w);
    ((rel * 100) / l.vol_w).min(100) as u8
}

#[inline(never)]
pub fn draw_transport_bar(st: &State, active: bool) {
    let l = layout(st.ui_w, st.ui_h);
    fill_rect(0, l.bar_y, l.w, BAR_H, PANEL_BG);
    fill_rect(0, l.bar_y, l.w, 1, BORDER);

    let cur_ms = if st.seeking {
        st.seek_preview_ms
    } else {
        st.media_pos_ms
    };
    let mut t_cur = [0u8; 7];
    let mut t_dur = [0u8; 7];
    let mut cur_len = 5usize;
    let mut dur_len = 5usize;
    if active {
        cur_len = format_time(cur_ms / 1000, &mut t_cur);
        if has_duration(st) {
            dur_len = format_time(st.media_duration_ms / 1000, &mut t_dur);
        } else {
            t_dur[..5].copy_from_slice(b"--:--");
        }
    } else {
        t_cur[..5].copy_from_slice(b"--:--");
        t_dur[..5].copy_from_slice(b"--:--");
    }
    draw_text(
        10,
        l.track_y - 1,
        &t_cur[..cur_len],
        if active { WHITE } else { MUTED },
        1,
    );
    let dur_x = if dur_len > 5 {
        l.w.saturating_sub(58)
    } else {
        l.w.saturating_sub(50)
    };
    draw_text(dur_x, l.track_y - 1, &t_dur[..dur_len], MUTED, 1);

    fill_rect(l.track_x, l.track_y, l.track_w, 6, rgba(36, 46, 66, 255));
    let hover_bar = in_rect(
        st.mouse_x,
        st.mouse_y,
        l.track_x,
        l.bar_y + 4,
        l.track_w,
        22,
    );
    if active && l.track_w > 0 {
        let filled = if has_duration(st) {
            ((cur_ms.min(st.media_duration_ms)).saturating_mul(l.track_w as u64)
                / st.media_duration_ms) as usize
        } else if st.media_opening || st.media_eof {
            0
        } else {
            (((cur_ms / 1000) % 10) as usize + 1) * (l.track_w / 10)
        };
        let fw = filled.min(l.track_w);
        if fw > 0 {
            fill_rect(l.track_x, l.track_y, fw, 6, ACCENT);
        }
        let th = if hover_bar || st.seeking { 14 } else { 10 };
        let tw = th - 4;
        let tx = (l.track_x + fw)
            .saturating_sub(tw / 2)
            .min(l.track_x + l.track_w.saturating_sub(tw));
        fill_rect(tx, l.track_y + 3 - th / 2, tw, th, WHITE);
        draw_border(tx, l.track_y + 3 - th / 2, tw, th, ACCENT);

        // Tooltip de tiempo exacto al pasar o arrastrar sobre la barra
        if (hover_bar || st.seeking) && has_duration(st) {
            let preview_ms = if st.seeking {
                st.seek_preview_ms
            } else {
                x_to_ms(st.mouse_x, &l, st.media_duration_ms)
            };
            let mut tip = [0u8; 7];
            let tip_len = format_time(preview_ms / 1000, &mut tip);
            let box_w = tip_len * 8 + 8;
            let anchor_x = if st.seeking {
                tx + tw / 2
            } else {
                st.mouse_x.clamp(l.track_x, l.track_x + l.track_w)
            };
            let box_x = anchor_x
                .saturating_sub(box_w / 2)
                .min(l.w.saturating_sub(box_w + 4));
            let box_y = l.bar_y.saturating_sub(18);
            fill_rect(box_x, box_y, box_w, 15, PANEL_BG);
            draw_border(box_x, box_y, box_w, 15, ACCENT);
            draw_text(box_x + 4, box_y + 4, &tip[..tip_len], ACCENT_HI, 1);
        }
    }

    let by = l.by;
    let bh = 26usize;
    let bc = BORDER;
    let play_hov = in_rect(st.mouse_x, st.mouse_y, 12, by, 34, bh);
    let play_bg = if active && (st.paused || st.media_eof || play_hov) {
        ACCENT_DIM
    } else if play_hov {
        BTN_HI
    } else {
        BTN_BG
    };
    let play_border = if active && (st.paused || st.media_eof || play_hov) {
        ACCENT
    } else if play_hov {
        ACCENT_HI
    } else {
        bc
    };
    draw_btn_box(12, by, 34, bh, play_bg, play_border);
    if !active || st.paused || st.media_eof {
        draw_tri(25, by + 13, 6, false, WHITE);
    } else {
        fill_rect(24, by + 7, 3, 12, WHITE);
        fill_rect(31, by + 7, 3, 12, WHITE);
    }

    let rw_hov = in_rect(st.mouse_x, st.mouse_y, 50, by, 28, bh);
    draw_btn_box(50, by, 28, bh, if rw_hov { BTN_HI } else { BTN_BG }, bc);
    let tc = if active { WHITE } else { MUTED };
    draw_tri(58, by + 13, 5, true, tc);
    draw_tri(64, by + 13, 5, true, tc);

    let st_hov = in_rect(st.mouse_x, st.mouse_y, 82, by, 28, bh);
    draw_btn_box(
        82,
        by,
        28,
        bh,
        if st_hov {
            rgba(140, 38, 38, 255)
        } else {
            BTN_BG
        },
        bc,
    );
    fill_rect(91, by + 8, 10, 10, tc);

    let ff_hov = in_rect(st.mouse_x, st.mouse_y, 114, by, 28, bh);
    draw_btn_box(114, by, 28, bh, if ff_hov { BTN_HI } else { BTN_BG }, bc);
    draw_tri(122, by + 13, 5, false, tc);
    draw_tri(128, by + 13, 5, false, tc);

    let mut badge_x = 154usize;
    if st.playlist_len > 1 && l.mute_x > 218 {
        let pv_hov = in_rect(st.mouse_x, st.mouse_y, 146, by, 24, bh);
        draw_btn_box(146, by, 24, bh, if pv_hov { BTN_HI } else { BTN_BG }, bc);
        fill_rect(152, by + 8, 2, 10, WHITE);
        draw_tri(155, by + 13, 5, true, WHITE);

        let nx_hov = in_rect(st.mouse_x, st.mouse_y, 174, by, 24, bh);
        draw_btn_box(174, by, 24, bh, if nx_hov { BTN_HI } else { BTN_BG }, bc);
        draw_tri(181, by + 13, 5, false, WHITE);
        fill_rect(187, by + 8, 2, 10, WHITE);
        badge_x = 204;
    }

    if l.mute_x > badge_x + 44 {
        if st.playlist_len > 0 {
            let mut ib = [0u8; 5];
            format_index_badge(st.playlist_idx, st.playlist_len, &mut ib);
            draw_text(badge_x, by + 9, &ib, ACCENT_HI, 1);
        } else {
            let badge: &[u8] = if !active {
                b"WASOS"
            } else if st.media_opening {
                b"CARGANDO"
            } else if st.media_eof {
                b"FIN"
            } else if st.paused {
                b"PAUSA"
            } else if st.media_has_video {
                b"VIDEO"
            } else {
                b"AUDIO"
            };
            draw_text(badge_x, by + 9, badge, MUTED, 1);
        }
    }

    // Control de volumen y silencio (anclado a la derecha)
    draw_speaker(l.mute_x + 2, by + 13, st.volume_pct, active);
    let vy = by + 10;
    fill_rect(l.vol_x, vy, l.vol_w, 6, rgba(36, 46, 66, 255));
    let vfill = (l.vol_w * st.volume_pct as usize) / 100;
    if vfill > 0 {
        fill_rect(l.vol_x, vy, vfill, 6, if active { ACCENT } else { MUTED });
    }
    let vtx = (l.vol_x + vfill)
        .saturating_sub(3)
        .min(l.vol_x + l.vol_w.saturating_sub(6));
    fill_rect(vtx, vy - 2, 6, 10, WHITE);

    let hover_vol = in_rect(st.mouse_x, st.mouse_y, l.mute_x, by, l.vol_w + 26, bh);
    if (hover_vol || st.vol_dragging) && active {
        let mut vb = [0u8; 4];
        let vlen = format_vol_pct(st.volume_pct, &mut vb);
        let vw_box = vlen * 8 + 8;
        let vx_box = l.vol_x.saturating_sub(2).min(l.w.saturating_sub(vw_box + 4));
        let vy_box = l.bar_y.saturating_sub(18);
        fill_rect(vx_box, vy_box, vw_box, 15, PANEL_BG);
        draw_border(vx_box, vy_box, vw_box, 15, ACCENT);
        draw_text(vx_box + 4, vy_box + 4, &vb[..vlen], ACCENT_HI, 1);
    }

    // Botón de panel de lista (cuando hay playlist y cabe en la barra)
    if st.playlist_len > 0 && l.list_x < l.shuf_x {
        let ls_hov = in_rect(st.mouse_x, st.mouse_y, l.list_x, by, 34, bh);
        draw_btn_box(
            l.list_x,
            by,
            34,
            bh,
            if st.playlist_show {
                ACCENT_DIM
            } else if ls_hov {
                BTN_HI
            } else {
                BTN_BG
            },
            if st.playlist_show || ls_hov {
                ACCENT
            } else {
                bc
            },
        );
        draw_text(l.list_x + 5, by + 9, b"LST", WHITE, 1);
    }

    // Botón de modo aleatorio (cuando hay >= 2 pistas y cabe en la barra)
    if st.playlist_len > 1 && l.shuf_x < l.rep_x {
        let sh_hov = in_rect(st.mouse_x, st.mouse_y, l.shuf_x, by, 34, bh);
        draw_btn_box(
            l.shuf_x,
            by,
            34,
            bh,
            if st.shuffle {
                ACCENT_DIM
            } else if sh_hov {
                BTN_HI
            } else {
                BTN_BG
            },
            if st.shuffle || sh_hov { ACCENT } else { bc },
        );
        draw_text(l.shuf_x + 5, by + 9, b"ALE", WHITE, 1);
    }

    // Botón de modo de bucle (OFF / R:1 / R:A)
    let rep_hov = in_rect(st.mouse_x, st.mouse_y, l.rep_x, by, 40, bh);
    let rep_on = st.loop_mode != LOOP_OFF;
    draw_btn_box(
        l.rep_x,
        by,
        40,
        bh,
        if rep_on {
            ACCENT_DIM
        } else if rep_hov {
            BTN_HI
        } else {
            BTN_BG
        },
        if rep_on || rep_hov { ACCENT } else { bc },
    );
    draw_text(l.rep_x + 8, by + 9, loop_label(st.loop_mode), WHITE, 1);

    // Botón rápido de abrir carpeta (cuando cabe en la barra)
    if l.dir_x < l.open_x {
        let dr_hov = in_rect(st.mouse_x, st.mouse_y, l.dir_x, by, 44, bh);
        draw_btn_box(
            l.dir_x,
            by,
            44,
            bh,
            if dr_hov { ACCENT_DIM } else { BTN_BG },
            if dr_hov { ACCENT_HI } else { bc },
        );
        draw_text(l.dir_x + 6, by + 9, b"CARP", WHITE, 1);
    }

    let op_hov = in_rect(st.mouse_x, st.mouse_y, l.open_x, by, 64, bh);
    draw_btn_box(
        l.open_x,
        by,
        64,
        bh,
        if op_hov { ACCENT_DIM } else { BTN_BG },
        if op_hov { ACCENT_HI } else { ACCENT },
    );
    let mut r = 0usize;
    while r < 4 {
        fill_rect(l.open_x + 9 - r, by + 8 + r, r * 2 + 1, 1, WHITE);
        r += 1;
    }
    fill_rect(l.open_x + 6, by + 14, 7, 2, WHITE);
    draw_text(l.open_x + 18, by + 9, b"ABRIR", WHITE, 1);
}

pub unsafe fn present_ui() {
    let st = unsafe { &*STATE.0.get() };
    let fb = unsafe { &*UI_FB.0.get() };
    let _ = unsafe { surface_present(fb.as_ptr() as i32, st.ui_w as i32, st.ui_h as i32) };
}

pub unsafe fn present_solid(color: [u8; 4]) {
    fill_fb(rgba(color[0], color[1], color[2], color[3]));
    unsafe { present_ui() };
}

#[inline(never)]
pub fn render_home_ui(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    let scale = if l.w >= 420 { 2 } else { 1 };
    let top = l.bar_y.saturating_sub(152) / 2;
    fill_fb(BG_DARK);

    // Tarjeta central limpia de WasOS Media
    let card_w = (l.w.saturating_sub(40)).min(340);
    let card_x = l.w.saturating_sub(card_w) / 2;
    let card_y = top.saturating_sub(12);
    let card_h = 192.min(l.bar_y.saturating_sub(card_y + 4));
    fill_rect(card_x, card_y, card_w, card_h, PANEL_BG);
    draw_border(card_x, card_y, card_w, card_h, BORDER);

    draw_wasos_emblem(l.w / 2, top);
    draw_centered(top + 48, b"WASOS MEDIA", WHITE, scale);
    draw_centered(top + 72, b"MP4 / WEBM / M4A / MP3", ACCENT_HI, 1);

    let bx = l.w.saturating_sub(160) / 2;
    let by = top + 92;
    let hov = in_rect(st.mouse_x, st.mouse_y, bx, by, 160, 32);
    draw_btn_box(
        bx,
        by,
        160,
        32,
        if hov { ACCENT } else { ACCENT_DIM },
        if hov { WHITE } else { ACCENT },
    );
    draw_centered(by + 12, b"ABRIR ARCHIVO", WHITE, 1);

    let fby = top + 130;
    let fhov = in_rect(st.mouse_x, st.mouse_y, bx, fby, 160, 28);
    draw_btn_box(
        bx,
        fby,
        160,
        28,
        if fhov { BTN_HI } else { BTN_BG },
        if fhov { ACCENT_HI } else { ACCENT },
    );
    draw_centered(fby + 10, b"ABRIR CARPETA", WHITE, 1);

    let (status_txt, status_col) = match st.pick_status {
        1 => (&b"ABRIENDO SELECTOR..."[..], ACCENT_HI),
        2 => (&b"CANCELADO O DENEGADO"[..], rgba(248, 113, 113, 255)),
        3 => (&b"CARPETA SIN MEDIA"[..], rgba(248, 113, 113, 255)),
        _ => (&b"O: ARCHIVO  F: CARPETA"[..], MUTED),
    };
    draw_centered(fby + 36, status_txt, status_col, 1);
    draw_transport_bar(st, false);
    // Conserva el píxel marcador comprobado por `progressive_av_sync_playback`.
    unsafe {
        (*UI_FB.0.get())[0] = rgba(28, 86, 122, 255);
    }
}

pub fn playlist_max_rows(ui_h: usize) -> usize {
    let bar_y = ui_h.saturating_sub(BAR_H);
    let py = 34usize;
    (bar_y.saturating_sub(py + 30) / 18).clamp(1, 10)
}

pub fn playlist_panel_rect(st: &State) -> (usize, usize, usize, usize, usize) {
    let l = layout(st.ui_w, st.ui_h);
    let pw = if l.w >= 480 { 220 } else { 156 };
    let px = l.w.saturating_sub(pw + 8);
    let py = 34usize;
    let max_rows = playlist_max_rows(st.ui_h);
    let visible = st.playlist_len.min(max_rows);
    let max_scroll = st.playlist_len.saturating_sub(max_rows);
    let start = st.playlist_scroll.min(max_scroll);
    (px, py, pw, start, visible)
}

pub fn hit_playlist_panel(st: &State, mx: usize, my: usize) -> bool {
    if st.playlist_len == 0 || !st.playlist_show {
        return false;
    }
    let (px, py, pw, _, visible) = playlist_panel_rect(st);
    let ph = 24 + visible * 18;
    in_rect(mx, my, px, py, pw, ph)
}

#[inline(never)]
pub fn draw_playlist_panel(st: &State) {
    if st.playlist_len == 0 {
        return;
    }
    let (px, py, pw, start, visible) = playlist_panel_rect(st);
    let ph = 24 + visible * 18;
    fill_rect(px, py, pw, ph, PANEL_BG);
    draw_border(px, py, pw, ph, ACCENT);
    draw_text(px + 8, py + 7, b"LISTA", ACCENT_HI, 1);
    let mut ib = [0u8; 5];
    format_index_badge(st.playlist_idx, st.playlist_len, &mut ib);
    draw_text(px + pw.saturating_sub(48), py + 7, &ib, MUTED, 1);
    fill_rect(px + 4, py + 19, pw.saturating_sub(8), 1, BORDER);

    let max_chars = (pw.saturating_sub(18)) / 8;
    let names = unsafe { &*PLAYLIST_NAMES.0.get() };
    let lens = unsafe { &*PLAYLIST_LENS.0.get() };
    let mut row = 0usize;
    while row < visible {
        let idx = start + row;
        let ry = py + 23 + row * 18;
        let is_cur = idx == st.playlist_idx;
        let hov = in_rect(st.mouse_x, st.mouse_y, px + 2, ry, pw - 4, 17);
        if is_cur {
            fill_rect(px + 2, ry, pw - 4, 17, rgba(56, 189, 248, 88));
        } else if hov {
            fill_rect(px + 2, ry, pw - 4, 17, rgba(255, 255, 255, 24));
        }
        let nlen = (lens[idx] as usize).min(max_chars);
        draw_text(
            px + 8,
            ry + 5,
            &names[idx][..nlen],
            if is_cur { WHITE } else { MUTED },
            1,
        );
        row += 1;
    }
}

pub fn hit_playlist_row(st: &State, mx: usize, my: usize) -> Option<usize> {
    if st.playlist_len == 0 || !st.playlist_show {
        return None;
    }
    let (px, py, pw, start, visible) = playlist_panel_rect(st);
    let mut row = 0usize;
    while row < visible {
        let ry = py + 23 + row * 18;
        if in_rect(mx, my, px + 2, ry, pw - 4, 17) {
            return Some(start + row);
        }
        row += 1;
    }
    None
}

#[inline(never)]
pub fn draw_osd_toast(st: &State, y: usize) {
    if st.toast_timer_ms == 0 || st.toast_kind == TOAST_NONE {
        return;
    }
    let mut buf = [0u8; 20];
    let mut len = 0usize;
    match st.toast_kind {
        TOAST_VOL => {
            buf[..4].copy_from_slice(b"VOL ");
            let mut vb = [0u8; 4];
            let vn = format_vol_pct(st.volume_pct, &mut vb);
            buf[4..4 + vn].copy_from_slice(&vb[..vn]);
            len = 4 + vn;
        }
        TOAST_MUTE => {
            let s = b"SILENCIO";
            buf[..s.len()].copy_from_slice(s);
            len = s.len();
        }
        TOAST_SEEK_FWD => {
            let s = b"+5S";
            buf[..s.len()].copy_from_slice(s);
            len = s.len();
        }
        TOAST_SEEK_BACK => {
            let s = b"-5S";
            buf[..s.len()].copy_from_slice(s);
            len = s.len();
        }
        TOAST_LOOP => {
            let s: &[u8] = match st.loop_mode {
                LOOP_ONE => b"BUCLE: 1",
                LOOP_ALL => b"BUCLE: LISTA",
                _ => b"BUCLE: OFF",
            };
            buf[..s.len()].copy_from_slice(s);
            len = s.len();
        }
        TOAST_SHUFFLE => {
            let s: &[u8] = if st.shuffle {
                b"ALEATORIO: ON"
            } else {
                b"ALEATORIO: OFF"
            };
            buf[..s.len()].copy_from_slice(s);
            len = s.len();
        }
        TOAST_JUMP => {
            let mut tb = [0u8; 7];
            let tn = format_time(st.media_pos_ms / 1000, &mut tb);
            buf[..tn].copy_from_slice(&tb[..tn]);
            len = tn;
        }
        _ => {}
    }
    if len == 0 {
        return;
    }
    let bw = len * 8 + 14;
    fill_rect(10, y, bw, 20, PANEL_BG);
    draw_border(10, y, bw, 20, ACCENT);
    draw_text(17, y + 6, &buf[..len], ACCENT_HI, 1);
}

#[inline(never)]
pub fn render_audio_ui(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    let scale = if l.w >= 420 { 2 } else { 1 };
    let show_list = st.playlist_len > 0 && st.playlist_show;
    let content_w = if show_list {
        let (px, _, _, _, _) = playlist_panel_rect(st);
        px.max(160)
    } else {
        l.w
    };
    let cx = content_w / 2;
    let top = l.bar_y.saturating_sub(156) / 2;
    fill_fb(BG_DARK);
    draw_wasos_emblem(cx, top);

    // Visualizador de espectro de 12 barras centradas en cian WasOS
    let bars = 12usize;
    let bar_w = 6usize;
    let gap = 4usize;
    let eq_w = bars * bar_w + (bars - 1) * gap;
    let eq_x = cx.saturating_sub(eq_w / 2);
    let eq_base = top + 86;
    let tick = (st.media_pos_ms / 90) as usize;
    let mut b = 0usize;
    while b < bars {
        let eh = if st.media_opening || st.media_eof || st.paused {
            4
        } else {
            let phase = (tick.wrapping_mul(5) + b.wrapping_mul(7)) % 16;
            let wave = if phase < 8 { phase } else { 15 - phase };
            let center_boost = if (4..8).contains(&b) { 10 } else { 4 };
            6 + wave * 3 + center_boost
        }
        .min(36);
        let bx = eq_x + b * (bar_w + gap);
        let by = eq_base - eh;
        fill_rect(bx, eq_base - 4, bar_w, 4, ACCENT_DIM);
        if eh > 4 {
            fill_rect(bx, by, bar_w, eh - 4, ACCENT);
        }
        fill_rect(bx, by, bar_w, 2, ACCENT_HI);
        b += 1;
    }

    let mut ts = [0u8; 7];
    let tlen = format_time(st.media_pos_ms / 1000, &mut ts);
    if has_duration(st) {
        let mut ds = [0u8; 7];
        let dlen = format_time(st.media_duration_ms / 1000, &mut ds);
        let tw = tlen * 8 * scale;
        draw_text(cx.saturating_sub(tw / 2), top + 96, &ts[..tlen], WHITE, scale);
        let mut sub = [0u8; 10];
        sub[0] = b'/';
        sub[1] = b' ';
        sub[2..2 + dlen].copy_from_slice(&ds[..dlen]);
        let slen = 2 + dlen;
        draw_text(cx.saturating_sub(slen * 4), top + 114, &sub[..slen], MUTED, 1);
    } else {
        let tw = tlen * 8 * scale;
        draw_text(cx.saturating_sub(tw / 2), top + 98, &ts[..tlen], WHITE, scale);
    }

    let status_txt = if st.media_opening {
        &b"CARGANDO..."[..]
    } else if st.media_eof {
        &b"FINALIZADO"[..]
    } else if st.paused {
        &b"EN PAUSA"[..]
    } else {
        &b"AUDIO"[..]
    };
    draw_text(
        cx.saturating_sub(status_txt.len() * 4),
        top + 128,
        status_txt,
        MUTED,
        1,
    );
    if st.playlist_len > 0 {
        let names = unsafe { &*PLAYLIST_NAMES.0.get() };
        let lens = unsafe { &*PLAYLIST_LENS.0.get() };
        let max_c = (content_w.saturating_sub(16)) / 8;
        let nlen = (lens[st.playlist_idx] as usize).min(max_c);
        draw_text(
            cx.saturating_sub(nlen * 4),
            top + 142,
            &names[st.playlist_idx][..nlen],
            ACCENT_HI,
            1,
        );
    }
    if show_list {
        draw_playlist_panel(st);
    }
    draw_osd_toast(st, 12);
    draw_transport_bar(st, true);
}

#[inline(never)]
pub fn render_video_overlay(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    fill_fb(rgba(0, 0, 0, 0));

    // Barra superior OSD discreta con título y resolución
    fill_rect(0, 0, l.w, 26, PANEL_BG);
    fill_rect(0, 26, l.w, 1, BORDER);
    if st.playlist_len > 0 {
        let names = unsafe { &*PLAYLIST_NAMES.0.get() };
        let lens = unsafe { &*PLAYLIST_LENS.0.get() };
        let max_c = l.w.saturating_sub(110) / 8;
        let nlen = (lens[st.playlist_idx] as usize).min(max_c);
        draw_text(10, 9, &names[st.playlist_idx][..nlen], WHITE, 1);
    } else {
        draw_text(10, 9, b"WASOS MEDIA", ACCENT_HI, 1);
    }
    if st.vid_w > 0 && st.vid_h > 0 {
        let mut rb = [0u8; 21];
        let mut nb = [0u8; 10];
        let wn = format_u32_dec(st.vid_w, &mut nb);
        rb[..wn].copy_from_slice(&nb[..wn]);
        rb[wn] = b'X';
        let hn = format_u32_dec(st.vid_h, &mut nb);
        rb[wn + 1..wn + 1 + hn].copy_from_slice(&nb[..hn]);
        let rlen = wn + 1 + hn;
        let rx = l.w.saturating_sub(rlen * 8 + 10);
        draw_text(rx, 9, &rb[..rlen], MUTED, 1);
    }

    let cy = l.bar_y / 2;
    if st.media_opening {
        draw_btn_box(
            l.w.saturating_sub(120) / 2,
            cy.saturating_sub(15),
            120,
            30,
            PANEL_BG,
            ACCENT,
        );
        draw_centered(cy.saturating_sub(4), b"CARGANDO...", WHITE, 1);
    } else if st.paused && !st.media_eof {
        draw_btn_box(
            l.w.saturating_sub(52) / 2,
            cy.saturating_sub(23),
            52,
            46,
            PANEL_BG,
            ACCENT,
        );
        draw_tri(l.w / 2 - 6, cy, 11, false, WHITE);
    }
    if st.playlist_len > 0 && st.playlist_show {
        draw_playlist_panel(st);
    }
    draw_osd_toast(st, 34);
    draw_transport_bar(st, true);
}

#[inline(never)]
pub fn render_error_ui(st: &State) {
    let (w, h) = (st.ui_w, st.ui_h);
    let scale = if w >= 420 { 2 } else { 1 };
    let cy = h / 2;
    // Mantiene el píxel (0, 0) en [120, 24, 24, 255] para `wait_for_error_frame`.
    fill_fb(rgba(120, 24, 24, 255));
    draw_centered(cy.saturating_sub(62), b"ERROR", WHITE, scale);
    draw_centered(
        cy.saturating_sub(32),
        b"NO COMPATIBLE",
        rgba(240, 185, 185, 255),
        1,
    );
    draw_btn_box(
        w.saturating_sub(160) / 2,
        cy,
        160,
        34,
        rgba(60, 16, 16, 255),
        WHITE,
    );
    draw_centered(cy + 13, b"ABRIR ARCHIVO", WHITE, 1);
    draw_centered(cy + 50, b"O: ABRIR", rgba(240, 196, 196, 255), 1);
}

#[inline(never)]
pub fn fit_ui_size(width: usize, height: usize) -> (usize, usize) {
    let mut w = width.max(1) as u64;
    let mut h = height.max(1) as u64;
    if w > MAX_UI_W as u64 {
        h = (h * MAX_UI_W as u64) / w;
        w = MAX_UI_W as u64;
    }
    if h > MAX_UI_H as u64 {
        w = (w * MAX_UI_H as u64) / h;
        h = MAX_UI_H as u64;
    }
    (
        (w as usize).clamp(320, MAX_UI_W),
        (h as usize).clamp(200, MAX_UI_H),
    )
}
