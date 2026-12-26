#![no_std]

mod abi;
mod gpu;
mod playlist;
mod ui;

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

use abi::*;
use gpu::*;
use playlist::*;
use ui::*;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

static HDR_BUF: Cell<[u8; HDR_LEN]> = Cell(UnsafeCell::new([0; HDR_LEN]));
static FRAME_BUF: Cell<[u8; MAX_FRAME_BYTES]> = Cell(UnsafeCell::new([0; MAX_FRAME_BYTES]));

pub struct State {
    pub phase: u8,
    pub paused: bool,
    pub has_gpu: bool,
    pub res_id: u64,
    pub res_size: u64,
    pub width: usize,
    pub height: usize,
    pub y_len: usize,
    pub uv_len: usize,
    pub audio_bytes: usize,
    pub frame_size: usize,
    pub frame_count: u32,
    pub frame_ms: u32,
    pub next_fetch: u32,
    pub cached_frame: u32,
    pub shown_frame: u32,
    pub audio_fed_frame: u32,
    pub audio_written_bytes: usize,
    pub elapsed_ms: u64,
    pub inflight_req: i64,
    pub stream_id: i32,
    pub tex_y: i32,
    pub tex_u: i32,
    pub tex_v: i32,
    pub shader: i32,
    pub pipeline: i32,
    pub vbuf: i32,
    pub mp4_pipeline: i32,
    pub mp4_planes: [u32; 3],
    pub vid_w: u32,
    pub vid_h: u32,
    pub mp4_quad_w: usize,
    pub mp4_quad_h: usize,
    pub file_handle: i64,
    pub pick_pending: bool,
    pub dir_handle: i64,
    pub dir_pick_pending: bool,
    pub playlist_len: usize,
    pub playlist_idx: usize,
    pub playlist_scroll: usize,
    pub loop_mode: u8,
    pub shuffle: bool,
    pub rng_state: u32,
    pub playlist_show: bool,
    pub pick_status: u8,
    pub media_handle: i64,
    pub media_pos_ms: u64,
    pub media_duration_ms: u64,
    pub media_has_video: bool,
    pub media_eof: bool,
    pub media_opening: bool,
    pub ui_w: usize,
    pub ui_h: usize,
    pub mouse_x: usize,
    pub mouse_y: usize,
    pub seeking: bool,
    pub seek_preview_ms: u64,
    pub volume_pct: u8,
    pub saved_vol: u8,
    pub vol_dragging: bool,
    pub osd_timer_ms: u32,
    pub osd_was_visible: bool,
    pub toast_kind: u8,
    pub toast_timer_ms: u32,
    pub last_ui_tick: u64,
    pub last_ui_mode: u8,
    pub ui_dirty: bool,
    pub error_shown: bool,
}

pub static STATE: Cell<State> = Cell(UnsafeCell::new(State {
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
    dir_handle: 0,
    dir_pick_pending: false,
    playlist_len: 0,
    playlist_idx: 0,
    playlist_scroll: 0,
    loop_mode: LOOP_OFF,
    shuffle: false,
    rng_state: 0x5A17_9C3D,
    playlist_show: true,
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
    toast_kind: TOAST_NONE,
    toast_timer_ms: 0,
    last_ui_tick: u64::MAX,
    last_ui_mode: 255,
    ui_dirty: true,
    error_shown: false,
}));

