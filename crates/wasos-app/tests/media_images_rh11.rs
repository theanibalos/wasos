#![cfg(feature = "media")]

use std::{
    process::Command,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

fn helper_binary_path() -> &'static str {
    static HELPER_PATH: OnceLock<String> = OnceLock::new();
    HELPER_PATH.get_or_init(|| {
        let output = Command::new("bash")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .arg("scripts/build-media-helper.sh")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let path = String::from_utf8(output.stdout).unwrap();
        path.trim()
            .strip_prefix("build-media-helper: ")
            .unwrap()
            .to_owned()
    })
}

fn host_with_helper() -> wasos_app::Host {
    let host = wasos_app::boot().unwrap();
    host.configure_media_helper(
        helper_binary_path(),
        Duration::from_secs(5),
        2 * 1024 * 1024,
    )
    .unwrap();
    host
}

fn encode_jpeg(color: &str, size: &str) -> Vec<u8> {
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:size={size}"),
            "-frames:v",
            "1",
            "-c:v",
            "mjpeg",
            "-threads:v",
            "1",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn wat_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

#[test]
fn image_pending_then_ready() {
    let host = host_with_helper();
    let encoded = encode_jpeg("red", "64x64");
    let hex = wat_hex(&encoded);
    let session = host.open_session().unwrap();
    let sid = session.id();
    let wasm = wat::parse_str(format!(
        r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32)(result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32)(result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32)(result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "done")
          (data (i32.const 64) "{hex}")
          (func $call (result i32)
            (local $rc i32)
            (memory.fill (i32.const 65024) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 65024) (i64.const 1))
            (i32.store16 (i32.const 65032) (i32.const 42))
            (i64.store (i32.const 65056) (i64.const 64))
            (i64.store (i32.const 65064) (i64.const 64))
            (i32.store (i32.const 65072) (i32.const 64))
            (i32.store (i32.const 65076) (i32.const {}))
            (i32.store (i32.const 65080) (i32.const 32768))
            (i32.store (i32.const 65084) (i32.const 16384))
            (local.set $rc (call $io_submit (i32.const 65024) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (local.set $rc (call $io_poll (i32.const 65088) (i32.const 1)))
            (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i32.const -5))))
            (local.set $rc (i32.load (i32.const 65096)))
            (if (local.get $rc) (then (return (local.get $rc))))
            (i64.store (i32.const 16) (i64.load (i32.const 65112)))
            (i32.wrap_i64 (i64.load (i32.const 65104))))
          (func (export "wasos_init")(param i32 i32)
            (if (call $call)(then unreachable)))
          (func (export "wasos_frame")(param i32)(local $n i32)
            (local.set $n (call $call))
            (if (local.get $n)
              (then
                (if (i32.ne (local.get $n)(i32.const 16384))(then unreachable))
                (if (i32.ne (i32.load (i32.const 16))(i32.const 64))(then unreachable))
                (if (i32.ne (i32.load (i32.const 20))(i32.const 64))(then unreachable))
                (drop (call $log (i32.const 0)(i32.const 4)))))))"#,
        encoded.len()
    ))
    .unwrap();
    let id = host.spawn_abi_app(sid, &wasm, 64, 64).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let step = host.step_abi_app(sid, id, 16, 0, vec![]).unwrap();
        if step.logs.iter().any(|s| s == "done") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for decoded image"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn image_replaced_session_discards_result() {
    let host = host_with_helper();
    let red = encode_jpeg("red", "64x64");
    let blue = encode_jpeg("blue", "64x64");
    let red_hex = wat_hex(&red);
    let blue_hex = wat_hex(&blue);

    // Primera sesión lanza una decodificación de una imagen roja; wasos_init exige pendiente (0).
    let old_session = host.open_session().unwrap();
    let old_sid = old_session.id();
    let old_wasm = wat::parse_str(format!(
        r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32)(result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32)(result i32)))
          (memory (export "memory") 1)
          (data (i32.const 64) "{red_hex}")
          (func $decode (result i32)
            (local $rc i32)
            (memory.fill (i32.const 65024) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 65024) (i64.const 1))
            (i32.store16 (i32.const 65032) (i32.const 42))
            (i64.store (i32.const 65056) (i64.const 64))
            (i64.store (i32.const 65064) (i64.const 64))
            (i32.store (i32.const 65072) (i32.const 64))
            (i32.store (i32.const 65076) (i32.const {}))
            (i32.store (i32.const 65080) (i32.const 32768))
            (i32.store (i32.const 65084) (i32.const 16384))
            (local.set $rc (call $io_submit (i32.const 65024) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (local.set $rc (call $io_poll (i32.const 65088) (i32.const 1)))
            (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i32.const -5))))
            (local.set $rc (i32.load (i32.const 65096)))
            (if (local.get $rc) (then (return (local.get $rc))))
            (i64.store (i32.const 16) (i64.load (i32.const 65112)))
            (i32.wrap_i64 (i64.load (i32.const 65104))))
          (func (export "wasos_init")(param i32 i32)
            (if (call $decode)
              (then unreachable)))
          (func (export "wasos_frame")(param i32)))"#,
        red.len()
    ))
    .unwrap();
    let _old_app = host.spawn_abi_app(old_sid, &old_wasm, 64, 64).unwrap();
    drop(old_session);

    // Segunda sesión solicita una imagen azul; nunca debe recibir los píxeles rojos previos.
    let new_session = host.open_session().unwrap();
    let new_sid = new_session.id();
    let new_wasm = wat::parse_str(format!(
        r#"(module
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32)(result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32)(result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32)(result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "blue")
          (data (i32.const 64) "{blue_hex}")
          (func $call (result i32)
            (local $rc i32)
            (memory.fill (i32.const 65024) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 65024) (i64.const 1))
            (i32.store16 (i32.const 65032) (i32.const 42))
            (i64.store (i32.const 65056) (i64.const 64))
            (i64.store (i32.const 65064) (i64.const 64))
            (i32.store (i32.const 65072) (i32.const 64))
            (i32.store (i32.const 65076) (i32.const {}))
            (i32.store (i32.const 65080) (i32.const 32768))
            (i32.store (i32.const 65084) (i32.const 16384))
            (local.set $rc (call $io_submit (i32.const 65024) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (local.set $rc (call $io_poll (i32.const 65088) (i32.const 1)))
            (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i32.const -5))))
            (local.set $rc (i32.load (i32.const 65096)))
            (if (local.get $rc) (then (return (local.get $rc))))
            (i64.store (i32.const 16) (i64.load (i32.const 65112)))
            (i32.wrap_i64 (i64.load (i32.const 65104))))
          (func (export "wasos_init")(param i32 i32)
            (if (call $call)(then unreachable)))
          (func (export "wasos_frame")(param i32)(local $n i32)(local $r i32)(local $b i32)
            (local.set $n (call $call))
            (if (local.get $n)
              (then
                (if (i32.ne (local.get $n)(i32.const 16384))(then unreachable))
                (local.set $r (i32.load8_u (i32.const 32768)))
                (local.set $b (i32.load8_u (i32.const 32770)))
                (if (i32.le_u (local.get $b)(local.get $r))(then unreachable))
                (drop (call $log (i32.const 0)(i32.const 4)))))))"#,
        blue.len()
    ))
    .unwrap();
    let new_app = host.spawn_abi_app(new_sid, &new_wasm, 64, 64).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let step = host.step_abi_app(new_sid, new_app, 16, 0, vec![]).unwrap();
        if step.logs.iter().any(|s| s == "blue") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for blue image"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
