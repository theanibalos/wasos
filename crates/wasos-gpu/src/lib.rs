//! Servicio GPU 3D acelerado por hardware (`wgpu 31` Vulkan + validación Naga WGSL).

mod present;
mod texture;
#[cfg(test)]
mod texture_tests;

use present::{WindowPresenter, create_surface_from_native};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuCommand, GpuError, GpuHandle, GpuLimits, GpuPipelineDesc,
    GpuVertexLayout, NativeWindowHandle, Provider, SessionId, decode_gpu_commands,
};

pub const GPU_PROVIDER_ID: u64 = 17;

struct ThreadWaker(thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut pinned = std::pin::pin!(fut);
    loop {
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => thread::park(),
        }
    }
}

struct GpuBufferResource {
    owner: SessionId,
    usage: GpuBufferUsage,
    size: usize,
    buffer: wgpu::Buffer,
    uniform_bind_group: Option<wgpu::BindGroup>,
}

struct GpuShaderResource {
    owner: SessionId,
    module: wgpu::ShaderModule,
}

struct GpuPipelineResource {
    owner: SessionId,
    layout: GpuVertexLayout,
    pipeline: wgpu::RenderPipeline,
    textures: Option<texture::TextureBindings>,
}

pub(crate) struct GpuDeviceState {
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    upload_bytes: usize,
    uniform_bgl: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    textures: BTreeMap<u32, texture::Texture>,
    buffers: BTreeMap<u32, GpuBufferResource>,
    shaders: BTreeMap<u32, GpuShaderResource>,
    pipelines: BTreeMap<u32, GpuPipelineResource>,
}

#[derive(Default)]
struct SessionCounts {
    vram_bytes: usize,
    textures: usize,
    buffers: usize,
    shaders: usize,
    pipelines: usize,
}

pub struct GpuService {
    limits: GpuLimits,
    next_handle: u32,
    presenter: Option<WindowPresenter>,
    state: Option<GpuDeviceState>,
    session_counts: BTreeMap<u64, SessionCounts>,
    total_vram_bytes: usize,
    pending_frames: BTreeMap<u64, Vec<GpuCommand>>,
}

impl Default for GpuService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for GpuService {
    fn id(&self) -> u64 {
        GPU_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl GpuService {
    pub fn new() -> Self {
        Self {
            limits: GpuLimits::default(),
            next_handle: 1,
            state: None,
            presenter: None,
            session_counts: BTreeMap::new(),
            total_vram_bytes: 0,
            pending_frames: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: GpuLimits) -> Result<Self, GpuError> {
        let validated = GpuLimits::new(
            limits.max_buffer_bytes,
            limits.max_session_vram_bytes,
            limits.max_total_vram_bytes,
            limits.max_buffers_per_session,
            limits.max_shaders_per_session,
            limits.max_pipelines_per_session,
            limits.max_shader_bytes,
            limits.max_cmd_bytes,
            limits.max_draw_calls_per_frame,
            limits.max_vertices_per_frame,
        )?;
        Ok(Self {
            limits: validated,
            next_handle: 1,
            state: None,
            presenter: None,
            session_counts: BTreeMap::new(),
            total_vram_bytes: 0,
            pending_frames: BTreeMap::new(),
        })
    }

    pub fn total_vram_bytes(&self) -> usize {
        self.total_vram_bytes
    }

    pub fn active_buffers(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.buffers.len())
    }

    pub fn active_shaders(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.shaders.len())
    }

    pub fn active_pipelines(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.pipelines.len())
    }

    pub fn session_vram_bytes(&self, session: SessionId) -> usize {
        self.session_counts
            .get(&session.0)
            .map_or(0, |c| c.vram_bytes)
    }

