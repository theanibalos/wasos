use super::*;
use wasos_protocol::GpuBridge;
use wasos_protocol::{GpuTextureDesc, GpuTextureFormat::*};

const SHADER: &str = r#"
struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec3f) -> Vertex {
    return Vertex(vec4f(p, 1.), uv.xy);
}
@group(0) @binding(0) var base: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;
"#;

const RGBA_FS: &str = "@fragment fn fs_main(v: Vertex) -> @location(0) vec4f {
             return textureSample(base, smp, v.uv);
        }";

fn quad(svc: &mut GpuService, session: SessionId, planes: &[GpuHandle]) -> Vec<u8> {
    let fs = if planes.len() == 1 {
        RGBA_FS
    } else {
        r#"@group(0) @binding(1) var u: texture_2d<f32>;
        @group(0) @binding(2) var v: texture_2d<f32>;
        @fragment fn fs_main(i: Vertex) -> @location(0) vec4f {
            let y = textureSample(base, smp, i.uv).r;
            let cb = textureSample(u, smp, i.uv).r - 0.5;
            let cr = textureSample(v, smp, i.uv).r - 0.5;
            return vec4f(y+1.402*cr, y-0.344136*cb-0.714136*cr, y+1.772*cb, 1.);
        }"#
    };
    let shader = svc
        .create_shader(session, &format!("{SHADER}{fs}"))
        .unwrap();
    let pipeline = svc
        .create_texture_pipeline(
            session,
            GpuPipelineDesc {
                shader,
                vertex_layout: GpuVertexLayout::Pos3Color3,
                depth_test: false,
                cull_back: false,
                alpha_blend: false,
                line_list: false,
            },
            planes,
        )
        .unwrap();
    let mut vertices = Vec::new();
    for (x, y) in [(0., 0.), (1., 0.), (0., 1.), (0., 1.), (1., 0.), (1., 1.)] {
        for f in [2.0_f32 * x - 1., 1. - 2. * y, 0., x, y, 0.] {
            vertices.extend_from_slice(&f.to_le_bytes());
        }
    }
    let buffer = svc
        .create_buffer(session, GpuBufferUsage::Vertex, vertices.len())
        .unwrap();
    svc.write_buffer(session, buffer, 0, &vertices).unwrap();
    wasos_protocol::encode_gpu_commands(&[
        GpuCommand::SetPipeline(pipeline),
        GpuCommand::SetVertexBuffer { slot: 0, buffer },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 6,
            first_vertex: 0,
        },
    ])
}

