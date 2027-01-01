use wasos_protocol::{
    GPU_MAX_ASYNC_READS_PER_SESSION, GPU_MAX_READBACK_BYTES, GpuEffectiveCaps, GpuError, GpuLimits,
    Rect, VerifiedOrigin,
};

#[test]
fn gq06_effective_caps() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq06-caps").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let normal = host.gpu_effective_caps(s).unwrap();
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_RENDER, 0);
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_COMPUTE, 0);
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_STORAGE, 0);
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_READBACK, 0);
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_ASYNC_COMPLETION, 0);
    assert_ne!(normal.operations & GpuEffectiveCaps::OP_ASYNC_READ, 0);
    assert_eq!(
        normal.texture_sample_formats,
        GpuEffectiveCaps::FMT_RGBA8_UNORM | GpuEffectiveCaps::FMT_R8_UNORM
    );
    assert_eq!(
        normal.texture_write_formats,
        GpuEffectiveCaps::FMT_RGBA8_UNORM | GpuEffectiveCaps::FMT_R8_UNORM
    );
    assert_eq!(
        normal.render_target_depth_formats,
        GpuEffectiveCaps::FMT_DEPTH32_FLOAT
    );
    assert_eq!(normal.max_buffer_bytes, 16 << 20);
    assert!(normal.max_uniform_bind_bytes <= normal.max_buffer_bytes);
    assert!(normal.max_storage_bind_bytes <= normal.max_buffer_bytes);
    assert!(normal.max_uniform_bind_bytes < normal.max_storage_bind_bytes);
    assert_eq!(normal.max_readback_bytes, GPU_MAX_READBACK_BYTES as u32);
    assert_eq!(
        normal.max_async_reads_per_session,
        GPU_MAX_ASYNC_READS_PER_SESSION as u32
    );

    // El guest exporta `wasos_gpu_caps` y lee su copia sin invocar `gpu_caps` por dibujo.
    let wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_caps" (func $caps (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (global (export "wasos_gpu_caps") i32 (i32.const 0))
        (func (export "wasos_init") (param i32 i32)
            (if (i32.ne (call $caps (i32.const 256) (i32.const {sz})) (i32.const {sz}))
                (then unreachable))
            ;; La instantánea inicial debe coincidir byte a byte en `max_buffer_bytes` (offset 20).
            (if (i64.ne (i64.load (i32.const 20)) (i64.load (i32.const 276)))
                (then unreachable))
            ;; Guardar max_buffer_bytes normal en offset 512.
            (i64.store (i32.const 512) (i64.load (i32.const 20))))
        (func (export "wasos_frame") (param i32)
            ;; Copiar lo que el host actualizó automáticamente al inicio del turno en offset 520..536.
            (i64.store (i32.const 520) (i64.load (i32.const 20)))
            (i64.store (i32.const 528) (i64.load (i32.const 128))))
        (func (export "wasos_buf_cap") (result i64) (i64.load (i32.const 520))))"#,
        sz = GpuEffectiveCaps::BYTES
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // Turno 1: perfil normal
    host.step_interactive_session(s, app, surf, 16, 16).unwrap();

    // Turno 2: subir a heavy_app_profile y verificar actualización de revisión y límites.
    host.grant_session_gpu_limits(s, GpuLimits::heavy_app_profile())
        .unwrap();
    let heavy = host.gpu_effective_caps(s).unwrap();
    assert!(heavy.revision > normal.revision);
    assert_eq!(heavy.max_buffer_bytes, 64 << 20);
    assert_eq!(
        heavy.max_compute_dispatches_per_turn,
        GpuLimits::heavy_app_profile().max_compute_dispatches_per_frame as u32
    );
    #[cfg(debug_assertions)]
    wasos_gpu::ProcessGpuService::sample_ipc(true);
    host.step_interactive_session(s, app, surf, 16, 32).unwrap();
    #[cfg(debug_assertions)]
    {
        let (calls, _, _) = wasos_gpu::ProcessGpuService::sample_ipc(false).unwrap();
        assert_eq!(
            calls, 0,
            "consultar capacidades no debe ir al hijo por dibujo"
        );
    }

    // Turno 3: subir a compute_profile y comparar.
    host.enable_session_compute_gpu_profile(s).unwrap();
    let compute = host.gpu_effective_caps(s).unwrap();
    assert!(compute.revision > heavy.revision);
    assert_eq!(compute.max_buffer_bytes, 256 << 20);
    assert_eq!(
        compute.max_compute_dispatches_per_turn,
        GpuLimits::compute_profile().max_compute_dispatches_per_frame as u32
    );
    assert!(compute.max_session_vram_bytes > heavy.max_session_vram_bytes);
    host.step_interactive_session(s, app, surf, 16, 48).unwrap();

    // Turno 4: revocar a normal y verificar vuelta atrás.
    host.revoke_session_gpu_limits(s);
    let reverted = host.gpu_effective_caps(s).unwrap();
    assert!(reverted.revision > compute.revision);
    assert_eq!(reverted.max_buffer_bytes, normal.max_buffer_bytes);
    assert_eq!(
        reverted.max_session_vram_bytes,
        normal.max_session_vram_bytes
    );
    host.step_interactive_session(s, app, surf, 16, 64).unwrap();

    // Comprobar que el host expone Unavailable al retirar el proveedor GPU.
    assert!(host.remove_gpu());
    assert_eq!(host.gpu_effective_caps(s), Err(GpuError::Unavailable));
    // Con el proveedor retirado, el guest recibe una instantánea con operaciones = 0.
    let no_gpu_wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_caps" (func $caps (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32)
            (if (i32.ne (call $caps (i32.const 0) (i32.const {sz})) (i32.const {sz}))
                (then unreachable))
            (if (i32.ne (i32.load (i32.const 0)) (i32.const 0))
                (then unreachable))
            (if (i64.ne (i64.load (i32.const 20)) (i64.const 0))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#,
        sz = GpuEffectiveCaps::BYTES
    );
    let no_gpu_app = host
        .spawn_abi_app(s, &wat::parse_str(no_gpu_wat).unwrap(), 32, 32)
        .unwrap();
    host.step_interactive_session(s, no_gpu_app, surf, 16, 80)
        .unwrap();

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq06_stale_caps_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab_a = host
        .open_tab(VerifiedOrigin::local("gq06-a").unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::local("gq06-b").unwrap())
        .unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_a).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();

    // La sesión B consume VRAM; la instantánea de A (una vez abierto el dispositivo)
    // no debe cambiar ni filtrar memoria ajena.
    let alloc_b = wat::parse_str(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 512) (local.get $u))
            (i32.store (i32.const 516) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
        (func (export "wasos_init") (param i32 i32)
            (if (i32.le_s (call $buf (i32.const 1) (i32.const 1048576)) (i32.const 0))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#,
    )
    .unwrap();
    host.activate_tab(tab_b).unwrap();
    let app_b = host.spawn_abi_app(sb, &alloc_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b, surf_b, 16, 16)
        .unwrap();
    assert!(host.gpu_session_vram_bytes(sb).unwrap() >= 1048576);
    let caps_a_before = host.gpu_effective_caps(sa).unwrap();
    // Reservar otro MiB en B: la instantánea de A debe permanecer idéntica byte a byte.
    let app_b2 = host.spawn_abi_app(sb, &alloc_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b2, surf_b, 16, 32)
        .unwrap();
    assert!(host.gpu_session_vram_bytes(sb).unwrap() >= 2 * 1048576);
    let caps_a_after = host.gpu_effective_caps(sa).unwrap();
    assert_eq!(caps_a_before.encode(), caps_a_after.encode());

    // El guest adultera su instantánea y reutiliza una copia previa tras revocar el perfil pesado.
    host.grant_session_gpu_limits(sa, GpuLimits::heavy_app_profile())
        .unwrap();
    let forge_wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_caps" (func $caps (param i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (global (export "wasos_gpu_caps") i32 (i32.const 0))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 512) (local.get $u))
            (i32.store (i32.const 516) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
        (func (export "wasos_init") (param i32 i32)
            ;; Confirmar que inicialmente ve heavy_app_profile (64 MiB).
            (if (i64.ne (i64.load (i32.const 20)) (i64.const 67108864)) (then unreachable))
            ;; Guardar copia de la instantánea antigua y adulterarla en offset 256.
            (drop (call $caps (i32.const 256) (i32.const {sz})))
            (i64.store (i32.const 276) (i64.const 536870912)))
        (func (export "wasos_frame") (param i32)
            ;; Adulterar también wasos_gpu_caps en su memoria.
            (i64.store (i32.const 20) (i64.const 536870912))
            ;; Pedir un buffer de 32 MiB (válido en heavy, prohibido en normal): debe fallar con -4.
            (if (i32.ne (call $buf (i32.const 1) (i32.const 33554432)) (i32.const -4))
                (then unreachable))
            ;; Tampoco debe devolver error distinto si pide 16 MiB + 4 B.
            (if (i32.ne (call $buf (i32.const 1) (i32.const 16777220)) (i32.const -4))
                (then unreachable))))"#,
        sz = GpuEffectiveCaps::BYTES
    );
    host.activate_tab(tab_a).unwrap();
    let app_a = host
        .spawn_abi_app(sa, &wat::parse_str(forge_wat).unwrap(), 32, 32)
        .unwrap();
    host.revoke_session_gpu_limits(sa);
    host.step_interactive_session(sa, app_a, surf_a, 16, 32)
        .unwrap();
    assert_eq!(host.gpu_session_vram_bytes(sa).unwrap(), 0);

    // Verificar que los bytes codificados no filtran identificadores físicos conocidos ni VRAM ajena.
    let encoded = caps_a_after.encode();
    assert_eq!(encoded.len(), GpuEffectiveCaps::BYTES);
    assert_eq!(GpuEffectiveCaps::decode(&encoded), Some(caps_a_after));
    assert_eq!(
        GpuEffectiveCaps::decode(&encoded[..encoded.len() - 1]),
        None
    );

    host.close_tab(tab_a).unwrap();
    host.close_tab(tab_b).unwrap();
    host.shutdown();
}
