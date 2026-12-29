use wasos_gpu::{GPU_PROVIDER_ID, GpuService};
use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuCommand, GpuError, GpuLimits, GpuPipelineDesc, GpuVertexLayout,
    Provider, SessionId, encode_gpu_commands,
};

const TRIANGLE_WGSL: &str = r#"
struct Uniforms {
    tint: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) col: vec3<f32>,
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec3<f32>,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.pos = vec4<f32>(in.pos, 1.0);
    out.col = in.col * u.tint.xyz;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.col, 1.0);
}
"#;

fn push_f32s(out: &mut Vec<u8>, vals: &[f32]) {
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

#[test]
fn gpu_render_triangle() {
    let mut svc = GpuService::new();
    assert_eq!(svc.id(), GPU_PROVIDER_ID);

    let s1 = SessionId(1);
    let mut verts = Vec::new();
    // Triángulo CCW centrado (cubre el píxel central (32, 32), deja esquinas en clear).
    push_f32s(&mut verts, &[0.0, 0.5, 0.2, 0.0, 1.0, 0.0]);
    push_f32s(&mut verts, &[-0.5, -0.5, 0.2, 0.0, 1.0, 0.0]);
    push_f32s(&mut verts, &[0.5, -0.5, 0.2, 0.0, 1.0, 0.0]);

    let vbuf = svc
        .create_buffer(s1, GpuBufferUsage::Vertex, verts.len())
        .unwrap();
    svc.write_buffer(s1, vbuf, 0, &verts).unwrap();

    let mut uniform_bytes = Vec::new();
    push_f32s(&mut uniform_bytes, &[1.0, 1.0, 1.0, 1.0]);
    let ubuf = svc
        .create_buffer(s1, GpuBufferUsage::Uniform, uniform_bytes.len())
        .unwrap();
    svc.write_buffer(s1, ubuf, 0, &uniform_bytes).unwrap();

    let shader = svc.create_shader(s1, TRIANGLE_WGSL).unwrap();
    let pipeline = svc
        .create_pipeline(
            s1,
            GpuPipelineDesc {
                shader,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: true,
                cull_back: true,
                alpha_blend: false,
                line_list: false,
            },
        )
        .unwrap();

    assert_eq!(svc.active_buffers(), 2);
    assert_eq!(svc.active_shaders(), 1);
    assert_eq!(svc.active_pipelines(), 1);
    assert_eq!(svc.total_vram_bytes(), verts.len() + uniform_bytes.len());

    let stream = encode_gpu_commands(&[
        GpuCommand::Clear {
            r: 0.0,
            g: 0.0,
            b: 1.0,
            a: 1.0,
        },
        GpuCommand::SetPipeline(pipeline),
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: vbuf,
        },
        GpuCommand::SetUniformBuffer {
            binding: 0,
            buffer: ubuf,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 3,
            first_vertex: 0,
        },
    ]);
    svc.submit_commands(s1, &stream).unwrap();

    let rgba = svc.render_session_offscreen(s1, 64, 64).unwrap();
    assert_eq!(rgba.len(), 64 * 64 * 4);

    // Esquina (0, 0): fondo azul de Clear.
    let corner = &rgba[0..4];
    assert!(
        corner[2] > 240 && corner[0] < 15 && corner[1] < 15,
        "corner={corner:?}"
    );

    // Centro (32, 32): triángulo verde.
    let center_idx = (32 * 64 + 32) * 4;
    let center = &rgba[center_idx..center_idx + 4];
    assert!(
        center[1] > 240 && center[0] < 15 && center[2] < 15,
        "center={center:?}"
    );

    svc.close_session(s1);
    assert_eq!(svc.total_vram_bytes(), 0);
    assert_eq!(svc.active_buffers(), 0);
    assert_eq!(svc.active_shaders(), 0);
    assert_eq!(svc.active_pipelines(), 0);
}

