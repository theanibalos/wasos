//! Selección de archivos/carpetas confinadas, lista de reproducción y modos de bucle.

use core::cell::UnsafeCell;

use crate::abi::*;
use crate::{State, close_media_and_file, enter_error};

pub static DIR_LIST_BUF: Cell<[u8; DIR_LIST_CAP]> = Cell(UnsafeCell::new([0; DIR_LIST_CAP]));
pub static PLAYLIST_NAMES: Cell<[[u8; MAX_TRACK_NAME]; MAX_PLAYLIST]> =
    Cell(UnsafeCell::new([[0; MAX_TRACK_NAME]; MAX_PLAYLIST]));
pub static PLAYLIST_LENS: Cell<[u8; MAX_PLAYLIST]> = Cell(UnsafeCell::new([0; MAX_PLAYLIST]));

pub unsafe fn close_playlist_dir(st: &mut State) {
    if st.dir_handle > 0 {
        unsafe {
            let _ = fs_dir_close(st.dir_handle);
        }
        st.dir_handle = 0;
    }
    st.playlist_len = 0;
    st.playlist_idx = 0;
    st.playlist_scroll = 0;
}

pub fn eq_ascii_ci(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0usize;
    while i < a.len() {
        if ascii_upper(a[i]) != ascii_upper(b[i]) {
            return false;
        }
        i += 1;
    }
    true
}

pub fn is_media_ext(name: &[u8]) -> bool {
    let mut dot = None;
    let mut i = 0usize;
    while i < name.len() {
        if name[i] == b'.' {
            dot = Some(i + 1);
        }
        i += 1;
    }
    let Some(pos) = dot else {
        return false;
    };
    let ext = &name[pos..];
    eq_ascii_ci(ext, b"mp3")
        || eq_ascii_ci(ext, b"m4a")
        || eq_ascii_ci(ext, b"mp4")
        || eq_ascii_ci(ext, b"webm")
        || eq_ascii_ci(ext, b"mkv")
        || eq_ascii_ci(ext, b"aac")
        || eq_ascii_ci(ext, b"ogg")
        || eq_ascii_ci(ext, b"opus")
        || eq_ascii_ci(ext, b"wav")
        || eq_ascii_ci(ext, b"flac")
}

