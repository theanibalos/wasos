//! Perfil de renderizado WasOS para wgpu. Todo el backend vive en el guest.
//! El primer error invalida el dispositivo lógico y bloquea los envíos posteriores.
use std::{
    ops::Range,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
use wasos_sdk::gpu as wire;
pub use wgpu;
use wgpu::{WriteOnly, custom::*, wgt};

mod dispatch;

pub const RENDER: u32 = 1;
pub const VIDEO: u32 = 2;

/// El worker inicializa estos cinco enteros antes de wasos_init.
/// Alterarlos en el guest no cambia ninguna cuota en el host.
#[unsafe(no_mangle)]
pub static wasos_gpu_profile: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Unsupported,
    Quota,
    DeviceLost,
    Invalid,
}
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    pub features: u32,
    pub buffer_bytes: u32,
    pub command_bytes: u32,
    pub draws: u32,
    pub vertices: u32,
}

impl Profile {
    pub fn request(required: u32, optional: u32, min_buffer: u32) -> Result<Self, Error> {
        let [features, buffer_bytes, command_bytes, draws, vertices] = wasos_gpu_profile
            .each_ref()
            .map(|n| n.load(Ordering::Relaxed));
        if features & RENDER == 0
            || required & !features != 0
            || min_buffer > buffer_bytes
            || command_bytes < 4
            || command_bytes > 65536
            || buffer_bytes > 64 << 20
        {
            return Err(Error::Unavailable);
        }
        Ok(Self {
            features: features & (RENDER | required | optional),
            buffer_bytes,
            command_bytes,
            draws,
            vertices,
        })
    }
}

pub struct Gateway {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub profile: Profile,
    state: Context,
}

impl Gateway {
    pub fn open(required: u32, optional: u32, min_buffer: u32) -> Result<Self, Error> {
        let profile = Profile::request(required, optional, min_buffer)?;
        let state = Context(Arc::new(State {
            profile,
            error: Mutex::new(None),
            lost: Lost::default(),
            submitted: Mutex::new((0, vec![])),
        }));
        Ok(Self {
            device: wgpu::Device::from_custom(state.clone()),
            queue: wgpu::Queue::from_custom(state.clone()),
            profile,
            state,
        })
    }
    pub fn status(&self) -> Result<(), Error> {
        self.state.status()
    }
    pub fn frame_view(&self, width: u32, height: u32) -> Result<wgpu::TextureView, Error> {
        self.status()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(Error::Invalid);
        }
        let tex = wgpu::Texture::from_custom(
            Texture {
                ctx: self.state.clone(),
            },
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            },
        );
        Ok(tex.create_view(&Default::default()))
    }
}

