//! SDK seguro (`#![no_std]`, cero dependencias) para aplicaciones `.wasm` de WasOS (`wasos_v0`).

#![no_std]

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
compile_error!("wasos-sdk requiere wasm32 monohilo sin shared-memory atomics");

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_arch = "wasm32")]
mod raw;

pub mod heap;

/// Registra el asignador lineal opcional (`WasmLinearAllocator`) en `wasm32` para habilitar `alloc`.
#[macro_export]
macro_rules! use_default_allocator {
    () => {
        #[cfg(target_arch = "wasm32")]
        #[global_allocator]
        static WASOS_GLOBAL_ALLOCATOR: $crate::heap::WasmLinearAllocator =
            $crate::heap::WasmLinearAllocator::new();
    };
}

/// Trait principal que implementa una aplicación WasOS sin `unsafe` ni `extern "C"`.
pub trait App {
    /// Llamado una sola vez al iniciar (fase provisional: sin red, archivos ni portapapeles).
    fn init(&mut self, width: u32, height: u32);
    /// Llamado en cada frame con el delta de tiempo en milisegundos.
    fn frame(&mut self, dt_ms: u32);
}

/// Contenedor interno para el estado global de una app monohilo en `wasm32`.
/// Protege contra reentrada y acceso concurrente mediante guarda RAII atómica.
#[doc(hidden)]
pub struct AppCell<T> {
    inner: UnsafeCell<T>,
    in_use: AtomicBool,
}

struct BorrowGuard<'a>(&'a AtomicBool);

impl Drop for BorrowGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl<T> AppCell<T> {
    pub const fn new(value: T) -> Self {
        Self {
            inner: UnsafeCell::new(value),
            in_use: AtomicBool::new(false),
        }
    }

    /// Intenta prestar `&mut T` de forma exclusiva; devuelve `None` si ya hay un préstamo activo.
    pub fn try_with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        if self
            .in_use
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return None;
        }
        let _guard = BorrowGuard(&self.in_use);
        // SAFETY: `in_use` garantiza exclusividad mientras `_guard` permanezca vivo.
        let value = unsafe { &mut *self.inner.get() };
        Some(f(value))
    }

    /// Presta `&mut T` de forma exclusiva y aborta/entra en pánico ante reentrada o concurrencia.
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        self.try_with_mut(f)
            .expect("reentrada o acceso concurrente prohibido en AppCell")
    }
}

unsafe impl<T> Sync for AppCell<T> {}

/// Exporta `wasos_init`, `wasos_frame` (y `#[panic_handler]` en `wasm32`) para una `App`.
///
/// Usa `export_app!(MiApp, MiApp::new());` o añade `, on_demand` para apps puramente por eventos.
#[macro_export]
macro_rules! export_app {
    ($app_ty:ty, $init:expr $(,)?) => {
        $crate::export_app!($app_ty, $init, std);
        #[cfg(target_arch = "wasm32")]
        #[panic_handler]
        fn wasos_panic(_info: &core::panic::PanicInfo<'_>) -> ! {
            core::arch::wasm32::unreachable()
        }
    };
    ($app_ty:ty, $init:expr, std $(,)?) => {
        static WASOS_APP_INSTANCE: $crate::AppCell<$app_ty> = $crate::AppCell::new($init);

        #[unsafe(no_mangle)]
        pub extern "C" fn wasos_init(width: i32, height: i32) {
            let w = width.max(0) as u32;
            let h = height.max(0) as u32;
            WASOS_APP_INSTANCE.with_mut(|app| $crate::App::init(app, w, h));
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn wasos_frame(dt_ms: i32) {
            let dt = dt_ms.max(0) as u32;
            WASOS_APP_INSTANCE.with_mut(|app| $crate::App::frame(app, dt));
        }
    };
    ($app_ty:ty, $init:expr, on_demand $(,)?) => {
        $crate::export_app!($app_ty, $init);

        #[unsafe(no_mangle)]
        pub extern "C" fn wasos_on_demand() {}
    };
}

/// Codifica un color RGBA en formato little-endian (`[R, G, B, A]`).
#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

/// Lienzo 2D seguro respaldado por un buffer `u32` RGBA proporcionado por la app.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32) -> Option<Self> {
        let needed = (width as usize).checked_mul(height as usize)?;
        if pixels.len() < needed {
            return None;
        }
        Some(Self {
            pixels: &mut pixels[..needed],
            width,
            height,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn pixels(&self) -> &[u32] {
        self.pixels
    }

    #[inline]
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        self.pixels
    }

    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x < self.width && y < self.height {
            Some(self.pixels[(y * self.width + x) as usize])
        } else {
            None
        }
    }

    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, color: u32) {
        if x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize] = color;
        }
    }

    /// Copia una fila de píxeles con recorte seguro usando `copy_from_slice`.
    pub fn blit_row(&mut self, dst_x: u32, dst_y: u32, src: &[u32]) {
        if dst_y >= self.height || dst_x >= self.width || src.is_empty() {
            return;
        }
        let avail = (self.width - dst_x) as usize;
        let len = src.len().min(avail);
        let dst_off = (dst_y * self.width + dst_x) as usize;
        self.pixels[dst_off..dst_off + len].copy_from_slice(&src[..len]);
    }

    /// Copia un rectángulo interno soportando solapamiento vertical y horizontal sin heap.
    pub fn copy_within(&mut self, src_x: u32, src_y: u32, w: u32, h: u32, dst_x: u32, dst_y: u32) {
        if w == 0 || h == 0 {
            return;
        }
        if src_x >= self.width
            || src_y >= self.height
            || dst_x >= self.width
            || dst_y >= self.height
        {
            return;
        }
        let cw = w.min(self.width - src_x).min(self.width - dst_x) as usize;
        let ch = h.min(self.height - src_y).min(self.height - dst_y);
        if cw == 0 || ch == 0 {
            return;
        }
        let stride = self.width as usize;
        if dst_y > src_y {
            for row in (0..ch).rev() {
                let s = ((src_y + row) as usize) * stride + src_x as usize;
                let d = ((dst_y + row) as usize) * stride + dst_x as usize;
                self.pixels.copy_within(s..s + cw, d);
            }
        } else {
            for row in 0..ch {
                let s = ((src_y + row) as usize) * stride + src_x as usize;
                let d = ((dst_y + row) as usize) * stride + dst_x as usize;
                self.pixels.copy_within(s..s + cw, d);
            }
        }
    }

    /// Desplaza el lienzo verticalmente (`dy > 0` hacia abajo, `dy < 0` hacia arriba)
    /// y rellena la franja expuesta con `fill_color`.
    pub fn scroll_y(&mut self, dy: i32, fill_color: u32) {
        if dy == 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let abs = dy.unsigned_abs();
        if abs >= self.height {
            self.clear(fill_color);
            return;
        }
        let copy_h = self.height - abs;
        if dy > 0 {
            self.copy_within(0, 0, self.width, copy_h, 0, abs);
            self.fill_rect(0, 0, self.width, abs, fill_color);
        } else {
            self.copy_within(0, abs, self.width, copy_h, 0, 0);
            self.fill_rect(0, copy_h, self.width, abs, fill_color);
        }
    }

    pub fn fill_rect(&mut self, x: u32, y: u32, w: u32, h: u32, color: u32) {
        let x0 = x.min(self.width);
        let y0 = y.min(self.height);
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        for py in y0..y1 {
            let row = (py * self.width) as usize;
            self.pixels[row + x0 as usize..row + x1 as usize].fill(color);
        }
    }

    /// Ancho en píxeles de la línea más larga de `text` usando la fuente 3×5.
    pub fn text_width(text: &str, scale: u32) -> u32 {
        if scale == 0 {
            return 0;
        }
        let mut max_cols = 0u32;
        let mut cur_cols = 0u32;
        for byte in text.bytes() {
            if byte == b'\n' {
                if cur_cols > max_cols {
                    max_cols = cur_cols;
                }
                cur_cols = 0;
            } else {
                cur_cols = cur_cols.saturating_add(1);
            }
        }
        if cur_cols > max_cols {
            max_cols = cur_cols;
        }
        if max_cols == 0 {
            0
        } else {
            max_cols
                .saturating_mul(4)
                .saturating_sub(1)
                .saturating_mul(scale)
        }
    }

    /// Dibuja texto ASCII con una fuente bitmap compacta 3×5 sin heap ni dependencias.
    ///
    /// Soporta `\n` para saltos de línea. Las minúsculas se renderizan en mayúsculas.
    /// Glifos: `A-Z`, `0-9`, espacio, `:`, `-`, `+`, `.`, `!`, `/`, `_`, `%`, `?`.
    /// Si `scale == 0` no dibuja nada.
    pub fn draw_text(&mut self, x: u32, y: u32, text: &str, scale: u32, color: u32) {
        if scale == 0 {
            return;
        }
        let step_x = scale.saturating_mul(4);
        let step_y = scale.saturating_mul(6);
        let mut cursor_x = x;
        let mut cursor_y = y;
        for byte in text.bytes() {
            let ch = byte.to_ascii_uppercase();
            if ch == b'\n' {
                cursor_x = x;
                cursor_y = cursor_y.saturating_add(step_y);
                if cursor_y >= self.height {
                    break;
                }
                continue;
            }
            if cursor_x < self.width {
                let bits = glyph_3x5(ch);
                if bits != 0 {
                    for row in 0..5u32 {
                        let row_bits = (bits >> ((4 - row) * 3)) & 0b111;
                        for col in 0..3u32 {
                            if (row_bits >> (2 - col)) & 1 == 1 {
                                self.fill_rect(
                                    cursor_x.saturating_add(col.saturating_mul(scale)),
                                    cursor_y.saturating_add(row.saturating_mul(scale)),
                                    scale,
                                    scale,
                                    color,
                                );
                            }
                        }
                    }
                }
            }
            cursor_x = cursor_x.saturating_add(step_x);
        }
    }

    pub fn present(&self) -> i32 {
        surface_present(self.pixels, self.width, self.height)
    }
}

