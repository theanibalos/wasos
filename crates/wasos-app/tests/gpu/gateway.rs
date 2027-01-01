use std::time::Instant;
use wasos_protocol::{GpuError, GpuLimits, GpuProfile, Rect, VerifiedOrigin};

#[test]
fn gw03_session_caps() {
    let host = wasos_app::boot_desktop().unwrap();
    let a = host.open_tab(VerifiedOrigin::local("a").unwrap()).unwrap();
    let b = host.open_tab(VerifiedOrigin::local("b").unwrap()).unwrap();
    let s = host.tab_session(a).unwrap();
    let t = host.tab_session(b).unwrap();
    host.grant_session_gpu_limits(t, GpuLimits::heavy_app_profile())
        .unwrap();
    let start = Instant::now();
    for _ in 0..1000 {
        let p = host.gpu_session_profile(s, 1, 1 << 31, 1).unwrap();
        assert_eq!((p.features, p.buffer_bytes), (GpuProfile::RENDER, 16 << 20));
        assert_eq!(
            host.gpu_session_profile(t, 1, 0, 64 << 20)
                .unwrap()
                .buffer_bytes,
            64 << 20
        );
    }
    println!("GW03 ns/profile={}", start.elapsed().as_nanos() / 2000);
    assert_eq!(
        host.gpu_session_profile(s, 1 << 31, 0, 0),
        Err(GpuError::Unavailable)
    );
    assert!(host.remove_gpu());
    assert_eq!(
        host.gpu_session_profile(t, 1, 0, 0),
        Err(GpuError::Unavailable)
    );
    host.close_tab(a).unwrap();
    host.close_tab(b).unwrap();
    host.shutdown();
}

