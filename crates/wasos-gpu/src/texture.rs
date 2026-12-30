use super::*;
use wasos_protocol::{GpuTextureCopy, GpuTextureDesc, GpuTextureFormat, GpuTextureRegion};

pub(super) struct Texture {
    pub owner: SessionId,
    pub size: usize,
    pub desc: GpuTextureDesc,
    pub render_attachment: bool,
    pub image: wgpu::Texture,
}

pub(super) struct TextureBindings {
    pub planes: Vec<GpuHandle>,
    pub group: wgpu::BindGroup,
    pub layout: wgpu::PipelineLayout,
    pub with_uniform: bool,
}

impl GpuDeviceState {
    fn owned_texture(&self, session: SessionId, handle: GpuHandle) -> Result<&Texture, GpuError> {
        let tex = self
            .textures
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle)?;
        if tex.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        Ok(tex)
    }

    // Grupo 0 (legacy TX03) o grupo 1 (UV + uniforme TX04): RGBA o Y/U/V en 0..=2, sampler lineal en 3.
    pub(super) fn bind_planes(
        &self,
        session: SessionId,
        planes: &[GpuHandle],
        with_uniform: bool,
    ) -> Result<TextureBindings, GpuError> {
        let format = match planes.len() {
            1 => GpuTextureFormat::Rgba8Unorm,
            3 => GpuTextureFormat::R8Unorm,
            _ => return Err(GpuError::InvalidArgument),
        };
        let mut views = Vec::new();
        let mut entries = Vec::new();
        for (binding, &handle) in planes.iter().enumerate() {
            let tex = self.owned_texture(session, handle)?;
            if !tex.desc.format.is_color() || tex.desc.format != format {
                return Err(GpuError::InvalidArgument);
            }
            views.push(tex.image.create_view(&Default::default()));
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: binding as u32,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let bgl = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("video"),
                entries: &entries,
            });
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut resources: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(i, view)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect();
        resources.push(wgpu::BindGroupEntry {
            binding: 3,
            resource: wgpu::BindingResource::Sampler(&sampler),
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("video"),
            layout: &bgl,
            entries: &resources,
        });
        let layout = if with_uniform {
            self.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("video-uv"),
                    bind_group_layouts: &[Some(&self.uniform_bgl), Some(&bgl)],
                    immediate_size: 0,
                })
        } else {
            self.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("video"),
                    bind_group_layouts: &[Some(&bgl)],
                    immediate_size: 0,
                })
        };
        Ok(TextureBindings {
            planes: planes.to_vec(),
            group,
            layout,
            with_uniform,
        })
    }
}