    pub fn has_attached_window(&self) -> bool {
        self.presenter.is_some()
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.pending_frames.remove(&session.0);
        if let Some(counts) = self.session_counts.remove(&session.0) {
            self.total_vram_bytes -= counts.vram_bytes;
        }
        let Some(state) = self.state.as_mut() else {
            return;
        };
        state.buffers.retain(|_, buf| buf.owner != session);
        state.textures.retain(|_, tex| tex.owner != session);
        state.shaders.retain(|_, sh| sh.owner != session);
        state.pipelines.retain(|_, pl| pl.owner != session);
    }

    pub fn clear_all(&mut self) {
        self.pending_frames.clear();
        self.session_counts.clear();
        self.total_vram_bytes = 0;
        if let Some(state) = self.state.as_mut() {
            state.buffers.clear();
            state.textures.clear();
            state.shaders.clear();
            state.pipelines.clear();
        }
    }

    /// Adjunta una ventana nativa (Wayland/X11) y configura el swapchain Vulkan sin readback CPU.
    ///
    /// # Safety
    /// El handle nativo debe apuntar a una ventana viva mientras `GpuService` mantenga la superficie.
    pub fn attach_window(
        &mut self,
        handle: NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.clear_all();
        self.presenter = None;
        self.state = None;

        let instance = create_vulkan_instance();
        // SAFETY: El caller de ventana nativa mantiene viva la ventana mientras exista `WindowPresenter`.
        let surface = unsafe { create_surface_from_native(&instance, handle)? };
        let (adapter, device, queue) = request_adapter_and_device(&instance, Some(&surface))?;
        let presenter = WindowPresenter::new(surface, &adapter, &device, width, height)?;
        let state = build_device_state(instance, device, queue);
        self.state = Some(state);
        self.presenter = Some(presenter);
        Ok(())
    }

    pub fn detach_window(&mut self) {
        self.presenter = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_window_3d(
        &mut self,
        session: SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), GpuError> {
        let Some(state) = self.state.as_ref() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let Some(presenter) = self.presenter.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let cmds = self
            .pending_frames
            .get(&session.0)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        presenter.present_3d(
            state,
            cmds,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            scene_dst,
            overlay,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_window_2d(
        &mut self,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), GpuError> {
        if self.state.is_none() {
            self.ensure_device()?;
        }
        let Some(state) = self.state.as_ref() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let Some(presenter) = self.presenter.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        presenter.present_2d(
            state,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            fb_w,
            fb_h,
            fb_rgba,
            dst_rect,
        )
    }

    /// Renderiza el último frame enviado de `session` a una textura offscreen RGBA8 (para pruebas).
    pub fn render_session_offscreen(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        self.ensure_device()?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let cmds = self
            .pending_frames
            .get(&session.0)
            .ok_or(GpuError::InvalidArgument)?;

        let color_tex = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wasos-offscreen-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wasos-offscreen-depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let unpadded_row = width.checked_mul(4).ok_or(GpuError::InvalidArgument)?;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = unpadded_row.div_ceil(align) * align;
        let readback_size = (padded_row as u64) * (height as u64);
        let readback_buf = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-offscreen-readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-offscreen-encoder"),
            });
        encode_session_pass(state, &mut encoder, &color_view, &depth_view, cmds);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        state.queue.submit([encoder.finish()]);

        let status = Arc::new(std::sync::Mutex::new(None));
        let status_cb = Arc::clone(&status);
        readback_buf.map_async(wgpu::MapMode::Read, .., move |res| {
            *status_cb.lock().unwrap() = Some(res.is_ok());
        });
        state
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|_| GpuError::RenderFailed)?;
        if !status.lock().unwrap().unwrap_or(false) {
            return Err(GpuError::RenderFailed);
        }

        let mapped = readback_buf
            .get_mapped_range(0..readback_size)
            .map_err(|_| GpuError::RenderFailed)?;
        let mut pixels = vec![0u8; (unpadded_row as usize) * (height as usize)];
        for row in 0..(height as usize) {
            let src_start = row * (padded_row as usize);
            let dst_start = row * (unpadded_row as usize);
            pixels[dst_start..dst_start + (unpadded_row as usize)]
                .copy_from_slice(&mapped[src_start..src_start + (unpadded_row as usize)]);
        }
        drop(mapped);
        readback_buf.unmap();
        Ok(pixels)
    }

