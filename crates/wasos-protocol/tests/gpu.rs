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
        alpha_blend: true,
        line_list: false,
    };
    assert!(desc.depth_test && desc.cull_back && desc.alpha_blend && !desc.line_list);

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
            first_instance: 0,
            instance_count: 1,
            vertex_count: 36,
            first_vertex: 0,
        },
        GpuCommand::DrawIndexed {
            first_instance: 0,
            instance_count: 1,
            index_count: 12,
            first_index: 6,
        },
        GpuCommand::SetScissorRect {
            x: 8,
            y: 16,
            width: 64,
            height: 32,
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
        decode_gpu_commands(&[0x82, 3, 0, 1, 0, 0], &limits),
        Err(GpuError::MalformedCommandStream)
    );
    assert_eq!(
        decode_gpu_commands(&[0x82, 5, 0, 99, 0, 0, 0, 0], &limits),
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
            first_instance: 0,
            instance_count: 1,
            vertex_count: 3,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 3,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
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
            first_instance: 0,
            instance_count: 1,
            vertex_count: u32::MAX,
            first_vertex: 0,
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 1,
            first_vertex: 0,
        },
    ]);
    assert_eq!(
        decode_gpu_commands(&overflow_verts, &limits),
        Err(GpuError::QuotaExceeded)
    );
}

#[test]
fn gpu_texture_types() {
    use wasos_protocol::{GpuTextureCommand, GpuTextureDesc, GpuTextureFormat::*};
    let limits = GpuLimits::default();
    for (format, code, size) in [(Rgba8Unorm, 1, 32), (R8Unorm, 2, 8)] {
        let desc = GpuTextureDesc {
            width: 4,
            height: 2,
            format,
        };
        let create = GpuTextureCommand::Create(desc);
        let bytes = create.encode();
        assert_eq!(bytes, [1, 4, 0, 0, 0, 2, 0, 0, 0, code, 0, 0, 0]);
        assert_eq!(GpuTextureCommand::decode(&bytes, &limits), Ok(create));
        let session = limits.max_session_vram_bytes - size;
        let total = limits.max_total_vram_bytes - size;
        assert_eq!(desc.vram_bytes(&limits, session, total), Ok(size));
        for (used, global) in [(session + 1, total), (session, total + 1), (0, usize::MAX)] {
            assert_eq!(
                desc.vram_bytes(&limits, used, global),
                Err(GpuError::QuotaExceeded)
            );
        }
    }
    let plane = GpuTextureDesc {
        width: wasos_protocol::GPU_MAX_TEXTURE_DIMENSION,
        height: wasos_protocol::GPU_MAX_TEXTURE_DIMENSION,
        format: R8Unorm,
    };
    assert_eq!(plane.vram_bytes(&limits, 0, 0), Ok(16 * 1024 * 1024));
    let rgba = GpuTextureCommand::Create(GpuTextureDesc {
        format: Rgba8Unorm,
        ..plane
    });
    assert_eq!(
        GpuTextureCommand::decode(&rgba.encode(), &limits),
        Err(GpuError::QuotaExceeded)
    );
    let write = GpuTextureCommand::Write {
        texture: GpuHandle(9),
        bytes_per_row: 7680,
        byte_len: 7680 * 1080,
    };
    assert_eq!(
        GpuTextureCommand::decode(&write.encode(), &limits),
        Ok(write)
    );
}

