use super::*;
use wasos_protocol::SessionId;
use wasos_worker::ProcessAbiManager;

fn read_proc_cpu_ticks(pid: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rparen = text.rfind(')').unwrap();
    let fields: Vec<&str> = text[rparen + 2..].split_whitespace().collect();
    // utime = field 14 (index 11 after ')'), stime = field 15 (index 12 after ')')
    let utime: u64 = fields[11].parse().unwrap();
    let stime: u64 = fields[12].parse().unwrap();
    utime + stime
}

fn read_proc_rss_kib(pid: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status_field(&text, "VmRSS:")
        .and_then(|v| v.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

#[test]
fn child_long_session_budget() {
    supervised("m32_lx03::child_long_session_budget", || {
        assert!(live_children().is_empty());
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
        let s = SessionId(80);
        let id = mgr.spawn(s, &interactive_wasm(), 16, 16).unwrap();
        let pid = mgr.child_pid(s, id).unwrap();

        let mut cpu_start = 0u64;
        let mut rss_warmup = 0u64;
        let mut rss_end = 0u64;
        for frame in 0..150u64 {
            let color = 0xff00_0000u32 | ((frame as u32 * 7) & 0x00ff_ffff);
            let rep = mgr
                .step_frame(
                    s,
                    id,
                    16,
                    frame * 16,
                    vec![AbiEvent {
                        kind: AbiEventKind::KeyDown,
                        a: color,
                        b: 0,
                        c: 0,
                    }],
                )
                .unwrap();
            let (w, h, rgba) = rep.presented.expect("debe presentar en cada frame");
            assert_eq!((w, h), (16, 16));
            assert_eq!(&rgba[0..4], &color.to_le_bytes());
            if frame == 0 {
                cpu_start = read_proc_cpu_ticks(pid);
            }
            if frame == 20 {
                rss_warmup = read_proc_rss_kib(pid);
            }
            if frame == 149 {
                rss_end = read_proc_rss_kib(pid);
            }
        }
        let cpu_end = read_proc_cpu_ticks(pid);
        let cpu_delta_ticks = cpu_end.saturating_sub(cpu_start);
        let rss_growth_kib = rss_end.saturating_sub(rss_warmup);
        eprintln!(
            "LX03 long_session: frames=150 cpu_delta_ticks={cpu_delta_ticks} (limit={}s) rss_warmup={rss_warmup}KiB rss_end={rss_end}KiB rss_growth={rss_growth_kib}KiB",
            ABI_CPU_LIMIT_SECS
        );
        // Crecimiento acotado entre frame 20 y frame 150 (sin fuga de memoria).
        assert!(
            rss_growth_kib <= 8192,
            "crecimiento excesivo de RSS: {rss_growth_kib} KiB"
        );

        mgr.destroy(s, id).unwrap();
        assert_eq!(mgr.used_aggregate_surface_bytes(), 0);
        assert!(live_children().is_empty());
    });
}

#[test]
fn child_aggregate_exhaustion_attack() {
    supervised("m32_lx03::child_aggregate_exhaustion_attack", || {
        assert!(live_children().is_empty());
        let limits = AbiLimits {
            max_instances: 3,
            ..AbiLimits::default()
        };
        let mut mgr = ProcessAbiManager::with_limits(
            env!("CARGO_BIN_EXE_wasos-app"),
            ["--abi-child"],
            limits,
        )
        .unwrap()
        .with_timeouts(Duration::from_secs(5), Duration::from_millis(500))
        .with_aggregate_surface_bytes(16 * 16 * 4 * 2 + 64);

        let s1 = SessionId(81);
        let s2 = SessionId(82);
        let s3 = SessionId(83);
        let id1 = mgr.spawn(s1, &interactive_wasm(), 16, 16).unwrap();
        let id2 = mgr.spawn(s2, &interactive_wasm(), 16, 16).unwrap();
        // 3ra instancia excede presupuesto agregado de superficie.
        assert_eq!(
            mgr.spawn(s3, &interactive_wasm(), 16, 16),
            Err(AbiError::InstanceLimitExceeded)
        );
        assert_eq!(mgr.active_instances(), 2);

        // Matar brutalmente la instancia 1 (simulando crash hostil).
        let pid1 = mgr.child_pid(s1, id1).unwrap();
        assert!(
            Command::new("kill")
                .args(["-KILL", &pid1.to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(
            mgr.step_frame(s1, id1, 16, 100, vec![]),
            Err(AbiError::ExecutionFailed)
        );
        wait_no_pid(pid1);

        // La cuota de instancia 1 se recuperó y la instancia 2 sigue sana.
        assert_eq!(mgr.active_instances(), 1);
        assert_eq!(mgr.used_aggregate_surface_bytes(), 16 * 16 * 4);
        assert!(mgr.step_frame(s2, id2, 16, 116, vec![]).is_ok());

        // Un nuevo spawn ahora cabe en el presupuesto recuperado.
        let id3 = mgr.spawn(s3, &interactive_wasm(), 16, 16).unwrap();
        assert!(mgr.step_frame(s3, id3, 16, 132, vec![]).is_ok());

        mgr.clear_all();
        assert_eq!(mgr.active_instances(), 0);
        assert_eq!(mgr.used_aggregate_surface_bytes(), 0);
        assert!(live_children().is_empty());
    });
}