    fn build_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: Option<&[GpuHandle]>,
    ) -> Result<GpuHandle, GpuError> {
        if desc.shader.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let cur_pipes = self
            .session_counts
            .get(&session.0)
            .map_or(0, |c| c.pipelines);
        if cur_pipes >= self.limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }

        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let shader_res = state
            .shaders
            .get(&desc.shader.0)
            .ok_or(GpuError::InvalidHandle)?;
        if shader_res.owner != session {
            return Err(GpuError::PermissionDenied);
        }

        let textures = planes
            .map(|p| state.bind_planes(session, p, desc.vertex_layout.has_uv()))
            .transpose()?;
        let attrs_pos_col = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
        ];
        let attrs_pos_norm_col = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 24,
                shader_location: 2,
            },
        ];
        let attrs_pos_uv = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 12,
                shader_location: 1,
            },
        ];
        let attrs_pos_norm_uv = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
        ];
        let attributes: &[wgpu::VertexAttribute] = match desc.vertex_layout {
            GpuVertexLayout::Pos3Color3 => &attrs_pos_col,
            GpuVertexLayout::Pos3Normal3Color3 => &attrs_pos_norm_col,
            GpuVertexLayout::Pos3Uv2 => &attrs_pos_uv,
            GpuVertexLayout::Pos3Normal3Uv2 => &attrs_pos_norm_uv,
        };
        let vertex_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: desc.vertex_layout.stride_bytes() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes,
        })];

        let scope = state.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = state
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(
                    textures
                        .as_ref()
                        .map_or(&state.pipeline_layout, |t| &t.layout),
                ),
                vertex: wgpu::VertexState {
                    module: &shader_res.module,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &vertex_buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: desc.cull_back.then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(desc.depth_test),
                    depth_compare: Some(if desc.depth_test {
                        wgpu::CompareFunction::Less
                    } else {
                        wgpu::CompareFunction::Always
                    }),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader_res.module,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        if block_on(scope.pop()).is_some() {
            return Err(GpuError::ShaderInvalid);
        }

        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        state.pipelines.insert(
            handle.0,
            GpuPipelineResource {
                owner: session,
                layout: desc.vertex_layout,
                pipeline,
                textures,
            },
        );
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        Ok(handle)
    }

    fn ensure_device(&mut self) -> Result<(), GpuError> {
        if self.state.is_some() {
            return Ok(());
        }
        let instance = create_vulkan_instance();
        let (_adapter, device, queue) = request_adapter_and_device(&instance, None)?;
        self.state = Some(build_device_state(instance, device, queue));
        Ok(())
    }

    fn alloc_handle(&mut self) -> Result<GpuHandle, GpuError> {
        let id = self.next_handle;
        if id == 0 || id == u32::MAX {
            return Err(GpuError::QuotaExceeded);
        }
        self.next_handle = id + 1;
        Ok(GpuHandle(id))
    }
}

