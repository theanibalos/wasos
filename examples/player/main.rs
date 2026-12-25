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
    fn gpu_destroy(handle: i32) -> i32;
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
    fn media_set_volume(handle: i64, volume_pct: i32) -> i32;
    fn media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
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
const MEDIA_ABI_VIDEO_PLANES_BYTES: i32 = 20;
const MEDIA_ABI_OK: i32 = 0;
const MEDIA_ABI_EOF: i32 = 2;
const MEDIA_INFO_FLAG_HAS_VIDEO: u32 = 1;
const MEDIA_STATE_OPENING: u32 = 1;
const MEDIA_STATE_FAILED: u32 = 9;
const MEDIA_DURATION_UNKNOWN: u64 = u64::MAX;

const MAX_UI_W: usize = 1024;
const MAX_UI_H: usize = 768;
const BAR_H: usize = 64;
const OSD_TIMEOUT_MS: u32 = 3000;

const ORANGE: u32 = rgba(255, 136, 0, 255);
const ORANGE_HI: u32 = rgba(255, 168, 48, 255);
const WHITE: u32 = rgba(255, 255, 255, 255);
const MUTED: u32 = rgba(154, 164, 178, 255);
const BG_DARK: u32 = rgba(20, 22, 26, 255);
const BTN_BG: u32 = rgba(38, 42, 52, 255);
const BTN_HI: u32 = rgba(58, 64, 78, 255);

const WGSL_YUV: &[u8] = b"@group(0)@binding(0)var y:texture_2d<f32>;@group(0)@binding(1)var u:texture_2d<f32>;@group(0)@binding(2)var v:texture_2d<f32>;@group(0)@binding(3)var s:sampler;struct O{@builtin(position)p:vec4f,@location(0)t:vec2f}@vertex fn vs_main(@location(0)p:vec3f,@location(1)t:vec3f)->O{return O(vec4f(p,1.),t.xy);}@fragment fn fs_main(i:O)->@location(0)vec4f{let l=textureSample(y,s,i.t).r;let cb=textureSample(u,s,i.t).r-0.5;let cr=textureSample(v,s,i.t).r-0.5;return vec4f(l+1.402*cr,l-0.344136*cb-0.714136*cr,l+1.772*cb,1.);}";

