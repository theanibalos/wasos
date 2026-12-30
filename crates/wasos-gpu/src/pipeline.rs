//! Compilación y validación de pipelines gráficos y de cómputo (`wgpu` + layouts).

use crate::{
    GpuBindGroupResource, GpuComputePipelineResource, GpuPipelineResource, GpuService, block_on,
};
use std::collections::BTreeSet;
use wasos_protocol::{
    GPU_MAX_BIND_GROUP_ENTRIES, GPU_MAX_BIND_GROUPS_PER_PIPELINE, GPU_MAX_BINDING_SLOT,
    GPU_MAX_COMPUTE_ENTRY_BYTES, GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage, GpuError,
    GpuHandle, GpuPipelineDesc, GpuVertexLayout, SessionId,
};

impl GpuService {
    pub(crate) fn build_bind_group(
        &mut self,
        session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        if entries.is_empty() || entries.len() > GPU_MAX_BIND_GROUP_ENTRIES {
            return Err(GpuError::InvalidArgument);
        }
        let max_bgs = self.max_bind_groups_for(session);
        let cur_bgs = self
            .session_counts
            .get(&session.0)
            .map_or(0, |c| c.bind_groups);
        if cur_bgs >= max_bgs {
            return Err(GpuError::QuotaExceeded);
        }
        self.ensure_device()?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;

        let mut seen = BTreeSet::new();
        let mut layout_entries = Vec::with_capacity(entries.len());
        let mut tex_views: Vec<(usize, wgpu::TextureView)> = Vec::new();
        let mut sampler_idx: Vec<usize> = Vec::new();
        let mut signature = Vec::with_capacity(entries.len());
        let mut ref_buffers = Vec::new();
        let mut writable_buffers = Vec::new();
        let mut ref_textures = Vec::new();

        for (i, entry) in entries.iter().enumerate() {
            if entry.binding > GPU_MAX_BINDING_SLOT || !seen.insert(entry.binding) {
                return Err(GpuError::InvalidArgument);
            }
            match entry.kind {
                GpuBindEntryKind::UniformBuffer => {
                    let buf = state
                        .buffers
                        .get(&entry.handle.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Uniform {
                        return Err(GpuError::InvalidArgument);
                    }
                    ref_buffers.push(entry.handle);
                    layout_entries.push(wgpu::BindGroupLayoutEntry {
                        binding: entry.binding,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT
                            | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    });
                }
                GpuBindEntryKind::StorageBufferReadOnly => {
                    let buf = state
                        .buffers
                        .get(&entry.handle.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Storage {
                        return Err(GpuError::InvalidArgument);
                    }
                    ref_buffers.push(entry.handle);
                    layout_entries.push(wgpu::BindGroupLayoutEntry {
                        binding: entry.binding,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT
                            | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    });
                }
                GpuBindEntryKind::StorageBufferReadWrite => {
                    let buf = state
                        .buffers
                        .get(&entry.handle.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if buf.usage != GpuBufferUsage::Storage {
                        return Err(GpuError::InvalidArgument);
                    }
                    ref_buffers.push(entry.handle);
                    writable_buffers.push(entry.handle);
                    layout_entries.push(wgpu::BindGroupLayoutEntry {
                        binding: entry.binding,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    });
                }
                GpuBindEntryKind::Texture2D => {
                    let tex = state
                        .textures
                        .get(&entry.handle.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if tex.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if !tex.desc.format.is_color() {
                        return Err(GpuError::InvalidArgument);
                    }
                    ref_textures.push(entry.handle);
                    tex_views.push((
                        i,
                        tex.image
                            .create_view(&wgpu::TextureViewDescriptor::default()),
                    ));
                    layout_entries.push(wgpu::BindGroupLayoutEntry {
                        binding: entry.binding,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    });
                }
                GpuBindEntryKind::SamplerLinear => {
                    if entry.handle.0 != 0 {
                        return Err(GpuError::InvalidArgument);
                    }
                    sampler_idx.push(i);
                    layout_entries.push(wgpu::BindGroupLayoutEntry {
                        binding: entry.binding,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    });
                }
            }
            signature.push((entry.binding, entry.kind));
        }
        signature.sort_by_key(|(b, _)| *b);

        let linear_sampler = (!sampler_idx.is_empty()).then(|| {
            state.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        });

        let scope = state.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let bgl = state
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("wasos-flex-bgl"),
                entries: &layout_entries,
            });
        let mut bg_entries = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let resource = match entry.kind {
                GpuBindEntryKind::UniformBuffer
                | GpuBindEntryKind::StorageBufferReadOnly
                | GpuBindEntryKind::StorageBufferReadWrite => {
                    let buf = &state.buffers[&entry.handle.0];
                    buf.buffer.as_entire_binding()
                }
                GpuBindEntryKind::Texture2D => {
                    let (_, view) = tex_views.iter().find(|(idx, _)| *idx == i).unwrap();
                    wgpu::BindingResource::TextureView(view)
                }
                GpuBindEntryKind::SamplerLinear => {
                    wgpu::BindingResource::Sampler(linear_sampler.as_ref().unwrap())
                }
            };
            bg_entries.push(wgpu::BindGroupEntry {
                binding: entry.binding,
                resource,
            });
        }
        let group = state.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wasos-flex-bg"),
            layout: &bgl,
            entries: &bg_entries,
        });
        if block_on(scope.pop()).is_some() {
            return Err(GpuError::InvalidArgument);
        }

        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        state.bind_groups.insert(
            handle.0,
            GpuBindGroupResource {
                owner: session,
                bgl,
                group,
                signature,
                buffers: ref_buffers,
                writable_buffers,
                textures: ref_textures,
            },
        );
        self.session_counts
            .entry(session.0)
            .or_default()
            .bind_groups += 1;
        Ok(handle)
    }

    pub(crate) fn build_bind_group_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE {
            return Err(GpuError::InvalidArgument);
        }
        self.build_pipeline_inner(session, desc, None, Some(bind_groups))
    }

    pub(crate) fn build_compute_pipeline(
        &mut self,
        session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if shader.0 == 0 || bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE {
            return Err(GpuError::InvalidArgument);
        }
        let entry = if entry_point.is_empty() {
            "cs_main"
        } else {
            entry_point
        };
        if entry.len() > GPU_MAX_COMPUTE_ENTRY_BYTES {
            return Err(GpuError::InvalidArgument);
        }
        let cur_pipes = self
            .session_counts
            .get(&session.0)
            .map_or(0, |c| c.pipelines);
        if cur_pipes
            >= self
                .effective_session_limits(session)
                .max_pipelines_per_session
        {
            return Err(GpuError::QuotaExceeded);
        }

        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let shader_res = state
            .shaders
            .get(&shader.0)
            .ok_or(GpuError::InvalidHandle)?;
        if shader_res.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let mut bgls = Vec::with_capacity(bind_groups.len());
        let mut bgl_signatures = Vec::with_capacity(bind_groups.len());
        for &bg_h in bind_groups {
            let bg = state
                .bind_groups
                .get(&bg_h.0)
                .ok_or(GpuError::InvalidHandle)?;
            if bg.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            bgls.push(Some(&bg.bgl));
            bgl_signatures.push(bg.signature.clone());
        }

        let scope = state.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline_layout =
            state
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("wasos-compute-pl"),
                    bind_group_layouts: &bgls,
                    immediate_size: 0,
                });
        let pipeline = state
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("wasos-compute-pipe"),
                layout: Some(&pipeline_layout),
                module: &shader_res.module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
        if block_on(scope.pop()).is_some() {
            return Err(GpuError::ShaderInvalid);
        }

        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        state.compute_pipelines.insert(
            handle.0,
            GpuComputePipelineResource {
                owner: session,
                pipeline,
                bgl_signatures,
            },
        );
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        Ok(handle)
    }

    pub(crate) fn build_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: Option<&[GpuHandle]>,
    ) -> Result<GpuHandle, GpuError> {
        self.build_pipeline_inner(session, desc, planes, None)
    }

    fn build_pipeline_inner(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: Option<&[GpuHandle]>,
        custom_groups: Option<&[GpuHandle]>,
    ) -> Result<GpuHandle, GpuError> {
        if desc.shader.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let cur_pipes = self
            .session_counts
            .get(&session.0)
            .map_or(0, |c| c.pipelines);
        if cur_pipes
            >= self
                .effective_session_limits(session)
                .max_pipelines_per_session
        {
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
        let (custom_layout, bgl_signatures) = if let Some(groups) = custom_groups {
            let mut bgls = Vec::with_capacity(groups.len());
            let mut sigs = Vec::with_capacity(groups.len());
            for &bg_h in groups {
                let bg = state
                    .bind_groups
                    .get(&bg_h.0)
                    .ok_or(GpuError::InvalidHandle)?;
                if bg.owner != session {
                    return Err(GpuError::PermissionDenied);
                }
                bgls.push(Some(&bg.bgl));
                sigs.push(bg.signature.clone());
            }
            let pl = state
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("wasos-flex-render-pl"),
                    bind_group_layouts: &bgls,
                    immediate_size: 0,
                });
            (Some(pl), sigs)
        } else {
            (None, Vec::new())
        };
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
                layout: Some(custom_layout.as_ref().unwrap_or_else(|| {
                    textures
                        .as_ref()
                        .map_or(&state.pipeline_layout, |t| &t.layout)
                })),
                vertex: wgpu::VertexState {
                    module: &shader_res.module,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &vertex_buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: if desc.line_list {
                        wgpu::PrimitiveTopology::LineList
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: (!desc.line_list && desc.cull_back).then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(desc.depth_test),
                    depth_compare: Some(if desc.depth_test {
                        if desc.line_list {
                            wgpu::CompareFunction::LessEqual
                        } else {
                            wgpu::CompareFunction::Less
                        }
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
                        blend: desc.alpha_blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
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
                bgl_signatures,
            },
        );
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        Ok(handle)
    }
}