#[derive(Default)]
struct Lost(Mutex<Option<BoxDeviceLostCallback>>);
impl std::fmt::Debug for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lost")
    }
}
#[derive(Debug)]
struct State {
    profile: Profile,
    error: Mutex<Option<Error>>,
    lost: Lost,
    submitted: Mutex<(u64, Vec<Arc<Resource>>)>,
}
#[derive(Clone, Debug)]
struct Context(Arc<State>);
impl Context {
    fn fail(&self, e: Error) {
        if e == Error::DeviceLost {
            self.lose(wgpu::DeviceLostReason::Unknown)
        } else {
            self.0.error.lock().unwrap().get_or_insert(e);
        }
    }
    fn lose(&self, reason: wgpu::DeviceLostReason) {
        *self.0.error.lock().unwrap() = Some(Error::DeviceLost);
        let cb = self.0.lost.0.lock().unwrap().take();
        if let Some(cb) = cb {
            cb(reason, "Dispositivo GPU no disponible".into())
        }
    }
    fn reject(&self) {
        self.fail(Error::Unsupported)
    }
    fn status(&self) -> Result<(), Error> {
        self.0.error.lock().unwrap().map_or(Ok(()), Err)
    }
    fn check(&self, rc: i32) {
        if rc != 0 {
            self.fail(match rc {
                -4 => Error::Quota,
                -8 | -12 => Error::DeviceLost,
                _ => Error::Invalid,
            })
        }
    }
    fn lease(&self, id: i32) -> Arc<Resource> {
        if id <= 0 {
            self.check(if id == 0 { -1 } else { id });
        }
        Arc::new(Resource(id, std::sync::atomic::AtomicBool::new(false)))
    }
    fn limits_for_guest(&self) -> wgpu::Limits {
        let mut l = wgpu::Limits::downlevel_webgl2_defaults();
        l.max_buffer_size = self.0.profile.buffer_bytes.into();
        l.max_vertex_buffers = 1;
        l.max_color_attachments = 1;
        l.max_bind_groups = 2;
        l
    }
    fn buffer(&self, d: &wgpu::BufferDescriptor) -> Buffer {
        use wgpu::BufferUsages as U;
        let kind = match d.usage - U::COPY_DST {
            U::VERTEX => Some(wire::BufferUsage::Vertex),
            U::INDEX => Some(wire::BufferUsage::Index),
            U::UNIFORM => Some(wire::BufferUsage::Uniform),
            _ => None,
        };
        let id = if self.status().is_err() {
            0
        } else if d.size == 0 || d.size > u64::from(self.0.profile.buffer_bytes) || d.size % 4 != 0
        {
            self.fail(Error::Quota);
            0
        } else if let Some(kind) = kind {
            wire::create_buffer(kind, d.size as i32)
        } else {
            self.reject();
            0
        };
        Buffer {
            ctx: self.clone(),
            res: self.lease(id),
            size: d.size,
            usage: d.usage,
        }
    }
    fn pipeline(&self, d: &wgpu::RenderPipelineDescriptor) -> Pipeline {
        let invalid = || {
            self.reject();
            Pipeline::Invalid
        };
        let Some(f) = &d.fragment else {
            return invalid();
        };
        let Some(shader) = d.vertex.module.as_custom::<Shader>() else {
            return invalid();
        };
        if self.status().is_err()
            || f.module != d.vertex.module
            || d.primitive
                != (wgpu::PrimitiveState {
                    cull_mode: d.primitive.cull_mode,
                    topology: d.primitive.topology,
                    ..Default::default()
                })
            || d.primitive.cull_mode == Some(wgpu::Face::Front)
            || !matches!(
                d.primitive.topology,
                wgpu::PrimitiveTopology::TriangleList | wgpu::PrimitiveTopology::LineList
            )
            || (d.primitive.topology == wgpu::PrimitiveTopology::LineList
                && d.primitive.cull_mode.is_some())
            || d.depth_stencil.is_some()
            || d.multisample != Default::default()
            || d.multiview_mask.is_some()
            || d.cache.is_some()
            || !d.vertex.compilation_options.constants.is_empty()
            || !f.compilation_options.constants.is_empty()
        {
            return invalid();
        }
        let [Some(target)] = f.targets else {
            return invalid();
        };
        if target.format != wgpu::TextureFormat::Rgba8Unorm
            || target.write_mask != wgpu::ColorWrites::ALL
        {
            return invalid();
        }
        if d.layout.is_some()
            || d.vertex.entry_point != Some("vs_main")
            || f.entry_point != Some("fs_main")
            || target
                .blend
                .is_some_and(|b| b != wgpu::BlendState::ALPHA_BLENDING)
        {
            return invalid();
        }
        let [Some(layout)] = d.vertex.buffers else {
            return invalid();
        };
        if layout.array_stride != 24
            || layout.step_mode != wgpu::VertexStepMode::Vertex
            || layout.attributes != wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3]
        {
            return invalid();
        }
        let module = self.lease(wire::create_shader(&shader.0));
        if module.0 <= 0 {
            return Pipeline::Invalid;
        }
        let mut flags = 0;
        if d.primitive.cull_mode.is_some() {
            flags |= wire::PIPELINE_CULL_BACK
        }
        if d.primitive.topology == wgpu::PrimitiveTopology::LineList {
            flags |= wire::PIPELINE_LINE_LIST
        }
        if target.blend.is_some() {
            flags |= wire::PIPELINE_ALPHA_BLEND
        }
        let id = wire::create_bind_group_pipeline(module.0, 1, flags, &[]);
        Pipeline::Native(self.lease(id))
    }
    fn submit_batch(&self, iter: &mut dyn Iterator<Item = DispatchCommandBuffer>) -> u64 {
        let first = iter.next();
        if iter.count() != 0 {
            self.reject();
            return 0;
        }
        let Some(enc) = first.as_ref().and_then(|b| b.as_custom::<Encoder>()) else {
            self.reject();
            return 0;
        };
        if !Arc::ptr_eq(&self.0, &enc.ctx.0) || self.status().is_err() {
            self.reject();
            return 0;
        }
        let mut batch = enc.batch.lock().unwrap();
        if batch.used == 0 {
            self.fail(Error::Invalid);
            return 0;
        }
        let rc = wire::submit(&batch.bytes[..batch.used]);
        if rc != 0 {
            drop(batch);
            self.check(rc);
            return 0;
        }
        if self.status().is_err() {
            return 0;
        }
        let mut submitted = self.0.submitted.lock().unwrap();
        submitted.0 += 1;
        submitted.1 = std::mem::take(&mut batch.keep);
        submitted.0
    }
}
#[derive(Debug)]
struct Resource(i32, std::sync::atomic::AtomicBool);
impl Resource {
    fn release(&self) {
        if self.0 > 0 && !self.1.swap(true, Ordering::Relaxed) {
            wire::destroy(self.0);
        }
    }
}
impl Drop for Resource {
    fn drop(&mut self) {
        self.release()
    }
}
#[derive(Debug)]
struct Shader(String);
#[derive(Debug, Clone)]
enum Pipeline {
    Native(Arc<Resource>),
    Invalid,
}
#[derive(Debug, Clone)]
struct Buffer {
    ctx: Context,
    res: Arc<Resource>,
    size: u64,
    usage: wgpu::BufferUsages,
}
impl Buffer {
    fn write(&self, off: u64, data: &[u8]) {
        if self.ctx.status().is_err() {
            return;
        }
        if off
            .checked_add(data.len() as u64)
            .is_none_or(|n| n > self.size)
            || off % 4 != 0
            || data.len() % 4 != 0
        {
            self.ctx.fail(Error::Invalid);
            return;
        }
        self.ctx
            .check(wire::write_buffer(self.res.0, off as i32, data))
    }
}
#[derive(Debug)]
struct Staging {
    bytes: Vec<u8>,
    dest: Option<(Buffer, u64)>,
}
impl Drop for Staging {
    fn drop(&mut self) {
        if let Some((b, off)) = self.dest.take() {
            b.write(off, &self.bytes)
        }
    }
}
#[derive(Debug, Clone)]
struct Texture {
    ctx: Context,
}
impl TextureViewInterface for Texture {}
#[derive(Debug, Default)]
struct Batch {
    bytes: Vec<u8>,
    used: usize,
    keep: Vec<Arc<Resource>>,
}
#[derive(Clone, Debug)]
struct Encoder {
    ctx: Context,
    batch: Arc<Mutex<Batch>>,
}
impl CommandBufferInterface for Encoder {}
impl Encoder {
    fn emit(&self, action: impl FnOnce(&mut wire::CommandBuffer) -> bool) {
        if self.ctx.status().is_err() {
            return;
        }
        let mut b = self.batch.lock().unwrap();
        let used = b.used;
        let max = self.ctx.0.profile.command_bytes as usize;
        if b.bytes.len() < used + 25 {
            let len = (used + 25).next_power_of_two().min(max);
            b.bytes.resize(len, 0);
        }
        let mut cmd = wire::CommandBuffer::resume(&mut b.bytes, used);
        if !action(&mut cmd) {
            self.ctx.fail(Error::Quota);
            return;
        }
        let len = cmd.len();
        b.used = len;
    }
    fn keep(&self, res: &Arc<Resource>) -> i32 {
        if self.ctx.status().is_ok() {
            let mut batch = self.batch.lock().unwrap();
            if res.1.load(Ordering::Relaxed)
                || batch.keep.len() >= self.ctx.0.profile.command_bytes as usize
            {
                self.ctx.fail(Error::Invalid);
                return 0;
            }
            batch.keep.push(res.clone());
        }
        res.0
    }
    fn render(&self, d: &wgpu::RenderPassDescriptor) -> Pass {
        let pass = Pass::new(self.clone());
        let [Some(a)] = d.color_attachments else {
            self.ctx.reject();
            return pass;
        };
        if d.depth_stencil_attachment.is_some()
            || d.occlusion_query_set.is_some()
            || d.timestamp_writes.is_some()
            || a.resolve_target.is_some()
            || a.ops.store != wgpu::StoreOp::Store
            || a.view
                .as_custom::<Texture>()
                .is_none_or(|v| !Arc::ptr_eq(&v.ctx.0, &self.ctx.0))
        {
            self.ctx.reject();
            return pass;
        }
        if let wgpu::LoadOp::Clear(c) = a.ops.load {
            self.emit(|b| b.clear(c.r as f32, c.g as f32, c.b as f32, c.a as f32))
        } else {
            self.ctx.reject()
        }
        pass
    }
}
#[derive(Debug)]
struct Pass {
    encoder: Encoder,
    pipe: Pipeline,
    index: u32,
    indices: u32,
}
impl Drop for Pass {
    fn drop(&mut self) {}
}
impl Pass {
    fn new(encoder: Encoder) -> Self {
        Self {
            encoder,
            pipe: Pipeline::Invalid,
            index: 0,
            indices: 0,
        }
    }
    fn pipeline(&mut self, p: &DispatchRenderPipeline) {
        let Some(p) = p.as_custom::<Pipeline>() else {
            self.encoder.ctx.reject();
            return;
        };
        self.pipe = p.clone();
        if let Pipeline::Native(res) = p {
            let h = self.encoder.keep(res);
            self.encoder.emit(|b| b.set_pipeline(h));
        }
    }
    fn vertex(
        &mut self,
        slot: u32,
        buf: Option<&DispatchBuffer>,
        offset: u64,
        size: Option<wgpu::BufferSize>,
    ) {
        let Some(v) = buf.and_then(|v| v.as_custom::<Buffer>()) else {
            self.encoder.ctx.reject();
            return;
        };
        if slot != 0 || !v.usage.contains(wgpu::BufferUsages::VERTEX) {
            self.encoder.ctx.reject();
            return;
        }
        if offset != 0 || size.is_some_and(|s| s.get() != v.size) {
            self.encoder.ctx.reject();
            return;
        }
        let h = self.encoder.keep(&v.res);
        self.encoder.emit(|b| b.set_vertex_buffer(0, h))
    }
    fn index_buffer(
        &mut self,
        buf: &DispatchBuffer,
        fmt: wgpu::IndexFormat,
        offset: u64,
        size: Option<wgpu::BufferSize>,
    ) {
        let Some(v) = buf.as_custom::<Buffer>() else {
            self.encoder.ctx.reject();
            return;
        };
        if !v.usage.contains(wgpu::BufferUsages::INDEX)
            || fmt != wgpu::IndexFormat::Uint32
            || offset % 4 != 0
            || offset >= v.size
            || size.is_some_and(|n| n.get() > v.size - offset)
        {
            self.encoder.ctx.reject();
            return;
        }
        self.indices = (size.map_or(v.size - offset, |s| s.get()) / 4) as u32;
        self.index = (offset / 4) as u32;
        let h = self.encoder.keep(&v.res);
        self.encoder.emit(|b| b.set_index_buffer(h));
    }
    fn geometry(&mut self, range: Range<u32>, instances: Range<u32>, indexed: bool) {
        if range.is_empty() || instances.is_empty() {
            return;
        }
        if indexed && range.end > self.indices {
            self.encoder.ctx.fail(Error::Invalid);
            return;
        }
        match &self.pipe {
            Pipeline::Invalid => {
                self.encoder.ctx.reject();
                return;
            }
            Pipeline::Native(_) => (),
        }
        let count = range.end - range.start;
        self.encoder.emit(|b| {
            if indexed {
                range
                    .start
                    .checked_add(self.index)
                    .is_some_and(|first| b.draw_indexed(count, first, instances))
            } else {
                b.draw(count, range.start, instances)
            }
        });
    }
}
#[derive(Debug)]
struct Rejected;
impl Drop for Rejected {
    fn drop(&mut self) {}
}
impl BindGroupLayoutInterface for Rejected {}
impl PipelineLayoutInterface for Rejected {}
impl SamplerInterface for Rejected {}
impl TlasInterface for Rejected {}
impl RenderBundleInterface for Rejected {}
