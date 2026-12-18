mod wiring;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, SyncSender};
use wasos_kernel::{Kernel, Port};
use wasos_protocol::{Executor, Provider, SessionId, WorkerError};
pub use wiring::{boot, boot_with_worker, run_child};

type Outcome = Result<i32, WorkerError>;
type Launch = Box<dyn Fn() -> (Box<dyn Executor>, Box<dyn Provider>)>;

#[derive(Default)]
pub struct Host {
    kernel: RefCell<Kernel>,
    worker: RefCell<Option<(u64, Launch)>>,
    sessions: RefCell<BTreeMap<u64, Active>>,
}

pub struct Session<'a> {
    host: &'a Host,
    id: SessionId,
}

struct Active {
    port: Port,
    control: Box<dyn Provider>,
    replies: Receiver<Outcome>,
}

pub struct Job {
    executor: Box<dyn Executor>,
    reply: SyncSender<Outcome>,
}

impl Host {
    pub fn provider_ids(&self) -> Vec<u64> {
        self.kernel.borrow().provider_ids().collect()
    }

    pub fn open(&self) -> Result<(Session<'_>, Job), WorkerError> {
        let worker = self.worker.borrow();
        let (_, launch) = worker.as_ref().ok_or(WorkerError::Unavailable)?;
        let port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(WorkerError::Unavailable)?;
        let (executor, control) = launch();
        let (reply, replies) = mpsc::sync_channel(1);
        let id = port.id();
        self.sessions.borrow_mut().insert(
            id.0,
            Active {
                port,
                control,
                replies,
            },
        );
        Ok((Session { host: self, id }, Job { executor, reply }))
    }

    fn close(&self, mut active: Active) {
        self.kernel.borrow_mut().close_session(&mut active.port);
        drop(active.replies);
        active.control.stop();
    }

    pub fn remove_worker(&self) -> bool {
        let Some((id, _)) = self.worker.take() else {
            return false;
        };
        let sessions = self.sessions.take();
        let removed = self.kernel.borrow_mut().unregister(id);
        for active in sessions.into_values() {
            self.close(active);
        }
        removed
    }

    /// Exclusivo para fixtures de laboratorio elegidos por el host.
    pub fn execute(&self, bytes: &[u8]) -> Outcome {
        let (session, job) = self.open()?;
        job.run(bytes);
        session.take_result().ok_or(WorkerError::ExecutionFailed)?
    }
}

impl Job {
    /// Consume el único emisor. Una sesión cerrada descarta el resultado.
    pub fn run(self, bytes: &[u8]) -> bool {
        let result = self.executor.execute(bytes);
        self.reply.try_send(result).is_ok()
    }
}

impl Session<'_> {
    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn take_result(&self) -> Option<Outcome> {
        self.host
            .sessions
            .borrow()
            .get(&self.id.0)?
            .replies
            .try_recv()
            .ok()
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let active = self.host.sessions.borrow_mut().remove(&self.id.0);
        if let Some(active) = active {
            self.host.close(active);
        }
    }
}
