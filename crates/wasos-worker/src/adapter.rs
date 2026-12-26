use crate::{ValidatedModule, Worker};
use std::sync::{Arc, OnceLock};
use wasmtime::Trap;
use wasos_protocol::{Executor, Provider, WorkerError};

/// El registro y el host comparten la misma instancia, creada al primer uso.
#[derive(Clone, Default)]
pub struct LocalWorker(Arc<OnceLock<Option<Worker>>>);

impl Provider for LocalWorker {
    fn id(&self) -> u64 {
        3
    }

    fn stop(&mut self) {
        if let Some(worker) = self.0.get_or_init(|| None) {
            worker.cancel();
        }
    }
}

impl Executor for LocalWorker {
    fn execute(&self, bytes: &[u8]) -> Result<i32, WorkerError> {
        let module = ValidatedModule::read(bytes).map_err(|_| WorkerError::InvalidModule)?;
        let worker = self
            .0
            .get_or_init(|| Worker::new().ok())
            .as_ref()
            .ok_or(WorkerError::Unavailable)?;
        worker
            .run(&module)
            .map_err(|err| match err.downcast_ref::<Trap>() {
                Some(Trap::Interrupt) => WorkerError::Cancelled,
                Some(Trap::OutOfFuel) => WorkerError::OutOfFuel,
                _ => WorkerError::ExecutionFailed,
            })
    }
}
