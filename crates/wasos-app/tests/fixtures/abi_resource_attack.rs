#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn io_submit(sq_ptr: i32, count: i32) -> i32;
    fn io_poll(cq_ptr: i32, max_count: i32) -> i32;
    fn io_cancel(req_id: i64) -> i32;
    fn log(ptr: i32, len: i32) -> i32;
}

const OP_RESOURCE_INFO: u16 = 10;
const OP_RESOURCE_READ: u16 = 11;

const STATUS_OK: i32 = 0;
const STATUS_INVALID_ARG: i32 = -1;
const STATUS_NOT_FOUND: i32 = -3;
const STATUS_QUOTA_EXCEEDED: i32 = -4;
const STATUS_CANCELED: i32 = -6;
const STATUS_UNAVAILABLE: i32 = -8;
const STATUS_MEMORY_FAULT: i32 = -10;
const STATUS_IO_ERROR: i32 = -11;
const STATUS_STALE_GENERATION: i32 = -13;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    next_req_id: u64,
    buf: [u8; 64],
    active_req: i64,
    res_id: i64,
    res_size: u64,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    next_req_id: 1,
    buf: [0xA5; 64],
    active_req: 0,
    res_id: 0,
    res_size: 0,
}));

#[allow(clippy::too_many_arguments)]
fn encode_sq(
    req_id: u64,
    op: u16,
    handle: i64,
    offset: i64,
    arg0: u64,
    out_ptr: u32,
    out_cap: u32,
) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0..8].copy_from_slice(&req_id.to_le_bytes());
    b[8..10].copy_from_slice(&op.to_le_bytes());
    b[16..24].copy_from_slice(&handle.to_le_bytes());
    b[24..32].copy_from_slice(&offset.to_le_bytes());
    b[32..40].copy_from_slice(&arg0.to_le_bytes());
    b[56..60].copy_from_slice(&out_ptr.to_le_bytes());
    b[60..64].copy_from_slice(&out_cap.to_le_bytes());
    b
}

fn decode_cq(b: &[u8; 32]) -> (u64, i32, i64) {
    let req_id = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let status = i32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let value = i64::from_le_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
    (req_id, status, value)
}

#[inline(always)]
fn read_u64_le(bytes: &[u8; 16], offset: usize) -> u64 {
    let mut val = 0u64;
    let mut i = 0usize;
    while i < 8 {
        val |= (bytes[offset + i] as u64) << (i * 8);
        i += 1;
    }
    val
}

#[inline(always)]
fn buf_untouched(buf: &[u8; 64]) -> bool {
    let mut i = 0usize;
    while i < 64 {
        if buf[i] != 0xA5 {
            return false;
        }
        i += 1;
    }
    true
}

#[inline(always)]
fn reset_buf(buf: &mut [u8; 64]) {
    let mut i = 0usize;
    while i < 64 {
        buf[i] = 0xA5;
        i += 1;
    }
}

#[inline(always)]
fn emit(msg: &str) {
    // SAFETY: `msg` es un literal estático en memoria lineal.
    unsafe {
        let _ = log(msg.as_ptr() as i32, msg.len() as i32);
    }
}

unsafe fn submit_one(
    st: &mut State,
    op: u16,
    handle: i64,
    offset: i64,
    arg0: u64,
    out_ptr: u32,
    out_cap: u32,
) -> (i64, i32) {
    let req_id = st.next_req_id;
    st.next_req_id = st.next_req_id.wrapping_add(1).max(1);
    let sq = encode_sq(req_id, op, handle, offset, arg0, out_ptr, out_cap);
    let rc = unsafe { io_submit(sq.as_ptr() as i32, 1) };
    (req_id as i64, rc)
}

unsafe fn poll_status() -> Option<(u64, i32, i64)> {
    let mut cq = [0u8; 32];
    let got = unsafe { io_poll(cq.as_mut_ptr() as i32, 1) };
    if got > 0 {
        Some(decode_cq(&cq))
    } else {
        None
    }
}

unsafe fn resource_info_sync(st: &mut State, index: i32, out_ptr: i32) -> i32 {
    let (_id, rc) = unsafe {
        submit_one(
            st,
            OP_RESOURCE_INFO,
            0,
            0,
            index as u32 as u64,
            out_ptr as u32,
            16,
        )
    };
    if rc < 0 {
        return rc;
    }
    match unsafe { poll_status() } {
        Some((_cid, status, value)) => {
            if status == STATUS_OK {
                value as i32
            } else {
                status
            }
        }
        None => 0,
    }
}