#[test]
fn gpu_security_guards() {
    let limits = GpuLimits::new(128, 192, 384, 3, 2, 2, 4096, 512, 8, 1024).unwrap();
    let mut svc = GpuService::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    // 1. Shader WGSL malformado rechazado limpiamente sin pánico.
    assert_eq!(
        svc.create_shader(s1, "esto no es wgsl valido @@@"),
        Err(GpuError::ShaderInvalid)
    );

    // Shader válido sin entry point vs_main -> pipeline rechazado.
    let bad_entry = svc
        .create_shader(
            s1,
            "@fragment fn otro() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }",
        )
        .unwrap();
    assert_eq!(
        svc.create_pipeline(
            s1,
            GpuPipelineDesc {
                shader: bad_entry,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
        ),
        Err(GpuError::ShaderInvalid)
    );

    // Recursos sanos para s1.
    let mut verts = Vec::new();
    push_f32s(&mut verts, &[0.0, 0.5, 0.1, 1.0, 0.0, 0.0]);
    push_f32s(&mut verts, &[-0.5, -0.5, 0.1, 1.0, 0.0, 0.0]);
    push_f32s(&mut verts, &[0.5, -0.5, 0.1, 1.0, 0.0, 0.0]);
    let vbuf = svc
        .create_buffer(s1, GpuBufferUsage::Vertex, verts.len())
        .unwrap();
    svc.write_buffer(s1, vbuf, 0, &verts).unwrap();

    let ubuf = svc.create_buffer(s1, GpuBufferUsage::Uniform, 16).unwrap();
    let mut red_tint = Vec::new();
    push_f32s(&mut red_tint, &[1.0, 1.0, 1.0, 1.0]);
    svc.write_buffer(s1, ubuf, 0, &red_tint).unwrap();

    let sh1 = svc.create_shader(s1, TRIANGLE_WGSL).unwrap();
    let pl1 = svc
        .create_pipeline(
            s1,
            GpuPipelineDesc {
                shader: sh1,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
        )
        .unwrap();

    let vram_before = svc.total_vram_bytes();

    // 2. Aislamiento entre sesiones: s2 no puede escribir, usar ni destruir recursos de s1.
    assert_eq!(
        svc.write_buffer(s2, vbuf, 0, &[0, 0, 0, 0]),
        Err(GpuError::PermissionDenied)
    );
    assert_eq!(
        svc.destroy_handle(s2, vbuf),
        Err(GpuError::PermissionDenied)
    );
    assert_eq!(
        svc.create_pipeline(
            s2,
            GpuPipelineDesc {
                shader: sh1,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
        ),
        Err(GpuError::PermissionDenied)
    );
    let hijack = encode_gpu_commands(&[GpuCommand::SetPipeline(pl1)]);
    assert_eq!(
        svc.submit_commands(s2, &hijack),
        Err(GpuError::PermissionDenied)
    );

    // 3. Cuota VRAM por buffer y por sesión.
    assert_eq!(
        svc.create_buffer(s2, GpuBufferUsage::Vertex, 200),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(
        svc.create_buffer(s1, GpuBufferUsage::Vertex, 128),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(svc.total_vram_bytes(), vram_before);

    // 4. Draw fuera de rango de vértices o sin pipeline.
    let no_pl = encode_gpu_commands(&[GpuCommand::Draw {
        first_instance: 0,
        instance_count: 1,
        vertex_count: 3,
        first_vertex: 0,
    }]);
    assert_eq!(
        svc.submit_commands(s1, &no_pl),
        Err(GpuError::MalformedCommandStream)
    );
    let oob_draw = encode_gpu_commands(&[
        GpuCommand::SetPipeline(pl1),
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: vbuf,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 4,
            first_vertex: 0,
        },
    ]);
    assert_eq!(
        svc.submit_commands(s1, &oob_draw),
        Err(GpuError::InvalidArgument)
    );

    // 5. s1 sigue operando correctamente tras todos los intentos inválidos.
    let ok_cmds = encode_gpu_commands(&[
        GpuCommand::Clear {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
        GpuCommand::SetPipeline(pl1),
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: vbuf,
        },
        GpuCommand::SetUniformBuffer {
            binding: 0,
            buffer: ubuf,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 3,
            first_vertex: 0,
        },
    ]);
    svc.submit_commands(s1, &ok_cmds).unwrap();
    let rgba = svc.render_session_offscreen(s1, 32, 32).unwrap();
    let center = &rgba[(16 * 32 + 16) * 4..(16 * 32 + 16) * 4 + 4];
    assert!(center[0] > 240, "center={center:?}");

    svc.stop();
    assert_eq!(svc.total_vram_bytes(), 0);
}
