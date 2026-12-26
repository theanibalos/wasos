//! Ticker acotado de épocas Wasmtime con coste nulo en reposo.

use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasmtime::Engine;

struct TickerState {
    ready: bool,
    active: bool,
    parked: bool,
    deadline: Option<Instant>,
    engine: Option<Engine>,
    shutdown: bool,
}

/// Hilo único que incrementa la época de Wasmtime al expirar un plazo real.
/// Cuando no hay ejecución activa permanece bloqueado en `Condvar::wait` (0% CPU).
pub(crate) struct EpochTicker {
    shared: Arc<(Mutex<TickerState>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

pub(crate) struct EpochGuard<'a> {
    ticker: &'a EpochTicker,
}

impl EpochTicker {
    pub(crate) fn new() -> io::Result<Self> {
        let shared = Arc::new((
            Mutex::new(TickerState {
                ready: false,
                active: false,
                parked: false,
                deadline: None,
                engine: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("wasos-epoch".to_owned())
            .spawn(move || Self::run(worker_shared))?;
        // Esperar a que el hilo termine su inicialización de runtime y quede en `futex`
        // antes de que el llamador pueda instalar `seccomp-bpf` con `TSYNC`.
        {
            let (lock, cvar) = &*shared;
            let guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            let _guard = match cvar.wait_while(guard, |st| !st.ready) {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        Ok(Self {
            shared,
            handle: Some(handle),
        })
    }

    fn run(shared: Arc<(Mutex<TickerState>, Condvar)>) {
        let (lock, cvar) = &*shared;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !guard.ready {
            guard.ready = true;
            guard.parked = true;
            cvar.notify_all();
        }
        loop {
            if guard.shutdown {
                break;
            }
            if !guard.active {
                guard.parked = true;
                guard = match cvar.wait(guard) {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.parked = false;
                continue;
            }
            let Some(deadline) = guard.deadline else {
                guard.active = false;
                continue;
            };
            let now = Instant::now();
            if now >= deadline {
                let engine = guard.engine.take();
                guard.active = false;
                guard.deadline = None;
                drop(guard);
                if let Some(engine) = engine {
                    engine.increment_epoch();
                }
                guard = match lock.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                continue;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (next, _) = match cvar.wait_timeout(guard, remaining) {
                Ok(res) => res,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard = next;
        }
    }

    pub(crate) fn arm(&self, engine: &Engine, timeout: Duration) -> EpochGuard<'_> {
        let new_deadline = Instant::now() + timeout;
        let (lock, cvar) = &*self.shared;
        let should_notify = {
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            let notify = guard.parked || guard.deadline.map_or(true, |prev| new_deadline < prev);
            guard.active = true;
            guard.deadline = Some(new_deadline);
            guard.engine = Some(engine.clone());
            notify
        };
        if should_notify {
            cvar.notify_one();
        }
        EpochGuard { ticker: self }
    }
}

impl Drop for EpochGuard<'_> {
    fn drop(&mut self) {
        let (lock, _) = &*self.ticker.shared;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.active = false;
        guard.deadline = None;
    }
}

impl Drop for EpochTicker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        {
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.shutdown = true;
            guard.active = false;
            guard.deadline = None;
            guard.engine = None;
        }
        cvar.notify_one();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