#[test]
fn malformed_gpu_texture_commands() {
    use wasos_protocol::{GPU_MAX_TEXTURE_DIMENSION, GpuTextureCommand};
    let limits = GpuLimits::default();
    let decode = |bytes: &[u8]| GpuTextureCommand::decode(bytes, &limits);
    for tag in [1, 2] {
        let mut bytes = vec![tag, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
        assert!(decode(&bytes).is_ok());
        for len in 0..bytes.len() {
            assert_eq!(decode(&bytes[..len]), Err(GpuError::MalformedCommandStream));
        }
        for offset in [1, 5, 9] {
            bytes[offset] = 0;
            assert!(decode(&bytes).is_err());
            bytes[offset] = 1;
        }
        bytes.push(0);
        assert_eq!(decode(&bytes), Err(GpuError::MalformedCommandStream));
    }
    let mut bytes = [1, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
    for offset in [1, 5] {
        for value in [GPU_MAX_TEXTURE_DIMENSION + 1, u32::MAX] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(decode(&bytes), Err(GpuError::QuotaExceeded));
        }
        bytes[offset..offset + 4].copy_from_slice(&1u32.to_le_bytes());
    }
    for format in [3u32, 257, u32::MAX] {
        bytes[9..].copy_from_slice(&format.to_le_bytes());
        assert_eq!(decode(&bytes), Err(GpuError::MalformedCommandStream));
    }
    bytes[0] = 2;
    assert_eq!(decode(&bytes), Err(GpuError::QuotaExceeded));
    bytes[9..].copy_from_slice(&1u32.to_le_bytes());
    bytes[5] = 2;
    assert_eq!(decode(&bytes), Err(GpuError::InvalidArgument));
    let small = GpuLimits {
        max_cmd_bytes: 12,
        ..limits
    };
    assert_eq!(
        GpuTextureCommand::decode(&bytes, &small),
        Err(GpuError::QuotaExceeded)
    );
    bytes[0] = 99;
    assert_eq!(decode(&bytes), Err(GpuError::MalformedCommandStream));
}

#[test]
fn gw02_decode_cost() {
    let limits = GpuLimits::default();
    let clear = GpuCommand::Clear {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    for count in [1, 8] {
        let bytes = encode_gpu_commands(&vec![clear.clone(); count]);
        let start = std::time::Instant::now();
        for _ in 0..100_000 {
            let decoded = decode_gpu_commands(std::hint::black_box(&bytes), &limits).unwrap();
            assert_eq!(std::hint::black_box(decoded).len(), count);
        }
        println!(
            "GW02 decode bytes={} ns/batch={:.2}",
            bytes.len(),
            start.elapsed().as_nanos() as f64 / 100_000.
        );
    }
}

#[test]
fn gw02_batch_boundaries() {
    let limits = GpuLimits::default();
    let mut batch =
        encode_gpu_commands(&[GpuCommand::BeginComputePass, GpuCommand::EndComputePass]);
    assert_eq!(batch, [0x82, 2, 0, 13, 16]);
    let malformed = |bytes: &[u8]| {
        assert_eq!(
            decode_gpu_commands(bytes, &limits),
            Err(GpuError::MalformedCommandStream)
        )
    };
    for n in 0..batch.len() {
        malformed(&batch[..n]);
    }
    malformed(&batch[3..]);
    malformed(&[0x82, 0, 0]);
    for v in 0..=255 {
        if v != 0x82 {
            batch[0] = v;
            malformed(&batch);
        }
    }
    batch[0] = 0x82;
    batch.extend_from_within(..);
    malformed(&batch);
    batch[1] = 7;
    malformed(&batch);
    let mut max = vec![16; limits.max_cmd_bytes];
    max[..3].copy_from_slice(&[0x82, 0xfd, 0xff]);
    assert_eq!(decode_gpu_commands(&max, &limits).unwrap().len(), 65533);
    max.push(16);
    max[1] = 0xfe;
    assert_eq!(
        decode_gpu_commands(&max, &limits),
        Err(GpuError::QuotaExceeded)
    );
}

#[test]
fn cmp01_compute_profile_limits() {
    let profile = GpuLimits::compute_profile().validate().unwrap();
    assert_eq!(profile.max_buffer_bytes, 256 * 1024 * 1024);
    assert_eq!(
        profile.max_session_vram_bytes,
        wasos_protocol::GPU_COMPUTE_MAX_SESSION_VRAM_BYTES
    );
    assert_eq!(
        profile.max_total_vram_bytes,
        wasos_protocol::GPU_COMPUTE_MAX_TOTAL_VRAM_BYTES
    );
    assert_eq!(profile.max_compute_dispatches_per_frame, 256);
    assert_eq!(profile.max_workgroups_per_dim, 4096);
    assert_eq!(profile.max_total_workgroups_per_frame, 262_144);
    assert_eq!(
        GpuLimits::default().with_compute_limits(257, 256, 4096),
        Err(GpuError::InvalidLimits)
    );
    assert_eq!(
        GpuLimits::default().with_compute_limits(8, 4097, 4096),
        Err(GpuError::InvalidLimits)
    );
}

#[test]
fn cmp04_dynamic_compute_profile_scales_to_vram() {
    let gib = 1024u64 * 1024 * 1024;
    // GPU de 32 GiB -> ~27.2 GiB por sesión y más slots de buffers (>16 GiB).
    let p32 = GpuLimits::compute_profile_for_vram(32 * gib)
        .validate()
        .unwrap();
    assert_eq!(p32.max_session_vram_bytes as u64, (32 * gib * 85) / 100);
    assert!(p32.max_session_vram_bytes > 16 * gib as usize);
    assert!(p32.max_total_vram_bytes >= p32.max_session_vram_bytes);
    assert!(p32.max_buffers_per_session >= 1024);

    // GPU de 4 GiB -> ~3.4 GiB por sesión.
    let p4 = GpuLimits::compute_profile_for_vram(4 * gib)
        .validate()
        .unwrap();
    assert_eq!(p4.max_session_vram_bytes as u64, (4 * gib * 85) / 100);
    assert_eq!(p4.max_buffers_per_session, 512);
}

#[test]
fn cmp04_dynamic_compute_profile_bounds_and_fallback_attack() {
    // 0 => fallback conservador a compute_profile().
    assert_eq!(
        GpuLimits::compute_profile_for_vram(0),
        GpuLimits::compute_profile()
    );
    // VRAM diminuta (1 MiB) => acotada al suelo mínimo seguro.
    let tiny = GpuLimits::compute_profile_for_vram(1024 * 1024)
        .validate()
        .unwrap();
    assert_eq!(
        tiny.max_session_vram_bytes,
        wasos_protocol::GPU_COMPUTE_MIN_SESSION_VRAM_BYTES
    );
    assert!(tiny.max_total_vram_bytes >= tiny.max_session_vram_bytes);
    assert!(tiny.max_buffer_bytes <= tiny.max_session_vram_bytes);
    // Valor hostil u64::MAX => sin overflow ni panic, acotado al techo absoluto.
    let huge = GpuLimits::compute_profile_for_vram(u64::MAX)
        .validate()
        .unwrap();
    assert_eq!(
        huge.max_session_vram_bytes,
        wasos_protocol::GPU_COMPUTE_ABSOLUTE_MAX_SESSION_VRAM_BYTES
    );
    assert_eq!(
        huge.max_total_vram_bytes,
        wasos_protocol::GPU_COMPUTE_ABSOLUTE_MAX_TOTAL_VRAM_BYTES
    );
    assert!(huge.max_total_vram_bytes >= huge.max_session_vram_bytes);
}
