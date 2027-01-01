//! Asignador opcional sobre memoria lineal WebAssembly (`#![no_std]`, cero dependencias).
//!
//! Permite portar crates Rust/C que necesitan `extern crate alloc` (`Vec`, `String`, `Box`,
//! `egui`, SQLite, kernels geométricos, etc.) sin requerir WASI ni `std`.
//! La memoria solicitada al host mediante `memory.grow` queda acotada siempre por la cuota
//! `AbiLimits::max_memory_bytes` de la pestaña.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::mem::{align_of, size_of};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

const WASM_PAGE_BYTES: usize = 65_536;

#[repr(C)]
struct FreeNode {
    size: usize,
    next: *mut FreeNode,
}

#[repr(C)]
struct AllocHeader {
    raw_start: usize,
    raw_size: usize,
}

const MIN_ALIGN: usize = if align_of::<FreeNode>() >= align_of::<AllocHeader>() {
    align_of::<FreeNode>()
} else {
    align_of::<AllocHeader>()
};

const MIN_BLOCK: usize = size_of::<FreeNode>();
const HDR_SIZE: usize = size_of::<AllocHeader>();

#[inline]
const fn align_up(addr: usize, align: usize) -> Option<usize> {
    let mask = align.wrapping_sub(1);
    match addr.checked_add(mask) {
        Some(sum) => Some(sum & !mask),
        None => None,
    }
}

#[inline]
const fn align_down(addr: usize, align: usize) -> usize {
    addr & !align.wrapping_sub(1)
}

/// Asignador de lista libre ordenada por dirección con división y coalescencia.
///
/// No realiza llamadas al SO ni depende de `std`; en `wasm32`, `WasmLinearAllocator`
/// le añade regiones mediante `core::arch::wasm32::memory_grow`.
pub struct FreeListHeap {
    head: *mut FreeNode,
}

impl FreeListHeap {
    pub const fn new() -> Self {
        Self {
            head: ptr::null_mut(),
        }
    }

    /// Añade una región `[ptr, ptr + len)` al heap.
    ///
    /// # Safety
    /// El rango debe apuntar a memoria escribible válida, exclusiva para este heap y
    /// no solaparse con otras regiones ya registradas ni con bloques activos.
    pub unsafe fn add_region(&mut self, ptr: *mut u8, len: usize) {
        if ptr.is_null() || len == 0 {
            return;
        }
        let raw_start = ptr as usize;
        let Some(raw_end) = raw_start.checked_add(len) else {
            return;
        };
        let Some(start) = align_up(raw_start, MIN_ALIGN) else {
            return;
        };
        let end = align_down(raw_end, MIN_ALIGN);
        if end <= start || end - start < MIN_BLOCK {
            return;
        }
        unsafe {
            self.insert_and_coalesce(start, end - start);
        }
    }

    /// Reserva memoria cumpliendo `layout`. Devuelve `null_mut()` si no hay espacio.
    ///
    /// # Safety
    /// El llamador debe respetar la exclusividad monohilo del heap.
    pub unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let req_size = layout.size().max(1);
        let req_align = layout.align().max(MIN_ALIGN);
        if !req_align.is_power_of_two() {
            return ptr::null_mut();
        }

        let mut prev: *mut FreeNode = ptr::null_mut();
        let mut cur = self.head;

        while !cur.is_null() {
            let cur_addr = cur as usize;
            let (cur_size, cur_next) = unsafe { ((*cur).size, (*cur).next) };
            let Some(cur_end) = cur_addr.checked_add(cur_size) else {
                prev = cur;
                cur = cur_next;
                continue;
            };

            let Some(hdr_room_end) = cur_addr.checked_add(HDR_SIZE) else {
                prev = cur;
                cur = cur_next;
                continue;
            };
            let Some(user_addr) = align_up(hdr_room_end, req_align) else {
                prev = cur;
                cur = cur_next;
                continue;
            };
            let Some(user_end) = user_addr.checked_add(req_size) else {
                prev = cur;
                cur = cur_next;
                continue;
            };
            let Some(mut raw_end) = align_up(user_end, MIN_ALIGN) else {
                prev = cur;
                cur = cur_next;
                continue;
            };

            if raw_end <= cur_end {
                let tail_size = cur_end - raw_end;
                let next_node = if tail_size >= MIN_BLOCK {
                    let tail = raw_end as *mut FreeNode;
                    unsafe {
                        tail.write(FreeNode {
                            size: tail_size,
                            next: cur_next,
                        });
                    }
                    tail
                } else {
                    raw_end = cur_end;
                    cur_next
                };

                if prev.is_null() {
                    self.head = next_node;
                } else {
                    unsafe {
                        (*prev).next = next_node;
                    }
                }

                let header = (user_addr - HDR_SIZE) as *mut AllocHeader;
                unsafe {
                    header.write(AllocHeader {
                        raw_start: cur_addr,
                        raw_size: raw_end - cur_addr,
                    });
                }
                return user_addr as *mut u8;
            }

            prev = cur;
            cur = cur_next;
        }