static GLYPH_MAP: &[u8] = b"ABCDEFGHILMNOPRSTUVWY0123456789:-/.";
static GLYPH_ROWS: &[[u8; 7]] = &[
    [0x18, 0x24, 0x42, 0x42, 0x7E, 0x42, 0x42],
    [0x7C, 0x42, 0x42, 0x7C, 0x42, 0x42, 0x7C],
    [0x3C, 0x42, 0x40, 0x40, 0x40, 0x42, 0x3C],
    [0x78, 0x44, 0x42, 0x42, 0x42, 0x44, 0x78],
    [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x7E],
    [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x40],
    [0x3C, 0x42, 0x40, 0x4E, 0x42, 0x42, 0x3C],
    [0x42, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x42],
    [0x3E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x3E],
    [0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x7E],
    [0x42, 0x66, 0x5A, 0x42, 0x42, 0x42, 0x42],
    [0x42, 0x62, 0x52, 0x4A, 0x46, 0x42, 0x42],
    [0x3C, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C],
    [0x7C, 0x42, 0x42, 0x7C, 0x40, 0x40, 0x40],
    [0x7C, 0x42, 0x42, 0x7C, 0x48, 0x44, 0x42],
    [0x3C, 0x42, 0x40, 0x3C, 0x02, 0x42, 0x3C],
    [0x7F, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08],
    [0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C],
    [0x42, 0x42, 0x42, 0x42, 0x24, 0x24, 0x18],
    [0x42, 0x42, 0x42, 0x42, 0x5A, 0x66, 0x42],
    [0x41, 0x22, 0x14, 0x08, 0x08, 0x08, 0x08],
    [0x3C, 0x46, 0x4A, 0x52, 0x62, 0x42, 0x3C],
    [0x08, 0x18, 0x28, 0x08, 0x08, 0x08, 0x3E],
    [0x3C, 0x42, 0x02, 0x0C, 0x30, 0x40, 0x7E],
    [0x3C, 0x42, 0x02, 0x1C, 0x02, 0x42, 0x3C],
    [0x04, 0x0C, 0x14, 0x24, 0x7E, 0x04, 0x04],
    [0x7E, 0x40, 0x7C, 0x02, 0x02, 0x42, 0x3C],
    [0x1C, 0x20, 0x40, 0x7C, 0x42, 0x42, 0x3C],
    [0x7E, 0x02, 0x04, 0x08, 0x10, 0x20, 0x20],
    [0x3C, 0x42, 0x42, 0x3C, 0x42, 0x42, 0x3C],
    [0x3C, 0x42, 0x42, 0x3E, 0x02, 0x04, 0x38],
    [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00],
    [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00],
    [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18],
];

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static HDR_BUF: Cell<[u8; HDR_LEN]> = Cell(UnsafeCell::new([0; HDR_LEN]));
static FRAME_BUF: Cell<[u8; MAX_FRAME_BYTES]> = Cell(UnsafeCell::new([0; MAX_FRAME_BYTES]));
static UI_FB: Cell<[u32; MAX_UI_W * MAX_UI_H]> = Cell(UnsafeCell::new([0; MAX_UI_W * MAX_UI_H]));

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
    shader: i32,
    pipeline: i32,
    vbuf: i32,
    mp4_pipeline: i32,
    mp4_planes: [u32; 3],
    vid_w: u32,
    vid_h: u32,
    mp4_quad_w: usize,
    mp4_quad_h: usize,
    file_handle: i64,
    pick_pending: bool,
    pick_status: u8,
    media_handle: i64,
    media_pos_ms: u64,
    media_duration_ms: u64,
    media_has_video: bool,
    media_eof: bool,
    media_opening: bool,
    ui_w: usize,
    ui_h: usize,
    mouse_x: usize,
    mouse_y: usize,
    seeking: bool,
    seek_preview_ms: u64,
    volume_pct: u8,
    saved_vol: u8,
    vol_dragging: bool,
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
    shader: 0,
    pipeline: 0,
    vbuf: 0,
    mp4_pipeline: 0,
    mp4_planes: [0; 3],
    vid_w: 0,
    vid_h: 0,
    mp4_quad_w: 0,
    mp4_quad_h: 0,
    file_handle: 0,
    pick_pending: false,
    pick_status: 0,
    media_handle: 0,
    media_pos_ms: 0,
    media_duration_ms: MEDIA_DURATION_UNKNOWN,
    media_has_video: false,
    media_eof: false,
    media_opening: false,
    ui_w: 480,
    ui_h: 270,
    mouse_x: 0,
    mouse_y: 0,
    seeking: false,
    seek_preview_ms: 0,
    volume_pct: 100,
    saved_vol: 100,
    vol_dragging: false,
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
    unsafe { u16::from_le(core::ptr::read_unaligned(bytes.as_ptr().add(off) as *const u16)) }
}

#[inline(always)]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    unsafe { u32::from_le(core::ptr::read_unaligned(bytes.as_ptr().add(off) as *const u32)) }
}

#[inline(always)]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    unsafe { u64::from_le(core::ptr::read_unaligned(bytes.as_ptr().add(off) as *const u64)) }
}

#[inline(always)]
fn read_i64_le(bytes: &[u8], off: usize) -> i64 {
    read_u64_le(bytes, off) as i64
}

#[inline(always)]
fn write_u32_le(dst: &mut [u8], off: usize, val: u32) {
    unsafe {
        core::ptr::write_unaligned(dst.as_mut_ptr().add(off) as *mut u32, val.to_le());
    }
}

fn log_str(s: &[u8]) {
    unsafe {
        let _ = log(s.as_ptr() as i32, s.len() as i32);
    }
}

fn glyph_for(ch: u8) -> &'static [u8; 7] {
    let mut i = 0usize;
    let mp = GLYPH_MAP.as_ptr();
    let rp = GLYPH_ROWS.as_ptr();
    while i < GLYPH_MAP.len() {
        if unsafe { *mp.add(i) } == ch {
            return unsafe { &*rp.add(i) };
        }
        i += 1;
    }
    &[0; 7]
}

#[inline(always)]
fn dims() -> (usize, usize) {
    let st = unsafe { &*STATE.0.get() };
    (st.ui_w, st.ui_h)
}

