use crate::{ValidatedModule, limited_store};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use wasmtime::{Config, Engine, Instance, Module, Result, Store, StoreLimits, Trap};

const FUEL: u64 = 100_000;
static COMPILER: Mutex<()> = Mutex::new(());

pub struct Worker {
    engine: Engine,
    cancelled: AtomicBool,
}

impl Worker {
    pub fn new() -> Result<Self> {
        let mut config = Config::new();
        config
            .consume_fuel(true)
            .epoch_interruption(true)
            .memory_reservation(16 * 65536)
            .memory_reservation_for_growth(0)
            .memory_guard_size(64 * 1024);
        let engine = Engine::new(&config)?;
        Ok(Self {
            engine,
            cancelled: AtomicBool::new(false),
        })
    }

    /// Cierre definitivo. Cada worker tiene su propio motor y su propia época.
    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            self.engine.increment_epoch();
        }
    }

    fn store(&self) -> Result<Store<StoreLimits>> {
        let mut store = limited_store(&self.engine);
        // Armar antes de consultar el cierre evita perder una cancelación concurrente.
        store.set_epoch_deadline(1);
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Trap::Interrupt.into());
        }
        store.set_fuel(FUEL)?;
        Ok(store)
    }

    /// Solo para módulos de ensayo locales hasta disponer de aislamiento del SO.
    pub fn run(&self, input: &ValidatedModule) -> Result<i32> {
        self.execute(input, self.store()?)
    }

    fn execute(&self, input: &ValidatedModule, mut store: Store<StoreLimits>) -> Result<i32> {
        let module = {
            let _slot = COMPILER
                .lock()
                .map_err(|_| wasmtime::Error::msg("compilador no disponible"))?;
            #[cfg(test)]
            let start = std::time::Instant::now();
            let module = Module::from_binary(&self.engine, input.as_bytes())?;
            #[cfg(test)]
            eprintln!("Compilación Wasm {:?}", start.elapsed());
            module
        };

        let instance = Instance::new(&mut store, &module, &[])?;
        let run = instance.get_typed_func::<(), i32>(&mut store, "run")?;
        run.call(&mut store, ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};
    use std::{
        env,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    use wasmtime::UpdateDeadline;

    fn supervised(test: impl FnOnce()) {
        let current = thread::current();
        let name = current.name().unwrap();
        if env::var("WASOS_CHILD").as_deref() == Ok(name) {
            return test();
        }
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("WASOS_CHILD", name)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{name} terminó con {status}");
                return;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{name} excedió 5 s");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn fixture(start: &str, body: &str) -> ValidatedModule {
        let binary = wat::parse_str(format!(
            r#"(module
            (func $work (local $n i32)
                i32.const 12000 local.set $n
                loop local.get $n i32.const 1 i32.sub local.tee $n br_if 0 end)
            (func $init {start}) (start $init)
            (func (export "run") (result i32) {body} i32.const 42))"#
        ))
        .unwrap();
        ValidatedModule::read(binary.as_slice()).unwrap()
    }

    #[test]
    fn run_value() {
        supervised(|| {
            let worker = Worker::new().unwrap();
            assert_eq!(worker.run(&fixture("", "")).unwrap(), 42);
        });
    }

    #[test]
    fn fuel_exhausted() {
        supervised(|| {
            let worker = Worker::new().unwrap();
            let work = "call $work";
            let forever = "loop br 0 end";
            for guest in [fixture(work, ""), fixture("", work)] {
                assert_eq!(worker.run(&guest).unwrap(), 42);
            }
            let healthy = fixture("", "");
            for guest in [
                fixture(forever, ""),
                fixture("", forever),
                fixture(work, work),
            ] {
                let err = worker.run(&guest).unwrap_err();
                assert!(
                    matches!(err.downcast_ref::<Trap>(), Some(Trap::OutOfFuel)),
                    "{err:?}"
                );
                assert_eq!(worker.run(&healthy).unwrap(), 42);
            }
        });
    }

    fn interrupted(result: Result<i32>) {
        let err = result.unwrap_err();
        assert!(
            matches!(err.downcast_ref::<Trap>(), Some(Trap::Interrupt)),
            "{err:?}"
        );
    }

    #[test]
    fn worker_progress() {
        supervised(|| {
            let first = Worker::new().unwrap();
            let second = Worker::new().unwrap();
            let pending = first.store().unwrap();
            let independent = second.store().unwrap();
            first.cancel();
            first.cancel();
            let guest = fixture("", "");
            interrupted(first.execute(&guest, pending));
            interrupted(first.run(&guest));
            assert_eq!(second.execute(&guest, independent).unwrap(), 42);
        });
    }

    #[test]
    fn cancel_running() {
        supervised(|| {
            let worker = Arc::new(Worker::new().unwrap());
            let mut store = worker.store().unwrap();
            let marker = Arc::new(());
            let live = Arc::downgrade(&marker);
            let (started, ready) = mpsc::sync_channel(1);
            // Solo en este ensayo, dejar margen para que el otro worker compile y termine.
            store.set_fuel(1_000_000_000).unwrap();
            store.set_epoch_deadline(0);
            let mut checks = 0;
            store.epoch_deadline_callback(move |_| {
                let _keep_alive = &marker;
                checks += 1;
                Ok(match checks {
                    1..1000 => UpdateDeadline::Continue(0),
                    1000 => {
                        started.send(()).unwrap();
                        // Ahora solo un avance real de la época puede interrumpir el bucle.
                        UpdateDeadline::Continue(1)
                    }
                    _ => UpdateDeadline::Interrupt,
                })
            });
            let running = worker.clone();
            let task = thread::spawn(move || running.execute(&fixture("", "loop br 0 end"), store));
            ready.recv().unwrap();
            assert!(live.upgrade().is_some());
            assert_eq!(Worker::new().unwrap().run(&fixture("", "")).unwrap(), 42);
            assert!(!task.is_finished());
            worker.cancel();
            interrupted(task.join().unwrap());
            assert!(live.upgrade().is_none());
        });
    }
}