impl GpuBridge for GpuService {
    fn create_buffer(
        &mut self,
        session: SessionId,
        usage: GpuBufferUsage,
        size: usize,
    ) -> Result<GpuHandle, GpuError> {
        if size == 0 {
            return Err(GpuError::InvalidArgument);
        }
        let aligned = size
            .checked_add(3)
            .map(|v| v & !3)
            .ok_or(GpuError::QuotaExceeded)?;
        if aligned > self.limits.max_buffer_bytes {
            return Err(GpuError::QuotaExceeded);
        }

        let cur = self.session_counts.get(&session.0);
        let cur_buffers = cur.map_or(0, |c| c.buffers + c.textures);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        if cur_buffers >= self.limits.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        if cur_vram
            .checked_add(aligned)
            .is_none_or(|v| v > self.limits.max_session_vram_bytes)
        {
            return Err(GpuError::QuotaExceeded);
        }
        if self
            .total_vram_bytes
            .checked_add(aligned)
            .is_none_or(|v| v > self.limits.max_total_vram_bytes)
        {
            return Err(GpuError::QuotaExceeded);
        }

        self.ensure_device()?;
        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;

        let wgpu_usage = match usage {
            GpuBufferUsage::Vertex => wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            GpuBufferUsage::Uniform => wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            GpuBufferUsage::Index => wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        };
        let buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: aligned as u64,
            usage: wgpu_usage,
            mapped_at_creation: false,
        });
        let uniform_bind_group = if usage == GpuBufferUsage::Uniform {
            Some(state.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &state.uniform_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            }))
        } else {
            None
        };

        state.buffers.insert(
            handle.0,
            GpuBufferResource {
                owner: session,
                usage,
                size: aligned,
                buffer,
                uniform_bind_group,
            },
        );
        let counts = self.session_counts.entry(session.0).or_default();
        counts.buffers += 1;
        counts.vram_bytes += aligned;
        self.total_vram_bytes += aligned;
        Ok(handle)
    }

    fn write_buffer(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), GpuError> {
        if handle.0 == 0 || !offset.is_multiple_of(4) || !data.len().is_multiple_of(4) {
            return Err(GpuError::InvalidArgument);
        }
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let res = state
            .buffers
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle)?;
        if res.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let end = offset
            .checked_add(data.len())
            .ok_or(GpuError::InvalidArgument)?;
        if end > res.size {
            return Err(GpuError::InvalidArgument);
        }
        if !data.is_empty() {
            state.queue.write_buffer(&res.buffer, offset as u64, data);
        }
        Ok(())
    }

    fn create_texture(
        &mut self,
        session: SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        GpuService::create_texture(self, session, desc)
    }

    fn write_texture(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        GpuService::write_texture(self, session, handle, bytes_per_row, data)
    }

    fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        GpuService::create_texture_pipeline(self, session, desc, planes)
    }

    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
        if wgsl.is_empty() {
            return Err(GpuError::ShaderInvalid);
        }
        if wgsl.len() > self.limits.max_shader_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur_shaders = self.session_counts.get(&session.0).map_or(0, |c| c.shaders);
        if cur_shaders >= self.limits.max_shaders_per_session {
            return Err(GpuError::QuotaExceeded);
        }

        self.ensure_device()?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let scope = state.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = state
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
        if block_on(scope.pop()).is_some() {
            return Err(GpuError::ShaderInvalid);
        }

        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        state.shaders.insert(
            handle.0,
            GpuShaderResource {
                owner: session,
                module,
            },
        );
        self.session_counts.entry(session.0).or_default().shaders += 1;
        Ok(handle)
    }

    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        self.build_pipeline(session, desc, None)
    }

    fn submit_commands(&mut self, session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError> {
        let cmds = decode_gpu_commands(cmd_bytes, &self.limits)?;
        self.ensure_device()?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;

        let mut textured_without_uniform = false;
        let mut cur_layout: Option<GpuVertexLayout> = None;
        let mut cur_vbuf_size: Option<usize> = None;
        let mut cur_ibuf_size: Option<usize> = None;

        for cmd in &cmds {
            match *cmd {
                GpuCommand::Clear { .. } => {}
                GpuCommand::SetPipeline(h) => {
                    let pl = state.pipelines.get(&h.0).ok_or(GpuError::InvalidHandle)?;
                    if pl.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    textured_without_uniform =
                        pl.textures.as_ref().is_some_and(|t| !t.with_uniform);
                    cur_layout = Some(pl.layout);
                }
                GpuCommand::SetVertexBuffer { buffer, .. } => {
                    let buf = state
                        .buffers
                        .get(&buffer.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Vertex {
                        return Err(GpuError::InvalidArgument);
                    }
                    cur_vbuf_size = Some(buf.size);
                }
                GpuCommand::SetUniformBuffer { buffer, .. } => {
                    if textured_without_uniform {
                        return Err(GpuError::InvalidArgument);
                    }
                    let buf = state
                        .buffers
                        .get(&buffer.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Uniform {
                        return Err(GpuError::InvalidArgument);
                    }
                }
                GpuCommand::SetIndexBuffer { buffer } => {
                    let buf = state
                        .buffers
                        .get(&buffer.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Index {
                        return Err(GpuError::InvalidArgument);
                    }
                    cur_ibuf_size = Some(buf.size);
                }
                GpuCommand::Draw {
                    vertex_count,
                    first_vertex,
                } => {
                    let layout = cur_layout.ok_or(GpuError::MalformedCommandStream)?;
                    let vbuf_size = cur_vbuf_size.ok_or(GpuError::MalformedCommandStream)?;
                    let end_v = first_vertex
                        .checked_add(vertex_count)
                        .ok_or(GpuError::InvalidArgument)?;
                    let needed = (end_v as usize)
                        .checked_mul(layout.stride_bytes())
                        .ok_or(GpuError::InvalidArgument)?;
                    if needed > vbuf_size {
                        return Err(GpuError::InvalidArgument);
                    }
                }
                GpuCommand::DrawIndexed {
                    index_count,
                    first_index,
                } => {
                    let _ = cur_layout.ok_or(GpuError::MalformedCommandStream)?;
                    let _ = cur_vbuf_size.ok_or(GpuError::MalformedCommandStream)?;
                    let ibuf_size = cur_ibuf_size.ok_or(GpuError::MalformedCommandStream)?;
                    let end_i = first_index
                        .checked_add(index_count)
                        .ok_or(GpuError::InvalidArgument)?;
                    let needed = (end_i as usize)
                        .checked_mul(4)
                        .ok_or(GpuError::InvalidArgument)?;
                    if needed > ibuf_size {
                        return Err(GpuError::InvalidArgument);
                    }
                }
            }
        }

        self.pending_frames.insert(session.0, cmds);
        Ok(())
    }

    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        if handle.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let state = self.state.as_mut().ok_or(GpuError::InvalidHandle)?;
        if let Some(tex) = state.textures.get(&handle.0) {
            if tex.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            let size = tex.size;
            state.textures.remove(&handle.0);
            // Los bind groups retienen vistas. Invalidar también las pipelines dependientes.
            let before = state.pipelines.len();
            state.pipelines.retain(|_, pl| {
                !pl.textures
                    .as_ref()
                    .is_some_and(|t| t.planes.contains(&handle))
            });
            let removed = before - state.pipelines.len();
            if removed > 0 && self.pending_frames.get(&session.0).is_some_and(|cmds| {
                cmds.iter().any(|cmd| matches!(cmd, GpuCommand::SetPipeline(h) if !state.pipelines.contains_key(&h.0)))
            }) {
                self.pending_frames.remove(&session.0);
            }
            self.total_vram_bytes -= size;
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.pipelines -= removed;
                c.textures -= 1;
                c.vram_bytes -= size;
            }
            return Ok(());
        }
        if let Some(buf) = state.buffers.get(&handle.0) {
            if buf.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            let size = buf.size;
            state.buffers.remove(&handle.0);
            self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.buffers = c.buffers.saturating_sub(1);
                c.vram_bytes = c.vram_bytes.saturating_sub(size);
            }
            return Ok(());
        }
        if let Some(sh) = state.shaders.get(&handle.0) {
            if sh.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            state.shaders.remove(&handle.0);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.shaders = c.shaders.saturating_sub(1);
            }
            return Ok(());
        }
        if let Some(pl) = state.pipelines.get(&handle.0) {
            if pl.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            state.pipelines.remove(&handle.0);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.pipelines = c.pipelines.saturating_sub(1);
            }
            return Ok(());
        }
        Err(GpuError::InvalidHandle)
    }
}

