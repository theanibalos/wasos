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
    fn input_poll(out_ptr: i32) -> i32;
    fn time_now_ms() -> i64;
}

const WIDTH: usize = 32;
const HEIGHT: usize = 32;
const CURSOR_SIZE: i32 = 4;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    width: i32,
    height: i32,
    pos_x: i32,
    pos_y: i32,
    clicked: bool,
    dirty: bool,
    fb: [u8; WIDTH * HEIGHT * 4],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    width: WIDTH as i32,
    height: HEIGHT as i32,
    pos_x: 4,
    pos_y: 4,
    clicked: false,
    dirty: true,
    fb: [0; WIDTH * HEIGHT * 4],
}));

fn clamp(val: i32, min: i32, max: i32) -> i32 {
    if val < min {
        min
    } else if val > max {
        max
    } else {
        val
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; inicialización directa del estado global.
    unsafe {
        let st = &mut *STATE.0.get();
        st.width = clamp(width, CURSOR_SIZE, WIDTH as i32);
        st.height = clamp(height, CURSOR_SIZE, HEIGHT as i32);
        st.pos_x = 4;
        st.pos_y = 4;
        st.clicked = false;
        st.dirty = true;
    }
}

// Después de cada frame solo necesitamos nueva entrada o un cambio de ventana.
#[unsafe(no_mangle)]
pub extern "C" fn wasos_on_demand() {}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm de un solo hilo y buffer `ev` válido de 16 bytes en stack.
    unsafe {
        let st = &mut *STATE.0.get();
        let max_x = st.width - CURSOR_SIZE;
        let max_y = st.height - CURSOR_SIZE;

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            let b = ev[2] as i32;
            if kind == 1 {
                let (nx, ny) = match a {
                    1 => (clamp(st.pos_x - 2, 0, max_x), st.pos_y),
                    2 => (clamp(st.pos_x + 2, 0, max_x), st.pos_y),
                    3 => (st.pos_x, clamp(st.pos_y - 2, 0, max_y)),
                    4 => (st.pos_x, clamp(st.pos_y + 2, 0, max_y)),
                    _ => (st.pos_x, st.pos_y),
                };
                if nx != st.pos_x || ny != st.pos_y {
                    st.pos_x = nx;
                    st.pos_y = ny;
                    st.dirty = true;
                }
            } else if kind == 3 || kind == 4 {
                let nx = clamp(a, 0, max_x);
                let ny = clamp(b, 0, max_y);
                let next_clicked = st.clicked || kind == 4;
                if nx != st.pos_x || ny != st.pos_y || next_clicked != st.clicked {
                    st.pos_x = nx;
                    st.pos_y = ny;
                    st.clicked = next_clicked;
                    st.dirty = true;
                }
            }
        }

        if !st.dirty {
            return;
        }

        let _now = time_now_ms();
        let fg: [u8; 4] = if st.clicked {
            [255, 220, 0, 255]
        } else {
            [0, 255, 80, 255]
        };
        let bg: [u8; 4] = [16, 24, 32, 255];

        let mut y = 0i32;
        while y < st.height {
            let mut x = 0i32;
            while x < st.width {
                let inside = x >= st.pos_x
                    && x < st.pos_x + CURSOR_SIZE
                    && y >= st.pos_y
                    && y < st.pos_y + CURSOR_SIZE;
                let color = if inside { fg } else { bg };
                let idx = ((y as usize) * WIDTH + (x as usize)) * 4;
                let ptr = st.fb.as_mut_ptr().add(idx);
                core::ptr::write(ptr, color[0]);
                core::ptr::write(ptr.add(1), color[1]);
                core::ptr::write(ptr.add(2), color[2]);
                core::ptr::write(ptr.add(3), color[3]);
                x += 1;
            }
            y += 1;
        }

        let _ = surface_present(st.fb.as_ptr() as i32, st.width, st.height);
        st.dirty = false;
    }
}
