use wasos_gpu::ProcessGpuService;
use wasos_protocol::{
    GpuBindEntryKind, GpuBindGroupEntry, GpuBridge, GpuBufferUsage, GpuCommand, GpuExecutionBudget,
    GpuHandle, GpuLimits, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
    SessionId, encode_gpu_commands,
};

const VERTEX: &str = r#"
    @vertex fn vs_main(@location(0) pos: vec3f) -> @builtin(position) vec4f {
        return vec4f(pos, 1.0);
    }
"#;

const DRAW: &str = r#"
    @group(0) @binding(0) var<storage, read> counter: u32;
    @fragment fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
        let odd = (u32(pos.x) + u32(pos.y) + counter) & 1u;
        return vec4f(f32(odd), f32(1u - odd), 0.0, 1.0);
    }
"#;

const INCREMENT: &str = r#"
    @group(0) @binding(0) var<storage, read_write> counter: u32;
    @compute @workgroup_size(1) fn cs_main() { counter += 1u; }
"#;

// Conservar ambos destinos en la misma lectura, sin interpolación.
const COMPOSE: &str = r#"
    @group(0) @binding(0) var left_image: texture_2d<f32>;
    @group(0) @binding(1) var right_image: texture_2d<f32>;
    @fragment fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
        let p = vec2i(pos.xy);
        if p.x < 16 { return textureLoad(left_image, p, 0); }
        return textureLoad(right_image, p - vec2i(16, 0), 0);
    }
"#;

