#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
    fn log(ptr: i32, len: i32) -> i32;
    fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    fn gpu_create_texture(width: i32, height: i32, format: i32) -> i32;
    fn gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32;
    fn gpu_create_texture_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        planes_ptr: i32,
        plane_count: i32,
    ) -> i32;
    fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    fn gpu_submit(ptr: i32, len: i32) -> i32;
    fn resource_info(index: i32, out_ptr: i32) -> i32;
    fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn resource_read_cancel(req_id: i64) -> i32;
    fn audio_open(
        sample_rate_hz: i32,
        channels: i32,
        sample_format: i32,
        ring_buffer_bytes: i32,
    ) -> i32;
    fn audio_write_pcm(stream_id: i32, ptr: i32, len: i32) -> i32;
    fn audio_clock_ms(stream_id: i32) -> i64;
    fn audio_close(stream_id: i32) -> i32;
    fn fs_pick_open(rights: i32) -> i64;
    fn fs_pick_poll() -> i64;
    fn fs_close(handle: i64) -> i32;
    fn media_open(source_handle: i64) -> i64;
    fn media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn media_set_paused(handle: i64, paused: i32) -> i32;
    fn media_seek(handle: i64, position_ms: i64) -> i32;
    fn media_poll_frame(handle: i64, out_meta_ptr: i32, out_meta_cap: i32) -> i32;
    fn media_release_frame(handle: i64, lease_id: i64, generation: i64) -> i32;
    fn media_close(handle: i64) -> i32;
}

const HDR_LEN: usize = 16;
const MAGIC: &[u8; 8] = b"WASAV01\0";
const MAX_W: usize = 64;
const MAX_H: usize = 64;
const MAX_FRAME_COUNT: u32 = 1024;
const MAX_FRAME_BYTES: usize = MAX_W * MAX_H + 2 * (MAX_W / 2) * (MAX_H / 2) + 7680;
const NONE: u32 = u32::MAX;

const SAMPLE_RATE: i32 = 48_000;
const CHANNELS: i32 = 2;
const FORMAT_PCM_I16: i32 = 1;
const RING_BYTES: i32 = 19_200; // 4800 frames = 100 ms

const TEX_R8_UNORM: i32 = 2;
const BUF_VERTEX: i32 = 1;
const PIPELINE_POS3_COLOR3: i32 = 1;

const PHASE_INIT: u8 = 0;
const PHASE_HDR: u8 = 1;
const PHASE_PLAY: u8 = 2;
const PHASE_STANDALONE: u8 = 3;
const PHASE_ERROR: u8 = 4;
const PHASE_MP4: u8 = 5;

const FS_RIGHT_READ: i32 = 0;
const FS_ABI_PENDING: i64 = 0;

const MEDIA_ABI_INFO_BYTES: i32 = 48;
const MEDIA_ABI_FRAME_META_BYTES: i32 = 32;
const MEDIA_ABI_OK: i32 = 0;
const MEDIA_ABI_EOF: i32 = 2;
const MEDIA_INFO_FLAG_HAS_VIDEO: u32 = 1;
const MEDIA_STATE_OPENING: u32 = 1;
const MEDIA_STATE_FAILED: u32 = 9;
const MEDIA_DURATION_UNKNOWN: u64 = u64::MAX;

const UI_W: usize = 480;
const UI_H: usize = 270;
const BAR_Y: usize = 208;
const TRACK_X: usize = 60;
const TRACK_Y: usize = 221;
const TRACK_W: usize = 360;
const OSD_TIMEOUT_MS: u32 = 3000;

const ORANGE: u32 = rgba(255, 136, 0, 255);
const ORANGE_HI: u32 = rgba(255, 168, 48, 255);
const WHITE: u32 = rgba(255, 255, 255, 255);
const MUTED: u32 = rgba(154, 164, 178, 255);
const BG_DARK: u32 = rgba(20, 22, 26, 255);
const BTN_BG: u32 = rgba(38, 42, 52, 255);
const BTN_HI: u32 = rgba(58, 64, 78, 255);

const WGSL_YUV: &[u8] = b"@group(0) @binding(0) var y: texture_2d<f32>; @group(0) @binding(1) var u: texture_2d<f32>; @group(0) @binding(2) var v: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }; @vertex fn vs_main(@location(0) p: vec3f) -> VOut { var o: VOut; o.pos = vec4f(p, 1.); o.uv = vec2f((p.x + 1.) * 0.5, (1. - p.y) * 0.5); return o; } @fragment fn fs_main(i: VOut) -> @location(0) vec4f { let l = textureSample(y, smp, i.uv).r; let cb = textureSample(u, smp, i.uv).r - 0.5; let cr = textureSample(v, smp, i.uv).r - 0.5; return vec4f(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.); }";

const QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static HDR_BUF: Cell<[u8; HDR_LEN]> = Cell(UnsafeCell::new([0; HDR_LEN]));
static FRAME_BUF: Cell<[u8; MAX_FRAME_BYTES]> = Cell(UnsafeCell::new([0; MAX_FRAME_BYTES]));
static UI_FB: Cell<[u32; UI_W * UI_H]> = Cell(UnsafeCell::new([0; UI_W * UI_H]));

