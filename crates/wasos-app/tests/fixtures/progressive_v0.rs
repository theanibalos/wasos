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
    fn resource_info(index: i32, out_ptr: i32) -> i32;
    fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
}

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    frame_count: u8,
    started: bool,
    req_a: i64,
    req_b: i64,
    done_a: bool,
    done_b: bool,
    buf_a: [u8; 16],
    buf_b: [u8; 16],
    fb: [u8; 64],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    frame_count: 0,
    started: false,
    req_a: 0,
    req_b: 0,
    done_a: false,
    done_b: false,
    buf_a: [0; 16],
    buf_b: [0; 16],
    fb: [0; 64],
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
fn set_pixel(fb: &mut [u8; 64], x: usize, y: usize, color: [u8; 4]) {
    let idx = (y * 4 + x) * 4;
    fb[idx] = color[0];
    fb[idx + 1] = color[1];
    fb[idx + 2] = color[2];
    fb[idx + 3] = color[3];
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; reinicia el estado global.
    unsafe {
        let st = &mut *STATE.0.get();
        st.frame_count = 0;
        st.started = false;
        st.req_a = 0;
        st.req_b = 0;
        st.done_a = false;
        st.done_b = false;
        let mut i = 0usize;
        while i < 16 {
            st.buf_a[i] = 0;
            st.buf_b[i] = 0;
            i += 1;
        }
        let mut j = 0usize;
        while j < 64 {
            st.fb[j] = 0;
            j += 1;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut info_buf = [0u8; 16];
    // SAFETY: Módulo Wasm de un solo hilo; buffers válidos dentro de memoria lineal.
    unsafe {
        let st = &mut *STATE.0.get();
        st.frame_count = st.frame_count.wrapping_add(1);

        if !st.started {
            let rc = resource_info(0, info_buf.as_mut_ptr() as i32);
            if rc == 1 {
                let res_id = read_u64_le(&info_buf, 0);
                let size = read_u64_le(&info_buf, 8);
                let off_b = if size >= 65548 { 65532i64 } else { 0i64 };
                st.req_a = resource_read_start(res_id as i64, 0, 16);
                st.req_b = resource_read_start(res_id as i64, off_b, 16);
                st.started = true;
            } else {
                set_pixel(&mut st.fb, 0, 0, [80, 80, 80, 255]);
                set_pixel(&mut st.fb, 1, 0, [st.frame_count, 0, 0, 255]);
                let _ = surface_present(st.fb.as_ptr() as i32, 4, 4);
                return;
            }
        }

        if !st.done_a && st.req_a > 0 {
            let rc = resource_read_poll(st.req_a, st.buf_a.as_mut_ptr() as i32, 16);
            if rc == 16 {
                st.done_a = true;
            }
        }
        if !st.done_b && st.req_b > 0 {
            let rc = resource_read_poll(st.req_b, st.buf_b.as_mut_ptr() as i32, 16);
            if rc == 16 {
                st.done_b = true;
            }
        }

        if st.done_a && st.done_b {
            set_pixel(&mut st.fb, 0, 0, [0, 200, 0, 255]);
            set_pixel(
                &mut st.fb,
                2,
                0,
                [st.buf_a[0], st.buf_a[1], st.buf_a[2], st.buf_a[3]],
            );
            set_pixel(
                &mut st.fb,
                3,
                0,
                [st.buf_b[0], st.buf_b[1], st.buf_b[2], st.buf_b[3]],
            );
        } else {
            set_pixel(&mut st.fb, 0, 0, [0, 0, 200, 255]);
        }
        set_pixel(&mut st.fb, 1, 0, [st.frame_count, 0, 0, 255]);
        let _ = surface_present(st.fb.as_ptr() as i32, 4, 4);
    }
}
