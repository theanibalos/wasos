//! Perfil de renderizado WasOS para wgpu. Todo el backend vive en el guest.
//! Los errores recuperables respetan `push_error_scope`/`pop_error_scope`/`on_uncaptured_error`;
//! solo `DeviceLost` invalida permanentemente el dispositivo lógico.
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

/// Planos YUV de solo lectura devueltos por `Gateway::video_planes`.
/// No pertenecen al guest: no se destruyen en `Drop` y rechazan `write_texture`.
pub struct VideoPlanes {
    pub y: wgpu::TextureView,
    pub u: wgpu::TextureView,
    pub v: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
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
            device_lost: Mutex::new(None),
            last_error: Mutex::new(None),
            error_scopes: Mutex::new(Vec::new()),
            next_scope_id: AtomicU32::new(1),
            uncaptured: Uncaptured::default(),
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
    /// Limpia el último error recuperable sin afectar a `DeviceLost`.
    pub fn clear_error(&self) {
        *self.state.0.last_error.lock().unwrap() = None;
    }
    pub fn frame_view(&self, width: u32, height: u32) -> Result<wgpu::TextureView, Error> {
        self.status()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(Error::Invalid);
        }
        let tex = wgpu::Texture::from_custom(
            Texture {
                ctx: self.state.clone(),
                kind: TextureKind::Surface,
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
    /// Expone los planos YUV (solo lectura) de un `media_handle` activo si la sesión tiene `VIDEO`.
    pub fn video_planes(&self, media_handle: i64) -> Result<VideoPlanes, Error> {
        if self.state.is_lost() {
            return Err(Error::DeviceLost);
        }
        if self.profile.features & VIDEO == 0 {
            return Err(Error::Unsupported);
        }
        let mut buf = [0u8; 20];
        let rc = wasos_sdk::media::video_planes(media_handle, &mut buf);
        if rc != 0 {
            return Err(if rc == 1 {
                Error::Unavailable
            } else {
                Error::Invalid
            });
        }
        let u32_at = |i: usize| u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
        let y_id = u32_at(0) as i32;
        let u_id = u32_at(4) as i32;
        let v_id = u32_at(8) as i32;
        let width = u32_at(12);
        let height = u32_at(16);
        if y_id <= 0 || u_id <= 0 || v_id <= 0 || width == 0 || height == 0 {
            return Err(Error::Invalid);
        }
        let make_view = |handle: i32, w: u32, h: u32| {
            let tex = wgpu::Texture::from_custom(
                Texture {
                    ctx: self.state.clone(),
                    kind: TextureKind::ReadOnlyExternal {
                        handle,
                        _width: w,
                        _height: h,
                    },
                },
                &wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            );
            tex.create_view(&Default::default())
        };
        let cw = (width / 2).max(1);
        let ch = (height / 2).max(1);
        Ok(VideoPlanes {
            y: make_view(y_id, width, height),
            u: make_view(u_id, cw, ch),
            v: make_view(v_id, cw, ch),
            width,
            height,
        })
    }
}

#[derive(Default)]
struct Lost(Mutex<Option<BoxDeviceLostCallback>>);
impl std::fmt::Debug for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lost")
    }
}
struct ErrorScope {
    id: u32,
    filter: wgpu::ErrorFilter,
    captured: Option<wgpu::Error>,
}
impl std::fmt::Debug for ErrorScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ErrorScope")
            .field("id", &self.id)
            .field("filter", &self.filter)
            .field("has_error", &self.captured.is_some())
            .finish()
    }
}
#[derive(Default)]
struct Uncaptured(Mutex<Option<Arc<dyn wgpu::UncapturedErrorHandler>>>);
impl std::fmt::Debug for Uncaptured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Uncaptured")
    }
}
#[derive(Debug)]
struct State {
    profile: Profile,
    device_lost: Mutex<Option<Error>>,
    last_error: Mutex<Option<Error>>,
    error_scopes: Mutex<Vec<ErrorScope>>,
    next_scope_id: AtomicU32,
    uncaptured: Uncaptured,
    lost: Lost,
    submitted: Mutex<(u64, Vec<Arc<Resource>>)>,
}
#[derive(Clone, Debug)]
struct Context(Arc<State>);
impl Context {
    fn is_lost(&self) -> bool {
        self.0.device_lost.lock().unwrap().is_some()
    }
    fn fail(&self, e: Error) {
        if e == Error::DeviceLost {
            self.lose(wgpu::DeviceLostReason::Unknown);
            return;
        }
        let wgpu_err = match e {
            Error::Quota => wgpu::Error::OutOfMemory {
                source: Box::new(std::io::Error::new(
                    std::io::ErrorKind::OutOfMemory,
                    "cuota GPU de WasOS excedida",
                )),
            },
            Error::Unsupported => wgpu::Error::Validation {
                source: Box::new(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "operación WebGPU no soportada por el perfil WasOS",
                )),
                description: "operación WebGPU no soportada por el perfil WasOS".into(),
            },
            _ => wgpu::Error::Validation {
                source: Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "operación WebGPU inválida en WasOS",
                )),
                description: "operación WebGPU inválida en WasOS".into(),
            },
        };
        let target_filter = match e {
            Error::Quota => wgpu::ErrorFilter::OutOfMemory,
            _ => wgpu::ErrorFilter::Validation,
        };
        {
            let mut scopes = self.0.error_scopes.lock().unwrap();
            if let Some(scope) = scopes.iter_mut().rev().find(|s| s.filter == target_filter) {
                if scope.captured.is_none() {
                    scope.captured = Some(wgpu_err);
                }
                return;
            }
        }
        let handler = self.0.uncaptured.0.lock().unwrap().clone();
        if let Some(h) = handler {
            h(wgpu_err);
        }
        self.0.last_error.lock().unwrap().get_or_insert(e);
    }
    fn lose(&self, reason: wgpu::DeviceLostReason) {
        *self.0.device_lost.lock().unwrap() = Some(Error::DeviceLost);
        let cb = self.0.lost.0.lock().unwrap().take();
        if let Some(cb) = cb {
            cb(reason, "Dispositivo GPU no disponible".into())
        }
    }
    fn reject(&self) {
        self.fail(Error::Unsupported)
    }
    fn status(&self) -> Result<(), Error> {
        if let Some(e) = *self.0.device_lost.lock().unwrap() {
            return Err(e);
        }
        self.0.last_error.lock().unwrap().map_or(Ok(()), Err)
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
            U::STORAGE => Some(wire::BufferUsage::Storage),
            _ => None,
        };
        let id = if self.is_lost() {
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
        let shadow = d
            .usage
            .contains(wgpu::BufferUsages::VERTEX)
            .then(|| Mutex::new(vec![0u8; d.size as usize]));
        Buffer {
            ctx: self.clone(),
            res: self.lease(id),
            size: d.size,
            usage: d.usage,
            shadow,
        }
    }
    fn texture(&self, d: &wgpu::TextureDescriptor) -> Texture {
        let w = d.size.width;
        let h = d.size.height;
        let fallback = Texture {
            ctx: self.clone(),
            kind: TextureKind::Surface,
        };
        if self.is_lost() {
            return fallback;
        }
        let (fmt, bpp) = match d.format {
            wgpu::TextureFormat::Rgba8Unorm => (wire::TextureFormat::Rgba8Unorm, 4u64),
            wgpu::TextureFormat::R8Unorm => (wire::TextureFormat::R8Unorm, 1u64),
            wgpu::TextureFormat::Depth32Float => (wire::TextureFormat::Depth32Float, 4u64),
            _ => {
                self.reject();
                return fallback;
            }
        };
        if !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || d.size.depth_or_array_layers != 1
            || d.dimension != wgpu::TextureDimension::D2
            || d.mip_level_count != 1
            || d.sample_count != 1
            || d.view_formats.iter().any(|f| *f != d.format)
        {
            self.reject();
            return fallback;
        }
        let total = u64::from(w) * u64::from(h) * bpp;
        if total > u64::from(self.0.profile.buffer_bytes) {
            self.fail(Error::Quota);
            return fallback;
        }
        let allowed_usage = match fmt {
            wire::TextureFormat::Depth32Float => wgpu::TextureUsages::RENDER_ATTACHMENT,
            _ => {
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
            }
        };
        if d.usage.is_empty() || !(d.usage - allowed_usage).is_empty() {
            self.reject();
            return fallback;
        }
        let raw_id = if d.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
            wire::create_render_target(w as i32, h as i32, fmt)
        } else {
            wire::create_texture(w as i32, h as i32, fmt as i32)
        };
        let res = self.lease(raw_id);
        if res.0 <= 0 {
            return fallback;
        }
        let shadow = (d.usage.contains(wgpu::TextureUsages::COPY_DST))
            .then(|| Mutex::new(vec![0u8; total as usize]));
        Texture {
            ctx: self.clone(),
            kind: TextureKind::Image(Arc::new(Image {
                res,
                width: w,
                height: h,
                bpp: bpp as u32,
                shadow,
            })),
        }
    }
    fn upload_texture(
        &self,
        t: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        s: wgpu::Extent3d,
    ) {
        if self.is_lost() {
            return;
        }
        let Some(tex) = t
            .texture
            .as_custom::<Texture>()
            .filter(|v| Arc::ptr_eq(&self.0, &v.ctx.0))
        else {
            self.reject();
            return;
        };
        let im = match &tex.kind {
            TextureKind::Image(im) => im,
            TextureKind::ReadOnlyExternal { .. } | TextureKind::Surface => {
                self.reject();
                return;
            }
        };
        let Some(shadow_lock) = &im.shadow else {
            self.reject();
            return;
        };
        let o = t.origin;
        if t.mip_level != 0
            || t.aspect != wgpu::TextureAspect::All
            || o.z != 0
            || s.depth_or_array_layers != 1
            || s.width == 0
            || s.height == 0
            || s.width > im.width
            || s.height > im.height
            || o.x > im.width - s.width
            || o.y > im.height - s.height
        {
            self.fail(Error::Invalid);
            return;
        }
        let row = s.width * im.bpp;
        let pitch = layout
            .bytes_per_row
            .unwrap_or(if s.height == 1 { row } else { 0 });
        if pitch < row
            || layout
                .offset
                .checked_add(u64::from(pitch) * u64::from(s.height - 1) + u64::from(row))
                .is_none_or(|end| end > data.len() as u64)
        {
            self.fail(Error::Invalid);
            return;
        }
        let mut shadow = shadow_lock.lock().unwrap();
        for y in 0..s.height {
            let src = layout.offset as usize + y as usize * pitch as usize;
            let dst = (((o.y + y) * im.width + o.x) * im.bpp) as usize;
            shadow[dst..dst + row as usize].copy_from_slice(&data[src..src + row as usize]);
        }
        self.check(wire::write_texture(
            im.res.0,
            (im.width * im.bpp) as i32,
            &shadow,
        ));
    }
    fn bind_group(&self, d: &wgpu::BindGroupDescriptor<'_>) -> BindGroup {
        use wire::BindEntryKind as K;
        use wgpu::BindingResource as B;
        let invalid = || {
            self.reject();
            BindGroup {
                res: self.lease(0),
                keep: vec![],
            }
        };
        if self.is_lost() || d.entries.is_empty() || d.entries.len() > 8 {
            return invalid();
        }
        let mut keep = vec![];
        let mut entries = vec![];
        for e in d.entries {
            let (kind, id) = match &e.resource {
                B::Buffer(b) if b.offset == 0 && b.size.is_none() => {
                    let Some(v) = b.buffer.as_custom::<Buffer>() else {
                        return invalid();
                    };
                    if !Arc::ptr_eq(&self.0, &v.ctx.0) {
                        return invalid();
                    }
                    let k = if v.usage.contains(wgpu::BufferUsages::UNIFORM) {
                        K::UniformBuffer
                    } else if v.usage.contains(wgpu::BufferUsages::STORAGE) {
                        K::StorageBufferReadOnly
                    } else {
                        return invalid();
                    };
                    keep.push(v.res.clone());
                    (k, v.res.0)
                }
                B::TextureView(t) => {
                    let Some(tv) = t
                        .as_custom::<Texture>()
                        .filter(|v| Arc::ptr_eq(&self.0, &v.ctx.0))
                    else {
                        return invalid();
                    };
                    match &tv.kind {
                        TextureKind::Image(im) => {
                            keep.push(im.res.clone());
                            (K::Texture2D, im.res.0)
                        }
                        TextureKind::ReadOnlyExternal { handle, .. } => (K::Texture2D, *handle),
                        TextureKind::Surface => return invalid(),
                    }
                }
                B::Sampler(_) => (K::SamplerLinear, 0),
                _ => return invalid(),
            };
            entries.push(wire::BindGroupEntry::new(e.binding, kind, id));
        }
        BindGroup {
            res: self.lease(wire::create_bind_group(&entries)),
            keep,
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
        if self.is_lost()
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
            || d.multisample != Default::default()
            || d.multiview_mask.is_some()
            || d.cache.is_some()
            || !d.vertex.compilation_options.constants.is_empty()
            || !f.compilation_options.constants.is_empty()
        {
            return invalid();
        }
        let depth_test = match &d.depth_stencil {
            None => false,
            Some(ds) if ds.format == wgpu::TextureFormat::Depth32Float => ds.depth_write_enabled.unwrap_or(true),
            Some(_) => return invalid(),
        };
        let [Some(target)] = f.targets else {
            return invalid();
        };
        if target.format != wgpu::TextureFormat::Rgba8Unorm
            || target.write_mask != wgpu::ColorWrites::ALL
        {
            return invalid();
        }
        // Pipeline de limpieza interna de egui-wgpu (sin buffers de vértices).
        if d.vertex.buffers.is_empty()
            && f.entry_point == Some("fs_main")
            && d.label == Some("egui_clear_pipeline")
        {
            return Pipeline::Noop;
        }
        // Traducción en el guest del pipeline estándar de egui-wgpu (stride 20 -> layout 4 Pos3Normal3Uv2).
        if let [Some(v)] = d.vertex.buffers
            && d.vertex.entry_point == Some("vs_main")
            && matches!(
                f.entry_point,
                Some("fs_main_gamma_framebuffer" | "fs_main_linear_framebuffer")
            )
            && v.array_stride == 20
            && v.step_mode == wgpu::VertexStepMode::Vertex
            && v.attributes == wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x2,2=>Uint32]
        {
            let entry_fn = f.entry_point.unwrap();
            let source = shader
                .0
                .replace(
                    "@location(0) a_pos: vec2<f32>",
                    "@location(0) position_alpha: vec3<f32>",
                )
                .replace(
                    "@location(1) a_tex_coord: vec2<f32>",
                    "@location(1) rgb: vec3<f32>",
                )
                .replace(
                    "@location(2) a_color: u32",
                    "@location(2) a_tex_coord: vec2<f32>",
                )
                .replace("unpack_color(a_color)", "vec4<f32>(rgb,position_alpha.z)")
                .replace(
                    "position_from_screen(a_pos)",
                    "position_from_screen(position_alpha.xy)",
                )
                .replace(&format!("fn {entry_fn}("), "fn fs_main(")
                .replace(
                    "return out_color_gamma;",
                    "return vec4f(out_color_gamma.rgb / max(out_color_gamma.a, 0.00001), out_color_gamma.a);",
                );
            let module = self.lease(wire::create_shader(&source));
            if module.0 <= 0 {
                return Pipeline::Invalid;
            }
            let bind_group_count = match d.layout {
                Some(pl) => pl.as_custom::<PipelineLayout>().map_or(2, |l| l.group_count),
                None => 2,
            };
            return Pipeline::Ui(Arc::new(DeferredPipeline {
                module,
                layout_id: 4,
                flags: wire::PIPELINE_ALPHA_BLEND,
                group_count: bind_group_count,
                cache: Mutex::new(Vec::new()),
            }));
        }
        if d.vertex.entry_point != Some("vs_main")
            || f.entry_point != Some("fs_main")
            || target
                .blend
                .is_some_and(|b| b != wgpu::BlendState::ALPHA_BLENDING)
        {
            return invalid();
        }
        let bind_group_count = match d.layout {
            None => 0,
            Some(pl) => match pl.as_custom::<PipelineLayout>() {
                Some(l) if l.group_count <= 2 => l.group_count,
                _ => return invalid(),
            },
        };
        let [Some(layout)] = d.vertex.buffers else {
            return invalid();
        };
        if layout.step_mode != wgpu::VertexStepMode::Vertex {
            return invalid();
        }
        let layout_id = if layout.array_stride == 24
            && layout.attributes == wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3]
        {
            1
        } else if layout.array_stride == 36
            && layout.attributes == wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3]
        {
            2
        } else if layout.array_stride == 20
            && layout.attributes == wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2]
        {
            3
        } else if layout.array_stride == 32
            && layout.attributes == wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2]
        {
            4
        } else {
            return invalid();
        };
        let module = self.lease(wire::create_shader(&shader.0));
        if module.0 <= 0 {
            return Pipeline::Invalid;
        }
        let mut flags = 0;
        if depth_test {
            flags |= wire::PIPELINE_DEPTH_TEST
        }
        if d.primitive.cull_mode.is_some() {
            flags |= wire::PIPELINE_CULL_BACK
        }
        if d.primitive.topology == wgpu::PrimitiveTopology::LineList {
            flags |= wire::PIPELINE_LINE_LIST
        }
        if target.blend.is_some() {
            flags |= wire::PIPELINE_ALPHA_BLEND
        }
        if bind_group_count == 0 {
            let id = wire::create_bind_group_pipeline(module.0, layout_id, flags, &[]);
            Pipeline::Native(self.lease(id))
        } else {
            Pipeline::Deferred(Arc::new(DeferredPipeline {
                module,
                layout_id,
                flags,
                group_count: bind_group_count,
                cache: Mutex::new(Vec::new()),
            }))
        }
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
        if !Arc::ptr_eq(&self.0, &enc.ctx.0) || self.is_lost() {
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
        if self.is_lost() {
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
#[derive(Debug)]
struct DeferredPipeline {
    module: Arc<Resource>,
    layout_id: i32,
    flags: i32,
    group_count: usize,
    cache: Mutex<Vec<([i32; 2], Arc<Resource>)>>,
}
#[derive(Debug, Clone)]
enum Pipeline {
    Native(Arc<Resource>),
    Deferred(Arc<DeferredPipeline>),
    Ui(Arc<DeferredPipeline>),
    Noop,
    Invalid,
}
#[derive(Debug, Clone)]
struct BindGroupLayout {
    _entry_count: usize,
}
#[derive(Debug, Clone)]
struct PipelineLayout {
    group_count: usize,
}
#[derive(Debug, Clone)]
struct BindGroup {
    res: Arc<Resource>,
    keep: Vec<Arc<Resource>>,
}
#[derive(Debug)]
struct Image {
    res: Arc<Resource>,
    width: u32,
    height: u32,
    bpp: u32,
    shadow: Option<Mutex<Vec<u8>>>,
}
#[derive(Debug, Clone)]
enum TextureKind {
    Surface,
    Image(Arc<Image>),
    ReadOnlyExternal {
        handle: i32,
        _width: u32,
        _height: u32,
    },
}
#[derive(Debug)]
struct Buffer {
    ctx: Context,
    res: Arc<Resource>,
    size: u64,
    usage: wgpu::BufferUsages,
    shadow: Option<Mutex<Vec<u8>>>,
}
impl Clone for Buffer {
    fn clone(&self) -> Self {
        Self {
            ctx: self.ctx.clone(),
            res: self.res.clone(),
            size: self.size,
            usage: self.usage,
            shadow: self
                .shadow
                .as_ref()
                .map(|m| Mutex::new(m.lock().unwrap().clone())),
        }
    }
}
impl Buffer {
    fn write(&self, off: u64, data: &[u8]) {
        if self.ctx.is_lost() {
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
        if let Some(shadow) = &self.shadow {
            let mut s = shadow.lock().unwrap();
            let start = off as usize;
            s[start..start + data.len()].copy_from_slice(data);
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
    kind: TextureKind,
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
        if self.ctx.is_lost() {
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
        if !self.ctx.is_lost() {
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
        if d.occlusion_query_set.is_some()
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
        if let Some(ds) = &d.depth_stencil_attachment {
            let ok = ds
                .view
                .as_custom::<Texture>()
                .is_some_and(|v| {
                    Arc::ptr_eq(&v.ctx.0, &self.ctx.0)
                        && matches!(v.kind, TextureKind::Image(_))
                });
            if !ok {
                self.ctx.reject();
                return pass;
            }
        }
        match a.ops.load {
            wgpu::LoadOp::Clear(c) => {
                self.emit(|b| b.clear(c.r as f32, c.g as f32, c.b as f32, c.a as f32))
            }
            wgpu::LoadOp::Load | wgpu::LoadOp::DontCare(_) => {}
        }
        pass
    }
}
#[derive(Debug)]
struct Pass {
    encoder: Encoder,
    pipe: Pipeline,
    deferred_bound: bool,
    groups: [Option<BindGroup>; 2],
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
            deferred_bound: false,
            groups: [None, None],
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
        self.deferred_bound = false;
        if let Pipeline::Native(res) = p {
            let h = self.encoder.keep(res);
            self.encoder.emit(|b| b.set_pipeline(h));
        }
    }
    fn bind_group(&mut self, index: u32, bg: Option<&DispatchBindGroup>) {
        if index >= 2 {
            self.encoder.ctx.reject();
            return;
        }
        match bg {
            None => {
                self.groups[index as usize] = None;
                self.deferred_bound = false;
            }
            Some(raw) => {
                let Some(g) = raw.as_custom::<BindGroup>() else {
                    self.encoder.ctx.reject();
                    return;
                };
                self.groups[index as usize] = Some(g.clone());
                self.deferred_bound = false;
                if matches!(self.pipe, Pipeline::Native(_)) {
                    let h = self.encoder.keep(&g.res);
                    for r in &g.keep {
                        self.encoder.keep(r);
                    }
                    self.encoder.emit(|b| b.set_bind_group(index, h));
                }
            }
        }
    }
    fn ensure_deferred_pipeline(&mut self) -> bool {
        let def = match &self.pipe {
            Pipeline::Deferred(d) | Pipeline::Ui(d) => d,
            Pipeline::Native(_) => return true,
            Pipeline::Noop => return false,
            Pipeline::Invalid => return false,
        };
        if self.deferred_bound {
            return true;
        }
        let mut handles = [0i32; 2];
        for i in 0..def.group_count {
            let Some(g) = &self.groups[i] else {
                self.encoder.ctx.fail(Error::Invalid);
                return false;
            };
            handles[i] = g.res.0;
        }
        let res = {
            let mut cache = def.cache.lock().unwrap();
            if let Some((_, existing)) = cache.iter().find(|(k, _)| *k == handles) {
                existing.clone()
            } else {
                let slice = &handles[..def.group_count];
                let id = wire::create_bind_group_pipeline(
                    def.module.0,
                    def.layout_id,
                    def.flags,
                    slice,
                );
                let leased = self.encoder.ctx.lease(id);
                if leased.0 <= 0 {
                    return false;
                }
                cache.push((handles, leased.clone()));
                leased
            }
        };
        let ph = self.encoder.keep(&res);
        self.encoder.emit(|b| b.set_pipeline(ph));
        for i in 0..def.group_count {
            if let Some(g) = &self.groups[i] {
                let gh = self.encoder.keep(&g.res);
                for r in &g.keep {
                    self.encoder.keep(r);
                }
                let slot = i as u32;
                self.encoder.emit(|b| b.set_bind_group(slot, gh));
            }
        }
        self.deferred_bound = true;
        !self.encoder.ctx.is_lost()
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
        if matches!(self.pipe, Pipeline::Ui(_)) {
            let Some(shadow_lock) = &v.shadow else {
                self.encoder.ctx.fail(Error::Invalid);
                return;
            };
            let shadow = shadow_lock.lock().unwrap();
            let Some(end) = size.map_or(Some(v.size), |s| offset.checked_add(s.get())) else {
                self.encoder.ctx.fail(Error::Invalid);
                return;
            };
            if offset >= end
                || end > shadow.len() as u64
                || (end - offset) % 20 != 0
                || offset % 20 != 0
                || (end - offset) / 20 * 32 > self.encoder.ctx.0.profile.buffer_bytes as u64
            {
                self.encoder.ctx.fail(Error::Invalid);
                return;
            }
            let mut bytes = Vec::with_capacity(((end - offset) / 20 * 32) as usize);
            for p in shadow[offset as usize..end as usize].chunks_exact(20) {
                bytes.extend_from_slice(&p[..8]);
                for i in [19, 16, 17, 18] {
                    bytes.extend_from_slice(&(p[i] as f32 / 255.0).to_le_bytes());
                }
                bytes.extend_from_slice(&p[8..16]);
            }
            let res = self
                .encoder
                .ctx
                .lease(wire::create_buffer(wire::BufferUsage::Vertex, bytes.len() as i32));
            if res.0 <= 0 {
                return;
            }
            self.encoder.ctx.check(wire::write_buffer(res.0, 0, &bytes));
            let h = self.encoder.keep(&res);
            self.encoder.emit(|b| b.set_vertex_buffer(0, h));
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
            Pipeline::Noop => return,
            Pipeline::Invalid => {
                self.encoder.ctx.reject();
                return;
            }
            Pipeline::Deferred(_) | Pipeline::Ui(_) => {
                if !self.ensure_deferred_pipeline() {
                    return;
                }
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
impl BindGroupLayoutInterface for BindGroupLayout {}
impl BindGroupLayoutInterface for Rejected {}
impl PipelineLayoutInterface for PipelineLayout {}
impl PipelineLayoutInterface for Rejected {}
impl BindGroupInterface for BindGroup {}
impl SamplerInterface for Rejected {}
impl TlasInterface for Rejected {}
impl RenderBundleInterface for Rejected {}
