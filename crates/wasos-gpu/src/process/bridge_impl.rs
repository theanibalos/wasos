use super::*;

impl GpuBridge for ProcessGpuService {
    fn profile(&self, session: SessionId) -> wasos_protocol::GpuProfile {
        wasos_protocol::GpuProfile::from_limits(self.session_limits(session))
    }

    fn effective_caps(&self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        ProcessGpuService::effective_caps(self, session)
    }

    fn refresh_effective_caps(&mut self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        ProcessGpuService::refresh_effective_caps(self, session)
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
        if cur_buffers >= sess_limits.max_buffers_per_session
            || cur_vram
                .checked_add(aligned)
                .is_none_or(|v| v > sess_limits.max_session_vram_bytes)
            || self
                .total_vram_bytes
                .checked_add(aligned)
                .is_none_or(|v| v > total_limit)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&(usage as u32).to_le_bytes());
        payload.extend_from_slice(&(size as u64).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_BUFFER, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles.insert(
            handle.0,
            (
                session,
                HandleKind::Buffer {
                    size: aligned,
                    usage,
                },
            ),
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.buffers += 1;
        c.vram_bytes += aligned;
        self.active_buffers += 1;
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
        let mut payload = Vec::with_capacity(20 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&(offset as u64).to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call_for_session(session, OP_WRITE_BUFFER, &payload)?;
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
        if self.failed {
            return Err(GpuError::DeviceUnavailable);
        }
        match self.handles.get(&handle.0) {
            Some((owner, HandleKind::Buffer { size, .. })) if *owner == session => {
                if end > *size {
                    return Err(GpuError::InvalidArgument);
                }
            }
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        }
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&(offset as u64).to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        let resp = self.call_for_session(session, OP_READ_BUFFER, &payload)?;
        if resp.len() != len {
            return Err(GpuError::RenderFailed);
        }
        if let Some(c) = self.session_counts.get_mut(&session.0)
            && c.inflight_work > 0
        {
            let done = c.inflight_work;
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            c.inflight_work = 0;
            c.command_submissions = c.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
        }
        self.pending_tickets.retain_session(session.0, |_| false);
        Ok(resp)
    }

    fn create_texture(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut effective = self.effective_session_limits(session);
        effective.max_total_vram_bytes = self.effective_total_vram_limit();
        let cur = self.session_counts.get(&session.0);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        let cur_count = cur.map_or(0, |c| c.buffers + c.textures);
        if cur_count >= effective.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = desc.vram_bytes(&effective, cur_vram, self.total_vram_bytes)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_TEXTURE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles.insert(
            handle.0,
            (session, HandleKind::Texture { size: bytes, desc }),
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.textures += 1;
        c.vram_bytes += bytes;
        self.total_vram_bytes += bytes;
        Ok(handle)
    }

    fn write_texture(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        #[cfg(target_os = "linux")]
        {
            self.ensure_child()?;
            if let Some(child) = self.child.as_mut()
                && let Some(upload) = child.upload_shm.as_mut()
                && data.len() <= upload.len()
            {
                upload.write_slice(data)?;
                let mut payload = [0u8; 20];
                payload[0..8].copy_from_slice(&session.0.to_le_bytes());
                payload[8..12].copy_from_slice(&handle.0.to_le_bytes());
                payload[12..16].copy_from_slice(&bytes_per_row.to_le_bytes());
                payload[16..20].copy_from_slice(&(data.len() as u32).to_le_bytes());
                let _ = self.call_for_session(session, OP_WRITE_TEXTURE_SHM, &payload)?;
                return Ok(());
            }
        }
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call_for_session(session, OP_WRITE_TEXTURE, &payload)?;
        Ok(())
    }

    fn write_texture_region(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        if handle.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let budget = self
            .effective_session_limits(session)
            .max_session_vram_bytes;
        let tex_desc = match self.handles.get(&handle.0) {
            Some((owner, HandleKind::Texture { desc, .. })) if *owner == session => *desc,
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        };
        region.validate_against(tex_desc)?;
        if (bytes_per_row as usize) > budget {
            return Err(GpuError::InvalidArgument);
        }
        let _ = region.validate_rows(tex_desc.format, bytes_per_row, data.len())?;
        #[cfg(target_os = "linux")]
        {
            self.ensure_child()?;
            if let Some(child) = self.child.as_mut()
                && let Some(upload) = child.upload_shm.as_mut()
                && data.len() <= upload.len()
            {
                upload.write_slice(data)?;
                let mut payload = [0u8; 36];
                payload[0..8].copy_from_slice(&session.0.to_le_bytes());
                payload[8..12].copy_from_slice(&handle.0.to_le_bytes());
                payload[12..16].copy_from_slice(&region.x.to_le_bytes());
                payload[16..20].copy_from_slice(&region.y.to_le_bytes());
                payload[20..24].copy_from_slice(&region.width.to_le_bytes());
                payload[24..28].copy_from_slice(&region.height.to_le_bytes());
                payload[28..32].copy_from_slice(&bytes_per_row.to_le_bytes());
                payload[32..36].copy_from_slice(&(data.len() as u32).to_le_bytes());
                let _ = self.call_for_session(session, OP_WRITE_TEXTURE_REGION_SHM, &payload)?;
                return Ok(());
            }
        }
        let mut payload = Vec::with_capacity(32 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&region.x.to_le_bytes());
        payload.extend_from_slice(&region.y.to_le_bytes());
        payload.extend_from_slice(&region.width.to_le_bytes());
        payload.extend_from_slice(&region.height.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call_for_session(session, OP_WRITE_TEXTURE_REGION, &payload)?;
        Ok(())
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
        match self.handles.get(&src.0) {
            Some((owner, HandleKind::Buffer { size, usage })) if *owner == session => {
                if !usage.can_copy_src() || src_end > *size {
                    return Err(GpuError::InvalidArgument);
                }
            }
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        }
        match self.handles.get(&dst.0) {
            Some((owner, HandleKind::Buffer { size, usage })) if *owner == session => {
                if !usage.can_copy_dst() || dst_end > *size {
                    return Err(GpuError::InvalidArgument);
                }
            }
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        }
        let mut payload = [0u8; 40];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..12].copy_from_slice(&src.0.to_le_bytes());
        payload[12..20].copy_from_slice(&(src_offset as u64).to_le_bytes());
        payload[20..24].copy_from_slice(&dst.0.to_le_bytes());
        payload[24..32].copy_from_slice(&(dst_offset as u64).to_le_bytes());
        payload[32..40].copy_from_slice(&(len as u64).to_le_bytes());
        let _ = self.call_for_session(session, OP_COPY_BUFFER, &payload)?;
        Ok(())
    }

    fn copy_texture(
        &mut self,
        session: SessionId,
        src: GpuHandle,
        dst: GpuHandle,
        copy: wasos_protocol::GpuTextureCopy,
    ) -> Result<(), GpuError> {
        if src.0 == 0 || dst.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if src == dst {
            return Err(GpuError::InvalidArgument);
        }
        let src_desc = match self.handles.get(&src.0) {
            Some((owner, HandleKind::Texture { desc, .. })) if *owner == session => *desc,
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        };
        let dst_desc = match self.handles.get(&dst.0) {
            Some((owner, HandleKind::Texture { desc, .. })) if *owner == session => *desc,
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        };
        copy.validate_against(src_desc, dst_desc)?;
        let mut payload = [0u8; 40];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..12].copy_from_slice(&src.0.to_le_bytes());
        payload[12..16].copy_from_slice(&dst.0.to_le_bytes());
        payload[16..20].copy_from_slice(&copy.src_x.to_le_bytes());
        payload[20..24].copy_from_slice(&copy.src_y.to_le_bytes());
        payload[24..28].copy_from_slice(&copy.dst_x.to_le_bytes());
        payload[28..32].copy_from_slice(&copy.dst_y.to_le_bytes());
        payload[32..36].copy_from_slice(&copy.width.to_le_bytes());
        payload[36..40].copy_from_slice(&copy.height.to_le_bytes());
        let _ = self.call_for_session(session, OP_COPY_TEXTURE, &payload)?;
        Ok(())
    }

    fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if planes.len() > 3 {
            return Err(GpuError::InvalidArgument);
        }
        let mut payload = Vec::with_capacity(24 + planes.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        payload.extend_from_slice(&(planes.len() as u32).to_le_bytes());
        for p in planes {
            payload.extend_from_slice(&p.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_TEXTURE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_render_target(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut effective = self.effective_session_limits(session);
        effective.max_total_vram_bytes = self.effective_total_vram_limit();
        let cur = self.session_counts.get(&session.0);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        let cur_count = cur.map_or(0, |c| c.buffers + c.textures);
        if cur_count >= effective.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = desc.vram_bytes(&effective, cur_vram, self.total_vram_bytes)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_RENDER_TARGET, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles.insert(
            handle.0,
            (session, HandleKind::Texture { size: bytes, desc }),
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.textures += 1;
        c.vram_bytes += bytes;
        self.total_vram_bytes += bytes;
        Ok(handle)
    }

    fn create_bind_group(
        &mut self,
        session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        if entries.is_empty() || entries.len() > GPU_MAX_BIND_GROUP_ENTRIES {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.bind_groups) >= sess_limits.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(12 + entries.len() * 12);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for e in entries {
            payload.extend_from_slice(&e.binding.to_le_bytes());
            payload.extend_from_slice(&(e.kind as u32).to_le_bytes());
            payload.extend_from_slice(&e.handle.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_BIND_GROUP, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::BindGroup));
        self.session_counts
            .entry(session.0)
            .or_default()
            .bind_groups += 1;
        Ok(handle)
    }

    fn create_bind_group_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(24 + bind_groups.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        payload.extend_from_slice(&(bind_groups.len() as u32).to_le_bytes());
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_BIND_GROUP_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_compute_pipeline(
        &mut self,
        session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE
            || entry_point.len() > GPU_MAX_COMPUTE_ENTRY_BYTES
        {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let entry_bytes = entry_point.as_bytes();
        let mut payload = Vec::with_capacity(20 + entry_bytes.len() + bind_groups.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&shader.0.to_le_bytes());
        payload.extend_from_slice(&(entry_bytes.len() as u32).to_le_bytes());
        payload.extend_from_slice(entry_bytes);
        payload.extend_from_slice(&(bind_groups.len() as u32).to_le_bytes());
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_COMPUTE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
        if wgsl.is_empty() {
            return Err(GpuError::ShaderInvalid);
        }
        let sess_limits = self.effective_session_limits(session);
        if wgsl.len() > sess_limits.max_shader_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.shaders) >= sess_limits.max_shaders_per_session
            || cur.map_or(0, |c| c.shader_compiles) >= self.budget.max_shader_compiles_per_session
            || self.total_shader_compiles >= self.budget.max_shader_compiles_global
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(8 + wgsl.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(wgsl.as_bytes());
        let resp = self.call_for_session(session, OP_CREATE_SHADER, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles.insert(handle.0, (session, HandleKind::Shader));
        let c = self.session_counts.entry(session.0).or_default();
        c.shaders += 1;
        c.shader_compiles += 1;
        self.active_shaders += 1;
        self.total_shader_compiles += 1;
        Ok(handle)
    }

    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        let resp = self.call_for_session(session, OP_CREATE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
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
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.command_submissions)
            >= self.budget.max_command_submissions_per_session
            || cur.map_or(0, |c| c.inflight_work) >= self.budget.max_inflight_per_session
            || self.total_inflight_work >= self.budget.max_inflight_global
            || self.pending_tickets.full(session, self.budget)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let sess_limits = self.effective_session_limits(session);
        if cmd_bytes.len() > sess_limits.max_cmd_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        wasos_protocol::validate_gpu_batch(cmd_bytes)?;
        let mut payload = Vec::with_capacity(8 + cmd_bytes.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(cmd_bytes);
        let next = self
            .last_submission
            .checked_add(1)
            .ok_or(GpuError::QuotaExceeded)?;
        let resp = self.call_for_session(session, OP_SUBMIT_COMMANDS, &payload)?;
        let child_ticket = if resp.len() == 8 {
            u64::from_le_bytes(resp[0..8].try_into().unwrap())
        } else {
            return Err(GpuError::RenderFailed);
        };
        self.last_submission = next;
        self.pending_tickets.insert(
            session,
            next,
            ProcPendingTicket {
                child_ticket,
                child_gen: self.child_gen,
                counted_in_inflight: true,
            },
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.submission = next;
        c.command_submissions += 1;
        c.inflight_work += 1;
        self.total_command_submissions += 1;
        self.total_inflight_work += 1;
        Ok(wasos_protocol::GpuTicket(next))
    }

    fn poll_ticket(
        &mut self,
        session: SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, GpuError> {
        use wasos_protocol::GpuCompletionStatus;
        if ticket.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let entry = *self.pending_tickets.get(session, ticket.0)?;
        if entry.child_gen != self.child_gen || self.failed {
            self.pending_tickets.remove(ticket.0);
            return Err(GpuError::InvalidHandle);
        }
        let mut payload = [0u8; 16];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..16].copy_from_slice(&entry.child_ticket.to_le_bytes());
        let resp = self.call_for_session(session, OP_POLL_TICKET, &payload)?;
        if resp.len() != 1 {
            return Err(GpuError::RenderFailed);
        }
        let status = GpuCompletionStatus::from_u8(resp[0]).ok_or(GpuError::RenderFailed)?;
        if status.is_terminal() {
            self.pending_tickets.remove(ticket.0);
            if entry.counted_in_inflight {
                if let Some(c) = self.session_counts.get_mut(&session.0) {
                    c.inflight_work = c.inflight_work.saturating_sub(1);
                    c.command_submissions = c.command_submissions.saturating_sub(1);
                }
                self.total_inflight_work = self.total_inflight_work.saturating_sub(1);
                self.total_command_submissions = self.total_command_submissions.saturating_sub(1);
            }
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
        if handle.0 == 0 || len == 0 || !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(GpuError::InvalidArgument);
        }
        if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
            return Err(GpuError::QuotaExceeded);
        }
        let end = offset.checked_add(len).ok_or(GpuError::InvalidArgument)?;
        if self.failed {
            return Err(GpuError::DeviceUnavailable);
        }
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
        match self.handles.get(&handle.0) {
            Some((owner, HandleKind::Buffer { size, .. })) if *owner == session => {
                if end > *size {
                    return Err(GpuError::InvalidArgument);
                }
            }
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        }
        let read_id = self.next_read_id;
        let next_read_id = read_id.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&(offset as u64).to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        let resp = self.call_for_session(session, OP_READ_START, &payload)?;
        if resp.len() != 8 {
            return Err(GpuError::RenderFailed);
        }
        let child_read_id = u64::from_le_bytes(resp[0..8].try_into().unwrap());
        self.next_read_id = next_read_id;
        self.pending_reads.insert(
            read_id,
            ProcPendingRead {
                owner: session,
                child_read_id,
                child_gen: self.child_gen,
                len,
                staging_bytes: len,
            },
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.async_reads += 1;
        c.async_read_bytes += len;
        self.total_async_read_bytes += len;
        Ok(wasos_protocol::GpuReadId(read_id))
    }

    fn read_texture_start(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
    ) -> Result<wasos_protocol::GpuReadId, GpuError> {
        if handle.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        if self.failed {
            return Err(GpuError::DeviceUnavailable);
        }
        let tex_desc = match self.handles.get(&handle.0) {
            Some((owner, HandleKind::Texture { desc, .. })) if *owner == session => *desc,
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        };
        let (row_bytes, total_bytes) = region.export_layout(tex_desc)?;
        let align = wasos_protocol::GPU_TEXTURE_COPY_ROW_ALIGNMENT as usize;
        let padded_row = row_bytes
            .checked_next_multiple_of(align)
            .ok_or(GpuError::QuotaExceeded)?;
        let staging_bytes = padded_row
            .checked_mul(region.height as usize)
            .ok_or(GpuError::QuotaExceeded)?;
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
        let mut payload = [0u8; 28];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..12].copy_from_slice(&handle.0.to_le_bytes());
        payload[12..16].copy_from_slice(&region.x.to_le_bytes());
        payload[16..20].copy_from_slice(&region.y.to_le_bytes());
        payload[20..24].copy_from_slice(&region.width.to_le_bytes());
        payload[24..28].copy_from_slice(&region.height.to_le_bytes());
        let resp = self.call_for_session(session, OP_READ_TEXTURE_START, &payload)?;
        if resp.len() != 8 {
            return Err(GpuError::RenderFailed);
        }
        let child_read_id = u64::from_le_bytes(resp[0..8].try_into().unwrap());
        self.next_read_id = next_read_id;
        self.pending_reads.insert(
            read_id,
            ProcPendingRead {
                owner: session,
                child_read_id,
                child_gen: self.child_gen,
                len: total_bytes,
                staging_bytes,
            },
        );
        let c = self.session_counts.entry(session.0).or_default();
        c.async_reads += 1;
        c.async_read_bytes += staging_bytes;
        self.total_async_read_bytes += staging_bytes;
        Ok(wasos_protocol::GpuReadId(read_id))
    }

    fn read_buffer_poll(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<wasos_protocol::GpuReadStatus, GpuError> {
        use wasos_protocol::GpuReadStatus;
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let entry = *self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        if entry.child_gen != self.child_gen || self.failed {
            self.pending_reads.remove(&read_id.0);
            self.total_async_read_bytes = self
                .total_async_read_bytes
                .saturating_sub(entry.staging_bytes);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.async_reads = c.async_reads.saturating_sub(1);
                c.async_read_bytes = c.async_read_bytes.saturating_sub(entry.staging_bytes);
            }
            return Err(GpuError::InvalidHandle);
        }
        let mut payload = [0u8; 16];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..16].copy_from_slice(&entry.child_read_id.to_le_bytes());
        let resp = self.call_for_session(session, OP_READ_POLL, &payload)?;
        if resp.len() != 1 {
            return Err(GpuError::RenderFailed);
        }
        GpuReadStatus::from_u8(resp[0]).ok_or(GpuError::RenderFailed)
    }

    fn read_buffer_take(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
        max_len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let entry = *self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        if entry.child_gen != self.child_gen || self.failed {
            self.pending_reads.remove(&read_id.0);
            self.total_async_read_bytes = self
                .total_async_read_bytes
                .saturating_sub(entry.staging_bytes);
            if let Some(c) = self.session_counts.get_mut(&session.0) {
                c.async_reads = c.async_reads.saturating_sub(1);
                c.async_read_bytes = c.async_read_bytes.saturating_sub(entry.staging_bytes);
            }
            return Err(GpuError::InvalidHandle);
        }
        if max_len < entry.len {
            return Err(GpuError::InvalidArgument);
        }
        let max_len_u32 = u32::try_from(max_len.min(wasos_protocol::GPU_MAX_READBACK_BYTES))
            .map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = [0u8; 20];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..16].copy_from_slice(&entry.child_read_id.to_le_bytes());
        payload[16..20].copy_from_slice(&max_len_u32.to_le_bytes());
        let resp = match self.call_for_session(session, OP_READ_TAKE, &payload) {
            Ok(data) => data,
            Err(GpuError::RenderFailed) => {
                self.pending_reads.remove(&read_id.0);
                self.total_async_read_bytes = self
                    .total_async_read_bytes
                    .saturating_sub(entry.staging_bytes);
                if let Some(c) = self.session_counts.get_mut(&session.0) {
                    c.async_reads = c.async_reads.saturating_sub(1);
                    c.async_read_bytes = c.async_read_bytes.saturating_sub(entry.staging_bytes);
                }
                return Err(GpuError::RenderFailed);
            }
            Err(err) => return Err(err),
        };
        if resp.len() != entry.len {
            return Err(GpuError::RenderFailed);
        }
        self.pending_reads.remove(&read_id.0);
        self.total_async_read_bytes = self
            .total_async_read_bytes
            .saturating_sub(entry.staging_bytes);
        if let Some(c) = self.session_counts.get_mut(&session.0) {
            c.async_reads = c.async_reads.saturating_sub(1);
            c.async_read_bytes = c.async_read_bytes.saturating_sub(entry.staging_bytes);
        }
        Ok(resp)
    }

    fn read_buffer_cancel(
        &mut self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), GpuError> {
        if read_id.0 == 0 {
            return Err(GpuError::InvalidHandle);
        }
        let entry = *self
            .pending_reads
            .get(&read_id.0)
            .ok_or(GpuError::InvalidHandle)?;
        if entry.owner != session {
            return Err(GpuError::PermissionDenied);
        }
        if entry.child_gen != self.child_gen || self.failed || self.child.is_none() {
            return Err(GpuError::InvalidHandle);
        }
        let mut payload = [0u8; 16];
        payload[0..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8..16].copy_from_slice(&entry.child_read_id.to_le_bytes());
        // Una sesión bloqueada por el circuit breaker aún debe poder retirar reservas.
        match self.call(OP_READ_CANCEL, &payload) {
            Ok(reply) if reply.is_empty() => {}
            result => {
                if self.child.is_some() {
                    self.kill_child();
                }
                return Err(result.err().unwrap_or(GpuError::RenderFailed));
            }
        }
        self.pending_reads.remove(&read_id.0);
        self.total_async_read_bytes = self
            .total_async_read_bytes
            .saturating_sub(entry.staging_bytes);
        if let Some(c) = self.session_counts.get_mut(&session.0) {
            c.async_reads = c.async_reads.saturating_sub(1);
            c.async_read_bytes = c.async_read_bytes.saturating_sub(entry.staging_bytes);
        }
        Ok(())
    }

    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        let _ = self.call(OP_DESTROY_HANDLE, &payload)?;
        if let Some((owner, kind)) = self.handles.remove(&handle.0)
            && owner == session
            && let Some(c) = self.session_counts.get_mut(&session.0)
        {
            match kind {
                HandleKind::Buffer { size, .. } => {
                    c.buffers = c.buffers.saturating_sub(1);
                    c.vram_bytes = c.vram_bytes.saturating_sub(size);
                    self.active_buffers = self.active_buffers.saturating_sub(1);
                    self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
                }
                HandleKind::Texture { size, .. } => {
                    c.textures = c.textures.saturating_sub(1);
                    c.vram_bytes = c.vram_bytes.saturating_sub(size);
                    self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
                }
                HandleKind::Shader => {
                    c.shaders = c.shaders.saturating_sub(1);
                    self.active_shaders = self.active_shaders.saturating_sub(1);
                }
                HandleKind::Pipeline => {
                    c.pipelines = c.pipelines.saturating_sub(1);
                    self.active_pipelines = self.active_pipelines.saturating_sub(1);
                }
                HandleKind::BindGroup => {
                    c.bind_groups = c.bind_groups.saturating_sub(1);
                }
            }
        }
        Ok(())
    }
}
