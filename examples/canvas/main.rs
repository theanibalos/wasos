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
    fn time_now_ms() -> i64;
}

const WIDTH: usize = 160;
const HEIGHT: usize = 100;
const CURSOR_SIZE: i32 = 6;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    width: i32,
    height: i32,
    pos_x: i32,
    pos_y: i32,
    painting: bool,
    brush_color: u8,
    paint: [u8; WIDTH * HEIGHT],
    fb: [u32; WIDTH * HEIGHT],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    width: WIDTH as i32,
    height: HEIGHT as i32,
    pos_x: 76,
    pos_y: 46,
    painting: false,
    brush_color: 1,
    paint: [0; WIDTH * HEIGHT],
    fb: [0; WIDTH * HEIGHT],
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

fn clamp(val: i32, min: i32, max: i32) -> i32 {
    if val < min {
        min
    } else if val > max {
        max
    } else {
        val
    }
}

unsafe fn stamp_brush(st: &mut State, cx: i32, cy: i32) {
    let color = st.brush_color;
    let mut dy = 0i32;
    while dy < 3 {
        let mut dx = 0i32;
        while dx < 3 {
            let px = cx + dx;
            let py = cy + dy;
            if px >= 0 && px < st.width && py >= 0 && py < st.height {
                let idx = (py as usize) * WIDTH + (px as usize);
                // SAFETY: `px` y `py` están acotados en `[0, WIDTH) x [0, HEIGHT)`.
                unsafe {
                    core::ptr::write(st.paint.as_mut_ptr().add(idx), color);
                }
            }
            dx += 1;
        }
        dy += 1;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; inicialización del estado de la demo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.width = clamp(width, CURSOR_SIZE, WIDTH as i32);
        st.height = clamp(height, CURSOR_SIZE, HEIGHT as i32);
        st.pos_x = 76;
        st.pos_y = 46;
        st.painting = false;
        st.brush_color = 1;
        let ptr = st.paint.as_mut_ptr();
        let mut i = 0usize;
        while i < WIDTH * HEIGHT {
            core::ptr::write(ptr.add(i), 0);
            i += 1;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm de un solo hilo con buffer `ev` válido de 16 bytes.
    unsafe {
        let st = &mut *STATE.0.get();
        let max_x = st.width - CURSOR_SIZE;
        let max_y = st.height - CURSOR_SIZE;

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            let b = ev[2] as i32;
            match kind {
                1 => match a {
                    1 => st.pos_x = clamp(st.pos_x - 4, 0, max_x),
                    2 => st.pos_x = clamp(st.pos_x + 4, 0, max_x),
                    3 => st.pos_y = clamp(st.pos_y - 4, 0, max_y),
                    4 => st.pos_y = clamp(st.pos_y + 4, 0, max_y),
                    _ => {}
                },
                3 => {
                    st.pos_x = clamp(a, 0, max_x);
                    st.pos_y = clamp(b, 0, max_y);
                    if st.painting {
                        stamp_brush(st, st.pos_x + 1, st.pos_y + 1);
                    }
                }
                4 => {
                    st.pos_x = clamp(a, 0, max_x);
                    st.pos_y = clamp(b, 0, max_y);
                    st.painting = true;
                    st.brush_color = (st.brush_color % 4) + 1;
                    stamp_brush(st, st.pos_x + 1, st.pos_y + 1);
                }
                5 => {
                    st.painting = false;
                }
                _ => {}
            }
        }

        let phase = ((time_now_ms() / 60) & 0x1F) as u8;
        let grid_bg = rgba(14, 20, 30, 255);
        let grid_line = rgba(22, 34 + (phase / 2), 52 + phase, 255);
        let cursor_border = rgba(245, 250, 255, 255);
        let cursor_fill = if st.painting {
            rgba(255, 215, 0, 255)
        } else {
            rgba(0, 235, 140, 255)
        };

        let fb_ptr = st.fb.as_mut_ptr();
        let paint_ptr = st.paint.as_ptr();
        let cx0 = st.pos_x;
        let cy0 = st.pos_y;
        let cx1 = cx0 + CURSOR_SIZE;
        let cy1 = cy0 + CURSOR_SIZE;

        let mut y = 0i32;
        while y < st.height {
            let row_off = (y as usize) * WIDTH;
            let on_y_grid = (y & 15) == 0;
            let mut x = 0i32;
            while x < st.width {
                let idx = row_off + (x as usize);
                let pixel = if x >= cx0 && x < cx1 && y >= cy0 && y < cy1 {
                    if x == cx0 || x == cx1 - 1 || y == cy0 || y == cy1 - 1 {
                        cursor_border
                    } else {
                        cursor_fill
                    }
                } else {
                    match core::ptr::read(paint_ptr.add(idx)) {
                        1 => rgba(0, 220, 255, 255),
                        2 => rgba(255, 80, 190, 255),
                        3 => rgba(255, 190, 40, 255),
                        4 => rgba(110, 255, 90, 255),
                        _ if on_y_grid || (x & 15) == 0 => grid_line,
                        _ => grid_bg,
                    }
                };
                core::ptr::write(fb_ptr.add(idx), pixel);
                x += 1;
            }
            y += 1;
        }

        let _ = surface_present(fb_ptr as i32, st.width, st.height);
    }
}
