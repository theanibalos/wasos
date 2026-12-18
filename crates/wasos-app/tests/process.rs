#![cfg(feature = "worker-local")]

use std::{
    env,
    fs::{self, File},
    process::Command,
    time::Duration,
};
use wasos_protocol::WorkerError;
use wasos_worker::{ChildRunner, read_module};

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
        let text = fs::read_to_string(path).unwrap();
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
