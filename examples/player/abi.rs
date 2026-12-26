//! Imports `wasos_v0`, constantes y utilidades binarias de bajo nivel.

use core::cell::UnsafeCell;

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    pub fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    pub fn input_poll(out_ptr: i32) -> i32;
    pub fn log(ptr: i32, len: i32) -> i32;
    pub fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    pub fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    pub fn gpu_create_texture(width: i32, height: i32, format: i32) -> i32;
    pub fn gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32;
    pub fn gpu_create_texture_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        planes_ptr: i32,
        plane_count: i32,
    ) -> i32;
    pub fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    pub fn gpu_submit(ptr: i32, len: i32) -> i32;
    pub fn gpu_destroy(handle: i32) -> i32;
    pub fn resource_info(index: i32, out_ptr: i32) -> i32;
    pub fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    pub fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn resource_read_cancel(req_id: i64) -> i32;
    pub fn audio_open(
        sample_rate_hz: i32,
        channels: i32,
        sample_format: i32,
        ring_buffer_bytes: i32,
    ) -> i32;
    pub fn audio_write_pcm(stream_id: i32, ptr: i32, len: i32) -> i32;
    pub fn audio_clock_ms(stream_id: i32) -> i64;
    pub fn audio_close(stream_id: i32) -> i32;
    pub fn fs_pick_open(rights: i32) -> i64;
    pub fn fs_pick_poll() -> i64;
    pub fn fs_close(handle: i64) -> i32;
    pub fn fs_dir_pick_open(rights: i32) -> i64;
    pub fn fs_dir_pick_poll() -> i64;
    pub fn fs_dir_list(dir: i64, sub_ptr: i32, sub_len: i32, out_ptr: i32, out_cap: i32) -> i32;
    pub fn fs_dir_open_file(dir: i64, path_ptr: i32, path_len: i32, rights: i32) -> i64;
    pub fn fs_dir_close(dir: i64) -> i32;
    pub fn media_open(source_handle: i64) -> i64;
    pub fn media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn media_set_paused(handle: i64, paused: i32) -> i32;
    pub fn media_set_volume(handle: i64, volume_pct: i32) -> i32;
    pub fn media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn media_seek(handle: i64, position_ms: i64) -> i32;
    pub fn media_poll_frame(handle: i64, out_meta_ptr: i32, out_meta_cap: i32) -> i32;
    pub fn media_release_frame(handle: i64, lease_id: i64, generation: i64) -> i32;
    pub fn media_close(handle: i64) -> i32;
}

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