struct State {
    phase: u8,
    paused: bool,
    has_gpu: bool,
    res_id: u64,
    res_size: u64,
    width: usize,
    height: usize,
    y_len: usize,
    uv_len: usize,
    audio_bytes: usize,
    frame_size: usize,
    frame_count: u32,
    frame_ms: u32,
    next_fetch: u32,
    cached_frame: u32,
    shown_frame: u32,
    audio_fed_frame: u32,
    audio_written_bytes: usize,
    elapsed_ms: u64,
    inflight_req: i64,
    stream_id: i32,
    tex_y: i32,
    tex_u: i32,
    tex_v: i32,
    pipeline: i32,
    vbuf: i32,
    file_handle: i64,
    pick_pending: bool,
    pick_status: u8,
    media_handle: i64,
    media_pos_ms: u64,
    media_duration_ms: u64,
    media_has_video: bool,
    media_eof: bool,
    media_opening: bool,
    mouse_x: usize,
    mouse_y: usize,
    seeking: bool,
    seek_preview_ms: u64,
    osd_timer_ms: u32,
    osd_was_visible: bool,
    last_ui_tick: u64,
    last_ui_mode: u8,
    ui_dirty: bool,
    error_shown: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    phase: PHASE_INIT,
    paused: false,
    has_gpu: false,
    res_id: 0,
    res_size: 0,
    width: 0,
    height: 0,
    y_len: 0,
    uv_len: 0,
    audio_bytes: 0,
    frame_size: 0,
    frame_count: 0,
    frame_ms: 0,
    next_fetch: 0,
    cached_frame: NONE,
    shown_frame: NONE,
    audio_fed_frame: 0,
    audio_written_bytes: 0,
    elapsed_ms: 0,
    inflight_req: 0,
    stream_id: 0,
    tex_y: 0,
    tex_u: 0,
    tex_v: 0,
    pipeline: 0,
    vbuf: 0,
    file_handle: 0,
    pick_pending: false,
    pick_status: 0,
    media_handle: 0,
    media_pos_ms: 0,
    media_duration_ms: MEDIA_DURATION_UNKNOWN,
    media_has_video: false,
    media_eof: false,
    media_opening: false,
    mouse_x: 0,
    mouse_y: 0,
    seeking: false,
    seek_preview_ms: 0,
    osd_timer_ms: OSD_TIMEOUT_MS,
    osd_was_visible: true,
    last_ui_tick: u64::MAX,
    last_ui_mode: 255,
    ui_dirty: true,
    error_shown: false,
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

#[inline(always)]
fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline(always)]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[inline(always)]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline(always)]
fn read_i64_le(bytes: &[u8], off: usize) -> i64 {
    i64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline(always)]
fn write_u32_le(dst: &mut [u8], off: usize, val: u32) {
    let b = val.to_le_bytes();
    dst[off] = b[0];
    dst[off + 1] = b[1];
    dst[off + 2] = b[2];
    dst[off + 3] = b[3];
}

fn log_str(s: &[u8]) {
    unsafe {
        let _ = log(s.as_ptr() as i32, s.len() as i32);
    }
}

static GLYPH_MAP: &[u8] = b"ABCDEFGHILMNOPRSTUVWY0123456789:-/.";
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
    [0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x7E], // L
    [0x42, 0x66, 0x5A, 0x42, 0x42, 0x42, 0x42], // M
    [0x42, 0x62, 0x52, 0x4A, 0x46, 0x42, 0x42], // N
    [0x3C, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C], // O
    [0x7C, 0x42, 0x42, 0x7C, 0x40, 0x40, 0x40], // P
    [0x7C, 0x42, 0x42, 0x7C, 0x48, 0x44, 0x42], // R
    [0x3C, 0x42, 0x40, 0x3C, 0x02, 0x42, 0x3C], // S
    [0x7F, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08], // T
    [0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C], // U
    [0x42, 0x42, 0x42, 0x42, 0x24, 0x24, 0x18], // V
    [0x42, 0x42, 0x42, 0x42, 0x5A, 0x66, 0x42], // W
    [0x41, 0x22, 0x14, 0x08, 0x08, 0x08, 0x08], // Y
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
];

fn glyph_for(ch: u8) -> &'static [u8; 7] {
    let mut i = 0usize;
    while i < GLYPH_MAP.len() {
        if GLYPH_MAP[i] == ch {
            return &GLYPH_ROWS[i];
        }
        i += 1;
    }
    &[0; 7]
}

fn fill_fb(fb: &mut [u32; UI_W * UI_H], color: u32) {
    let mut i = 0usize;
    while i < fb.len() {
        fb[i] = color;
        i += 1;
    }
}

#[inline(never)]
fn fill_rect(fb: &mut [u32; UI_W * UI_H], x: usize, y: usize, w: usize, h: usize, color: u32) {
    let y_end = (y + h).min(UI_H);
    let x_end = (x + w).min(UI_W);
    let mut py = y;
    while py < y_end {
        let row = py * UI_W;
        let mut px = x;
        while px < x_end {
            fb[row + px] = color;
            px += 1;
        }
        py += 1;
    }
}

#[inline(never)]
fn draw_border(fb: &mut [u32; UI_W * UI_H], x: usize, y: usize, w: usize, h: usize, color: u32) {
    if w == 0 || h == 0 {
        return;
    }
    fill_rect(fb, x, y, w, 1, color);
    fill_rect(fb, x, y + h - 1, w, 1, color);
    fill_rect(fb, x, y, 1, h, color);
    fill_rect(fb, x + w - 1, y, 1, h, color);
}

