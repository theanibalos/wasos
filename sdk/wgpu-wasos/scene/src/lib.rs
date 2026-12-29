use wasos_sdk::App;
use wgpu_wasos::{Gateway, RENDER, wgpu::*};

const SOURCE: &str = r#"
struct Out { @builtin(position) pos: vec4f, @location(0) color: vec3f }
@vertex fn vs_main(@location(0) pos: vec3f,@location(1) color: vec3f,@builtin(instance_index) i:u32) -> Out {
    var v: Out;
    let col=f32(i%5u)-2.;
    let row=f32(i/5u)-1.;
    let wave=0.25*col+0.4*row;
    let c=cos(wave);
    let s=sin(wave);
    let xy=mat2x2f(c,s,-s,c)*pos.xy;
    v.pos=vec4f(xy+vec2f(0.38*col,0.59*row),pos.z,1.);
    let tint=0.5+0.22*col+0.08*row;
    v.color=mix(vec3f(0.12,0.93,0.86),vec3f(1.,0.35,0.19),tint)*color;
    return v;
}
@fragment fn fs_main(v:Out)->@location(0) vec4f {return vec4f(v.color,1.);}
"#;
struct Scene {
    gpu: Gateway,
    pipeline: RenderPipeline,
    verts: Buffer,
    view: TextureView,
    angle: f32,
    speed: f32,
    aspect: f32,
}
struct Gallery(Option<Scene>);
wasos_sdk::export_app!(Gallery, Gallery(None), std);
impl App for Gallery {
    fn init(&mut self, w: u32, h: u32) {
        let Ok(gpu) = Gateway::open(RENDER, 0, 864) else {
            return;
        };
        let d = &gpu.device;
        let shader = d.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(SOURCE.into()),
        });
        let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 24,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0=>Float32x3,1=>Float32x3],
                })],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: PrimitiveState {
                cull_mode: Some(Face::Back),
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let verts = d.create_buffer(&BufferDescriptor {
            label: None,
            size: 864,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let Ok(view) = gpu.frame_view(w, h) else {
            return;
        };
        self.0 = Some(Scene {
            gpu,
            pipeline,
            verts,
            view,
            angle: 0.6,
            speed: 1.,
            aspect: h as f32 / w.max(1) as f32,
        });
    }
    fn frame(&mut self, dt: u32) {
        let Some(s) = self.0.as_mut() else { return };
        use wasos_sdk::input::Event;
        while let Some(event) = wasos_sdk::input::poll() {
            match event {
                Event::MouseDown { .. } => s.speed = -s.speed,
                Event::Resize { width, height } if width > 0 && height > 0 => {
                    s.aspect = height as f32 / width as f32
                }
                _ => {}
            }
        }
        s.angle += s.speed * dt.min(100) as f32 * 0.001;
        let (sy, cy) = s.angle.sin_cos();
        let (sx, cx) = (s.angle * 0.63).sin_cos();
        let rotate = |[x, y, z]: [f32; 3]| {
            let r = z * cy - x * sy;
            [x * cy + z * sy, y * cx - r * sx, y * sx + r * cx]
        };
        // Seis caras con orden antihorario, compartidas por las quince instancias.
        let mut bytes = [0u8; 864];
        let mut cursor = 0;
        for axis in 0..3 {
            for dir in [-1., 1.] {
                let mut n = [0.; 3];
                n[axis] = dir;
                let [a, b, c] = rotate(n);
                let light = 0.29 + 0.71 * (a * 0.33 + b * 0.75 + c * 0.56).max(0.);
                for (u, v) in [
                    (-1., -1.),
                    (1., -1.),
                    (1., 1.),
                    (-1., -1.),
                    (1., 1.),
                    (-1., 1.),
                ] {
                    let mut point = n;
                    point[(axis + 1) % 3] = u * dir;
                    point[(axis + 2) % 3] = v;
                    let [x, y, z] = rotate(point);
                    let radius = 0.098 / (1. - 0.06 * z);
                    for value in [
                        x * radius * s.aspect.min(1.),
                        y * radius / s.aspect.max(0.6).min(1.),
                        0.5 - z * 0.15,
                        light,
                        light,
                        light,
                    ] {
                        bytes[cursor..cursor + 4].copy_from_slice(&value.to_le_bytes());
                        cursor += 4;
                    }
                }
            }
        }
        s.gpu.queue.write_buffer(&s.verts, 0, &bytes);
        let mut enc = s.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &s.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 0.013,
                            g: 0.022,
                            b: 0.055,
                            a: 1.,
                        }),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&s.pipeline);
            pass.set_vertex_buffer(0, s.verts.slice(..));
            pass.draw(0..36, 0..15);
        }
        s.gpu.queue.submit([enc.finish()]);
    }
}
