//! SDK seguro (`#![no_std]`, cero dependencias) para aplicaciones `.wasm` de WasOS (`wasos_v0`).

#![no_std]

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
compile_error!("wasos-sdk requiere wasm32 monohilo sin shared-memory atomics");

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_arch = "wasm32")]
mod raw;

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
/// Usa `export_app!(MiApp, MiApp::new());` o añade `on_demand;` para apps puramente por eventos.
#[macro_export]
macro_rules! export_app {
    ($app_ty:ty, $init:expr $(,)?) => {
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

        #[cfg(target_arch = "wasm32")]
        #[panic_handler]
        fn wasos_panic(_info: &core::panic::PanicInfo<'_>) -> ! {
            core::arch::wasm32::unreachable()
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

    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, color: u32) {
        if x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize] = color;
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

    pub fn present(&self) -> i32 {
        surface_present(self.pixels, self.width, self.height)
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

/// API GPU opcional (`gpu_*`, WGSL/wgpu).
pub mod gpu {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(i32)]
    pub enum BufferUsage {
        Vertex = 1,
        Uniform = 2,
        Index = 3,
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
}
