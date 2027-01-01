//! Shim mínimo sin dependencias sobre los 20 imports estándar de `wasos_v1`
//! para las demos independientes en `examples/*/main.rs`.
#![allow(dead_code)]

use core::sync::atomic::{AtomicU32, Ordering};

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    pub fn io_submit(sq_ptr: i32, count: i32) -> i32;
    pub fn io_poll(cq_ptr: i32, max_count: i32) -> i32;
    pub fn io_cancel(req_id: i64) -> i32;
    pub fn handle_close(handle: i64) -> i32;
    pub fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    pub fn input_poll(out_ptr: i32) -> i32;
    pub fn input_capture(enable: i32) -> i32;
    pub fn gamepad_state(pad: i32, out_ptr: i32) -> i32;
    pub fn time_now_ms() -> i64;
    pub fn random_get(buf_ptr: i32, buf_len: i32) -> i32;
    pub fn log(ptr: i32, len: i32) -> i32;
    pub fn nav_request(ptr: i32, len: i32, mode: i32) -> i32;
    pub fn gpu_caps(out_ptr: i32, out_cap: i32) -> i32;
    pub fn gpu_create(kind: i32, desc_ptr: i32, desc_len: i32) -> i64;
    pub fn gpu_write(
        handle: i64,
        dst_offset: i64,
        data_ptr: i32,
        data_len: i32,
        meta_ptr: i32,
        meta_len: i32,
    ) -> i32;
    pub fn gpu_copy(src: i64, dst: i64, desc_ptr: i32, desc_len: i32) -> i32;
    pub fn gpu_submit(cmd_ptr: i32, cmd_len: i32, flags: i32) -> i64;
    pub fn audio_write_pcm(handle: i64, ptr: i32, len: i32) -> i32;
    pub fn audio_clock_ms(handle: i64) -> i64;
    pub fn media_ctrl(handle: i64, op: i32, arg0: i64, out_ptr: i32, out_cap: i32) -> i32;
}

const OP_FS_PICK_FILE: u16 = 1;
const OP_FS_PICK_DIR: u16 = 2;
const OP_FS_READ: u16 = 3;
const OP_FS_WRITE: u16 = 4;
const OP_FS_DIR_LIST: u16 = 5;
const OP_FS_DIR_OPEN_FILE: u16 = 6;
const OP_RESOURCE_INFO: u16 = 10;
const OP_RESOURCE_READ: u16 = 11;
const OP_AUDIO_OPEN: u16 = 30;
const OP_MEDIA_OPEN_FILE: u16 = 40;
const OP_MEDIA_OPEN_URL: u16 = 41;
const OP_MEDIA_DECODE_IMAGE: u16 = 42;
const OP_MEDIA_SEEK: u16 = 43;
const OP_GPU_READ_BUFFER: u16 = 50;
const OP_GPU_UPLOAD_FROM_FILE: u16 = 52;
const OP_STORAGE_GET: u16 = 60;
const OP_STORAGE_SET: u16 = 61;
const OP_CLIPBOARD_READ: u16 = 70;
const OP_CLIPBOARD_WRITE: u16 = 71;
const OP_LOCAL_LISTEN: u16 = 80;
const OP_LOCAL_ACCEPT: u16 = 81;
const OP_LOCAL_RECV: u16 = 82;
const OP_LOCAL_SEND: u16 = 83;

const GPU_KIND_BUFFER: i32 = 1;
const GPU_KIND_TEXTURE: i32 = 2;
const GPU_KIND_RENDER_TARGET: i32 = 3;
const GPU_KIND_BIND_GROUP: i32 = 4;
const GPU_KIND_SHADER: i32 = 5;
const GPU_KIND_RENDER_PIPELINE: i32 = 6;
const GPU_KIND_TEXTURE_PIPELINE: i32 = 7;
const GPU_KIND_BIND_GROUP_PIPELINE: i32 = 8;
const GPU_KIND_COMPUTE_PIPELINE: i32 = 9;

const MEDIA_OP_INFO: i32 = 1;
const MEDIA_OP_SET_PAUSED: i32 = 2;
const MEDIA_OP_SET_VOLUME: i32 = 3;
const MEDIA_OP_VIDEO_PLANES: i32 = 4;
const MEDIA_OP_POLL_FRAME: i32 = 5;
const MEDIA_OP_RELEASE_FRAME: i32 = 6;

static NEXT_REQ_ID: AtomicU32 = AtomicU32::new(1);

