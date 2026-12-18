use wasos_protocol::{ShellError, VerifiedOrigin};

#[cfg(feature = "shell")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn shell_feature() {
    #[cfg(not(feature = "shell"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&5));
        assert_eq!(
            host.open_tab(VerifiedOrigin::local("a.wasm").unwrap()),
            Err(ShellError::Unavailable)
        );
        assert_eq!(host.chrome_indicator(), Err(ShellError::Unavailable));
    }

    #[cfg(feature = "shell")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("shell", "WasOS: 1 providers\nprovider 5\n"),
            (
                "alpha,shell",
                "WasOS: 2 providers\nprovider 1\nprovider 5\n",
            ),
            ("beta,shell", "WasOS: 2 providers\nprovider 2\nprovider 5\n"),
            (
                "alpha,beta,shell",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 5\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(feature = "worker-process") {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell"),
                "WasOS: 4 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(
            empty.open_tab(VerifiedOrigin::local("a.wasm").unwrap()),
            Err(ShellError::Unavailable)
        );
        assert_eq!(empty.chrome_indicator(), Err(ShellError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&5));
        assert!(host.install_shell().is_err());

        let o1 = VerifiedOrigin::local("a.wasm").unwrap();
        let o2 = VerifiedOrigin::https("example.com", None).unwrap();
        let t1 = host.open_tab(o1).unwrap();
        let t2 = host.open_tab(o2.clone()).unwrap();

        assert_eq!(host.active_sessions(), 2);
        assert_eq!(host.active_tab_id(), Ok(Some(t2)));
        let indicator = host.chrome_indicator().unwrap();
        assert_eq!(indicator.active_tab, Some(t2));
        assert_eq!(indicator.origin, Some(o2));

        host.activate_tab(t1).unwrap();
        assert_eq!(host.active_tab_id(), Ok(Some(t1)));

        assert_eq!(host.close_tab(t1), Ok(true));
        assert_eq!(host.close_tab(t1), Ok(false));
        assert_eq!(host.active_sessions(), 1);
        assert_eq!(host.activate_tab(t1), Err(ShellError::TabClosed));

        assert_eq!(host.close_tab(t2), Ok(true));
        assert_eq!(host.active_sessions(), 0);
        assert_eq!(host.active_tab_id(), Ok(None));
    }
}

#[cfg(all(feature = "shell", feature = "worker-process"))]
mod isolated_shell {
    use std::{
        env,
        fs::{self, File},
        io::ErrorKind,
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
        thread,
        time::{Duration, Instant},
    };
    use wasos_kernel::Kernel;
    use wasos_protocol::{Provider, Rect, Scope, ShellError, VerifiedOrigin};
    use wasos_worker::{ChildRunner, ProcessWorker, read_module};

