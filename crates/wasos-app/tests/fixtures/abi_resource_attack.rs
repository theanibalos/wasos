#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn resource_info(index: i32, out_ptr: i32) -> i32;
    fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn resource_read_cancel(req_id: i64) -> i32;
    fn log(ptr: i32, len: i32) -> i32;
}

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    buf: [u8; 64],
    active_req: i64,
    res_id: i64,
    res_size: u64,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    buf: [0xA5; 64],
    active_req: 0,
    res_id: 0,
    res_size: 0,
}));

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

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {
    // SAFETY: Módulo Wasm de un solo hilo.
    unsafe {
        let st = &mut *STATE.0.get();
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
                let s = resource_read_start(1, 0, 16);
                let p = resource_read_poll(1, st.buf.as_mut_ptr() as i32, 16);
                let c = resource_read_cancel(1);
                if s == -5 && p == -5 && c == -5 && buf_untouched(&st.buf) {
                    emit("ok1");
                }
            }
            2 => {
                reset_buf(&mut st.buf);
                let info_rc = resource_info(0, info_buf.as_mut_ptr() as i32);
                if info_rc != 1 {
                    return;
                }
                st.res_id = read_u64_le(&info_buf, 0) as i64;
                st.res_size = read_u64_le(&info_buf, 8);
                let oob_info = resource_info(0, 0x3fff_fff0);
                let neg_idx = resource_info(-1, info_buf.as_mut_ptr() as i32);
                let r1 = resource_read_start(st.res_id, -1, 16);
                let r2 = resource_read_start(st.res_id, 0, 0);
                let r3 = resource_read_start(st.res_id, i64::MAX, 16);
                let r4 = resource_read_start(st.res_id, st.res_size as i64, 16);
                let req = resource_read_start(st.res_id, 0, 16);
                st.active_req = req;
                let p_oob = resource_read_poll(req, 0x3fff_fff0, 16);
                let p_zero = resource_read_poll(req, st.buf.as_mut_ptr() as i32, 0);
                let p_small = resource_read_poll(req, st.buf.as_mut_ptr() as i32, 4);
                if oob_info == -2
                    && neg_idx == -1
                    && r1 == -1
                    && r2 == -1
                    && r3 == -1
                    && r4 == -1
                    && req > 0
                    && p_oob == -2
                    && p_zero == -3
                    && p_small == -3
                    && buf_untouched(&st.buf)
                {
                    emit("ok2");
                }
            }
            3 => {
                let rc = resource_read_poll(st.active_req, st.buf.as_mut_ptr() as i32, 16);
                if rc == -3 && buf_untouched(&st.buf) {
                    emit("corrupt_clean");
                } else if (rc == -7 || rc == -8) && buf_untouched(&st.buf) {
                    emit("stale_clean");
                } else if rc == 0 && buf_untouched(&st.buf) {
                    emit("pending");
                }
            }
            4 => {
                if st.res_id == 0 {
                    if resource_info(0, info_buf.as_mut_ptr() as i32) != 1 {
                        return;
                    }
                    st.res_id = read_u64_le(&info_buf, 0) as i64;
                    st.res_size = read_u64_le(&info_buf, 8);
                }
                let mut i = 0;
                while i < 8 {
                    let rc = resource_read_start(st.res_id, 0, 16);
                    if rc == -4 {
                        emit("quota_hit");
                        return;
                    }
                    i += 1;
                }
            }
            5 => {
                reset_buf(&mut st.buf);
                if st.res_id == 0 {
                    if resource_info(0, info_buf.as_mut_ptr() as i32) != 1 {
                        return;
                    }
                    st.res_id = read_u64_le(&info_buf, 0) as i64;
                    st.res_size = read_u64_le(&info_buf, 8);
                }
                let req = resource_read_start(st.res_id, 0, 16);
                if req <= 0 {
                    return;
                }
                let c = resource_read_cancel(req);
                let p = resource_read_poll(req, st.buf.as_mut_ptr() as i32, 16);
                if c == 1 && p == -8 && buf_untouched(&st.buf) {
                    emit("cancel_ok");
                }
            }
            _ => {}
        }
    }
}
