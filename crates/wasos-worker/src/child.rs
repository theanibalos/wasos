use crate::{MAX_BYTES, ValidatedModule, Worker};
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, Command, ExitCode, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use wasmtime::Trap;
use wasos_protocol::{Executor, MAX_FRAME, Provider, WorkerError, WorkerReply};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

fn execute_stream(input: impl Read) -> Result<i32, WorkerError> {
    let module = ValidatedModule::read(input).map_err(|_| WorkerError::InvalidModule)?;
    let worker = Worker::new().map_err(|_| WorkerError::Unavailable)?;
    worker
        .run(&module)
        .map_err(|err| match err.downcast_ref::<Trap>() {
            Some(Trap::Interrupt) => WorkerError::Cancelled,
            Some(Trap::OutOfFuel) => WorkerError::OutOfFuel,
            _ => WorkerError::ExecutionFailed,
        })
}

pub(crate) fn serve_stdio(input: impl Read, mut output: impl Write) -> io::Result<()> {
    let outcome = execute_stream(input);
    let mut buf = [0u8; MAX_FRAME];
    let frame = WorkerReply(outcome).encode(&mut buf);
    output.write_all(frame)?;
    output.flush()
}

/// Ejecuta un único módulo recibido por entrada estándar y escribe una trama WorkerReply.
pub fn run_child_stdio() -> ExitCode {
    if crate::apply_sandbox().is_err() {
        return ExitCode::FAILURE;
    }
    let stdin = io::stdin().lock();
    let stdout = io::stdout().lock();
    if serve_stdio(stdin, stdout).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let Some(child) = self.0.as_mut() else {
            return Ok(None);
        };
        let status = child.try_wait()?;
        if status.is_some() {
            self.0 = None;
        }
        Ok(status)
    }

    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Supervisa la ejecución de un módulo en un proceso hijo desechable.
#[derive(Clone)]
pub struct ChildRunner {
    program: PathBuf,
    args: Vec<OsString>,
    timeout: Duration,
}

impl ChildRunner {
    pub fn new(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn run(&self, bytes: &[u8]) -> Result<i32, WorkerError> {
        self.run_cancellable(bytes, &AtomicBool::new(false))
    }

    pub fn run_cancellable(
        &self,
        bytes: &[u8],
        cancelled: &AtomicBool,
    ) -> Result<i32, WorkerError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(WorkerError::Cancelled);
        }
        if bytes.len() > MAX_BYTES {
            return Err(WorkerError::InvalidModule);
        }
        let child = Command::new(&self.program)
            .args(&self.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| WorkerError::Unavailable)?;

        thread::scope(|s| {
            let mut guard = ChildGuard(Some(child));
            let Some(child) = guard.0.as_mut() else {
                return Err(WorkerError::Unavailable);
            };
            let mut stdin = child.stdin.take().ok_or(WorkerError::Unavailable)?;
            let stdout = child.stdout.take().ok_or(WorkerError::Unavailable)?;

            let writer = s.spawn(move || {
                let res = stdin.write_all(bytes);
                drop(stdin);
                res
            });

            let (tx, rx) = mpsc::sync_channel(1);
            s.spawn(move || {
                let mut buf = Vec::new();
                let res = stdout
                    .take((MAX_FRAME + 1) as u64)
                    .read_to_end(&mut buf)
                    .map(|_| buf);
                let _ = tx.send(res);
            });

            let deadline = Instant::now() + self.timeout;
            let mut status = None;
            let mut reply = None;

            loop {
                if reply.is_none() {
                    match rx.try_recv() {
                        Ok(Ok(buf)) if buf.len() <= MAX_FRAME => reply = Some(buf),
                        Ok(Ok(_)) | Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                            guard.kill_and_wait();
                            return Err(WorkerError::ExecutionFailed);
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }

                if status.is_none() {
                    match guard.try_wait() {
                        Ok(Some(s)) => status = Some(s),
                        Ok(None) => {}
                        Err(_) => {
                            guard.kill_and_wait();
                            return Err(WorkerError::ExecutionFailed);
                        }
                    }
                }

                if status.is_some() && reply.is_some() {
                    break;
                }

                if Instant::now() >= deadline {
                    guard.kill_and_wait();
                    return Err(WorkerError::ExecutionFailed);
                }

                if cancelled.load(Ordering::Acquire) {
                    guard.kill_and_wait();
                    return Err(WorkerError::Cancelled);
                }

                thread::sleep(Duration::from_millis(5));
            }

            if !status.is_some_and(|s| s.success()) {
                return Err(WorkerError::ExecutionFailed);
            }

            if !matches!(writer.join(), Ok(Ok(()))) {
                return Err(WorkerError::ExecutionFailed);
            }

            if cancelled.load(Ordering::Acquire) {
                return Err(WorkerError::Cancelled);
            }

            let buf = reply.ok_or(WorkerError::ExecutionFailed)?;
            WorkerReply::decode(&buf)
                .ok_or(WorkerError::ExecutionFailed)?
                .0
        })
    }
}

/// Proveedor de ejecución aislada por proceso, cancelable al cerrar o retirar.
#[derive(Clone)]
pub struct ProcessWorker {
    runner: ChildRunner,
    cancelled: Arc<AtomicBool>,
}

impl ProcessWorker {
    pub fn new(runner: ChildRunner) -> Self {
        Self {
            runner,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Provider for ProcessWorker {
    fn id(&self) -> u64 {
        4
    }

    fn stop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Executor for ProcessWorker {
    fn execute(&self, bytes: &[u8]) -> Result<i32, WorkerError> {
        self.runner.run_cancellable(bytes, &self.cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_stdio_valid_and_invalid() {
        let wasm =
            wat::parse_str(r#"(module (func (export "run") (result i32) i32.const 42))"#).unwrap();
        let mut out = Vec::new();
        serve_stdio(wasm.as_slice(), &mut out).unwrap();
        assert_eq!(WorkerReply::decode(&out), Some(WorkerReply(Ok(42))));

        out.clear();
        serve_stdio(&b"not-wasm"[..], &mut out).unwrap();
        assert_eq!(
            WorkerReply::decode(&out),
            Some(WorkerReply(Err(WorkerError::InvalidModule)))
        );
    }

    #[test]
    fn serve_stdio_oversized() {
        let mut source = io::repeat(0).take(u64::MAX);
        let mut out = Vec::new();
        serve_stdio(&mut source, &mut out).unwrap();
        assert_eq!(u64::MAX - source.limit(), (MAX_BYTES + 1) as u64);
        assert_eq!(
            WorkerReply::decode(&out),
            Some(WorkerReply(Err(WorkerError::InvalidModule)))
        );
    }
}
