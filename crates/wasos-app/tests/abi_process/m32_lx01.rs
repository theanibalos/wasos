use super::*;
use wasos_protocol::SessionId;
use wasos_worker::{ProcessAbiManager, validate_status_no_capabilities};

#[test]
fn child_linux_hardening_state() {
    supervised("m32_lx01::child_linux_hardening_state", || {
        assert!(live_children().is_empty());
        let parent_filters =
            seccomp_filter_count(&fs::read_to_string("/proc/self/status").unwrap()).unwrap();
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
        let s = SessionId(71);
        let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
        let pid = mgr.child_pid(s, id).unwrap();

        let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        verify_seccomp_inheritance(parent_filters, &status).unwrap();
        validate_status_no_capabilities(&status).unwrap();

        let limits = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
        assert_eq!(
            parse_limit(&limits, "Max cpu time"),
            Some((ABI_CPU_LIMIT_SECS, ABI_CPU_LIMIT_SECS))
        );
        assert_eq!(
            parse_limit(&limits, "Max address space"),
            Some((AS_LIMIT_BYTES, AS_LIMIT_BYTES))
        );
        assert_eq!(parse_limit(&limits, "Max file size"), Some((0, 0)));
        assert_eq!(parse_limit(&limits, "Max core file size"), Some((0, 0)));
        let (nofile_soft, nofile_hard) = parse_limit(&limits, "Max open files").unwrap();
        assert!(nofile_soft > 0 && nofile_soft <= 16 && nofile_hard <= 16);

        // Solo 0, 1, 2 (o memfd sellados 3, 4 en FB02+).
        let mut fds: Vec<i32> = fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_str().unwrap().parse().unwrap())
            .collect();
        fds.sort_unstable();
        assert!(
            fds == vec![0, 1, 2] || fds == vec![0, 1, 2, 3, 4],
            "fds inesperados en el hijo: {fds:?}"
        );

        let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
        assert!(rep.presented.is_some());
        mgr.destroy(s, id).unwrap();
        assert!(live_children().is_empty());
    });
}

#[test]
fn child_inherited_authority_attack() {
    supervised("m32_lx01::child_inherited_authority_attack", || {
        let bin = env!("CARGO_BIN_EXE_wasos-app");
        for flag in ["--abi-child", "--worker-child"] {
            let output = Command::new("/bin/sh")
                .args(["-c", r#"exec "$1" "$2" 7</dev/null"#, "--", bin, flag])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
                .unwrap();
            assert!(
                !output.status.success(),
                "{flag} aceptó descriptor heredado fd 7"
            );
            assert!(
                output.stdout.is_empty(),
                "{flag} emitió salida pese a descriptor heredado"
            );
        }

        // Simular máscara residual de capacidades.
        let clean = "CapInh:\t0000000000000000\nCapPrm:\t0000000000000000\nCapEff:\t0000000000000000\nCapAmb:\t0000000000000000\n";
        validate_status_no_capabilities(clean).unwrap();
        for field in ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"] {
            let dirty = clean.replace(
                &format!("{field}\t0000000000000000"),
                &format!("{field}\t0000000000000001"),
            );
            assert!(
                validate_status_no_capabilities(&dirty).is_err(),
                "no rechazó privilegio residual en {field}"
            );
        }
        assert!(live_children().is_empty());
    });
}
