#![cfg(any(feature = "worker-local", feature = "worker-process"))]

use std::{
    env,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    net::{TcpStream, UdpSocket},
    os::unix::process::ExitStatusExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use wasos_protocol::{WorkerError, WorkerReply};
#[cfg(feature = "worker-process")]
use wasos_worker::ProcessWorker;
use wasos_worker::{AS_LIMIT_BYTES, CPU_LIMIT_SECS, ChildRunner, apply_sandbox, read_module};

fn supervised(name: &str, test: impl FnOnce()) {
    if env::var_os("WASOS_I02_CHILD").is_none() {
        let status = Command::new("timeout")
            .args(["--signal=KILL", "5s"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name])
            .env("WASOS_I02_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    test();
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
fn child_run() {
    supervised("child_run", || {
        assert!(live_children().is_empty());
        let runner = ChildRunner::new(env!("CARGO_BIN_EXE_wasos-app"), ["--worker-child"]);

        let cases = [
            (fixture("answer"), Ok(42)),
            (fixture("grow15"), Ok(15)),
            (fixture("loop"), Err(WorkerError::OutOfFuel)),
            (fixture("grow16"), Err(WorkerError::ExecutionFailed)),
            (fixture("import"), Err(WorkerError::InvalidModule)),
            (b"not-wasm".to_vec(), Err(WorkerError::InvalidModule)),
            (vec![0u8; (1 << 20) + 1], Err(WorkerError::InvalidModule)),
            (fixture("answer"), Ok(42)),
        ];
        for (input, expected) in cases {
            assert_eq!(runner.run(&input), expected);
            assert!(live_children().is_empty());
        }

        let env_check = ChildRunner::new(
            "/bin/sh",
            [
                "-c",
                r#"test -z "$HOME$CARGO$WASOS_I02_CHILD" && printf '\001\000\000\004\000\000\000\052'"#,
            ],
        );
        assert_eq!(env_check.run(b""), Ok(42));
        assert!(live_children().is_empty());

        let extra_arg = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .args(["--worker-child", "/etc/passwd"])
            .output()
            .unwrap();
        assert!(!extra_arg.status.success());
        assert!(live_children().is_empty());
    });
}

#[test]
fn child_failure() {
    supervised("child_failure", || {
        assert!(live_children().is_empty());
        let answer = fixture("answer");
        let large = vec![0u8; 256 * 1024];

        let scripts: [(&str, &[u8]); 13] = [
            ("exit 0", &answer),
            (r"printf '\001\000\000'", &answer),
            (r"printf '\001\000\000\004\000\000'", &answer),
            (r"printf '\002\000\000\004\000\000\000\052'", &answer),
            (r"printf '\001\006\000\000'", &answer),
            (r"printf '\001\000\000\004\000\000\000\052\000'", &answer),
            (
                r"printf '\001\000\000\004\000\000\000\052\001\000\000\004\000\000\000\052'",
                &answer,
            ),
            (
                "s=0123456789abcdef; s=$s$s$s$s$s$s$s$s; while printf '%s' \"$s\"; do :; done",
                &answer,
            ),
            (
                r"printf '\001\000\000\004\000\000\000\052'; exit 7",
                &answer,
            ),
            (
                r"printf '\001\000\000\004\000\000\000\052'; kill -9 $$",
                &answer,
            ),
            ("kill -9 $$", &answer),
            ("while :; do :; done", &large),
            (
                r"printf '\001\000\000\004\000\000\000\052'; while :; do :; done",
                &answer,
            ),
        ];

        for (script, input) in scripts {
            let runner = ChildRunner::new("/bin/sh", ["-c", script])
                .with_timeout(Duration::from_millis(250));
            assert_eq!(
                runner.run(input),
                Err(WorkerError::ExecutionFailed),
                "script no rechazado: {script}"
            );
            assert!(live_children().is_empty(), "quedó hijo vivo tras: {script}");
        }

        let healthy = ChildRunner::new(env!("CARGO_BIN_EXE_wasos-app"), ["--worker-child"]);
        assert_eq!(healthy.run(&answer), Ok(42));
        assert!(live_children().is_empty());
    });
}

fn status_field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(key).map(str::trim))
}

fn seccomp_filter_count(status: &str) -> Option<u32> {
    status_field(status, "Seccomp_filters:")?.parse().ok()
}

fn verify_seccomp_inheritance(parent_filters: u32, child_status: &str) -> Result<(), String> {
    if status_field(child_status, "NoNewPrivs:") != Some("1") {
        return Err("NoNewPrivs != 1".to_owned());
    }
    if status_field(child_status, "Seccomp:") != Some("2") {
        return Err("Seccomp != 2".to_owned());
    }
    let child_filters = seccomp_filter_count(child_status)
        .ok_or_else(|| "falta Seccomp_filters en /proc/<pid>/status".to_owned())?;
    let expected = parent_filters + 1;
    if child_filters != expected {
        return Err(format!(
            "Seccomp_filters={child_filters}, esperaba {expected} (padre={parent_filters})"
        ));
    }
    Ok(())
}

fn parse_limit(limits: &str, label: &str) -> Option<(u64, u64)> {
    let rest = limits.lines().find_map(|line| line.strip_prefix(label))?;
    let mut parts = rest.split_whitespace();
    let soft = parts.next()?.parse().ok()?;
    let hard = parts.next()?.parse().ok()?;
    Some((soft, hard))
}

#[test]
fn child_budget() {
    supervised("child_budget", || {
        assert!(live_children().is_empty());

        let mut child = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .arg("--worker-child")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let pid = child.id();
        let status_path = format!("/proc/{pid}/status");
        let limits_path = format!("/proc/{pid}/limits");

        let parent_status = fs::read_to_string("/proc/self/status").unwrap();
        let parent_filters = seccomp_filter_count(&parent_status).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let status_text = loop {
            let text = fs::read_to_string(&status_path).unwrap();
            if status_field(&text, "Seccomp:") == Some("2")
                && seccomp_filter_count(&text).is_some_and(|n| n > parent_filters)
            {
                break text;
            }
            assert!(
                Instant::now() < deadline,
                "el hijo no activó seccomp antes de leer stdin:\n{text}"
            );
            thread::sleep(Duration::from_millis(5));
        };

        verify_seccomp_inheritance(parent_filters, &status_text).unwrap();

        let limits_text = fs::read_to_string(&limits_path).unwrap();
        assert_eq!(
            parse_limit(&limits_text, "Max cpu time"),
            Some((CPU_LIMIT_SECS, CPU_LIMIT_SECS))
        );
        assert_eq!(
            parse_limit(&limits_text, "Max address space"),
            Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
        );
        assert_eq!(parse_limit(&limits_text, "Max file size"), Some((0, 0)));
        assert_eq!(
            parse_limit(&limits_text, "Max core file size"),
            Some((0, 0))
        );
        let (nofile_soft, nofile_hard) = parse_limit(&limits_text, "Max open files").unwrap();
        assert!(nofile_soft > 0 && nofile_soft <= 16 && nofile_hard <= 16);

        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(&fixture("grow15")).unwrap();
        drop(stdin);

        let mut out = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
        let exit = child.wait().unwrap();
        assert!(exit.success(), "{exit}");
        assert_eq!(WorkerReply::decode(&out), Some(WorkerReply(Ok(15))));
        assert!(live_children().is_empty());

        let runner = ChildRunner::new(env!("CARGO_BIN_EXE_wasos-app"), ["--worker-child"]);
        let cases = [
            ("answer", Ok(42)),
            ("grow15", Ok(15)),
            ("loop", Err(WorkerError::OutOfFuel)),
            ("grow16", Err(WorkerError::ExecutionFailed)),
            ("import", Err(WorkerError::InvalidModule)),
        ];
        for (name, expected) in cases {
            assert_eq!(runner.run(&fixture(name)), expected, "fixture {name}");
            assert!(live_children().is_empty());
        }
    });
}

#[test]
fn child_denied() {
    match env::var("WASOS_I03_MODE").as_deref() {
        Ok("probe") => {
            apply_sandbox().unwrap();

            assert_eq!(
                File::open("/etc/hosts").unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
            assert_eq!(
                File::create("/tmp/wasos-i03-denied").unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
            assert_eq!(
                fs::read_dir("/").unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );

            assert_eq!(
                TcpStream::connect("127.0.0.1:80").unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
            assert_eq!(
                UdpSocket::bind("127.0.0.1:0").unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );

            assert_eq!(
                Command::new("/bin/true").spawn().unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
            assert_eq!(
                thread::Builder::new().spawn(|| {}).unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );

            let mut big = Vec::<u8>::new();
            assert!(big.try_reserve_exact(AS_LIMIT_BYTES as usize).is_err());

            std::process::exit(0);
        }
        Ok("cpu_burn") => {
            apply_sandbox().unwrap();
            let mut x: u64 = 0;
            loop {
                x = std::hint::black_box(x.wrapping_add(1));
            }
        }
        _ => {}
    }

    supervised("child_denied", || {
        assert!(live_children().is_empty());

        let probe = Command::new(env::current_exe().unwrap())
            .args(["--exact", "child_denied", "--test-threads=1"])
            .env("WASOS_I03_MODE", "probe")
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "probe falló ({}): {}",
            probe.status,
            String::from_utf8_lossy(&probe.stderr)
        );
        assert!(live_children().is_empty());

        let mut burn = Command::new(env::current_exe().unwrap())
            .args(["--exact", "child_denied", "--test-threads=1"])
            .env("WASOS_I03_MODE", "cpu_burn")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let deadline = Instant::now() + Duration::from_millis(4200);
        let status = loop {
            if let Some(status) = burn.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = burn.kill();
                let _ = burn.wait();
                panic!("cpu_burn no terminó por RLIMIT_CPU dentro de 4,2 s");
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert!(!status.success());
        assert!(
            matches!(status.signal(), Some(24) | Some(9)),
            "señal inesperada: {status}"
        );
        assert!(live_children().is_empty());

        let healthy = ChildRunner::new(env!("CARGO_BIN_EXE_wasos-app"), ["--worker-child"]);
        assert_eq!(healthy.run(&fixture("answer")), Ok(42));
        assert!(live_children().is_empty());
    });
}

#[cfg(feature = "worker-process")]
fn boot_output(features: &str) -> String {
    let output = Command::new(env!("CARGO"))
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

#[cfg(feature = "worker-process")]
fn wait_for_child() {
    let deadline = Instant::now() + Duration::from_secs(1);
    while live_children().is_empty() {
        assert!(Instant::now() < deadline, "el hijo no arrancó a tiempo");
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(feature = "worker-process")]
#[test]
fn process_session() {
    if env::var_os("WASOS_I02_CHILD").is_none() {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("worker-process", "WasOS: 1 providers\nprovider 4\n"),
            (
                "alpha,worker-process",
                "WasOS: 2 providers\nprovider 1\nprovider 4\n",
            ),
            (
                "beta,worker-process",
                "WasOS: 2 providers\nprovider 2\nprovider 4\n",
            ),
            (
                "alpha,beta,worker-process",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 4\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
    }

    supervised("process_session", || {
        assert!(live_children().is_empty());
        assert_eq!(
            wasos_app::Host::default().execute(&fixture("answer")),
            Err(WorkerError::Unavailable)
        );
        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&4));

        let (session, job) = host.open().unwrap();
        assert!(job.run(&fixture("answer")));
        assert_eq!(session.take_result(), Some(Ok(42)));
        assert_eq!(session.take_result(), None);
        drop(session);
        assert!(live_children().is_empty());
    });
}

#[cfg(feature = "worker-process")]
#[test]
fn process_close() {
    supervised("process_close", || {
        assert!(live_children().is_empty());
        let blocking = || {
            ProcessWorker::new(
                ChildRunner::new("/bin/sh", ["-c", "while :; do :; done"])
                    .with_timeout(Duration::from_secs(4)),
            )
        };
        let host = wasos_app::boot_with_worker(blocking).unwrap();

        let (old, pending) = host.open().unwrap();
        let old_id = old.id();
        let task = thread::spawn(move || pending.run(b""));
        wait_for_child();

        let start = Instant::now();
        drop(old);
        assert!(!task.join().unwrap());
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(live_children().is_empty());

        let (fresh, _) = host.open().unwrap();
        assert_ne!(fresh.id(), old_id);
        assert_eq!(fresh.take_result(), None);
        drop(fresh);

        assert!(host.remove_worker());
        assert!(!host.remove_worker());
        assert_eq!(
            host.execute(&fixture("answer")),
            Err(WorkerError::Unavailable)
        );

        host.install_worker(blocking).unwrap();
        assert!(host.install_process().is_err());
        let (active, pending_rm) = host.open().unwrap();
        let task_rm = thread::spawn(move || pending_rm.run(b""));
        wait_for_child();

        let start = Instant::now();
        assert!(host.remove_worker());
        assert!(!host.provider_ids().contains(&4));
        assert!(!task_rm.join().unwrap());
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(live_children().is_empty());
        assert_eq!(active.take_result(), None);
        assert_eq!(
            host.execute(&fixture("answer")),
            Err(WorkerError::Unavailable)
        );
        drop(active);

        host.install_process().unwrap();
        assert!(host.provider_ids().contains(&4));

        let (s1, j1) = host.open().unwrap();
        let (s2, j2) = host.open().unwrap();
        drop(s1);
        assert!(!j1.run(&fixture("answer")));
        assert!(j2.run(&fixture("answer")));
        assert_eq!(s2.take_result(), Some(Ok(42)));
        assert_eq!(s2.take_result(), None);
        drop(s2);

        assert_eq!(host.execute(&fixture("grow15")), Ok(15));
        assert!(live_children().is_empty());
    });
}
