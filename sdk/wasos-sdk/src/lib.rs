//! SDK seguro (`#![no_std]`, cero dependencias externas) para aplicaciones `.wasm` de WasOS (`wasos_v1`).

#![no_std]
#![cfg_attr(feature = "threads", feature(asm_experimental_arch))]

#[cfg(all(
    feature = "threads",
    not(all(
        target_arch = "wasm32",
        target_feature = "atomics",
        target_feature = "bulk-memory"
    ))
))]
compile_error!("threads requiere wasm32 con atomics y bulk-memory; consulta template-threads");
#[cfg(all(feature = "threads", target_arch = "wasm32"))]
pub mod threads;

#[cfg(all(
    not(feature = "threads"),
    target_arch = "wasm32",
    target_feature = "atomics"
))]
compile_error!("wasos-sdk requiere wasm32 monohilo sin shared-memory atomics");

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

pub use wasos_abi::{
    self as abi, AbiStatus, CQ_ENTRY_BYTES, CqEntry, GpuCreateKind, Handle, IoOp, MAX_IO_BATCH,
    MAX_IO_IN_FLIGHT, MediaCtrlOp, SQ_ENTRY_BYTES, SqEntry,
};

#[cfg(target_arch = "wasm32")]
mod raw;

pub mod heap;

/// Cola asíncrona unificada de `wasos_v1` (`io_submit` / `io_poll` / `io_cancel` / `handle_close`).
pub mod io {
    use core::sync::atomic::{AtomicU32, Ordering};
    use wasos_abi::{AbiStatus, CqEntry, MAX_IO_BATCH, MAX_IO_IN_FLIGHT, SqEntry};
    #[cfg(target_arch = "wasm32")]
    use wasos_abi::{CQ_ENTRY_BYTES, SQ_ENTRY_BYTES};

    const EMPTY_CQ: CqEntry = CqEntry {
        req_id: 0,
        status: 0,
        flags: 0,
        value: 0,
        aux: 0,
    };

    pub(crate) struct CqDemux {
        slots: [CqEntry; MAX_IO_IN_FLIGHT],
    }

    impl CqDemux {
        pub(crate) const fn new() -> Self {
            Self {
                slots: [EMPTY_CQ; MAX_IO_IN_FLIGHT],
            }
        }

        #[cfg(any(target_arch = "wasm32", test))]
        pub(crate) fn free_slots(&self) -> usize {
            let mut free = 0usize;
            for s in &self.slots {
                if s.req_id == 0 {
                    free += 1;
                }
            }
            free
        }

        #[cfg(any(target_arch = "wasm32", test))]
        pub(crate) fn push(&mut self, cq: CqEntry) -> bool {
            if cq.req_id == 0 {
                return false;
            }
            for s in &mut self.slots {
                if s.req_id == 0 {
                    *s = cq;
                    return true;
                }
            }
            false
        }

        pub(crate) fn take(&mut self, req_id: u64) -> Option<CqEntry> {
            if req_id == 0 {
                return None;
            }
            for s in &mut self.slots {
                if s.req_id == req_id {
                    let hit = *s;
                    *s = EMPTY_CQ;
                    return Some(hit);
                }
            }
            None
        }

        pub(crate) fn take_any(&mut self) -> Option<CqEntry> {
            for s in &mut self.slots {
                if s.req_id != 0 {
                    let hit = *s;
                    *s = EMPTY_CQ;
                    return Some(hit);
                }
            }
            None
        }

        #[cfg(test)]
        pub(crate) fn poll_for_with(
            &mut self,
            req_id: u64,
            mut pull: impl FnMut(usize, &mut [CqEntry]) -> Result<usize, i32>,
        ) -> Result<Option<CqEntry>, i32> {
            if req_id == 0 {
                return Err(AbiStatus::InvalidArg.as_i32());
            }
            if let Some(hit) = self.take(req_id) {
                return Ok(Some(hit));
            }
            loop {
                let batch = self.free_slots().min(MAX_IO_BATCH);
                if batch == 0 {
                    return Err(AbiStatus::Busy.as_i32());
                }
                let mut tmp = [EMPTY_CQ; MAX_IO_BATCH];
                let n = pull(batch, &mut tmp[..batch])?.min(batch);
                if n == 0 {
                    return Ok(None);
                }
                let mut found = None;
                for &cq in &tmp[..n] {
                    if found.is_none() && cq.req_id == req_id {
                        found = Some(cq);
                    } else {
                        let _ = self.push(cq);
                    }
                }
                if found.is_some() {
                    return Ok(found);
                }
                if n < batch {
                    return Ok(None);
                }
            }
        }
    }

    static NEXT_REQ_ID: AtomicU32 = AtomicU32::new(1);
    static CQ_DEMUX: super::AppCell<CqDemux> = super::AppCell::new(CqDemux::new());

