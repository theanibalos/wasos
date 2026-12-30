use super::common::mp4::{CHILD_LOCK, FIX_COUNTER, helper_binary, live_children};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use wasos_protocol::VerifiedOrigin;

fn generate_solid_mp4(dir: &Path, name: &str, color: &str) -> PathBuf {
    let out = dir.join(name);
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:s=64x64:r=25"),
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&out)
        .status()
        .expect("ejecutar ffmpeg para MP4 sólido");
    assert!(st.success(), "ffmpeg falló generando {name}");
    out
}

#[test]
fn multi_video_gpu_planes_independent_layout() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-multi-video-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4_red = generate_solid_mp4(&dir, "red.mp4", "red");
    let mp4_blue = generate_solid_mp4(&dir, "blue.mp4", "blue");
    let helper = helper_binary();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("multi.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin.clone(),
            wasos_protocol::AppRoute::parse("/multi.wasm").unwrap(),
        )
        .unwrap()
        .generation;

    let (pb1, src1) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4_red, &helper)
        .unwrap();
    let (pb2, src2) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4_blue, &helper)
        .unwrap();

    let wgsl = "@group(0)@binding(0)var y:texture_2d<f32>;@group(0)@binding(1)var u:texture_2d<f32>;@group(0)@binding(2)var v:texture_2d<f32>;@group(0)@binding(3)var s:sampler;struct O{@builtin(position)p:vec4f,@location(0)t:vec2f}@vertex fn vs_main(@location(0)p:vec3f,@location(1)t:vec3f)->O{return O(vec4f(p,1.),t.xy);}@fragment fn fs_main(i:O)->@location(0)vec4f{let l=textureSample(y,s,i.t).r;let cb=textureSample(u,s,i.t).r-0.5;let cr=textureSample(v,s,i.t).r-0.5;return vec4f(l+1.402*cr,l-0.344136*cb-0.714136*cr,l+1.772*cb,1.);}";
    let enc_verts = |x0: f32, x1: f32| -> String {
        [
            [x0, -1.0, 0.0, 0.0, 1.0, 0.0],
            [x1, -1.0, 0.0, 1.0, 1.0, 0.0],
            [x0, 1.0, 0.0, 0.0, 0.0, 0.0],
            [x1, -1.0, 0.0, 1.0, 1.0, 0.0],
            [x1, 1.0, 0.0, 1.0, 0.0, 0.0],
            [x0, 1.0, 0.0, 0.0, 0.0, 0.0],
        ]
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("\\{b:02x}"))
        .collect()
    };
    let left_verts = enc_verts(-1.0, 0.0);
    let right_verts = enc_verts(0.0, 1.0);

    let wasm = wat::parse_str(format!(
        r#"(module
        (import "wasos_v0" "media_open" (func $mopen (param i64) (result i64)))
        (import "wasos_v0" "media_video_planes" (func $mplanes (param i64 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_texture_pipeline" (func $pipe (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        ;; memory layout:
        ;; 0..20   planes1, 32..52 planes2
        ;; 64..208 left_verts (144B), 208..352 right_verts (144B)
        ;; 352..415 cmd buffer (63B)
        ;; 512..   wgsl
        (global $mh1 (mut i64) (i64.const 0))
        (global $mh2 (mut i64) (i64.const 0))
        (global $p1 (mut i32) (i32.const 0))
        (global $p2 (mut i32) (i32.const 0))
        (global $v1 (mut i32) (i32.const 0))
        (global $v2 (mut i32) (i32.const 0))
        (data (i32.const 64) "{left_verts}")
        (data (i32.const 208) "{right_verts}")
        (data (i32.const 512) "{wgsl}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (local $sh i32)
            (global.set $mh1 (call $mopen (i64.const {src1})))
            (global.set $mh2 (call $mopen (i64.const {src2})))
            (if (i64.le_s (global.get $mh1) (i64.const 0)) (then unreachable))
            (if (i64.le_s (global.get $mh2) (i64.const 0)) (then unreachable))
            (call $ok (call $mplanes (global.get $mh1) (i32.const 0) (i32.const 20)))
            (call $ok (call $mplanes (global.get $mh2) (i32.const 32) (i32.const 20)))
            (local.set $sh (call $shader (i32.const 512) (i32.const {wgsl_len})))
            (global.set $p1 (call $pipe (local.get $sh) (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 3)))
            (global.set $p2 (call $pipe (local.get $sh) (i32.const 1) (i32.const 0) (i32.const 32) (i32.const 3)))
            (global.set $v1 (call $buf (i32.const 1) (i32.const 144)))
            (global.set $v2 (call $buf (i32.const 1) (i32.const 144)))
            (call $ok (call $wbuf (global.get $v1) (i32.const 0) (i32.const 64) (i32.const 144)))
            (call $ok (call $wbuf (global.get $v2) (i32.const 0) (i32.const 208) (i32.const 144)))
            ;; Build 63-byte command buffer at 352
            (i32.store (i32.const 349) (i32.const 0x01003f82))
            (f32.store (i32.const 365) (f32.const 1.0))
            (i32.store8 (i32.const 369) (i32.const 2))
            (i32.store (i32.const 370) (global.get $p1))
            (i32.store8 (i32.const 374) (i32.const 3))
            (i32.store (i32.const 375) (i32.const 0))
            (i32.store (i32.const 379) (global.get $v1))
            (i32.store8 (i32.const 383) (i32.const 6))
            (i32.store (i32.const 384) (i32.const 0x01000006))
            (i32.store (i32.const 388) (i32.const 0))
            (i32.store8 (i32.const 392) (i32.const 2))
            (i32.store (i32.const 393) (global.get $p2))
            (i32.store8 (i32.const 397) (i32.const 3))
            (i32.store (i32.const 398) (i32.const 0))
            (i32.store (i32.const 402) (global.get $v2))
            (i32.store8 (i32.const 406) (i32.const 6))
            (i32.store (i32.const 407) (i32.const 0x01000006))
            (i32.store (i32.const 411) (i32.const 0)))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $submit (i32.const 349) (i32.const 66)))))"#,
        wgsl_len = wgsl.len()
    ))
    .unwrap();

    let app = host.spawn_abi_app(session, &wasm, 64, 32).unwrap();
    let mut ready = false;
    for i in 1..=30u64 {
        let rep = host
            .step_abi_app(session, app, 40, i * 40, Vec::new())
            .unwrap();
        assert!(rep.gpu_submitted);
        let i1 = host.media_playback_info(session, pb1).unwrap();
        let i2 = host.media_playback_info(session, pb2).unwrap();
        if i1.frames_presented > 0 && i2.frames_presented > 0 {
            ready = true;
            break;
        }
    }
    assert!(ready, "ambos vídeos deben presentar al menos 1 frame");
    assert!(
        !host.media_has_active_gpu_playback(session),
        "el host no debe auto-presentar vídeos gestionados por el guest"
    );

    let img = host.render_gpu_offscreen(session, 64, 32).unwrap();
    let left = (16 * 64 + 16) * 4;
    let right = (16 * 64 + 48) * 4;
    assert!(
        img[left] > 180 && img[left + 2] < 60,
        "mitad izquierda debería ser roja: {:?}",
        &img[left..left + 4]
    );
    assert!(
        img[right + 2] > 180 && img[right] < 60,
        "mitad derecha debería ser azul: {:?}",
        &img[right..right + 4]
    );

    host.close_tab(tab).unwrap();
    let pstats = host.media_playback_stats();
    assert_eq!(pstats.active_playbacks, 0);
    assert_eq!(pstats.active_plane_textures, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn media_video_planes_readonly_and_ownership_attack() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-planes-attack-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
    let helper = helper_binary();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("attack.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin.clone(),
            wasos_protocol::AppRoute::parse("/attack.wasm").unwrap(),
        )
        .unwrap()
        .generation;

    let (_pb, src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .unwrap();

    let wasm = wat::parse_str(format!(
        r#"(module
        (import "wasos_v0" "media_open" (func $mopen (param i64) (result i64)))
        (import "wasos_v0" "media_video_planes" (func $mplanes (param i64 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_destroy" (func $gdestroy (param i32) (result i32)))
        (import "wasos_v0" "gpu_write_texture" (func $gwrite (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (local $mh i64)
            (local $y i32)
            (local.set $mh (call $mopen (i64.const {src})))
            (if (i64.le_s (local.get $mh) (i64.const 0)) (then unreachable))
            (call $expect (call $mplanes (local.get $mh) (i32.const 16) (i32.const 20)) (i32.const 0))
            (local.set $y (i32.load (i32.const 16)))
            ;; Planos de vídeo son de solo lectura: ni destruir ni sobrescribir.
            (call $expect (call $gdestroy (local.get $y)) (i32.const -1))
            (call $expect (call $gwrite (local.get $y) (i32.const 64) (i32.const 64) (i32.const 64)) (i32.const -1))
            ;; Handle ajeno/inexistente -> BAD_HANDLE (-3).
            (call $expect (call $mplanes (i64.const 999999) (i32.const 16) (i32.const 20)) (i32.const -3))
            ;; Puntero fuera de memoria -> OOB (-2).
            (call $expect (call $mplanes (local.get $mh) (i32.const 0x7fff0000) (i32.const 20)) (i32.const -2))
            ;; Buffer insuficiente -> INVALID_ARG (-1).
            (call $expect (call $mplanes (local.get $mh) (i32.const 16) (i32.const 12)) (i32.const -1)))
        (func (export "wasos_frame") (param i32)))"#
    ))
    .unwrap();

    let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
    let _ = host.step_abi_app(session, app, 16, 16, Vec::new()).unwrap();
    assert!(!host.media_has_active_gpu_playback(session));

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

fn build_gateway_guest(package: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target/gateway-guest");
    let status = std::process::Command::new(env!("CARGO"))
        .current_dir(&root)
        .args([
            "build",
            "--locked",
            "--manifest-path",
            "sdk/wgpu-wasos/Cargo.toml",
            "-p",
            package,
            "--target",
            "wasm32-unknown-unknown",
            "--release",
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .unwrap();
    assert!(status.success());
    fs::read(
        target
            .join("wasm32-unknown-unknown/release")
            .join(format!("{}.wasm", package.replace('-', "_"))),
    )
    .unwrap()
}

#[test]
fn gw07_video_extension_overlay() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-gw07-ok-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
    let helper = helper_binary();
    let wasm = build_gateway_guest("gateway-video");

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("gw07.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin,
            wasos_protocol::AppRoute::parse("/gw07.wasm").unwrap(),
        )
        .unwrap()
        .generation;
    let (_pb, src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .unwrap();

    let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
    let ev = wasos_protocol::AbiEvent {
        kind: wasos_protocol::AbiEventKind::MouseDown,
        a: src as u32,
        b: 0,
        c: 1,
    };
    let rep = host.step_abi_app(session, app, 16, 16, vec![ev]).unwrap();
    assert!(rep.gpu_submitted);
    let px = host.render_gpu_offscreen(session, 64, 64).unwrap();
    // Esquina inferior izquierda: vídeo rojo. Esquina superior derecha: overlay azul.
    let vid = &px[(48 * 64 + 16) * 4..][..4];
    let ovl = &px[(8 * 64 + 56) * 4..][..4];
    assert!(vid[0] > 180 && vid[2] < 80, "video pixel={vid:?}");
    assert!(ovl[2] > 200 && ovl[0] < 40, "overlay pixel={ovl:?}");

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn gw07_video_plane_attack() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-gw07-atk-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
    let helper = helper_binary();
    let wasm = build_gateway_guest("gateway-video");

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("gw07atk.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin,
            wasos_protocol::AppRoute::parse("/gw07atk.wasm").unwrap(),
        )
        .unwrap()
        .generation;
    let (_pb, src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4, &helper)
        .unwrap();

    let app = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
    let ev = wasos_protocol::AbiEvent {
        kind: wasos_protocol::AbiEventKind::MouseDown,
        a: src as u32,
        b: 1,
        c: 1,
    };
    let rep = host.step_abi_app(session, app, 16, 16, vec![ev]).unwrap();
    assert!(!rep.gpu_submitted);

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_playback_stats().active_plane_textures, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

fn ffmpeg_has_encoder(name: &str) -> bool {
    let Ok(out) = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(name))
}

fn generate_video_mp4(
    dir: &Path,
    name: &str,
    width: u32,
    height: u32,
    fps: u32,
    secs: &str,
    vcodec: &str,
    with_audio: bool,
) -> PathBuf {
    let out = dir.join(name);
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &format!("color=c=blue:s={width}x{height}:r={fps}"),
    ]);
    if with_audio {
        cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    }
    cmd.args(["-t", secs, "-c:v", vcodec, "-pix_fmt", "yuv420p"]);
    if vcodec == "libx264" || vcodec == "libx265" {
        cmd.args(["-preset", "ultrafast"]);
    } else if vcodec == "libaom-av1" {
        cmd.args(["-cpu-used", "8", "-row-mt", "1", "-crf", "40"]);
    } else if vcodec == "libsvtav1" {
        cmd.args(["-preset", "12"]);
    }
    if with_audio {
        cmd.args(["-c:a", "aac", "-ac", "2"]);
    } else {
        cmd.arg("-an");
    }
    cmd.arg(&out);
    let st = cmd.status().expect("ejecutar ffmpeg para muestra MED08");
    assert!(st.success(), "ffmpeg falló generando {name}");
    out
}

#[test]
fn media_4k_playback() {
    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-4k-pb-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let helper = helper_binary();
    let mp4_4k = generate_video_mp4(&dir, "sample_4k.mp4", 3840, 2160, 6, "1", "libx264", true);

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("player4k.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin,
            wasos_protocol::AppRoute::parse("/player4k.wasm").unwrap(),
        )
        .unwrap()
        .generation;

    let app_wasm = wat::parse_str(
        r#"(module
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
    )
    .unwrap();
    let app = host.spawn_abi_app(session, &app_wasm, 64, 36).unwrap();

    let (pb_id, _src) = host
        .media_open_mp4_fixture(session, nav_gen, &mp4_4k, &helper)
        .unwrap();
    let info = host.media_playback_info(session, pb_id).unwrap();
    assert_eq!(info.width, 3840);
    assert_eq!(info.height, 2160);
    assert!(info.plane_handles.is_some());
    let frame_bytes_4k = (3840 * 2160 * 3 / 2) as u64;
    assert!(host.gpu_stats().unwrap().total_vram_bytes >= frame_bytes_4k as usize);

    let mut presented = false;
    let mut last = info;
    let mut time_ms = 0u64;
    for _ in 0..40 {
        time_ms += 40;
        let _ = host
            .step_abi_app(session, app, 40, time_ms, Vec::new())
            .unwrap();
        let _ = host.audio_drain_all(1_920);
        last = host.media_playback_info(session, pb_id).unwrap();
        if last.frames_presented > 0 && last.audio_bytes_copied > 0 && last.clock_ms > 0 {
            presented = true;
            break;
        }
    }
    assert!(
        presented,
        "4K debe presentar frames sincronizados con audio: {last:?}"
    );
    assert!(last.last_presented_pts_ms.is_some());
    assert!(last.video_bytes_copied >= frame_bytes_4k);

    host.close_tab(tab).unwrap();
    let pstats = host.media_playback_stats();
    assert_eq!(pstats.active_playbacks, 0);
    assert_eq!(pstats.active_plane_textures, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);

    // Si el entorno tiene libx265 / AV1, verificar probe + decodificación de 1 frame.
    let mut extra_codecs: Vec<(&str, &str, wasos_protocol::MediaCodec)> = Vec::new();
    if ffmpeg_has_encoder("libx265") {
        extra_codecs.push((
            "sample_hevc.mp4",
            "libx265",
            wasos_protocol::MediaCodec::Hevc,
        ));
    }
    if ffmpeg_has_encoder("libsvtav1") {
        extra_codecs.push((
            "sample_av1.mp4",
            "libsvtav1",
            wasos_protocol::MediaCodec::Av1,
        ));
    } else if ffmpeg_has_encoder("libaom-av1") {
        extra_codecs.push((
            "sample_av1.mp4",
            "libaom-av1",
            wasos_protocol::MediaCodec::Av1,
        ));
    }
    for (fname, enc, expected_codec) in extra_codecs {
        let sample = generate_video_mp4(&dir, fname, 320, 240, 10, "0.5", enc, false);
        let data = fs::read(&sample).unwrap();
        let s = host.open_session().unwrap();
        let hh = host.media_open_helper_session(s.id()).unwrap();
        let probe = host
            .media_probe_mp4_tracks(s.id(), hh, data.len() as u64, &mut |off, len| {
                let end = off
                    .checked_add(len as u64)
                    .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                if end > data.len() as u64 {
                    return Err(wasos_protocol::MediaError::InvalidRange);
                }
                Ok(data[off as usize..end as usize].to_vec())
            })
            .unwrap();
        assert!(
            probe.tracks.iter().any(|t| t.codec == expected_codec),
            "{fname} no reportó códec {expected_codec:?}: {:?}",
            probe.tracks
        );
        let vinfo = host
            .media_open_h264_video(s.id(), hh, data.len() as u64, &mut |off, len| {
                let end = off
                    .checked_add(len as u64)
                    .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                if end > data.len() as u64 {
                    return Err(wasos_protocol::MediaError::InvalidRange);
                }
                Ok(data[off as usize..end as usize].to_vec())
            })
            .unwrap();
        assert_eq!(vinfo.width, 320);
        assert_eq!(vinfo.height, 240);
        match host
            .media_next_video_frame(s.id(), hh, &mut |off, len| {
                let end = off
                    .checked_add(len as u64)
                    .ok_or(wasos_protocol::MediaError::InvalidRange)?;
                if end > data.len() as u64 {
                    return Err(wasos_protocol::MediaError::InvalidRange);
                }
                Ok(data[off as usize..end as usize].to_vec())
            })
            .unwrap()
        {
            wasos_app::VideoFramePoll::Frame(fr) => {
                assert_eq!(fr.data.len(), 320 * 240 * 3 / 2);
                host.media_release_video_frame(
                    s.id(),
                    hh,
                    fr.meta.lease.id,
                    fr.meta.lease.generation,
                )
                .unwrap();
            }
            wasos_app::VideoFramePoll::Eof => panic!("{fname} no decodificó frame"),
        }
        host.media_close_helper_session(s.id(), hh).unwrap();
    }

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}

#[test]
fn media_4k_oversize_attack() {
    use std::os::unix::fs::PermissionsExt;
    use wasos_protocol::MediaError;

    let _guard = CHILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let n = FIX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wasos-4k-atk-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let helper = helper_binary();

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::local("atk4k.wasm").unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let nav_gen = host
        .host_navigate(
            session,
            origin,
            wasos_protocol::AppRoute::parse("/atk4k.wasm").unwrap(),
        )
        .unwrap()
        .generation;

    // Ataque 1: vídeo 4096x2160 por encima del límite de contrato (3840x2160).
    let oversize = generate_video_mp4(
        &dir,
        "oversize_4096.mp4",
        4096,
        2160,
        6,
        "0.5",
        "libx264",
        false,
    );
    let err = host
        .media_open_mp4_fixture(session, nav_gen, &oversize, &helper)
        .expect_err("4096x2160 debe rechazarse por límite de contrato");
    assert!(
        matches!(
            err,
            MediaError::InvalidDimensions | MediaError::QuotaExceeded
        ),
        "error inesperado: {err:?}"
    );
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    // Ataque 2: flujo 4K corrupto / truncado.
    let valid_4k = generate_video_mp4(
        &dir,
        "corrupt_4k.mp4",
        3840,
        2160,
        6,
        "0.5",
        "libx264",
        false,
    );
    let mut bytes = fs::read(&valid_4k).unwrap();
    let half = bytes.len() / 2;
    bytes.truncate(half);
    let corrupt = dir.join("corrupt_4k_trunc.mp4");
    fs::write(&corrupt, &bytes).unwrap();
    assert!(
        host.media_open_mp4_fixture(session, nav_gen, &corrupt, &helper)
            .is_err(),
        "MP4 4K truncado debe rechazarse"
    );
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    // Ataque 3: auxiliar malicioso que envía TAG_VIDEO_FRAME_SHM_OK con capacidad > límite
    // y otro con planos solapados.
    let py = ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .expect("python3 absoluto");
    for (mode, expected) in [
        ("shm-oversize", MediaError::QuotaExceeded),
        ("shm-overlap", MediaError::InvalidRange),
    ] {
        let script = dir.join(format!("atk_{mode}.py"));
        let body = format!(
            r#"#!{py}
import struct, sys
MODE = {mode:?}
MAGIC = b"WM01"
VER = 1
inp = sys.stdin.buffer
out = sys.stdout.buffer
def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        c = inp.read(n - len(buf))
        if not c:
            return None
        buf.extend(c)
    return bytes(buf)
def send(tag, corr, payload):
    out.write(MAGIC + struct.pack("<HBBQI", VER, tag, 0, corr, len(payload)) + payload)
    out.flush()
while True:
    hdr = read_exact(20)
    if not hdr:
        break
    _, _, tag, _, corr, plen = struct.unpack("<4sHBBQI", hdr)
    if plen:
        read_exact(plen)
    if tag == 1:
        send(2, corr, struct.pack("<HI", VER, 64 * 1024))
    elif tag == 12:
        send(13, corr, struct.pack("<IIIIII", 1, 4, 4, 1, 30, 24))
    elif tag == 14:
        cap = 64 * 1024 * 1024 if MODE == "shm-oversize" else 24
        u_off = 0 if MODE == "shm-overlap" else 16
        frame_hdr = struct.pack(
            "<QQIIIIQQQII" + "IIII" * 3,
            1, 1, 1, 4, 4, 1, 0, 0, 1, cap, 3,
            0, 4, 4, 4,
            u_off, 2, 2, 2,
            20, 2, 2, 2,
        )
        send(25, corr, frame_hdr)
    elif tag == 5:
        send(6, corr, b"")
        break
"#
        );
        fs::write(&script, body).unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&script, perms).unwrap();
        host.configure_media_helper(&script, Duration::from_secs(2), 64 * 1024)
            .unwrap();
        let hh = host.media_open_helper_session(session).unwrap();
        host.media_open_h264_video(session, hh, 1024, &mut |_, _| Ok(vec![0]))
            .unwrap();
        assert_eq!(
            host.media_next_video_frame(session, hh, &mut |_, _| Ok(vec![0])),
            Err(expected),
            "{mode} debe rechazarse con {expected:?}"
        );
        assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    }

    // Confirmar que una sesión sana sigue operando tras los ataques.
    let clean = generate_solid_mp4(&dir, "clean_after.mp4", "green");
    let (pb_ok, _) = host
        .media_open_mp4_fixture(session, nav_gen, &clean, &helper)
        .unwrap();
    assert!(host.media_playback_info(session, pb_ok).is_ok());

    host.close_tab(tab).unwrap();
    assert_eq!(host.media_playback_stats().active_playbacks, 0);
    assert_eq!(host.media_stats().unwrap().active_helpers, 0);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
    assert!(live_children().is_empty());
}
