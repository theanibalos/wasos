use super::*;
use wasos_protocol::SessionId;
use wasos_worker::{ProcessAbiManager, install_allow_all_seccomp_for_test, read_module};

fn wait_for_seccomp_mode(pid: u32, parent_filters: u32) -> String {
    let path = format!("/proc/{pid}/status");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let text = fs::read_to_string(&path).unwrap();
        if status_field(&text, "Seccomp:") == Some("2")
            && seccomp_filter_count(&text).is_some_and(|n| n > parent_filters)
        {
            return text;
        }
        if Instant::now() >= deadline {
            return text;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn verify_workers_increment(expected_parent_filters: u32) {
    let parent_status = fs::read_to_string("/proc/thread-self/status").unwrap();
    assert_eq!(
        seccomp_filter_count(&parent_status),
        Some(expected_parent_filters)
    );

    // 1) worker-process (--worker-child)
    let mut wchild = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
        .arg("--worker-child")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let wpid = wchild.id();
    let wstatus = wait_for_seccomp_mode(wpid, expected_parent_filters);
    verify_seccomp_inheritance(expected_parent_filters, &wstatus).unwrap();
    let answer = read_module(fs::File::open("tests/fixtures/answer.wasm").unwrap()).unwrap();
    wchild.stdin.take().unwrap().write_all(&answer).unwrap();
    let mut wout = Vec::new();
    std::io::Read::read_to_end(&mut wchild.stdout.take().unwrap(), &mut wout).unwrap();
    assert!(wchild.wait().unwrap().success());
    assert_eq!(
        wasos_protocol::WorkerReply::decode(&wout),
        Some(wasos_protocol::WorkerReply(Ok(42)))
    );

    // 2) abi_child (--abi-child) vía ProcessAbiManager
    let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
    let s = SessionId(70);
    let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
    let apid = mgr.child_pid(s, id).unwrap();
    let astatus = fs::read_to_string(format!("/proc/{apid}/status")).unwrap();
    verify_seccomp_inheritance(expected_parent_filters, &astatus).unwrap();
    let limits = fs::read_to_string(format!("/proc/{apid}/limits")).unwrap();
    assert_eq!(
        parse_limit(&limits, "Max cpu time"),
        Some((ABI_CPU_LIMIT_SECS, ABI_CPU_LIMIT_SECS))
    );
    assert_eq!(
        parse_limit(&limits, "Max address space"),
        Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
    );
    let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
    assert!(rep.presented.is_some());
    mgr.destroy(s, id).unwrap();
    assert!(live_children().is_empty());
}

#[test]
fn sandbox_filter_inheritance() {
    match env::var("WASOS_LX00_MODE").as_deref() {
        Ok("prefilter") => {
            let before =
                seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                    .unwrap();
            install_allow_all_seccomp_for_test().unwrap();
            let after =
                seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                    .unwrap();
            assert_eq!(after, before + 1);
            verify_workers_increment(after);
            return;
        }
        _ => {}
    }

    supervised("m32_lx00::sandbox_filter_inheritance", || {
        let base =
            seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap()).unwrap();
        verify_workers_increment(base);

        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "m32_lx00::sandbox_filter_inheritance",
                "--test-threads=1",
            ])
            .env("WASOS_IS01_CHILD", "1")
            .env("WASOS_LX00_MODE", "prefilter")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "status={}\nstdout={stdout}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        parse_libtest_exact_one("m32_lx00::sandbox_filter_inheritance", &stdout).unwrap();
        assert!(live_children().is_empty());
    });
}

#[test]
fn sandbox_missing_filter_rejected() {
    match env::var("WASOS_LX00_MODE").as_deref() {
        Ok("nofilter_wait") => {
            let mut buf = [0u8; 1];
            let _ = std::io::Read::read(&mut std::io::stdin().lock(), &mut buf);
            return;
        }
        Ok("prefilter_check") => {
            install_allow_all_seccomp_for_test().unwrap();
            let parent_filters =
                seccomp_filter_count(&fs::read_to_string("/proc/thread-self/status").unwrap())
                    .unwrap();
            assert!(parent_filters >= 1);

            let mut child = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "m32_lx00::sandbox_missing_filter_rejected",
                    "--test-threads=1",
                ])
                .env("WASOS_IS01_CHILD", "1")
                .env("WASOS_LX00_MODE", "nofilter_wait")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let cpid = child.id();
            let cstatus = fs::read_to_string(format!("/proc/{cpid}/status")).unwrap();
            assert_eq!(status_field(&cstatus, "Seccomp:"), Some("2"));
            assert_eq!(status_field(&cstatus, "NoNewPrivs:"), Some("1"));
            let err = verify_seccomp_inheritance(parent_filters, &cstatus).unwrap_err();
            assert!(err.contains("Seccomp_filters="), "error inesperado: {err}");

            drop(child.stdin.take());
            let child_out = child.wait_with_output().unwrap();
            let child_stdout = String::from_utf8_lossy(&child_out.stdout);
            assert!(
                child_out.status.success(),
                "status={}\nstdout={child_stdout}\nstderr={}",
                child_out.status,
                String::from_utf8_lossy(&child_out.stderr)
            );
            parse_libtest_exact_one("m32_lx00::sandbox_missing_filter_rejected", &child_stdout)
                .unwrap();
            assert!(live_children().is_empty());
            return;
        }
        _ => {}
    }

    supervised("m32_lx00::sandbox_missing_filter_rejected", || {
        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "m32_lx00::sandbox_missing_filter_rejected",
                "--test-threads=1",
            ])
            .env("WASOS_IS01_CHILD", "1")
            .env("WASOS_LX00_MODE", "prefilter_check")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "status={}\nstdout={stdout}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        parse_libtest_exact_one("m32_lx00::sandbox_missing_filter_rejected", &stdout).unwrap();
        assert!(live_children().is_empty());
    });
}