unsafe fn resource_read_expect_status(
    st: &mut State,
    res_id: i64,
    offset: i64,
    len: u64,
    out_ptr: u32,
    out_cap: u32,
) -> i32 {
    let (_id, rc) = unsafe { submit_one(st, OP_RESOURCE_READ, res_id, offset, len, out_ptr, out_cap) };
    if rc < 0 {
        return rc;
    }
    match unsafe { poll_status() } {
        Some((_cid, status, _val)) => status,
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {
    // SAFETY: Módulo Wasm de un solo hilo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.next_req_id = 1;
        reset_buf(&mut st.buf);
        st.active_req = 0;
        st.res_id = 0;
        st.res_size = 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(mode: i32) {
    let mut info_buf = [0u8; 16];
    // SAFETY: Módulo Wasm de un solo hilo; punteros OOB intencionales para validar rechazo en host.
    unsafe {
        let st = &mut *STATE.0.get();
        match mode {
            1 => {
                let buf_ptr = st.buf.as_mut_ptr() as u32;
                let s = resource_read_expect_status(st, 1, 0, 16, buf_ptr, 16);
                let c = io_cancel(1);
                if s == STATUS_UNAVAILABLE && c == STATUS_NOT_FOUND && buf_untouched(&st.buf) {
                    emit("ok1");
                }
            }
            2 => {
                reset_buf(&mut st.buf);
                let buf_ptr = st.buf.as_mut_ptr() as u32;
                let info_rc = resource_info_sync(st, 0, info_buf.as_mut_ptr() as i32);
                if info_rc != 1 {
                    return;
                }
                st.res_id = read_u64_le(&info_buf, 0) as i64;
                st.res_size = read_u64_le(&info_buf, 8);
                let oob_info = resource_info_sync(st, 0, 0x3fff_fff0);
                let neg_idx = resource_info_sync(st, -1, info_buf.as_mut_ptr() as i32);
                let r1 = resource_read_expect_status(st, st.res_id, -1, 16, buf_ptr, 16);
                let r2 = resource_read_expect_status(st, st.res_id, 0, 0, buf_ptr, 16);
                let r3 = resource_read_expect_status(st, st.res_id, i64::MAX, 16, buf_ptr, 16);
                let r4 =
                    resource_read_expect_status(st, st.res_id, st.res_size as i64, 16, buf_ptr, 16);
                let (req, req_rc) = submit_one(st, OP_RESOURCE_READ, st.res_id, 0, 16, buf_ptr, 16);
                st.active_req = req;
                let mut cq = [0u8; 32];
                let p_oob = io_poll(0x3fff_fff0, 1);
                let p_zero = io_poll(cq.as_mut_ptr() as i32, 0);
                if oob_info == STATUS_MEMORY_FAULT
                    && neg_idx == STATUS_NOT_FOUND
                    && r1 == STATUS_INVALID_ARG
                    && r2 == STATUS_INVALID_ARG
                    && r3 == STATUS_INVALID_ARG
                    && r4 == STATUS_INVALID_ARG
                    && req_rc == 1
                    && req > 0
                    && p_oob == STATUS_MEMORY_FAULT
                    && p_zero == STATUS_INVALID_ARG
                    && buf_untouched(&st.buf)
                {
                    emit("ok2");
                }
            }
            3 => match poll_status() {
                Some((_id, status, _val)) => {
                    if (status == STATUS_INVALID_ARG || status == STATUS_IO_ERROR)
                        && buf_untouched(&st.buf)
                    {
                        emit("corrupt_clean");
                    } else if (status == STATUS_STALE_GENERATION
                        || status == STATUS_CANCELED
                        || status == STATUS_NOT_FOUND)
                        && buf_untouched(&st.buf)
                    {
                        emit("stale_clean");
                    }
                }
                None => {
                    if buf_untouched(&st.buf) {
                        emit("pending");
                    }
                }
            },
            4 => {
                if st.res_id == 0 {
                    if resource_info_sync(st, 0, info_buf.as_mut_ptr() as i32) != 1 {
                        return;
                    }
                    st.res_id = read_u64_le(&info_buf, 0) as i64;
                    st.res_size = read_u64_le(&info_buf, 8);
                }
                let buf_ptr = st.buf.as_mut_ptr() as u32;
                let mut i = 0;
                while i < 8 {
                    let (_req, rc) =
                        submit_one(st, OP_RESOURCE_READ, st.res_id, 0, 16, buf_ptr, 16);
                    if rc == STATUS_QUOTA_EXCEEDED {
                        emit("quota_hit");
                        return;
                    }
                    if let Some((_cid, status, _val)) = poll_status() {
                        if status == STATUS_QUOTA_EXCEEDED {
                            emit("quota_hit");
                            return;
                        }
                    }
                    i += 1;
                }
            }
            5 => {
                reset_buf(&mut st.buf);
                if st.res_id == 0 {
                    if resource_info_sync(st, 0, info_buf.as_mut_ptr() as i32) != 1 {
                        return;
                    }
                    st.res_id = read_u64_le(&info_buf, 0) as i64;
                    st.res_size = read_u64_le(&info_buf, 8);
                }
                let buf_ptr = st.buf.as_mut_ptr() as u32;
                let (req, rc) = submit_one(st, OP_RESOURCE_READ, st.res_id, 0, 16, buf_ptr, 16);
                if rc != 1 || req <= 0 {
                    return;
                }
                let c = io_cancel(req);
                let cancelled = match poll_status() {
                    Some((cid, status, _val)) => cid == req as u64 && status == STATUS_CANCELED,
                    None => false,
                };
                if c == STATUS_OK && cancelled && buf_untouched(&st.buf) {
                    emit("cancel_ok");
                }
            }
            _ => {}
        }
    }
}
