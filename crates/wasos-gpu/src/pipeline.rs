//! Compilación y validación de pipelines gráficos (`wgpu` + layouts de vértices).

use crate::{GpuPipelineResource, GpuService, block_on};
use wasos_protocol::{GpuError, GpuHandle, GpuPipelineDesc, GpuVertexLayout, SessionId};

impl GpuService {
    pub(crate) fn build_pipeline(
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
            },
        );
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        Ok(handle)
    }
}