/// Mapa compacto 3×5 (15 bits por glifo, fila 0 en bits 14..12) para ASCII básico.
const fn glyph_3x5(ch: u8) -> u16 {
    match ch {
        b'0' => 0b111_101_101_101_111,
        b'1' => 0b010_110_010_010_111,
        b'2' => 0b111_001_111_100_111,
        b'3' => 0b111_001_111_001_111,
        b'4' => 0b101_101_111_001_001,
        b'5' => 0b111_100_111_001_111,
        b'6' => 0b111_100_111_101_111,
        b'7' => 0b111_001_001_010_010,
        b'8' => 0b111_101_111_101_111,
        b'9' => 0b111_101_111_001_111,
        b'A' => 0b010_101_111_101_101,
        b'B' => 0b110_101_110_101_110,
        b'C' => 0b111_100_100_100_111,
        b'D' => 0b110_101_101_101_110,
        b'E' => 0b111_100_110_100_111,
        b'F' => 0b111_100_110_100_100,
        b'G' => 0b111_100_101_101_111,
        b'H' => 0b101_101_111_101_101,
        b'I' => 0b111_010_010_010_111,
        b'J' => 0b001_001_001_101_111,
        b'K' => 0b101_101_110_101_101,
        b'L' => 0b100_100_100_100_111,
        b'M' => 0b101_111_111_101_101,
        b'N' => 0b111_101_101_101_101,
        b'O' => 0b111_101_101_101_111,
        b'P' => 0b111_101_111_100_100,
        b'Q' => 0b111_101_101_111_001,
        b'R' => 0b110_101_110_101_101,
        b'S' => 0b111_100_111_001_111,
        b'T' => 0b111_010_010_010_010,
        b'U' => 0b101_101_101_101_111,
        b'V' => 0b101_101_101_101_010,
        b'W' => 0b101_101_111_111_101,
        b'X' => 0b101_101_010_101_101,
        b'Y' => 0b101_101_010_010_010,
        b'Z' => 0b111_001_010_100_111,
        b':' => 0b000_010_000_010_000,
        b'-' => 0b000_000_111_000_000,
        b'+' => 0b000_010_111_010_000,
        b'.' => 0b000_000_000_000_010,
        b'!' => 0b010_010_010_000_010,
        b'/' => 0b001_001_010_100_100,
        b'_' => 0b000_000_000_000_111,
        b'%' => 0b101_001_010_100_101,
        b'?' => 0b110_001_010_000_010,
        _ => 0,
    }
}

/// Presenta un buffer RGBA little-endian en la superficie de la pestaña.
pub fn surface_present(pixels: &[u32], width: u32, height: u32) -> i32 {
    let Some(needed) = (width as usize).checked_mul(height as usize) else {
        return -1;
    };
    if pixels.len() < needed {
        return -1;
    }
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { raw::surface_present(pixels.as_ptr() as i32, width as i32, height as i32) }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}

/// Reloj monotónico grueso en milisegundos.
pub fn time_now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { raw::time_now_ms() }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}