        ptr::null_mut()
    }

    /// Libera un puntero previamente devuelto por `alloc` y fusiona bloques vecinos.
    ///
    /// # Safety
    /// `ptr` debe provenir de una llamada previa a `alloc` en este mismo heap y no
    /// haberse liberado antes.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8, _layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let header_ptr = (ptr as usize - HDR_SIZE) as *const AllocHeader;
        let header = unsafe { header_ptr.read() };
        unsafe {
            self.insert_and_coalesce(header.raw_start, header.raw_size);
        }
    }

    unsafe fn insert_and_coalesce(&mut self, start: usize, size: usize) {
        let Some(end) = start.checked_add(size) else {
            return;
        };
        let mut prev: *mut FreeNode = ptr::null_mut();
        let mut cur = self.head;

        while !cur.is_null() && (cur as usize) < start {
            prev = cur;
            cur = unsafe { (*cur).next };
        }

        let node = start as *mut FreeNode;
        unsafe {
            node.write(FreeNode { size, next: cur });
        }

        if prev.is_null() {
            self.head = node;
        } else {
            unsafe {
                (*prev).next = node;
            }
        }

        // Coalescencia con el bloque siguiente si es contiguo.
        if !cur.is_null() && end == cur as usize {
            unsafe {
                (*node).size += (*cur).size;
                (*node).next = (*cur).next;
            }
        }

        // Coalescencia con el bloque anterior si es contiguo.
        if !prev.is_null() {
            let prev_end = (prev as usize).saturating_add(unsafe { (*prev).size });
            if prev_end == node as usize {
                unsafe {
                    (*prev).size += (*node).size;
                    (*prev).next = (*node).next;
                }
            }
        }
    }
}

impl Default for FreeListHeap {
    fn default() -> Self {
        Self::new()
    }
}

struct HeapGuard<'a>(&'a AtomicBool);

impl Drop for HeapGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Asignador global sobre memoria lineal para apps `wasm32` (`#![no_std] + alloc`).
///
/// Usa `wasos_sdk::use_default_allocator!();` en la raíz del crate de la app.
/// Cuando el heap se agota, pide páginas de 64 KiB con `memory.grow`; si el host
/// rechaza el crecimiento (cuota `AbiLimits::max_memory_bytes`), devuelve `null_mut()`
/// para que Rust contenga el OOM con `unreachable()`.
pub struct WasmLinearAllocator {
    heap: UnsafeCell<FreeListHeap>,
    in_use: AtomicBool,
}

impl WasmLinearAllocator {
    pub const fn new() -> Self {
        Self {
            heap: UnsafeCell::new(FreeListHeap::new()),
            in_use: AtomicBool::new(false),
        }
    }

    // La sección crítica no llama a la app ni espera al otro hilo. Si un
    // trap la interrumpe, el host mantiene el límite de ejecución del frame.
    #[cfg(feature = "threads")]
    fn acquire(&self) {
        while self
            .in_use
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn grow_for_layout(heap: &mut FreeListHeap, layout: Layout) -> bool {
        let extra = layout.align().max(MIN_ALIGN).saturating_add(HDR_SIZE);
        let Some(needed) = layout.size().max(1).checked_add(extra) else {
            return false;
        };
        let pages = needed.div_ceil(WASM_PAGE_BYTES).max(1);
        let prev_pages = core::arch::wasm32::memory_grow(0, pages);
        if prev_pages == usize::MAX {
            return false;
        }
        let Some(base) = prev_pages.checked_mul(WASM_PAGE_BYTES) else {
            return false;
        };
        let Some(bytes) = pages.checked_mul(WASM_PAGE_BYTES) else {
            return false;
        };
        // SAFETY: `memory.grow` garantiza exclusividad sobre las páginas recién añadidas.
        unsafe {
            heap.add_region(base as *mut u8, bytes);
        }
        true
    }
}

impl Default for WasmLinearAllocator {
    fn default() -> Self {
        Self::new()
    }
}

unsafe impl Sync for WasmLinearAllocator {}

unsafe impl GlobalAlloc for WasmLinearAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        #[cfg(feature = "threads")]
        self.acquire();
        #[cfg(not(feature = "threads"))]
        if self
            .in_use
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return ptr::null_mut();
        }
        let _guard = HeapGuard(&self.in_use);
        let heap = unsafe { &mut *self.heap.get() };
        let ptr = unsafe { heap.alloc(layout) };
        if !ptr.is_null() {
            return ptr;
        }
        #[cfg(target_arch = "wasm32")]
        {
            if Self::grow_for_layout(heap, layout) {
                return unsafe { heap.alloc(layout) };
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = WASM_PAGE_BYTES;
        }
        ptr::null_mut()
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() {
            return;
        }
        #[cfg(feature = "threads")]
        self.acquire();
        #[cfg(not(feature = "threads"))]
        if self
            .in_use
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let _guard = HeapGuard(&self.in_use);
        let heap = unsafe { &mut *self.heap.get() };
        unsafe {
            heap.dealloc(ptr, layout);
        }
    }
}