    /// Asigna un identificador de petición `req_id` único (> 0) para una entrada `SqEntry`.
    pub fn next_req_id() -> u64 {
        loop {
            let id = NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed) as u64;
            if id != 0 {
                return id;
            }
        }
    }

    /// Crea un `SqEntry` con campos no usados inicializados a cero (`reserved = 0`).
    pub fn entry(op: wasos_abi::IoOp) -> SqEntry {
        SqEntry {
            req_id: next_req_id(),
            op: op.as_u16(),
            flags: 0,
            reserved: 0,
            handle: 0,
            offset: 0,
            arg0: 0,
            arg1: 0,
            ptr: 0,
            len: 0,
            out_ptr: 0,
            out_cap: 0,
        }
    }

    /// Envía hasta `MAX_IO_BATCH` entradas a la cola de envío (SQ) mediante copia en pila.
    pub fn submit(entries: &[SqEntry]) -> i32 {
        if entries.is_empty() || entries.len() > MAX_IO_BATCH {
            return AbiStatus::InvalidArg.as_i32();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut buf = [0u8; MAX_IO_BATCH * SQ_ENTRY_BYTES];
            for (i, e) in entries.iter().enumerate() {
                let off = i * SQ_ENTRY_BYTES;
                buf[off..off + SQ_ENTRY_BYTES].copy_from_slice(&e.to_le_bytes());
            }
            unsafe { super::raw::io_submit(buf.as_ptr() as i32, entries.len() as i32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            AbiStatus::Unavailable.as_i32()
        }
    }

    /// Recoge hasta `out.len()` resultados de la cola de completación (CQ),
    /// entregando primero las entradas ya retenidas en el demultiplexor.
    pub fn poll(out: &mut [CqEntry]) -> i32 {
        if out.is_empty() {
            return 0;
        }
        let mut written = 0usize;
        CQ_DEMUX.with_mut(|d| {
            while written < out.len() {
                let Some(cq) = d.take_any() else {
                    break;
                };
                out[written] = cq;
                written += 1;
            }
        });
        let remaining = out.len().saturating_sub(written).min(MAX_IO_BATCH);
        if remaining == 0 {
            return written as i32;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut buf = [0u8; MAX_IO_BATCH * CQ_ENTRY_BYTES];
            let got = unsafe { super::raw::io_poll(buf.as_mut_ptr() as i32, remaining as i32) };
            if got < 0 {
                return if written > 0 { written as i32 } else { got };
            }
            let n = (got as usize).min(remaining);
            for i in 0..n {
                let off = i * CQ_ENTRY_BYTES;
                let Ok(raw_entry) = buf[off..off + CQ_ENTRY_BYTES].try_into() else {
                    return if written > 0 {
                        written as i32
                    } else {
                        AbiStatus::ProtocolError.as_i32()
                    };
                };
                match CqEntry::from_le_bytes(&raw_entry) {
                    Ok(cq) => {
                        out[written] = cq;
                        written += 1;
                    }
                    Err(e) => {
                        return if written > 0 {
                            written as i32
                        } else {
                            e.as_i32()
                        };
                    }
                }
            }
            written as i32
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if written > 0 {
                written as i32
            } else {
                AbiStatus::Unavailable.as_i32()
            }
        }
    }

    /// Espera de forma no bloqueante la completación exacta de `req_id`.
    /// Las completaciones de otros `req_id` recibidas en el mismo lote se retienen
    /// en un demultiplexor acotado (`MAX_IO_IN_FLIGHT`) sin descartarse.
    pub fn poll_for(req_id: u64) -> Result<Option<CqEntry>, i32> {
        if req_id == 0 {
            return Err(AbiStatus::InvalidArg.as_i32());
        }
        if let Some(hit) = CQ_DEMUX.with_mut(|d| d.take(req_id)) {
            return Ok(Some(hit));
        }
        #[cfg(target_arch = "wasm32")]
        {
            loop {
                let free = CQ_DEMUX.with_mut(|d| d.free_slots());
                let batch = free.min(MAX_IO_BATCH);
                if batch == 0 {
                    return Err(AbiStatus::Busy.as_i32());
                }
                let mut buf = [0u8; MAX_IO_BATCH * CQ_ENTRY_BYTES];
                let got = unsafe { super::raw::io_poll(buf.as_mut_ptr() as i32, batch as i32) };
                if got < 0 {
                    return Err(got);
                }
                if got == 0 {
                    return Ok(None);
                }
                let n = (got as usize).min(batch);
                let mut found = None;
                for i in 0..n {
                    let off = i * CQ_ENTRY_BYTES;
                    let Ok(raw_entry) = buf[off..off + CQ_ENTRY_BYTES].try_into() else {
                        return Err(AbiStatus::ProtocolError.as_i32());
                    };
                    let cq = CqEntry::from_le_bytes(&raw_entry).map_err(AbiStatus::as_i32)?;
                    if found.is_none() && cq.req_id == req_id {
                        found = Some(cq);
                    } else {
                        let _ = CQ_DEMUX.with_mut(|d| d.push(cq));
                    }
                }
                if found.is_some() {
                    return Ok(found);
                }
                if n < batch {
                    return Ok(None);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Err(AbiStatus::Unavailable.as_i32())
        }
    }

    /// Cancela una operación en vuelo identificada por `req_id` y descarta
    /// cualquier completación suya pendiente en el demultiplexor local.
    pub fn cancel(req_id: u64) -> i32 {
        let had_buffered = CQ_DEMUX.with_mut(|d| d.take(req_id).is_some());
        #[cfg(target_arch = "wasm32")]
        {
            if had_buffered {
                return AbiStatus::Ok.as_i32();
            }
            unsafe { super::raw::io_cancel(req_id as i64) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (req_id, had_buffered);
            AbiStatus::Unavailable.as_i32()
        }
    }

    /// Envía una única operación síncrona y recoge exclusivamente su `CqEntry` por `req_id`.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn exec_sync(e: SqEntry) -> Result<CqEntry, i32> {
        let req_id = e.req_id;
        let rc = submit(&[e]);
        if rc < 0 {
            return Err(rc);
        }
        match poll_for(req_id)? {
            Some(cq) => Ok(cq),
            None => Err(AbiStatus::Busy.as_i32()),
        }
    }

    /// Cierra cualquier recurso del host identificado por su `Handle(i64)`.
    pub fn handle_close(handle: i64) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { super::raw::handle_close(handle) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = handle;
            AbiStatus::Unavailable.as_i32()
        }
    }
}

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

#[cfg(not(feature = "threads"))]
unsafe impl<T> Sync for AppCell<T> {}
// La guarda exclusiva permite transferir el acceso entre hilos solo para T: Send.
#[cfg(feature = "threads")]
unsafe impl<T: Send> Sync for AppCell<T> {}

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
    static PENDING_FILE_PICK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    #[cfg(target_arch = "wasm32")]
    static PENDING_DIR_PICK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

    #[cfg(target_arch = "wasm32")]
    fn decode_pick_cq(cq: crate::CqEntry) -> PickStatus {
        if cq.status == crate::AbiStatus::Ok.as_i32() && cq.value > 0 {
            PickStatus::Ready(FileHandle(cq.value))
        } else if cq.status == crate::AbiStatus::Canceled.as_i32() {
            PickStatus::Cancelled
        } else {
            PickStatus::Error(cq.status as i64)
        }
    }

    pub fn pick_open(rights: FileRights) -> PickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::FsPickFile);
            e.arg0 = rights as u32 as u64;
            let req = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return PickStatus::Error(rc as i64);
            }
            match crate::io::poll_for(req) {
                Ok(None) => {
                    PENDING_FILE_PICK.store(req as u32, core::sync::atomic::Ordering::Relaxed);
                    PickStatus::Pending
                }
                Ok(Some(cq)) => decode_pick_cq(cq),
                Err(err) => PickStatus::Error(err as i64),
            }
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
            let req = PENDING_FILE_PICK.load(core::sync::atomic::Ordering::Relaxed) as u64;
            if req == 0 {
                return PickStatus::Error(crate::AbiStatus::InvalidArg.as_i32() as i64);
            }
            match crate::io::poll_for(req) {
                Ok(None) => PickStatus::Pending,
                Ok(Some(cq)) => {
                    PENDING_FILE_PICK.store(0, core::sync::atomic::Ordering::Relaxed);
                    decode_pick_cq(cq)
                }
                Err(err) => PickStatus::Error(err as i64),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            PickStatus::Error(-1)
        }
    }

    pub fn pick_cancel() -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            let req = PENDING_FILE_PICK.swap(0, core::sync::atomic::Ordering::Relaxed) as u64;
            if req == 0 {
                return 0;
            }
            crate::io::cancel(req)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            -1
        }
    }

    pub fn read(handle: FileHandle, offset: u64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::FsRead);
            e.handle = handle.0;
            e.offset = offset as i64;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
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
            let mut e = crate::io::entry(crate::IoOp::FsWrite);
            e.handle = handle.0;
            e.ptr = data.as_ptr() as u32;
            e.len = data.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, data);
            -1
        }
    }

    pub fn close(handle: FileHandle) -> i32 {
        crate::io::handle_close(handle.0)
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
    fn decode_dir_pick_cq(cq: crate::CqEntry) -> DirPickStatus {
        if cq.status == crate::AbiStatus::Ok.as_i32() && cq.value > 0 {
            DirPickStatus::Ready(DirHandle(cq.value))
        } else if cq.status == crate::AbiStatus::Canceled.as_i32() {
            DirPickStatus::Cancelled
        } else {
            DirPickStatus::Error(cq.status as i64)
        }
    }

    pub fn dir_pick_open(rights: FileRights) -> DirPickStatus {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::FsPickDir);
            e.arg0 = rights as u32 as u64;
            let req = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return DirPickStatus::Error(rc as i64);
            }
            match crate::io::poll_for(req) {
                Ok(None) => {
                    PENDING_DIR_PICK.store(req as u32, core::sync::atomic::Ordering::Relaxed);
                    DirPickStatus::Pending
                }
                Ok(Some(cq)) => decode_dir_pick_cq(cq),
                Err(err) => DirPickStatus::Error(err as i64),
            }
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
            let req = PENDING_DIR_PICK.load(core::sync::atomic::Ordering::Relaxed) as u64;
            if req == 0 {
                return DirPickStatus::Error(crate::AbiStatus::InvalidArg.as_i32() as i64);
            }
            match crate::io::poll_for(req) {
                Ok(None) => DirPickStatus::Pending,
                Ok(Some(cq)) => {
                    PENDING_DIR_PICK.store(0, core::sync::atomic::Ordering::Relaxed);
                    decode_dir_pick_cq(cq)
                }
                Err(err) => DirPickStatus::Error(err as i64),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            DirPickStatus::Error(-1)
        }
    }

    pub fn dir_pick_cancel() -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            let req = PENDING_DIR_PICK.swap(0, core::sync::atomic::Ordering::Relaxed) as u64;
            if req == 0 {
                return 0;
            }
            crate::io::cancel(req)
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
            let mut e = crate::io::entry(crate::IoOp::FsDirList);
            e.handle = dir.0;
            e.ptr = sub.as_ptr() as u32;
            e.len = sub.len() as u32;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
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
            let mut e = crate::io::entry(crate::IoOp::FsDirOpenFile);
            e.handle = dir.0;
            e.arg0 = rights as u32 as u64;
            e.ptr = path.as_ptr() as u32;
            e.len = path.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 && cq.value > 0 => Ok(FileHandle(cq.value)),
                Ok(cq) => Err(cq.status as i64),
                Err(rc) => Err(rc as i64),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (dir, path, rights);
            Err(-1)
        }
    }

    pub fn dir_close(dir: DirHandle) -> i32 {
        crate::io::handle_close(dir.0)
    }
}

