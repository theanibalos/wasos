use super::*;

impl ProcessBridgeDispatcher<'_, '_, '_, '_, '_, '_, '_, '_, '_, '_, '_> {
    pub(super) fn dispatch_gpu(
        &mut self,
        owner: wasos_protocol::SessionId,
        op: u16,
        payload: &[u8],
    ) -> Option<wasos_worker::abi_ipc::AbiBridgeOutcome> {
        use wasos_protocol::{
            FileError, FileHandle, GpuBufferUsage, GpuError, GpuHandle, GpuPipelineDesc,
            GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
        };
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, OP_BRIDGE_GPU_CAPS, OP_BRIDGE_GPU_COPY_BUFFER,
            OP_BRIDGE_GPU_COPY_TEXTURE, OP_BRIDGE_GPU_CREATE_BIND_GROUP,
            OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE, OP_BRIDGE_GPU_CREATE_BUFFER,
            OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, OP_BRIDGE_GPU_CREATE_PIPELINE,
            OP_BRIDGE_GPU_CREATE_RENDER_TARGET, OP_BRIDGE_GPU_CREATE_SHADER,
            OP_BRIDGE_GPU_CREATE_TEXTURE, OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE,
            OP_BRIDGE_GPU_DESTROY, OP_BRIDGE_GPU_POLL_TICKET, OP_BRIDGE_GPU_READ_BUFFER,
            OP_BRIDGE_GPU_READ_CANCEL, OP_BRIDGE_GPU_READ_POLL, OP_BRIDGE_GPU_READ_START,
            OP_BRIDGE_GPU_READ_TAKE, OP_BRIDGE_GPU_READ_TEXTURE_START, OP_BRIDGE_GPU_SUBMIT,
            OP_BRIDGE_GPU_SUBMIT_TRACKED, OP_BRIDGE_GPU_UPLOAD_FROM_FILE,
            OP_BRIDGE_GPU_WRITE_BUFFER, OP_BRIDGE_GPU_WRITE_TEXTURE,
            OP_BRIDGE_GPU_WRITE_TEXTURE_REGION, encode_file_error, encode_gpu_error,
        };
        Some(match op {
            OP_BRIDGE_GPU_CREATE_BUFFER => {
                if payload.len() != 5 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Some(usage) = GpuBufferUsage::from_u32(payload[0] as u32) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let size =
                    u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
                match bridge.create_buffer(owner, usage, size) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_WRITE_BUFFER => {
                if payload.len() < 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let offset =
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
                match bridge.write_buffer(owner, h, offset, &payload[8..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_BUFFER => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let offset =
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
                let len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::QuotaExceeded),
                    ]));
                }
                match bridge.read_buffer(owner, h, offset, len) {
                    Ok(bytes) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_UPLOAD_FROM_FILE => {
                if payload.len() != 36 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let file_handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let file_offset = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                let gpu_handle = GpuHandle(u32::from_le_bytes(payload[24..28].try_into().unwrap()));
                let gpu_offset = u32::from_le_bytes(payload[28..32].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(payload[32..36].try_into().unwrap()) as usize;
                if gpu_handle.0 == 0
                    || len == 0
                    || !gpu_offset.is_multiple_of(4)
                    || !len.is_multiple_of(4)
                {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                }
                if len > wasos_protocol::GPU_MAX_FILE_UPLOAD_BYTES {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::QuotaExceeded),
                    ]));
                }
                let Ok(len_u64) = u64::try_from(len) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                if file_offset
                    .checked_add(len_u64)
                    .and_then(|s| i64::try_from(s).ok())
                    .is_none()
                {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                }
                let Some(gpu_end) = gpu_offset.checked_add(len) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let Some(fs_bridge) = self.fs.as_deref() else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        3,
                        encode_file_error(FileError::Unavailable),
                    ]));
                };
                let Some(gpu_bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                if let Err(err) = fs_bridge.read_file_range(owner, file_handle, file_offset, 0) {
                    if err == FileError::Revoked {
                        self.tracked.file_handles.retain(|&h| h != file_handle);
                    }
                    return Some(AbiBridgeOutcome::Ok(vec![3, encode_file_error(err)]));
                }
                if let Err(err) = gpu_bridge.write_buffer(owner, gpu_handle, gpu_end, &[]) {
                    return Some(AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]));
                }
                let mut done = 0usize;
                while done < len {
                    let chunk_len = (len - done).min(wasos_protocol::GPU_FILE_UPLOAD_CHUNK_BYTES);
                    let chunk_off = file_offset + done as u64;
                    let bytes =
                        match fs_bridge.read_file_range(owner, file_handle, chunk_off, chunk_len) {
                            Ok(b) => b,
                            Err(err) => {
                                if err == FileError::Revoked {
                                    self.tracked.file_handles.retain(|&h| h != file_handle);
                                }
                                return Some(AbiBridgeOutcome::Ok(vec![3, encode_file_error(err)]));
                            }
                        };
                    if bytes.len() != chunk_len {
                        return Some(AbiBridgeOutcome::Ok(vec![4]));
                    }
                    if let Err(err) =
                        gpu_bridge.write_buffer(owner, gpu_handle, gpu_offset + done, &bytes)
                    {
                        return Some(AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]));
                    }
                    done += chunk_len;
                }
                AbiBridgeOutcome::Ok(vec![1])
            }
            OP_BRIDGE_GPU_CREATE_TEXTURE => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let width = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let height = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let Some(format) = GpuTextureFormat::from_u32(u32::from_le_bytes([
                    payload[8],
                    payload[9],
                    payload[10],
                    payload[11],
                ])) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                match bridge.create_texture(
                    owner,
                    GpuTextureDesc {
                        width,
                        height,
                        format,
                    },
                ) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_WRITE_TEXTURE => {
                if payload.len() < 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let stride = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                match bridge.write_texture(owner, h, stride, &payload[8..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE => {
                if payload.len() < 10 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let flags = payload[8];
                let count = payload[9] as usize;
                if count != 1 && count != 3 || payload.len() != 10 + count * 4 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let mut planes = Vec::with_capacity(count);
                for i in 0..count {
                    let base = 10 + i * 4;
                    planes.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_texture_pipeline(owner, desc, &planes) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_RENDER_TARGET => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let width = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let height = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let Some(format) = GpuTextureFormat::from_u32(u32::from_le_bytes([
                    payload[8],
                    payload[9],
                    payload[10],
                    payload[11],
                ])) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                match bridge.create_render_target(
                    owner,
                    GpuTextureDesc {
                        width,
                        height,
                        format,
                    },
                ) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_BIND_GROUP => {
                if payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let count = payload[0] as usize;
                if count == 0
                    || count > wasos_protocol::GPU_MAX_BIND_GROUP_ENTRIES
                    || payload.len() != 1 + count * 12
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let mut entries = Vec::with_capacity(count);
                for i in 0..count {
                    let b = 1 + i * 12;
                    let binding = u32::from_le_bytes([
                        payload[b],
                        payload[b + 1],
                        payload[b + 2],
                        payload[b + 3],
                    ]);
                    let Some(kind) =
                        wasos_protocol::GpuBindEntryKind::from_u32(u32::from_le_bytes([
                            payload[b + 4],
                            payload[b + 5],
                            payload[b + 6],
                            payload[b + 7],
                        ]))
                    else {
                        return Some(AbiBridgeOutcome::Ok(vec![
                            2,
                            encode_gpu_error(GpuError::InvalidArgument),
                        ]));
                    };
                    let handle = GpuHandle(u32::from_le_bytes([
                        payload[b + 8],
                        payload[b + 9],
                        payload[b + 10],
                        payload[b + 11],
                    ]));
                    entries.push(wasos_protocol::GpuBindGroupEntry {
                        binding,
                        kind,
                        handle,
                    });
                }
                match bridge.create_bind_group(owner, &entries) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE => {
                if payload.len() < 10 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let flags = payload[8];
                let count = payload[9] as usize;
                if count > wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE
                    || payload.len() != 10 + count * 4
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let mut bgs = Vec::with_capacity(count);
                for i in 0..count {
                    let base = 10 + i * 4;
                    bgs.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_bind_group_pipeline(owner, desc, &bgs) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE => {
                if payload.len() < 6 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let entry_len = payload[4] as usize;
                if entry_len > wasos_protocol::GPU_MAX_COMPUTE_ENTRY_BYTES
                    || payload.len() < 5 + entry_len + 1
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Ok(entry_point) = std::str::from_utf8(&payload[5..5 + entry_len]) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let bg_count_off = 5 + entry_len;
                let count = payload[bg_count_off] as usize;
                if count > wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE
                    || payload.len() != bg_count_off + 1 + count * 4
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let mut bgs = Vec::with_capacity(count);
                for i in 0..count {
                    let base = bg_count_off + 1 + i * 4;
                    bgs.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                match bridge.create_compute_pipeline(owner, shader, entry_point, &bgs) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_SHADER => {
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Ok(wgsl) = std::str::from_utf8(payload) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::ShaderInvalid),
                    ]));
                };
                match bridge.create_shader(owner, wgsl) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_PIPELINE => {
                if payload.len() != 9 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]));
                };
                let flags = payload[8];
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_pipeline(owner, desc) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_SUBMIT => {
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.submit_commands(owner, payload) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_DESTROY => {
                if payload.len() != 4 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                match bridge.destroy_handle(owner, h) {
                    Ok(()) => {
                        self.tracked.gpu_handles.retain(|&g| g != h);
                        AbiBridgeOutcome::Ok(vec![1])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CAPS => {
                if !payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let mut caps = bridge.refresh_effective_caps(owner);
                if caps.operations != 0 {
                    if self.media.is_some() {
                        caps.operations |= wasos_protocol::GpuEffectiveCaps::OP_VIDEO;
                    }
                    if self.fs.is_some() {
                        caps.operations |= wasos_protocol::GpuEffectiveCaps::OP_FILE_UPLOAD;
                        caps.max_file_upload_bytes =
                            wasos_protocol::GPU_MAX_FILE_UPLOAD_BYTES as u32;
                    }
                }
                let encoded = caps.encode();
                let mut out = Vec::with_capacity(1 + encoded.len());
                out.push(1);
                out.extend_from_slice(&encoded);
                AbiBridgeOutcome::Ok(out)
            }
            OP_BRIDGE_GPU_SUBMIT_TRACKED => {
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.submit_commands_tracked(owner, payload) {
                    Ok(ticket) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&ticket.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_POLL_TICKET => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let ticket = wasos_protocol::GpuTicket(u64::from_le_bytes(
                    payload[0..8].try_into().unwrap(),
                ));
                match bridge.poll_ticket(owner, ticket) {
                    Ok(status) => AbiBridgeOutcome::Ok(vec![1, status as u8]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_START => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes(payload[0..4].try_into().unwrap()));
                let offset = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                match bridge.read_buffer_start(owner, h, offset, len) {
                    Ok(id) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_TEXTURE_START => {
                if payload.len() != 20 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes(payload[0..4].try_into().unwrap()));
                let region = wasos_protocol::GpuTextureRegion {
                    x: u32::from_le_bytes(payload[4..8].try_into().unwrap()),
                    y: u32::from_le_bytes(payload[8..12].try_into().unwrap()),
                    width: u32::from_le_bytes(payload[12..16].try_into().unwrap()),
                    height: u32::from_le_bytes(payload[16..20].try_into().unwrap()),
                };
                match bridge.read_texture_start(owner, h, region) {
                    Ok(id) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_POLL => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let id = wasos_protocol::GpuReadId(u64::from_le_bytes(
                    payload[0..8].try_into().unwrap(),
                ));
                match bridge.read_buffer_poll(owner, id) {
                    Ok(status) => AbiBridgeOutcome::Ok(vec![1, status as u8]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_TAKE => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let id = wasos_protocol::GpuReadId(u64::from_le_bytes(
                    payload[0..8].try_into().unwrap(),
                ));
                let max_len = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                match bridge.read_buffer_take(owner, id, max_len) {
                    Ok(bytes) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_CANCEL => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let id = wasos_protocol::GpuReadId(u64::from_le_bytes(
                    payload[0..8].try_into().unwrap(),
                ));
                match bridge.read_buffer_cancel(owner, id) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_WRITE_TEXTURE_REGION => {
                if payload.len() < 24 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = GpuHandle(u32::from_le_bytes(payload[0..4].try_into().unwrap()));
                let region = wasos_protocol::GpuTextureRegion {
                    x: u32::from_le_bytes(payload[4..8].try_into().unwrap()),
                    y: u32::from_le_bytes(payload[8..12].try_into().unwrap()),
                    width: u32::from_le_bytes(payload[12..16].try_into().unwrap()),
                    height: u32::from_le_bytes(payload[16..20].try_into().unwrap()),
                };
                let stride = u32::from_le_bytes(payload[20..24].try_into().unwrap());
                match bridge.write_texture_region(owner, h, region, stride, &payload[24..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_COPY_BUFFER => {
                if payload.len() != 20 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let src = GpuHandle(u32::from_le_bytes(payload[0..4].try_into().unwrap()));
                let src_offset = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                let dst = GpuHandle(u32::from_le_bytes(payload[8..12].try_into().unwrap()));
                let dst_offset = u32::from_le_bytes(payload[12..16].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(payload[16..20].try_into().unwrap()) as usize;
                match bridge.copy_buffer(owner, src, src_offset, dst, dst_offset, len) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_COPY_TEXTURE => {
                if payload.len() != 32 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let src = GpuHandle(u32::from_le_bytes(payload[0..4].try_into().unwrap()));
                let dst = GpuHandle(u32::from_le_bytes(payload[4..8].try_into().unwrap()));
                let copy = wasos_protocol::GpuTextureCopy {
                    src_x: u32::from_le_bytes(payload[8..12].try_into().unwrap()),
                    src_y: u32::from_le_bytes(payload[12..16].try_into().unwrap()),
                    dst_x: u32::from_le_bytes(payload[16..20].try_into().unwrap()),
                    dst_y: u32::from_le_bytes(payload[20..24].try_into().unwrap()),
                    width: u32::from_le_bytes(payload[24..28].try_into().unwrap()),
                    height: u32::from_le_bytes(payload[28..32].try_into().unwrap()),
                };
                match bridge.copy_texture(owner, src, dst, copy) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            _ => return None,
        })
    }
}
