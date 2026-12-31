//! Imports `wasos_v1`, constantes y utilidades binarias de bajo nivel.

use core::cell::UnsafeCell;

#[path = "../abi_v1.rs"]
mod abi_v1;
pub use abi_v1::{
    audio_clock_ms, audio_close, audio_open, audio_write_pcm, fs_close, fs_dir_close, fs_dir_list,
    fs_dir_open_file, fs_dir_pick_open, fs_dir_pick_poll, fs_pick_open, fs_pick_poll,
    gpu_create_buffer, gpu_create_shader, gpu_create_texture, gpu_create_texture_pipeline,
    gpu_destroy, gpu_submit_v0 as gpu_submit, gpu_write_buffer, gpu_write_texture, input_poll,
    log, media_close, media_info, media_open, media_poll_frame, media_release_frame, media_seek,
    media_set_paused, media_set_volume, media_video_planes, resource_info, resource_read_cancel,
    resource_read_poll, resource_read_start, surface_present,
};

pub const HDR_LEN: usize = 16;
pub const MAGIC: &[u8; 8] = b"WASAV01\0";
pub const MAX_W: usize = 64;
pub const MAX_H: usize = 64;
pub const MAX_FRAME_COUNT: u32 = 1024;
pub const MAX_FRAME_BYTES: usize = MAX_W * MAX_H + 2 * (MAX_W / 2) * (MAX_H / 2) + 7680;
pub const NONE: u32 = u32::MAX;

pub const SAMPLE_RATE: i32 = 48_000;
pub const CHANNELS: i32 = 2;
pub const FORMAT_PCM_I16: i32 = 1;
pub const RING_BYTES: i32 = 19_200; // 4800 frames = 100 ms

pub const TEX_R8_UNORM: i32 = 2;
pub const BUF_VERTEX: i32 = 1;
pub const PIPELINE_POS3_COLOR3: i32 = 1;

pub const PHASE_INIT: u8 = 0;
pub const PHASE_HDR: u8 = 1;
pub const PHASE_PLAY: u8 = 2;
pub const PHASE_STANDALONE: u8 = 3;
pub const PHASE_ERROR: u8 = 4;
pub const PHASE_MP4: u8 = 5;

pub const FS_RIGHT_READ: i32 = 0;
pub const FS_ABI_PENDING: i64 = 0;

pub const MAX_PLAYLIST: usize = 64;
pub const MAX_TRACK_NAME: usize = 96;
pub const DIR_LIST_CAP: usize = 16 * 1024;
pub const DIR_ENTRY_FILE: u8 = 1;

pub const LOOP_OFF: u8 = 0;
pub const LOOP_ONE: u8 = 1;
pub const LOOP_ALL: u8 = 2;

pub const MEDIA_ABI_INFO_BYTES: i32 = 48;
pub const MEDIA_ABI_FRAME_META_BYTES: i32 = 32;
pub const MEDIA_ABI_VIDEO_PLANES_BYTES: i32 = 20;
pub const MEDIA_ABI_OK: i32 = 0;
pub const MEDIA_ABI_EOF: i32 = 2;
pub const MEDIA_INFO_FLAG_HAS_VIDEO: u32 = 1;
pub const MEDIA_STATE_OPENING: u32 = 1;
pub const MEDIA_STATE_FAILED: u32 = 9;
pub const MEDIA_DURATION_UNKNOWN: u64 = u64::MAX;

pub const MAX_UI_W: usize = 1024;
pub const MAX_UI_H: usize = 768;
pub const BAR_H: usize = 64;
pub const OSD_TIMEOUT_MS: u32 = 3000;
pub const OSD_TOAST_MS: u32 = 1200;

pub const TOAST_NONE: u8 = 0;
pub const TOAST_VOL: u8 = 1;
pub const TOAST_MUTE: u8 = 2;
pub const TOAST_SEEK_FWD: u8 = 3;
pub const TOAST_SEEK_BACK: u8 = 4;
pub const TOAST_LOOP: u8 = 5;
pub const TOAST_SHUFFLE: u8 = 6;
pub const TOAST_JUMP: u8 = 7;

pub const ACCENT: u32 = rgba(56, 189, 248, 255);
pub const ACCENT_HI: u32 = rgba(125, 211, 252, 255);
pub const ACCENT_DIM: u32 = rgba(28, 86, 122, 255);
pub const BG_DARK: u32 = rgba(14, 18, 26, 255);
pub const PANEL_BG: u32 = rgba(18, 24, 36, 232);
pub const BTN_BG: u32 = rgba(30, 38, 54, 255);
pub const BTN_HI: u32 = rgba(46, 60, 84, 255);
pub const BORDER: u32 = rgba(52, 66, 92, 255);
pub const WHITE: u32 = rgba(242, 246, 252, 255);
pub const MUTED: u32 = rgba(154, 170, 194, 255);

#[repr(transparent)]
pub struct Cell<T>(pub UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

#[inline(always)]
pub fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    unsafe {
        u16::from_le(core::ptr::read_unaligned(
            bytes.as_ptr().add(off) as *const u16
        ))
    }
}

#[inline(always)]
pub fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    unsafe {
        u32::from_le(core::ptr::read_unaligned(
            bytes.as_ptr().add(off) as *const u32
        ))
    }
}

#[inline(always)]
pub fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    unsafe {
        u64::from_le(core::ptr::read_unaligned(
            bytes.as_ptr().add(off) as *const u64
        ))
    }
}

#[inline(always)]
pub fn read_i64_le(bytes: &[u8], off: usize) -> i64 {
    read_u64_le(bytes, off) as i64
}

#[inline(always)]
pub fn write_u32_le(dst: &mut [u8], off: usize, val: u32) {
    unsafe {
        core::ptr::write_unaligned(dst.as_mut_ptr().add(off) as *mut u32, val.to_le());
    }
}

pub fn log_str(s: &[u8]) {
    unsafe {
        let _ = log(s.as_ptr() as i32, s.len() as i32);
    }
}

pub fn ascii_upper(ch: u8) -> u8 {
    if ch >= b'a' && ch <= b'z' {
        ch - 32
    } else {
        ch
    }
}