/// Rellena `dst` con bytes aleatorios criptográficos del host (máx. 64 KiB por llamada).
///
/// Devuelve el número de bytes escritos o un código negativo si la petición es inválida.
pub fn random_get(dst: &mut [u8]) -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { raw::random_get(dst.as_mut_ptr() as i32, dst.len() as i32) }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = dst;
        -3
    }
}

/// Escribe un mensaje UTF-8 en el log de diagnóstico del host.
pub fn log(msg: &str) -> i32 {
    let bytes = msg.as_bytes();
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { raw::log(bytes.as_ptr() as i32, bytes.len() as i32) }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = bytes;
        0
    }
}

/// Solicita al host navegar a una URL (`mode = 0` push). Requiere gesto de usuario activo.
pub fn nav_request(url: &str, mode: i32) -> i32 {
    let bytes = url.as_bytes();
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { raw::nav_request(bytes.as_ptr() as i32, bytes.len() as i32, mode) }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (bytes, mode);
        0
    }
}

/// Eventos de entrada entregados por `input_poll`.
pub mod input {
    /// Máscaras de modificadores entregadas en `c` (`raw[3]`) para `KeyDown`/`KeyUp`.
    pub mod key_mod {
        pub const SHIFT: u32 = 1 << 0;
        pub const CTRL: u32 = 1 << 1;
        pub const ALT: u32 = 1 << 2;
    }

    /// Botones de ratón entregados en `c` (`raw[3]`) para `MouseDown`/`MouseUp`.
    pub mod mouse_button {
        pub const LEFT: u32 = 0;
        pub const MIDDLE: u32 = 1;
        pub const RIGHT: u32 = 2;
        pub const X1: u32 = 3;
        pub const X2: u32 = 4;
    }

    /// Solicita capturar (`true`) o liberar (`false`) el puntero en modo relativo (`MouseDelta`).
    pub fn capture(enable: bool) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::input_capture(if enable { 1 } else { 0 }) == 0 }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = enable;
            false
        }
    }

    /// Lee el evento crudo `[kind, a, b, c]` (para acceder a `scancode`/`mods` en teclas o `button` en ratón).
    pub fn poll_raw() -> Option<[u32; 4]> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut buf = [0u32; 4];
            let got = unsafe { super::raw::input_poll(buf.as_mut_ptr() as i32) };
            if got <= 0 { None } else { Some(buf) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            None
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Event {
        KeyDown(u32),
        KeyUp(u32),
        MouseMove {
            x: u32,
            y: u32,
        },
        MouseDown {
            x: u32,
            y: u32,
        },
        MouseUp {
            x: u32,
            y: u32,
        },
        Text(char),
        Wheel(i32),
        Resize {
            width: u32,
            height: u32,
        },
        ImePreedit {
            cursor_bytes: u32,
            char_index: u32,
            ch: char,
        },
        ImeCancel,
        GamepadButton {
            index: u32,
            button: u32,
            state: u32,
        },
        GamepadAxis {
            index: u32,
            axis: u32,
            value: i32,
        },
        MouseDelta {
            dx: i32,
            dy: i32,
        },
        Unknown {
            kind: u32,
            a: u32,
            b: u32,
            c: u32,
        },
    }

    pub fn poll() -> Option<Event> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut buf = [0u32; 4];
            let got = unsafe { super::raw::input_poll(buf.as_mut_ptr() as i32) };
            if got <= 0 {
                return None;
            }
            let [kind, a, b, c] = buf;
            Some(match kind {
                1 => Event::KeyDown(a),
                2 => Event::KeyUp(a),
                3 => Event::MouseMove { x: a, y: b },
                4 => Event::MouseDown { x: a, y: b },
                5 => Event::MouseUp { x: a, y: b },
                6 => Event::Text(char::from_u32(c).unwrap_or('\0')),
                7 => Event::Wheel(a as i32),
                8 => Event::Resize {
                    width: a,
                    height: b,
                },
                9 => Event::ImePreedit {
                    cursor_bytes: a,
                    char_index: b,
                    ch: char::from_u32(c).unwrap_or('\0'),
                },
                10 => Event::ImeCancel,
                11 => Event::GamepadButton {
                    index: a,
                    button: b,
                    state: c,
                },
                12 => Event::GamepadAxis {
                    index: a,
                    axis: b,
                    value: c as i32,
                },
                13 => Event::MouseDelta {
                    dx: a as i32,
                    dy: b as i32,
                },
                _ => Event::Unknown { kind, a, b, c },
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            None
        }
    }

    /// Estado instantáneo de un mando (`0..=3`) en el frame actual.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct GamepadState {
        pub buttons: u32,
        pub axes: [i16; 8],
    }

    impl GamepadState {
        pub const fn is_pressed(&self, button: u8) -> bool {
            button < 32 && (self.buttons & (1u32 << button)) != 0
        }

        pub const fn axis(&self, axis: u8) -> i16 {
            if (axis as usize) < 8 {
                self.axes[axis as usize]
            } else {
                0
            }
        }
    }

    pub fn gamepad_state(pad: u8) -> Option<GamepadState> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut raw = [0u8; 24];
            let got = unsafe { super::raw::gamepad_state(pad as i32, raw.as_mut_ptr() as i32) };
            if got != 1 {
                return None;
            }
            let buttons = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
            let mut axes = [0i16; 8];
            for (i, slot) in axes.iter_mut().enumerate() {
                let off = 8 + i * 2;
                *slot = i16::from_le_bytes([raw[off], raw[off + 1]]);
            }
            Some(GamepadState { buttons, axes })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = pad;
            None
        }
    }
}

/// Acceso a archivos elegidos explícitamente por el usuario (`fs_*`).
pub mod fs {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum FileRights {
        Read = 0,
        Write = 1,
        Export = 2,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FileHandle(pub i64);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PickStatus {
        Pending,
        Ready(FileHandle),
        Cancelled,
        Error(i64),
    }

    #[cfg(target_arch = "wasm32")]
    fn decode_pick(code: i64) -> PickStatus {
        if code == 0 {
            PickStatus::Pending
        } else if code > 0 {
            PickStatus::Ready(FileHandle(code))
        } else if code == -8 {
            PickStatus::Cancelled
        } else {
            PickStatus::Error(code)
        }
    }

