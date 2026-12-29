use wasos_sdk::App;
use wgpu_wasos::{Error, Gateway, RENDER, VIDEO, wgpu::*};

const YUV_SHADER: &str = r#"
@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var u_tex: texture_2d<f32>;
@group(0) @binding(2) var v_tex: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>) -> VsOut {
    var out: VsOut;
    out.pos = vec4<f32>(pos, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let l = textureSample(y_tex, smp, in.uv).r;
    let cb = textureSample(u_tex, smp, in.uv).r - 0.5;
    let cr = textureSample(v_tex, smp, in.uv).r - 0.5;
    return vec4<f32>(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.0);
}
"#;

const OVERLAY_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec3<f32>, @location(1) color: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.pos = vec4<f32>(pos, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#;

// Quad de pantalla completa (Pos3Uv2)
const QUAD: [f32; 30] = [
    -1.0, -1.0, 0.0, 0.0, 1.0,
     1.0, -1.0, 0.0, 1.0, 1.0,
     1.0,  1.0, 0.0, 1.0, 0.0,
    -1.0, -1.0, 0.0, 0.0, 1.0,
     1.0,  1.0, 0.0, 1.0, 0.0,
    -1.0,  1.0, 0.0, 0.0, 0.0,
];

// Triángulo azul en la esquina superior derecha (Pos3Color3)
const OVERLAY: [f32; 18] = [
    0.2, 0.2, 0.0, 0.0, 0.0, 1.0,
    1.0, 0.2, 0.0, 0.0, 0.0, 1.0,
    1.0, 1.0, 0.0, 0.0, 0.0, 1.0,
];

struct VideoApp {
    gpu: Option<Gateway>,
    view: Option<TextureView>,
    yuv_pipe: Option<RenderPipeline>,
    yuv_bgl: Option<BindGroupLayout>,
    yuv_smp: Option<Sampler>,
    quad_buf: Option<Buffer>,
    overlay_pipe: Option<RenderPipeline>,
    overlay_buf: Option<Buffer>,
    media_handle: i64,
    yuv_bg: Option<BindGroup>,
    attack_mode: bool,
}

wasos_sdk::export_app!(
    VideoApp,
    VideoApp {
        gpu: None,
        view: None,
        yuv_pipe: None,
        yuv_bgl: None,
        yuv_smp: None,
        quad_buf: None,
        overlay_pipe: None,
        overlay_buf: None,
        media_handle: 0,
        yuv_bg: None,
        attack_mode: false,
    },
    std
);

impl App for VideoApp {
    fn init(&mut self, w: u32, h: u32) {
        let Ok(gpu) = Gateway::open(RENDER, VIDEO, 256) else {
            return;
        };
        let d = &gpu.device;
        let Ok(view) = gpu.frame_view(w, h) else {
            return;
        };

        let yuv_shader = d.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(YUV_SHADER.into()),
        });
        let tex_entry = |binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let yuv_bgl = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let yuv_pl = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&yuv_bgl)],
            immediate_size: 0,
        });
        let yuv_pipe = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&yuv_pl),
            vertex: VertexState {
                module: &yuv_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 20,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32x2],
                })],
            },
            fragment: Some(FragmentState {
                module: &yuv_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let yuv_smp = d.create_sampler(&SamplerDescriptor {
            label: None,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let quad_buf = d.create_buffer(&BufferDescriptor {
            label: None,
            size: (QUAD.len() * 4) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&quad_buf, 0, &QUAD.map(f32::to_le_bytes).concat());

        let overlay_shader = d.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(OVERLAY_SHADER.into()),
        });
        let overlay_pipe = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: VertexState {
                module: &overlay_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 24,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            fragment: Some(FragmentState {
                module: &overlay_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let overlay_buf = d.create_buffer(&BufferDescriptor {
            label: None,
            size: (OVERLAY.len() * 4) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&overlay_buf, 0, &OVERLAY.map(f32::to_le_bytes).concat());

        self.gpu = Some(gpu);
        self.view = Some(view);
        self.yuv_pipe = Some(yuv_pipe);
        self.yuv_bgl = Some(yuv_bgl);
        self.yuv_smp = Some(yuv_smp);
        self.quad_buf = Some(quad_buf);
        self.overlay_pipe = Some(overlay_pipe);
        self.overlay_buf = Some(overlay_buf);
    }

    fn frame(&mut self, _dt: u32) {
        let (
            Some(gpu),
            Some(view),
            Some(yuv_pipe),
            Some(yuv_bgl),
            Some(yuv_smp),
            Some(quad_buf),
            Some(overlay_pipe),
            Some(overlay_buf),
        ) = (
            self.gpu.as_ref(),
            self.view.as_ref(),
            self.yuv_pipe.as_ref(),
            self.yuv_bgl.as_ref(),
            self.yuv_smp.as_ref(),
            self.quad_buf.as_ref(),
            self.overlay_pipe.as_ref(),
            self.overlay_buf.as_ref(),
        )
        else {
            return;
        };

        // Recibe `src` del test mediante MouseDown(x = src, y = mode: 0 normal, 1 attack).
        while let Some(ev) = wasos_sdk::input::poll() {
            if let wasos_sdk::input::Event::MouseDown { x, y } = ev {
                self.attack_mode = y != 0;
                if x > 0 {
                    let mh = wasos_sdk::media::open(x as i64);
                    if mh > 0 {
                        self.media_handle = mh;
                    }
                }
            }
        }

        if self.media_handle > 0 && self.yuv_bg.is_none() {
            match gpu.video_planes(self.media_handle) {
                Ok(planes) => {
                    if self.attack_mode {
                        // Ataque: intentar escribir y destruir plano de solo lectura debe fallar dentro de scope.
                        let scope = gpu.device.push_error_scope(ErrorFilter::Validation);
                        gpu.queue.write_texture(
                            TexelCopyTextureInfo {
                                texture: planes.y.texture(),
                                mip_level: 0,
                                origin: Origin3d::ZERO,
                                aspect: TextureAspect::All,
                            },
                            &[0u8; 4],
                            TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(4),
                                rows_per_image: Some(1),
                            },
                            Extent3d {
                                width: 1,
                                height: 1,
                                depth_or_array_layers: 1,
                            },
                        );
                        assert!(matches!(
                            poll_ready(scope.pop()),
                            Some(wgpu_wasos::wgpu::Error::Validation { .. })
                        ));
                        let scope2 = gpu.device.push_error_scope(ErrorFilter::Validation);
                        planes.y.texture().destroy();
                        assert!(matches!(
                            poll_ready(scope2.pop()),
                            Some(wgpu_wasos::wgpu::Error::Validation { .. })
                        ));
                        // Handle ajeno debe fallar con Invalid/Unsupported sin romper el dispositivo.
                        assert!(matches!(
                            gpu.video_planes(999_999),
                            Err(Error::Invalid | Error::Unsupported)
                        ));
                        assert_eq!(gpu.status(), Ok(()));
                        return;
                    }
                    let bg = gpu.device.create_bind_group(&BindGroupDescriptor {
                        label: None,
                        layout: yuv_bgl,
                        entries: &[
                            BindGroupEntry {
                                binding: 0,
                                resource: BindingResource::TextureView(&planes.y),
                            },
                            BindGroupEntry {
                                binding: 1,
                                resource: BindingResource::TextureView(&planes.u),
                            },
                            BindGroupEntry {
                                binding: 2,
                                resource: BindingResource::TextureView(&planes.v),
                            },
                            BindGroupEntry {
                                binding: 3,
                                resource: BindingResource::Sampler(yuv_smp),
                            },
                        ],
                    });
                    self.yuv_bg = Some(bg);
                }
                Err(Error::Unavailable | Error::Unsupported) => {}
                Err(_) => return,
            }
        }

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if let Some(bg) = self.yuv_bg.as_ref() {
                pass.set_pipeline(yuv_pipe);
                pass.set_bind_group(0, bg, &[]);
                pass.set_vertex_buffer(0, quad_buf.slice(..));
                pass.draw(0..6, 0..1);
            }
            pass.set_pipeline(overlay_pipe);
            pass.set_vertex_buffer(0, overlay_buf.slice(..));
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([enc.finish()]);
    }
}

fn poll_ready<F: std::future::Future>(mut fut: F) -> F::Output {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    // SAFETY: el futuro de `pop_error_scope` es `std::future::ready` y no se mueve.
    let pinned = unsafe { std::pin::Pin::new_unchecked(&mut fut) };
    match pinned.poll(&mut cx) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("pop_error_scope devolvió Pending"),
    }
}
