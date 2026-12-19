use wasos_protocol::{
    GpuBufferUsage, GpuCommand, GpuError, GpuHandle, GpuLimits, GpuPipelineDesc, GpuVertexLayout,
    NativeWindowHandle, decode_gpu_commands, encode_gpu_commands,
};

#[test]
fn gpu_types() {
    let limits = GpuLimits::default();
    assert_eq!(limits.max_buffer_bytes, 16 * 1024 * 1024);
    assert_eq!(limits.max_session_vram_bytes, 32 * 1024 * 1024);
    assert_eq!(limits.max_total_vram_bytes, 128 * 1024 * 1024);

    let custom = GpuLimits::new(4096, 8192, 16384, 4, 2, 2, 4096, 2048, 8, 500).unwrap();
    assert_eq!(custom.max_draw_calls_per_frame, 8);

    assert_eq!(GpuBufferUsage::from_u32(1), Some(GpuBufferUsage::Vertex));
    assert_eq!(GpuBufferUsage::from_u32(2), Some(GpuBufferUsage::Uniform));
    assert_eq!(GpuBufferUsage::from_u32(3), Some(GpuBufferUsage::Index));
    assert_eq!(GpuBufferUsage::from_u32(0), None);

    assert_eq!(
        GpuVertexLayout::from_u32(1).map(|l| l.stride_bytes()),
        Some(24)
    );
    assert_eq!(
        GpuVertexLayout::from_u32(2).map(|l| l.stride_bytes()),
        Some(36)
    );
    assert_eq!(GpuVertexLayout::from_u32(99), None);

    let desc = GpuPipelineDesc {
        shader: GpuHandle(1),
        vertex_layout: GpuVertexLayout::Pos3Normal3Color3,
        depth_test: true,
        cull_back: true,
    };
    assert!(desc.depth_test && desc.cull_back);

    let cmds = [
        GpuCommand::Clear {
            r: 0.1,
            g: 0.2,
            b: 0.3,
            a: 1.0,
        },
        GpuCommand::SetPipeline(GpuHandle(2)),
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: GpuHandle(3),
        },
        GpuCommand::SetUniformBuffer {
            binding: 0,
            buffer: GpuHandle(4),
        },
        GpuCommand::SetIndexBuffer {
            buffer: GpuHandle(5),
        },
        GpuCommand::Draw {
            vertex_count: 36,
            first_vertex: 0,
        },
        GpuCommand::DrawIndexed {
            index_count: 12,
            first_index: 6,
        },
    ];
    let encoded = encode_gpu_commands(&cmds);
    let decoded = decode_gpu_commands(&encoded, &limits).unwrap();
    assert_eq!(decoded, cmds);

    let h = NativeWindowHandle::X11 {
        display: 1,
        window: 2,
    };
    assert_ne!(
        h,
        NativeWindowHandle::Wayland {
            display: 1,
            surface: 2
        }
    );
}

#[test]
fn malformed_gpu_commands() {
    let limits = GpuLimits::new(1024, 2048, 4096, 4, 2, 2, 1024, 128, 2, 100).unwrap();

    // Límites incoherentes
    assert_eq!(
        GpuLimits::new(0, 2048, 4096, 4, 2, 2, 1024, 128, 2, 100),
        Err(GpuError::InvalidLimits)
    );
    assert_eq!(
        GpuLimits::new(4096, 2048, 4096, 4, 2, 2, 1024, 128, 2, 100),
        Err(GpuError::InvalidLimits)
    );
    assert_eq!(
        GpuLimits::new(1024, 8192, 4096, 4, 2, 2, 1024, 128, 2, 100),
        Err(GpuError::InvalidLimits)
    );

    // Stream truncado y opcodes desconocidos
    assert_eq!(
        decode_gpu_commands(&[1, 0, 0], &limits),
        Err(GpuError::MalformedCommandStream)
    );
    assert_eq!(
        decode_gpu_commands(&[99, 0, 0, 0, 0], &limits),
        Err(GpuError::MalformedCommandStream)
    );

    // Color NaN / fuera de [0, 1]
    let nan_clear = encode_gpu_commands(&[GpuCommand::Clear {
        r: f32::NAN,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    }]);
    assert_eq!(
        decode_gpu_commands(&nan_clear, &limits),
        Err(GpuError::MalformedCommandStream)
    );
    let oob_clear = encode_gpu_commands(&[GpuCommand::Clear {
        r: 1.5,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    }]);
    assert_eq!(
        decode_gpu_commands(&oob_clear, &limits),
        Err(GpuError::MalformedCommandStream)
    );

    // Handle nulo, slot != 0, binding != 0
    assert_eq!(
        decode_gpu_commands(
            &encode_gpu_commands(&[GpuCommand::SetPipeline(GpuHandle(0))]),
            &limits
        ),
        Err(GpuError::InvalidHandle)
    );
    assert_eq!(
        decode_gpu_commands(
            &encode_gpu_commands(&[GpuCommand::SetVertexBuffer {
                slot: 1,
                buffer: GpuHandle(1)
            }]),
            &limits
        ),
        Err(GpuError::MalformedCommandStream)
    );
    assert_eq!(
        decode_gpu_commands(
            &encode_gpu_commands(&[GpuCommand::SetUniformBuffer {
                binding: 2,
                buffer: GpuHandle(1)
            }]),
            &limits
        ),
        Err(GpuError::MalformedCommandStream)
    );

    // Exceso de bytes, draw calls y vértices / overflow
    let too_long = vec![0u8; limits.max_cmd_bytes + 1];
    assert_eq!(
        decode_gpu_commands(&too_long, &limits),
        Err(GpuError::QuotaExceeded)
    );

    let too_many_draws = encode_gpu_commands(&[
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
        },
    ]);
    assert_eq!(
        decode_gpu_commands(&too_many_draws, &limits),
        Err(GpuError::QuotaExceeded)
    );

    let overflow_verts = encode_gpu_commands(&[
        GpuCommand::Draw {
            vertex_count: u32::MAX,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            vertex_count: 1,
            first_vertex: 0,
        },
    ]);
    assert_eq!(
        decode_gpu_commands(&overflow_verts, &limits),
        Err(GpuError::QuotaExceeded)
    );
}
