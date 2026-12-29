use std::sync::atomic::{AtomicU32, Ordering};
use wasos_sdk::App;
static LOST: AtomicU32 = AtomicU32::new(0);
use wgpu_wasos::{Gateway, RENDER, wgpu::*};

include!("../geometry.rs");
struct Scene {
    gpu: Gateway,
    pipeline: RenderPipeline,
    verts: Buffer,
    view: TextureView,
}
struct Triangle(Option<Scene>);
wasos_sdk::export_app!(Triangle, Triangle(None), std);
impl App for Triangle {
    fn init(&mut self, w: u32, h: u32) {
        let Ok(gpu) = Gateway::open(RENDER, 0, 72) else {
            return;
        };
        let d = &gpu.device;
        d.set_device_lost_callback(|_, _| {
            LOST.fetch_add(1, Ordering::Relaxed);
        });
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
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let verts = d.create_buffer(&BufferDescriptor {
            label: None,
            size: 72,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&verts, 0, &POINTS.map(f32::to_le_bytes).concat());
        let Ok(view) = gpu.frame_view(w, h) else {
            return;
        };
        self.0 = Some(Scene {
            gpu,
            pipeline,
            verts,
            view,
        });
    }
    fn frame(&mut self, _dt: u32) {
        let Some(s) = self.0.as_ref() else { return };
        let mut enc = s.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &s.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&s.pipeline);
            pass.set_vertex_buffer(0, s.verts.slice(..));
            if wasos_sdk::input::poll().is_some() {
                pass.draw(0..3, 0..1);
                pass.draw(0..3, 1..2);
            } else {
                pass.draw(0..3, 0..2);
            }
        }
        s.gpu.queue.submit([enc.finish()]);
        if s.gpu.status().is_err() {
            assert_eq!(s.gpu.status(), Err(wgpu_wasos::Error::DeviceLost));
            assert_eq!(LOST.load(Ordering::Relaxed), 1);
        }
    }
}
