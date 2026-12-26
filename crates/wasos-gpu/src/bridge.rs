//! Implementación de `GpuBridge` para `GpuService` (recursos, comandos y cuotas).

use crate::{GpuBufferResource, GpuService, GpuShaderResource, block_on};
use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuCommand, GpuError, GpuHandle, GpuPipelineDesc, GpuVertexLayout,
    SessionId, decode_gpu_commands,
};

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
        let sess_limits = self.effective_session_limits(session);
        let total_limit = self.effective_total_vram_limit();
        if aligned > sess_limits.max_buffer_bytes {
            return Err(GpuError::QuotaExceeded);
        }

        let cur = self.session_counts.get(&session.0);
        let cur_buffers = cur.map_or(0, |c| c.buffers + c.textures);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        if cur_buffers >= sess_limits.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        if cur_vram
            .checked_add(aligned)
            .is_none_or(|v| v > sess_limits.max_session_vram_bytes)
        {
            return Err(GpuError::QuotaExceeded);
        }
        if self
            .total_vram_bytes
            .checked_add(aligned)
            .is_none_or(|v| v > total_limit)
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
        let sess_limits = self.effective_session_limits(session);
        if wgsl.len() > sess_limits.max_shader_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur_counts = self.session_counts.get(&session.0);
        let cur_shaders = cur_counts.map_or(0, |c| c.shaders);
        let cur_compiles = cur_counts.map_or(0, |c| c.shader_compiles);
        if cur_shaders >= sess_limits.max_shaders_per_session
            || cur_compiles >= self.budget.max_shader_compiles_per_session
            || self.total_shader_compiles >= self.budget.max_shader_compiles_global
        {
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
        let counts = self.session_counts.entry(session.0).or_default();
        counts.shaders += 1;
        counts.shader_compiles += 1;
        self.total_shader_compiles += 1;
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
        self.reap_window_work();
        let cur_counts = self.session_counts.get(&session.0);
        let cur_submissions = cur_counts.map_or(0, |c| c.command_submissions);
        let cur_inflight = cur_counts.map_or(0, |c| c.inflight_work);
        if cur_submissions >= self.budget.max_command_submissions_per_session
            || cur_inflight >= self.budget.max_inflight_per_session
            || self.total_inflight_work >= self.budget.max_inflight_global
        {
            return Err(GpuError::QuotaExceeded);
        }
        let sess_limits = self.effective_session_limits(session);
        let cmds = decode_gpu_commands(cmd_bytes, &sess_limits)?;
        self.ensure_device()?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;

        let mut textured_without_uniform = false;
        let mut cur_layout: Option<GpuVertexLayout> = None;
        let mut cur_vbuf_size: Option<usize> = None;
        let mut cur_ibuf_size: Option<usize> = None;

        for cmd in &cmds {
            match *cmd {
                GpuCommand::Clear { .. } | GpuCommand::SetScissorRect { .. } => {}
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
        let counts = self.session_counts.entry(session.0).or_default();
        counts.command_submissions += 1;
        counts.inflight_work += 1;
        self.total_command_submissions += 1;
        self.total_inflight_work += 1;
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
