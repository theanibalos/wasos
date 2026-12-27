//! Pool acotado de hilos guest pre-creados antes de instalar `seccomp-bpf`.

use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasmtime::{
    Engine, Extern, Linker, Module, SharedMemory, Store, StoreLimits, StoreLimitsBuilder, Trap,
    Val, ValType,
};
use wasos_protocol::{
    ABI_MAX_GUEST_THREADS, ABI_MODULE, ABI_THREAD_ENTRY_EXPORT, AbiLimits, WASI_ERRNO_NOSYS,
    WASI_LITE_MODULE,
};

const STUCK_WAIT_GRACE: Duration = Duration::from_millis(50);

struct WorkerTask {
    engine: Engine,
    module: Module,
    shared_memory: SharedMemory,
    limits: AbiLimits,
    arg: i32,
    now_ms: u64,
    deadline: Instant,
    pool: Arc<GuestThreadPool>,
    handle: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotStatus {
    Idle,
    Running { handle: i32 },
    Done { handle: i32, trapped: bool },
    Stuck { handle: i32 },
}

struct SlotState {
    ready: bool,
    status: SlotStatus,
    task: Option<WorkerTask>,
    shutdown: bool,
}

struct WorkerSlot {
    lock: Mutex<SlotState>,
    cvar: Condvar,
}

struct WorkerState {
    store_limits: StoreLimits,
    engine: Engine,
    module: Module,
    shared_memory: SharedMemory,
    limits: AbiLimits,
    now_ms: u64,
    deadline: Instant,
    pool: Arc<GuestThreadPool>,
}

/// Pool fijo de hilos trabajadores para `wasm-threads` confinado dentro de `wasos-abi-child`.
/// Se crea **antes** de aplicar `RLIMIT_NPROC = 0` y `seccomp-bpf` (`TSYNC`), por lo que
/// nunca invoca `clone`/`clone3` desde código guest ni en reposo.
pub(crate) struct GuestThreadPool {
    capacity: u32,
    slots: Vec<Arc<WorkerSlot>>,
    handles: Mutex<Vec<JoinHandle<()>>>,
    next_handle: Mutex<i32>,
}

impl GuestThreadPool {
    pub(crate) fn new(max_threads: u32) -> io::Result<Arc<Self>> {
        if max_threads > ABI_MAX_GUEST_THREADS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "max_guest_threads excede el limite permitido",
            ));
        }
        let mut slots = Vec::with_capacity(max_threads as usize);
        let mut handles = Vec::with_capacity(max_threads as usize);
        for idx in 0..max_threads {
            let slot = Arc::new(WorkerSlot {
                lock: Mutex::new(SlotState {
                    ready: false,
                    status: SlotStatus::Idle,
                    task: None,
                    shutdown: false,
                }),
                cvar: Condvar::new(),
            });
            let worker_slot = Arc::clone(&slot);
            let handle = thread::Builder::new()
                .name(format!("wasos-gthr-{idx}"))
                .spawn(move || Self::worker_loop(worker_slot))?;
            // Esperar a que el hilo quede aparcado en `Condvar::wait` (futex) antes de `TSYNC`.
            {
                let guard = match slot.lock.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                let _guard = match slot.cvar.wait_while(guard, |st| !st.ready) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
            }
            slots.push(slot);
            handles.push(handle);
        }
        Ok(Arc::new(Self {
            capacity: max_threads,
            slots,
            handles: Mutex::new(handles),
            next_handle: Mutex::new(1),
        }))
    }

    pub(crate) fn capacity(&self) -> u32 {
        self.capacity
    }

    fn alloc_handle(&self) -> i32 {
        let mut next = match self.next_handle.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let h = *next;
        *next = if h >= i32::MAX - 1 { 1 } else { h + 1 };
        h
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_task(
        self: &Arc<Self>,
        engine: &Engine,
        module: &Module,
        shared_memory: &SharedMemory,
        limits: AbiLimits,
        arg: i32,
        now_ms: u64,
        deadline: Instant,
    ) -> i32 {
        let active_cap = (limits.max_guest_threads.min(self.capacity)) as usize;
        if active_cap == 0 {
            return -1;
        }
        for slot in self.slots.iter().take(active_cap) {
            let mut guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if guard.shutdown || guard.status != SlotStatus::Idle {
                continue;
            }
            let handle = self.alloc_handle();
            guard.status = SlotStatus::Running { handle };
            guard.task = Some(WorkerTask {
                engine: engine.clone(),
                module: module.clone(),
                shared_memory: shared_memory.clone(),
                limits,
                arg,
                now_ms,
                deadline,
                pool: Arc::clone(self),
                handle,
            });
            drop(guard);
            slot.cvar.notify_one();
            return handle;
        }
        // Tope estricto alcanzado: rechazar sin bloquear ni asignar memoria.
        -2
    }

    /// Espera a que finalice un hilo guest hasta `deadline`.
    /// Devuelve: `0` éxito, `-1` handle desconocido, `-2` trap/timeout interrumpido,
    /// `-3` hilo bloqueado (`Stuck`, p. ej. deadlock en `memory.atomic.wait32`).
    pub(crate) fn join_until(&self, handle: i32, engine: &Engine, deadline: Instant) -> i32 {
        if handle <= 0 {
            return -1;
        }
        for slot in &self.slots {
            let mut guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let matches = matches!(
                guard.status,
                SlotStatus::Running { handle: h }
                    | SlotStatus::Done { handle: h, .. }
                    | SlotStatus::Stuck { handle: h }
                    if h == handle
            );
            if !matches {
                continue;
            }
            loop {
                match guard.status {
                    SlotStatus::Done { trapped, .. } => {
                        guard.status = SlotStatus::Idle;
                        return if trapped { -2 } else { 0 };
                    }
                    SlotStatus::Stuck { .. } => {
                        return -3;
                    }
                    SlotStatus::Running { .. } => {
                        let now = Instant::now();
                        if now >= deadline {
                            drop(guard);
                            engine.increment_epoch();
                            let grace_deadline = Instant::now() + STUCK_WAIT_GRACE;
                            let mut inner_guard = match slot.lock.lock() {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                            loop {
                                match inner_guard.status {
                                    SlotStatus::Done { .. } => {
                                        inner_guard.status = SlotStatus::Idle;
                                        return -2;
                                    }
                                    SlotStatus::Stuck { .. } => {
                                        return -3;
                                    }
                                    SlotStatus::Running { .. } => {
                                        let rem = grace_deadline
                                            .saturating_duration_since(Instant::now());
                                        if rem.is_zero() {
                                            inner_guard.status = SlotStatus::Stuck { handle };
                                            return -3;
                                        }
                                        let (next, _) =
                                            match slot.cvar.wait_timeout(inner_guard, rem) {
                                                Ok(r) => r,
                                                Err(p) => p.into_inner(),
                                            };
                                        inner_guard = next;
                                    }
                                    SlotStatus::Idle => return -2,
                                }
                            }
                        }
                        let rem = deadline.saturating_duration_since(now);
                        let (next, _) = match slot.cvar.wait_timeout(guard, rem) {
                            Ok(r) => r,
                            Err(p) => p.into_inner(),
                        };
                        guard = next;
                    }
                    SlotStatus::Idle => return -1,
                }
            }
        }
        -1
    }

    /// Drena todos los hilos activos al finalizar `wasos_init` o `wasos_frame`.
    /// Devuelve `true` si todos quedaron limpios (`Idle`), o `false` si alguno quedó `Stuck`.
    pub(crate) fn drain_all(&self, engine: &Engine, deadline: Instant, abort_now: bool) -> bool {
        if self.slots.is_empty() {
            return true;
        }
        let mut bumped = false;
        if abort_now {
            engine.increment_epoch();
            bumped = true;
        }
        let mut all_clean = true;
        for slot in &self.slots {
            let mut guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let wait_deadline = if abort_now {
                Instant::now() + STUCK_WAIT_GRACE
            } else {
                deadline
            };
            loop {
                match guard.status {
                    SlotStatus::Idle => break,
                    SlotStatus::Done { .. } => {
                        guard.status = SlotStatus::Idle;
                        break;
                    }
                    SlotStatus::Stuck { .. } => {
                        all_clean = false;
                        break;
                    }
                    SlotStatus::Running { handle } => {
                        let now = Instant::now();
                        if now >= wait_deadline {
                            if !bumped {
                                bumped = true;
                                drop(guard);
                                engine.increment_epoch();
                                let grace_deadline = Instant::now() + STUCK_WAIT_GRACE;
                                guard = match slot.lock.lock() {
                                    Ok(g) => g,
                                    Err(p) => p.into_inner(),
                                };
                                while let SlotStatus::Running { .. } = guard.status {
                                    let rem =
                                        grace_deadline.saturating_duration_since(Instant::now());
                                    if rem.is_zero() {
                                        guard.status = SlotStatus::Stuck { handle };
                                        all_clean = false;
                                        break;
                                    }
                                    let (next, _) = match slot.cvar.wait_timeout(guard, rem) {
                                        Ok(r) => r,
                                        Err(p) => p.into_inner(),
                                    };
                                    guard = next;
                                }
                                if matches!(guard.status, SlotStatus::Done { .. }) {
                                    guard.status = SlotStatus::Idle;
                                }
                                break;
                            }
                            guard.status = SlotStatus::Stuck { handle };
                            all_clean = false;
                            break;
                        }
                        let rem = wait_deadline.saturating_duration_since(now);
                        let (next, _) = match slot.cvar.wait_timeout(guard, rem) {
                            Ok(r) => r,
                            Err(p) => p.into_inner(),
                        };
                        guard = next;
                    }
                }
            }
        }
        all_clean
    }

    pub(crate) fn has_stuck(&self) -> bool {
        self.slots.iter().any(|slot| {
            let guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            matches!(guard.status, SlotStatus::Stuck { .. })
        })
    }

    fn worker_loop(slot: Arc<WorkerSlot>) {
        let mut guard = match slot.lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if !guard.ready {
            guard.ready = true;
            slot.cvar.notify_all();
        }
        loop {
            if guard.shutdown {
                break;
            }
            let Some(task) = guard.task.take() else {
                guard = match slot.cvar.wait(guard) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                continue;
            };
            let handle = task.handle;
            drop(guard);

            let trapped = Self::execute_task(task).is_err();

            guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.status = SlotStatus::Done { handle, trapped };
            slot.cvar.notify_all();
        }
    }

    fn execute_task(task: WorkerTask) -> Result<(), ()> {
        let store_limits = StoreLimitsBuilder::new()
            .instances(1)
            .memories(1)
            .memory_size(task.limits.max_memory_bytes)
            .tables(1)
            .table_elements(super::max_table_elements(&task.limits))
            .trap_on_grow_failure(true)
            .build();
        let state = WorkerState {
            store_limits,
            engine: task.engine.clone(),
            module: task.module.clone(),
            shared_memory: task.shared_memory.clone(),
            limits: task.limits,
            now_ms: task.now_ms,
            deadline: task.deadline,
            pool: task.pool,
        };
        let mut store = Store::new(&task.engine, state);
        store.limiter(|st| &mut st.store_limits);
        store.set_epoch_deadline(1);

        let mut linker: Linker<WorkerState> = Linker::new(&task.engine);
        linker
            .define(
                &store,
                ABI_MODULE,
                "memory",
                Extern::SharedMemory(task.shared_memory.clone()),
            )
            .map_err(|_| ())?;
        linker
            .func_wrap(
                ABI_MODULE,
                "time_now_ms",
                |caller: wasmtime::Caller<'_, WorkerState>| -> i64 {
                    caller.data().now_ms.min(i64::MAX as u64) as i64
                },
            )
            .map_err(|_| ())?;
        linker
            .func_wrap(
                ABI_MODULE,
                "thread_spawn",
                |caller: wasmtime::Caller<'_, WorkerState>, arg: i32| -> i32 {
                    let st = caller.data();
                    st.pool.spawn_task(
                        &st.engine,
                        &st.module,
                        &st.shared_memory,
                        st.limits,
                        arg,
                        st.now_ms,
                        st.deadline,
                    )
                },
            )
            .map_err(|_| ())?;
        linker
            .func_wrap(
                ABI_MODULE,
                "thread_join",
                |caller: wasmtime::Caller<'_, WorkerState>, handle: i32| -> i32 {
                    let st = caller.data();
                    st.pool.join_until(handle, &st.engine, st.deadline)
                },
            )
            .map_err(|_| ())?;

        // Los hilos trabajadores nunca tocan puentes del host ni IPC: cualquier otro import
        // declarado por el módulo se enlaza a un stub que devuelve `-1`.
        let st_wasi_lite = task.limits.wasi_lite_enabled();
        for import in task.module.imports() {
            let import_mod = import.module();
            if import_mod != ABI_MODULE && !(import_mod == WASI_LITE_MODULE && st_wasi_lite) {
                return Err(());
            }
            let name = import.name();
            if import_mod == ABI_MODULE
                && matches!(
                    name,
                    "memory" | "time_now_ms" | "thread_spawn" | "thread_join"
                )
            {
                continue;
            }
            if let wasmtime::ExternType::Func(func_ty) = import.ty() {
                let results_ty: Vec<ValType> = func_ty.results().collect();
                let stub_i32 = if import_mod == WASI_LITE_MODULE {
                    i32::from(WASI_ERRNO_NOSYS)
                } else {
                    -1
                };
                linker
                    .func_new(
                        import_mod,
                        name,
                        func_ty,
                        move |_caller, _params, results| {
                            for (slot, ty) in results.iter_mut().zip(results_ty.iter()) {
                                *slot = match ty {
                                    ValType::I32 => Val::I32(stub_i32),
                                    ValType::I64 => Val::I64(-1),
                                    ValType::F32 => Val::F32(0),
                                    ValType::F64 => Val::F64(0),
                                    _ => Val::I32(stub_i32),
                                };
                            }
                            Ok(())
                        },
                    )
                    .map_err(|_| ())?;
            }
        }

        let instance = linker
            .instantiate(&mut store, &task.module)
            .map_err(|_| ())?;
        let entry = instance
            .get_typed_func::<i32, ()>(&mut store, ABI_THREAD_ENTRY_EXPORT)
            .map_err(|_| ())?;
        entry.call(&mut store, task.arg).map_err(|err| {
            let _ = err.downcast_ref::<Trap>();
        })
    }
}

impl Drop for GuestThreadPool {
    fn drop(&mut self) {
        let mut any_stuck = false;
        for slot in &self.slots {
            let mut guard = match slot.lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if matches!(guard.status, SlotStatus::Stuck { .. }) {
                any_stuck = true;
            }
            guard.shutdown = true;
            guard.task = None;
            slot.cvar.notify_all();
        }
        // Si algún hilo quedó atascado en `memory.atomic.wait32(-1)`, no bloquear en `join()`.
        // En `wasos-abi-child` el proceso termina inmediatamente con `exit_group`.
        if !any_stuck {
            let handles = {
                let mut g = match self.handles.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                std::mem::take(&mut *g)
            };
            for handle in handles {
                let _ = handle.join();
            }
        }
    }
}