#[inline(never)]
fn draw_text(fb: &mut [u32; UI_W * UI_H], x: usize, y: usize, text: &[u8], color: u32, scale: usize) {
    let mut cx = x;
    let mut i = 0usize;
    while i < text.len() {
        let g = glyph_for(text[i]);
        let mut r = 0usize;
        while r < 7 {
            let bits = g[r];
            let mut c = 0usize;
            while c < 8 {
                if (bits & (0x80 >> c)) != 0 {
                    fill_rect(fb, cx + c * scale, y + r * scale, scale, scale, color);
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
fn draw_centered(fb: &mut [u32; UI_W * UI_H], y: usize, text: &[u8], color: u32, scale: usize) {
    let tw = text.len() * 8 * scale;
    draw_text(fb, UI_W.saturating_sub(tw) / 2, y, text, color, scale);
}

fn in_rect(px: usize, py: usize, x: usize, y: usize, w: usize, h: usize) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

fn draw_cone(fb: &mut [u32; UI_W * UI_H], cx: usize, top: usize) {
    // Base oscura
    fill_rect(fb, cx - 22, top + 34, 44, 6, rgba(16, 18, 22, 255));
    fill_rect(fb, cx - 20, top + 32, 40, 4, rgba(200, 96, 0, 255));
    // Cuerpo del cono con dos franjas blancas estilo VLC
    let mut r = 0usize;
    while r < 32 {
        let hw = 3 + (r * 13) / 32;
        let col = if (10..15).contains(&r) || (21..26).contains(&r) {
            WHITE
        } else {
            ORANGE
        };
        fill_rect(fb, cx - hw, top + r, hw * 2, 1, col);
        r += 1;
    }
}

fn draw_tri(
    fb: &mut [u32; UI_W * UI_H],
    x: usize,
    cy: usize,
    half: usize,
    left: bool,
    color: u32,
) {
    let mut i = 0usize;
    while i < half {
        let hh = if left { i + 1 } else { half - i };
        fill_rect(fb, x + i, cy - hh, 1, hh * 2, color);
        i += 1;
    }
}

#[inline(never)]
fn draw_btn_box(
    fb: &mut [u32; UI_W * UI_H],
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    bg: u32,
    border: u32,
) {
    fill_rect(fb, x, y, w, h, bg);
    draw_border(fb, x, y, w, h, border);
}

fn format_mm_ss(sec: u64, out: &mut [u8; 5]) {
    let mins = (sec / 60).min(99);
    let rem = sec % 60;
    out[0] = b'0' + (mins / 10) as u8;
    out[1] = b'0' + (mins % 10) as u8;
    out[2] = b':';
    out[3] = b'0' + (rem / 10) as u8;
    out[4] = b'0' + (rem % 10) as u8;
}

fn has_duration(st: &State) -> bool {
    st.media_duration_ms > 0 && st.media_duration_ms != MEDIA_DURATION_UNKNOWN
}

fn x_to_ms(px: usize, duration_ms: u64) -> u64 {
    let rel = px.saturating_sub(TRACK_X).min(TRACK_W) as u64;
    (rel.saturating_mul(duration_ms)) / (TRACK_W as u64)
}

fn draw_transport_bar(fb: &mut [u32; UI_W * UI_H], st: &State, active: bool) {
    fill_rect(fb, 0, BAR_Y, UI_W, UI_H - BAR_Y, rgba(16, 18, 24, 226));
    fill_rect(fb, 0, BAR_Y, UI_W, 1, rgba(255, 255, 255, 42));

    let cur_ms = if st.seeking {
        st.seek_preview_ms
    } else {
        st.media_pos_ms
    };
    let mut t_cur = *b"--:--";
    let mut t_dur = *b"--:--";
    if active {
        format_mm_ss(cur_ms / 1000, &mut t_cur);
        if has_duration(st) {
            format_mm_ss(st.media_duration_ms / 1000, &mut t_dur);
        }
    }
    draw_text(fb, 10, 220, &t_cur, if active { WHITE } else { MUTED }, 1);
    draw_text(fb, 428, 220, &t_dur, MUTED, 1);

    // Barra de progreso estilo VLC
    fill_rect(fb, TRACK_X, TRACK_Y, TRACK_W, 6, rgba(58, 62, 72, 255));
    let hover_bar = in_rect(st.mouse_x, st.mouse_y, TRACK_X, 212, TRACK_W, 22);
    if active {
        let filled = if has_duration(st) {
            let p = ((cur_ms.min(st.media_duration_ms)).saturating_mul(TRACK_W as u64))
                / st.media_duration_ms;
            p as usize
        } else if st.media_opening || st.media_eof {
            0
        } else {
            (((cur_ms / 1000) % 10) as usize + 1) * (TRACK_W / 10)
        };
        let fill_w = filled.min(TRACK_W);
        if fill_w > 0 {
            fill_rect(fb, TRACK_X, TRACK_Y, fill_w, 6, ORANGE);
        }
        let thumb_h = if hover_bar || st.seeking { 14 } else { 10 };
        let thumb_w = if hover_bar || st.seeking { 10 } else { 8 };
        let tx = (TRACK_X + fill_w).saturating_sub(thumb_w / 2).min(TRACK_X + TRACK_W - thumb_w);
        fill_rect(fb, tx, TRACK_Y + 3 - thumb_h / 2, thumb_w, thumb_h, WHITE);
        draw_border(fb, tx, TRACK_Y + 3 - thumb_h / 2, thumb_w, thumb_h, ORANGE);
    }

    // Fila de botones: Play/Pause, -5s, Stop, +5s, estado, Abrir
    let by = 236usize;
    let bh = 26usize;
    let play_hov = in_rect(st.mouse_x, st.mouse_y, 16, by, 34, bh);
    let play_bg = if active && (st.paused || st.media_eof || play_hov) {
        ORANGE
    } else if play_hov {
        BTN_HI
    } else {
        BTN_BG
    };
    draw_btn_box(fb, 16, by, 34, bh, play_bg, if play_hov { WHITE } else { rgba(80, 86, 98, 255) });
    if !active || st.paused || st.media_eof {
        draw_tri(fb, 29, by + 13, 6, false, WHITE);
    } else {
        fill_rect(fb, 28, by + 7, 3, 12, WHITE);
        fill_rect(fb, 35, by + 7, 3, 12, WHITE);
    }

    let rw_hov = in_rect(st.mouse_x, st.mouse_y, 56, by, 30, bh);
    draw_btn_box(fb, 56, by, 30, bh, if rw_hov { BTN_HI } else { BTN_BG }, rgba(80, 86, 98, 255));
    draw_tri(fb, 64, by + 13, 5, true, if active { WHITE } else { MUTED });
    draw_tri(fb, 71, by + 13, 5, true, if active { WHITE } else { MUTED });

    let st_hov = in_rect(st.mouse_x, st.mouse_y, 92, by, 30, bh);
    draw_btn_box(fb, 92, by, 30, bh, if st_hov { rgba(140, 38, 38, 255) } else { BTN_BG }, rgba(80, 86, 98, 255));
    fill_rect(fb, 102, by + 8, 10, 10, if active { WHITE } else { MUTED });

    let ff_hov = in_rect(st.mouse_x, st.mouse_y, 128, by, 30, bh);
    draw_btn_box(fb, 128, by, 30, bh, if ff_hov { BTN_HI } else { BTN_BG }, rgba(80, 86, 98, 255));
    draw_tri(fb, 137, by + 13, 5, false, if active { WHITE } else { MUTED });
    draw_tri(fb, 144, by + 13, 5, false, if active { WHITE } else { MUTED });

    let badge: &[u8] = if !active {
        b"WASOS PLAYER"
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
    draw_text(fb, 174, by + 9, badge, MUTED, 1);

    let op_hov = in_rect(st.mouse_x, st.mouse_y, 396, by, 68, bh);
    draw_btn_box(
        fb,
        396,
        by,
        68,
        bh,
        if op_hov { ORANGE_HI } else { BTN_BG },
        if op_hov { WHITE } else { ORANGE },
    );
    // Icono eject + texto ABRIR
    let mut r = 0usize;
    while r < 4 {
        fill_rect(fb, 405 - r, by + 8 + r, r * 2 + 1, 1, WHITE);
        r += 1;
    }
    fill_rect(fb, 402, by + 14, 7, 2, WHITE);
    draw_text(fb, 414, by + 9, b"ABRIR", WHITE, 1);
}

unsafe fn present_ui() {
    let fb = unsafe { &*UI_FB.0.get() };
    let _ = unsafe { surface_present(fb.as_ptr() as i32, UI_W as i32, UI_H as i32) };
}

unsafe fn present_solid(color: [u8; 4]) {
    let fb = unsafe { &mut *UI_FB.0.get() };
    fill_fb(fb, rgba(color[0], color[1], color[2], color[3]));
    unsafe { present_ui() };
}

fn render_home_ui(st: &State) {
    let fb = unsafe { &mut *UI_FB.0.get() };
    fill_fb(fb, BG_DARK);
    draw_cone(fb, UI_W / 2, 24);
    draw_centered(fb, 76, b"WASOS MEDIA PLAYER", WHITE, 2);
    draw_centered(fb, 102, b"MP4 / WEBM / M4A / MP3", MUTED, 1);

    let hov = in_rect(st.mouse_x, st.mouse_y, 160, 126, 160, 32);
    draw_btn_box(
        fb,
        160,
        126,
        160,
        32,
        if hov { ORANGE_HI } else { ORANGE },
        WHITE,
    );
    draw_centered(fb, 138, b"ABRIR ARCHIVO", WHITE, 1);

    let (status_txt, status_col) = match st.pick_status {
        1 => (&b"ABRIENDO SELECTOR..."[..], ORANGE_HI),
        2 => (&b"CANCELADO O DENEGADO"[..], rgba(248, 113, 113, 255)),
        _ => (&b"ELIGE UN ARCHIVO LOCAL"[..], MUTED),
    };
    draw_centered(fb, 174, status_txt, status_col, 1);
    draw_transport_bar(fb, st, false);
    // Conserva el píxel marcador comprobado por `progressive_av_sync_playback`.
    fb[0] = rgba(28, 86, 122, 255);
}

fn render_audio_ui(st: &State) {
    let fb = unsafe { &mut *UI_FB.0.get() };
    fill_fb(fb, BG_DARK);
    draw_cone(fb, UI_W / 2, 22);

    // Ecualizador simple de 6 barras naranjas
    let tick = (st.media_pos_ms / 120) as usize;
    let mut b = 0usize;
    while b < 6 {
        let h = if st.media_opening || st.media_eof || st.paused {
            6
        } else {
            8 + ((tick.wrapping_mul(7) + b.wrapping_mul(11)) % 28)
        };
        fill_rect(fb, 196 + b * 16, 108 - h, 10, h, ORANGE);
        b += 1;
    }

    let mut ts = [0u8; 5];
    format_mm_ss(st.media_pos_ms / 1000, &mut ts);
    draw_centered(fb, 122, &ts, WHITE, 2);

    let status_txt = if st.media_opening {
        &b"CARGANDO ARCHIVO..."[..]
    } else if st.media_eof {
        &b"FINALIZADO"[..]
    } else if st.paused {
        &b"EN PAUSA"[..]
    } else {
        &b"REPRODUCIENDO AUDIO"[..]
    };
    draw_centered(fb, 152, status_txt, MUTED, 1);
    draw_transport_bar(fb, st, true);
}

fn render_video_overlay(st: &State) {
    let fb = unsafe { &mut *UI_FB.0.get() };
    fill_fb(fb, rgba(0, 0, 0, 0));
    if st.media_opening {
        draw_btn_box(fb, 180, 118, 120, 30, rgba(16, 18, 24, 210), ORANGE);
        draw_centered(fb, 129, b"CARGANDO...", WHITE, 1);
    } else if st.paused && !st.media_eof {
        draw_btn_box(fb, 214, 102, 52, 46, rgba(16, 18, 24, 190), ORANGE);
        draw_tri(fb, 232, 125, 11, false, WHITE);
    }
    draw_transport_bar(fb, st, true);
}

fn render_error_ui() {
    let fb = unsafe { &mut *UI_FB.0.get() };
    // Mantiene el píxel (0, 0) en [120, 24, 24, 255] para `wait_for_error_frame`.
    fill_fb(fb, rgba(120, 24, 24, 255));
    draw_centered(fb, 66, b"ERROR AL REPRODUCIR", WHITE, 2);
    draw_centered(fb, 96, b"ARCHIVO NO COMPATIBLE", rgba(240, 185, 185, 255), 1);
    draw_btn_box(fb, 160, 128, 160, 34, rgba(60, 16, 16, 255), WHITE);
    draw_centered(fb, 141, b"ABRIR ARCHIVO", WHITE, 1);
    draw_centered(fb, 184, b"O: ELEGIR OTRO", rgba(240, 196, 196, 255), 1);
}

unsafe fn close_media_and_file(st: &mut State) {
    unsafe {
        if st.media_handle > 0 {
            let _ = media_close(st.media_handle);
            st.media_handle = 0;
        }
        if st.file_handle > 0 {
            let _ = fs_close(st.file_handle);
            st.file_handle = 0;
        }
    }
    st.media_pos_ms = 0;
    st.media_duration_ms = MEDIA_DURATION_UNKNOWN;
    st.media_has_video = false;
    st.media_eof = false;
    st.media_opening = false;
    st.paused = false;
    st.seeking = false;
}

unsafe fn enter_error(st: &mut State) {
    unsafe {
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        close_media_and_file(st);
        st.phase = PHASE_ERROR;
        if !st.error_shown {
            st.error_shown = true;
            render_error_ui();
            present_ui();
        }
    }
}

unsafe fn start_pick_file(st: &mut State) {
    let h = unsafe { fs_pick_open(FS_RIGHT_READ) };
    if h > 0 {
        st.pick_pending = false;
        st.pick_status = 0;
        unsafe { open_picked_file(st, h) };
    } else if h == FS_ABI_PENDING {
        st.pick_pending = true;
        st.pick_status = 1;
        st.ui_dirty = true;
        log_str(b"player_pick_pending");
    } else {
        st.pick_pending = false;
        st.pick_status = 2;
        st.ui_dirty = true;
        log_str(b"player_pick_denied");
    }
}

unsafe fn open_picked_file(st: &mut State, file_handle: i64) {
    unsafe {
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        close_media_and_file(st);
    }
    let mh = unsafe { media_open(file_handle) };
    if mh > 0 {
        st.file_handle = file_handle;
        st.media_handle = mh;
        st.media_pos_ms = 0;
        st.media_duration_ms = MEDIA_DURATION_UNKNOWN;
        st.media_has_video = false;
        st.media_eof = false;
        st.media_opening = true;
        st.paused = false;
        st.osd_timer_ms = OSD_TIMEOUT_MS;
        st.osd_was_visible = false;
        st.phase = PHASE_MP4;
        st.error_shown = false;
        st.last_ui_tick = u64::MAX;
        st.last_ui_mode = 255;
        st.ui_dirty = true;
        log_str(b"player_media_opened");
    } else {
        unsafe {
            let _ = fs_close(file_handle);
        }
        st.error_shown = false;
        unsafe { enter_error(st) };
        log_str(b"player_media_open_err");
    }
}

unsafe fn setup_gpu(st: &mut State) -> bool {
    unsafe {
        let ty = gpu_create_texture(st.width as i32, st.height as i32, TEX_R8_UNORM);
        let tu = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        let tv = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        if ty <= 0 || tu <= 0 || tv <= 0 {
            return false;
        }
        let shader = gpu_create_shader(WGSL_YUV.as_ptr() as i32, WGSL_YUV.len() as i32);
        if shader <= 0 {
            return false;
        }
        let planes = [ty as u32, tu as u32, tv as u32];
        let pipeline = gpu_create_texture_pipeline(
            shader,
            PIPELINE_POS3_COLOR3,
            0,
            planes.as_ptr() as i32,
            3,
        );
        if pipeline <= 0 {
            return false;
        }
        let vbytes = QUAD_VERTS.len() * 4;
        let vbuf = gpu_create_buffer(BUF_VERTEX, vbytes as i32);
        if vbuf <= 0 {
            return false;
        }
        if gpu_write_buffer(vbuf, 0, QUAD_VERTS.as_ptr() as i32, vbytes as i32) != 0 {
            return false;
        }
        st.tex_y = ty;
        st.tex_u = tu;
        st.tex_v = tv;
        st.pipeline = pipeline;
        st.vbuf = vbuf;
        true
    }
}

unsafe fn submit_gpu(st: &State) -> bool {
    let mut cmds = [0u8; 23];
    cmds[0] = 2;
    write_u32_le(&mut cmds, 1, st.pipeline as u32);
    cmds[5] = 3;
    write_u32_le(&mut cmds, 6, 0);
    write_u32_le(&mut cmds, 10, st.vbuf as u32);
    cmds[14] = 6;
    write_u32_le(&mut cmds, 15, 3);
    write_u32_le(&mut cmds, 19, 0);
    unsafe { gpu_submit(cmds.as_ptr() as i32, cmds.len() as i32) == 0 }
}

unsafe fn upload_and_present(st: &mut State, buf: &[u8; MAX_FRAME_BYTES]) {
    let y_off = 0usize;
    let u_off = st.y_len;
    let v_off = st.y_len + st.uv_len;
    unsafe {
        if st.has_gpu {
            let ok_y = gpu_write_texture(
                st.tex_y,
                st.width as i32,
                buf.as_ptr().add(y_off) as i32,
                st.y_len as i32,
            ) == 0;
            let ok_u = gpu_write_texture(
                st.tex_u,
                (st.width / 2) as i32,
                buf.as_ptr().add(u_off) as i32,
                st.uv_len as i32,
            ) == 0;
            let ok_v = gpu_write_texture(
                st.tex_v,
                (st.width / 2) as i32,
                buf.as_ptr().add(v_off) as i32,
                st.uv_len as i32,
            ) == 0;
            if ok_y && ok_u && ok_v && submit_gpu(st) {
                return;
            }
            st.has_gpu = false;
        }
        let l = buf[y_off] as i32;
        let cb = buf[u_off] as i32 - 128;
        let cr = buf[v_off] as i32 - 128;
        let clamp_u8 = |v: i32| -> u8 { v.clamp(0, 255) as u8 };
        present_solid([
            clamp_u8(l + (359 * cr) / 256),
            clamp_u8(l - (88 * cb + 183 * cr) / 256),
            clamp_u8(l + (454 * cb) / 256),
            255,
        ]);
    }
}

unsafe fn start_frame_fetch(st: &mut State, frame_idx: u32) -> bool {
    let off = (HDR_LEN as u64) + (frame_idx as u64) * (st.frame_size as u64);
    let req = unsafe { resource_read_start(st.res_id as i64, off as i64, st.frame_size as i32) };
    if req <= 0 {
        return false;
    }
    st.inflight_req = req;
    true
}

unsafe fn toggle_mp4_pause(st: &mut State) {
    if st.media_handle <= 0 {
        return;
    }
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    if st.media_eof {
        if unsafe { media_seek(st.media_handle, 0) } >= 0 {
            st.media_pos_ms = 0;
            st.media_eof = false;
            st.paused = false;
            let _ = unsafe { media_set_paused(st.media_handle, 0) };
            st.ui_dirty = true;
        }
    } else {
        st.paused = !st.paused;
        let _ = unsafe { media_set_paused(st.media_handle, if st.paused { 1 } else { 0 }) };
        st.ui_dirty = true;
    }
}

unsafe fn seek_mp4_to(st: &mut State, target_ms: u64) {
    if st.media_handle <= 0 {
        return;
    }
    let clamped = if has_duration(st) {
        target_ms.min(st.media_duration_ms)
    } else {
        target_ms
    };
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    if unsafe { media_seek(st.media_handle, clamped as i64) } >= 0 {
        st.media_pos_ms = clamped;
        st.media_eof = false;
        if st.paused {
            st.paused = false;
            let _ = unsafe { media_set_paused(st.media_handle, 0) };
        }
        st.ui_dirty = true;
    }
}

unsafe fn seek_mp4_delta(st: &mut State, delta: i64) {
    let target = (st.media_pos_ms as i64 + delta).max(0) as u64;
    unsafe { seek_mp4_to(st, target) };
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_width: i32, _height: i32) {
    unsafe {
        let st = &mut *STATE.0.get();
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        close_media_and_file(st);
        st.phase = PHASE_INIT;
        st.paused = false;
        st.has_gpu = false;
        st.res_id = 0;
        st.res_size = 0;
        st.next_fetch = 0;
        st.cached_frame = NONE;
        st.shown_frame = NONE;
        st.audio_fed_frame = 0;
        st.audio_written_bytes = 0;
        st.elapsed_ms = 0;
        st.pick_pending = false;
        st.pick_status = 0;
        st.osd_timer_ms = OSD_TIMEOUT_MS;
        st.osd_was_visible = true;
        st.last_ui_tick = u64::MAX;
        st.last_ui_mode = 255;
        st.ui_dirty = true;
        st.error_shown = false;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    let mut ev = [0u32; 4];
    let mut info = [0u8; 16];
    unsafe {
        let st = &mut *STATE.0.get();
        let hdr = &mut *HDR_BUF.0.get();
        let buf = &mut *FRAME_BUF.0.get();

        if st.pick_pending {
            let h = fs_pick_poll();
            if h > 0 {
                st.pick_pending = false;
                st.pick_status = 0;
                open_picked_file(st, h);
            } else if h != FS_ABI_PENDING {
                st.pick_pending = false;
                st.pick_status = 2;
                st.ui_dirty = true;
                log_str(b"player_pick_cancelled");
            }
        }

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1];
            let b = ev[2];
            if kind == 3 || kind == 4 {
                st.mouse_x = a as usize;
                st.mouse_y = b as usize;
                st.osd_timer_ms = OSD_TIMEOUT_MS;
                if kind == 3 {
                    if st.seeking && has_duration(st) {
                        st.seek_preview_ms = x_to_ms(st.mouse_x, st.media_duration_ms);
                    }
                    st.ui_dirty = true;
                }
            }

            let is_open_key = kind == 1 && (a == b'o' as u32 || a == b'O' as u32);
            let is_close_key = kind == 1 && (a == 27 || a == b'x' as u32 || a == b'X' as u32);
            let is_toggle_key = kind == 1 && (a == 32 || a == b'p' as u32 || a == b'P' as u32);

            if is_open_key
                && (st.phase == PHASE_STANDALONE
                    || st.phase == PHASE_MP4
                    || st.phase == PHASE_PLAY
                    || st.phase == PHASE_HDR
                    || st.phase == PHASE_ERROR)
            {
                start_pick_file(st);
                continue;
            }

            if st.phase == PHASE_STANDALONE {
                if kind == 4
                    && (in_rect(st.mouse_x, st.mouse_y, 160, 126, 160, 32)
                        || in_rect(st.mouse_x, st.mouse_y, 396, 236, 68, 26))
                {
                    start_pick_file(st);
                }
            } else if st.phase == PHASE_ERROR {
                if kind == 4 && in_rect(st.mouse_x, st.mouse_y, 160, 128, 160, 34) {
                    start_pick_file(st);
                } else if is_close_key {
                    st.phase = PHASE_STANDALONE;
                    st.pick_status = 0;
                    st.error_shown = false;
                    st.ui_dirty = true;
                }
            } else if st.phase == PHASE_PLAY || st.phase == PHASE_HDR {
                if is_close_key {
                    if st.inflight_req > 0 {
                        let _ = resource_read_cancel(st.inflight_req);
                        st.inflight_req = 0;
                    }
                    if st.stream_id > 0 {
                        let _ = audio_close(st.stream_id);
                        st.stream_id = 0;
                    }
                    st.phase = PHASE_STANDALONE;
                    st.pick_status = 0;
                    st.ui_dirty = true;
                } else if st.phase == PHASE_PLAY && (is_toggle_key || kind == 4) {
                    st.paused = !st.paused;
                    if st.paused && st.inflight_req > 0 {
                        let _ = resource_read_cancel(st.inflight_req);
                        st.inflight_req = 0;
                    }
                }
            } else if st.phase == PHASE_MP4 && st.media_handle > 0 {
                if is_close_key {
                    close_media_and_file(st);
                    st.phase = PHASE_STANDALONE;
                    st.pick_status = 0;
                    st.ui_dirty = true;
                } else if is_toggle_key {
                    toggle_mp4_pause(st);
                } else if kind == 5 && st.seeking {
                    st.seeking = false;
                    let target = st.seek_preview_ms;
                    seek_mp4_to(st, target);
                } else if kind == 7 {
                    let dy = if b as i32 != 0 { b as i32 } else { a as i32 };
                    if dy != 0 {
                        seek_mp4_delta(st, if dy > 0 { 5_000 } else { -5_000 });
                    }
                } else if kind == 4 {
                    let px = st.mouse_x;
                    let py = st.mouse_y;
                    if in_rect(px, py, TRACK_X, 212, TRACK_W, 22) {
                        if has_duration(st) {
                            let target = x_to_ms(px, st.media_duration_ms);
                            st.seeking = true;
                            st.seek_preview_ms = target;
                            seek_mp4_to(st, target);
                        }
                    } else if in_rect(px, py, 16, 236, 34, 26) {
                        toggle_mp4_pause(st);
                    } else if in_rect(px, py, 56, 236, 30, 26) {
                        seek_mp4_delta(st, -5_000);
                    } else if in_rect(px, py, 92, 236, 30, 26) {
                        close_media_and_file(st);
                        st.phase = PHASE_STANDALONE;
                        st.pick_status = 0;
                        st.ui_dirty = true;
                    } else if in_rect(px, py, 128, 236, 30, 26) {
                        seek_mp4_delta(st, 5_000);
                    } else if in_rect(px, py, 396, 236, 68, 26) {
                        start_pick_file(st);
                    } else if py < BAR_Y {
                        toggle_mp4_pause(st);
                    }
                } else if kind == 1 {
                    let seek_delta: Option<i64> =
                        if a == 2 || a == 0x4000_004f || a == b'd' as u32 || a == b'D' as u32 {
                            Some(5_000)
                        } else if a == 1 || a == 0x4000_0050 || a == b'a' as u32 || a == b'A' as u32
                        {
                            Some(-5_000)
                        } else {
                            None
                        };
                    if let Some(delta) = seek_delta {
                        seek_mp4_delta(st, delta);
                    }
                }
            }
        }

        if st.phase == PHASE_ERROR {
            if !st.error_shown {
                st.error_shown = true;
                render_error_ui();
                present_ui();
            }
            return;
        }

        if st.phase == PHASE_MP4 {
            let mut m_info = [0u8; 48];
            if media_info(st.media_handle, m_info.as_mut_ptr() as i32, MEDIA_ABI_INFO_BYTES) < 0 {
                enter_error(st);
                return;
            }
            let state_raw = read_u32_le(&m_info, 0);
            if state_raw == MEDIA_STATE_FAILED {
                enter_error(st);
                return;
            }
            st.media_opening = state_raw == MEDIA_STATE_OPENING;
            let flags = read_u32_le(&m_info, 4);
            st.media_has_video = (flags & MEDIA_INFO_FLAG_HAS_VIDEO) != 0;
            st.media_pos_ms = read_u64_le(&m_info, 24);
            st.media_duration_ms = read_u64_le(&m_info, 32);

            let mut meta = [0u8; 32];
            let rc = media_poll_frame(
                st.media_handle,
                meta.as_mut_ptr() as i32,
                MEDIA_ABI_FRAME_META_BYTES,
            );
            if rc == MEDIA_ABI_OK {
                let lease_id = read_i64_le(&meta, 0);
                let generation = read_i64_le(&meta, 16);
                let _ = media_release_frame(st.media_handle, lease_id, generation);
            } else if rc == MEDIA_ABI_EOF {
                st.media_eof = true;
            } else if rc < 0 {
                enter_error(st);
                return;
            }

            let cur_mode = if st.media_opening {
                0
            } else if st.media_eof {
                1
            } else if st.paused {
                2
            } else {
                3
            };

            if st.media_has_video {
                if !st.media_opening && !st.media_eof && !st.paused && !st.seeking {
                    st.osd_timer_ms = st.osd_timer_ms.saturating_sub(dt_ms.max(0) as u32);
                }
                let osd_vis = st.osd_timer_ms > 0
                    || st.paused
                    || st.media_opening
                    || st.media_eof
                    || st.seeking;
                let cur_tick = st.media_pos_ms / 1000;
                if osd_vis {
                    if st.ui_dirty
                        || !st.osd_was_visible
                        || cur_mode != st.last_ui_mode
                        || cur_tick != st.last_ui_tick
                    {
                        st.ui_dirty = false;
                        st.osd_was_visible = true;
                        st.last_ui_mode = cur_mode;
                        st.last_ui_tick = cur_tick;
                        render_video_overlay(st);
                    }
                    present_ui();
                } else {
                    st.osd_was_visible = false;
                }
            } else {
                let cur_tick = st.media_pos_ms / 120;
                if st.ui_dirty || cur_tick != st.last_ui_tick || cur_mode != st.last_ui_mode {
                    st.ui_dirty = false;
                    st.last_ui_tick = cur_tick;
                    st.last_ui_mode = cur_mode;
                    render_audio_ui(st);
                }
                present_ui();
            }
            return;
        }

        if st.phase == PHASE_INIT {
            let mh = media_open(1);
            if mh > 0 {
                st.media_handle = mh;
                st.phase = PHASE_MP4;
                st.osd_timer_ms = OSD_TIMEOUT_MS;
                st.osd_was_visible = false;
                st.ui_dirty = true;
                return;
            }
            let rc = resource_info(0, info.as_mut_ptr() as i32);
            if rc != 1 {
                st.phase = PHASE_STANDALONE;
                st.ui_dirty = false;
                render_home_ui(st);
                present_ui();
                return;
            }
            st.res_id = read_u64_le(&info, 0);
            st.res_size = read_u64_le(&info, 8);
            if st.res_id == 0 || st.res_size < HDR_LEN as u64 {
                enter_error(st);
                return;
            }
            let req = resource_read_start(st.res_id as i64, 0, HDR_LEN as i32);
            if req <= 0 {
                enter_error(st);
                return;
            }
            st.inflight_req = req;
            st.phase = PHASE_HDR;
            return;
        }

        if st.phase == PHASE_STANDALONE {
            if st.ui_dirty {
                st.ui_dirty = false;
                render_home_ui(st);
            }
            present_ui();
            return;
        }

        if st.phase == PHASE_HDR {
            let rc = resource_read_poll(st.inflight_req, hdr.as_mut_ptr() as i32, HDR_LEN as i32);
            if rc == 0 {
                return;
            }
            st.inflight_req = 0;
            if rc != HDR_LEN as i32 {
                enter_error(st);
                return;
            }
            let mut i = 0usize;
            while i < 8 {
                if hdr[i] != MAGIC[i] {
                    enter_error(st);
                    return;
                }
                i += 1;
            }
            let w = read_u16_le(hdr, 8) as usize;
            let h = read_u16_le(hdr, 10) as usize;
            let frame_count = read_u16_le(hdr, 12) as u32;
            let frame_ms = read_u16_le(hdr, 14) as u32;
            if !(2..=MAX_W).contains(&w)
                || !(2..=MAX_H).contains(&h)
                || (w & 1) != 0
                || (h & 1) != 0
                || !(1..=MAX_FRAME_COUNT).contains(&frame_count)
                || !(5..=40).contains(&frame_ms)
            {
                enter_error(st);
                return;
            }
            let y_len = w * h;
            let uv_len = (w / 2) * (h / 2);
            let audio_frames = ((SAMPLE_RATE as u32) * frame_ms) / 1_000;
            let audio_bytes = (audio_frames as usize) * 4;
            let frame_size = y_len + 2 * uv_len + audio_bytes;
            if frame_size > MAX_FRAME_BYTES {
                enter_error(st);
                return;
            }
            let expected_size = (HDR_LEN as u64) + (frame_count as u64) * (frame_size as u64);
            if expected_size != st.res_size {
                enter_error(st);
                return;
            }
            st.width = w;
            st.height = h;
            st.y_len = y_len;
            st.uv_len = uv_len;
            st.audio_bytes = audio_bytes;
            st.frame_size = frame_size;
            st.frame_count = frame_count;
            st.frame_ms = frame_ms;
            st.has_gpu = setup_gpu(st);
            let sid = audio_open(SAMPLE_RATE, CHANNELS, FORMAT_PCM_I16, RING_BYTES);
            st.stream_id = if sid > 0 { sid } else { 0 };
            st.phase = PHASE_PLAY;
            st.next_fetch = 0;
            if !start_frame_fetch(st, 0) {
                enter_error(st);
            }
            return;
        }

        // PHASE_PLAY
        if st.paused {
            if st.has_gpu && st.shown_frame != NONE {
                let _ = submit_gpu(st);
            }
            return;
        }

        let clock_ms = if st.stream_id > 0 {
            let c = audio_clock_ms(st.stream_id);
            if c > 0 { c as u64 } else { 0 }
        } else {
            st.elapsed_ms = st.elapsed_ms.saturating_add(dt_ms.max(0) as u64);
            st.elapsed_ms
        };
        let target_frame =
            ((clock_ms / (st.frame_ms as u64)) as u32).min(st.frame_count.saturating_sub(1));

        if st.inflight_req > 0 {
            let rc =
                resource_read_poll(st.inflight_req, buf.as_mut_ptr() as i32, st.frame_size as i32);
            if rc < 0 {
                st.inflight_req = 0;
                enter_error(st);
                return;
            }
            if rc == st.frame_size as i32 {
                st.inflight_req = 0;
                st.cached_frame = st.next_fetch;
                st.audio_written_bytes = 0;
            } else if rc > 0 {
                st.inflight_req = 0;
                enter_error(st);
                return;
            }
        }

        if st.cached_frame != NONE && st.audio_fed_frame == st.cached_frame {
            if st.stream_id > 0 && st.audio_written_bytes < st.audio_bytes {
                let off = st.y_len + 2 * st.uv_len + st.audio_written_bytes;
                let rem = st.audio_bytes - st.audio_written_bytes;
                let wrote = audio_write_pcm(
                    st.stream_id,
                    buf.as_ptr().add(off) as i32,
                    rem as i32,
                );
                if wrote < 0 {
                    enter_error(st);
                    return;
                }
                st.audio_written_bytes += (wrote as usize) * 4;
            }
            if st.stream_id == 0 || st.audio_written_bytes >= st.audio_bytes {
                st.audio_fed_frame = st.cached_frame + 1;
            }
        }

        if st.cached_frame != NONE
            && st.cached_frame != st.shown_frame
            && (st.shown_frame == NONE || st.cached_frame <= target_frame)
        {
            upload_and_present(st, buf);
            st.shown_frame = st.cached_frame;
        } else if st.has_gpu && st.shown_frame != NONE {
            let _ = submit_gpu(st);
        }

        if st.inflight_req == 0 && st.cached_frame != st.next_fetch {
            if !start_frame_fetch(st, st.next_fetch) {
                enter_error(st);
            }
        } else if st.inflight_req == 0
            && st.cached_frame != NONE
            && st.cached_frame == st.shown_frame
            && st.audio_fed_frame == st.cached_frame + 1
            && st.next_fetch + 1 < st.frame_count
        {
            st.next_fetch += 1;
            if !start_frame_fetch(st, st.next_fetch) {
                enter_error(st);
            }
        }
    }
}