fn next_req_id() -> u64 {
    NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed) as u64
}

#[allow(clippy::too_many_arguments)]
fn encode_sq(
    req_id: u64,
    op: u16,
    flags: u16,
    handle: i64,
    offset: i64,
    arg0: u64,
    arg1: u64,
    ptr: u32,
    len: u32,
    out_ptr: u32,
    out_cap: u32,
) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0..8].copy_from_slice(&req_id.to_le_bytes());
    b[8..10].copy_from_slice(&op.to_le_bytes());
    b[10..12].copy_from_slice(&flags.to_le_bytes());
    b[16..24].copy_from_slice(&handle.to_le_bytes());
    b[24..32].copy_from_slice(&offset.to_le_bytes());
    b[32..40].copy_from_slice(&arg0.to_le_bytes());
    b[40..48].copy_from_slice(&arg1.to_le_bytes());
    b[48..52].copy_from_slice(&ptr.to_le_bytes());
    b[52..56].copy_from_slice(&len.to_le_bytes());
    b[56..60].copy_from_slice(&out_ptr.to_le_bytes());
    b[60..64].copy_from_slice(&out_cap.to_le_bytes());
    b
}

fn decode_cq(b: &[u8; 32]) -> (u64, i32, i64, u64) {
    let req_id = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let status = i32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let value = i64::from_le_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
    let aux = u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);
    (req_id, status, value, aux)
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn io_exec_sync(
    op: u16,
    flags: u16,
    handle: i64,
    offset: i64,
    arg0: u64,
    arg1: u64,
    ptr: i32,
    len: i32,
    out_ptr: i32,
    out_cap: i32,
) -> (i32, i64, u64) {
    let sq = encode_sq(
        next_req_id(),
        op,
        flags,
        handle,
        offset,
        arg0,
        arg1,
        ptr as u32,
        len as u32,
        out_ptr as u32,
        out_cap as u32,
    );
    let rc = unsafe { io_submit(sq.as_ptr() as i32, 1) };
    if rc < 0 {
        return (rc, 0, 0);
    }
    let mut cq = [0u8; 32];
    let got = unsafe { io_poll(cq.as_mut_ptr() as i32, 1) };
    if got <= 0 {
        return (if got == 0 { -5 } else { got }, 0, 0);
    }
    let (_id, status, value, aux) = decode_cq(&cq);
    (status, value, aux)
}