impl GpuService {
    pub fn active_textures(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.textures.len())
    }

    pub fn create_texture(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        self.create_texture_inner(session, desc, false)
    }

    pub fn create_render_target(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        self.create_texture_inner(session, desc, true)
    }

    fn create_texture_inner(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
        render_attachment: bool,
    ) -> Result<GpuHandle, GpuError> {
        if !render_attachment && !desc.format.is_color() {
            return Err(GpuError::InvalidArgument);
        }
        let mut effective = self.effective_session_limits(session);
        effective.max_total_vram_bytes = self.effective_total_vram_limit();
        let size = desc.vram_bytes(
            &effective,
            self.session_vram_bytes(session),
            self.total_vram_bytes,
        )?;
        // Las texturas diminutas también consumen una plaza de recurso.
        if self
            .session_counts
            .get(&session.0)
            .is_some_and(|c| c.buffers + c.textures >= effective.max_buffers_per_session)
        {
            return Err(GpuError::QuotaExceeded);
        }
        self.ensure_device()?;
        let handle = self.alloc_handle()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        if desc.width.max(desc.height) > state.device.limits().max_texture_dimension_2d {
            return Err(GpuError::QuotaExceeded);
        }
        let (wgpu_format, usage) = match (desc.format, render_attachment) {
            (GpuTextureFormat::Rgba8Unorm, false) => (
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
            ),
            (GpuTextureFormat::R8Unorm, false) => (
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
            ),
            (GpuTextureFormat::Rgba8Unorm, true) => (
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
            ),
            (GpuTextureFormat::R8Unorm, true) => (
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
            ),
            (GpuTextureFormat::Depth32Float, true) => (
                wgpu::TextureFormat::Depth32Float,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            (GpuTextureFormat::Depth32Float, false) => return Err(GpuError::InvalidArgument),
        };
        let scope = state
            .device
            .push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let image = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(if render_attachment {
                "wasos-render-target"
            } else {
                "video-plane"
            }),
            size: wgpu::Extent3d {
                width: desc.width,
                height: desc.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu_format,
            usage,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        if block_on(scope.pop()).is_some() {
            return Err(GpuError::QuotaExceeded);
        }
        state.textures.insert(
            handle.0,
            Texture {
                owner: session,
                desc,
                size,
                render_attachment,
                image,
            },
        );
        let counts = self.session_counts.entry(session.0).or_default();
        counts.textures += 1;
        counts.vram_bytes += size;
        self.total_vram_bytes += size;
        Ok(handle)
    }

    /// Sustituye el plano completo, sin padding ni lectura de vuelta.
    pub fn write_texture(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let budget = self
            .effective_session_limits(session)
            .max_session_vram_bytes;
        let state = self.state.as_mut().ok_or(GpuError::InvalidHandle)?;
        let tex = state.owned_texture(session, handle)?;
        if !tex.desc.format.is_color() {
            return Err(GpuError::InvalidArgument);
        }
        if bytes_per_row as usize != tex.desc.width as usize * tex.desc.format.bytes_per_pixel()
            || data.len() != tex.size
        {
            return Err(GpuError::InvalidArgument);
        }
        // wgpu retiene las subidas hasta submit. Acotar también las ráfagas sin dibujo.
        // Un coste mínimo limita el número de transferencias diminutas por lote.
        let row = bytes_per_row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let charge = (row as usize * tex.desc.height as usize).max(64 * 1024);
        if state.upload_bytes > 0 && state.upload_bytes + charge > budget {
            let index = state.queue.submit([]);
            state
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: index,
                    timeout: Some(std::time::Duration::from_secs(2)),
                })
                .map_err(|_| GpuError::RenderFailed)?;
        }
        let next = if state.upload_bytes + charge > budget {
            charge
        } else {
            state.upload_bytes + charge
        };
        state.queue.write_texture(
            tex.image.as_image_copy(),
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
            tex.image.size(),
        );
        state.upload_bytes = next;
        Ok(())
    }

    /// Sustituye una región rectangular `(x, y, width, height)` de una textura propia (GQ09).
    pub fn write_texture_region(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        region: GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        if handle.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let budget = self
            .effective_session_limits(session)
            .max_session_vram_bytes;
        let state = self.state.as_mut().ok_or(GpuError::InvalidHandle)?;
        let tex = state.owned_texture(session, handle)?;
        region.validate_against(tex.desc)?;
        if (bytes_per_row as usize) > budget {
            return Err(GpuError::InvalidArgument);
        }
        let min_bytes = region.validate_rows(tex.desc.format, bytes_per_row, data.len())?;
        let row = bytes_per_row
            .checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            .ok_or(GpuError::InvalidArgument)?;
        let charge = (row as usize)
            .checked_mul(region.height as usize)
            .ok_or(GpuError::QuotaExceeded)?
            .max(64 * 1024);
        if state.upload_bytes > 0 && state.upload_bytes.saturating_add(charge) > budget {
            let index = state.queue.submit([]);
            state
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: index,
                    timeout: Some(std::time::Duration::from_secs(2)),
                })
                .map_err(|_| GpuError::RenderFailed)?;
        }
        let next = if state.upload_bytes.saturating_add(charge) > budget {
            charge
        } else {
            state.upload_bytes + charge
        };
        state.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex.image,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: region.x,
                    y: region.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &data[..min_bytes],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: (region.height > 1).then_some(bytes_per_row),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: region.width,
                height: region.height,
                depth_or_array_layers: 1,
            },
        );
        state.upload_bytes = next;
        Ok(())
    }

    /// Copia una región rectangular entre dos texturas compatibles propias dentro de la GPU (GQ11).
    pub fn copy_texture(
        &mut self,
        session: SessionId,
        src: GpuHandle,
        dst: GpuHandle,
        copy: GpuTextureCopy,
    ) -> Result<(), GpuError> {
        if src.0 == 0 || dst.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if src == dst {
            return Err(GpuError::InvalidArgument);
        }
        let state = self.state.as_ref().ok_or(GpuError::InvalidHandle)?;
        let src_tex = state.owned_texture(session, src)?;
        let dst_tex = state.owned_texture(session, dst)?;
        copy.validate_against(src_tex.desc, dst_tex.desc)?;
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-copy-texture"),
            });
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &src_tex.image,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: copy.src_x,
                    y: copy.src_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &dst_tex.image,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: copy.dst_x,
                    y: copy.dst_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: copy.width,
                height: copy.height,
                depth_or_array_layers: 1,
            },
        );
        state.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Fija los planos a la pipeline. La actualización de píxeles reutiliza los bindings.
    pub fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        self.build_pipeline(session, desc, Some(planes))
    }
}
