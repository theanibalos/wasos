#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn io_submit(sq_ptr: i32, count: i32) -> i32;
    fn io_poll(cq_ptr: i32, max_count: i32) -> i32;
}

const OP_RESOURCE_INFO: u16 = 10;
const OP_RESOURCE_READ: u16 = 11;
const STATUS_OK: i32 = 0;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    frame_count: u8,
    started: bool,
    req_a: u64,
    req_b: u64,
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
    let mut cq_buf = [0u8; 64];
    // SAFETY: Módulo Wasm de un solo hilo; buffers válidos dentro de memoria lineal.
    unsafe {
        let st = &mut *STATE.0.get();
        st.frame_count = st.frame_count.wrapping_add(1);

        if !st.started {
            let sq_info = encode_sq(1, OP_RESOURCE_INFO, 0, 0, 0, info_buf.as_mut_ptr() as u32, 16);
            let mut info_ok = false;
            if io_submit(sq_info.as_ptr() as i32, 1) == 1 {
                let mut cq = [0u8; 32];
                if io_poll(cq.as_mut_ptr() as i32, 1) == 1 {
                    let (_id, status, value) = decode_cq(&cq);
                    info_ok = status == STATUS_OK && value == 1;
                }
            }
            if info_ok {
                let res_id = read_u64_le(&info_buf, 0) as i64;
                let size = read_u64_le(&info_buf, 8);
                let off_b = if size >= 65548 { 65532i64 } else { 0i64 };
                let sq_a = encode_sq(
                    2,
                    OP_RESOURCE_READ,
                    res_id,
                    0,
                    16,
                    st.buf_a.as_mut_ptr() as u32,
                    16,
                );
                let sq_b = encode_sq(
                    3,
                    OP_RESOURCE_READ,
                    res_id,
                    off_b,
                    16,
                    st.buf_b.as_mut_ptr() as u32,
                    16,
                );
                if io_submit(sq_a.as_ptr() as i32, 1) == 1 {
                    st.req_a = 2;
                }
                if io_submit(sq_b.as_ptr() as i32, 1) == 1 {
                    st.req_b = 3;
                }
                st.started = true;
            } else {
                set_pixel(&mut st.fb, 0, 0, [80, 80, 80, 255]);
                set_pixel(&mut st.fb, 1, 0, [st.frame_count, 0, 0, 255]);
                let _ = surface_present(st.fb.as_ptr() as i32, 4, 4);
                return;
            }
        }

        if !st.done_a || !st.done_b {
            let got = io_poll(cq_buf.as_mut_ptr() as i32, 2);
            let mut i = 0isize;
            while i < got as isize {
                let off = (i as usize) * 32;
                let mut raw = [0u8; 32];
                raw.copy_from_slice(&cq_buf[off..off + 32]);
                let (req_id, status, value) = decode_cq(&raw);
                if status == STATUS_OK && value == 16 {
                    if req_id == st.req_a {
                        st.done_a = true;
                    } else if req_id == st.req_b {
                        st.done_b = true;
                    }
                }
                i += 1;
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
