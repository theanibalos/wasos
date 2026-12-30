use crate::GpuDeviceState;
use std::ffi::{c_ulong, c_void};
use std::ptr::NonNull;
use wasos_protocol::{GpuCommand, GpuError, NativeWindowHandle};

const BLIT_WGSL: &str = r#"
struct RectUniform {
    bounds: vec4<f32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<uniform> rect: RectUniform;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
    );
    let uv = uvs[vid];
    let x = mix(rect.bounds.x, rect.bounds.z, uv.x);
    let y = mix(rect.bounds.w, rect.bounds.y, uv.y);
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(src_tex, src_samp, in.uv, 0.0);
}
"#;

struct TextureLayer {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct SceneTargets {
    width: u32,
    height: u32,
    _color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

pub(crate) struct WindowPresenter {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    blit_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    blit_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    chrome_rect_buf: wgpu::Buffer,
    content_rect_buf: wgpu::Buffer,
    sw2d_rect_buf: wgpu::Buffer,
    chrome_layer: Option<TextureLayer>,
    sw2d_layer: Option<TextureLayer>,
    scene_targets: Option<SceneTargets>,
}

pub(crate) unsafe fn create_surface_from_native(
    instance: &wgpu::Instance,
    handle: NativeWindowHandle,
) -> Result<wgpu::Surface<'static>, GpuError> {
    use wgpu::rwh::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
        XlibDisplayHandle, XlibWindowHandle,
    };

    let target = match handle {
        NativeWindowHandle::Wayland { display, surface } => {
            let disp = NonNull::new(display as *mut c_void).ok_or(GpuError::DeviceUnavailable)?;
            let surf = NonNull::new(surface as *mut c_void).ok_or(GpuError::DeviceUnavailable)?;
            wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                    disp,
                ))),
                raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(surf)),
            }
        }
        NativeWindowHandle::X11 { display, window } => {
            if window == 0 {
                return Err(GpuError::DeviceUnavailable);
            }
            let rwh = RawWindowHandle::Xlib(XlibWindowHandle::new(window as c_ulong));
            let rdh = NonNull::new(display as *mut c_void)
                .map(|ptr| RawDisplayHandle::Xlib(XlibDisplayHandle::new(Some(ptr), 0)));
            wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: rdh,
                raw_window_handle: rwh,
            }
        }
    };

    // SAFETY: El caller garantiza que la ventana nativa permanece viva mientras exista `WindowPresenter`.
    unsafe { instance.create_surface_unsafe(target) }.map_err(|_| GpuError::DeviceUnavailable)
}