    pub fn pick_open(rights: FileRights) -> PickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            decode_pick(unsafe { super::raw::fs_pick_open(rights as i32) })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = rights;
            PickStatus::Error(-1)
        }
    }

    pub fn pick_poll() -> PickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            decode_pick(unsafe { super::raw::fs_pick_poll() })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            PickStatus::Error(-1)
        }
    }

    pub fn pick_cancel() -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fs_pick_cancel() }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            -1
        }
    }

    pub fn read(handle: FileHandle, offset: u64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::fs_read(
                    handle.0,
                    offset as i64,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset, out);
            -1
        }
    }

    pub fn write(handle: FileHandle, data: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fs_write(handle.0, data.as_ptr() as i32, data.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, data);
            -1
        }
    }

    pub fn close(handle: FileHandle) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fs_close(handle.0) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = handle;
            -1
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct DirHandle(pub i64);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DirPickStatus {
        Pending,
        Ready(DirHandle),
        Cancelled,
        Error(i64),
    }

    #[cfg(target_arch = "wasm32")]
    fn decode_dir_pick(code: i64) -> DirPickStatus {
        if code == 0 {
            DirPickStatus::Pending
        } else if code > 0 {
            DirPickStatus::Ready(DirHandle(code))
        } else if code == -8 {
            DirPickStatus::Cancelled
        } else {
            DirPickStatus::Error(code)
        }
    }

    pub fn dir_pick_open(rights: FileRights) -> DirPickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            decode_dir_pick(unsafe { super::raw::fs_dir_pick_open(rights as i32) })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = rights;
            DirPickStatus::Error(-1)
        }
    }

    pub fn dir_pick_poll() -> DirPickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            decode_dir_pick(unsafe { super::raw::fs_dir_pick_poll() })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            DirPickStatus::Error(-1)
        }
    }

    pub fn dir_pick_cancel() -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fs_dir_pick_cancel() }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            -1
        }
    }

    pub fn dir_list(dir: DirHandle, subpath: &str, out: &mut [u8]) -> i32 {
        let sub = subpath.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::fs_dir_list(
                    dir.0,
                    sub.as_ptr() as i32,
                    sub.len() as i32,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (dir, sub, out);
            -1
        }
    }

    pub fn dir_open_file(
        dir: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, i64> {
        let path = rel_path.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            let code = unsafe {
                super::raw::fs_dir_open_file(
                    dir.0,
                    path.as_ptr() as i32,
                    path.len() as i32,
                    rights as i32,
                )
            };
            if code > 0 {
                Ok(FileHandle(code))
            } else {
                Err(code)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (dir, path, rights);
            Err(-1)
        }
    }

    pub fn dir_close(dir: DirHandle) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fs_dir_close(dir.0) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = dir;
            -1
        }
    }
}

/// Portapapeles acotado con foco y gesto de usuario (`clipboard_*`).
pub mod clipboard {
    pub fn read(out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::clipboard_read(out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = out;
            -1
        }
    }

    pub fn write(text: &str) -> i32 {
        let b = text.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::clipboard_write(b.as_ptr() as i32, b.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = b;
            -1
        }
    }
}

/// Almacenamiento clave-valor aislado por origen (`storage_*`).
pub mod storage {
    pub fn get(key: &str, out: &mut [u8]) -> i32 {
        let k = key.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::storage_get(
                    k.as_ptr() as i32,
                    k.len() as i32,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (k, out);
            -1
        }
    }

    pub fn set(key: &str, value: &[u8]) -> i32 {
        let k = key.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::storage_set(
                    k.as_ptr() as i32,
                    k.len() as i32,
                    value.as_ptr() as i32,
                    value.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (k, value);
            -1
        }
    }

    pub fn delete(key: &str) -> i32 {
        let k = key.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::storage_delete(k.as_ptr() as i32, k.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = k;
            -1
        }
    }
}

/// Salida de audio PCM aislada por sesión (`audio_*`).
pub mod audio {
    pub fn open(sample_rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::audio_open(sample_rate, channels, format, ring_bytes) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (sample_rate, channels, format, ring_bytes);
            -1
        }
    }

    pub fn write_pcm(id: i32, data: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::audio_write_pcm(id, data.as_ptr() as i32, data.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, data);
            -1
        }
    }

    pub fn clock_ms(id: i32) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::audio_clock_ms(id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = id;
            -1
        }
    }

    pub fn close(id: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::audio_close(id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = id;
            -1
        }
    }
}

/// Red autorizada por el host (`fetch_*` y `ws_*`).
pub mod net {
    pub fn fetch_start(method: i32, url: &str, body: &[u8]) -> i64 {
        let u = url.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::fetch_start(
                    method,
                    u.as_ptr() as i32,
                    u.len() as i32,
                    body.as_ptr() as i32,
                    body.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (method, u, body);
            -1
        }
    }

    pub fn fetch_poll(req_id: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fetch_poll(req_id, out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (req_id, out);
            -1
        }
    }

    pub fn fetch_cancel(req_id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::fetch_cancel(req_id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = req_id;
            -1
        }
    }

    pub fn ws_open(url: &str) -> i64 {
        let u = url.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::ws_open(u.as_ptr() as i32, u.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = u;
            -1
        }
    }

    pub fn ws_send(id: i64, kind: i32, payload: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::ws_send(id, kind, payload.as_ptr() as i32, payload.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, kind, payload);
            -1
        }
    }

    pub fn ws_recv(id: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::ws_recv(id, out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, out);
            -1
        }
    }

    pub fn ws_close(id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::ws_close(id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = id;
            -1
        }
    }
}

/// Recursos verificados empaquetados con `.wasman` (`resource_*`).
pub mod resources {
    pub fn info(index: i32, out: &mut [u8]) -> i32 {
        // resource_info escribe dos u64 y su firma no incluye la capacidad.
        if out.len() < 16 {
            return -2;
        }
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::resource_info(index, out.as_mut_ptr() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (index, out);
            -1
        }
    }

    pub fn read_start(res_id: i64, offset: i64, len: i32) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::resource_read_start(res_id, offset, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (res_id, offset, len);
            -1
        }
    }

    pub fn read_poll(req_id: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::resource_read_poll(req_id, out.as_mut_ptr() as i32, out.len() as i32)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (req_id, out);
            -1
        }
    }

    pub fn read_cancel(req_id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::resource_read_cancel(req_id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = req_id;
            -1
        }
    }
}