/// Portapapeles acotado con foco y gesto de usuario (`IoOp::Clipboard*`).
pub mod clipboard {
    pub fn read(out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::ClipboardRead);
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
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
            let mut e = crate::io::entry(crate::IoOp::ClipboardWrite);
            e.ptr = b.as_ptr() as u32;
            e.len = b.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = b;
            -1
        }
    }
}

/// Almacenamiento clave-valor aislado por origen (`IoOp::Storage*`).
pub mod storage {
    pub fn get(key: &str, out: &mut [u8]) -> i32 {
        let k = key.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::StorageGet);
            e.ptr = k.as_ptr() as u32;
            e.len = k.len() as u32;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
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
            let mut e = crate::io::entry(crate::IoOp::StorageSet);
            e.ptr = k.as_ptr() as u32;
            e.len = k.len() as u32;
            e.out_ptr = value.as_ptr() as u32;
            e.out_cap = value.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) => cq.status,
                Err(rc) => rc,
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
            let mut e = crate::io::entry(crate::IoOp::StorageDelete);
            e.ptr = k.as_ptr() as u32;
            e.len = k.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = k;
            -1
        }
    }
}

/// Salida de audio PCM aislada por sesión (`IoOp::AudioOpen` + `audio_write_pcm` / `audio_clock_ms`).
pub mod audio {
    pub fn open(sample_rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            let mut cfg = [0u8; 16];
            cfg[0..4].copy_from_slice(&(sample_rate as u32).to_le_bytes());
            cfg[4..8].copy_from_slice(&(channels as u32).to_le_bytes());
            cfg[8..12].copy_from_slice(&(format as u32).to_le_bytes());
            cfg[12..16].copy_from_slice(&(ring_bytes as u32).to_le_bytes());
            let mut e = crate::io::entry(crate::IoOp::AudioOpen);
            e.ptr = cfg.as_ptr() as u32;
            e.len = cfg.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (sample_rate, channels, format, ring_bytes);
            -1
        }
    }

    pub fn write_pcm(id: i64, data: &[u8]) -> i32 {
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

    pub fn clock_ms(id: i64) -> i64 {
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

    pub fn close(id: i64) -> i32 {
        crate::io::handle_close(id)
    }
}

/// Red autorizada por el host (`IoOp::Fetch` y `IoOp::Ws*`).
pub mod net {
    /// Resultado completado de `IoOp::Fetch`. El cuerpo ya fue escrito en el
    /// buffer `out` registrado al llamar a [`fetch_start`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FetchResponse {
        pub http_status: u16,
        pub len: usize,
    }

    /// Inicia una petición HTTP/HTTPS. El buffer `out` debe permanecer vivo y
    /// sin reutilizarse hasta que [`fetch_poll`] complete o se llame a [`fetch_cancel`].
    pub fn fetch_start(method: i32, url: &str, body: &[u8], out: &mut [u8]) -> i64 {
        let u = url.as_bytes();
        let (Ok(url_len), Ok(body_len), Ok(out_cap)) = (
            u32::try_from(u.len()),
            u32::try_from(body.len()),
            u32::try_from(out.len()),
        ) else {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        };
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::Fetch);
            e.arg0 = method as u32 as u64;
            e.arg1 = if body_len == 0 {
                0
            } else {
                (body.as_ptr() as u32 as u64) | ((body_len as u64) << 32)
            };
            e.ptr = u.as_ptr() as u32;
            e.len = url_len;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out_cap;
            let req_id = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return rc as i64;
            }
            req_id as i64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (method, u, url_len, body_len, out_cap);
            -1
        }
    }

    /// Consulta el estado de la petición `req_id` sin consumir resultados ajenos.
    pub fn fetch_poll(req_id: i64) -> Result<Option<FetchResponse>, i32> {
        if req_id <= 0 {
            return Err(crate::AbiStatus::InvalidArg.as_i32());
        }
        match crate::io::poll_for(req_id as u64)? {
            None => Ok(None),
            Some(cq) if cq.status == 0 => Ok(Some(FetchResponse {
                http_status: cq.aux as u16,
                len: cq.value.max(0) as usize,
            })),
            Some(cq) => Err(cq.status),
        }
    }

    pub fn fetch_cancel(req_id: i64) -> i32 {
        crate::io::cancel(req_id as u64)
    }

    pub fn ws_open(url: &str) -> i64 {
        let u = url.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::WsOpen);
            e.ptr = u.as_ptr() as u32;
            e.len = u.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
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
            let mut e = crate::io::entry(crate::IoOp::WsSend);
            e.handle = id;
            e.arg0 = kind as u32 as u64;
            e.ptr = payload.as_ptr() as u32;
            e.len = payload.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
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
            let mut e = crate::io::entry(crate::IoOp::WsRecv);
            e.handle = id;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, out);
            -1
        }
    }

    pub fn ws_close(id: i64) -> i32 {
        crate::io::handle_close(id)
    }
}

