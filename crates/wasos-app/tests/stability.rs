//! STAB01/STAB02: el host y los auxiliares reales; solo fixtures y loopback.
#![cfg(all(
    target_os = "linux",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "nav",
    feature = "fs",
    feature = "net",
    feature = "https",
    feature = "storage"
))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wasos_app::Host;
use wasos_protocol::{
    AbiError, AbiInstanceId, AppRoute, FetchMethod, FetchPoll, FetchRequest, FileRights, NetUrl,
    Rect, SessionId, SurfaceId, TabId, VerifiedOrigin,
};

// Tolerancias fijadas antes de medir. RSS suma páginas compartidas (no PSS).
const WARMUP: usize = 8;
const CYCLES: usize = 24;
const RSS_DRIFT_KIB: u64 = 64 * 1024;
const RSS_TREND_KIB: u64 = 16 * 1024;
const FD_DRIFT: usize = 2;
const DRM_DRIFT_KIB: u64 = 32 * 1024;
const SETTLE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Process {
    pid: u32,
    start: u64,
}
fn process(pid: u32) -> Option<Process> {
    let stat = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => panic!("stat descendiente {pid}: {e}"),
    };
    let start = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .nth(19)
        .unwrap()
        .parse()
        .unwrap();
    Some(Process { pid, start })
}
fn descendants() -> BTreeSet<Process> {
    let mut pending = vec![std::process::id()];
    let mut seen = BTreeSet::new();
    while let Some(pid) = pending.pop() {
        let tasks = match fs::read_dir(format!("/proc/{pid}/task")) {
            Ok(tasks) => tasks,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => panic!("task descendiente {pid}: {e}"),
        };
        for task in tasks {
            let Ok(task) = task else { continue };
            let children = match fs::read_to_string(task.path().join("children")) {
                Ok(data) => data,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => panic!("children descendiente {pid}: {e}"),
            };
            for id in children
                .split_whitespace()
                .map(|n| n.parse::<u32>().unwrap())
            {
                if let Some(child) = process(id)
                    && seen.insert(child)
                {
                    pending.push(id);
                }
            }
        }
    }
    seen
}
fn resident_kib(pid: u32) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn fd_count(pid: u32) -> Option<usize> {
    fs::read_dir(format!("/proc/{pid}/fd"))
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .map(|v| v.len())
}
// DRM exporta estadísticas por cliente; deduplicar FDs del mismo cliente.
// Ausencia del contador o permiso denegado se informa como None, nunca como 0.
fn drm_resident_kib(pid: u32) -> Option<u64> {
    let mut clients = BTreeMap::<String, u64>::new();
    for entry in fs::read_dir(format!("/proc/{pid}/fdinfo")).ok()? {
        let Ok(entry) = entry else { continue };
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let Some(client) = text
            .lines()
            .find_map(|v| v.strip_prefix("drm-client-id:"))
            .map(str::trim)
        else {
            continue;
        };
        let Some(amount) = text
            .lines()
            .find_map(|v| v.strip_prefix("drm-resident-vram:"))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u64>().ok())
        else {
            continue;
        };
        let device = text
            .lines()
            .find_map(|v| v.strip_prefix("drm-pdev:"))
            .unwrap_or("");
        clients
            .entry(format!("{device}/{client}"))
            .and_modify(|v| *v = (*v).max(amount))
            .or_insert(amount);
    }
    (!clients.is_empty()).then(|| clients.values().sum())
}
#[derive(Clone, Debug)]
struct Sample {
    rss: u64,
    host_fds: usize,
    desc_fds: Option<usize>,
    drm: Option<u64>,
    descendants: usize,
}
fn sample(children: &BTreeSet<Process>, gpu_pid: Option<u32>) -> Sample {
    let pid = std::process::id();
    let rss = resident_kib(pid) + children.iter().map(|p| resident_kib(p.pid)).sum::<u64>();
    let desc_fds = children
        .iter()
        .map(|p| fd_count(p.pid))
        .sum::<Option<usize>>();
    Sample {
        rss,
        host_fds: fd_count(pid).expect("FDs del host"),
        desc_fds,
        drm: gpu_pid.and_then(drm_resident_kib),
        descendants: children.len(),
    }
}
fn settle_children(expected: &BTreeSet<Process>) -> BTreeSet<Process> {
    let deadline = Instant::now() + SETTLE;
    loop {
        let actual = descendants();
        if actual == *expected {
            return actual;
        }
        assert!(
            Instant::now() < deadline,
            "procesos huérfanos o inesperados: esperado={expected:?} real={actual:?}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}
fn compare(b: &Sample, values: &[Sample]) {
    assert!(values.len() >= 3);
    let n = (values.len() / 3).max(1);
    let early = median(values[..n].iter().map(|x| x.rss).collect());
    let late = median(values[values.len() - n..].iter().map(|x| x.rss).collect());
    println!(
        "STAB_METRICS baseline_rss_kib={} early_rss_kib={early} late_rss_kib={late} peak_idle_rss_kib={} baseline_fd={} final_fd={} child_fds={:?} physical_drm_resident_kib={:?}",
        b.rss,
        values.iter().map(|x| x.rss).max().unwrap(),
        b.host_fds,
        values.last().unwrap().host_fds,
        values.last().unwrap().desc_fds,
        values.last().unwrap().drm
    );
    // La retención del allocator tras calentamiento es tolerada, no un crecimiento sostenido.
    assert!(
        late <= b.rss + RSS_DRIFT_KIB && late <= early + RSS_TREND_KIB,
        "crecimiento RSS sostenido: baseline={} early={early} late={late}",
        b.rss
    );
    for v in values {
        assert_eq!(v.descendants, b.descendants, "número de procesos vivos");
        assert!(
            v.host_fds <= b.host_fds + FD_DRIFT,
            "FDs host: baseline={} actual={}",
            b.host_fds,
            v.host_fds
        );
        if let Some(initial) = b.desc_fds {
            assert!(
                v.desc_fds.is_some_and(|fds| fds <= initial + FD_DRIFT),
                "FDs descendientes: {v:?}"
            );
        }
        if let Some(initial) = b.drm {
            assert!(
                v.drm.is_some_and(|kib| kib <= initial + DRM_DRIFT_KIB),
                "VRAM residente DRM: {v:?}"
            );
        }
    }
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "wasos-stability-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("fixture.txt"), b"STAB fixture").unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct App {
    tab: TabId,
    session: SessionId,
    instance: AbiInstanceId,
    surface: SurfaceId,
    pid: Process,
}
fn open(host: &Host, origin: VerifiedOrigin, bytes: &[u8], w: u32, h: u32) -> App {
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 56, w, h).unwrap())
        .unwrap();
    let instance = host
        .load_local_wasm(session, origin, bytes, w, h, None)
        .unwrap()
        .instance;
    let pid = process(
        host.abi_child_pid(session, instance)
            .unwrap()
            .expect("ABI aislado real"),
    )
    .unwrap();
    assert!(descendants().contains(&pid));
    App {
        tab,
        session,
        instance,
        surface,
        pid,
    }
}
fn heartbeat_wasm() -> Vec<u8> {
    wat::parse_str(r#"(module (import "wasos_v1" "log" (func $log(param i32 i32)(result i32))) (memory (export "memory") 1) (data (i32.const 0) "tick") (func (export "wasos_init")(param i32 i32)) (func (export "wasos_frame")(param i32)(drop(call $log(i32.const 0)(i32.const 4)))))"#).unwrap()
}
fn heartbeat(host: &Host, app: &App, now: u64) {
    host.activate_tab(app.tab).unwrap();
    assert_eq!(
        host.step_interactive_session(app.session, app.instance, app.surface, 16, now)
            .unwrap()
            .logs,
        ["tick"]
    );
    assert_eq!(
        process(app.pid.pid),
        Some(app.pid),
        "sesión sana sustituida"
    );
}
fn close(host: &Host, app: App, crash: bool, now: u64) {
    if crash {
        assert!(descendants().contains(&app.pid) && process(app.pid.pid) == Some(app.pid));
        assert!(
            Command::new("kill")
                .args(["-KILL", &app.pid.pid.to_string()])
                .status()
                .unwrap()
                .success()
        );
        let mut slot = Some(app.instance);
        assert_eq!(
            host.step_tab_frame_isolated(app.session, &mut slot, app.surface, 16, now, &[]),
            Err(AbiError::ExecutionFailed)
        );
        assert!(slot.is_none());
    }
    assert!(host.close_tab(app.tab).unwrap());
    let deadline = Instant::now() + SETTLE;
    while process(app.pid.pid) == Some(app.pid) {
        assert!(Instant::now() < deadline, "hijo de prueba sin recoger");
        thread::sleep(Duration::from_millis(10));
    }
}
fn http_cycle(host: &Host, app: &App) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + SETTLE;
        let mut tcp = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "sin conexión TCP");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("accept: {e}"),
            }
        };
        tcp.set_read_timeout(Some(SETTLE)).unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            tcp.read_exact(&mut byte).unwrap();
            header.push(byte[0]);
            assert!(header.len() < 8192);
        }
        tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nokay")
            .unwrap();
    });
    host.host_navigate(
        app.session,
        VerifiedOrigin::http_loopback("127.0.0.1", Some(addr.port())).unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let request = FetchRequest::new(
        NetUrl::parse_https_or_loopback_http(&format!("http://{addr}/fixture")).unwrap(),
        FetchMethod::Get,
        vec![],
        vec![],
    );
    let id = host.start_dynamic_fetch(app.session, request).unwrap();
    let deadline = Instant::now() + SETTLE;
    loop {
        match host.poll_dynamic_fetch(app.session, id, 1024).unwrap() {
            FetchPoll::Pending => {
                assert!(Instant::now() < deadline, "fetch no termina");
                thread::sleep(Duration::from_millis(5));
            }
            FetchPoll::Ready { status, body, .. } => {
                assert_eq!(status, 200);
                assert_eq!(body, b"okay");
                break;
            }
            other => panic!("fetch {other:?}"),
        }
    }
    worker.join().unwrap();
}
fn assert_clean(host: &Host, expected_sessions: usize, expected_surfaces: usize) {
    assert_eq!(host.active_sessions(), expected_sessions);
    assert_eq!(
        host.abi_stats().unwrap().active_instances,
        expected_sessions
    );
    assert_eq!(
        host.surface_stats().unwrap().active_surfaces,
        expected_surfaces
    );
    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(host.ws_stats().unwrap().active_channels, 0);
}
fn cpu_cycle(host: &Host, healthy: &App, fixture: &Fixture, i: usize) {
    let app = open(
        host,
        VerifiedOrigin::local("canvas.wasm").unwrap(),
        include_bytes!("../../../www/canvas.wasm"),
        160,
        120,
    );
    host.activate_tab(app.tab).unwrap();
    let report = host
        .step_interactive_session(
            app.session,
            app.instance,
            app.surface,
            16,
            i as u64 * 100 + 10,
        )
        .unwrap();
    assert!(report.memory_bytes > 0);
    assert!(
        host.surface_initialized(app.session, app.surface).unwrap(),
        "canvas no presentó"
    );
    let h = host
        .grant_file(app.session, &fixture.0, "fixture.txt", FileRights::Read)
        .unwrap();
    assert_eq!(host.read_file(app.session, h).unwrap(), b"STAB fixture");
    // La navegación real necesita origen loopback; el HTTP se ensaya en una sesión aparte.
    let net = open(
        host,
        VerifiedOrigin::local("network.wasm").unwrap(),
        &heartbeat_wasm(),
        16,
        16,
    );
    http_cycle(host, &net);
    close(host, net, false, 0);
    close(host, app, i % 3 == 2, i as u64 * 100 + 20);
    heartbeat(host, healthy, i as u64 * 100 + 30);
    assert_clean(host, 1, 1);
}
#[test]
fn stab02_cpu_close_and_crash() {
    assert!(descendants().is_empty());
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    assert!(host.provider_ids().contains(&20));
    let fixture = Fixture::new();
    let healthy = open(
        &host,
        VerifiedOrigin::local("healthy.wasm").unwrap(),
        &heartbeat_wasm(),
        16,
        16,
    );
    let expected = BTreeSet::from([healthy.pid]);
    for i in 0..WARMUP {
        cpu_cycle(&host, &healthy, &fixture, i);
        settle_children(&expected);
    }
    let baseline = sample(&settle_children(&expected), None);
    let mut records = Vec::new();
    for i in 0..CYCLES {
        cpu_cycle(&host, &healthy, &fixture, WARMUP + i);
        let s = sample(&settle_children(&expected), None);
        println!("STAB02_CPU cycle={} {s:?}", i + 1);
        records.push(s);
    }
    compare(&baseline, &records);
    close(&host, healthy, false, 0);
    host.shutdown();
    settle_children(&BTreeSet::new());
}
#[test]
#[ignore = "Campaña larga STAB01 (24–72 h); ejecutar explícitamente"]
fn stab01_headless_soak() {
    let seconds = std::env::var("WASOS_STAB01_SECONDS")
        .ok()
        .map(|s| s.parse::<u64>().unwrap())
        .unwrap_or(86400);
    assert!((60..=259200).contains(&seconds));
    let host = wasos_app::boot().unwrap();
    assert!(host.remove_abi());
    host.install_abi_process().unwrap();
    assert!(host.provider_ids().contains(&20));
    let fixture = Fixture::new();
    assert!(descendants().is_empty());
    let healthy = open(
        &host,
        VerifiedOrigin::local("healthy.wasm").unwrap(),
        &heartbeat_wasm(),
        16,
        16,
    );
    let expected = BTreeSet::from([healthy.pid]);
    for i in 0..WARMUP {
        cpu_cycle(&host, &healthy, &fixture, i);
        settle_children(&expected);
    }
    let baseline = sample(&settle_children(&expected), None);
    let start = Instant::now();
    let mut next = Duration::ZERO;
    let mut frames = 0usize;
    let mut cycles = 0usize;
    let mut records = Vec::new();
    println!("STAB01_START requested_seconds={seconds} baseline={baseline:?}");
    while start.elapsed() < Duration::from_secs(seconds) {
        let elapsed = start.elapsed();
        heartbeat(&host, &healthy, elapsed.as_millis() as u64);
        frames += 1;
        if elapsed >= next {
            cpu_cycle(&host, &healthy, &fixture, WARMUP + cycles);
            let s = sample(&settle_children(&expected), None);
            cycles += 1;
            println!(
                "STAB01_PROGRESS elapsed_s={} cycles={cycles} healthy_frames={frames} {s:?}",
                start.elapsed().as_secs()
            );
            records.push(s);
            next += Duration::from_secs(20);
        }
        thread::sleep(Duration::from_secs(1));
    }
    assert!(cycles >= 3);
    compare(&baseline, &records);
    close(&host, healthy, false, 0);
    host.shutdown();
    settle_children(&BTreeSet::new());
    println!(
        "STAB01_COMPLETE requested_seconds={seconds} elapsed_s={} cycles={cycles} healthy_frames={frames}",
        start.elapsed().as_secs()
    );
}

