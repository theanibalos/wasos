//! GW01. Medición de laboratorio fuera del binario distribuido.
use std::time::{Duration, Instant};
use wasos_protocol::{
    ChromeBarState, ChromeTabBarItem, DisplayConfig, GpuCommand, GpuExecutionBudget, GpuLimits,
    Rect, VerifiedOrigin, encode_gpu_commands,
};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

// El primer envío ocupa el único hueco de la sesión. Los demás deben
// devolver QuotaExceeded hasta cerrarla. No pasar por el SDK.
fn noisy_guest() -> Vec<u8> {
    let bytes = encode_gpu_commands(&[GpuCommand::Clear {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    }]);
    let data: String = bytes.iter().map(|b| format!("\\{b:02x}")).collect();
    wat::parse_str(format!(
        r#"(module
        (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{data}")
        (global $first (mut i32) (i32.const 1))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            (if (global.get $first) (then
                (if (i64.ne (call $submit (i32.const 0) (i32.const {len}) (i32.const 0)) (i64.const 0)) (then unreachable))
                (global.set $first (i32.const 0))))
            (if (i64.ne (call $submit (i32.const 0) (i32.const {len}) (i32.const 0)) (i64.const -4))
                (then unreachable))))"#,
        len = bytes.len()
    ))
    .unwrap()
}

// /proc/PID/stat: campos 14 y 15 después del nombre, que puede contener espacios.
// Tomar muestras solo en los extremos para no añadir I/O a cada frame.
fn resources(pids: &[u32]) -> (u64, u64) {
    let (mut ticks, mut rss_kib) = (0, 0);
    for pid in pids {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let mut fields = stat.rsplit_once(')').unwrap().1.split_whitespace();
        ticks += fields.nth(11).unwrap().parse::<u64>().unwrap();
        ticks += fields.next().unwrap().parse::<u64>().unwrap();
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        rss_kib += status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
    }
    (ticks, rss_kib)
}

// Alternar ABBA para que el coste de observar IPC pueda estimarse en
// el mismo binario. En release no existen contadores ni ramas de medida.
#[cfg(debug_assertions)]
#[derive(Default)]
struct IpcProbe {
    sampled: Duration,
    control: Duration,
    submit: Duration,
    pairs: usize,
}

#[cfg(debug_assertions)]
impl IpcProbe {
    fn set(active: bool) {
        wasos_app::Host::sample_gpu_bridge(active);
        wasos_gpu::ProcessGpuService::sample_ipc(active);
    }

    fn finish(&mut self, active: bool, attack: bool, frame: Duration) {
        let bridge = wasos_app::Host::sample_gpu_bridge(false);
        let gpu = wasos_gpu::ProcessGpuService::sample_ipc(false);
        if !active {
            assert!(bridge.is_none() && gpu.is_none());
            self.control += frame;
            return;
        }
        let extra = usize::from(attack);
        // 8 + 16 de uniformes, 135 de comandos + 29 de cómputo (aurora) y 20 de Clear rechazado.
        assert_eq!(bridge, Some((2 + extra, 188 + 20 * extra)));
        let (calls, bytes, wait) = gpu.unwrap();
        // 20 + 16, 8 + 135 + 29 y 16 de lectura. El rechazo no cruza al hijo.
        assert_eq!((calls, bytes), (3, 224));
        assert!(wait <= frame);
        self.submit += wait;
        self.sampled += frame;
        self.pairs += 1;
    }
}

// En ventana una interrupción invalida toda la serie, incluso el siguiente
// caso de libtest. El mutex queda envenenado si falla el caso activo.
static WINDOW_SERIES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn check_window(
    events: &[wasos_protocol::DisplayEvent],
    elapsed: Duration,
) -> Result<(), &'static str> {
    if events.contains(&wasos_protocol::DisplayEvent::Quit) {
        return Err("ventana cerrada por el operador");
    }
    if elapsed >= Duration::from_millis(wasos_protocol::GPU_DEFAULT_WATCHDOG_TIMEOUT_MS) {
        return Err("se excedió el plazo entre presentaciones");
    }
    Ok(())
}

#[test]
fn gw02_window_cancellation() {
    let deadline = Duration::from_millis(wasos_protocol::GPU_DEFAULT_WATCHDOG_TIMEOUT_MS);
    assert!(check_window(&[], deadline - Duration::from_nanos(1)).is_ok());
    assert!(check_window(&[], deadline).is_err());
    assert!(check_window(&[wasos_protocol::DisplayEvent::Quit], Duration::ZERO).is_err());
}