/// Recursos verificados empaquetados con `.wasman` (`IoOp::Resource*`).
pub mod resources {
    pub fn info(index: i32, out: &mut [u8]) -> i32 {
        if out.len() < 16 {
            return -2;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::ResourceInfo);
            e.arg0 = index as u32 as u64;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (index, out);
            -1
        }
    }

    /// Inicia una lectura asíncrona del recurso `res_id`. El buffer `out` debe
    /// permanecer vivo y sin reutilizarse hasta completar o cancelar.
    pub fn read_start(res_id: i64, offset: i64, out: &mut [u8]) -> i64 {
        if out.is_empty() {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        }
        let Ok(len) = u32::try_from(out.len()) else {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        };
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::ResourceRead);
            e.handle = res_id;
            e.offset = offset;
            e.arg0 = len as u64;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = len;
            let req_id = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return rc as i64;
            }
            req_id as i64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (res_id, offset, len);
            -1
        }
    }

    /// Consulta el estado de la lectura `req_id` correlacionando por ID.
    pub fn read_poll(req_id: i64) -> Result<Option<usize>, i32> {
        if req_id <= 0 {
            return Err(crate::AbiStatus::InvalidArg.as_i32());
        }
        match crate::io::poll_for(req_id as u64)? {
            None => Ok(None),
            Some(cq) if cq.status == 0 => Ok(Some(cq.value.max(0) as usize)),
            Some(cq) => Err(cq.status),
        }
    }

    pub fn read_cancel(req_id: i64) -> i32 {
        crate::io::cancel(req_id as u64)
    }
}

