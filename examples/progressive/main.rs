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
    fn resource_info(index: i32, out_ptr: i32) -> i32;
    fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    #[allow(dead_code)]
    fn resource_read_cancel(req_id: i64) -> i32;
}

const WIDTH: usize = 160;
const HEIGHT: usize = 100;
const BAND_H: usize = 20;
const BAND_BYTES: usize = WIDTH * BAND_H * 4;
const BAND_COUNT: usize = 4;
const BLOCK_STRIDE: u64 = 65536;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// Buffers grandes separados en BSS para mantener el binario .wasm muy pequeño.
static FB: Cell<[u8; WIDTH * HEIGHT * 4]> = Cell(UnsafeCell::new([0; WIDTH * HEIGHT * 4]));
static BAND_BUF: Cell<[u8; BAND_BYTES]> = Cell(UnsafeCell::new([0; BAND_BYTES]));

struct State {
    initialized: bool,
    standalone: bool,
    failed: bool,
    frame_count: u8,
    res_id: u64,
    res_size: u64,
    cursor_x: i32,
    cursor_y: i32,
    band_req: [i64; BAND_COUNT],
    // 0 = sin pedir, 1 = en vuelo, 2 = lista, 3 = error
    band_state: [u8; BAND_COUNT],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    initialized: false,
    standalone: false,
    failed: false,
    frame_count: 0,
    res_id: 0,
    res_size: 0,
    cursor_x: 16,
    cursor_y: 10,
    band_req: [0; BAND_COUNT],
    band_state: [0; BAND_COUNT],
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
fn clamp_i32(val: i32, min: i32, max: i32) -> i32 {
    if val < min {
        min
    } else if val > max {
        max
    } else {
        val
    }
}

#[inline(always)]
fn set_pixel(fb: &mut [u8; WIDTH * HEIGHT * 4], x: usize, y: usize, color: [u8; 4]) {
    if x >= WIDTH || y >= HEIGHT {
        return;
    }
    let idx = (y * WIDTH + x) * 4;
    fb[idx] = color[0];
    fb[idx + 1] = color[1];
    fb[idx + 2] = color[2];
    fb[idx + 3] = color[3];
}

#[inline(always)]
fn fill_rect(
    fb: &mut [u8; WIDTH * HEIGHT * 4],
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
    color: [u8; 4],
) {
    let mut y = y0;
    while y < y0 + h && y < HEIGHT {
        let mut x = x0;
        while x < x0 + w && x < WIDTH {
            set_pixel(fb, x, y, color);
            x += 1;
        }
        y += 1;
    }
}

fn request_band(st: &mut State, band: usize) {
    if band >= BAND_COUNT || st.standalone || st.band_state[band] != 0 {
        return;
    }
    let offset = (band as u64) * BLOCK_STRIDE;
    if offset + (BAND_BYTES as u64) > st.res_size {
        return;
    }
    // SAFETY: Módulo Wasm de un solo hilo; `res_id` fue entregado por `resource_info`.
    let req = unsafe { resource_read_start(st.res_id as i64, offset as i64, BAND_BYTES as i32) };
    if req > 0 {
        st.band_req[band] = req;
        st.band_state[band] = 1;
    } else {
        st.band_req[band] = 0;
        st.band_state[band] = 3;
        st.failed = true;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; reinicia estado y limpia el framebuffer.
    unsafe {
        let st = &mut *STATE.0.get();
        let fb = &mut *FB.0.get();
        st.initialized = false;
        st.standalone = false;
        st.failed = false;
        st.frame_count = 0;
        st.res_id = 0;
        st.res_size = 0;
        st.cursor_x = 16;
        st.cursor_y = 10;
        let mut b = 0usize;
        while b < BAND_COUNT {
            st.band_req[b] = 0;
            st.band_state[b] = 0;
            b += 1;
        }
        fill_rect(fb, 0, 0, WIDTH, HEIGHT, [18, 24, 36, 255]);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    let mut info_buf = [0u8; 16];
    // SAFETY: Módulo Wasm de un solo hilo; punteros válidos en memoria lineal.
    unsafe {
        let st = &mut *STATE.0.get();
        let fb = &mut *FB.0.get();
        let band_buf = &mut *BAND_BUF.0.get();

        st.frame_count = st.frame_count.wrapping_add(1);

        if !st.initialized {
            st.initialized = true;
            let rc = resource_info(0, info_buf.as_mut_ptr() as i32);
            if rc == 1 {
                st.res_id = read_u64_le(&info_buf, 0);
                st.res_size = read_u64_le(&info_buf, 8);
                st.standalone = false;
                request_band(st, 0);
                if st.res_size >= 3 * BLOCK_STRIDE + (BAND_BYTES as u64) {
                    request_band(st, 3);
                }
            } else {
                st.standalone = true;
            }
        }

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            let b = ev[2] as i32;
            if kind == 1 {
                match a {
                    1 => st.cursor_x = clamp_i32(st.cursor_x - 4, 0, (WIDTH - 3) as i32),
                    2 => st.cursor_x = clamp_i32(st.cursor_x + 4, 0, (WIDTH - 3) as i32),
                    3 => st.cursor_y = clamp_i32(st.cursor_y - 4, 0, (HEIGHT - 3) as i32),
                    4 => st.cursor_y = clamp_i32(st.cursor_y + 4, 0, (HEIGHT - 3) as i32),
                    _ => {}
                }
            } else if kind == 3 {
                st.cursor_x = clamp_i32(a, 0, (WIDTH - 3) as i32);
                st.cursor_y = clamp_i32(b, 0, (HEIGHT - 3) as i32);
            } else if kind == 4 {
                st.cursor_x = clamp_i32(a, 0, (WIDTH - 3) as i32);
                st.cursor_y = clamp_i32(b, 0, (HEIGHT - 3) as i32);
                if !st.standalone {
                    if (40..60).contains(&b) {
                        request_band(st, 1);
                    } else if (60..80).contains(&b) {
                        request_band(st, 2);
                    }
                }
            }
        }

        if !st.standalone {
            let mut band = 0usize;
            while band < BAND_COUNT {
                if st.band_state[band] == 1 {
                    let rc = resource_read_poll(
                        st.band_req[band],
                        band_buf.as_mut_ptr() as i32,
                        BAND_BYTES as i32,
                    );
                    if rc == BAND_BYTES as i32 {
                        let dst_start = (20 + band * BAND_H) * WIDTH * 4;
                        let mut i = 0usize;
                        while i < BAND_BYTES {
                            fb[dst_start + i] = band_buf[i];
                            i += 1;
                        }
                        st.band_state[band] = 2;
                    } else if rc < 0 {
                        st.band_state[band] = 3;
                        st.failed = true;
                    }
                }
                band += 1;
            }
        }

        // Redibujar barra de estado superior (0..20) sin borrar bandas ya descargadas.
        fill_rect(fb, 0, 0, WIDTH, 20, [18, 24, 36, 255]);
        if st.standalone {
            // Bandas autocontenidas de demostración cuando no hay recursos externos.
            fill_rect(fb, 0, 20, WIDTH, BAND_H, [34, 88, 108, 255]);
            fill_rect(fb, 0, 40, WIDTH, BAND_H, [42, 112, 130, 255]);
            fill_rect(fb, 0, 60, WIDTH, BAND_H, [32, 72, 92, 255]);
            fill_rect(fb, 0, 80, WIDTH, BAND_H, [24, 56, 74, 255]);
        } else {
            let mut band = 0usize;
            while band < BAND_COUNT {
                if st.band_state[band] != 2 {
                    let col = if st.band_state[band] == 3 {
                        [90, 26, 26, 255]
                    } else if st.band_state[band] == 1 {
                        [28, 42, 78, 255]
                    } else {
                        [24, 30, 42, 255]
                    };
                    fill_rect(fb, 0, 20 + band * BAND_H, WIDTH, BAND_H, col);
                }
                band += 1;
            }
        }

        let status_color = if st.standalone {
            [40, 170, 180, 255]
        } else if st.failed {
            [210, 50, 50, 255]
        } else if st.band_state[0] == 2 && st.band_state[3] == 2 {
            [40, 210, 90, 255]
        } else {
            [40, 110, 230, 255]
        };
        set_pixel(fb, 4, 4, status_color);
        set_pixel(fb, 5, 4, status_color);
        set_pixel(fb, 4, 5, status_color);
        set_pixel(fb, 5, 5, status_color);
        set_pixel(fb, 10, 4, [st.frame_count, 180, 240, 255]);

        // Cursor interactivo blanco 3×3 (siempre dentro de la barra o contenido).
        fill_rect(
            fb,
            st.cursor_x as usize,
            st.cursor_y as usize,
            3,
            3,
            [255, 255, 255, 255],
        );

        let _ = surface_present(fb.as_ptr() as i32, WIDTH as i32, HEIGHT as i32);
    }
}