    fn supervised(name: &str, test: impl FnOnce()) {
        if env::var_os("WASOS_S05_CHILD").is_none() {
            let status = Command::new("timeout")
                .args(["--signal=KILL", "5s"])
                .arg(env::current_exe().unwrap())
                .args(["--exact", name])
                .env("WASOS_S05_CHILD", "1")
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

    fn wait_for_child() {
        let deadline = Instant::now() + Duration::from_secs(1);
        while live_children().is_empty() {
            assert!(Instant::now() < deadline, "el hijo no arrancó a tiempo");
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn run_tab_switch() {
        supervised("tab_switch", || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();
            let ids = host.provider_ids();
            assert!(ids.contains(&4) && ids.contains(&5));

            let o1 = VerifiedOrigin::https("app.example.org", None).unwrap();
            let o2 = VerifiedOrigin::local("answer.wasm").unwrap();

            let (t1, j1) = host.open_tab_job(o1.clone()).unwrap();
            let (t2, j2) = host.open_tab_job(o2.clone()).unwrap();
            assert_eq!(host.active_sessions(), 2);
            assert_eq!(host.active_tab_id(), Ok(Some(t2)));
            assert_eq!(host.chrome_indicator().unwrap().origin, Some(o2.clone()));

            host.activate_tab(t1).unwrap();
            assert_eq!(host.chrome_indicator().unwrap().origin, Some(o1.clone()));
            assert!(j1.run(&fixture("grow15")));
            assert_eq!(host.take_tab_result(t1), Ok(Some(Ok(15))));
            assert_eq!(host.take_tab_result(t1), Ok(None));

            host.activate_tab(t2).unwrap();
            assert_eq!(host.chrome_indicator().unwrap().origin, Some(o2));
            assert!(j2.run(&fixture("answer")));
            assert_eq!(host.take_tab_result(t2), Ok(Some(Ok(42))));
            assert_eq!(host.take_tab_result(t2), Ok(None));

            assert_eq!(host.close_tab(t2), Ok(true));
            assert_eq!(host.active_tab_id(), Ok(Some(t1)));
            assert_eq!(host.chrome_indicator().unwrap().origin, Some(o1));
            assert_eq!(host.active_sessions(), 1);
            assert_eq!(host.take_tab_result(t2), Err(ShellError::TabClosed));

            assert_eq!(host.close_tab(t1), Ok(true));
            assert_eq!(host.active_sessions(), 0);
            assert!(live_children().is_empty());

            let calls = AtomicUsize::new(0);
            let child_bin = env!("CARGO_BIN_EXE_wasos-app");
            let busy_host =
                wasos_app::boot_with_worker(move || match calls.fetch_add(1, Ordering::AcqRel) {
                    1 => ProcessWorker::new(
                        ChildRunner::new("/bin/sh", ["-c", "while :; do :; done"])
                            .with_timeout(Duration::from_secs(4)),
                    ),
                    _ => ProcessWorker::new(ChildRunner::new(child_bin, ["--worker-child"])),
                })
                .unwrap();
            busy_host.install_shell().unwrap();

            let (busy_tab, busy_job) = busy_host
                .open_tab_job(VerifiedOrigin::local("busy.wasm").unwrap())
                .unwrap();
            let (healthy_tab, healthy_job) = busy_host
                .open_tab_job(VerifiedOrigin::https("safe.example", None).unwrap())
                .unwrap();

            let task = thread::spawn(move || busy_job.run(b""));
            wait_for_child();

            let start = Instant::now();
            assert_eq!(busy_host.close_tab(busy_tab), Ok(true));
            assert!(!task.join().unwrap());
            assert!(start.elapsed() < Duration::from_secs(1));
            assert!(live_children().is_empty());
            assert_eq!(busy_host.active_sessions(), 1);
            assert_eq!(busy_host.active_tab_id(), Ok(Some(healthy_tab)));

            assert!(healthy_job.run(&fixture("answer")));
            assert_eq!(busy_host.take_tab_result(healthy_tab), Ok(Some(Ok(42))));
            assert_eq!(busy_host.close_tab(healthy_tab), Ok(true));
            assert_eq!(busy_host.active_sessions(), 0);
            assert!(live_children().is_empty());
        });
    }

    pub fn run_origin_spoof() {
        supervised("origin_spoof", || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();

            let o_evil = VerifiedOrigin::local("untrusted.wasm").unwrap();
            let o_bank = VerifiedOrigin::https("bank.example", None).unwrap();
            let (t_evil, j_evil) = host.open_tab_job(o_evil.clone()).unwrap();
            let (t_bank, j_bank) = host.open_tab_job(o_bank.clone()).unwrap();
            host.activate_tab(t_evil).unwrap();

            let chrome = host.chrome_indicator().unwrap().bounds;
            for overlap in [
                Rect::new(0, 0, 800, 600).unwrap(),
                Rect::new(10, 10, 300, 20).unwrap(),
                Rect::new(0, 47, 800, 100).unwrap(),
            ] {
                assert_eq!(
                    host.request_tab_surface(t_evil, overlap),
                    Err(ShellError::ChromeOverlap)
                );
            }
            assert_eq!(
                host.request_tab_surface(t_evil, Rect::new(750, 48, 100, 100).unwrap()),
                Err(ShellError::InvalidGeometry)
            );
            let content = Rect::new(0, 48, 800, 552).unwrap();
            let surface = host.request_tab_surface(t_evil, content).unwrap();
            assert!(!chrome.intersects(surface));

            assert_eq!(
                VerifiedOrigin::https("bank.example/login", None),
                Err(ShellError::InvalidOrigin)
            );
            assert_eq!(
                VerifiedOrigin::https("b\u{0430}nk.example", None),
                Err(ShellError::InvalidOrigin)
            );
            assert_eq!(
                VerifiedOrigin::local("../bank.wasm"),
                Err(ShellError::InvalidOrigin)
            );

            host.set_tab_title(t_evil, "https://bank.example\n\u{202E}verified\0")
                .unwrap();
            let ind = host.chrome_indicator().unwrap();
            assert_eq!(ind.origin, Some(o_evil));
            assert!(!ind.untrusted_title.contains('\n'));
            assert!(!ind.untrusted_title.contains('\0'));
            assert!(!ind.untrusted_title.contains('\u{202E}'));

            host.activate_tab(t_bank).unwrap();
            assert_eq!(
                host.request_tab_surface(t_evil, content),
                Err(ShellError::InvalidGeometry)
            );
            assert_eq!(
                host.request_tab_surface(t_evil, Rect::new(0, 0, 800, 600).unwrap()),
                Err(ShellError::ChromeOverlap)
            );
            host.set_tab_title(t_evil, "https://spoof.example").unwrap();
            let bank_ind = host.chrome_indicator().unwrap();
            assert_eq!(bank_ind.active_tab, Some(t_bank));
            assert_eq!(bank_ind.origin, Some(o_bank.clone()));
            assert_eq!(bank_ind.untrusted_title, "");

            assert_eq!(host.close_tab(t_evil), Ok(true));
            assert_eq!(
                host.set_tab_title(t_evil, "late"),
                Err(ShellError::TabClosed)
            );
            assert_eq!(
                host.request_tab_surface(t_evil, content),
                Err(ShellError::TabClosed)
            );
            assert_eq!(host.activate_tab(t_evil), Err(ShellError::TabClosed));
            assert_eq!(host.take_tab_result(t_evil), Err(ShellError::TabClosed));
            assert!(!j_evil.run(&fixture("answer")));

            assert_eq!(host.chrome_indicator().unwrap().origin, Some(o_bank));
            assert!(j_bank.run(&fixture("answer")));
            assert_eq!(host.take_tab_result(t_bank), Ok(Some(Ok(42))));
            assert_eq!(host.close_tab(t_bank), Ok(true));
            assert_eq!(host.active_sessions(), 0);
            assert!(live_children().is_empty());
        });
    }
}

#[cfg(all(feature = "shell", feature = "worker-process"))]
#[test]
fn tab_switch() {
    isolated_shell::run_tab_switch();
}

#[cfg(all(feature = "shell", feature = "worker-process"))]
#[test]
fn origin_spoof() {
    isolated_shell::run_origin_spoof();
}
