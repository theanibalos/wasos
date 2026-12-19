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
const PADDLE_W: i32 = 28;
const PADDLE_H: i32 = 4;
const PADDLE_Y: i32 = 90;
const BALL_SIZE: i32 = 4;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct Game {
    width: i32,
    height: i32,
    paddle_x: i32,
    ball_x: i32,
    ball_y: i32,
    vx: i32,
    vy: i32,
    hits: i32,
    fb: [u32; WIDTH * HEIGHT],
}

static GAME: Cell<Game> = Cell(UnsafeCell::new(Game {
    width: WIDTH as i32,
    height: HEIGHT as i32,
    paddle_x: 66,
    ball_x: 78,
    ball_y: 40,
    vx: 1,
    vy: 1,
    hits: 0,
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

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; reinicia la partida.
    unsafe {
        let g = &mut *GAME.0.get();
        g.width = clamp(width, PADDLE_W, WIDTH as i32);
        g.height = clamp(height, 32, HEIGHT as i32);
        g.paddle_x = (g.width - PADDLE_W) / 2;
        g.ball_x = g.width / 2 - 2;
        g.ball_y = 32;
        g.vx = 1;
        g.vy = 1;
        g.hits = 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm de un solo hilo y buffer `ev` válido de 16 bytes.
    unsafe {
        let g = &mut *GAME.0.get();
        let max_paddle_x = g.width - PADDLE_W;

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            match kind {
                1 => match a {
                    1 => g.paddle_x = clamp(g.paddle_x - 8, 0, max_paddle_x),
                    2 => g.paddle_x = clamp(g.paddle_x + 8, 0, max_paddle_x),
                    _ => {}
                },
                3 | 4 => {
                    g.paddle_x = clamp(a - PADDLE_W / 2, 0, max_paddle_x);
                }
                _ => {}
            }
        }

        g.ball_x += g.vx;
        g.ball_y += g.vy;
        if g.ball_x <= 0 {
            g.ball_x = 0;
            g.vx = g.vx.abs();
        } else if g.ball_x >= g.width - BALL_SIZE {
            g.ball_x = g.width - BALL_SIZE;
            g.vx = -g.vx.abs();
        }
        if g.ball_y <= 6 {
            g.ball_y = 6;
            g.vy = g.vy.abs();
        }

        if g.vy > 0
            && g.ball_y + BALL_SIZE >= PADDLE_Y
            && g.ball_y <= PADDLE_Y + PADDLE_H
            && g.ball_x + BALL_SIZE > g.paddle_x
            && g.ball_x < g.paddle_x + PADDLE_W
        {
            g.ball_y = PADDLE_Y - BALL_SIZE;
            g.vy = -1;
            let hit_mid = g.ball_x + BALL_SIZE / 2;
            let pad_mid = g.paddle_x + PADDLE_W / 2;
            g.vx = if hit_mid < pad_mid { -1 } else { 1 };
            if g.hits < 30 {
                g.hits += 1;
            }
        } else if g.ball_y >= g.height {
            g.ball_x = g.width / 2 - 2;
            g.ball_y = 24;
            g.vy = 1;
            g.hits = 0;
        }

        let _tick = time_now_ms();
        let bg = rgba(26, 12, 34, 255);
        let wall = rgba(68, 34, 92, 255);
        let score_fg = rgba(255, 210, 40, 255);
        let paddle_fg = rgba(70, 225, 255, 255);
        let ball_fg = match g.hits % 3 {
            0 => rgba(255, 110, 60, 255),
            1 => rgba(110, 255, 140, 255),
            _ => rgba(255, 80, 220, 255),
        };

        let fb_ptr = g.fb.as_mut_ptr();
        let px0 = g.paddle_x;
        let px1 = px0 + PADDLE_W;
        let bx0 = g.ball_x;
        let bx1 = bx0 + BALL_SIZE;
        let by0 = g.ball_y;
        let by1 = by0 + BALL_SIZE;
        let score_w = g.hits * 5;

        let mut y = 0i32;
        while y < g.height {
            let row_off = (y as usize) * WIDTH;
            let mut x = 0i32;
            while x < g.width {
                let pixel = if y >= by0 && y < by1 && x >= bx0 && x < bx1 {
                    ball_fg
                } else if y >= PADDLE_Y && y < PADDLE_Y + PADDLE_H && x >= px0 && x < px1 {
                    paddle_fg
                } else if y >= 2 && y < 5 && x >= 4 && x < 4 + score_w {
                    score_fg
                } else if x == 0 || x == g.width - 1 || y == 0 {
                    wall
                } else {
                    bg
                };
                core::ptr::write(fb_ptr.add(row_off + (x as usize)), pixel);
                x += 1;
            }
            y += 1;
        }

        let _ = surface_present(fb_ptr as i32, g.width, g.height);
    }
}
