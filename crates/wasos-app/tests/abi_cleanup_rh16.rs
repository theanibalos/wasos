#![cfg(all(
    feature = "abi",
    feature = "gpu",
    feature = "audio",
    feature = "fs",
    feature = "media",
    feature = "net",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]

use std::fs;
use wasos_protocol::{AbiError, VerifiedOrigin};

fn multi_service_probe_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

            (memory (export "memory") 1)
            (global $next_req (mut i64) (i64.const 1))

            ;; 8192: SQ entry (64B), 8320: CQ entry (32B), 8448: scratch desc/cfg
            (func $buf (param $usage i32) (param $size i32) (result i64)
                (i32.store (i32.const 8448) (local.get $usage))
                (i32.store (i32.const 8452) (local.get $size))
                (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))
            )
            (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i64)
                (i32.store (i32.const 8448) (local.get $w))
                (i32.store (i32.const 8452) (local.get $h))
                (i32.store (i32.const 8456) (local.get $fmt))
                (call $gpu_create (i32.const 2) (i32.const 8448) (i32.const 12))
            )
            (func $audio_open (param $rate i32) (param $ch i32) (param $fmt i32) (param $ring i32) (result i64)
                (local $req i64)
                (i32.store (i32.const 8448) (local.get $rate))
                (i32.store (i32.const 8452) (local.get $ch))
                (i32.store (i32.const 8456) (local.get $fmt))
                (i32.store (i32.const 8460) (local.get $ring))
                (local.set $req (global.get $next_req))
                (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                (i64.store (i32.const 8192) (local.get $req))
                (i32.store16 (i32.const 8200) (i32.const 30))
                (i32.store (i32.const 8240) (i32.const 8448))
                (i32.store (i32.const 8244) (i32.const 16))
                (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                    (then (return (i64.const -1)))
                )
                (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                    (then (return (i64.const -5)))
                )
                (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                    (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                )
                (i64.load (i32.const 8336))
            )

            (func $log_i64 (param $v i64)
                (local $neg i32)
                (local $n i64)
                (local $pos i32)
                (local.set $pos (i32.const 4096))
                (if (i64.lt_s (local.get $v) (i64.const 0))
                    (then
                        (local.set $neg (i32.const 1))
                        (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                    )
                    (else (local.set $n (local.get $v)))
                )
                (if (i64.eqz (local.get $n))
                    (then
                        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                        (i32.store8 (local.get $pos) (i32.const 48))
                    )
                    (else
                        (block $done
                            (loop $lp
                                (br_if $done (i64.eqz (local.get $n)))
                                (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                                (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                                (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                (br $lp)
                            )
                        )
                    )
                )
                (if (local.get $neg)
                    (then
                        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                        (i32.store8 (local.get $pos) (i32.const 45))
                    )
                )
                (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
            )

            (func (export "wasos_init") (param i32 i32))

            (func (export "wasos_frame") (param $dt i32)
                ;; dt=1: reserva buffer GPU, textura GPU y stream de audio
                (if (i32.eq (local.get $dt) (i32.const 1))
                    (then
                        (call $log_i64 (call $buf (i32.const 1) (i32.const 64)))
                        (call $log_i64 (call $tex (i32.const 2) (i32.const 2) (i32.const 1)))
                        (call $log_i64 (call $audio_open (i32.const 48000) (i32.const 1) (i32.const 1) (i32.const 1920)))
                    )
                )
            )
        )"#,
    )
    .expect("wat válido")
}

fn live_children() -> Vec<u32> {
    let mut children = Vec::new();
    if let Ok(entries) = fs::read_dir("/proc/self/task") {
        for entry in entries.flatten() {
            let path = entry.path().join("children");
            if let Ok(text) = fs::read_to_string(path) {
                for tok in text.split_whitespace() {
                    if let Ok(pid) = tok.parse::<u32>() {
                        children.push(pid);
                    }
                }
            }
        }
    }
    children
}

fn setup_host_with_services() -> wasos_app::Host {
    let host = wasos_app::boot().expect("boot");
    assert!(host.remove_abi());
    host.install_abi_process().expect("install_abi_process");
    assert!(host.gpu_stats().is_ok());
    assert!(host.audio_stats().is_ok());
    assert!(host.fs_stats().is_ok());
    assert!(host.media_stats().is_ok());
    assert!(host.fetch_stats().is_ok());
    assert!(host.ws_stats().is_ok());
    assert!(host.local_server_stats().is_ok());
    host
}

static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn abi_cleanup_multiple_services() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let host = setup_host_with_services();

    let base_abi = host.abi_stats().unwrap();
    let base_gpu = host.gpu_stats().unwrap();
    let base_audio = host.audio_stats().unwrap();
    let base_fs = host.fs_stats().unwrap();
    let base_media = host.media_stats().unwrap();
    let base_fetch = host.fetch_stats().unwrap();
    let base_ws = host.ws_stats().unwrap();
    let base_local = host.local_server_stats().unwrap();

    let tab = host
        .open_tab(VerifiedOrigin::https("cleanup.example", None).unwrap())
        .unwrap();
    let session = host.tab_session(tab).unwrap();
    let wasm = multi_service_probe_wasm();
    let inst = host.spawn_abi_app(session, &wasm, 8, 8).unwrap();

    let logs = host
        .step_abi_app(session, inst, 1, 10, vec![])
        .unwrap()
        .logs;
    assert_eq!(logs.len(), 3);
    assert!(logs[0].parse::<i64>().unwrap() > 0, "gpu buffer handle");
    assert!(logs[1].parse::<i64>().unwrap() > 0, "gpu texture handle");
    assert!(logs[2].parse::<i64>().unwrap() > 0, "audio stream handle");

    assert_eq!(
        host.abi_stats().unwrap().active_instances,
        base_abi.active_instances + 1
    );
    assert!(host.gpu_stats().unwrap().active_buffers > base_gpu.active_buffers);
    assert!(host.audio_stats().unwrap().active_streams > base_audio.active_streams);

    host.destroy_abi_app(session, inst).unwrap();

    assert_eq!(host.abi_stats().unwrap(), base_abi);
    assert_eq!(host.gpu_stats().unwrap(), base_gpu);
    assert_eq!(host.audio_stats().unwrap(), base_audio);
    assert_eq!(host.fs_stats().unwrap(), base_fs);
    assert_eq!(host.media_stats().unwrap(), base_media);
    assert_eq!(
        host.fetch_stats().unwrap().inflight_requests,
        base_fetch.inflight_requests
    );
    assert_eq!(
        host.ws_stats().unwrap().active_channels,
        base_ws.active_channels
    );
    assert_eq!(
        host.local_server_stats().unwrap().active_listeners,
        base_local.active_listeners
    );
    assert_eq!(
        host.local_server_stats().unwrap().active_conns,
        base_local.active_conns
    );

    host.shutdown();
    assert!(live_children().is_empty());
}

#[test]
fn abi_cleanup_crash_twice() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let host = setup_host_with_services();

    let base_gpu = host.gpu_stats().unwrap();
    let base_audio = host.audio_stats().unwrap();
    let base_fs = host.fs_stats().unwrap();
    let base_media = host.media_stats().unwrap();
    let base_local = host.local_server_stats().unwrap();

    let tab1 = host
        .open_tab(VerifiedOrigin::https("one.example", None).unwrap())
        .unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let tab2 = host
        .open_tab(VerifiedOrigin::https("two.example", None).unwrap())
        .unwrap();
    let s2 = host.tab_session(tab2).unwrap();

    let wasm = multi_service_probe_wasm();
    let inst1 = host.spawn_abi_app(s1, &wasm, 8, 8).unwrap();
    let inst2 = host.spawn_abi_app(s2, &wasm, 8, 8).unwrap();

    let logs1 = host.step_abi_app(s1, inst1, 1, 10, vec![]).unwrap().logs;
    let logs2 = host.step_abi_app(s2, inst2, 1, 20, vec![]).unwrap().logs;
    assert_eq!(logs1.len(), 3);
    assert_eq!(logs2.len(), 3);

    let gpu_both = host.gpu_stats().unwrap();
    let audio_both = host.audio_stats().unwrap();
    assert_eq!(host.abi_stats().unwrap().active_instances, 2);
    assert!(gpu_both.active_buffers >= base_gpu.active_buffers + 2);
    assert!(audio_both.active_streams >= base_audio.active_streams + 2);

    // Primer cierre de inst1 (simula caída/terminación de la primera instancia).
    host.destroy_abi_app(s1, inst1).unwrap();
    let gpu_after_first = host.gpu_stats().unwrap();
    let audio_after_first = host.audio_stats().unwrap();
    assert_eq!(host.abi_stats().unwrap().active_instances, 1);
    assert!(gpu_after_first.active_buffers < gpu_both.active_buffers);
    assert!(audio_after_first.active_streams < audio_both.active_streams);
    assert!(gpu_after_first.active_buffers > base_gpu.active_buffers);
    assert!(audio_after_first.active_streams > base_audio.active_streams);

    // Segundo cierre de inst1: debe ser idempotente y no tocar los recursos de s2.
    assert_eq!(
        host.destroy_abi_app(s1, inst1),
        Err(AbiError::InstanceNotFound)
    );
    assert_eq!(host.abi_stats().unwrap().active_instances, 1);
    assert_eq!(host.gpu_stats().unwrap(), gpu_after_first);
    assert_eq!(host.audio_stats().unwrap(), audio_after_first);

    // La segunda sesión/instancia sigue viva e intacta.
    assert!(host.step_abi_app(s2, inst2, 2, 30, vec![]).is_ok());

    host.destroy_abi_app(s2, inst2).unwrap();
    assert_eq!(host.abi_stats().unwrap().active_instances, 0);
    assert_eq!(host.gpu_stats().unwrap(), base_gpu);
    assert_eq!(host.audio_stats().unwrap(), base_audio);
    assert_eq!(host.fs_stats().unwrap(), base_fs);
    assert_eq!(host.media_stats().unwrap(), base_media);
    assert_eq!(
        host.local_server_stats().unwrap().active_listeners,
        base_local.active_listeners
    );
    assert_eq!(
        host.local_server_stats().unwrap().active_conns,
        base_local.active_conns
    );

    host.shutdown();
    assert!(live_children().is_empty());
}