#[inline(never)]
fn fill_fb(color: u32) {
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
fn fill_rect(x: usize, y: usize, rw: usize, rh: usize, color: u32) {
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
fn draw_border(x: usize, y: usize, rw: usize, rh: usize, color: u32) {
    if rw == 0 || rh == 0 {
        return;
    }
    fill_rect(x, y, rw, 1, color);
    fill_rect(x, y + rh - 1, rw, 1, color);
    fill_rect(x, y, 1, rh, color);
    fill_rect(x + rw - 1, y, 1, rh, color);
}

#[inline(never)]
fn draw_text(x: usize, y: usize, text: &[u8], color: u32, scale: usize) {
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
fn draw_centered(y: usize, text: &[u8], color: u32, scale: usize) {
    let (w, _) = dims();
    let tw = text.len() * 8 * scale;
    draw_text(w.saturating_sub(tw) / 2, y, text, color, scale);
}

#[inline(never)]
fn draw_btn_box(x: usize, y: usize, rw: usize, rh: usize, bg: u32, border: u32) {
    fill_rect(x, y, rw, rh, bg);
    draw_border(x, y, rw, rh, border);
}

#[inline(never)]
fn in_rect(px: usize, py: usize, x: usize, y: usize, rw: usize, rh: usize) -> bool {
    px >= x && px < x + rw && py >= y && py < y + rh
}

#[inline(never)]
fn draw_cone(cx: usize, top: usize) {
    fill_rect(cx.saturating_sub(22), top + 34, 44, 6, rgba(16, 18, 22, 255));
    fill_rect(cx.saturating_sub(20), top + 32, 40, 4, rgba(200, 96, 0, 255));
    let mut r = 0usize;
    while r < 32 {
        let hw = 3 + (r * 13) / 32;
        let col = if (10..15).contains(&r) || (21..26).contains(&r) {
            WHITE
        } else {
            ORANGE
        };
        fill_rect(cx.saturating_sub(hw), top + r, hw * 2, 1, col);
        r += 1;
    }
}

#[inline(never)]
fn draw_tri(x: usize, cy: usize, half: usize, left: bool, color: u32) {
    let mut i = 0usize;
    while i < half {
        let hh = if left { i + 1 } else { half - i };
        fill_rect(x + i, cy.saturating_sub(hh), 1, hh * 2, color);
        i += 1;
    }
}

#[inline(never)]
fn draw_speaker(x: usize, cy: usize, vol: u8, active: bool) {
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
        fill_rect(x + 12, cy - 2, 1, 4, if active { ORANGE } else { MUTED });
        if vol > 40 {
            fill_rect(x + 15, cy - 4, 1, 8, if active { ORANGE } else { MUTED });
        }
    }
}

struct Layout {
    w: usize,
    h: usize,
    bar_y: usize,
    by: usize,
    track_x: usize,
    track_y: usize,
    track_w: usize,
    open_x: usize,
    vol_x: usize,
    vol_w: usize,
    mute_x: usize,
}

#[inline(never)]
fn layout(w: usize, h: usize) -> Layout {
    let bar_y = h.saturating_sub(BAR_H);
    let by = bar_y + 28;
    let open_x = w.saturating_sub(74);
    let vol_w = if w >= 420 { 68 } else { 44 };
    let vol_x = open_x.saturating_sub(vol_w + 8);
    let mute_x = vol_x.saturating_sub(26);
    Layout {
        w,
        h,
        bar_y,
        by,
        track_x: 60,
        track_y: bar_y + 13,
        track_w: w.saturating_sub(120),
        open_x,
        vol_x,
        vol_w,
        mute_x,
    }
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

fn x_to_ms(px: usize, l: &Layout, duration_ms: u64) -> u64 {
    if l.track_w == 0 {
        return 0;
    }
    let rel = px.saturating_sub(l.track_x).min(l.track_w) as u64;
    (rel.saturating_mul(duration_ms)) / (l.track_w as u64)
}

fn x_to_vol(px: usize, l: &Layout) -> u8 {
    if l.vol_w == 0 {
        return 0;
    }
    let rel = px.saturating_sub(l.vol_x).min(l.vol_w);
    ((rel * 100) / l.vol_w).min(100) as u8
}

#[inline(never)]
fn draw_transport_bar(st: &State, active: bool) {
    let l = layout(st.ui_w, st.ui_h);
    fill_rect(0, l.bar_y, l.w, BAR_H, rgba(16, 18, 24, 226));
    fill_rect(0, l.bar_y, l.w, 1, rgba(255, 255, 255, 42));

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
    draw_text(10, l.track_y - 1, &t_cur, if active { WHITE } else { MUTED }, 1);
    draw_text(
        l.w.saturating_sub(50),
        l.track_y - 1,
        &t_dur,
        MUTED,
        1,
    );

    fill_rect(l.track_x, l.track_y, l.track_w, 6, rgba(58, 62, 72, 255));
    let hover_bar = in_rect(st.mouse_x, st.mouse_y, l.track_x, l.bar_y + 4, l.track_w, 22);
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
            fill_rect(l.track_x, l.track_y, fw, 6, ORANGE);
        }
        let th = if hover_bar || st.seeking { 14 } else { 10 };
        let tw = th - 4;
        let tx = (l.track_x + fw)
            .saturating_sub(tw / 2)
            .min(l.track_x + l.track_w.saturating_sub(tw));
        fill_rect(tx, l.track_y + 3 - th / 2, tw, th, WHITE);
        draw_border(tx, l.track_y + 3 - th / 2, tw, th, ORANGE);
    }

    let by = l.by;
    let bh = 26usize;
    let bc = rgba(80, 86, 98, 255);
    let play_hov = in_rect(st.mouse_x, st.mouse_y, 12, by, 34, bh);
    let play_bg = if active && (st.paused || st.media_eof || play_hov) {
        ORANGE
    } else if play_hov {
        BTN_HI
    } else {
        BTN_BG
    };
    draw_btn_box(12, by, 34, bh, play_bg, if play_hov { WHITE } else { bc });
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
        if st_hov { rgba(140, 38, 38, 255) } else { BTN_BG },
        bc,
    );
    fill_rect(91, by + 8, 10, 10, tc);

    let ff_hov = in_rect(st.mouse_x, st.mouse_y, 114, by, 28, bh);
    draw_btn_box(114, by, 28, bh, if ff_hov { BTN_HI } else { BTN_BG }, bc);
    draw_tri(122, by + 13, 5, false, tc);
    draw_tri(128, by + 13, 5, false, tc);

    if l.mute_x > 210 {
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
        draw_text(154, by + 9, badge, MUTED, 1);
    }

    // Control de volumen y silencio (anclado a la derecha)
    draw_speaker(l.mute_x + 2, by + 13, st.volume_pct, active);
    let vy = by + 10;
    fill_rect(l.vol_x, vy, l.vol_w, 6, rgba(58, 62, 72, 255));
    let vfill = (l.vol_w * st.volume_pct as usize) / 100;
    if vfill > 0 {
        fill_rect(l.vol_x, vy, vfill, 6, if active { ORANGE } else { MUTED });
    }
    let vtx = (l.vol_x + vfill)
        .saturating_sub(3)
        .min(l.vol_x + l.vol_w.saturating_sub(6));
    fill_rect(vtx, vy - 2, 6, 10, WHITE);

    let op_hov = in_rect(st.mouse_x, st.mouse_y, l.open_x, by, 64, bh);
    draw_btn_box(
        l.open_x,
        by,
        64,
        bh,
        if op_hov { ORANGE_HI } else { BTN_BG },
        if op_hov { WHITE } else { ORANGE },
    );
    let mut r = 0usize;
    while r < 4 {
        fill_rect(l.open_x + 9 - r, by + 8 + r, r * 2 + 1, 1, WHITE);
        r += 1;
    }
    fill_rect(l.open_x + 6, by + 14, 7, 2, WHITE);
    draw_text(l.open_x + 18, by + 9, b"ABRIR", WHITE, 1);
}