fn run(attack: bool) {
    let window_mode = std::env::var_os("WASOS_GW01_WINDOW");
    let _series = window_mode
        .as_ref()
        .map(|_| WINDOW_SERIES.lock().expect("serie interrumpida"));
    let wasm = super::sdk_glass::build_aurora();
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.remove_gpu());
    let budget = GpuExecutionBudget {
        max_command_submissions_per_session: 1,
        max_inflight_per_session: 1,
        max_inflight_global: 2,
        ..GpuExecutionBudget::default()
    };
    host.install_gpu_process_with_budget(GpuLimits::default(), budget)
        .unwrap();
    assert!(host.is_gpu_process() && host.provider_ids().contains(&22));
    let open = |name, bytes: &[u8]| {
        let tab = host.open_tab(VerifiedOrigin::local(name).unwrap()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, WIDTH, HEIGHT).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let app = host.spawn_abi_app(sid, bytes, WIDTH, HEIGHT).unwrap();
        assert!(host.abi_child_pid(sid, app).unwrap().is_some());
        (tab, sid, surf, app)
    };
    let other = attack.then(|| open("quota.wasm", &noisy_guest()));
    let (tab, sid, surf, app) = open("aurora.wasm", &wasm);
    let mut window = window_mode.map(|v| {
        assert_eq!(v, "1");
        wasos_display::SdlWindow::open(
            "WasOS GW01",
            DisplayConfig::new(WIDTH, HEIGHT + 56, 56, 1).unwrap(),
        )
        .unwrap()
    });
    let tabs = [ChromeTabBarItem {
        label: "Aurora".into(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "local:aurora.wasm".into(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: false,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "GW01".into(),
        alert: None,
        confirm_prompt: None,
    };
    let full = window.is_some();
    let mut pids = vec![
        std::process::id(),
        host.abi_child_pid(sid, app).unwrap().unwrap(),
    ];
    if let Some((_, s, _, a)) = other {
        pids.push(host.abi_child_pid(s, a).unwrap().unwrap());
    }
    let mut initial = None;
    let start = Instant::now();
    let mut last = start;
    let mut measured = Duration::ZERO;
    let mut samples = Vec::with_capacity(if full { 65536 } else { 32 });
    let mut first = None;
    let mut changed = false;
    let mut peak_vram = 0;
    #[cfg(debug_assertions)]
    let mut probe = IpcProbe::default();
    for frame in 1u64.. {
        let measuring = if full {
            last.duration_since(start) >= Duration::from_secs(10)
        } else {
            frame > 4
        };
        if measuring && initial.is_none() {
            pids.push(host.gpu_child_pid().unwrap());
            pids.sort_unstable();
            pids.dedup();
            initial = Some(resources(&pids));
            last = Instant::now();
        }
        #[cfg(debug_assertions)]
        let active = matches!(frame % 4, 2 | 3);
        #[cfg(debug_assertions)]
        let probe_start = Instant::now();
        #[cfg(debug_assertions)]
        if measuring {
            IpcProbe::set(active);
        }
        let now = frame * 16;
        if let Some((t, s, f, a)) = other {
            host.activate_tab(t).unwrap();
            let report = host.step_interactive_session(s, a, f, 16, now).unwrap();
            assert_eq!(report.gpu_submitted, frame == 1);
            host.activate_tab(tab).unwrap();
        }
        let begin = Instant::now();
        let report = host
            .step_interactive_session(sid, app, surf, 16, now)
            .unwrap();
        let step = begin.elapsed();
        assert!(report.gpu_submitted && report.presented.is_none());
        let pixels = host.render_gpu_offscreen(sid, WIDTH, HEIGHT).unwrap();
        assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
        if let Some(w) = &mut window {
            check_window(&w.poll_events(1), last.elapsed()).expect("serie interrumpida");
            w.present_browser_composited(
                &tabs,
                &bar,
                WIDTH,
                HEIGHT,
                &pixels,
                (0, 56, WIDTH, HEIGHT),
                None,
            )
            .unwrap();
        }
        let end = Instant::now();
        if full {
            check_window(&[], end.duration_since(last)).expect("presentación interrumpida");
        }
        #[cfg(debug_assertions)]
        if measuring {
            probe.finish(active, attack, end.duration_since(probe_start));
        }
        let stats = host.gpu_budget_stats().unwrap();
        assert_eq!(stats.inflight_work, usize::from(attack));
        assert_eq!(stats.command_submissions, usize::from(attack));
        assert!(!stats.host_vulkan_initialized);
        peak_vram = peak_vram.max(stats.total_vram_bytes);
        if measuring && first.is_none() {
            assert!(pixels.chunks_exact(4).any(|p| p[1] > 100));
            first = Some(pixels);
        } else if measuring && !changed {
            changed = Some(&pixels) != first.as_ref();
        }

        if measuring {
            assert!(samples.len() < 65536);
            let interval = end.duration_since(last);
            measured += interval;
            samples.push((interval.as_nanos(), step.as_nanos()));
        }
        last = end;
        if (full && measured >= Duration::from_secs(60)) || (!full && frame == 36) {
            break;
        }
    }
    assert!(changed && samples.len() >= 32 && peak_vram > 0);
    #[cfg(debug_assertions)]
    {
        let n = probe.pairs as u128;
        assert!(n > 0 && n < samples.len() as u128);
        println!(
            "GW01_IPC frames={n} observed_ns={} control_ns={} submit_ns={}",
            probe.sampled.as_nanos() / n,
            probe.control.as_nanos() / (samples.len() as u128 - n),
            probe.submit.as_nanos() / n
        );
    }
    let (ticks_before, rss_before) = initial.unwrap();
    let (ticks_after, rss_after) = resources(&pids);
    println!(
        "GW01 cpu_ticks={} rss_start_kib={rss_before} rss_end_kib={rss_after}",
        ticks_after - ticks_before
    );
    host.close_tab(tab).unwrap();
    if let Some((t, ..)) = other {
        host.close_tab(t).unwrap();
    }
    let after = host.gpu_budget_stats().unwrap();
    assert_eq!(
        (
            after.command_submissions,
            after.inflight_work,
            after.total_vram_bytes,
            after.shader_compiles
        ),
        (0, 0, 0, 0)
    );
    host.shutdown();
    let mut intervals: Vec<_> = samples.iter().map(|s| s.0).collect();
    intervals.sort_unstable();
    let n = intervals.len();
    let pct = |p: usize| intervals[(n * p).div_ceil(100) - 1];
    println!(
        "GW01 attack={attack} window={full} n={n} frames_s={:.2} p50_ns={} p95_ns={} p99_ns={} peak_vram={peak_vram}",
        n as f64 / measured.as_secs_f64(),
        pct(50),
        pct(95),
        pct(99)
    );
    if full {
        for (interval, step) in samples {
            println!("GW01_SAMPLE {interval} {step}");
        }
    }
}

#[test]
fn gw01_presented_baseline() {
    run(false);
}

#[test]
fn gw01_saturation_attack() {
    run(true);
}

#[test]
fn gw02_current_format() {
    run(false);
}

#[test]
fn gw02_malformed_version_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.remove_gpu());
    host.install_gpu_process().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("raw.wasm").unwrap())
        .unwrap();
    let sid = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    // Clear rojo escrito a mano, sin el codificador ni el SDK.
    let clear = r"\01\00\00\80\3f\00\00\00\00\00\00\00\00\00\00\80\3f";
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{clear}")
        (data (i32.const 32) "\83\11\00{clear}")
        (data (i32.const 64) "\82\22\00{clear}{clear}")
        (data (i32.const 128) "\82\12\00{clear}\ff")
        (data (i32.const 160) "\82\11\00{clear}")
        (data (i32.const 192) "\81\11\00{clear}")
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param $i i32)
            (local $rc i32)
            (local.set $rc (i32.wrap_i64 (call $submit (i32.mul (local.get $i) (i32.const 32))
                (select (i32.const 17) (select (i32.const 21) (i32.const 20)
                    (i32.eq (local.get $i) (i32.const 4))) (i32.eqz (local.get $i)))
                (i32.const 0))))
            (if (i32.ne (local.get $rc) (select (i32.const 0) (i32.const -1)
                (i32.eq (local.get $i) (i32.const 5)))) (then unreachable))))"#
    ))
    .unwrap();
    let app = host.spawn_abi_app(sid, &wasm, 32, 32).unwrap();
    for i in [0, 1, 2, 4, 6, 5] {
        let report = host
            .step_interactive_session(sid, app, surf, i, 16 * i as u64)
            .unwrap();
        let valid = i == 5;
        assert_eq!(report.gpu_submitted, valid);
        let stats = host.gpu_budget_stats().unwrap();
        assert_eq!(stats.command_submissions, usize::from(valid));
        assert_eq!(stats.inflight_work, usize::from(valid));
        if !valid {
            assert_eq!(stats.total_vram_bytes, 0);
        }
    }
    let pixels = host.render_gpu_offscreen(sid, 32, 32).unwrap();
    assert_eq!(pixels.len(), 4096);
    assert!(pixels.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);
    host.shutdown();
}
