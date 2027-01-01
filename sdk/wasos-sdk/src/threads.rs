//! Un cálculo auxiliar simultáneo por instancia. Sin referencias prestadas al worker.
use crate::{AppCell, raw};
use core::sync::atomic::{AtomicU32, Ordering::*};

const IDLE: u32 = 0;
const PREPARING: u32 = 1;
const READY: u32 = 2;
const RUNNING: u32 = 3;
const DONE: u32 = 4;
static STATE: AtomicU32 = AtomicU32::new(IDLE);
static STACK: AtomicU32 = AtomicU32::new(0);
static JOB: AppCell<Option<fn(u32) -> u32>> = AppCell::new(None);
static VALUE: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Busy,
    Memory,
    Spawn(i32),
    Join(i32),
    Incomplete,
}

/// Ejecuta `worker(input)` mientras el hilo principal ejecuta `main()`.
/// Si falla el lanzamiento no se invoca main. Un error de join deshabilita
/// la ranura hasta destruir la instancia, incluso si el worker termina tarde.
pub fn parallel<R>(
    worker: fn(u32) -> u32,
    input: u32,
    main: impl FnOnce() -> R,
) -> Result<(u32, R), Error> {
    STATE
        .compare_exchange(IDLE, PREPARING, AcqRel, Acquire)
        .map_err(|_| Error::Busy)?;
    let mut top = STACK.load(Relaxed);
    if top == 0 {
        // Reservar 1 MiB fuera del heap. No volver a ceder estas páginas al asignador.
        let base = core::arch::wasm32::memory_grow::<0>(16);
        if base >= (1 << 16) - 16 {
            STATE.store(IDLE, Release);
            return Err(Error::Memory);
        }
        top = ((base + 16) * 65536) as u32;
        STACK.store(top, Relaxed);
    }
    JOB.with_mut(|slot| *slot = Some(worker));
    VALUE.store(input, Relaxed);
    STATE.store(READY, Release);
    // SAFETY: solo se pasa el extremo superior de la pila reservada, alineado a página.
    let id = unsafe { raw::thread_spawn(top as i32) };
    if id <= 0 {
        STATE.store(IDLE, Release);
        return Err(Error::Spawn(id));
    }
    let local = main();
    // SAFETY: identificador positivo propiedad de esta única invocación.
    let status = unsafe { raw::thread_join(id) };
    if status != 0 {
        return Err(Error::Join(status));
    }
    if STATE.load(Acquire) != DONE {
        return Err(Error::Incomplete);
    }
    let result = VALUE.load(Relaxed);
    STATE.store(IDLE, Release);
    Ok((result, local))
}

// No usar el prólogo de Rust hasta cambiar la pila de la instancia auxiliar.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn wasos_thread_entry(_top: i32) {
    core::arch::naked_asm!(
        ".globaltype __stack_pointer, i32",
        "local.get 0",
        "global.set __stack_pointer",
        "call {run}",
        run = sym run,
    );
}
extern "C" fn run() {
    if STATE
        .compare_exchange(READY, RUNNING, AcqRel, Acquire)
        .is_err()
    {
        return;
    }
    let f = JOB.with_mut(|slot| slot.take()).unwrap();
    VALUE.store(f(VALUE.load(Relaxed)), Relaxed);
    STATE.store(DONE, Release);
}