unsafe fn present_ui() {
    let st = unsafe { &*STATE.0.get() };
    let fb = unsafe { &*UI_FB.0.get() };
    let _ = unsafe { surface_present(fb.as_ptr() as i32, st.ui_w as i32, st.ui_h as i32) };
}

unsafe fn present_solid(color: [u8; 4]) {
    fill_fb(rgba(color[0], color[1], color[2], color[3]));
    unsafe { present_ui() };
}

#[inline(never)]
fn render_home_ui(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    let scale = if l.w >= 420 { 2 } else { 1 };
    let top = l.bar_y.saturating_sub(152) / 2;
    fill_fb(BG_DARK);
    draw_cone(l.w / 2, top);
    draw_centered(top + 48, b"WASOS MEDIA PLAYER", WHITE, scale);
    draw_centered(top + 72, b"MP4 / WEBM / M4A / MP3", MUTED, 1);

    let bx = l.w.saturating_sub(160) / 2;
    let by = top + 92;
    let hov = in_rect(st.mouse_x, st.mouse_y, bx, by, 160, 32);
    draw_btn_box(bx, by, 160, 32, if hov { ORANGE_HI } else { ORANGE }, WHITE);
    draw_centered(by + 12, b"ABRIR ARCHIVO", WHITE, 1);

    let (status_txt, status_col) = match st.pick_status {
        1 => (&b"ABRIENDO SELECTOR..."[..], ORANGE_HI),
        2 => (&b"CANCELADO O DENEGADO"[..], rgba(248, 113, 113, 255)),
        _ => (&b"ELIGE UN ARCHIVO LOCAL"[..], MUTED),
    };
    draw_centered(by + 42, status_txt, status_col, 1);
    draw_transport_bar(st, false);
    // Conserva el píxel marcador comprobado por `progressive_av_sync_playback`.
    unsafe {
        (*UI_FB.0.get())[0] = rgba(28, 86, 122, 255);
    }
}

