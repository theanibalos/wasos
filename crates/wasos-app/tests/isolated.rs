#![cfg(feature = "worker-process")]

use std::{
    env,
    fs::{self, File},
    io::ErrorKind,
    net::TcpStream,
    path::Path,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};
use wasos_app::{Host, boot, boot_with_worker};
use wasos_kernel::Kernel;
use wasos_protocol::{Provider, Scope, WorkerError};
use wasos_worker::{ChildRunner, ProcessWorker, ValidatedModule, apply_sandbox, read_module};

fn supervised(name: &str, test: impl FnOnce()) {
    if env::var_os("WASOS_I05_CHILD").is_none() {
        let status = Command::new("timeout")
            .args(["--signal=KILL", "5s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name])
            .env("WASOS_I05_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }

    struct Witness;
    impl Provider for Witness {
        fn id(&self) -> u64 {
            1
        }
    }
    let mut kernel = Kernel::default();
    kernel.register(Witness).unwrap();
    let mut port = kernel.open_session().unwrap();
    let scope = Scope {
        provider: 1,
        operation: 1,
        resource: 1,
    };
    let mut token = || {
        kernel
            .grant(&mut port, scope, Duration::from_secs(1))
            .unwrap()
            .0
    };
    let before = token();
    test();
    assert_eq!(token(), before + 1, "el host concedió permisos");
}

fn live_children() -> Vec<u32> {
    let mut children = Vec::new();
    for entry in fs::read_dir("/proc/self/task").unwrap() {
        let path = entry.unwrap().path().join("children");
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => panic!("{err}"),
        };
        for pid in text.split_whitespace() {
            children.push(pid.parse().unwrap());
        }
    }
    children
}

fn fixture(name: &str) -> Vec<u8> {
    read_module(File::open(format!("tests/fixtures/{name}.wasm")).unwrap()).unwrap()
}

#[test]
fn isolated_worker() {
    supervised("isolated_worker", || {
        assert!(live_children().is_empty());
        let host = boot().unwrap();
        assert!(host.provider_ids().contains(&4));

        let healthy = fixture("answer");
        assert_eq!(host.execute(&healthy), Ok(42));
        assert!(live_children().is_empty());

        let reject = |bytes: &[u8], reason| {
            assert_eq!(host.execute(bytes), Err(reason));
            assert!(live_children().is_empty());
            assert_eq!(host.execute(&healthy), Ok(42));
            assert!(live_children().is_empty());
        };

        reject(&fixture("loop"), WorkerError::OutOfFuel);

        assert_eq!(host.execute(&fixture("grow15")), Ok(15));
        assert!(live_children().is_empty());
        reject(&fixture("grow16"), WorkerError::ExecutionFailed);

        let import = fixture("import");
        let error = ValidatedModule::read(import.as_slice()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "import prohibido: wasi_snapshot_preview1.fd_write"
        );
        reject(&import, WorkerError::InvalidModule);

        let oversized = vec![0u8; (1 << 20) + 1];
        reject(&oversized, WorkerError::InvalidModule);
    });
}

#[test]
fn worker_crash() {
    if env::var_os("WASOS_I05_IO_PROBE").is_some() {
        apply_sandbox().unwrap();
        assert_eq!(
            File::open("/etc/hosts").unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            File::create("/tmp/wasos-i05-escape").unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            TcpStream::connect("127.0.0.1:80").unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            Command::new("/bin/true").spawn().unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        std::process::exit(0);
    }

    supervised("worker_crash", || {
        assert!(live_children().is_empty());
        let answer = fixture("answer");
        let import = fixture("import");
        let calls = AtomicUsize::new(0);
        let child_bin = env!("CARGO_BIN_EXE_wasos-app");

        let host: Host = boot_with_worker(move || match calls.fetch_add(1, Ordering::AcqRel) {
            1 => ProcessWorker::new(ChildRunner::new(
                "/bin/sh",
                [
                    "-c",
                    r"printf '\001\000\000\004\000\000\000\052'; kill -9 $$",
                ],
            )),
            2 => ProcessWorker::new(ChildRunner::new("/bin/sh", ["-c", "kill -11 $$"])),
            _ => ProcessWorker::new(ChildRunner::new(child_bin, ["--worker-child"])),
        })
        .unwrap();

        let (kill_sess, kill_job) = host.open().unwrap();
        let (segv_sess, segv_job) = host.open().unwrap();
        let (io_wasm_sess, io_wasm_job) = host.open().unwrap();
        let (healthy_sess, healthy_job) = host.open().unwrap();

        thread::scope(|s| {
            let t_kill = s.spawn(|| kill_job.run(&answer));
            let t_segv = s.spawn(|| segv_job.run(&answer));
            let t_io_wasm = s.spawn(|| io_wasm_job.run(&import));
            let t_io_probe = s.spawn(|| {
                Command::new(env::current_exe().unwrap())
                    .args(["--exact", "worker_crash", "--test-threads=1"])
                    .env("WASOS_I05_IO_PROBE", "1")
                    .output()
                    .unwrap()
            });
            let t_healthy = s.spawn(|| healthy_job.run(&answer));

            assert!(t_kill.join().unwrap());
            assert!(t_segv.join().unwrap());
            assert!(t_io_wasm.join().unwrap());
            let io_probe = t_io_probe.join().unwrap();
            assert!(
                io_probe.status.success(),
                "io_probe falló ({}): {}",
                io_probe.status,
                String::from_utf8_lossy(&io_probe.stderr)
            );
            assert!(t_healthy.join().unwrap());
        });

        assert_eq!(
            kill_sess.take_result(),
            Some(Err(WorkerError::ExecutionFailed))
        );
        assert_eq!(kill_sess.take_result(), None);
        assert_eq!(
            segv_sess.take_result(),
            Some(Err(WorkerError::ExecutionFailed))
        );
        assert_eq!(
            io_wasm_sess.take_result(),
            Some(Err(WorkerError::InvalidModule))
        );
        assert!(!Path::new("/tmp/wasos-i05-escape").exists());
        assert_eq!(healthy_sess.take_result(), Some(Ok(42)));
        assert_eq!(healthy_sess.take_result(), None);

        drop((kill_sess, segv_sess, io_wasm_sess, healthy_sess));
        assert!(live_children().is_empty());

        assert_eq!(host.execute(&fixture("grow15")), Ok(15));
        assert_eq!(host.execute(&answer), Ok(42));
        assert!(live_children().is_empty());
    });
}