/// Reproducción multimedia aislada (`IoOp::Media*` + `media_ctrl`).
pub mod media {
    pub fn open(source_handle: i64) -> i64 {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::MediaOpenFile);
            e.handle = source_handle;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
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
            let mut e = crate::io::entry(crate::IoOp::MediaOpenUrl);
            e.ptr = bytes.as_ptr() as u32;
            e.len = bytes.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = bytes;
            -1
        }
    }

    /// Decodifica una imagen JPEG o WebP a `RGBA8` en `dst_rgba` usando el auxiliar aislado.
    pub fn decode_image(
        encoded: &[u8],
        max_width: u32,
        max_height: u32,
        dst_rgba: &mut [u8],
    ) -> Result<(u32, u32, usize), i32> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::MediaDecodeImage);
            e.ptr = encoded.as_ptr() as u32;
            e.len = encoded.len() as u32;
            e.arg0 = max_width as u64;
            e.arg1 = max_height as u64;
            e.out_ptr = dst_rgba.as_mut_ptr() as u32;
            e.out_cap = dst_rgba.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => {
                    let w = cq.aux as u32;
                    let h = (cq.aux >> 32) as u32;
                    Ok((w, h, cq.value as usize))
                }
                Ok(cq) => Err(cq.status),
                Err(rc) => Err(rc),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (encoded, max_width, max_height, dst_rgba);
            Err(-1)
        }
    }

    pub fn info(handle: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::Info as i32,
                    0,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
            }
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
            unsafe {
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::SetPaused as i32,
                    i64::from(paused),
                    0,
                    0,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, paused);
            -1
        }
    }

    pub fn set_volume(handle: i64, vol_pct: i32) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::SetVolume as i32,
                    vol_pct as i64,
                    0,
                    0,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, vol_pct);
            -1
        }
    }

    pub fn video_planes(handle: i64, out: &mut [u8]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::VideoPlanes as i32,
                    0,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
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
            let mut e = crate::io::entry(crate::IoOp::MediaSeek);
            e.handle = handle;
            e.arg0 = position_ms as u64;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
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
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::PollFrame as i32,
                    0,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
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
            let gen_bytes = generation.to_le_bytes();
            unsafe {
                super::raw::media_ctrl(
                    handle,
                    crate::MediaCtrlOp::ReleaseFrame as i32,
                    frame_id,
                    gen_bytes.as_ptr() as i32,
                    gen_bytes.len() as i32,
                )
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, generation, frame_id);
            -1
        }
    }

    pub fn close(handle: i64) -> i32 {
        crate::io::handle_close(handle)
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
            let mut desc = [0u8; 8];
            desc[0..4].copy_from_slice(&(usage as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(size as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::Buffer as i32,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                ) as i32
            }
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
                super::raw::gpu_write(
                    handle as i64,
                    offset as i64,
                    data.as_ptr() as i32,
                    data.len() as i32,
                    0,
                    0,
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
            let mut e = crate::io::entry(crate::IoOp::GpuReadBuffer);
            e.handle = handle as i64;
            e.offset = offset as i64;
            e.out_ptr = dst.as_mut_ptr() as u32;
            e.out_cap = dst.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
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
            let mut e = crate::io::entry(crate::IoOp::GpuUploadFromFile);
            e.handle = file_handle;
            e.offset = file_offset as i64;
            e.arg0 = gpu_buf as u64;
            e.arg1 = gpu_offset as u64;
            e.len = len;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (file_handle, file_offset, gpu_buf, gpu_offset, len);
            -1
        }
    }

    /// Sube vértices o uniformes sin copiar a un buffer intermedio.
    pub fn write_f32(handle: i32, offset_bytes: i32, values: &[f32]) -> i32 {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_write(
                    handle as i64,
                    offset_bytes as i64,
                    values.as_ptr() as i32,
                    core::mem::size_of_val(values) as i32,
                    0,
                    0,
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
            let mut desc = [0u8; 12];
            desc[0..4].copy_from_slice(&(width as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(height as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(format as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::Texture as i32,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                ) as i32
            }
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
            let meta = (bytes_per_row as u32).to_le_bytes();
            unsafe {
                super::raw::gpu_write(
                    handle as i64,
                    0,
                    data.as_ptr() as i32,
                    data.len() as i32,
                    meta.as_ptr() as i32,
                    meta.len() as i32,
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
            let mut meta = [0u8; 20];
            meta[0..4].copy_from_slice(&(x as u32).to_le_bytes());
            meta[4..8].copy_from_slice(&(y as u32).to_le_bytes());
            meta[8..12].copy_from_slice(&(width as u32).to_le_bytes());
            meta[12..16].copy_from_slice(&(height as u32).to_le_bytes());
            meta[16..20].copy_from_slice(&(bytes_per_row as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_write(
                    handle as i64,
                    0,
                    data.as_ptr() as i32,
                    data.len() as i32,
                    meta.as_ptr() as i32,
                    meta.len() as i32,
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
            let mut desc = [0u8; 12];
            desc[0..4].copy_from_slice(&(src_offset as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(dst_offset as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(len as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_copy(
                    src as i64,
                    dst as i64,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                )
            }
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
            let mut desc = [0u8; 24];
            desc[0..4].copy_from_slice(&(src_x as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(src_y as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(dst_x as u32).to_le_bytes());
            desc[12..16].copy_from_slice(&(dst_y as u32).to_le_bytes());
            desc[16..20].copy_from_slice(&(width as u32).to_le_bytes());
            desc[20..24].copy_from_slice(&(height as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_copy(
                    src as i64,
                    dst as i64,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                )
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
            unsafe { super::raw::gpu_submit(commands.as_ptr() as i32, commands.len() as i32, 1) }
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
            let mut e = crate::io::entry(crate::IoOp::GpuWaitTicket);
            e.arg0 = ticket as u64;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => 1,
                Ok(cq) if cq.status == crate::AbiStatus::Busy.as_i32() => 0,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ticket;
            -1
        }
    }

    /// Inicia lectura asíncrona desde un búfer `Storage` hacia `dst`.
    /// `dst` debe permanecer válido hasta que [`read_poll`] complete o se cancele.
    pub fn read_start(handle: i32, offset: i32, dst: &mut [u8]) -> i64 {
        if dst.is_empty() {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        }
        let Ok(len) = u32::try_from(dst.len()) else {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        };
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::GpuReadBuffer);
            e.handle = handle as i64;
            e.offset = offset as i64;
            e.out_ptr = dst.as_mut_ptr() as u32;
            e.out_cap = len;
            let req_id = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return rc as i64;
            }
            req_id as i64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, offset, len);
            -1
        }
    }

    /// Inicia exportación asíncrona de una región de textura hacia `dst`.
    /// `dst` debe permanecer válido hasta que [`read_poll`] complete o se cancele.
    pub fn read_texture_start(
        handle: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        dst: &mut [u8],
    ) -> i64 {
        if dst.is_empty() {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        }
        let Ok(len) = u32::try_from(dst.len()) else {
            return crate::AbiStatus::InvalidArg.as_i32() as i64;
        };
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::GpuReadTexture);
            e.handle = handle as i64;
            e.arg0 = (x as u32 as u64) | ((y as u32 as u64) << 32);
            e.arg1 = (width as u32 as u64) | ((height as u32 as u64) << 32);
            e.out_ptr = dst.as_mut_ptr() as u32;
            e.out_cap = len;
            let req_id = e.req_id;
            let rc = crate::io::submit(&[e]);
            if rc < 0 {
                return rc as i64;
            }
            req_id as i64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (handle, x, y, width, height, len);
            -1
        }
    }

    /// Consulta el estado de una lectura/exportación GPU por `read_id`.
    /// Devuelve `0` si sigue pendiente, `> 0` con los bytes escritos en `dst`, o error negativo.
    pub fn read_poll(read_id: i64) -> i32 {
        if read_id <= 0 {
            return crate::AbiStatus::InvalidArg.as_i32();
        }
        match crate::io::poll_for(read_id as u64) {
            Ok(None) => 0,
            Ok(Some(cq)) if cq.status == 0 => cq.value as i32,
            Ok(Some(cq)) => cq.status,
            Err(rc) => rc,
        }
    }

    pub fn read_cancel(read_id: i64) -> i32 {
        crate::io::cancel(read_id as u64)
    }

    pub fn create_shader(wgsl: &str) -> i32 {
        let b = wgsl.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::Shader as i32,
                    b.as_ptr() as i32,
                    b.len() as i32,
                ) as i32
            }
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
            let mut desc = [0u8; 12];
            desc[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::RenderPipeline as i32,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                ) as i32
            }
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
            if planes.len() != 1 && planes.len() != 3 {
                return crate::AbiStatus::InvalidArg.as_i32();
            }
            let mut desc = [0u8; 16 + 3 * 4];
            desc[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
            desc[12..16].copy_from_slice(&(planes.len() as u32).to_le_bytes());
            for (i, &p) in planes.iter().enumerate() {
                let off = 16 + i * 4;
                desc[off..off + 4].copy_from_slice(&(p as u32).to_le_bytes());
            }
            let total = 16 + planes.len() * 4;
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::TexturePipeline as i32,
                    desc.as_ptr() as i32,
                    total as i32,
                ) as i32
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
            let mut desc = [0u8; 12];
            desc[0..4].copy_from_slice(&(width as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(height as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(format as u32).to_le_bytes());
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::RenderTarget as i32,
                    desc.as_ptr() as i32,
                    desc.len() as i32,
                ) as i32
            }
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
            const MAX_ENTRIES: usize = 16;
            if entries.is_empty() || entries.len() > MAX_ENTRIES {
                return crate::AbiStatus::InvalidArg.as_i32();
            }
            let mut desc = [0u8; 4 + MAX_ENTRIES * 20];
            desc[0..4].copy_from_slice(&(entries.len() as u32).to_le_bytes());
            for (i, e) in entries.iter().enumerate() {
                let base = 4 + i * 20;
                desc[base..base + 4].copy_from_slice(&e.binding.to_le_bytes());
                desc[base + 4..base + 8].copy_from_slice(&e.kind.to_le_bytes());
                desc[base + 8..base + 12].copy_from_slice(&e.handle.to_le_bytes());
            }
            let total = 4 + entries.len() * 20;
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::BindGroup as i32,
                    desc.as_ptr() as i32,
                    total as i32,
                ) as i32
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
            const MAX_BG: usize = 4;
            if bind_groups.len() > MAX_BG {
                return crate::AbiStatus::InvalidArg.as_i32();
            }
            let mut desc = [0u8; 16 + MAX_BG * 4];
            desc[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(layout as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(flags as u32).to_le_bytes());
            desc[12..16].copy_from_slice(&(bind_groups.len() as u32).to_le_bytes());
            for (i, &bg) in bind_groups.iter().enumerate() {
                let off = 16 + i * 4;
                desc[off..off + 4].copy_from_slice(&(bg as u32).to_le_bytes());
            }
            let total = 16 + bind_groups.len() * 4;
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::BindGroupPipeline as i32,
                    desc.as_ptr() as i32,
                    total as i32,
                ) as i32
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
            const MAX_BG: usize = 4;
            const MAX_ENTRY: usize = 128;
            if bind_groups.len() > MAX_BG || e.is_empty() || e.len() > MAX_ENTRY {
                return crate::AbiStatus::InvalidArg.as_i32();
            }
            let mut desc = [0u8; 12 + MAX_BG * 4 + MAX_ENTRY];
            desc[0..4].copy_from_slice(&(shader as u32).to_le_bytes());
            desc[4..8].copy_from_slice(&(e.len() as u32).to_le_bytes());
            desc[8..12].copy_from_slice(&(bind_groups.len() as u32).to_le_bytes());
            for (i, &bg) in bind_groups.iter().enumerate() {
                let off = 12 + i * 4;
                desc[off..off + 4].copy_from_slice(&(bg as u32).to_le_bytes());
            }
            let entry_start = 12 + bind_groups.len() * 4;
            desc[entry_start..entry_start + e.len()].copy_from_slice(e);
            let total = entry_start + e.len();
            unsafe {
                super::raw::gpu_create(
                    crate::GpuCreateKind::ComputePipeline as i32,
                    desc.as_ptr() as i32,
                    total as i32,
                ) as i32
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
            unsafe {
                super::raw::gpu_submit(commands.as_ptr() as i32, commands.len() as i32, 0) as i32
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = commands;
            -1
        }
    }

    pub fn destroy(handle: i32) -> i32 {
        crate::io::handle_close(handle as i64)
    }
}

/// Servidor TCP loopback (`127.0.0.1`) bajo consentimiento explícito del host (`IoOp::Local*`).
pub mod local {
    pub fn listen(host: &str, port: u16) -> i64 {
        let h = host.as_bytes();
        #[cfg(target_arch = "wasm32")]
        {
            let mut e = crate::io::entry(crate::IoOp::LocalListen);
            e.ptr = h.as_ptr() as u32;
            e.len = h.len() as u32;
            e.arg0 = port as u64;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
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
            let mut e = crate::io::entry(crate::IoOp::LocalAccept);
            e.handle = listener;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value,
                Ok(cq) => cq.status as i64,
                Err(rc) => rc as i64,
            }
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
            let mut e = crate::io::entry(crate::IoOp::LocalRecv);
            e.handle = conn;
            e.out_ptr = out.as_mut_ptr() as u32;
            e.out_cap = out.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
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
            let mut e = crate::io::entry(crate::IoOp::LocalSend);
            e.handle = conn;
            e.ptr = data.as_ptr() as u32;
            e.len = data.len() as u32;
            match crate::io::exec_sync(e) {
                Ok(cq) if cq.status == 0 => cq.value as i32,
                Ok(cq) => cq.status,
                Err(rc) => rc,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (conn, data);
            -1
        }
    }

    pub fn close_conn(conn: i64) -> i32 {
        crate::io::handle_close(conn)
    }

    pub fn close_listener(listener: i64) -> i32 {
        crate::io::handle_close(listener)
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
        assert_eq!(
            fs::dir_close(fs::DirHandle(1)),
            super::AbiStatus::Unavailable.as_i32()
        );

        assert_eq!(local::listen("127.0.0.1", 7788), -1);
        assert_eq!(local::accept(1), -1);
        assert_eq!(local::recv(1, &mut buf), -1);
        assert_eq!(local::send(1, b"ping"), -1);
        assert_eq!(local::close_conn(1), super::AbiStatus::Unavailable.as_i32());
        assert_eq!(
            local::close_listener(1),
            super::AbiStatus::Unavailable.as_i32()
        );
    }

    #[test]
    fn sdk_abi_v1_reexports_and_io_stubs() {
        assert_eq!(super::abi::ABI_V1_MODULE, "wasos_v1");
        assert_eq!(super::abi::STANDARD_V1_IMPORT_COUNT, 20);
        let sq = super::io::entry(super::IoOp::StorageGet);
        assert_eq!(sq.reserved, 0);
        assert!(sq.req_id > 0);
        assert_eq!(
            super::io::submit(&[sq]),
            super::AbiStatus::Unavailable.as_i32()
        );
        assert_eq!(
            super::io::cancel(sq.req_id),
            super::AbiStatus::Unavailable.as_i32()
        );
        assert_eq!(
            super::io::handle_close(1),
            super::AbiStatus::Unavailable.as_i32()
        );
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

    #[test]
    fn io_demux_correlates_out_of_order_and_cancels() {
        use super::CqEntry;
        use super::io::CqDemux;
        use wasos_abi::{AbiStatus, MAX_IO_IN_FLIGHT};

        let mut demux = CqDemux::new();
        let mut batch_ready = true;
        let cq = |req_id: u64, value: i64| CqEntry {
            req_id,
            status: 0,
            flags: 0,
            value,
            aux: 200,
        };

        // Lote con tres operaciones completadas fuera de orden.
        let hit2 = demux
            .poll_for_with(20, |max, out| {
                assert!(max >= 3);
                if batch_ready {
                    batch_ready = false;
                    out[0] = cq(10, 111);
                    out[1] = cq(20, 222);
                    out[2] = cq(30, 333);
                    Ok(3)
                } else {
                    Ok(0)
                }
            })
            .unwrap()
            .unwrap();
        assert_eq!(hit2.req_id, 20);
        assert_eq!(hit2.value, 222);

        // Las completaciones de 10 y 30 permanecen retenidas sin volver a consultar al host.
        let hit3 = demux.poll_for_with(30, |_, _| Ok(0)).unwrap().unwrap();
        assert_eq!(hit3.req_id, 30);
        assert_eq!(hit3.value, 333);

        // Cancelar 10 descarta su completación retenida.
        let _ = demux.take(10);
        assert_eq!(demux.poll_for_with(10, |_, _| Ok(0)).unwrap(), None);

        // Saturación exacta: nunca descarta ni desborda; devuelve Busy al llenarse.
        for id in 1..=(MAX_IO_IN_FLIGHT as u64) {
            assert!(demux.push(cq(id, id as i64)));
        }
        assert!(!demux.push(cq(999, 999)));
        assert_eq!(
            demux.poll_for_with(999, |_, _| Ok(0)),
            Err(AbiStatus::Busy.as_i32())
        );
        assert_eq!(
            demux.poll_for_with(0, |_, _| Ok(0)),
            Err(AbiStatus::InvalidArg.as_i32())
        );
        assert_eq!(demux.take(42).unwrap().value, 42);
    }
}