fn mixed_passes(early_read: bool) {
    let mut gpu = ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-app").into(),
        vec!["--gpu-child".to_owned()],
        GpuLimits::default(),
        GpuExecutionBudget::default(),
    )
    .unwrap();
    let s = SessionId(1);
    let initial = 6u32;
    let counter = gpu.create_buffer(s, GpuBufferUsage::Storage, 4).unwrap();
    gpu.write_buffer(s, counter, 0, &initial.to_le_bytes())
        .unwrap();
    let [read, write] = [
        GpuBindEntryKind::StorageBufferReadOnly,
        GpuBindEntryKind::StorageBufferReadWrite,
    ]
    .map(|kind| {
        gpu.create_bind_group(
            s,
            &[GpuBindGroupEntry {
                binding: 0,
                kind,
                handle: counter,
            }],
        )
        .unwrap()
    });
    let shader = gpu.create_shader(s, INCREMENT).unwrap();
    let compute = gpu
        .create_compute_pipeline(s, shader, "cs_main", &[write])
        .unwrap();

    let [before, after] = [0, 1].map(|_| {
        gpu.create_render_target(
            s,
            GpuTextureDesc {
                width: 16,
                height: 16,
                format: GpuTextureFormat::Rgba8Unorm,
            },
        )
        .unwrap()
    });
    let textures = gpu
        .create_bind_group(
            s,
            &[(0, before), (1, after)].map(|(binding, handle)| GpuBindGroupEntry {
                binding,
                kind: GpuBindEntryKind::Texture2D,
                handle,
            }),
        )
        .unwrap();
    let [paint, compose] = [(DRAW, read), (COMPOSE, textures)].map(|(fragment, group)| {
        let shader = gpu
            .create_shader(s, &format!("{VERTEX}{fragment}"))
            .unwrap();
        gpu.create_bind_group_pipeline(
            s,
            GpuPipelineDesc {
                shader,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
            &[group],
        )
        .unwrap()
    });

    let vertices: Vec<u8> = [[-1f32, -1.], [3., -1.], [-1., 3.]]
        .into_iter()
        .flat_map(|[x, y]| [x, y, 0., 0., 0., 0.])
        .flat_map(f32::to_le_bytes)
        .collect();
    let buffer = gpu
        .create_buffer(s, GpuBufferUsage::Vertex, vertices.len())
        .unwrap();
    gpu.write_buffer(s, buffer, 0, &vertices).unwrap();
    let draw = |pipeline, bind_group| {
        [
            GpuCommand::SetPipeline(pipeline),
            GpuCommand::SetBindGroup {
                group: 0,
                bind_group,
            },
            GpuCommand::SetVertexBuffer { slot: 0, buffer },
            GpuCommand::Draw {
                vertex_count: 3,
                first_vertex: 0,
                first_instance: 0,
                instance_count: 1,
            },
        ]
    };
    let paint_target = |commands: &mut Vec<GpuCommand>, color| {
        commands.push(GpuCommand::BeginRenderPassOffscreen {
            color,
            depth: GpuHandle(0),
            clear_r: 0.,
            clear_g: 0.,
            clear_b: 1.,
            clear_a: 1.,
        });
        commands.extend(draw(paint, read));
        commands.push(GpuCommand::EndRenderPass);
    };
    let mut commands = Vec::new();
    paint_target(&mut commands, before);
    commands.extend([
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(compute),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: write,
        },
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ]);
    paint_target(&mut commands, after);
    commands.extend(draw(compose, textures));
    let batch = encode_gpu_commands(&commands);
    let started = std::time::Instant::now();
    gpu.submit_commands(s, &batch).unwrap();
    let expected = (initial + 1).to_le_bytes();
    if early_read {
        assert_eq!(gpu.read_buffer(s, counter, 0, 4).unwrap(), expected);
    }
    let pixels = gpu.render_session_offscreen(s, 32, 16).unwrap();
    assert_eq!(gpu.read_buffer(s, counter, 0, 4).unwrap(), expected);
    eprintln!(
        "GQ03 early_read={early_read} elapsed={:?} batch={} rgba={} vram={}",
        started.elapsed(),
        batch.len(),
        pixels.len(),
        gpu.total_vram_bytes()
    );
    assert_eq!(pixels.len(), 32 * 16 * 4);
    for (i, pixel) in pixels.chunks_exact(4).enumerate() {
        let (x, y) = (i % 32, i / 32);
        let value = initial + u32::from(x >= 16);
        let rgba = if (x % 16 + y + value as usize) & 1 == 0 {
            [0, 255, 0, 255]
        } else {
            [255, 0, 0, 255]
        };
        assert_eq!(pixel, rgba, "x={x} y={y} counter={value}");
    }
    gpu.close_session(s);
    assert!(!gpu.session_has_handles(s));
    assert_eq!(gpu.total_vram_bytes(), 0);
}

#[test]
fn gq03_mixed_pass_order() {
    mixed_passes(false);
}

#[test]
fn gq03_early_read_attack() {
    mixed_passes(true);
}

