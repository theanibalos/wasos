//! Implementación de `GpuBridge` para `GpuService` (recursos, comandos y cuotas).

use crate::{GpuBufferResource, GpuService, GpuShaderResource, block_on};
use wasos_protocol::{
    GpuBindGroupEntry, GpuBridge, GpuBufferUsage, GpuCommand, GpuError, GpuHandle, GpuPipelineDesc,
    GpuVertexLayout, SessionId, decode_gpu_commands,
};

impl GpuBridge for GpuService {
    fn profile(&self, session: SessionId) -> wasos_protocol::GpuProfile {
        wasos_protocol::GpuProfile::from_limits(self.session_limits(session))
    }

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
            GpuBufferUsage::Storage => {
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::INDEX
            }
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

    fn create_render_target(
        &mut self,
        session: SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        GpuService::create_render_target(self, session, desc)
    }

    fn create_bind_group(
        &mut self,
        session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        self.build_bind_group(session, entries)
    }

    fn create_bind_group_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        self.build_bind_group_pipeline(session, desc, bind_groups)
    }

    fn create_compute_pipeline(
        &mut self,
        session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        self.build_compute_pipeline(session, shader, entry_point, bind_groups)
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
        let mut in_compute_pass = false;
        let mut in_offscreen_pass = false;
        let mut cur_render_sigs: Option<&[Vec<(u32, wasos_protocol::GpuBindEntryKind)>]> = None;
        let mut cur_compute_sigs: Option<&[Vec<(u32, wasos_protocol::GpuBindEntryKind)>]> = None;

        for cmd in &cmds {
            match *cmd {
                GpuCommand::BeginComputePass => {
                    if in_compute_pass || in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    in_compute_pass = true;
                    cur_compute_sigs = None;
                }
                GpuCommand::EndComputePass => {
                    if !in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    in_compute_pass = false;
                    cur_compute_sigs = None;
                }
                GpuCommand::SetComputePipeline(h) => {
                    if !in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    let cp = state
                        .compute_pipelines
                        .get(&h.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if cp.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    cur_compute_sigs = Some(&cp.bgl_signatures);
                }
                GpuCommand::DispatchWorkgroups { x, y, z } => {
                    if !in_compute_pass || cur_compute_sigs.is_none() || x == 0 || y == 0 || z == 0
                    {
                        return Err(GpuError::MalformedCommandStream);
                    }
                }
                GpuCommand::BeginRenderPassOffscreen { color, depth, .. } => {
                    if in_compute_pass || in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    let ct = state
                        .textures
                        .get(&color.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if ct.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if !ct.render_attachment || !ct.desc.format.is_color() {
                        return Err(GpuError::InvalidArgument);
                    }
                    if depth.0 != 0 {
                        let dt = state
                            .textures
                            .get(&depth.0)
                            .ok_or(GpuError::InvalidHandle)?;
                        if dt.owner != session {
                            return Err(GpuError::PermissionDenied);
                        }
                        if !dt.render_attachment
                            || !dt.desc.format.is_depth()
                            || dt.desc.width != ct.desc.width
                            || dt.desc.height != ct.desc.height
                        {
                            return Err(GpuError::InvalidArgument);
                        }
                    }
                    in_offscreen_pass = true;
                    cur_layout = None;
                    cur_vbuf_size = None;
                    cur_ibuf_size = None;
                    cur_render_sigs = None;
                }
                GpuCommand::EndRenderPass => {
                    if !in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    in_offscreen_pass = false;
                    cur_layout = None;
                    cur_vbuf_size = None;
                    cur_ibuf_size = None;
                    cur_render_sigs = None;
                }
                GpuCommand::Clear { .. } => {
                    if in_compute_pass || in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                }
                GpuCommand::SetScissorRect { .. } | GpuCommand::SetViewport { .. } => {
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                }
                GpuCommand::SetBindGroup { group, bind_group } => {
                    let bg = state
                        .bind_groups
                        .get(&bind_group.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if bg.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    let sigs = if in_compute_pass {
                        cur_compute_sigs.ok_or(GpuError::MalformedCommandStream)?
                    } else {
                        cur_render_sigs.ok_or(GpuError::MalformedCommandStream)?
                    };
                    let expected = sigs.get(group as usize).ok_or(GpuError::InvalidArgument)?;
                    if expected != &bg.signature {
                        return Err(GpuError::InvalidArgument);
                    }
                }
                GpuCommand::SetPipeline(h) => {
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    let pl = state.pipelines.get(&h.0).ok_or(GpuError::InvalidHandle)?;
                    if pl.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    textured_without_uniform =
                        pl.textures.as_ref().is_some_and(|t| !t.with_uniform);
                    cur_layout = Some(pl.layout);
                    cur_render_sigs = Some(&pl.bgl_signatures);
                }
                GpuCommand::SetVertexBuffer { buffer, .. } => {
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    let buf = state
                        .buffers
                        .get(&buffer.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if !matches!(buf.usage, GpuBufferUsage::Vertex | GpuBufferUsage::Storage) {
                        return Err(GpuError::InvalidArgument);
                    }
                    cur_vbuf_size = Some(buf.size);
                }
                GpuCommand::SetUniformBuffer { buffer, .. } => {
                    if in_compute_pass || textured_without_uniform {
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
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    let buf = state
                        .buffers
                        .get(&buffer.0)
                        .ok_or(GpuError::InvalidHandle)?;
                    if buf.owner != session {
                        return Err(GpuError::PermissionDenied);
                    }
                    if !matches!(buf.usage, GpuBufferUsage::Index | GpuBufferUsage::Storage) {
                        return Err(GpuError::InvalidArgument);
                    }
                    cur_ibuf_size = Some(buf.size);
                }
                GpuCommand::Draw {
                    vertex_count,
                    first_vertex,
                    ..
                } => {
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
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
                    ..
                } => {
                    if in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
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
        if in_compute_pass || in_offscreen_pass {
            return Err(GpuError::MalformedCommandStream);
        }

        self.pending_frames.insert(session.0, cmds);
        let counts = self.session_counts.entry(session.0).or_default();
        counts.command_submissions += 1;
        counts.inflight_work += 1;
        self.total_command_submissions += 1;
        self.total_inflight_work += 1;
        Ok(())
    }

    fn read_buffer(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        if handle.0 == 0 || len == 0 || !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(GpuError::InvalidArgument);
        }
        if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
            return Err(GpuError::QuotaExceeded);
        }
        let end = offset.checked_add(len).ok_or(GpuError::InvalidArgument)?;

        {
            let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
            let res = state
                .buffers
                .get(&handle.0)
                .ok_or(GpuError::InvalidHandle)?;
            if res.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            if res.usage != GpuBufferUsage::Storage || end > res.size {
                return Err(GpuError::InvalidArgument);
            }
        }

        let (compute_cmds, drained_entire_pending) = {
            if let Some(pending) = self.pending_frames.get_mut(&session.0) {
                if pending
                    .iter()
                    .any(|c| matches!(c, GpuCommand::BeginComputePass))
                {
                    let mut compute = Vec::new();
                    let mut remaining = Vec::new();
                    let mut in_compute = false;
                    for cmd in pending.drain(..) {
                        match cmd {
                            GpuCommand::BeginComputePass => {
                                in_compute = true;
                                compute.push(cmd);
                            }
                            GpuCommand::EndComputePass => {
                                compute.push(cmd);
                                in_compute = false;
                            }
                            other if in_compute => compute.push(other),
                            other => remaining.push(other),
                        }
                    }
                    let drained = remaining.is_empty();
                    if !drained {
                        *pending = remaining;
                    }
                    (compute, drained)
                } else {
                    (Vec::new(), false)
                }
            } else {
                (Vec::new(), false)
            }
        };
        if drained_entire_pending {
            self.pending_frames.remove(&session.0);
            if let Some(c) = self.session_counts.get_mut(&session.0)
                && c.inflight_work > 0
            {
                let done = c.inflight_work;
                self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
                c.inflight_work = 0;
                c.command_submissions = c.command_submissions.saturating_sub(done);
                self.total_command_submissions =
                    self.total_command_submissions.saturating_sub(done);
            }
        }

        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let res = state
            .buffers
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle)?;

        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-read-buffer"),
            });
        if !compute_cmds.is_empty() {
            let mut idx = 0usize;
            while idx < compute_cmds.len() {
                if matches!(compute_cmds[idx], GpuCommand::BeginComputePass) {
                    idx += 1;
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("wasos-readback-compute"),
                        timestamp_writes: None,
                    });
                    let mut bound = false;
                    while idx < compute_cmds.len() {
                        let cmd = compute_cmds[idx];
                        idx += 1;
                        match cmd {
                            GpuCommand::EndComputePass => break,
                            GpuCommand::SetComputePipeline(h) => {
                                if let Some(cp) = state.compute_pipelines.get(&h.0) {
                                    pass.set_pipeline(&cp.pipeline);
                                    bound = true;
                                }
                            }
                            GpuCommand::SetBindGroup { group, bind_group } => {
                                if let Some(bg) = state.bind_groups.get(&bind_group.0) {
                                    pass.set_bind_group(group, &bg.group, &[]);
                                }
                            }
                            GpuCommand::DispatchWorkgroups { x, y, z } => {
                                if bound {
                                    pass.dispatch_workgroups(x, y, z);
                                }
                            }
                            _ => {}
                        }
                    }
                } else {
                    idx += 1;
                }
            }
        }

        let staging = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-readback-staging"),
            size: len as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&res.buffer, offset as u64, &staging, 0, len as u64);
        let submission_index = state.queue.submit([encoder.finish()]);

        let status = std::sync::Arc::new(std::sync::Mutex::new(None));
        let status_cb = std::sync::Arc::clone(&status);
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            *status_cb.lock().unwrap() = Some(r.is_ok());
        });
        state
            .device
            .poll(wgpu::PollType::Wait {
                submission_index,
                timeout: Some(std::time::Duration::from_millis(
                    self.budget.watchdog_timeout_ms,
                )),
            })
            .map_err(|err| match err {
                wgpu::PollError::Timeout => GpuError::TimedOut,
                _ => GpuError::RenderFailed,
            })?;
        if !status.lock().unwrap().unwrap_or(false) {
            return Err(GpuError::RenderFailed);
        }
        let data = staging
            .slice(..)
            .get_mapped_range()
            .map_err(|_| GpuError::RenderFailed)?
            .to_vec();
        staging.unmap();
        Ok(data)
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
            // Los bind groups retienen vistas. Invalidar también las pipelines y bind groups dependientes.
            let before_bg = state.bind_groups.len();
            let mut removed_bgs = Vec::new();
            state.bind_groups.retain(|id, bg| {
                let drop_it = bg.textures.contains(&handle);
                if drop_it {
                    removed_bgs.push(GpuHandle(*id));
                }
                !drop_it
            });
            let removed_bg_count = before_bg - state.bind_groups.len();
            let before = state.pipelines.len();
            state.pipelines.retain(|_, pl| {
                !pl.textures
                    .as_ref()
                    .is_some_and(|t| t.planes.contains(&handle))
            });
            let removed = before - state.pipelines.len();
            if self.pending_frames.get(&session.0).is_some_and(|cmds| {
                cmds.iter().any(|cmd| match cmd {
                    GpuCommand::SetPipeline(h) => !state.pipelines.contains_key(&h.0),
                    GpuCommand::SetBindGroup { bind_group, .. } => removed_bgs.contains(bind_group),
                    GpuCommand::BeginRenderPassOffscreen { color, depth, .. } => {
                        *color == handle || *depth == handle
                    }
                    _ => false,
                })
            }) {
                self.pending_frames.remove(&session.0);
            }
            self.total_vram_bytes -= size;
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.pipelines = c.pipelines.saturating_sub(removed);
                c.bind_groups = c.bind_groups.saturating_sub(removed_bg_count);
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
            let before_bg = state.bind_groups.len();
            let mut removed_bgs = Vec::new();
            state.bind_groups.retain(|id, bg| {
                let drop_it = bg.buffers.contains(&handle);
                if drop_it {
                    removed_bgs.push(GpuHandle(*id));
                }
                !drop_it
            });
            let removed_bg_count = before_bg - state.bind_groups.len();
            if !removed_bgs.is_empty()
                && self.pending_frames.get(&session.0).is_some_and(|cmds| {
                    cmds.iter().any(|cmd| {
                        matches!(cmd, GpuCommand::SetBindGroup { bind_group, .. } if removed_bgs.contains(bind_group))
                    })
                })
            {
                self.pending_frames.remove(&session.0);
            }
            self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.buffers = c.buffers.saturating_sub(1);
                c.bind_groups = c.bind_groups.saturating_sub(removed_bg_count);
                c.vram_bytes = c.vram_bytes.saturating_sub(size);
            }
            return Ok(());
        }
        if let Some(bg) = state.bind_groups.get(&handle.0) {
            if bg.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            state.bind_groups.remove(&handle.0);
            if self.pending_frames.get(&session.0).is_some_and(|cmds| {
                cmds.iter()
                    .any(|cmd| matches!(cmd, GpuCommand::SetBindGroup { bind_group, .. } if *bind_group == handle))
            }) {
                self.pending_frames.remove(&session.0);
            }
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.bind_groups = c.bind_groups.saturating_sub(1);
            }
            return Ok(());
        }
        if let Some(cp) = state.compute_pipelines.get(&handle.0) {
            if cp.owner != session {
                return Err(GpuError::PermissionDenied);
            }
            state.compute_pipelines.remove(&handle.0);
            if self.pending_frames.get(&session.0).is_some_and(|cmds| {
                cmds.iter()
                    .any(|cmd| matches!(cmd, GpuCommand::SetComputePipeline(h) if *h == handle))
            }) {
                self.pending_frames.remove(&session.0);
            }
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.pipelines = c.pipelines.saturating_sub(1);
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