fn create_vulkan_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

fn request_adapter_and_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), GpuError> {
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: surface,
            force_fallback_adapter: true,
            apply_limit_buckets: false,
        }))
    })
    .map_err(|_| GpuError::DeviceUnavailable)?;

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wasos-gpu-device"),
        required_features: wgpu::Features::empty(),
        required_limits:
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::Performance,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        trace: wgpu::Trace::Off,
        default_queue: wgpu::QueueDescriptor::default(),
    }))
    .map_err(|_| GpuError::DeviceUnavailable)?;
    device.on_uncaptured_error(Arc::new(|_| {}));
    Ok((adapter, device, queue))
}

fn build_device_state(
    instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
) -> GpuDeviceState {
    let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wasos-guest-uniform-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wasos-guest-pl"),
        bind_group_layouts: &[Some(&uniform_bgl)],
        immediate_size: 0,
    });
    GpuDeviceState {
        _instance: instance,
        device,
        queue,
        upload_bytes: 0,
        uniform_bgl,
        pipeline_layout,
        textures: BTreeMap::new(),
        buffers: BTreeMap::new(),
        shaders: BTreeMap::new(),
        pipelines: BTreeMap::new(),
    }
}

pub(crate) fn encode_session_pass(
    state: &GpuDeviceState,
    encoder: &mut wgpu::CommandEncoder,
    color_view: &wgpu::TextureView,
    depth_view: &wgpu::TextureView,
    cmds: &[GpuCommand],
) {
    let mut idx = 0usize;
    let initial_clear = match cmds.first() {
        Some(GpuCommand::Clear { r, g, b, a }) => {
            idx = 1;
            wgpu::Color {
                r: *r as f64,
                g: *g as f64,
                b: *b as f64,
                a: *a as f64,
            }
        }
        _ => wgpu::Color {
            r: 0.05,
            g: 0.07,
            b: 0.10,
            a: 1.0,
        },
    };

    let mut clear_color = initial_clear;
    loop {
        let mut restart_clear = None;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wasos-guest-3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let mut bound_pipeline = false;
            while idx < cmds.len() {
                let cmd = cmds[idx];
                idx += 1;
                match cmd {
                    GpuCommand::Clear { r, g, b, a } => {
                        restart_clear = Some(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: a as f64,
                        });
                        break;
                    }
                    GpuCommand::SetPipeline(h) => {
                        if let Some(pl) = state.pipelines.get(&h.0) {
                            pass.set_pipeline(&pl.pipeline);
                            if let Some(t) = &pl.textures {
                                let tex_group = u32::from(t.with_uniform);
                                pass.set_bind_group(tex_group, &t.group, &[]);
                            }
                            bound_pipeline = true;
                        }
                    }
                    GpuCommand::SetVertexBuffer { slot, buffer } => {
                        if let Some(buf) = state.buffers.get(&buffer.0) {
                            pass.set_vertex_buffer(slot, buf.buffer.slice(..));
                        }
                    }
                    GpuCommand::SetUniformBuffer { binding, buffer } => {
                        if let Some(bg) = state
                            .buffers
                            .get(&buffer.0)
                            .and_then(|b| b.uniform_bind_group.as_ref())
                        {
                            pass.set_bind_group(binding, bg, &[]);
                        }
                    }
                    GpuCommand::SetIndexBuffer { buffer } => {
                        if let Some(buf) = state.buffers.get(&buffer.0) {
                            pass.set_index_buffer(buf.buffer.slice(..), wgpu::IndexFormat::Uint32);
                        }
                    }
                    GpuCommand::Draw {
                        vertex_count,
                        first_vertex,
                    } => {
                        if bound_pipeline {
                            pass.draw(first_vertex..(first_vertex + vertex_count), 0..1);
                        }
                    }
                    GpuCommand::DrawIndexed {
                        index_count,
                        first_index,
                    } => {
                        if bound_pipeline {
                            pass.draw_indexed(first_index..(first_index + index_count), 0, 0..1);
                        }
                    }
                }
            }
        }
        match restart_clear {
            Some(c) => clear_color = c,
            None => break,
        }
    }
}