fn trigger_toast(st: &mut State, kind: u8) {
    st.toast_kind = kind;
    st.toast_timer_ms = OSD_TOAST_MS;
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    st.ui_dirty = true;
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
    trigger_toast(st, if clamped == 0 { TOAST_MUTE } else { TOAST_VOL });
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

pub unsafe fn close_media_and_file(st: &mut State) {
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

pub unsafe fn enter_error(st: &mut State) {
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
    trigger_toast(st, if delta >= 0 { TOAST_SEEK_FWD } else { TOAST_SEEK_BACK });
}

#[inline(never)]
#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    unsafe {
        let st = &mut *STATE.0.get();
        close_media_and_file(st);
        close_playlist_dir(st);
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
        st.dir_pick_pending = false;
        st.playlist_scroll = 0;
        st.loop_mode = LOOP_OFF;
        st.shuffle = false;
        st.rng_state = 0x5A17_9C3D;
        st.playlist_show = true;
        st.pick_status = 0;
        st.osd_timer_ms = OSD_TIMEOUT_MS;
        st.osd_was_visible = true;
        st.toast_kind = TOAST_NONE;
        st.toast_timer_ms = 0;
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
                close_playlist_dir(st);
                open_picked_file(st, h);
            } else if h != FS_ABI_PENDING {
                st.pick_pending = false;
                st.pick_status = 2;
                st.ui_dirty = true;
                log_str(b"player_pick_cancelled");
            }
        }
        if st.dir_pick_pending {
            let h = fs_dir_pick_poll();
            if h > 0 {
                st.dir_pick_pending = false;
                st.pick_status = 0;
                open_picked_dir(st, h);
            } else if h != FS_ABI_PENDING {
                st.dir_pick_pending = false;
                st.pick_status = 2;
                st.ui_dirty = true;
                log_str(b"player_dir_pick_cancelled");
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
            let is_open_dir_key = kind == 1 && (a == b'f' as u32 || a == b'F' as u32);
            let is_loop_key = kind == 1 && (a == b'r' as u32 || a == b'R' as u32);
            let is_next_key =
                kind == 1 && (a == b'n' as u32 || a == b'N' as u32 || a == b']' as u32);
            let is_prev_key =
                kind == 1 && (a == b'b' as u32 || a == b'B' as u32 || a == b'[' as u32);
            let is_list_key = kind == 1 && (a == b'l' as u32 || a == b'L' as u32);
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
            if is_open_dir_key
                && (st.phase == PHASE_STANDALONE
                    || st.phase == PHASE_MP4
                    || st.phase == PHASE_PLAY
                    || st.phase == PHASE_HDR
                    || st.phase == PHASE_ERROR)
            {
                start_pick_dir(st);
                continue;
            }
            if is_loop_key {
                cycle_loop_mode(st);
                continue;
            }
            if is_list_key {
                st.playlist_show = !st.playlist_show;
                st.osd_timer_ms = OSD_TIMEOUT_MS;
                st.ui_dirty = true;
                continue;
            }

            if st.phase == PHASE_STANDALONE {
                let top = l.bar_y.saturating_sub(152) / 2;
                let bx = l.w.saturating_sub(160) / 2;
                if kind == 4 {
                    if in_rect(st.mouse_x, st.mouse_y, bx, top + 92, 160, 32)
                        || in_rect(st.mouse_x, st.mouse_y, l.open_x, l.by, 64, 26)
                    {
                        start_pick_file(st);
                    } else if in_rect(st.mouse_x, st.mouse_y, bx, top + 130, 160, 28)
                        || (l.dir_x < l.open_x
                            && in_rect(st.mouse_x, st.mouse_y, l.dir_x, l.by, 44, 26))
                    {
                        start_pick_dir(st);
                    } else if in_rect(st.mouse_x, st.mouse_y, l.rep_x, l.by, 40, 26) {
                        cycle_loop_mode(st);
                    }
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
                    close_playlist_dir(st);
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
                    close_playlist_dir(st);
                    st.phase = PHASE_STANDALONE;
                    st.pick_status = 0;
                    st.ui_dirty = true;
                } else if is_next_key {
                    next_track(st);
                } else if is_prev_key {
                    prev_track(st);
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
                        if hit_playlist_panel(st, st.mouse_x, st.mouse_y) {
                            let max_rows = playlist_max_rows(st.ui_h);
                            let max_scroll = st.playlist_len.saturating_sub(max_rows);
                            if dy > 0 {
                                st.playlist_scroll = st.playlist_scroll.saturating_sub(1);
                            } else {
                                st.playlist_scroll = (st.playlist_scroll + 1).min(max_scroll);
                            }
                            st.osd_timer_ms = OSD_TIMEOUT_MS;
                            st.ui_dirty = true;
                        } else if st.mouse_y >= l.bar_y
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
                    if let Some(target_idx) = hit_playlist_row(st, px, py) {
                        open_playlist_index(st, target_idx);
                    } else if in_rect(px, py, l.track_x, l.bar_y + 4, l.track_w, 22) {
                        if has_duration(st) {
                            let target = x_to_ms(px, &l, st.media_duration_ms);
                            st.seeking = true;
                            st.seek_preview_ms = target;
                            st.osd_timer_ms = OSD_TIMEOUT_MS;
                            st.ui_dirty = true;
                        }
                    } else if in_rect(px, py, 12, l.by, 34, 26) {
                        toggle_mp4_pause(st);
                    } else if in_rect(px, py, 50, l.by, 28, 26) {
                        seek_mp4_delta(st, -5_000);
                    } else if in_rect(px, py, 82, l.by, 28, 26) {
                        close_media_and_file(st);
                        close_playlist_dir(st);
                        st.phase = PHASE_STANDALONE;
                        st.pick_status = 0;
                        st.ui_dirty = true;
                    } else if in_rect(px, py, 114, l.by, 28, 26) {
                        seek_mp4_delta(st, 5_000);
                    } else if st.playlist_len > 1
                        && l.mute_x > 218
                        && in_rect(px, py, 146, l.by, 24, 26)
                    {
                        prev_track(st);
                    } else if st.playlist_len > 1
                        && l.mute_x > 218
                        && in_rect(px, py, 174, l.by, 24, 26)
                    {
                        next_track(st);
                    } else if in_rect(px, py, l.mute_x, l.by, 22, 26) {
                        toggle_mute(st);
                    } else if in_rect(px, py, l.vol_x, l.by, l.vol_w, 26) {
                        st.vol_dragging = true;
                        apply_volume(st, x_to_vol(px, &l));
                    } else if st.playlist_len > 1
                        && l.shuf_x < l.rep_x
                        && in_rect(px, py, l.shuf_x, l.by, 34, 26)
                    {
                        toggle_shuffle(st);
                    } else if st.playlist_len > 0
                        && l.list_x < l.shuf_x
                        && in_rect(px, py, l.list_x, l.by, 34, 26)
                    {
                        st.playlist_show = !st.playlist_show;
                        st.osd_timer_ms = OSD_TIMEOUT_MS;
                        st.ui_dirty = true;
                    } else if in_rect(px, py, l.rep_x, l.by, 40, 26) {
                        cycle_loop_mode(st);
                    } else if l.dir_x < l.open_x && in_rect(px, py, l.dir_x, l.by, 44, 26) {
                        start_pick_dir(st);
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
                    } else if a == b's' as u32 || a == b'S' as u32 {
                        toggle_shuffle(st);
                    } else if (b'0' as u32..=b'9' as u32).contains(&a) && has_duration(st) {
                        let digit = (a - b'0' as u32) as u64;
                        let target = (digit * st.media_duration_ms) / 10;
                        seek_mp4_to(st, target);
                        trigger_toast(st, TOAST_JUMP);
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
            if media_info(
                st.media_handle,
                m_info.as_mut_ptr() as i32,
                MEDIA_ABI_INFO_BYTES,
            ) < 0
            {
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
                if !st.media_eof {
                    if st.loop_mode == LOOP_ONE {
                        if media_seek(st.media_handle, 0) >= 0 {
                            st.media_pos_ms = 0;
                            st.media_eof = false;
                            st.paused = false;
                            let _ = media_set_paused(st.media_handle, 0);
                            st.ui_dirty = true;
                            log_str(b"player_loop_one");
                        } else {
                            st.media_eof = true;
                        }
                    } else if st.playlist_len > 0 {
                        if st.shuffle && st.playlist_len > 1 {
                            if st.loop_mode == LOOP_ALL || st.playlist_idx + 1 < st.playlist_len {
                                if st.playlist_idx + 1 < st.playlist_len {
                                    log_str(b"player_playlist_next");
                                } else {
                                    log_str(b"player_loop_all");
                                }
                                next_track(st);
                                return;
                            } else {
                                st.media_eof = true;
                            }
                        } else if st.playlist_idx + 1 < st.playlist_len {
                            log_str(b"player_playlist_next");
                            open_playlist_index(st, st.playlist_idx + 1);
                            return;
                        } else if st.loop_mode == LOOP_ALL {
                            log_str(b"player_loop_all");
                            open_playlist_index(st, 0);
                            return;
                        } else {
                            st.media_eof = true;
                        }
                    } else if st.loop_mode == LOOP_ALL {
                        if media_seek(st.media_handle, 0) >= 0 {
                            st.media_pos_ms = 0;
                            st.media_eof = false;
                            st.paused = false;
                            let _ = media_set_paused(st.media_handle, 0);
                            st.ui_dirty = true;
                            log_str(b"player_loop_all");
                        } else {
                            st.media_eof = true;
                        }
                    } else {
                        st.media_eof = true;
                    }
                }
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
                if (st.mp4_pipeline <= 0 || new_video_frame)
                    && media_video_planes(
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

                if st.toast_timer_ms > 0 {
                    st.toast_timer_ms = st.toast_timer_ms.saturating_sub(dt_ms.max(0) as u32);
                    if st.toast_timer_ms == 0 {
                        st.toast_kind = TOAST_NONE;
                        st.ui_dirty = true;
                    }
                }
                if !st.media_opening
                    && !st.media_eof
                    && !st.paused
                    && !st.seeking
                    && !st.vol_dragging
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
            let rc = resource_read_poll(
                st.inflight_req,
                buf.as_mut_ptr() as i32,
                st.frame_size as i32,
            );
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
                let wrote = audio_write_pcm(st.stream_id, buf.as_ptr().add(off) as i32, rem as i32);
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