#[test]
fn gpu_texture_quad_render() {
    let mut svc = GpuService::new();
    let s = SessionId(1);
    let tex = svc
        .create_texture(
            s,
            GpuTextureDesc {
                width: 2,
                height: 2,
                format: Rgba8Unorm,
            },
        )
        .unwrap();
    let cmds = quad(&mut svc, s, &[tex]);
    svc.submit_commands(s, &cmds).unwrap();
    for pixels in [
        [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
        [37; 16],
    ] {
        svc.write_texture(s, tex, 8, &pixels).unwrap();
        assert_eq!(svc.render_session_offscreen(s, 2, 2).unwrap(), pixels);
    }
    svc.destroy_handle(s, tex).unwrap();
    assert_eq!(svc.submit_commands(s, &cmds), Err(GpuError::InvalidHandle));
    assert_eq!(
        svc.render_session_offscreen(s, 2, 2),
        Err(GpuError::InvalidArgument)
    );
    svc.close_session(s);
    assert_eq!(svc.total_vram_bytes(), 0);

    let mut planes = vec![];
    for (width, height, value) in [(1280, 720, 76), (640, 360, 84), (640, 360, 255)] {
        let handle = svc
            .create_texture(
                s,
                GpuTextureDesc {
                    width,
                    height,
                    format: R8Unorm,
                },
            )
            .unwrap();
        svc.write_texture(s, handle, width, &vec![value; (width * height) as usize])
            .unwrap();
        planes.push(handle);
    }
    assert_eq!(svc.session_vram_bytes(s), 1280 * 720 * 3 / 2);
    let cmds = quad(&mut svc, s, &planes);
    svc.submit_commands(s, &cmds).unwrap();
    let color = svc.render_session_offscreen(s, 1, 1).unwrap();
    assert!(
        color[0] >= 253 && color[1] <= 2 && color[2] <= 2 && color[3] == 255,
        "{color:?}"
    );
    measure_yuv(&mut svc, s, &planes, &cmds);
    svc.close_session(s);
    assert_eq!(svc.active_textures(), 0);
    assert_eq!(svc.total_vram_bytes(), 0);
}

#[test]
fn gpu_texture_vram_and_owner_attack() {
    let limits = GpuLimits::new(16, 20, 36, 4, 2, 2, 4096, 512, 8, 1024).unwrap();
    let mut svc = GpuService::with_limits(limits).unwrap();
    let (a, b) = (SessionId(1), SessionId(2));
    let desc = GpuTextureDesc {
        width: 2,
        height: 2,
        format: Rgba8Unorm,
    };
    let tex = svc.create_texture(a, desc).unwrap();
    svc.create_buffer(a, GpuBufferUsage::Vertex, 4).unwrap();
    let tiny = GpuTextureDesc {
        width: 1,
        height: 1,
        format: R8Unorm,
    };
    assert_eq!(svc.create_texture(a, tiny), Err(GpuError::QuotaExceeded));
    let own = svc.create_texture(b, desc).unwrap();
    assert_eq!(svc.create_texture(b, tiny), Err(GpuError::QuotaExceeded));
    assert_eq!(
        svc.write_texture(b, tex, 8, &[0; 16]),
        Err(GpuError::PermissionDenied)
    );
    assert_eq!(svc.destroy_handle(b, tex), Err(GpuError::PermissionDenied));
    let shader = svc.create_shader(b, &format!("{SHADER}{RGBA_FS}")).unwrap();
    let pipeline = GpuPipelineDesc {
        shader,
        vertex_layout: GpuVertexLayout::Pos3Color3,
        depth_test: false,
        cull_back: false,
        alpha_blend: false,
        line_list: false,
    };
    assert_eq!(
        svc.create_texture_pipeline(b, pipeline, &[tex]),
        Err(GpuError::PermissionDenied)
    );
    let bad = svc
        .create_shader(
            b,
            &format!("{SHADER}{RGBA_FS}").replace("@binding(0)", "@binding(2)"),
        )
        .unwrap();
    assert_eq!(
        svc.create_texture_pipeline(
            b,
            GpuPipelineDesc {
                shader: bad,
                ..pipeline
            },
            &[own]
        ),
        Err(GpuError::ShaderInvalid)
    );
    assert_eq!(svc.active_pipelines(), 0);
    for (stride, len) in [(0, 16), (7, 16), (9, 18), (u32::MAX, 16), (8, 15), (8, 17)] {
        assert_eq!(
            svc.write_texture(a, tex, stride, &vec![0; len]),
            Err(GpuError::InvalidArgument)
        );
    }
    assert_eq!(svc.total_vram_bytes(), 36);
    svc.close_session(a);
    assert_eq!(svc.total_vram_bytes(), 16);
    assert_eq!(
        svc.write_texture(a, tex, 8, &[0; 16]),
        Err(GpuError::InvalidHandle)
    );
    svc.destroy_handle(b, own).unwrap();
    for _ in 0..4 {
        svc.create_texture(b, tiny).unwrap();
    }
    assert_eq!(svc.create_texture(b, tiny), Err(GpuError::QuotaExceeded));
    assert_eq!(
        svc.create_buffer(b, GpuBufferUsage::Vertex, 4),
        Err(GpuError::QuotaExceeded)
    );
    svc.stop();
    assert_eq!(svc.total_vram_bytes(), 0);
    assert_eq!(svc.active_textures(), 0);
}

// Medir solo el caso aislado con --nocapture. El tiempo no condiciona la prueba.
fn measure_yuv(svc: &mut GpuService, s: SessionId, planes: &[GpuHandle], cmds: &[u8]) {
    use std::time::{Duration, Instant};
    let device = svc.state.as_ref().unwrap().device.clone();
    let target = |format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 1280,
                    height: 720,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                texture_binding_view_dimension: None,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let color = target(wgpu::TextureFormat::Rgba8Unorm);
    let depth = target(wgpu::TextureFormat::Depth32Float);
    let mut y = vec![76; 1280 * 720];
    let u = vec![84; 640 * 360];
    let v = vec![255; 640 * 360];
    let mut frame = |value| {
        y.fill(value);
        svc.write_texture(s, planes[0], 1280, &y).unwrap();
        svc.write_texture(s, planes[1], 640, &u).unwrap();
        svc.write_texture(s, planes[2], 640, &v).unwrap();
        svc.submit_commands(s, cmds).unwrap();
        let state = svc.state.as_mut().unwrap();
        let mut encoder = state.device.create_command_encoder(&Default::default());
        encode_session_pass(
            state,
            &mut encoder,
            &color,
            &depth,
            1280,
            720,
            &svc.pending_frames[&s.0],
        );
        assert!(state.queue.submit([encoder.finish()]).is_some());
        state
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    frame(76);
    let ticks = || {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
        Some(fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?)
    };
    let hz = std::process::Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok()?.trim().parse::<f64>().ok());
    let cpu = ticks();
    let start = Instant::now();
    let mut late = 0;
    for n in 0..60 {
        let t = Instant::now();
        frame(76 + n);
        if t.elapsed() > Duration::from_secs_f64(1. / 60.) {
            late += 1;
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let used = cpu
        .zip(ticks())
        .zip(hz)
        .map(|((a, b), hz)| (b - a) as f64 / hz / elapsed);
    assert!(block_on(scope.pop()).is_none());
    assert_eq!(svc.session_vram_bytes(s), 1280 * 720 * 3 / 2 + 6 * 24);
    eprintln!(
        "720p {:?} 60 frames {elapsed:.4}s {:.1} fps, {late} >16.67ms, CPU cores {used:?}",
        device.adapter_info().name,
        60. / elapsed
    );
}
