use super::{Active, Host, Outcome, Session};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, SyncSender};
use wasos_protocol::{Executor, WorkerError};

pub struct Job {
    pub(super) executor: Box<dyn Executor>,
    pub(super) reply: SyncSender<Outcome>,
}

impl Host {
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
                control: Some(control),
                replies: Some(replies),
            },
        );
        Ok((Session { host: self, id }, Job { executor, reply }))
    }

    pub fn remove_worker(&self) -> bool {
        let Some((id, _)) = self.worker.take() else {
            return false;
        };
        let sessions = self.sessions.take();
        let removed = self.kernel.borrow_mut().unregister(id);
        let mut kept = BTreeMap::new();
        for (sid, active) in sessions {
            if active.control.is_some() {
                self.close(active);
            } else {
                kept.insert(sid, active);
            }
        }
        self.sessions.replace(kept);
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