pub unsafe fn start_pick_file(st: &mut State) {
    let h = unsafe { fs_pick_open(FS_RIGHT_READ) };
    if h > 0 {
        st.pick_pending = false;
        st.dir_pick_pending = false;
        st.pick_status = 0;
        unsafe {
            close_playlist_dir(st);
            open_picked_file(st, h);
        }
    } else if h == FS_ABI_PENDING {
        st.pick_pending = true;
        st.dir_pick_pending = false;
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

pub unsafe fn start_pick_dir(st: &mut State) {
    let h = unsafe { fs_dir_pick_open(FS_RIGHT_READ) };
    if h > 0 {
        st.dir_pick_pending = false;
        st.pick_pending = false;
        st.pick_status = 0;
        unsafe { open_picked_dir(st, h) };
    } else if h == FS_ABI_PENDING {
        st.dir_pick_pending = true;
        st.pick_pending = false;
        st.pick_status = 1;
        st.ui_dirty = true;
        log_str(b"player_dir_pick_pending");
    } else {
        st.dir_pick_pending = false;
        st.pick_status = 2;
        st.ui_dirty = true;
        log_str(b"player_dir_pick_denied");
    }
}

pub unsafe fn open_picked_dir(st: &mut State, dir_handle: i64) {
    unsafe {
        close_media_and_file(st);
        close_playlist_dir(st);
    }
    let buf = unsafe { &mut *DIR_LIST_BUF.0.get() };
    let n = unsafe {
        fs_dir_list(
            dir_handle,
            0,
            0,
            buf.as_mut_ptr() as i32,
            DIR_LIST_CAP as i32,
        )
    };
    if n < 4 {
        unsafe {
            let _ = fs_dir_close(dir_handle);
        }
        st.pick_status = 2;
        st.ui_dirty = true;
        log_str(b"player_playlist_err");
        return;
    }
    let total = n as usize;
    let count = read_u32_le(buf, 0) as usize;
    let names = unsafe { &mut *PLAYLIST_NAMES.0.get() };
    let lens = unsafe { &mut *PLAYLIST_LENS.0.get() };
    let mut off = 4usize;
    let mut found = 0usize;
    let mut i = 0usize;
    while i < count && off + 12 <= total && found < MAX_PLAYLIST {
        let kind = buf[off];
        let name_len = read_u16_le(buf, off + 2) as usize;
        let name_start = off + 12;
        let name_end = name_start + name_len;
        if name_end > total {
            break;
        }
        if kind == DIR_ENTRY_FILE && name_len > 0 && name_len <= MAX_TRACK_NAME {
            let slice = &buf[name_start..name_end];
            if is_media_ext(slice) {
                let mut k = 0usize;
                while k < name_len {
                    names[found][k] = slice[k];
                    k += 1;
                }
                lens[found] = name_len as u8;
                found += 1;
            }
        }
        off = name_end;
        i += 1;
    }
    if found == 0 {
        unsafe {
            let _ = fs_dir_close(dir_handle);
        }
        st.pick_status = 3;
        st.ui_dirty = true;
        log_str(b"player_playlist_empty");
        return;
    }
    st.dir_handle = dir_handle;
    st.playlist_len = found;
    st.playlist_idx = 0;
    st.playlist_scroll = 0;
    st.playlist_show = true;
    log_str(b"player_playlist_loaded");
    unsafe { open_playlist_index(st, 0) };
}

pub unsafe fn open_playlist_index(st: &mut State, idx: usize) {
    if st.dir_handle <= 0 || idx >= st.playlist_len {
        return;
    }
    let names = unsafe { &*PLAYLIST_NAMES.0.get() };
    let lens = unsafe { &*PLAYLIST_LENS.0.get() };
    let nlen = lens[idx] as usize;
    let ptr = names[idx].as_ptr() as i32;
    let fh = unsafe { fs_dir_open_file(st.dir_handle, ptr, nlen as i32, FS_RIGHT_READ) };
    if fh > 0 {
        st.playlist_idx = idx;
        let max_rows = crate::ui::playlist_max_rows(st.ui_h);
        if idx < st.playlist_scroll {
            st.playlist_scroll = idx;
        } else if idx >= st.playlist_scroll + max_rows {
            st.playlist_scroll = idx + 1 - max_rows;
        }
        let max_scroll = st.playlist_len.saturating_sub(max_rows);
        if st.playlist_scroll > max_scroll {
            st.playlist_scroll = max_scroll;
        }
        log_str(b"player_playlist_track");
        unsafe { open_picked_file(st, fh) };
    } else {
        st.error_shown = false;
        unsafe { enter_error(st) };
        log_str(b"player_playlist_open_err");
    }
}

pub fn xorshift32(st: &mut State) -> u32 {
    let mut x = if st.rng_state == 0 {
        0x5A17_9C3D
    } else {
        st.rng_state
    };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    st.rng_state = x;
    x
}

pub unsafe fn toggle_shuffle(st: &mut State) {
    st.shuffle = !st.shuffle;
    st.toast_kind = TOAST_SHUFFLE;
    st.toast_timer_ms = OSD_TOAST_MS;
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    st.ui_dirty = true;
}

pub unsafe fn cycle_loop_mode(st: &mut State) {
    st.loop_mode = match st.loop_mode {
        LOOP_OFF => LOOP_ONE,
        LOOP_ONE => LOOP_ALL,
        _ => LOOP_OFF,
    };
    st.toast_kind = TOAST_LOOP;
    st.toast_timer_ms = OSD_TOAST_MS;
    st.osd_timer_ms = OSD_TIMEOUT_MS;
    st.ui_dirty = true;
    match st.loop_mode {
        LOOP_ONE => log_str(b"player_loop_mode_one"),
        LOOP_ALL => log_str(b"player_loop_mode_all"),
        _ => log_str(b"player_loop_mode_off"),
    }
}

pub unsafe fn next_track(st: &mut State) {
    if st.playlist_len == 0 {
        return;
    }
    let next = if st.shuffle && st.playlist_len > 1 {
        let mut pick = (xorshift32(st) as usize) % (st.playlist_len - 1);
        if pick >= st.playlist_idx {
            pick += 1;
        }
        pick
    } else if st.playlist_idx + 1 < st.playlist_len {
        st.playlist_idx + 1
    } else {
        0
    };
    unsafe { open_playlist_index(st, next) };
}

pub unsafe fn prev_track(st: &mut State) {
    if st.playlist_len == 0 {
        return;
    }
    let prev = if st.playlist_idx > 0 {
        st.playlist_idx - 1
    } else {
        st.playlist_len - 1
    };
    unsafe { open_playlist_index(st, prev) };
}

pub unsafe fn open_picked_file(st: &mut State, file_handle: i64) {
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
