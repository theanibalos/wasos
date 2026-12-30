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

    fn effective_caps(&self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        GpuService::effective_caps(self, session)
    }

    fn refresh_effective_caps(&mut self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        GpuService::effective_caps(self, session)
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

    fn write_texture_region(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        GpuService::write_texture_region(self, session, handle, region, bytes_per_row, data)
    }

    fn copy_buffer(
        &mut self,
        session: SessionId,
        src: GpuHandle,
        src_offset: usize,
        dst: GpuHandle,
        dst_offset: usize,
        len: usize,
    ) -> Result<(), GpuError> {
        if src.0 == 0 || dst.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if len == 0
            || !src_offset.is_multiple_of(4)
            || !dst_offset.is_multiple_of(4)
            || !len.is_multiple_of(4)
            || src == dst
        {
            return Err(GpuError::InvalidArgument);
        }
        let src_end = src_offset
            .checked_add(len)
            .ok_or(GpuError::InvalidArgument)?;
        let dst_end = dst_offset
            .checked_add(len)
            .ok_or(GpuError::InvalidArgument)?;
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let src_buf = state.buffers.get(&src.0).ok_or(GpuError::InvalidHandle)?;
        if src_buf.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let dst_buf = state.buffers.get(&dst.0).ok_or(GpuError::InvalidHandle)?;
        if dst_buf.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        if !src_buf.usage.can_copy_src()
            || !dst_buf.usage.can_copy_dst()
            || src_end > src_buf.size
            || dst_end > dst_buf.size
        {
            return Err(GpuError::InvalidArgument);
        }
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-copy-buffer"),
            });
        encoder.copy_buffer_to_buffer(
            &src_buf.buffer,
            src_offset as u64,
            &dst_buf.buffer,
            dst_offset as u64,
            len as u64,
        );
        state.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn copy_texture(
        &mut self,
        session: SessionId,
        src: GpuHandle,
        dst: GpuHandle,
        copy: wasos_protocol::GpuTextureCopy,
    ) -> Result<(), GpuError> {
        GpuService::copy_texture(self, session, src, dst, copy)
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
        let _ = self.submit_commands_tracked(session, cmd_bytes)?;
        Ok(())
    }

    fn submit_commands_tracked(
        &mut self,
        session: SessionId,
        cmd_bytes: &[u8],
    ) -> Result<wasos_protocol::GpuTicket, GpuError> {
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
        let mut cmds = decode_gpu_commands(cmd_bytes, &sess_limits)?;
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
        let mut main_pipeline: Option<GpuHandle> = None;
        let mut main_vbufs = std::collections::BTreeMap::new();
        let mut main_ibuf: Option<GpuHandle> = None;
        let mut main_bgs: [Option<GpuHandle>; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE] =
            [None; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE];
        let mut compute_bgs: [Option<GpuHandle>; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE] =
            [None; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE];
        let mut main_read_buffers = std::collections::BTreeSet::new();
        let mut main_read_textures = std::collections::BTreeSet::new();

        for cmd in &cmds {
            match *cmd {
                GpuCommand::BeginComputePass => {
                    if in_compute_pass || in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    in_compute_pass = true;
                    cur_compute_sigs = None;
                    compute_bgs = [None; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE];
                }
                GpuCommand::EndComputePass => {
                    if !in_compute_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    in_compute_pass = false;
                    cur_compute_sigs = None;
                    compute_bgs = [None; wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE];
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
                    // No adelantar escrituras de cómputo por delante de un dibujo principal
                    // que ya leyó el mismo recurso en este lote.
                    let active_groups = cur_compute_sigs.map_or(0, |s| s.len());
                    for bg_h in compute_bgs.iter().take(active_groups).flatten() {
                        if state.bind_groups[&bg_h.0]
                            .writable_buffers
                            .iter()
                            .any(|h| main_read_buffers.contains(&h.0))
                        {
                            return Err(GpuError::InvalidArgument);
                        }
                    }
                }
                GpuCommand::BeginRenderPassOffscreen { color, depth, .. } => {
                    if in_compute_pass || in_offscreen_pass {
                        return Err(GpuError::MalformedCommandStream);
                    }
                    if main_read_textures.contains(&color.0)
                        || (depth.0 != 0 && main_read_textures.contains(&depth.0))
                    {
                        return Err(GpuError::InvalidArgument);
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
                    if in_compute_pass {
                        compute_bgs[group as usize] = Some(bind_group);
                    } else if !in_offscreen_pass {
                        main_bgs[group as usize] = Some(bind_group);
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
                    if !in_offscreen_pass {
                        main_pipeline = Some(h);
                    }
                }
                GpuCommand::SetVertexBuffer { slot, buffer } => {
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
                    if !in_offscreen_pass {
                        main_vbufs.insert(slot, buffer);
                    }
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
                    if !in_offscreen_pass {
                        main_ibuf = Some(buffer);
                    }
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
                    if !in_offscreen_pass {
                        main_read_buffers.extend(main_vbufs.values().map(|h| h.0));
                        if let Some(pl_h) = main_pipeline
                            && let Some(tex) = &state.pipelines[&pl_h.0].textures
                        {
                            main_read_textures.extend(tex.planes.iter().map(|h| h.0));
                        }
                        let active_groups = cur_render_sigs.map_or(0, |s| s.len());
                        for bg_h in main_bgs.iter().take(active_groups).flatten() {
                            let bg = &state.bind_groups[&bg_h.0];
                            main_read_buffers.extend(bg.buffers.iter().map(|h| h.0));
                            main_read_textures.extend(bg.textures.iter().map(|h| h.0));
                        }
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
                    if !in_offscreen_pass {
                        main_read_buffers.extend(main_vbufs.values().map(|h| h.0));
                        if let Some(ib) = main_ibuf {
                            main_read_buffers.insert(ib.0);
                        }
                        if let Some(pl_h) = main_pipeline
                            && let Some(tex) = &state.pipelines[&pl_h.0].textures
                        {
                            main_read_textures.extend(tex.planes.iter().map(|h| h.0));
                        }
                        let active_groups = cur_render_sigs.map_or(0, |s| s.len());
                        for bg_h in main_bgs.iter().take(active_groups).flatten() {
                            let bg = &state.bind_groups[&bg_h.0];
                            main_read_buffers.extend(bg.buffers.iter().map(|h| h.0));
                            main_read_textures.extend(bg.textures.iter().map(|h| h.0));
                        }
                    }
                }
            }
        }
        if in_compute_pass || in_offscreen_pass {
            return Err(GpuError::MalformedCommandStream);
        }

        let next = self
            .last_submission
            .checked_add(1)
            .ok_or(GpuError::QuotaExceeded)?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        let submitted_flag = crate::commands::submit_passes(state, &mut cmds);
        let (submitted, done) = match submitted_flag {
            Some(flag) => (true, flag),
            None => (
                false,
                std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0)),
            ),
        };
        if !cmds.is_empty() {
            self.pending_frames.insert(session.0, cmds);
        }
        self.last_submission = next;
        self.pending_tickets.insert(
            next,
            crate::PendingTicket {
                owner: session,
                submitted,
                counted_in_inflight: true,
                window_counted: false,
                done,
            },
        );
        let counts = self.session_counts.entry(session.0).or_default();
        counts.submission = next;
        counts.command_submissions += 1;
        counts.inflight_work += 1;
        self.total_command_submissions += 1;
        self.total_inflight_work += 1;
        Ok(wasos_protocol::GpuTicket(next))
    }

    fn poll_ticket(
        &mut self,
        session: SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, GpuError> {
        use std::sync::atomic::Ordering;
        use wasos_protocol::GpuCompletionStatus;
        if ticket.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if let Some(state) = &self.state {
            let _ = state.device.poll(wgpu::PollType::Poll);
        }
        self.reap_window_work();
        let entry = self
            .pending_tickets
            .get(&ticket.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let raw = entry.done.load(Ordering::Acquire);
        let status = GpuCompletionStatus::from_u8(raw).unwrap_or(GpuCompletionStatus::Failed);
        if !status.is_terminal() {
            return Ok(GpuCompletionStatus::Pending);
        }
        let removed = self
            .pending_tickets
            .remove(&ticket.0)
            .ok_or(GpuError::InvalidHandle)?;
        if removed.counted_in_inflight {
            if let Some(counts) = self.session_counts.get_mut(&session.0) {
                if removed.window_counted {
                    counts.window_queued = counts.window_queued.saturating_sub(1);
                }
                counts.inflight_work = counts.inflight_work.saturating_sub(1);
                counts.command_submissions = counts.command_submissions.saturating_sub(1);
            }
            self.total_inflight_work = self.total_inflight_work.saturating_sub(1);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(1);
        }
        Ok(status)
    }

    fn read_buffer_start(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<wasos_protocol::GpuReadId, GpuError> {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU8, Ordering};
        if handle.0 == 0 || len == 0 || !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(GpuError::InvalidArgument);
        }
        if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
            return Err(GpuError::QuotaExceeded);
        }
        let end = offset.checked_add(len).ok_or(GpuError::InvalidArgument)?;
        let cur = self.session_counts.get(&session.0);
        let cur_reads = cur.map_or(0, |c| c.async_reads);
        let cur_read_bytes = cur.map_or(0, |c| c.async_read_bytes);
        if cur_reads >= wasos_protocol::GPU_MAX_ASYNC_READS_PER_SESSION
            || self.pending_reads.len() >= wasos_protocol::GPU_MAX_ASYNC_READS_GLOBAL
            || cur_read_bytes
                .checked_add(len)
                .is_none_or(|v| v > wasos_protocol::GPU_MAX_ASYNC_READ_BYTES_PER_SESSION)
            || self
                .total_async_read_bytes
                .checked_add(len)
                .is_none_or(|v| v > wasos_protocol::GPU_MAX_ASYNC_READ_BYTES_GLOBAL)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let read_id = self.next_read_id;
        let next_read_id = read_id.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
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
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-read-buffer-async"),
            });
        let staging = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-readback-async-staging"),
            size: len as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&res.buffer, offset as u64, &staging, 0, len as u64);
        state.queue.submit([encoder.finish()]);
        let status = Arc::new(AtomicU8::new(wasos_protocol::GpuReadStatus::Pending as u8));
        let status_cb = Arc::clone(&status);
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let next = if r.is_ok() {
                wasos_protocol::GpuReadStatus::Ready as u8
            } else {
                wasos_protocol::GpuReadStatus::Failed as u8
            };
            status_cb.store(next, Ordering::Release);
        });
        self.next_read_id = next_read_id;
        self.pending_reads.insert(
            read_id,
            crate::PendingAsyncRead {
                owner: session,
                len,
                staging_bytes: len,
                texture_layout: None,
                staging,
                status,
            },
        );
        let counts = self.session_counts.entry(session.0).or_default();
        counts.async_reads += 1;
        counts.async_read_bytes += len;
        self.total_async_read_bytes += len;
        Ok(wasos_protocol::GpuReadId(read_id))
    }

    fn read_texture_start(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
    ) -> Result<wasos_protocol::GpuReadId, GpuError> {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU8, Ordering};
        const _: () = assert!(
            wgpu::COPY_BYTES_PER_ROW_ALIGNMENT == wasos_protocol::GPU_TEXTURE_COPY_ROW_ALIGNMENT
        );
        if handle.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
        let tex = state
            .textures
            .get(&handle.0)
            .ok_or(GpuError::InvalidHandle)?;
        if tex.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let (row_bytes, total_bytes) = region.export_layout(tex.desc)?;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded_row = row_bytes
            .checked_next_multiple_of(align)
            .ok_or(GpuError::QuotaExceeded)?;
        let staging_bytes = padded_row
            .checked_mul(region.height as usize)
            .ok_or(GpuError::QuotaExceeded)?;
        if (staging_bytes as u64) > state.device.limits().max_buffer_size {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        let cur_reads = cur.map_or(0, |c| c.async_reads);
        let cur_read_bytes = cur.map_or(0, |c| c.async_read_bytes);
        if cur_reads >= wasos_protocol::GPU_MAX_ASYNC_READS_PER_SESSION
            || self.pending_reads.len() >= wasos_protocol::GPU_MAX_ASYNC_READS_GLOBAL
            || cur_read_bytes
                .checked_add(staging_bytes)
                .is_none_or(|v| v > wasos_protocol::GPU_MAX_ASYNC_READ_BYTES_PER_SESSION)
            || self
                .total_async_read_bytes
                .checked_add(staging_bytes)
                .is_none_or(|v| v > wasos_protocol::GPU_MAX_ASYNC_READ_BYTES_GLOBAL)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let read_id = self.next_read_id;
        let next_read_id = read_id.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-read-texture-async"),
            });
        let staging = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wasos-texture-export-staging"),
            size: staging_bytes as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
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
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row as u32),
                    rows_per_image: Some(region.height),
                },
            },
            wgpu::Extent3d {
                width: region.width,
                height: region.height,
                depth_or_array_layers: 1,
            },
        );
        state.queue.submit([encoder.finish()]);
        let status = Arc::new(AtomicU8::new(wasos_protocol::GpuReadStatus::Pending as u8));
        let status_cb = Arc::clone(&status);
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let next = if r.is_ok() {
                wasos_protocol::GpuReadStatus::Ready as u8
            } else {
                wasos_protocol::GpuReadStatus::Failed as u8
            };
            status_cb.store(next, Ordering::Release);
        });
        self.next_read_id = next_read_id;
        self.pending_reads.insert(
            read_id,
            crate::PendingAsyncRead {
                owner: session,
                len: total_bytes,
                staging_bytes,
                texture_layout: Some((row_bytes, padded_row, region.height as usize)),
                staging,
                status,
            },
        );
        let counts = self.session_counts.entry(session.0).or_default();
        counts.async_reads += 1;
        counts.async_read_bytes += staging_bytes;
        self.total_async_read_bytes += staging_bytes;
        Ok(wasos_protocol::GpuReadId(read_id))
    }

    fn read_buffer_poll(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<wasos_protocol::GpuReadStatus, GpuError> {
        use std::sync::atomic::Ordering;
        use wasos_protocol::GpuReadStatus;
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if let Some(state) = &self.state {
            let _ = state.device.poll(wgpu::PollType::Poll);
        }
        let entry = self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        Ok(GpuReadStatus::from_u8(entry.status.load(Ordering::Acquire))
            .unwrap_or(GpuReadStatus::Failed))
    }

    fn read_buffer_take(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
        max_len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        use std::sync::atomic::Ordering;
        use wasos_protocol::GpuReadStatus;
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if let Some(state) = &self.state {
            let _ = state.device.poll(wgpu::PollType::Poll);
        }
        let entry = self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let status = GpuReadStatus::from_u8(entry.status.load(Ordering::Acquire))
            .unwrap_or(GpuReadStatus::Failed);
        match status {
            GpuReadStatus::Pending => Err(GpuError::InvalidArgument),
            GpuReadStatus::Failed => {
                if let Some(removed) = self.pending_reads.remove(&read_id.0) {
                    self.total_async_read_bytes = self
                        .total_async_read_bytes
                        .saturating_sub(removed.staging_bytes);
                    if let Some(c) = self.session_counts.get_mut(&session.0) {
                        c.async_reads = c.async_reads.saturating_sub(1);
                        c.async_read_bytes =
                            c.async_read_bytes.saturating_sub(removed.staging_bytes);
                    }
                }
                Err(GpuError::RenderFailed)
            }
            GpuReadStatus::Ready => {
                // Rechazar destino insuficiente sin perder la reserva ni escribir fuera de rango.
                if max_len < entry.len {
                    return Err(GpuError::InvalidArgument);
                }
                let removed = self
                    .pending_reads
                    .remove(&read_id.0)
                    .ok_or(GpuError::InvalidHandle)?;
                self.total_async_read_bytes = self
                    .total_async_read_bytes
                    .saturating_sub(removed.staging_bytes);
                if let Some(c) = self.session_counts.get_mut(&session.0) {
                    c.async_reads = c.async_reads.saturating_sub(1);
                    c.async_read_bytes = c.async_read_bytes.saturating_sub(removed.staging_bytes);
                }
                let mapped = removed
                    .staging
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|_| GpuError::RenderFailed)?;
                let extracted = match removed.texture_layout {
                    None => Ok(mapped.to_vec()),
                    Some((row_bytes, padded_row, height)) => {
                        let expected = padded_row.checked_mul(height);
                        if expected.is_none_or(|e| mapped.len() < e) || row_bytes > padded_row {
                            Err(GpuError::RenderFailed)
                        } else {
                            let mut out = Vec::with_capacity(removed.len);
                            for row in 0..height {
                                let start = row * padded_row;
                                out.extend_from_slice(&mapped[start..start + row_bytes]);
                            }
                            Ok(out)
                        }
                    }
                };
                drop(mapped);
                removed.staging.unmap();
                let data = extracted?;
                if data.len() != removed.len {
                    return Err(GpuError::RenderFailed);
                }
                Ok(data)
            }
        }
    }

    fn read_buffer_cancel(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), GpuError> {
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let entry = self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        let removed = self
            .pending_reads
            .remove(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        self.total_async_read_bytes = self
            .total_async_read_bytes
            .saturating_sub(removed.staging_bytes);
        if let Some(c) = self.session_counts.get_mut(&session.0) {
            c.async_reads = c.async_reads.saturating_sub(1);
            c.async_read_bytes = c.async_read_bytes.saturating_sub(removed.staging_bytes);
        }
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
        self.retire_session_inflight(session);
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