/// Reproducción multimedia aislada (`media_*`).
pub mod media {
    pub fn open(source_handle: i64) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_open(source_handle) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = source_handle;
            -1
        }
    }

    pub fn open_url(url: &str) -> i64 {
        let bytes = url.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_open_url(bytes.as_ptr() as i32, bytes.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = bytes;
            -1
        }
    }

    /// Decodifica una imagen JPEG o WebP a `RGBA8` en `dst_rgba` usando el auxiliar aislado.
    /// Si devuelve `Ok((0,0,0))`, repetir con la misma entrada el próximo frame.
    /// Al terminar devuelve `Ok((width, height, bytes_written))` o `Err(abi_code)`.
    pub fn decode_image(
        encoded: &[u8],
        max_width: u32,
        max_height: u32,
        dst_rgba: &mut [u8],
    ) -> Result<(u32, u32, usize), i32> {
        let mut meta = [0u8; 12];
        let rc = {
            #[cfg(target_arch = "wasm32")]
            {
                unsafe {
                    super::raw::media_decode_image(
                        encoded.as_ptr() as i32,
                        encoded.len() as i32,
                        max_width as i32,
                        max_height as i32,
                        dst_rgba.as_mut_ptr() as i32,
                        dst_rgba.len() as i32,
                        meta.as_mut_ptr() as i32,
                    )
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let _ = (encoded, max_width, max_height, dst_rgba, &mut meta);
                -1
            }
        };
        if rc < 0 {
            return Err(rc);
        }
        let w = u32::from_le_bytes([meta[0], meta[1], meta[2], meta[3]]);
        let h = u32::from_le_bytes([meta[4], meta[5], meta[6], meta[7]]);
        Ok((w, h, rc as usize))
    }

    pub fn info(handle: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_info(handle, out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, out);
            -1
        }
    }

    pub fn set_paused(handle: i64, paused: bool) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_set_paused(handle, i32::from(paused)) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, paused);
            -1
        }
    }

    pub fn set_volume(handle: i64, vol_permille: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_set_volume(handle, vol_permille) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, vol_permille);
            -1
        }
    }

    pub fn video_planes(handle: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::media_video_planes(handle, out.as_mut_ptr() as i32, out.len() as i32)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, out);
            -1
        }
    }

    pub fn seek(handle: i64, position_ms: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_seek(handle, position_ms) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, position_ms);
            -1
        }
    }

    pub fn poll_frame(handle: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::media_poll_frame(handle, out.as_mut_ptr() as i32, out.len() as i32)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, out);
            -1
        }
    }

    pub fn release_frame(handle: i64, generation: i64, frame_id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_release_frame(handle, generation, frame_id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, generation, frame_id);
            -1
        }
    }

    pub fn close(handle: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::media_close(handle) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = handle;
            -1
        }
    }
}

/// Transporte interno GPU (`gpu_*`, protocolo `0x82`) reservado para `wgpu-wasos`.
/// La API pública recomendada de GPU es el crate `wgpu-wasos`.
#[doc(hidden)]
pub mod gpu {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum BufferUsage {
        Vertex = 1,
        Uniform = 2,
        Index = 3,
        Storage = 4,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum BindEntryKind {
        UniformBuffer = 1,
        StorageBufferReadOnly = 2,
        StorageBufferReadWrite = 3,
        Texture2D = 4,
        SamplerLinear = 5,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(C)]
    pub struct BindGroupEntry {
        pub binding: u32,
        pub kind: u32,
        pub handle: u32,
    }

    impl BindGroupEntry {
        pub const fn new(binding: u32, kind: BindEntryKind, handle: i32) -> Self {
            Self {
                binding,
                kind: kind as u32,
                handle: if handle < 0 { 0 } else { handle as u32 },
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum VertexLayout {
        Pos3Color3 = 1,
        Pos3Normal3Color3 = 2,
        Pos3Uv2 = 3,
        Pos3Normal3Uv2 = 4,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum TextureFormat {
        Rgba8Unorm = 1,
        R8Unorm = 2,
        Depth32Float = 3,
    }

    /// Flags para `create_pipeline` y `create_texture_pipeline`.
    pub const PIPELINE_DEPTH_TEST: i32 = 1 << 0;
    pub const PIPELINE_CULL_BACK: i32 = 1 << 1;
    pub const PIPELINE_ALPHA_BLEND: i32 = 1 << 2;
    pub const PIPELINE_LINE_LIST: i32 = 1 << 3;

    /// Codificador `#![no_std]` sin heap para streams `gpu_submit`.
    pub struct CommandBuffer<'a> {
        buf: &'a mut [u8],
        pos: usize,
    }

    impl<'a> CommandBuffer<'a> {
        pub fn new(buf: &'a mut [u8]) -> Self {
            Self { buf, pos: 0 }
        }

        /// Continúa el mismo lote en almacenamiento ampliado por el adaptador.
        #[doc(hidden)]
        pub fn resume(buf: &'a mut [u8], pos: usize) -> Self {
            let pos = if pos <= buf.len() && (pos == 0 || pos >= 4) {
                pos
            } else {
                buf.len()
            };
            Self { buf, pos }
        }

        pub fn len(&self) -> usize {
            self.pos
        }

        pub fn is_empty(&self) -> bool {
            self.pos == 0
        }

        pub fn as_bytes(&self) -> &[u8] {
            &self.buf[..self.pos]
        }

        fn push_bytes(&mut self, tag: u8, fields: &[u32]) -> bool {
            // v2 (0x82) + tamaño del cuerpo en u16 LE, dentro de los 64 KiB.
            let start = self.pos.max(3);
            let need = 1 + fields.len() * 4;
            if start
                .checked_add(need)
                .is_none_or(|end| end > self.buf.len() || end > 65536)
            {
                return false;
            }
            self.buf[0] = 0x82;
            self.buf[1..3].copy_from_slice(&((start + need - 3) as u16).to_le_bytes());
            self.buf[start] = tag;
            let mut off = start + 1;
            for f in fields {
                self.buf[off..off + 4].copy_from_slice(&f.to_le_bytes());
                off += 4;
            }
            self.pos = off;
            true
        }

        pub fn clear(&mut self, r: f32, g: f32, b: f32, a: f32) -> bool {
            self.push_bytes(1, &[r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()])
        }

        pub fn set_pipeline(&mut self, pipeline: i32) -> bool {
            self.push_bytes(2, &[pipeline as u32])
        }

        pub fn set_vertex_buffer(&mut self, slot: u32, buffer: i32) -> bool {
            self.push_bytes(3, &[slot, buffer as u32])
        }

        pub fn set_uniform_buffer(&mut self, binding: u32, buffer: i32) -> bool {
            self.push_bytes(4, &[binding, buffer as u32])
        }

        pub fn set_index_buffer(&mut self, buffer: i32) -> bool {
            self.push_bytes(5, &[buffer as u32])
        }

        fn draw_range(
            &mut self,
            tag: u8,
            count: u32,
            first: u32,
            instances: core::ops::Range<u32>,
        ) -> bool {
            let Some(n) = instances.end.checked_sub(instances.start) else {
                return false;
            };
            if n == 0
                || n > 255
                || instances.end > 256
                || count == 0
                || count > 0xffffff
                || first > 0xffffff
            {
                return false;
            }
            self.push_bytes(tag, &[count | (n << 24), first | (instances.start << 24)])
        }
        pub fn draw(
            &mut self,
            vertex_count: u32,
            first_vertex: u32,
            instances: core::ops::Range<u32>,
        ) -> bool {
            self.draw_range(6, vertex_count, first_vertex, instances)
        }
        pub fn draw_indexed(
            &mut self,
            index_count: u32,
            first_index: u32,
            instances: core::ops::Range<u32>,
        ) -> bool {
            self.draw_range(7, index_count, first_index, instances)
        }

        pub fn set_scissor_rect(&mut self, x: u32, y: u32, width: u32, height: u32) -> bool {
            self.push_bytes(8, &[x, y, width, height])
        }

        pub fn begin_render_pass_offscreen(
            &mut self,
            color: i32,
            depth: i32,
            clear_r: f32,
            clear_g: f32,
            clear_b: f32,
            clear_a: f32,
        ) -> bool {
            self.push_bytes(
                9,
                &[
                    color as u32,
                    depth as u32,
                    clear_r.to_bits(),
                    clear_g.to_bits(),
                    clear_b.to_bits(),
                    clear_a.to_bits(),
                ],
            )
        }

        pub fn end_render_pass(&mut self) -> bool {
            self.push_bytes(10, &[])
        }

        pub fn set_viewport(
            &mut self,
            x: f32,
            y: f32,
            width: f32,
            height: f32,
            min_depth: f32,
            max_depth: f32,
        ) -> bool {
            self.push_bytes(
                11,
                &[
                    x.to_bits(),
                    y.to_bits(),
                    width.to_bits(),
                    height.to_bits(),
                    min_depth.to_bits(),
                    max_depth.to_bits(),
                ],
            )
        }

        pub fn set_bind_group(&mut self, group: u32, bind_group: i32) -> bool {
            self.push_bytes(12, &[group, bind_group as u32])
        }

        pub fn begin_compute_pass(&mut self) -> bool {
            self.push_bytes(13, &[])
        }

        pub fn set_compute_pipeline(&mut self, pipeline: i32) -> bool {
            self.push_bytes(14, &[pipeline as u32])
        }

        pub fn dispatch_workgroups(&mut self, x: u32, y: u32, z: u32) -> bool {
            self.push_bytes(15, &[x, y, z])
        }

        pub fn end_compute_pass(&mut self) -> bool {
            self.push_bytes(16, &[])
        }
    }

    pub fn create_buffer(usage: BufferUsage, size: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_create_buffer(usage as i32, size) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (usage, size);
            -1
        }
    }

    pub fn write_buffer(handle: i32, offset: i32, data: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_write_buffer(
                    handle,
                    offset,
                    data.as_ptr() as i32,
                    data.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset, data);
            -1
        }
    }