#[inline(never)]
fn render_audio_ui(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    let scale = if l.w >= 420 { 2 } else { 1 };
    let top = l.bar_y.saturating_sub(148) / 2;
    fill_fb(BG_DARK);
    draw_cone(l.w / 2, top);

    let eq_x = l.w.saturating_sub(90) / 2;
    let tick = (st.media_pos_ms / 120) as usize;
    let mut b = 0usize;
    while b < 6 {
        let eh = if st.media_opening || st.media_eof || st.paused {
            6
        } else {
            8 + ((tick.wrapping_mul(7) + b.wrapping_mul(11)) % 28)
        };
        fill_rect(eq_x + b * 16, top + 84 - eh, 10, eh, ORANGE);
        b += 1;
    }

    let mut ts = [0u8; 5];
    format_mm_ss(st.media_pos_ms / 1000, &mut ts);
    draw_centered(top + 96, &ts, WHITE, scale);
    let status_txt = if st.media_opening {
        &b"CARGANDO..."[..]
    } else if st.media_eof {
        &b"FINALIZADO"[..]
    } else if st.paused {
        &b"EN PAUSA"[..]
    } else {
        &b"AUDIO"[..]
    };
    draw_centered(top + 122, status_txt, MUTED, 1);
    draw_transport_bar(st, true);
}

#[inline(never)]
fn render_video_overlay(st: &State) {
    let l = layout(st.ui_w, st.ui_h);
    fill_fb(rgba(0, 0, 0, 0));
    let cy = l.bar_y / 2;
    if st.media_opening {
        draw_btn_box(
            l.w.saturating_sub(120) / 2,
            cy.saturating_sub(15),
            120,
            30,
            rgba(16, 18, 24, 210),
            ORANGE,
        );
        draw_centered(cy.saturating_sub(4), b"CARGANDO...", WHITE, 1);
    } else if st.paused && !st.media_eof {
        draw_btn_box(
            l.w.saturating_sub(52) / 2,
            cy.saturating_sub(23),
            52,
            46,
            rgba(16, 18, 24, 190),
            ORANGE,
        );
        draw_tri(l.w / 2 - 6, cy, 11, false, WHITE);
    }
    draw_transport_bar(st, true);
}

#[inline(never)]
fn render_error_ui(st: &State) {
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
    draw_btn_box(w.saturating_sub(160) / 2, cy, 160, 34, rgba(60, 16, 16, 255), WHITE);
    draw_centered(cy + 13, b"ABRIR ARCHIVO", WHITE, 1);
    draw_centered(cy + 50, b"O: ABRIR", rgba(240, 196, 196, 255), 1);
}

unsafe fn apply_volume(st: &mut State, pct: u8) {
    let clamped = pct.min(100);
    st.volume_pct = clamped;
    if clamped > 0 {
        st.saved_vol = clamped;
    }
    if st.media_handle > 0 {
        let _ = unsafe { media_set_volume(st.media_handle, clamped as i32) };
    }
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    st.ui_dirty = true;
}

unsafe fn toggle_mute(st: &mut State) {
    if st.volume_pct == 0 {
        let restore = if st.saved_vol > 0 { st.saved_vol } else { 50 };
        unsafe { apply_volume(st, restore) };
    } else {
        st.saved_vol = st.volume_pct;
        unsafe { apply_volume(st, 0) };
    }
}

#[inline(never)]
unsafe fn destroy_gpu_slot(h: &mut i32) {
    if *h > 0 {
        unsafe {
            let _ = gpu_destroy(*h);
        }
        *h = 0;
    }
}

