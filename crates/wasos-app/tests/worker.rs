use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use wasos_app::boot_with_worker;
use wasos_protocol::{Executor, Provider, WorkerError};

#[derive(Clone, Default)]
struct Probe(Arc<State>);

#[derive(Default)]
struct State {
    stopped: std::sync::atomic::AtomicBool,
    gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl Provider for Probe {
    fn id(&self) -> u64 {
        3
    }
    fn stop(&mut self) {
        self.0
            .stopped
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

impl Executor for Probe {
    fn execute(&self, bytes: &[u8]) -> Result<i32, WorkerError> {
        let gate = self.0.gate.lock().unwrap().take();
        if let Some((started, resume)) = gate {
            started.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        // Simular un proveedor que devuelve éxito incluso tras cancelar.
        Ok(bytes[0].into())
    }
}

#[test]
fn worker_session() {
    let watch = std::rc::Rc::new(std::cell::RefCell::new(std::sync::Weak::new()));
    let track = watch.clone();
    let host = boot_with_worker(move || {
        let probe = Probe::default();
        *track.borrow_mut() = Arc::downgrade(&probe.0);
        probe
    })
    .unwrap();
    let (session, job) = host.open().unwrap();
    assert!(job.run(&[42]));
    assert_eq!(session.take_result(), Some(Ok(42)));
    assert_eq!(session.take_result(), None);
    assert!(watch.borrow().upgrade().is_some());
    drop(session);
    assert!(watch.borrow().upgrade().is_none());
}

fn gated_host() -> (wasos_app::Host, Probe, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (started, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let blocked = Probe::default();
    let target = blocked.clone();
    let host = boot_with_worker(move || {
        if target.0.gate.lock().unwrap().is_some() {
            target.clone()
        } else {
            Probe::default()
        }
    })
    .unwrap();
    *blocked.0.gate.lock().unwrap() = Some((started, wait));
    (host, blocked, ready, resume)
}

#[test]
fn worker_closed() {
    let (host, blocked, ready, resume) = gated_host();
    let (old, pending) = host.open().unwrap();
    let old_id = old.id();
    let task = std::thread::spawn(move || pending.run(&[99]));
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let (other, healthy) = host.open().unwrap();
    drop(old);
    assert!(blocked.0.stopped.load(std::sync::atomic::Ordering::Acquire));
    let (fresh, replacement) = host.open().unwrap();
    assert_ne!(fresh.id(), old_id);
    assert!(healthy.run(&[7]));
    assert_eq!(other.take_result(), Some(Ok(7)));
    resume.send(()).unwrap();
    assert!(!task.join().unwrap());
    assert_eq!(fresh.take_result(), None);
    assert!(replacement.run(&[42]));
    assert_eq!(fresh.take_result(), Some(Ok(42)));
}

#[cfg(feature = "worker-local")]
#[test]
fn local_sessions() {
    use std::{env, process::Command};
    if env::var_os("WASOS_LOCAL_SESSIONS_CHILD").is_none() {
        let status = Command::new("timeout")
            .args(["--signal=KILL", "5s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", "local_sessions"])
            .env("WASOS_LOCAL_SESSIONS_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    // (module (func (export "run") (result i32) i32.const 42))
    let wasm = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x03\x02\x01\0\x07\x07\x01\x03run\0\0\x0a\x06\x01\x04\0\x41\x2a\x0b";
    let host = wasos_app::boot().unwrap();
    let (old, pending) = host.open().unwrap();
    let (other, healthy) = host.open().unwrap();
    drop(old);
    assert!(!pending.run(wasm));
    assert!(healthy.run(wasm));
    assert_eq!(other.take_result(), Some(Ok(42)));
    assert_eq!(other.take_result(), None);
    drop(other);
    assert!(host.remove_worker());
    assert_eq!(host.execute(wasm), Err(WorkerError::Unavailable));
    host.install_local().unwrap();
    assert_eq!(host.execute(wasm), Ok(42));
}

#[test]
fn worker_restart() {
    let (host, blocked, ready, resume) = gated_host();
    let (old, pending) = host.open().unwrap();
    let task = std::thread::spawn(move || pending.run(&[99]));
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let (queued, job) = host.open().unwrap();
    assert!(job.run(&[88]));
    assert!(host.install_worker(Probe::default).is_err());
    let before = host.provider_ids();
    assert!(host.remove_worker());
    assert!(!host.remove_worker());
    assert!(!host.provider_ids().contains(&3));
    assert!(blocked.0.stopped.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(host.execute(&[0]), Err(WorkerError::Unavailable));

    host.install_worker(Probe::default).unwrap();
    assert_eq!(host.provider_ids(), before);
    let (fresh, replacement) = host.open().unwrap();
    assert_ne!(old.id(), fresh.id());
    resume.send(()).unwrap();
    assert!(!task.join().unwrap());
    assert_eq!(old.take_result(), None);
    assert_eq!(queued.take_result(), None);
    drop((old, queued));
    assert!(replacement.run(&[42]));
    assert_eq!(fresh.take_result(), Some(Ok(42)));
}
