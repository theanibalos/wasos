#![cfg(feature = "worker-local")]

use std::{env, fs::File, process::Command, time::Duration};
use wasos_app::Host;
use wasos_kernel::Kernel;
use wasos_protocol::{Provider, Scope, WorkerError};
use wasos_worker::{ValidatedModule, read_module};

fn supervised(name: &str, test: impl FnOnce(&Host)) {
    if env::var_os("WASOS_W09_CHILD").is_none() {
        let status = Command::new("timeout")
            .args(["--signal=KILL", "5s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name])
            .env("WASOS_W09_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }

    // El contador de tokens es global al proceso. Dos concesiones consecutivas
    // en un núcleo testigo detectan incluso permisos revocados al cerrar.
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
    test(&wasos_app::boot().unwrap());
    assert_eq!(token(), before + 1, "el host concedió permisos");
}

fn fixture(name: &str) -> Vec<u8> {
    read_module(File::open(format!("tests/fixtures/{name}.wasm")).unwrap()).unwrap()
}

#[test]
fn local_wasm() {
    supervised("local_wasm", |host| {
        assert_eq!(host.execute(&fixture("answer")), Ok(42));
    });
}

#[test]
fn worker_limits() {
    supervised("worker_limits", |host| {
        let healthy = fixture("answer");
        let reject = |bytes: &[u8], reason| {
            assert_eq!(host.execute(bytes), Err(reason));
            assert_eq!(host.execute(&healthy), Ok(42));
        };
        reject(&fixture("loop"), WorkerError::OutOfFuel);

        // Mismo memory.grow de una página, desde 15 y desde 16.
        assert_eq!(host.execute(&fixture("grow15")), Ok(15));
        reject(&fixture("grow16"), WorkerError::ExecutionFailed);

        let import = fixture("import");
        let error = ValidatedModule::read(import.as_slice()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "import prohibido: wasi_snapshot_preview1.fd_write"
        );
        reject(&import, WorkerError::InvalidModule);
    });
}
