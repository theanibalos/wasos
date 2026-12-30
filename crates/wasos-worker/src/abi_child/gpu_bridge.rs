use super::*;

pub(super) struct ChildGpuBridge<'a, R: Read, W: Write>(
    pub(super) &'a ChildIpcBus<'a, R, W>,
    pub(super) wasos_protocol::GpuProfile,
);

impl<R: Read, W: Write> GpuBridge for ChildGpuBridge<'_, R, W> {
    fn profile(&self, _: SessionId) -> wasos_protocol::GpuProfile {
        self.1
    }
    fn create_buffer(
        &mut self,
        _session: SessionId,
        usage: GpuBufferUsage,
        size: usize,
    ) -> Result<GpuHandle, GpuError> {
        let size_u32 = u32::try_from(size).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(5);
        payload.push(usage as u8);
        payload.extend_from_slice(&size_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn write_buffer(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let offset_u32 = u32::try_from(offset).map_err(|_| GpuError::InvalidArgument)?;
        let mut payload = Vec::with_capacity(8 + data.len());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&offset_u32.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_WRITE_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        let offset_u32 = u32::try_from(offset).map_err(|_| GpuError::InvalidArgument)?;
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 1 + len && d[0] == 1 => Ok(d[1..].to_vec()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn upload_from_file(
        &mut self,
        _session: SessionId,
        file: wasos_protocol::FileHandle,
        file_offset: u64,
        gpu_buffer: GpuHandle,
        gpu_offset: usize,
        len: usize,
    ) -> Result<(), wasos_protocol::GpuFileUploadError> {
        use wasos_protocol::GpuFileUploadError;
        let gpu_offset_u32 = u32::try_from(gpu_offset)
            .map_err(|_| GpuFileUploadError::Gpu(GpuError::InvalidArgument))?;
        let len_u32 =
            u32::try_from(len).map_err(|_| GpuFileUploadError::Gpu(GpuError::QuotaExceeded))?;
        let mut payload = Vec::with_capacity(36);
        payload.extend_from_slice(&file.id.to_le_bytes());
        payload.extend_from_slice(&file.generation.to_le_bytes());
        payload.extend_from_slice(&file_offset.to_le_bytes());
        payload.extend_from_slice(&gpu_buffer.0.to_le_bytes());
        payload.extend_from_slice(&gpu_offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_UPLOAD_FROM_FILE, payload)
            .map_err(|_| GpuFileUploadError::Gpu(GpuError::DeviceUnavailable))?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => Err(GpuFileUploadError::Gpu(
                decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed),
            )),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 3 => Err(GpuFileUploadError::File(
                decode_file_error(d[1]).unwrap_or(wasos_protocol::FileError::IoError),
            )),
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [4] => Err(GpuFileUploadError::ShortRead),
            AbiBridgeOutcome::Unavailable => Err(GpuFileUploadError::Gpu(GpuError::Unavailable)),
            AbiBridgeOutcome::Denied => Err(GpuFileUploadError::Gpu(GpuError::PermissionDenied)),
            AbiBridgeOutcome::InvalidInput => {
                Err(GpuFileUploadError::Gpu(GpuError::InvalidArgument))
            }
            _ => Err(GpuFileUploadError::Gpu(GpuError::RenderFailed)),
        }
    }

    fn create_texture(
        &mut self,
        _session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_TEXTURE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn write_texture(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(8 + data.len());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_WRITE_TEXTURE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_texture_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(10 + planes.len() * 4);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        payload.push(planes.len() as u8);
        for p in planes {
            payload.extend_from_slice(&p.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_render_target(
        &mut self,
        _session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_RENDER_TARGET, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_bind_group(
        &mut self,
        _session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(1 + entries.len() * 12);
        payload.push(entries.len() as u8);
        for e in entries {
            payload.extend_from_slice(&e.binding.to_le_bytes());
            payload.extend_from_slice(&(e.kind as u32).to_le_bytes());
            payload.extend_from_slice(&e.handle.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BIND_GROUP, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_bind_group_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(10 + bind_groups.len() * 4);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        payload.push(bind_groups.len() as u8);
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_compute_pipeline(
        &mut self,
        _session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let entry_bytes = entry_point.as_bytes();
        let mut payload = Vec::with_capacity(6 + entry_bytes.len() + bind_groups.len() * 4);
        payload.extend_from_slice(&shader.0.to_le_bytes());
        payload.push(entry_bytes.len() as u8);
        payload.extend_from_slice(entry_bytes);
        payload.push(bind_groups.len() as u8);
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_shader(&mut self, _session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_SHADER, wgsl.as_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::ShaderInvalid))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::ShaderInvalid),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn submit_commands(&mut self, _session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError> {
        match self
            .0
            .rpc_slice(OP_BRIDGE_GPU_SUBMIT, cmd_bytes)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::MalformedCommandStream),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn destroy_handle(&mut self, _session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_DESTROY, handle.0.to_le_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidHandle),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn effective_caps(&self, _: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        match self.0.rpc_call(OP_BRIDGE_GPU_CAPS, Vec::new()) {
            Ok(AbiBridgeOutcome::Ok(d))
                if d.len() == 1 + wasos_protocol::GpuEffectiveCaps::BYTES && d[0] == 1 =>
            {
                wasos_protocol::GpuEffectiveCaps::decode(&d[1..])
                    .unwrap_or_else(|| wasos_protocol::GpuEffectiveCaps::unavailable(0))
            }
            _ => wasos_protocol::GpuEffectiveCaps::unavailable(0),
        }
    }

    fn refresh_effective_caps(&mut self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        self.effective_caps(session)
    }

    fn submit_commands_tracked(
        &mut self,
        _session: SessionId,
        cmd_bytes: &[u8],
    ) -> Result<wasos_protocol::GpuTicket, GpuError> {
        match self
            .0
            .rpc_slice(OP_BRIDGE_GPU_SUBMIT_TRACKED, cmd_bytes)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 9 && d[0] == 1 => Ok(wasos_protocol::GpuTicket(
                u64::from_le_bytes(d[1..9].try_into().unwrap()),
            )),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::MalformedCommandStream),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn poll_ticket(
        &mut self,
        _session: SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_POLL_TICKET, ticket.0.to_le_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 1 => {
                wasos_protocol::GpuCompletionStatus::from_u8(d[1]).ok_or(GpuError::RenderFailed)
            }
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidHandle),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer_start(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<wasos_protocol::GpuReadId, GpuError> {
        let offset_u32 = u32::try_from(offset).map_err(|_| GpuError::InvalidArgument)?;
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_START, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 9 && d[0] == 1 => Ok(wasos_protocol::GpuReadId(
                u64::from_le_bytes(d[1..9].try_into().unwrap()),
            )),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_texture_start(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
    ) -> Result<wasos_protocol::GpuReadId, GpuError> {
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&region.x.to_le_bytes());
        payload.extend_from_slice(&region.y.to_le_bytes());
        payload.extend_from_slice(&region.width.to_le_bytes());
        payload.extend_from_slice(&region.height.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_TEXTURE_START, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 9 && d[0] == 1 => Ok(wasos_protocol::GpuReadId(
                u64::from_le_bytes(d[1..9].try_into().unwrap()),
            )),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer_poll(
        &mut self,
        _session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<wasos_protocol::GpuReadStatus, GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_POLL, read_id.0.to_le_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 1 => {
                wasos_protocol::GpuReadStatus::from_u8(d[1]).ok_or(GpuError::RenderFailed)
            }
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidHandle),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer_take(
        &mut self,
        _session: SessionId,
        read_id: wasos_protocol::GpuReadId,
        max_len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        let max_len_u32 = u32::try_from(max_len.min(wasos_protocol::GPU_MAX_READBACK_BYTES))
            .map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&read_id.0.to_le_bytes());
        payload.extend_from_slice(&max_len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_TAKE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if !d.is_empty() && d[0] == 1 => Ok(d[1..].to_vec()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer_cancel(
        &mut self,
        _session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_CANCEL, read_id.0.to_le_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidHandle),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn write_texture_region(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(24 + data.len());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&region.x.to_le_bytes());
        payload.extend_from_slice(&region.y.to_le_bytes());
        payload.extend_from_slice(&region.width.to_le_bytes());
        payload.extend_from_slice(&region.height.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_WRITE_TEXTURE_REGION, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn copy_buffer(
        &mut self,
        _session: SessionId,
        src: GpuHandle,
        src_offset: usize,
        dst: GpuHandle,
        dst_offset: usize,
        len: usize,
    ) -> Result<(), GpuError> {
        let src_offset_u32 = u32::try_from(src_offset).map_err(|_| GpuError::InvalidArgument)?;
        let dst_offset_u32 = u32::try_from(dst_offset).map_err(|_| GpuError::InvalidArgument)?;
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::InvalidArgument)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&src.0.to_le_bytes());
        payload.extend_from_slice(&src_offset_u32.to_le_bytes());
        payload.extend_from_slice(&dst.0.to_le_bytes());
        payload.extend_from_slice(&dst_offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_COPY_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn copy_texture(
        &mut self,
        _session: SessionId,
        src: GpuHandle,
        dst: GpuHandle,
        copy: wasos_protocol::GpuTextureCopy,
    ) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(32);
        payload.extend_from_slice(&src.0.to_le_bytes());
        payload.extend_from_slice(&dst.0.to_le_bytes());
        payload.extend_from_slice(&copy.src_x.to_le_bytes());
        payload.extend_from_slice(&copy.src_y.to_le_bytes());
        payload.extend_from_slice(&copy.dst_x.to_le_bytes());
        payload.extend_from_slice(&copy.dst_y.to_le_bytes());
        payload.extend_from_slice(&copy.width.to_le_bytes());
        payload.extend_from_slice(&copy.height.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_COPY_TEXTURE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }
}