impl WindowPresenter {
    pub(crate) fn new(
        surface: wgpu::Surface<'static>,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        let caps = surface.get_capabilities(adapter);
        if caps.formats.is_empty() {
            return Err(GpuError::DeviceUnavailable);
        }
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .unwrap_or(caps.formats[0]);

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };

        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        };
        surface.configure(device, &config);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wasos-blit-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wasos-blit-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wasos-blit-pl"),
            bind_group_layouts: &[Some(&blit_bgl)],
            immediate_size: 0,
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wasos-blit-shader"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });

        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wasos-blit-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wasos-overlay-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let chrome_rect_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-chrome-rect"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let content_rect_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-content-rect"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sw2d_rect_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-sw2d-rect"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            config,
            blit_pipeline,
            overlay_pipeline,
            blit_bgl,
            sampler,
            chrome_rect_buf,
            content_rect_buf,
            sw2d_rect_buf,
            chrome_layer: None,
            sw2d_layer: None,
            scene_targets: None,
        })
    }

    fn ensure_swapchain_size(&mut self, device: &wgpu::Device, win_w: u32, win_h: u32) {
        let target_w = win_w.max(1);
        let target_h = win_h.max(1);
        if self.config.width != target_w || self.config.height != target_h {
            self.config.width = target_w;
            self.config.height = target_h;
            self.surface.configure(device, &self.config);
        }
    }

    fn acquire_frame(
        &mut self,
        device: &wgpu::Device,
    ) -> Result<Option<wgpu::SurfaceTexture>, GpuError> {
        for attempt in 0..2 {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(tex)
                | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => return Ok(Some(tex)),
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(None);
                }
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    if attempt == 0 {
                        self.surface.configure(device, &self.config);
                    } else {
                        return Err(GpuError::RenderFailed);
                    }
                }
                wgpu::CurrentSurfaceTexture::Validation => return Err(GpuError::RenderFailed),
            }
        }
        Ok(None)
    }

    fn create_rgba_layer(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        rect_buf: &wgpu::Buffer,
        label: &str,
    ) -> TextureLayer {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: rect_buf.as_entire_binding(),
                },
            ],
        });
        TextureLayer {
            width,
            height,
            texture,
            bind_group,
        }
    }

    fn upload_chrome(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        let recreate = self
            .chrome_layer
            .as_ref()
            .is_none_or(|l| l.width != w || l.height != h);
        if recreate {
            self.chrome_layer =
                Some(self.create_rgba_layer(device, w, h, &self.chrome_rect_buf, "chrome-layer"));
        }
        if let Some(layer) = &self.chrome_layer {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &layer.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn upload_sw2d(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        let recreate = self
            .sw2d_layer
            .as_ref()
            .is_none_or(|l| l.width != w || l.height != h);
        if recreate {
            self.sw2d_layer =
                Some(self.create_rgba_layer(device, w, h, &self.sw2d_rect_buf, "sw2d-layer"));
        }
        if let Some(layer) = &self.sw2d_layer {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &layer.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn ensure_scene_targets(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let recreate = self
            .scene_targets
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h);
        if !recreate {
            return;
        }
        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wasos-scene-color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wasos-scene-depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wasos-scene-bg"),
            layout: &self.blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.content_rect_buf.as_entire_binding(),
                },
            ],
        });
        self.scene_targets = Some(SceneTargets {
            width: w,
            height: h,
            _color_tex: color_tex,
            color_view,
            _depth_tex: depth_tex,
            depth_view,
            bind_group,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_3d(
        &mut self,
        state: &mut GpuDeviceState,
        cmds: &[GpuCommand],
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), GpuError> {
        if win_w == 0 || win_h == 0 {
            return Ok(());
        }
        let win_w = win_w.max(1);
        let win_h = win_h.max(2);
        let chrome_h = chrome_h.clamp(1, win_h - 1);
        let expected_chrome = (win_w as usize)
            .checked_mul(chrome_h as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or(GpuError::InvalidArgument)?;
        if chrome_rgba.len() != expected_chrome {
            return Err(GpuError::InvalidArgument);
        }
        if let Some(rect) = scene_dst {
            validate_present_rect(win_w, win_h, chrome_h, rect)?;
        }
        if let Some((ow, oh, orgba, dst)) = overlay {
            let expected_overlay = (ow as usize)
                .checked_mul(oh as usize)
                .and_then(|p| p.checked_mul(4))
                .ok_or(GpuError::InvalidArgument)?;
            if ow == 0 || oh == 0 || orgba.len() != expected_overlay {
                return Err(GpuError::InvalidArgument);
            }
            validate_present_rect(win_w, win_h, chrome_h, dst)?;
        }

        self.ensure_swapchain_size(&state.device, win_w, win_h);
        let Some(frame) = self.acquire_frame(&state.device)? else {
            return Ok(());
        };

        let content_h = (win_h - chrome_h).max(1);
        let (sx, sy, sw, sh) = scene_dst.unwrap_or((0, chrome_h, win_w, content_h));
        self.upload_chrome(&state.device, &state.queue, win_w, chrome_h, chrome_rgba);
        self.ensure_scene_targets(&state.device, sw, sh);

        let chrome_ndc = to_ndc_rect(
            0.0,
            0.0,
            win_w as f32,
            chrome_h as f32,
            win_w as f32,
            win_h as f32,
        );
        let content_ndc = to_ndc_rect(
            sx as f32,
            sy as f32,
            sw as f32,
            sh as f32,
            win_w as f32,
            win_h as f32,
        );
        state
            .queue
            .write_buffer(&self.chrome_rect_buf, 0, &f32_slice_to_bytes(&chrome_ndc));
        state
            .queue
            .write_buffer(&self.content_rect_buf, 0, &f32_slice_to_bytes(&content_ndc));

        if let Some((ow, oh, orgba, (dx, dy, dw, dh))) = overlay {
            self.upload_sw2d(&state.device, &state.queue, ow, oh, orgba);
            let overlay_ndc = to_ndc_rect(
                dx as f32,
                dy as f32,
                dw as f32,
                dh as f32,
                win_w as f32,
                win_h as f32,
            );
            state
                .queue
                .write_buffer(&self.sw2d_rect_buf, 0, &f32_slice_to_bytes(&overlay_ndc));
        }

        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-3d-frame"),
            });

        if let Some(scene) = &self.scene_targets {
            crate::encode_session_pass(
                state,
                &mut encoder,
                &scene.color_view,
                &scene.depth_view,
                scene.width,
                scene.height,
                cmds,
            );
        }

        let swap_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wasos-composite-3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &swap_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 18.0 / 255.0,
                            g: 22.0 / 255.0,
                            b: 28.0 / 255.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blit_pipeline);
            if let Some(scene) = &self.scene_targets {
                pass.set_bind_group(0, &scene.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
            if overlay.is_some()
                && let Some(sw2d) = &self.sw2d_layer
            {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, &sw2d.bind_group, &[]);
                pass.draw(0..6, 0..1);
                pass.set_pipeline(&self.blit_pipeline);
            }
            if let Some(chrome) = &self.chrome_layer {
                pass.set_bind_group(0, &chrome.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
        }

        state.queue.submit([encoder.finish()]);
        state.queue.present(frame);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_2d(
        &mut self,
        state: &GpuDeviceState,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), GpuError> {
        let win_w = win_w.max(1);
        let win_h = win_h.max(2);
        let chrome_h = chrome_h.clamp(1, win_h - 1);
        let expected_chrome = (win_w as usize)
            .checked_mul(chrome_h as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or(GpuError::InvalidArgument)?;
        let expected_fb = (fb_w as usize)
            .checked_mul(fb_h as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or(GpuError::InvalidArgument)?;
        if fb_w == 0
            || fb_h == 0
            || chrome_rgba.len() != expected_chrome
            || fb_rgba.len() != expected_fb
        {
            return Err(GpuError::InvalidArgument);
        }
        validate_present_rect(win_w, win_h, chrome_h, dst_rect)?;

        self.ensure_swapchain_size(&state.device, win_w, win_h);
        let Some(frame) = self.acquire_frame(&state.device)? else {
            return Ok(());
        };

        self.upload_chrome(&state.device, &state.queue, win_w, chrome_h, chrome_rgba);
        self.upload_sw2d(&state.device, &state.queue, fb_w, fb_h, fb_rgba);

        let chrome_ndc = to_ndc_rect(
            0.0,
            0.0,
            win_w as f32,
            chrome_h as f32,
            win_w as f32,
            win_h as f32,
        );
        let (dx, dy, dw, dh) = dst_rect;
        let content_ndc = to_ndc_rect(
            dx as f32,
            dy as f32,
            dw as f32,
            dh as f32,
            win_w as f32,
            win_h as f32,
        );
        state
            .queue
            .write_buffer(&self.chrome_rect_buf, 0, &f32_slice_to_bytes(&chrome_ndc));
        state
            .queue
            .write_buffer(&self.sw2d_rect_buf, 0, &f32_slice_to_bytes(&content_ndc));

        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-2d-frame"),
            });
        let swap_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wasos-composite-2d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &swap_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 18.0 / 255.0,
                            g: 22.0 / 255.0,
                            b: 28.0 / 255.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.blit_pipeline);
            if let Some(sw2d) = &self.sw2d_layer {
                pass.set_bind_group(0, &sw2d.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
            if let Some(chrome) = &self.chrome_layer {
                pass.set_bind_group(0, &chrome.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
        }

        state.queue.submit([encoder.finish()]);
        state.queue.present(frame);
        Ok(())
    }
}

fn validate_present_rect(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    rect: (u32, u32, u32, u32),
) -> Result<(), GpuError> {
    let (x, y, w, h) = rect;
    if win_w == 0 || win_h < 2 || chrome_h == 0 || chrome_h >= win_h {
        return Err(GpuError::InvalidArgument);
    }
    if w == 0 || h == 0 || y < chrome_h {
        return Err(GpuError::InvalidArgument);
    }
    if x.checked_add(w).is_none_or(|r| r > win_w) || y.checked_add(h).is_none_or(|b| b > win_h) {
        return Err(GpuError::InvalidArgument);
    }
    Ok(())
}

fn to_ndc_rect(px: f32, py: f32, pw: f32, ph: f32, win_w: f32, win_h: f32) -> [f32; 4] {
    let left = (px / win_w) * 2.0 - 1.0;
    let right = ((px + pw) / win_w) * 2.0 - 1.0;
    let top = 1.0 - (py / win_h) * 2.0;
    let bottom = 1.0 - ((py + ph) / win_h) * 2.0;
    [left, bottom, right, top]
}

fn f32_slice_to_bytes(vals: &[f32; 4]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (idx, v) in vals.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}
