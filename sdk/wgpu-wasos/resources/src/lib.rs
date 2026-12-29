use wasos_sdk::App;
use wgpu_wasos::{Error, Gateway, RENDER, VIDEO, wgpu::*};

const SHADER: &str = r#"
struct Params {
    tint: vec4<f32>,
};
@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;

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
    let c = textureSample(tex, smp, in.uv);
    return vec4<f32>(c.rgb * params.tint.rgb, 1.0);
}
"#;

// Quad de pantalla completa (Pos3Uv2: 5 f32 por vértice)
const VERTS: [f32; 30] = [
    -1.0, -1.0, 0.5, 0.0, 1.0,
     1.0, -1.0, 0.5, 1.0, 1.0,
     1.0,  1.0, 0.5, 1.0, 0.0,
    -1.0, -1.0, 0.5, 0.0, 1.0,
     1.0,  1.0, 0.5, 1.0, 0.0,
    -1.0,  1.0, 0.5, 0.0, 0.0,
];

struct ResourcesApp {
    gpu: Option<Gateway>,
    pipe: Option<RenderPipeline>,
    verts: Option<Buffer>,
    bg0: Option<BindGroup>,
    bg1: Option<BindGroup>,
    view: Option<TextureView>,
    depth_view: Option<TextureView>,
    frame: u32,
}

wasos_sdk::export_app!(
    ResourcesApp,
    ResourcesApp {
        gpu: None,
        pipe: None,
        verts: None,
        bg0: None,
        bg1: None,
        view: None,
        depth_view: None,
        frame: 0,
    },
    std
);

impl App for ResourcesApp {
    fn init(&mut self, w: u32, h: u32) {
        let Ok(gpu) = Gateway::open(RENDER, VIDEO, 256) else {
            return;
        };
        let d = &gpu.device;

        // 1. Validar que error_scope captura Validation sin bloquear el dispositivo.
        let scope = d.push_error_scope(ErrorFilter::Validation);
        let _bad = d.create_buffer(&BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scope_err = scope.pop();
        assert!(matches!(
            poll_ready(scope_err),
            Some(wgpu_wasos::wgpu::Error::Validation { .. })
        ));
        assert_eq!(gpu.status(), Ok(()));

        // 2. Recursos válidos: uniform buffer, textura RGBA8 con sub-escritura, sampler, bind groups, depth.
        let shader = d.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(SHADER.into()),
        });
        let bgl0 = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bgl1 = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let uniform = d.create_buffer(&BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tint: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
        gpu.queue
            .write_buffer(&uniform, 0, &tint.map(f32::to_le_bytes).concat());

        let tex = d.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Base verde en 2x2 y sub-actualización a blanco en (0,0) -> solo un pixel cambia,
        // pero con tinte (1,1,1) verificamos renderizado texturizado.
        let green: [u8; 16] = [
            0, 255, 0, 255, 0, 255, 0, 255,
            0, 255, 0, 255, 0, 255, 0, 255,
        ];
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &green,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(2),
            },
            Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
        );
        // Sub-actualización de 1x1 en (1, 0) para ejercitar el buffer sombra.
        gpu.queue.write_texture(
            TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: Origin3d { x: 1, y: 0, z: 0 },
                aspect: TextureAspect::All,
            },
            &[0, 255, 0, 255],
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
        let tex_view = tex.create_view(&Default::default());
        let smp = d.create_sampler(&SamplerDescriptor {
            label: None,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let bg0 = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &bgl0,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let bg1 = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &bgl1,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&tex_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&smp),
                },
            ],
        });

        let depth_tex = d.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());

        let pipe = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&pl),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 20,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32x2],
                })],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let verts = d.create_buffer(&BufferDescriptor {
            label: None,
            size: (VERTS.len() * 4) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&verts, 0, &VERTS.map(f32::to_le_bytes).concat());
        let Ok(view) = gpu.frame_view(w, h) else {
            return;
        };

        // 3. Validar que video_planes sobre handle inválido falla sin invalidar el dispositivo.
        let vp = gpu.video_planes(999);
        assert!(matches!(vp, Err(Error::Unsupported | Error::Invalid)));
        assert_eq!(gpu.status(), Ok(()));

        self.gpu = Some(gpu);
        self.pipe = Some(pipe);
        self.verts = Some(verts);
        self.bg0 = Some(bg0);
        self.bg1 = Some(bg1);
        self.view = Some(view);
        self.depth_view = Some(depth_view);
    }

    fn frame(&mut self, _dt: u32) {
        let (Some(gpu), Some(pipe), Some(verts), Some(bg0), Some(bg1), Some(view), Some(dv)) = (
            self.gpu.as_ref(),
            self.pipe.as_ref(),
            self.verts.as_ref(),
            self.bg0.as_ref(),
            self.bg1.as_ref(),
            self.view.as_ref(),
            self.depth_view.as_ref(),
        ) else {
            return;
        };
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
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: dv,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg0, &[]);
            pass.set_bind_group(1, bg1, &[]);
            pass.set_vertex_buffer(0, verts.slice(..));
            pass.draw(0..6, 0..1);
        }
        gpu.queue.submit([enc.finish()]);
        self.frame += 1;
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
