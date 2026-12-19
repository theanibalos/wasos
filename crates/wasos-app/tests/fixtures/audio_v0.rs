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
    fn audio_open(
        sample_rate_hz: i32,
        channels: i32,
        sample_format: i32,
        ring_buffer_bytes: i32,
    ) -> i32;
    fn audio_write_pcm(stream_id: i32, ptr: i32, len: i32) -> i32;
    fn audio_clock_ms(stream_id: i32) -> i64;
    fn audio_close(stream_id: i32) -> i32;
}

const WIDTH: usize = 160;
const HEIGHT: usize = 100;
const SAMPLE_RATE: i32 = 48_000;
const CHANNELS: i32 = 2;
const FORMAT_PCM_I16: i32 = 1;
const RING_BYTES: i32 = 19_200; // 4800 frames = 100 ms
const MAX_CHUNK_FRAMES: usize = 960;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    width: i32,
    height: i32,
    stream_id: i32,
    high_tone: bool,
    phase: u32,
    pcm: [i16; MAX_CHUNK_FRAMES * 2],
    fb: [u32; WIDTH * HEIGHT],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    width: WIDTH as i32,
    height: HEIGHT as i32,
    stream_id: 0,
    high_tone: false,
    phase: 0,
    pcm: [0; MAX_CHUNK_FRAMES * 2],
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

/// Onda triangular de 16 bits sin punto flotante (evita símbolos de libm).
fn tri_sample(phase: u32) -> i16 {
    let p = (phase >> 16) as i32; // 0..65535
    let tri = if p < 32_768 { p * 2 - 32_768 } else { (65_535 - p) * 2 - 32_768 };
    (tri / 4) as i16
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; inicialización del estado de la demo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.width = clamp(width, 16, WIDTH as i32);
        st.height = clamp(height, 16, HEIGHT as i32);
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
        }
        st.high_tone = false;
        st.phase = 0;
        let id = audio_open(SAMPLE_RATE, CHANNELS, FORMAT_PCM_I16, RING_BYTES);
        st.stream_id = if id > 0 { id } else { 0 };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm de un solo hilo con buffers `ev`, `pcm` y `fb` acotados.
    unsafe {
        let st = &mut *STATE.0.get();
        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            if kind == 1 || kind == 4 {
                st.high_tone = !st.high_tone;
            }
        }

        let frames = clamp(48 * dt_ms, 1, MAX_CHUNK_FRAMES as i32) as usize;
        // Incremento de fase en u32: freq * 2^32 / 48000 (440 Hz ≈ 39370533, 523 Hz ≈ 46797111)
        let phase_inc: u32 = if st.high_tone { 46_797_111 } else { 39_370_533 };
        let pcm_ptr = st.pcm.as_mut_ptr();
        let mut i = 0usize;
        while i < frames {
            let l = tri_sample(st.phase);
            let r = tri_sample(st.phase.wrapping_add(0x2000_0000));
            core::ptr::write(pcm_ptr.add(i * 2), l);
            core::ptr::write(pcm_ptr.add(i * 2 + 1), r);
            st.phase = st.phase.wrapping_add(phase_inc);
            i += 1;
        }

        let mut clock_ms: i64 = 0;
        if st.stream_id > 0 {
            let byte_len = (frames * 4) as i32;
            let _ = audio_write_pcm(st.stream_id, pcm_ptr as i32, byte_len);
            let c = audio_clock_ms(st.stream_id);
            if c > 0 {
                clock_ms = c;
            }
        }

        let bg = rgba(12, 18, 28, 255);
        let grid = rgba(24, 38, 56, 255);
        let wave_col = if st.high_tone {
            rgba(255, 190, 60, 255)
        } else {
            rgba(0, 225, 165, 255)
        };
        let bar_bg = rgba(28, 36, 48, 255);
        let bar_fg = rgba(80, 175, 255, 255);

        let w = st.width as usize;
        let h = st.height as usize;
        let mid_y = (h / 2) as i32;
        let fb_ptr = st.fb.as_mut_ptr();
        let progress_px = (((clock_ms / 20) as usize) % w.max(1)) as i32;
        let pulse = ((time_now_ms() / 120) & 7) as i32;

        let mut y = 0usize;
        while y < h {
            let row = y * WIDTH;
            let mut x = 0usize;
            while x < w {
                let color = if y >= h - 10 && y < h - 4 {
                    if (x as i32) <= progress_px {
                        bar_fg
                    } else {
                        bar_bg
                    }
                } else {
                    let sample_idx = (x * frames) / w.max(1);
                    let sample = core::ptr::read(pcm_ptr.add(sample_idx * 2)) as i32;
                    let amp = (sample * ((h as i32) / 3)) / 8_192;
                    let wy = mid_y - amp;
                    if (y as i32 - wy).abs() <= 1 {
                        wave_col
                    } else if y == h / 2 || (x + (pulse as usize)) % 20 == 0 {
                        grid
                    } else {
                        bg
                    }
                };
                core::ptr::write(fb_ptr.add(row + x), color);
                x += 1;
            }
            y += 1;
        }

        let _ = surface_present(fb_ptr as i32, st.width, st.height);
    }
}