    pub fn read_buffer(handle: u32, offset: u32, dst: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_read_buffer(
                    handle as i32,
                    offset as i32,
                    dst.as_mut_ptr() as i32,
                    dst.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset, dst);
            -1
        }
    }

    pub fn upload_from_file(
        file_handle: i64,
        file_offset: u64,
        gpu_buf: u32,
        gpu_offset: u32,
        len: u32,
    ) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            let Ok(offset_i64) = i64::try_from(file_offset) else {
                return -1;
            };
            let Ok(gpu_buf_i32) = i32::try_from(gpu_buf) else {
                return -1;
            };
            let Ok(gpu_offset_i32) = i32::try_from(gpu_offset) else {
                return -1;
            };
            let Ok(len_i32) = i32::try_from(len) else {
                return -1;
            };
            unsafe {
                super::raw::gpu_upload_from_file(
                    file_handle,
                    offset_i64,
                    gpu_buf_i32,
                    gpu_offset_i32,
                    len_i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (file_handle, file_offset, gpu_buf, gpu_offset, len);
            -1
        }
    }

    /// Sube vértices o uniformes sin copiar a un buffer intermedio.
    /// El desplazamiento está en bytes. El llamante respeta el layout WGSL.
    pub fn write_f32(handle: i32, offset_bytes: i32, values: &[f32]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            // SAFETY: Wasm es little-endian. Los f32 contiguos no tienen padding
            // y el host lee el rango durante la llamada sin retener el puntero.
            unsafe {
                super::raw::gpu_write_buffer(
                    handle,
                    offset_bytes,
                    values.as_ptr() as i32,
                    core::mem::size_of_val(values) as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset_bytes, values);
            -1
        }
    }

    pub fn create_texture(width: i32, height: i32, format: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_create_texture(width, height, format) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (width, height, format);
            -1
        }
    }