#[test]
fn gq03_main_draw_before_write_attack() {
    let mut gpu = ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-app").into(),
        vec!["--gpu-child".to_owned()],
        GpuLimits::default(),
        GpuExecutionBudget::default(),
    )
    .unwrap();
    let s = SessionId(1);
    let initial = 6u32;
    let counter = gpu.create_buffer(s, GpuBufferUsage::Storage, 4).unwrap();
    gpu.write_buffer(s, counter, 0, &initial.to_le_bytes())
        .unwrap();
    let [read, write] = [
        GpuBindEntryKind::StorageBufferReadOnly,
        GpuBindEntryKind::StorageBufferReadWrite,
    ]
    .map(|kind| {
        gpu.create_bind_group(
            s,
            &[GpuBindGroupEntry {
                binding: 0,
                kind,
                handle: counter,
            }],
        )
        .unwrap()
    });
    let compute_shader = gpu.create_shader(s, INCREMENT).unwrap();
    let compute = gpu
        .create_compute_pipeline(s, compute_shader, "cs_main", &[write])
        .unwrap();
    let [before, after] = [0, 1].map(|_| {
        gpu.create_render_target(
            s,
            GpuTextureDesc {
                width: 16,
                height: 16,
                format: GpuTextureFormat::Rgba8Unorm,
            },
        )
        .unwrap()
    });
    let textures = gpu
        .create_bind_group(
            s,
            &[(0, before), (1, after)].map(|(binding, handle)| GpuBindGroupEntry {
                binding,
                kind: GpuBindEntryKind::Texture2D,
                handle,
            }),
        )
        .unwrap();
    let [paint, compose] = [(DRAW, read), (COMPOSE, textures)].map(|(fragment, group)| {
        let shader = gpu
            .create_shader(s, &format!("{VERTEX}{fragment}"))
            .unwrap();
        gpu.create_bind_group_pipeline(
            s,
            GpuPipelineDesc {
                shader,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
            &[group],
        )
        .unwrap()
    });
    let vertices: Vec<u8> = [[-1f32, -1.], [3., -1.], [-1., 3.]]
        .into_iter()
        .flat_map(|[x, y]| [x, y, 0., 0., 0., 0.])
        .flat_map(f32::to_le_bytes)
        .collect();
    let buffer = gpu
        .create_buffer(s, GpuBufferUsage::Storage, vertices.len())
        .unwrap();
    gpu.write_buffer(s, buffer, 0, &vertices).unwrap();
    let vbuf_rw = gpu
        .create_bind_group(
            s,
            &[GpuBindGroupEntry {
                binding: 0,
                kind: GpuBindEntryKind::StorageBufferReadWrite,
                handle: buffer,
            }],
        )
        .unwrap();
    let vbuf_compute = gpu
        .create_compute_pipeline(s, compute_shader, "cs_main", &[vbuf_rw])
        .unwrap();

    // 1. Dibujo principal leyendo Storage antes de un cómputo que lo modifica.
    let read_then_compute = encode_gpu_commands(&[
        GpuCommand::SetPipeline(paint),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: read,
        },
        GpuCommand::SetVertexBuffer { slot: 0, buffer },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
            first_instance: 0,
            instance_count: 1,
        },
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(compute),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: write,
        },
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ]);
    assert_eq!(
        gpu.submit_commands(s, &read_then_compute),
        Err(wasos_protocol::GpuError::InvalidArgument)
    );

    // 2. Dibujo principal leyendo textura antes de una pasada offscreen que la sobrescribe.
    let read_then_offscreen = encode_gpu_commands(&[
        GpuCommand::SetPipeline(compose),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: textures,
        },
        GpuCommand::SetVertexBuffer { slot: 0, buffer },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
            first_instance: 0,
            instance_count: 1,
        },
        GpuCommand::BeginRenderPassOffscreen {
            color: before,
            depth: GpuHandle(0),
            clear_r: 1.,
            clear_g: 0.,
            clear_b: 0.,
            clear_a: 1.,
        },
        GpuCommand::EndRenderPass,
    ]);
    assert_eq!(
        gpu.submit_commands(s, &read_then_offscreen),
        Err(wasos_protocol::GpuError::InvalidArgument)
    );

    // 3. Dibujo principal leyendo buffer como vértices antes de un cómputo que lo modifica.
    let vbuf_then_compute = encode_gpu_commands(&[
        GpuCommand::SetPipeline(paint),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: read,
        },
        GpuCommand::SetVertexBuffer { slot: 0, buffer },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
            first_instance: 0,
            instance_count: 1,
        },
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(vbuf_compute),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: vbuf_rw,
        },
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ]);
    assert_eq!(
        gpu.submit_commands(s, &vbuf_then_compute),
        Err(wasos_protocol::GpuError::InvalidArgument)
    );

    // Ningún lote rechazado dejó efectos parciales ni envíos en vuelo.
    assert_eq!(gpu.budget_stats().inflight_work, 0);
    assert_eq!(
        gpu.read_buffer(s, counter, 0, 4).unwrap(),
        initial.to_le_bytes()
    );
    gpu.close_session(s);
    assert_eq!(gpu.total_vram_bytes(), 0);
}