#[cfg(all(
    feature = "gpu",
    feature = "media",
    feature = "display",
    feature = "audio",
    feature = "data-plane",
    feature = "blocks",
    feature = "cache"
))]
mod physical {
    use super::*;
    use wasos_protocol::{GpuCommand, MediaError, encode_gpu_commands};
    #[derive(Debug)]
    enum DeviceCounter {
        Sysfs(PathBuf),
        Nvidia(u64),
    }
    fn device_counter(selector: &str) -> Option<DeviceCounter> {
        let (vendor, device) = selector.strip_prefix("id:")?.split_once(':')?;
        let wanted = (
            u64::from_str_radix(vendor, 16).ok()?,
            u64::from_str_radix(device, 16).ok()?,
        );
        for entry in fs::read_dir("/sys/class/drm").ok()? {
            let Ok(entry) = entry else { continue };
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !name
                .strip_prefix("card")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            let path = entry.path().join("device");
            let parse = |filename: &str| {
                fs::read_to_string(path.join(filename))
                    .ok()
                    .and_then(|v| u64::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
            };
            if (parse("vendor"), parse("device")) == (Some(wanted.0), Some(wanted.1)) {
                let counter = path.join("mem_info_vram_used");
                if counter.is_file() {
                    return Some(DeviceCounter::Sysfs(counter));
                }
            }
        }
        if wanted.0 == 0x10de {
            let counter = DeviceCounter::Nvidia((wanted.1 << 16) | wanted.0);
            if used_vram_kib(Some(&counter)).is_some() {
                return Some(counter);
            }
        }
        None
    }
    fn used_vram_kib(counter: Option<&DeviceCounter>) -> Option<u64> {
        match counter? {
            DeviceCounter::Sysfs(path) => fs::read_to_string(path)
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
                .map(|b| b / 1024),
            DeviceCounter::Nvidia(id) => {
                let output = Command::new("nvidia-smi")
                    .args([
                        "--query-gpu=pci.device_id,memory.used",
                        "--format=csv,noheader,nounits",
                    ])
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|line| {
                        let (device, mib) = line.split_once(',')?;
                        let found =
                            u64::from_str_radix(device.trim().trim_start_matches("0x"), 16).ok()?;
                        (found == *id)
                            .then(|| mib.trim().parse::<u64>().ok().map(|v| v * 1024))
                            .flatten()
                    })
            }
        }
    }
    fn gpu_wasm() -> Vec<u8> {
        let cmds = encode_gpu_commands(&[GpuCommand::Clear {
            r: 1.,
            g: 0.,
            b: 0.,
            a: 1.,
        }]);
        let bytes = cmds
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect::<String>();
        wat::parse_str(format!(r#"(module (import "wasos_v1" "gpu_create" (func $create(param i32 i32 i32)(result i64))) (import "wasos_v1" "gpu_submit" (func $submit(param i32 i32 i32)(result i64))) (memory (export "memory") 1) (data (i32.const 0) "{bytes}") (global $created (mut i32) (i32.const 0)) (func (export "wasos_init")(param i32 i32)) (func (export "wasos_frame")(param i32) (if (i32.eqz(global.get $created)) (then (i32.store(i32.const 512)(i32.const 1)) (i32.store(i32.const 516)(i32.const 1048576)) (if (i64.le_s(call $create(i32.const 1)(i32.const 512)(i32.const 8))(i64.const 0))(then unreachable)) (global.set $created (i32.const 1)))) (if (i64.ne(call $submit(i32.const 0)(i32.const {len})(i32.const 0))(i64.const 0))(then unreachable))))"#,len=cmds.len())).unwrap()
    }
    fn sample_video() -> Vec<u8> {
        let output = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64:rate=5",
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-threads:v",
                "1",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "frag_keyframe+empty_moov",
                "-f",
                "mp4",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    }
    fn read_range(video: &[u8], off: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let offset = off as usize;
        let end = offset.saturating_add(len).min(video.len());
        if offset > video.len() {
            return Ok(vec![]);
        }
        Ok(video[offset..end].to_vec())
    }
    fn physical_cycle(
        host: &Host,
        healthy: &App,
        fixture: &Fixture,
        gpu: &[u8],
        video: &[u8],
        i: usize,
        gpu_crash: bool,
        counter: Option<&DeviceCounter>,
    ) -> (Process, usize, Option<u64>, u64, Option<u64>) {
        let app = open(
            host,
            VerifiedOrigin::local("gpu-resource.wasm").unwrap(),
            gpu,
            64,
            64,
        );
        host.activate_tab(app.tab).unwrap();
        let r = host
            .step_interactive_session(
                app.session,
                app.instance,
                app.surface,
                16,
                i as u64 * 100 + 10,
            )
            .unwrap();
        assert!(r.gpu_submitted);
        let pixels = host.render_gpu_offscreen(app.session, 64, 64).unwrap();
        assert!(pixels.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
        assert!(host.gpu_session_vram_bytes(app.session).unwrap() >= 1048576);
        let gpu_process = process(host.gpu_child_pid().expect("GPU físico activo")).unwrap();
        assert!(descendants().contains(&gpu_process));
        let charged = host.gpu_session_vram_bytes(app.session).unwrap();
        let driver_resident = drm_resident_kib(gpu_process.pid);
        assert_ne!(host.gpu_effective_caps(app.session).unwrap().operations, 0);
        let capacity = host.gpu_physical_vram_bytes();
        let device_active = used_vram_kib(counter);
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
        let file = host
            .grant_file(app.session, &fixture.0, "fixture.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.read_file(app.session, file).unwrap(), b"STAB fixture");
        let media = host.media_open_helper_session(app.session).unwrap();
        let info = host
            .media_open_h264_video(app.session, media, video.len() as u64, &mut |o, l| {
                read_range(video, o, l)
            })
            .unwrap();
        assert_eq!((info.width, info.height), (64, 64));
        let wasos_app::VideoFramePoll::Frame(frame) = host
            .media_next_video_frame(app.session, media, &mut |o, l| read_range(video, o, l))
            .unwrap()
        else {
            panic!("sin frame H.264")
        };
        assert!(!frame.data.is_empty());
        host.media_release_video_frame(
            app.session,
            media,
            frame.meta.lease.id,
            frame.meta.lease.generation,
        )
        .unwrap();
        assert!(host.media_stats().unwrap().active_helpers > 0);
        // Dejar recursos, concesión y auxiliar activos para que la retirada real los libere.
        if gpu_crash {
            assert!(host.kill_gpu_child());
            let deadline = Instant::now() + SETTLE;
            while process(gpu_process.pid) == Some(gpu_process) {
                assert!(Instant::now() < deadline, "GPU hijo no recogido tras caída");
                thread::sleep(Duration::from_millis(20));
            }
            heartbeat(host, healthy, i as u64 * 100 + 15);
            host.recover_gpu_child();
        }
        close(host, app, !gpu_crash && i % 3 == 2, i as u64 * 100 + 20);
        heartbeat(host, healthy, i as u64 * 100 + 30);
        assert_clean(host, 1, 1);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        assert_eq!(host.gpu_stats().unwrap().active_buffers, 0);
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
        assert_eq!(host.media_stats().unwrap().active_sessions, 0);
        // El proceso de GPU se libera al cerrar la última sesión que usa GPU.
        assert!(host.gpu_child_pid().is_none());
        settle_children(&BTreeSet::from([healthy.pid]));
        assert_ne!(process(gpu_process.pid), Some(gpu_process));
        (
            gpu_process,
            charged,
            driver_resident,
            capacity,
            device_active,
        )
    }
    #[test]
    fn stab02_physical_gpu_media_cleanup() {
        assert!(descendants().is_empty());
        let selector = std::env::var("WASOS_STAB_GPU_ADAPTER").ok();
        let counter = selector.as_deref().and_then(device_counter);
        println!("STAB02_GPU_SELECTOR {selector:?} device_counter={counter:?}");
        let host = wasos_app::boot_third_party_with_gpu_adapter(selector.as_deref()).unwrap();
        assert!(
            host.is_gpu_process()
                && host.provider_ids().contains(&20)
                && host.provider_ids().contains(&22)
        );
        let helper = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/wasos-media-helper")
            .canonicalize()
            .unwrap();
        host.configure_media_helper(helper, Duration::from_secs(5), 2 * 1024 * 1024)
            .unwrap();
        let fixture = Fixture::new();
        let video = sample_video();
        let gpu = gpu_wasm();
        let healthy = open(
            &host,
            VerifiedOrigin::local("healthy.wasm").unwrap(),
            &heartbeat_wasm(),
            16,
            16,
        );
        for i in 0..WARMUP {
            physical_cycle(
                &host,
                &healthy,
                &fixture,
                &gpu,
                &video,
                i,
                false,
                counter.as_ref(),
            );
        }
        let expected = BTreeSet::from([healthy.pid]);
        let baseline = sample(&settle_children(&expected), None);
        let mut records = Vec::new();
        let mut active_drm = Vec::new();
        let device_baseline = used_vram_kib(counter.as_ref());
        let mut idle_device = Vec::new();
        let mut peak_charged = 0usize;
        let mut capacity = 0u64;
        for i in 0..CYCLES {
            let (_, charged, drm, cap, device_active) = physical_cycle(
                &host,
                &healthy,
                &fixture,
                &gpu,
                &video,
                WARMUP + i,
                false,
                counter.as_ref(),
            );
            peak_charged = peak_charged.max(charged);
            capacity = capacity.max(cap);
            active_drm.push(drm);
            let s = sample(&settle_children(&expected), None);
            let device_idle = used_vram_kib(counter.as_ref());
            if let Some(v) = device_idle {
                idle_device.push(v);
            }
            println!(
                "STAB02_GPU cycle={} active_charged_vram_bytes={charged} active_drm_resident_kib={drm:?} device_active_kib={device_active:?} device_idle_kib={device_idle:?} idle={s:?}",
                i + 1
            );
            records.push(s);
        }
        println!(
            "STAB02_GPU_CAPACITY_BYTES {capacity} peak_charged_vram_bytes={peak_charged} drm_observed={}/{}",
            active_drm.iter().filter(|v| v.is_some()).count(),
            active_drm.len()
        );
        compare(&baseline, &records);
        if let Some(initial) = device_baseline {
            assert_eq!(
                idle_device.len(),
                CYCLES,
                "contador del dispositivo perdido"
            );
            let early = median(idle_device[..8].to_vec());
            let late = median(idle_device[CYCLES - 8..].to_vec());
            println!(
                "STAB02_DEVICE_GLOBAL baseline_kib={initial} early_kib={early} late_kib={late}"
            );
            assert!(
                late <= initial + DRM_DRIFT_KIB && late <= early + DRM_DRIFT_KIB,
                "crecimiento global de VRAM; puede incluir actividad ajena"
            );
        }
        let (old_pid, ..) = physical_cycle(
            &host,
            &healthy,
            &fixture,
            &gpu,
            &video,
            100,
            true,
            counter.as_ref(),
        );
        let (recovered_pid, ..) = physical_cycle(
            &host,
            &healthy,
            &fixture,
            &gpu,
            &video,
            101,
            false,
            counter.as_ref(),
        );
        assert_ne!(
            old_pid, recovered_pid,
            "el auxiliar debe reiniciarse tras la caída"
        );
        settle_children(&expected);
        close(&host, healthy, false, 0);
        host.shutdown();
        settle_children(&BTreeSet::new());
    }
}