    pub fn write_texture(handle: i32, bytes_per_row: i32, data: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_write_texture(
                    handle,
                    bytes_per_row,
                    data.as_ptr() as i32,
                    data.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, bytes_per_row, data);
            -1
        }
    }

    pub fn write_texture_region(
        handle: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        bytes_per_row: i32,
        data: &[u8],
    ) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_write_texture_region(
                    handle,
                    x,
                    y,
                    width,
                    height,
                    bytes_per_row,
                    data.as_ptr() as i32,
                    data.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, x, y, width, height, bytes_per_row, data);
            -1
        }
    }

    pub fn copy_buffer(src: i32, src_offset: i32, dst: i32, dst_offset: i32, len: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_copy_buffer(src, src_offset, dst, dst_offset, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (src, src_offset, dst, dst_offset, len);
            -1
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn copy_texture(
        src: i32,
        src_x: i32,
        src_y: i32,
        dst: i32,
        dst_x: i32,
        dst_y: i32,
        width: i32,
        height: i32,
    ) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_copy_texture(src, src_x, src_y, dst, dst_x, dst_y, width, height)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (src, src_x, src_y, dst, dst_x, dst_y, width, height);
            -1
        }
    }

    pub fn caps(out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_caps(out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = out;
            -1
        }
    }

    pub fn submit_tracked(commands: &[u8]) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_submit_tracked(commands.as_ptr() as i32, commands.len() as i32)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = commands;
            -1
        }
    }

    pub fn poll_ticket(ticket: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_poll_ticket(ticket) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ticket;
            -1
        }
    }

    pub fn read_start(handle: i32, offset: i32, len: i32) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_read_start(handle, offset, len) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset, len);
            -1
        }
    }

    pub fn read_texture_start(handle: i32, x: i32, y: i32, width: i32, height: i32) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_read_texture_start(handle, x, y, width, height) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, x, y, width, height);
            -1
        }
    }

    pub fn read_poll(read_id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_read_poll(read_id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = read_id;
            -1
        }
    }

    pub fn read_take(read_id: i64, dst: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_read_take(read_id, dst.as_mut_ptr() as i32, dst.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (read_id, dst);
            -1
        }
    }

    pub fn read_cancel(read_id: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_read_cancel(read_id) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = read_id;
            -1
        }
    }

    pub fn create_shader(wgsl: &str) -> i32 {
        let b = wgsl.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_create_shader(b.as_ptr() as i32, b.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = b;
            -1
        }
    }

    pub fn create_pipeline(shader: i32, layout: i32, flags: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_create_pipeline(shader, layout, flags) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (shader, layout, flags);
            -1
        }
    }

    pub fn create_texture_pipeline(shader: i32, layout: i32, flags: i32, planes: &[i32]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_create_texture_pipeline(
                    shader,
                    layout,
                    flags,
                    planes.as_ptr() as i32,
                    planes.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (shader, layout, flags, planes);
            -1
        }
    }

    pub fn create_render_target(width: i32, height: i32, format: TextureFormat) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_create_render_target(width, height, format as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (width, height, format);
            -1
        }
    }

    pub fn create_bind_group(entries: &[BindGroupEntry]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_create_bind_group(entries.as_ptr() as i32, entries.len() as i32)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = entries;
            -1
        }
    }

    pub fn create_bind_group_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        bind_groups: &[i32],
    ) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_create_bind_group_pipeline(
                    shader,
                    layout,
                    flags,
                    bind_groups.as_ptr() as i32,
                    bind_groups.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (shader, layout, flags, bind_groups);
            -1
        }
    }

    pub fn create_compute_pipeline(shader: i32, entry: &str, bind_groups: &[i32]) -> i32 {
        let e = entry.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_create_compute_pipeline(
                    shader,
                    e.as_ptr() as i32,
                    e.len() as i32,
                    bind_groups.as_ptr() as i32,
                    bind_groups.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (shader, e, bind_groups);
            -1
        }
    }

    pub fn submit(commands: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_submit(commands.as_ptr() as i32, commands.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = commands;
            -1
        }
    }

    pub fn destroy(handle: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::gpu_destroy(handle) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = handle;
            -1
        }
    }
}