unsafe fn close_media_and_file(st: &mut State) {
    unsafe {
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        destroy_gpu_slot(&mut st.mp4_pipeline);
        if st.pipeline == 0 {
            destroy_gpu_slot(&mut st.vbuf);
            destroy_gpu_slot(&mut st.shader);
        }
        if st.media_handle > 0 {
            let _ = media_close(st.media_handle);
            st.media_handle = 0;
        }
        if st.file_handle > 0 {
            let _ = fs_close(st.file_handle);
            st.file_handle = 0;
        }
    }
    st.mp4_planes = [0; 3];
    st.vid_w = 0;
    st.vid_h = 0;
    st.mp4_quad_w = 0;
    st.mp4_quad_h = 0;
    st.media_pos_ms = 0;
    st.media_duration_ms = MEDIA_DURATION_UNKNOWN;
    st.media_has_video = false;
    st.media_eof = false;
    st.media_opening = false;
    st.paused = false;
    st.seeking = false;
    st.vol_dragging = false;
}

unsafe fn enter_error(st: &mut State) {
    unsafe {
        close_media_and_file(st);
        st.phase = PHASE_ERROR;
        if !st.error_shown {
            st.error_shown = true;
            render_error_ui(st);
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
        close_media_and_file(st);
    }
    let mh = unsafe { media_open(file_handle) };
    if mh > 0 {
        st.file_handle = file_handle;
        st.media_handle = mh;
        let _ = unsafe { media_set_volume(mh, st.volume_pct as i32) };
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

#[inline(never)]
unsafe fn write_quad_verts(vbuf: i32, sx: f32, sy: f32) -> bool {
    let verts: [f32; 36] = [
        -sx, -sy, 0.0, 0.0, 1.0, 0.0, //
        sx, -sy, 0.0, 1.0, 1.0, 0.0, //
        -sx, sy, 0.0, 0.0, 0.0, 0.0, //
        sx, -sy, 0.0, 1.0, 1.0, 0.0, //
        sx, sy, 0.0, 1.0, 0.0, 0.0, //
        -sx, sy, 0.0, 0.0, 0.0, 0.0, //
    ];
    unsafe { gpu_write_buffer(vbuf, 0, verts.as_ptr() as i32, 144) == 0 }
}

unsafe fn ensure_yuv_shader_and_vbuf(st: &mut State) -> bool {
    unsafe {
        if st.shader <= 0 {
            let sh = gpu_create_shader(WGSL_YUV.as_ptr() as i32, WGSL_YUV.len() as i32);
            if sh <= 0 {
                return false;
            }
            st.shader = sh;
        }
        if st.vbuf <= 0 {
            let vb = gpu_create_buffer(BUF_VERTEX, 144);
            if vb <= 0 || !write_quad_verts(vb, 1.0, 1.0) {
                return false;
            }
            st.vbuf = vb;
        }
        true
    }
}

unsafe fn setup_gpu(st: &mut State) -> bool {
    unsafe {
        let ty = gpu_create_texture(st.width as i32, st.height as i32, TEX_R8_UNORM);
        let tu = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        let tv = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        if ty <= 0 || tu <= 0 || tv <= 0 || !ensure_yuv_shader_and_vbuf(st) {
            return false;
        }
        let planes = [ty as u32, tu as u32, tv as u32];
        let pipeline = gpu_create_texture_pipeline(
            st.shader,
            PIPELINE_POS3_COLOR3,
            0,
            planes.as_ptr() as i32,
            3,
        );
        if pipeline <= 0 {
            return false;
        }
        st.tex_y = ty;
        st.tex_u = tu;
        st.tex_v = tv;
        st.pipeline = pipeline;
        true
    }
}

#[inline(never)]
unsafe fn update_mp4_quad(st: &mut State) {
    if st.vbuf <= 0 || st.vid_w == 0 || st.vid_h == 0 || st.ui_w == 0 || st.ui_h == 0 {
        return;
    }
    let lhs = (st.vid_w as u64) * (st.ui_h as u64);
    let rhs = (st.vid_h as u64) * (st.ui_w as u64);
    let (sx, sy) = if lhs >= rhs {
        (1.0_f32, (rhs as f32) / (lhs as f32))
    } else {
        ((lhs as f32) / (rhs as f32), 1.0_f32)
    };
    let _ = unsafe { write_quad_verts(st.vbuf, sx, sy) };
    st.mp4_quad_w = st.ui_w;
    st.mp4_quad_h = st.ui_h;
}

#[inline(never)]
unsafe fn submit_pipeline(pipeline: i32, vbuf: i32) -> bool {
    let mut t = [0u8; 40];
    let p = t.as_mut_ptr();
    unsafe {
        *p = 1; // Clear(0,0,0,1)
        write_u32_le(&mut t, 13, 0x3f80_0000);
        *p.add(17) = 2; // SetPipeline
        write_u32_le(&mut t, 18, pipeline as u32);
        *p.add(22) = 3; // SetVertexBuffer
        write_u32_le(&mut t, 27, vbuf as u32);
        *p.add(31) = 6; // Draw(6, 0)
        write_u32_le(&mut t, 32, 6);
        gpu_submit(p as i32, 40) == 0
    }
}

unsafe fn submit_gpu(st: &State) -> bool {
    unsafe { submit_pipeline(st.pipeline, st.vbuf) }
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
        let bp = buf.as_ptr();
        let l = *bp.add(y_off) as i32;
        let cb = *bp.add(u_off) as i32 - 128;
        let cr = *bp.add(v_off) as i32 - 128;
        let c = |v: i32| v.clamp(0, 255) as u8;
        present_solid([
            c(l + (359 * cr) / 256),
            c(l - (88 * cb + 183 * cr) / 256),
            c(l + (454 * cb) / 256),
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

#[inline(never)]
fn fit_ui_size(width: usize, height: usize) -> (usize, usize) {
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

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    unsafe {
        let st = &mut *STATE.0.get();
        close_media_and_file(st);
        let (nw, nh) = fit_ui_size(width.max(0) as usize, height.max(0) as usize);
        st.ui_w = nw;
        st.ui_h = nh;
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
            if kind == 8 {
                let (nw, nh) = fit_ui_size(a as usize, b as usize);
                if nw != st.ui_w || nh != st.ui_h {
                    st.ui_w = nw;
                    st.ui_h = nh;
                    st.ui_dirty = true;
                    st.error_shown = false;
                }
                continue;
            }
            let l = layout(st.ui_w, st.ui_h);
            if kind == 3 || kind == 4 {
                st.mouse_x = a as usize;
                st.mouse_y = b as usize;
                st.osd_timer_ms = OSD_TIMEOUT_MS;
                if kind == 3 {
                    if st.seeking && has_duration(st) {
                        st.seek_preview_ms = x_to_ms(st.mouse_x, &l, st.media_duration_ms);
                    }
                    if st.vol_dragging {
                        apply_volume(st, x_to_vol(st.mouse_x, &l));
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
                let top = l.bar_y.saturating_sub(152) / 2;
                let bx = l.w.saturating_sub(160) / 2;
                if kind == 4
                    && (in_rect(st.mouse_x, st.mouse_y, bx, top + 92, 160, 32)
                        || in_rect(st.mouse_x, st.mouse_y, l.open_x, l.by, 64, 26))
                {
                    start_pick_file(st);
                }
            } else if st.phase == PHASE_ERROR {
                if kind == 4
                    && in_rect(
                        st.mouse_x,
                        st.mouse_y,
                        l.w.saturating_sub(160) / 2,
                        l.h / 2,
                        160,
                        34,
                    )
                {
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
                } else if kind == 5 {
                    if st.seeking {
                        st.seeking = false;
                        let target = st.seek_preview_ms;
                        seek_mp4_to(st, target);
                    }
                    st.vol_dragging = false;
                } else if kind == 7 {
                    let dy = if b as i32 != 0 { b as i32 } else { a as i32 };
                    if dy != 0 {
                        if st.mouse_y >= l.bar_y
                            && st.mouse_x >= l.mute_x
                            && st.mouse_x < l.open_x
                        {
                            let nv = if dy > 0 {
                                st.volume_pct.saturating_add(10)
                            } else {
                                st.volume_pct.saturating_sub(10)
                            };
                            apply_volume(st, nv);
                        } else {
                            seek_mp4_delta(st, if dy > 0 { 5_000 } else { -5_000 });
                        }
                    }
                } else if kind == 4 {
                    let px = st.mouse_x;
                    let py = st.mouse_y;
                    if in_rect(px, py, l.track_x, l.bar_y + 4, l.track_w, 22) {
                        if has_duration(st) {
                            let target = x_to_ms(px, &l, st.media_duration_ms);
                            st.seeking = true;
                            st.seek_preview_ms = target;
                            seek_mp4_to(st, target);
                        }
                    } else if in_rect(px, py, 12, l.by, 34, 26) {
                        toggle_mp4_pause(st);
                    } else if in_rect(px, py, 50, l.by, 28, 26) {
                        seek_mp4_delta(st, -5_000);
                    } else if in_rect(px, py, 82, l.by, 28, 26) {
                        close_media_and_file(st);
                        st.phase = PHASE_STANDALONE;
                        st.pick_status = 0;
                        st.ui_dirty = true;
                    } else if in_rect(px, py, 114, l.by, 28, 26) {
                        seek_mp4_delta(st, 5_000);
                    } else if in_rect(px, py, l.mute_x, l.by, 22, 26) {
                        toggle_mute(st);
                    } else if in_rect(px, py, l.vol_x, l.by, l.vol_w, 26) {
                        st.vol_dragging = true;
                        apply_volume(st, x_to_vol(px, &l));
                    } else if in_rect(px, py, l.open_x, l.by, 64, 26) {
                        start_pick_file(st);
                    } else if py < l.bar_y {
                        toggle_mp4_pause(st);
                    }
                } else if kind == 1 {
                    if a == 2 || a == 0x4000_004f || a == b'd' as u32 || a == b'D' as u32 {
                        seek_mp4_delta(st, 5_000);
                    } else if a == 1 || a == 0x4000_0050 || a == b'a' as u32 || a == b'A' as u32 {
                        seek_mp4_delta(st, -5_000);
                    } else if a == b'm' as u32 || a == b'M' as u32 {
                        toggle_mute(st);
                    } else if a == 3 || a == 0x4000_0052 || a == b'+' as u32 || a == b'=' as u32 {
                        apply_volume(st, st.volume_pct.saturating_add(10));
                    } else if a == 4 || a == 0x4000_0051 || a == b'-' as u32 {
                        apply_volume(st, st.volume_pct.saturating_sub(10));
                    }
                }
            }
        }

        if st.phase == PHASE_ERROR {
            if !st.error_shown {
                st.error_shown = true;
                render_error_ui(st);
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
            let mut new_video_frame = false;
            if rc == MEDIA_ABI_OK {
                let lease_id = read_i64_le(&meta, 0);
                let generation = read_i64_le(&meta, 16);
                let _ = media_release_frame(st.media_handle, lease_id, generation);
                new_video_frame = true;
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
                let mut need_submit = new_video_frame;
                let mut p_buf = [0u8; 20];
                if media_video_planes(
                    st.media_handle,
                    p_buf.as_mut_ptr() as i32,
                    MEDIA_ABI_VIDEO_PLANES_BYTES,
                ) == MEDIA_ABI_OK
                {
                    let planes = [
                        read_u32_le(&p_buf, 0),
                        read_u32_le(&p_buf, 4),
                        read_u32_le(&p_buf, 8),
                    ];
                    let vw = read_u32_le(&p_buf, 12);
                    let vh = read_u32_le(&p_buf, 16);
                    if (st.mp4_pipeline <= 0 || planes != st.mp4_planes)
                        && ensure_yuv_shader_and_vbuf(st)
                    {
                        if st.mp4_pipeline > 0 {
                            let _ = gpu_destroy(st.mp4_pipeline);
                        }
                        let pipe = gpu_create_texture_pipeline(
                            st.shader,
                            PIPELINE_POS3_COLOR3,
                            0,
                            planes.as_ptr() as i32,
                            3,
                        );
                        if pipe > 0 {
                            st.mp4_pipeline = pipe;
                            st.mp4_planes = planes;
                            st.mp4_quad_w = 0;
                            need_submit = true;
                        }
                    }
                    if vw != st.vid_w || vh != st.vid_h {
                        st.vid_w = vw;
                        st.vid_h = vh;
                        st.mp4_quad_w = 0;
                        need_submit = true;
                    }
                }
                if st.mp4_pipeline > 0 && (st.mp4_quad_w != st.ui_w || st.mp4_quad_h != st.ui_h) {
                    update_mp4_quad(st);
                    need_submit = true;
                }

                if !st.media_opening && !st.media_eof && !st.paused && !st.seeking && !st.vol_dragging
                {
                    st.osd_timer_ms = st.osd_timer_ms.saturating_sub(dt_ms.max(0) as u32);
                }
                let osd_vis = st.osd_timer_ms > 0
                    || st.paused
                    || st.media_opening
                    || st.media_eof
                    || st.seeking
                    || st.vol_dragging;
                let cur_tick = st.media_pos_ms / 1000;
                let mut show_ui = false;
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
                        need_submit = true;
                    }
                    show_ui = need_submit;
                } else if st.osd_was_visible {
                    st.osd_was_visible = false;
                    need_submit = true;
                }
                if need_submit {
                    if st.mp4_pipeline > 0 {
                        let _ = submit_pipeline(st.mp4_pipeline, st.vbuf);
                    }
                    if show_ui {
                        present_ui();
                    }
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
                let _ = media_set_volume(mh, st.volume_pct as i32);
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
                if *hdr.as_ptr().add(i) != *MAGIC.as_ptr().add(i) {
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