// --- Audio ---
pub unsafe fn audio_open(rate: i32, ch: i32, fmt: i32, ring: i32) -> i64 {
    let mut cfg = [0u8; 16];
    cfg[0..4].copy_from_slice(&(rate as u32).to_le_bytes());
    cfg[4..8].copy_from_slice(&(ch as u32).to_le_bytes());
    cfg[8..12].copy_from_slice(&(fmt as u32).to_le_bytes());
    cfg[12..16].copy_from_slice(&(ring as u32).to_le_bytes());
    let (st, val, _) = unsafe {
        io_exec_sync(
            OP_AUDIO_OPEN,
            0,
            0,
            0,
            0,
            0,
            cfg.as_ptr() as i32,
            16,
            0,
            0,
        )
    };
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn audio_close(handle: i64) -> i32 {
    unsafe { handle_close(handle) }
}

static LAST_PICK_REQ: AtomicU32 = AtomicU32::new(0);

// --- FS / Storage / Clipboard ---
pub unsafe fn fs_pick_open(rights: i32) -> i64 {
    let req_id = next_req_id();
    let sq = encode_sq(
        req_id,
        OP_FS_PICK_FILE,
        0,
        0,
        0,
        rights as u32 as u64,
        0,
        0,
        0,
        0,
        0,
    );
    let rc = unsafe { io_submit(sq.as_ptr() as i32, 1) };
    if rc < 0 {
        return rc as i64;
    }
    let mut cq = [0u8; 32];
    let got = unsafe { io_poll(cq.as_mut_ptr() as i32, 1) };
    if got == 0 {
        LAST_PICK_REQ.store(req_id as u32, Ordering::Relaxed);
        return 0;
    }
    if got < 0 {
        return got as i64;
    }
    let (_id, st, val, _) = decode_cq(&cq);
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn fs_pick_cancel() -> i32 {
    let req = LAST_PICK_REQ.swap(0, Ordering::Relaxed);
    if req == 0 {
        return -3;
    }
    unsafe { io_cancel(req as i64) }
}

pub unsafe fn fs_pick_poll() -> i64 {
    let mut cq = [0u8; 32];
    let got = unsafe { io_poll(cq.as_mut_ptr() as i32, 1) };
    if got <= 0 {
        return got as i64;
    }
    let (_id, st, val, _) = decode_cq(&cq);
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn fs_read(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_FS_READ, 0, handle, offset, 0, 0, 0, 0, out_ptr, out_cap) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn fs_write(handle: i64, ptr: i32, len: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_FS_WRITE, 0, handle, 0, 0, 0, ptr, len, 0, 0) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn fs_close(handle: i64) -> i32 {
    unsafe { handle_close(handle) }
}

pub unsafe fn fs_dir_pick_open(rights: i32) -> i64 {
    let sq = encode_sq(
        next_req_id(),
        OP_FS_PICK_DIR,
        0,
        0,
        0,
        rights as u32 as u64,
        0,
        0,
        0,
        0,
        0,
    );
    let rc = unsafe { io_submit(sq.as_ptr() as i32, 1) };
    if rc < 0 {
        return rc as i64;
    }
    let mut cq = [0u8; 32];
    let got = unsafe { io_poll(cq.as_mut_ptr() as i32, 1) };
    if got <= 0 {
        return got as i64;
    }
    let (_id, st, val, _) = decode_cq(&cq);
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn fs_dir_pick_poll() -> i64 {
    unsafe { fs_pick_poll() }
}

pub unsafe fn fs_dir_list(dir: i64, sub_ptr: i32, sub_len: i32, out_ptr: i32, out_cap: i32) -> i32 {
    let (st, val, _) = unsafe {
        io_exec_sync(
            OP_FS_DIR_LIST,
            0,
            dir,
            0,
            0,
            0,
            sub_ptr,
            sub_len,
            out_ptr,
            out_cap,
        )
    };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn fs_dir_open_file(dir: i64, path_ptr: i32, path_len: i32, rights: i32) -> i64 {
    let (st, val, _) = unsafe {
        io_exec_sync(
            OP_FS_DIR_OPEN_FILE,
            0,
            dir,
            0,
            rights as u32 as u64,
            0,
            path_ptr,
            path_len,
            0,
            0,
        )
    };
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn fs_dir_close(dir: i64) -> i32 {
    unsafe { handle_close(dir) }
}

pub unsafe fn clipboard_read(out_ptr: i32, out_cap: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_CLIPBOARD_READ, 0, 0, 0, 0, 0, 0, 0, out_ptr, out_cap) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn clipboard_write(ptr: i32, len: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_CLIPBOARD_WRITE, 0, 0, 0, 0, 0, ptr, len, 0, 0) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn storage_get(k_ptr: i32, k_len: i32, out_ptr: i32, out_cap: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_STORAGE_GET, 0, 0, 0, 0, 0, k_ptr, k_len, out_ptr, out_cap) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn storage_set(k_ptr: i32, k_len: i32, v_ptr: i32, v_len: i32) -> i32 {
    let (st, _, _) =
        unsafe { io_exec_sync(OP_STORAGE_SET, 0, 0, 0, 0, 0, k_ptr, k_len, v_ptr, v_len) };
    st
}

// --- Resources ---
pub unsafe fn resource_info(index: i32, out_ptr: i32) -> i32 {
    let (st, val, _) = unsafe {
        io_exec_sync(
            OP_RESOURCE_INFO,
            0,
            0,
            0,
            index as u32 as u64,
            0,
            0,
            0,
            out_ptr,
            16,
        )
    };
    if st == 0 { val as i32 } else { st }
}

const RES_SLOTS: usize = 4;
const RES_SLOT_CAP: usize = 16 * 1024;
static mut RES_STAGING: [[u8; RES_SLOT_CAP]; RES_SLOTS] = [[0; RES_SLOT_CAP]; RES_SLOTS];
static mut RES_SLOT_REQ: [u64; RES_SLOTS] = [0; RES_SLOTS];
static mut RES_SLOT_RESULT: [i32; RES_SLOTS] = [i32::MIN; RES_SLOTS];

pub unsafe fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64 {
    if len <= 0 || (len as usize) > RES_SLOT_CAP {
        return -1;
    }
    let Some(slot) = (0..RES_SLOTS).find(|&i| unsafe { RES_SLOT_REQ[i] == 0 }) else {
        return -4;
    };
    let req_id = next_req_id();
    let out_ptr = unsafe { RES_STAGING[slot].as_mut_ptr() as u32 };
    let sq = encode_sq(
        req_id,
        OP_RESOURCE_READ,
        0,
        res_id,
        offset,
        len as u32 as u64,
        0,
        0,
        0,
        out_ptr,
        len as u32,
    );
    let rc = unsafe { io_submit(sq.as_ptr() as i32, 1) };
    if rc < 0 {
        rc as i64
    } else {
        unsafe {
            RES_SLOT_REQ[slot] = req_id;
            RES_SLOT_RESULT[slot] = i32::MIN;
        }
        req_id as i64
    }
}

pub unsafe fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32 {
    let target = req_id as u64;
    let Some(slot) = (0..RES_SLOTS).find(|&i| unsafe { RES_SLOT_REQ[i] == target }) else {
        return -3;
    };
    let mut cq = [0u8; 32];
    for _ in 0..RES_SLOTS {
        if unsafe { io_poll(cq.as_mut_ptr() as i32, 1) } <= 0 {
            break;
        }
        let (cid, st, val, _) = decode_cq(&cq);
        if let Some(j) = (0..RES_SLOTS).find(|&j| unsafe { RES_SLOT_REQ[j] == cid }) {
            unsafe {
                RES_SLOT_RESULT[j] = if st == 0 { val as i32 } else { st };
            }
        }
    }
    let res = unsafe { RES_SLOT_RESULT[slot] };
    if res == i32::MIN {
        return 0;
    }
    if res > 0 {
        if out_cap < res {
            return -1;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                RES_STAGING[slot].as_ptr(),
                out_ptr as *mut u8,
                res as usize,
            );
        }
    }
    unsafe {
        RES_SLOT_REQ[slot] = 0;
        RES_SLOT_RESULT[slot] = i32::MIN;
    }
    res
}

pub unsafe fn resource_read_cancel(req_id: i64) -> i32 {
    let target = req_id as u64;
    if let Some(i) = (0..RES_SLOTS).find(|&i| unsafe { RES_SLOT_REQ[i] == target }) {
        unsafe {
            RES_SLOT_REQ[i] = 0;
            RES_SLOT_RESULT[i] = i32::MIN;
        }
    }
    unsafe { io_cancel(req_id) }
}

// --- GPU ---
pub unsafe fn gpu_create_buffer(usage: i32, size: i32) -> i32 {
    let mut d = [0u8; 8];
    d[0..4].copy_from_slice(&(usage as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    unsafe { gpu_create(GPU_KIND_BUFFER, d.as_ptr() as i32, 8) as i32 }
}

pub unsafe fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32 {
    unsafe { gpu_write(handle as i64, offset as i64, ptr, len, 0, 0) }
}

pub unsafe fn gpu_read_buffer(handle: i32, offset: i32, out_ptr: i32, len: i32) -> i32 {
    let (st, _val, _) = unsafe {
        io_exec_sync(
            OP_GPU_READ_BUFFER,
            0,
            handle as i64,
            offset as i64,
            0,
            0,
            0,
            0,
            out_ptr,
            len,
        )
    };
    if st == 0 { 0 } else { st }
}

pub unsafe fn gpu_upload_from_file(
    file_handle: i64,
    file_offset: i64,
    gpu_buf: i32,
    gpu_offset: i32,
    len: i32,
) -> i32 {
    let (st, _val, _) = unsafe {
        io_exec_sync(
            OP_GPU_UPLOAD_FROM_FILE,
            0,
            file_handle,
            file_offset,
            gpu_buf as u32 as u64,
            gpu_offset as u32 as u64,
            0,
            len,
            0,
            0,
        )
    };
    if st == 0 { 0 } else { st }
}

pub unsafe fn gpu_create_texture(w: i32, h: i32, fmt: i32) -> i32 {
    let mut d = [0u8; 12];
    d[0..4].copy_from_slice(&(w as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(h as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(fmt as u32).to_le_bytes());
    unsafe { gpu_create(GPU_KIND_TEXTURE, d.as_ptr() as i32, 12) as i32 }
}

pub unsafe fn gpu_write_texture(handle: i32, bpr: i32, ptr: i32, len: i32) -> i32 {
    let meta = (bpr as u32).to_le_bytes();
    unsafe { gpu_write(handle as i64, 0, ptr, len, meta.as_ptr() as i32, 4) }
}

pub unsafe fn gpu_create_render_target(w: i32, h: i32, fmt: i32) -> i32 {
    let mut d = [0u8; 12];
    d[0..4].copy_from_slice(&(w as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(h as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(fmt as u32).to_le_bytes());
    unsafe { gpu_create(GPU_KIND_RENDER_TARGET, d.as_ptr() as i32, 12) as i32 }
}

pub unsafe fn gpu_create_bind_group(entries_ptr: i32, count: i32) -> i32 {
    if count <= 0 || count > 16 {
        return -1;
    }
    let mut d = [0u8; 4 + 16 * 20];
    d[0..4].copy_from_slice(&(count as u32).to_le_bytes());
    let src = entries_ptr as *const u32;
    for i in 0..(count as usize) {
        let base = 4 + i * 20;
        let b0 = unsafe { *src.add(i * 3) };
        let b1 = unsafe { *src.add(i * 3 + 1) };
        let b2 = unsafe { *src.add(i * 3 + 2) };
        d[base..base + 4].copy_from_slice(&b0.to_le_bytes());
        d[base + 4..base + 8].copy_from_slice(&b1.to_le_bytes());
        d[base + 8..base + 12].copy_from_slice(&b2.to_le_bytes());
    }
    let total = 4 + (count as usize) * 20;
    unsafe { gpu_create(GPU_KIND_BIND_GROUP, d.as_ptr() as i32, total as i32) as i32 }
}

pub unsafe fn gpu_create_shader(ptr: i32, len: i32) -> i32 {
    unsafe { gpu_create(GPU_KIND_SHADER, ptr, len) as i32 }
}

pub unsafe fn gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32 {
    let mut d = [0u8; 12];
    d[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
    unsafe { gpu_create(GPU_KIND_RENDER_PIPELINE, d.as_ptr() as i32, 12) as i32 }
}

pub unsafe fn gpu_create_texture_pipeline(
    shader: i32,
    layout: i32,
    flags: i32,
    planes_ptr: i32,
    plane_count: i32,
) -> i32 {
    if plane_count != 1 && plane_count != 3 {
        return -1;
    }
    let mut d = [0u8; 16 + 12];
    d[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
    d[12..16].copy_from_slice(&(plane_count as u32).to_le_bytes());
    let src = planes_ptr as *const u32;
    for i in 0..(plane_count as usize) {
        let off = 16 + i * 4;
        let v = unsafe { *src.add(i) };
        d[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    let total = 16 + (plane_count as usize) * 4;
    unsafe { gpu_create(GPU_KIND_TEXTURE_PIPELINE, d.as_ptr() as i32, total as i32) as i32 }
}

pub unsafe fn gpu_create_bind_group_pipeline(
    shader: i32,
    layout: i32,
    flags: i32,
    bg_ptr: i32,
    bg_count: i32,
) -> i32 {
    if !(0..=4).contains(&bg_count) {
        return -1;
    }
    let mut d = [0u8; 16 + 16];
    d[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
    d[12..16].copy_from_slice(&(bg_count as u32).to_le_bytes());
    let src = bg_ptr as *const u32;
    for i in 0..(bg_count as usize) {
        let off = 16 + i * 4;
        let v = unsafe { *src.add(i) };
        d[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    let total = 16 + (bg_count as usize) * 4;
    unsafe { gpu_create(GPU_KIND_BIND_GROUP_PIPELINE, d.as_ptr() as i32, total as i32) as i32 }
}

pub unsafe fn gpu_create_compute_pipeline(
    shader: i32,
    entry_ptr: i32,
    entry_len: i32,
    bg_ptr: i32,
    bg_count: i32,
) -> i32 {
    if !(0..=4).contains(&bg_count) || entry_len <= 0 || entry_len > 128 {
        return -1;
    }
    let mut d = [0u8; 12 + 16 + 128];
    d[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
    d[4..8].copy_from_slice(&(entry_len as u32).to_le_bytes());
    d[8..12].copy_from_slice(&(bg_count as u32).to_le_bytes());
    let src = bg_ptr as *const u32;
    for i in 0..(bg_count as usize) {
        let off = 12 + i * 4;
        let v = unsafe { *src.add(i) };
        d[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    let start = 12 + (bg_count as usize) * 4;
    let e = unsafe { core::slice::from_raw_parts(entry_ptr as *const u8, entry_len as usize) };
    d[start..start + e.len()].copy_from_slice(e);
    unsafe { gpu_create(GPU_KIND_COMPUTE_PIPELINE, d.as_ptr() as i32, (start + e.len()) as i32) as i32 }
}

pub unsafe fn gpu_submit_v0(ptr: i32, len: i32) -> i32 {
    unsafe { gpu_submit(ptr, len, 0) as i32 }
}

pub unsafe fn gpu_destroy(handle: i32) -> i32 {
    unsafe { handle_close(handle as i64) }
}

// --- Media ---
pub unsafe fn media_open(source_handle: i64) -> i64 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_MEDIA_OPEN_FILE, 0, source_handle, 0, 0, 0, 0, 0, 0, 0) };
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn media_open_url(url_ptr: i32, url_len: i32) -> i64 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_MEDIA_OPEN_URL, 0, 0, 0, 0, 0, url_ptr, url_len, 0, 0) };
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn media_decode_image(
    src_ptr: i32,
    src_len: i32,
    max_w: i32,
    max_h: i32,
    dst_ptr: i32,
    dst_cap: i32,
    meta_ptr: i32,
) -> i32 {
    let (st, val, aux) = unsafe {
        io_exec_sync(
            OP_MEDIA_DECODE_IMAGE,
            0,
            0,
            0,
            max_w as u32 as u64,
            max_h as u32 as u64,
            src_ptr,
            src_len,
            dst_ptr,
            dst_cap,
        )
    };
    if st == 0 {
        let meta = meta_ptr as *mut u32;
        unsafe {
            *meta.add(0) = aux as u32;
            *meta.add(1) = (aux >> 32) as u32;
        }
        val as i32
    } else {
        st
    }
}

pub unsafe fn media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32 {
    unsafe { media_ctrl(handle, MEDIA_OP_INFO, 0, out_ptr, out_cap) }
}

pub unsafe fn media_set_paused(handle: i64, paused: i32) -> i32 {
    unsafe { media_ctrl(handle, MEDIA_OP_SET_PAUSED, paused as i64, 0, 0) }
}

pub unsafe fn media_set_volume(handle: i64, vol: i32) -> i32 {
    unsafe { media_ctrl(handle, MEDIA_OP_SET_VOLUME, vol as i64, 0, 0) }
}

pub unsafe fn media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32 {
    unsafe { media_ctrl(handle, MEDIA_OP_VIDEO_PLANES, 0, out_ptr, out_cap) }
}

pub unsafe fn media_seek(handle: i64, pos_ms: i64) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_MEDIA_SEEK, 0, handle, 0, pos_ms as u64, 0, 0, 0, 0, 0) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn media_poll_frame(handle: i64, out_ptr: i32, out_cap: i32) -> i32 {
    unsafe { media_ctrl(handle, MEDIA_OP_POLL_FRAME, 0, out_ptr, out_cap) }
}

pub unsafe fn media_release_frame(handle: i64, generation: i64, frame_id: i64) -> i32 {
    let gen_bytes = generation.to_le_bytes();
    unsafe { media_ctrl(handle, MEDIA_OP_RELEASE_FRAME, frame_id, gen_bytes.as_ptr() as i32, 8) }
}

pub unsafe fn media_close(handle: i64) -> i32 {
    unsafe { handle_close(handle) }
}

// --- Local Server ---
pub unsafe fn local_listen(host_ptr: i32, host_len: i32, port: i32) -> i64 {
    let (st, val, _) = unsafe {
        io_exec_sync(
            OP_LOCAL_LISTEN,
            0,
            0,
            0,
            port as u32 as u64,
            0,
            host_ptr,
            host_len,
            0,
            0,
        )
    };
    if st == 0 { val } else { st as i64 }
}

pub unsafe fn local_accept(listener: i64) -> i64 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_LOCAL_ACCEPT, 0, listener, 0, 0, 0, 0, 0, 0, 0) };
    if st == 0 {
        val
    } else if st == -5 {
        0
    } else {
        st as i64
    }
}

pub unsafe fn local_recv(conn: i64, out_ptr: i32, out_cap: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_LOCAL_RECV, 0, conn, 0, 0, 0, 0, 0, out_ptr, out_cap) };
    if st == 0 {
        val as i32
    } else if st == -5 {
        0
    } else {
        st
    }
}

pub unsafe fn local_send(conn: i64, ptr: i32, len: i32) -> i32 {
    let (st, val, _) =
        unsafe { io_exec_sync(OP_LOCAL_SEND, 0, conn, 0, 0, 0, ptr, len, 0, 0) };
    if st == 0 { val as i32 } else { st }
}

pub unsafe fn local_close_conn(conn: i64) -> i32 {
    unsafe { handle_close(conn) }
}

pub unsafe fn local_close_listener(listener: i64) -> i32 {
    unsafe { handle_close(listener) }
}