/// Servidor TCP loopback (`127.0.0.1`) bajo consentimiento explícito del host (`local_*`).
pub mod local {
    pub fn listen(host: &str, port: u16) -> i64 {
        let h = host.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_listen(h.as_ptr() as i32, h.len() as i32, i32::from(port)) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (h, port);
            -1
        }
    }

    pub fn accept(listener: i64) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_accept(listener) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = listener;
            -1
        }
    }

    pub fn recv(conn: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_recv(conn, out.as_mut_ptr() as i32, out.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (conn, out);
            -1
        }
    }

    pub fn send(conn: i64, data: &[u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_send(conn, data.as_ptr() as i32, data.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (conn, data);
            -1
        }
    }

    pub fn close_conn(conn: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_close_conn(conn) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = conn;
            -1
        }
    }

    pub fn close_listener(listener: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::local_close_listener(listener) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = listener;
            -1
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::AppCell;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn sdk_single_thread_and_sequential_calls() {
        let cell = AppCell::new(0u32);
        cell.with_mut(|v| *v += 1);
        assert_eq!(
            cell.try_with_mut(|v| {
                *v += 10;
                *v
            }),
            Some(11)
        );

        // Un pánico dentro del callback debe liberar la guarda RAII para llamadas posteriores.
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            cell.with_mut(|_| panic!("fallo simulado"));
        }));
        assert!(panicked.is_err());
        assert_eq!(cell.with_mut(|v| *v), 11);
    }

    #[test]
    fn sdk_reentrancy_and_concurrent_attack() {
        let cell = AppCell::new(0usize);

        // Reentrada directa con try_with_mut devuelve None sin aliasing.
        let inner = cell.with_mut(|v| {
            *v = 42;
            cell.try_with_mut(|_| ())
        });
        assert_eq!(inner, None);
        assert_eq!(cell.with_mut(|v| *v), 42);

        // Reentrada directa con with_mut entra en pánico y libera la guarda al desenrollar.
        let nested_panic = catch_unwind(AssertUnwindSafe(|| {
            cell.with_mut(|_| {
                cell.with_mut(|_| {});
            });
        }));
        assert!(nested_panic.is_err());
        assert_eq!(cell.with_mut(|v| *v), 42);

        // Acceso concurrente desde 4 hilos: nunca deben solaparse dos préstamos mutables.
        let active = AtomicUsize::new(0);
        let max_active = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..10_000 {
                        let _ = cell.try_with_mut(|v| {
                            let cur = active.fetch_add(1, Ordering::AcqRel) + 1;
                            max_active.fetch_max(cur, Ordering::AcqRel);
                            *v += 1;
                            active.fetch_sub(1, Ordering::AcqRel);
                        });
                    }
                });
            }
        });
        assert_eq!(max_active.load(Ordering::Acquire), 1);
        assert_eq!(active.load(Ordering::Acquire), 0);
        assert!(cell.with_mut(|v| *v) > 0);
    }

    #[test]
    fn sdk_resource_info_capacity() {
        let mut bytes = [0x55; 16];
        assert_eq!(super::resources::info(0, &mut bytes[..15]), -2);
        assert_eq!(bytes, [0x55; 16]);
        assert_eq!(super::resources::info(0, &mut bytes), -1);
    }

    #[test]
    fn sdk_dir_and_local_host_stubs() {
        use super::{fs, local};

        let mut buf = [0u8; 32];
        assert_eq!(
            fs::dir_pick_open(fs::FileRights::Read),
            fs::DirPickStatus::Error(-1)
        );
        assert_eq!(fs::dir_pick_poll(), fs::DirPickStatus::Error(-1));
        assert_eq!(fs::dir_pick_cancel(), -1);
        assert_eq!(fs::dir_list(fs::DirHandle(1), "", &mut buf), -1);
        assert_eq!(
            fs::dir_open_file(fs::DirHandle(1), "a.txt", fs::FileRights::Read),
            Err(-1)
        );
        assert_eq!(fs::dir_close(fs::DirHandle(1)), -1);

        assert_eq!(local::listen("127.0.0.1", 7788), -1);
        assert_eq!(local::accept(1), -1);
        assert_eq!(local::recv(1, &mut buf), -1);
        assert_eq!(local::send(1, b"ping"), -1);
        assert_eq!(local::close_conn(1), -1);
        assert_eq!(local::close_listener(1), -1);
    }

    #[test]
    fn sdk_gpu_batch_limits() {
        let mut tiny = [0; 3];
        let mut cmd = super::gpu::CommandBuffer::new(&mut tiny);
        assert!(!cmd.end_compute_pass());
        assert!(cmd.as_bytes().is_empty());
        let mut full = [0; 65537];
        let mut cmd = super::gpu::CommandBuffer::new(&mut full);
        for _ in 3..65536 {
            assert!(cmd.end_compute_pass());
        }
        assert!(!cmd.end_compute_pass());
        assert_eq!(cmd.len(), 65536);
        assert_eq!(&cmd.as_bytes()[..3], &[0x82, 0xfd, 0xff]);
    }

    #[test]
    fn sdk_gpu_command_buffer_encoding() {
        use super::gpu;

        let mut raw = [0u8; 43];
        let mut cmd = gpu::CommandBuffer::new(&mut raw);
        assert!(cmd.is_empty());
        assert!(cmd.clear(0.0, 0.5, 1.0, 1.0));
        assert!(cmd.set_pipeline(7));
        assert!(cmd.set_vertex_buffer(0, 3));
        assert!(cmd.draw(6, 0, 0..1));
        assert_eq!(cmd.len(), 3 + 17 + 5 + 9 + 9);
        assert_eq!(&cmd.as_bytes()[..4], &[0x82, 40, 0, 1]);
        assert_eq!(cmd.as_bytes()[20], 2);
        assert_eq!(cmd.as_bytes()[25], 3);
        assert_eq!(cmd.as_bytes()[34], 6);
        assert!(!cmd.draw_indexed(3, 0, 0..1));
        assert_eq!(cmd.len(), 43);
        assert_eq!(gpu::PIPELINE_DEPTH_TEST | gpu::PIPELINE_LINE_LIST, 0b1001);
    }

    #[test]
    fn sdk_canvas_copy_within_and_scroll() {
        use super::{Canvas, rgba};

        let bg = rgba(10, 20, 30, 255);
        let red = rgba(255, 0, 0, 255);
        let green = rgba(0, 255, 0, 255);
        let blue = rgba(0, 0, 255, 255);
        let mut fb = [bg; 8 * 6];
        let mut canvas = Canvas::new(&mut fb, 8, 6).unwrap();

        // Copia sin solapamiento.
        canvas.blit_row(0, 0, &[red, green, blue, red]);
        assert_eq!(canvas.get_pixel(1, 0), Some(green));
        canvas.copy_within(0, 0, 4, 1, 4, 3);
        assert_eq!(canvas.get_pixel(5, 3), Some(green));
        assert_eq!(canvas.get_pixel(7, 3), Some(red));

        // Solapamiento horizontal derecha e izquierda en la misma fila.
        canvas.copy_within(0, 0, 4, 1, 2, 0);
        assert_eq!(canvas.get_pixel(2, 0), Some(red));
        assert_eq!(canvas.get_pixel(3, 0), Some(green));
        assert_eq!(canvas.get_pixel(4, 0), Some(blue));
        canvas.copy_within(2, 0, 4, 1, 1, 0);
        assert_eq!(canvas.get_pixel(1, 0), Some(red));
        assert_eq!(canvas.get_pixel(2, 0), Some(green));

        // Solapamiento vertical hacia abajo y hacia arriba.
        canvas.clear(bg);
        canvas.fill_rect(0, 0, 8, 2, green);
        canvas.scroll_y(2, bg);
        assert_eq!(canvas.get_pixel(0, 0), Some(bg));
        assert_eq!(canvas.get_pixel(0, 2), Some(green));
        assert_eq!(canvas.get_pixel(0, 3), Some(green));
        canvas.scroll_y(-1, red);
        assert_eq!(canvas.get_pixel(0, 1), Some(green));
        assert_eq!(canvas.get_pixel(0, 5), Some(red));

        // Recorte seguro en bordes.
        canvas.blit_row(6, 5, &[blue, blue, blue, blue]);
        assert_eq!(canvas.get_pixel(6, 5), Some(blue));
        assert_eq!(canvas.get_pixel(7, 5), Some(blue));
        canvas.copy_within(6, 5, 10, 10, 7, 5);
        assert_eq!(canvas.get_pixel(7, 5), Some(blue));
        assert_eq!(canvas.pixels().len(), 48);
        canvas.pixels_mut()[0] = blue;
        assert_eq!(canvas.get_pixel(0, 0), Some(blue));
    }

    #[test]
    fn sdk_heap_freelist_reuse_and_oom() {
        use super::heap::FreeListHeap;
        use core::alloc::Layout;

        #[repr(align(64))]
        struct Arena([u8; 4096]);

        let mut arena = Arena([0u8; 4096]);
        let mut heap = FreeListHeap::new();
        unsafe {
            heap.add_region(arena.0.as_mut_ptr(), arena.0.len());
        }

        // Reutilización > 10x del tamaño de la arena mediante coalescencia.
        let layout = Layout::from_size_align(512, 16).unwrap();
        for i in 0..100u8 {
            let p1 = unsafe { heap.alloc(layout) };
            let p2 = unsafe { heap.alloc(layout) };
            assert!(!p1.is_null() && !p2.is_null());
            assert_eq!((p1 as usize) % 16, 0);
            assert_eq!((p2 as usize) % 16, 0);
            unsafe {
                p1.write_bytes(i, 512);
                p2.write_bytes(i.wrapping_add(1), 512);
                heap.dealloc(p1, layout);
                heap.dealloc(p2, layout);
            }
        }

        // Alineación estricta de 64 bytes.
        let aligned64 = Layout::from_size_align(128, 64).unwrap();
        let p64 = unsafe { heap.alloc(aligned64) };
        assert!(!p64.is_null());
        assert_eq!((p64 as usize) % 64, 0);
        unsafe {
            heap.dealloc(p64, aligned64);
        }

        // OOM limpio sin panics cuando no cabe en la arena.
        let too_big = Layout::from_size_align(8192, 16).unwrap();
        assert!(unsafe { heap.alloc(too_big) }.is_null());

        // Tras liberar todo, debe volver a caber un bloque grande casi del tamaño total.
        let large = Layout::from_size_align(3800, 16).unwrap();
        let pl = unsafe { heap.alloc(large) };
        assert!(!pl.is_null());
        unsafe {
            heap.dealloc(pl, large);
        }
    }
}