#[test]
fn gw03_forged_caps_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    let a = host
        .open_tab(VerifiedOrigin::local("forge").unwrap())
        .unwrap();
    let s = host.tab_session(a).unwrap();
    host.grant_session_gpu_limits(s, GpuLimits::heavy_app_profile())
        .unwrap();
    let surf = host
        .create_tab_surface(a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(a).unwrap();
    let wasm=wat::parse_str(r#"(module
      (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
      (memory (export "memory") 1)
      (global (export "wasos_gpu_profile") i32 (i32.const 16))
      (func (export "wasos_init")(param i32 i32)
        (if (i32.ne (i32.load (i32.const 20)) (i32.const 67108864)) (then unreachable)))
      (func (export "wasos_frame")(param i32)
        (i32.store (i32.const 20)(i32.const -1))
        (i32.store (i32.const 512)(i32.const 1))
        (i32.store (i32.const 516)(i32.const 16777220))
        (if (i64.ne (call $gpu_create (i32.const 1)(i32.const 512)(i32.const 8))(i64.const -4))(then unreachable))))"#).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    host.revoke_session_gpu_limits(s);
    assert_eq!(
        host.gpu_session_profile(s, 1, 0, 16777220),
        Err(GpuError::Unavailable)
    );
    host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    assert_eq!(host.gpu_session_vram_bytes(s).unwrap(), 0);
    host.close_tab(a).unwrap();
    assert_eq!(
        host.gpu_session_profile(s, 1, 0, 1),
        Err(GpuError::PermissionDenied)
    );
    host.shutdown();
}

fn run_batch(data: &[u8], body: &str, valid: bool, forwarded: bool) {
    let hex: String = data.iter().map(|b| format!("\\{b:02x}")).collect();
    let wasm = wat::parse_str(format!(
        r#"(module
      (import "wasos_v1" "gpu_submit" (func $submit(param i32 i32 i32)(result i64)))
      (memory (export "memory") 2)
      (data (i32.const 0) "{hex}")
      (func (export "wasos_init")(param i32 i32))
      (func (export "wasos_frame")(param i32) {body}))"#
    ))
    .unwrap();
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("raw").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    #[cfg(debug_assertions)]
    wasos_app::Host::sample_gpu_bridge(true);
    let r = host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    #[cfg(debug_assertions)]
    assert_eq!(
        wasos_app::Host::sample_gpu_bridge(false),
        Some(if forwarded { (1, data.len()) } else { (0, 0) })
    );
    assert_eq!(r.gpu_submitted, valid);
    assert_eq!(
        host.gpu_budget_stats().unwrap().command_submissions,
        usize::from(valid)
    );
    if valid {
        let img = host.render_gpu_offscreen(s, 32, 32).unwrap();
        assert_eq!(img.len(), 4096);
        assert!(img.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    }
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gw04_submit_at_limit() {
    use wasos_protocol::{GpuCommand, encode_gpu_commands};
    let red = GpuCommand::Clear {
        r: 1.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    let mut list = vec![red];
    list.extend(vec![
        GpuCommand::SetScissorRect {
            x: 0,
            y: 0,
            width: 32,
            height: 32
        };
        3848
    ]);
    for _ in 0..4 {
        list.push(GpuCommand::SetViewport {
            x: 0.,
            y: 0.,
            width: 32.,
            height: 32.,
            min_depth: 0.,
            max_depth: 1.,
        });
    }
    let data = encode_gpu_commands(&list);
    assert_eq!(data.len(), 65536);
    run_batch(
        &data,
        "(if (i64.ne (call $submit (i32.const 0)(i32.const 65536)(i32.const 0))(i64.const 0))(then unreachable))",
        true,
        true,
    );
}

#[test]
fn gw04_oversize_submit_attack() {
    use wasos_worker::abi_ipc::*;
    let h = AbiRpcHeader::new(
        AbiRpcClass::BulkData,
        AbiRpcKind::BridgeCall,
        OP_BRIDGE_GPU_SUBMIT,
        1,
        65536,
    )
    .unwrap();
    for n in [65537u32, u32::MAX] {
        let mut raw = h.encode();
        raw[16..].copy_from_slice(&n.to_le_bytes());
        let mut cursor = std::io::Cursor::new(raw);
        assert!(matches!(
            AbiRpcFrame::read_from(&mut cursor),
            Err(AbiIpcError::FrameTooLarge { .. })
        ));
        assert_eq!(cursor.position(), 20);
    }
    run_batch(&[0x82,254,255],"(if (i64.ne (call $submit(i32.const 0)(i32.const 65537)(i32.const 0))(i64.const -4))(then unreachable))
        (if (i64.ne (call $submit(i32.const 2147483647)(i32.const 65536)(i32.const 0))(i64.const -10))(then unreachable))
        (if (i64.ne (call $submit(i32.const 0)(i32.const -1)(i32.const 0))(i64.const -1))(then unreachable))",false,false);
}

fn guest(package: &str) -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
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
    let bytes = std::fs::read(
        target
            .join("wasm32-unknown-unknown/release")
            .join(format!("{}.wasm", package.replace('-', "_"))),
    )
    .unwrap();
    println!("{package} {} bytes", bytes.len());
    bytes
}

#[test]
fn gw05_wgpu_triangle() {
    triangle(false);
}
#[test]
fn gw06_instanced_scene() {
    triangle(true);
}

fn triangle(compare: bool) {
    use wasos_protocol::{AbiEvent, AbiEventKind};
    let bytes = guest("gateway-triangle");
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("triangle").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let start = Instant::now();
    let app = host.spawn_abi_app(s, &bytes, 64, 64).unwrap();
    println!("GW05 open={:?}", start.elapsed());
    let input = AbiEvent {
        kind: AbiEventKind::MouseDown,
        a: 32,
        b: 32,
        c: 1,
    };
    let mut last = None;
    for i in 0..if compare { 2 } else { 1 } {
        let events = if i == 0 {
            std::slice::from_ref(&input)
        } else {
            &[]
        };
        #[cfg(debug_assertions)]
        wasos_app::Host::sample_gpu_bridge(true);
        let start = Instant::now();
        let r = host
            .step_interactive_session_with_events(s, app, surf, 16, (i + 1) * 16, events)
            .unwrap();
        println!(
            "GW05 frame={:?} stats={:?}",
            start.elapsed(),
            host.gpu_stats()
        );
        assert!(r.gpu_submitted);
        #[cfg(debug_assertions)]
        assert_eq!(
            wasos_app::Host::sample_gpu_bridge(false),
            Some((1, if i == 0 { 52 } else { 43 }))
        );
        assert_eq!(host.gpu_budget_stats().unwrap().command_submissions, 1);
        let pixels = host.render_gpu_offscreen(s, 64, 64).unwrap();
        for x in [16, 48] {
            assert_eq!(&pixels[(32 * 64 + x) * 4..][..4], &[0, 255, 0, 255]);
        }
        assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
        if let Some(prev) = last {
            assert_eq!(pixels, prev);
        }
        last = Some(pixels);
    }
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gw05_unsupported_descriptor_attack() {
    let bytes = guest("gateway-attack");
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("attack").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let before = host.gpu_stats().unwrap();
    let app = host.spawn_abi_app(s, &bytes, 64, 64).unwrap();
    assert!(
        !host
            .step_interactive_session(s, app, surf, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    assert_eq!(host.gpu_stats().unwrap(), before);
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gw06_instance_overflow_attack() {
    use wasos_protocol::{GpuCommand, decode_gpu_commands, encode_gpu_commands};
    let draw = |first_instance, instance_count| GpuCommand::DrawIndexed {
        first_index: 0,
        index_count: 10000,
        first_instance,
        instance_count,
    };
    for list in [
        vec![draw(255, 2)],
        vec![draw(u32::MAX, 2)],
        vec![draw(0, 201)],
        vec![draw(0, 101); 2],
    ] {
        assert_eq!(
            decode_gpu_commands(&encode_gpu_commands(&list), &GpuLimits::default()),
            Err(GpuError::QuotaExceeded)
        );
    }
    assert_eq!(
        decode_gpu_commands(&encode_gpu_commands(&[draw(0, 0)]), &GpuLimits::default()),
        Err(GpuError::MalformedCommandStream)
    );
    run_batch(
        &encode_gpu_commands(&[draw(0, 201)]),
        "(if (i64.ne (call $submit(i32.const 0)(i32.const 12)(i32.const 0))(i64.const -4))(then unreachable))",
        false,
        true,
    );
}

#[test]
fn gw06_interactive_3d() {
    let bytes = guest("gateway-scene");
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("cubes").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 320, 180).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let app = host.spawn_abi_app(s, &bytes, 320, 180).unwrap();
    let mut frames = vec![];
    for frame in 1..=3 {
        let click = wasos_protocol::AbiEvent {
            kind: wasos_protocol::AbiEventKind::MouseDown,
            a: 160,
            b: 90,
            c: 1,
        };
        let events = if frame == 3 {
            std::slice::from_ref(&click)
        } else {
            &[]
        };
        #[cfg(debug_assertions)]
        wasos_app::Host::sample_gpu_bridge(true);
        assert!(
            host.step_interactive_session_with_events(s, app, surf, 64, frame * 64, events)
                .unwrap()
                .gpu_submitted
        );
        #[cfg(debug_assertions)]
        // write_buffer (872 B) + submit instanciado (43 B)
        assert_eq!(wasos_app::Host::sample_gpu_bridge(false), Some((2, 915)));
        let pixels = host.render_gpu_offscreen(s, 320, 180).unwrap();
        for y in [37, 90, 143] {
            for x in [38, 99, 160, 221, 282] {
                let i = (y * 320 + x) * 4;
                assert_ne!(&pixels[i..i + 4], &pixels[..4]);
            }
        }
        frames.push(pixels);
    }
    assert!(frames[0] != frames[1]);
    let changed = frames[0]
        .iter()
        .zip(&frames[2])
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        changed < 128,
        "al invertir el giro difieren {changed} componentes"
    );
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gw08_device_lost_submit_reload() {
    let bytes = guest("gateway-triangle");
    let host = wasos_app::boot_desktop().unwrap();
    let mut previous = None;
    for cycle in 0..2 {
        let tab = host
            .open_tab(VerifiedOrigin::local("reload").unwrap())
            .unwrap();
        let s = host.tab_session(tab).unwrap();
        assert_ne!(previous, Some(s));
        previous = Some(s);
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let app = host.spawn_abi_app(s, &bytes, 64, 64).unwrap();
        assert!(
            host.step_interactive_session(s, app, surf, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        let pixels = host.render_gpu_offscreen(s, 64, 64).unwrap();
        assert_eq!(&pixels[(32 * 64 + 16) * 4..][..4], &[0, 255, 0, 255]);
        if cycle == 0 {
            assert!(host.kill_gpu_child());
            let start = Instant::now();
            for frame in 2..=3 {
                #[cfg(debug_assertions)]
                wasos_app::Host::sample_gpu_bridge(true);
                assert!(
                    !host
                        .step_interactive_session(s, app, surf, 16, frame * 16)
                        .unwrap()
                        .gpu_submitted
                );
                #[cfg(debug_assertions)]
                assert_eq!(
                    wasos_app::Host::sample_gpu_bridge(false),
                    Some(if frame == 2 { (1, 43) } else { (0, 0) })
                );
            }
            println!("GW08 pérdida y segundo intento {:?}", start.elapsed());
        }
        host.close_tab(tab).unwrap();
        assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
        host.recover_gpu_child();
    }
    host.shutdown();
}

#[test]
fn gw10_retired_protocol_attack() {
    for version in [0x81, 0x80, 0xff] {
        let mut bytes = [0u8; 20];
        bytes[..4].copy_from_slice(&[version, 17, 0, 1]);
        run_batch(
            &bytes,
            "(if (i64.ne (call $submit(i32.const 0)(i32.const 20)(i32.const 0))(i64.const -1))(then unreachable))",
            false,
            false,
        );
    }
}

#[test]
fn gw04_session_limit_before_dispatch() {
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("quota").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let wasm = wat::parse_str(
        r#"(module
     (import "wasos_v1" "gpu_submit" (func $submit(param i32 i32 i32)(result i64)))
     (memory (export "memory") 1)
     (data (i32.const 0) "\82\11\00\01")
     (func (export "wasos_init")(param i32 i32))
     (func (export "wasos_frame")(param i32)
      (if (i64.ne (call $submit(i32.const 0)(i32.const 20)(i32.const 0))(i64.const -4))(then unreachable))))"#,
    )
    .unwrap();
    let app = host.spawn_abi_app(s, &wasm, 64, 64).unwrap();
    host.grant_session_gpu_limits(
        s,
        GpuLimits {
            max_cmd_bytes: 19,
            ..GpuLimits::default()
        },
    )
    .unwrap();
    #[cfg(debug_assertions)]
    wasos_app::Host::sample_gpu_bridge(true);
    assert!(
        !host
            .step_interactive_session(s, app, surf, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    #[cfg(debug_assertions)]
    assert_eq!(wasos_app::Host::sample_gpu_bridge(false), Some((0, 0)));
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gw08_stale_completion_attack() {
    let bytes = guest("gateway-triangle");
    let host = wasos_app::boot_desktop().unwrap();
    let t1 = host
        .open_tab(VerifiedOrigin::local("gen1").unwrap())
        .unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(t1).unwrap();
    let app1 = host.spawn_abi_app(s1, &bytes, 64, 64).unwrap();
    assert!(
        host.step_interactive_session(s1, app1, surf1, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    // Matar el auxiliar y reabrir una segunda sesión sana en la nueva generación.
    assert!(host.kill_gpu_child());
    host.close_tab(t1).unwrap();
    host.recover_gpu_child();

    let t2 = host
        .open_tab(VerifiedOrigin::local("gen2").unwrap())
        .unwrap();
    let s2 = host.tab_session(t2).unwrap();
    assert_ne!(s1, s2);
    let surf2 = host
        .create_tab_surface(t2, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(t2).unwrap();
    let app2 = host.spawn_abi_app(s2, &bytes, 64, 64).unwrap();
    // La sesión antigua no puede recibir envíos ni consultar perfil tras cerrar.
    assert_eq!(
        host.gpu_session_profile(s1, 1, 0, 1),
        Err(GpuError::PermissionDenied)
    );
    assert!(
        host.step_interactive_session(s2, app2, surf2, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    let px = host.render_gpu_offscreen(s2, 64, 64).unwrap();
    assert_eq!(&px[(32 * 64 + 16) * 4..][..4], &[0, 255, 0, 255]);
    host.close_tab(t2).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gw08b_wgpu_resources_and_error_scope() {
    let bytes = guest("gateway-resources");
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("resources").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let app = host.spawn_abi_app(s, &bytes, 64, 64).unwrap();
    assert!(
        host.step_interactive_session(s, app, surf, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    let px = host.render_gpu_offscreen(s, 64, 64).unwrap();
    assert_eq!(&px[(32 * 64 + 32) * 4..][..4], &[0, 255, 0, 255]);
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gw08b_wgpu_resource_quota_and_invalid_layout_attack() {
    let bytes = guest("gateway-attack");
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("attack-res").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let before = host.gpu_stats().unwrap();
    let app = host.spawn_abi_app(s, &bytes, 64, 64).unwrap();
    assert!(
        !host
            .step_interactive_session(s, app, surf, 16, 16)
            .unwrap()
            .gpu_submitted
    );
    assert_eq!(host.gpu_stats().unwrap(), before);
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gw10_current_clients() {
    let sdk_src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/wasos-sdk/src/lib.rs"),
    )
    .unwrap();
    assert!(sdk_src.contains("#[doc(hidden)]\npub mod gpu {"));
    let host = wasos_app::boot_desktop().unwrap();
    for pkg in [
        "gateway-triangle",
        "gateway-scene",
        "gateway-resources",
        "gateway-video",
    ] {
        let bytes = guest(pkg);
        let tab = host.open_tab(VerifiedOrigin::local(pkg).unwrap()).unwrap();
        let s = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 160, 120).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let app = host.spawn_abi_app(s, &bytes, 160, 120).unwrap();
        assert!(
            host.step_interactive_session(s, app, surf, 16, 16)
                .unwrap()
                .gpu_submitted,
            "{pkg} no envió comandos GPU"
        );
        host.close_tab(tab).unwrap();
        assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    }
    host.shutdown();
}
