use super::*;

pub(super) fn encode_session_limits_payload(session: SessionId, limits: &GpuLimits) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 * 8);
    out.extend_from_slice(&session.0.to_le_bytes());
    for val in [
        limits.max_buffer_bytes as u64,
        limits.max_session_vram_bytes as u64,
        limits.max_total_vram_bytes as u64,
        limits.max_buffers_per_session as u64,
        limits.max_shaders_per_session as u64,
        limits.max_pipelines_per_session as u64,
        limits.max_shader_bytes as u64,
        limits.max_cmd_bytes as u64,
        limits.max_draw_calls_per_frame as u64,
        limits.max_vertices_per_frame as u64,
        limits.max_compute_dispatches_per_frame as u64,
        limits.max_workgroups_per_dim as u64,
        limits.max_total_workgroups_per_frame,
    ] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

pub(super) fn decode_session_limits_payload(p: &[u8]) -> Result<(SessionId, GpuLimits), GpuError> {
    if p.len() != 14 * 8 {
        return Err(GpuError::InvalidLimits);
    }
    let session = SessionId(read_u64(p, 0)?);
    let u = |idx: usize| read_u64(p, (idx + 1) * 8);
    let limits = GpuLimits::new(
        u(0)? as usize,
        u(1)? as usize,
        u(2)? as usize,
        u(3)? as usize,
        u(4)? as usize,
        u(5)? as usize,
        u(6)? as usize,
        u(7)? as usize,
        u(8)? as usize,
        u(9)? as u32,
    )?
    .with_compute_limits(u(10)? as usize, u(11)? as u32, u(12)?)?;
    Ok((session, limits))
}

pub(super) fn encode_init_payload(limits: &GpuLimits, budget: &GpuExecutionBudget) -> Vec<u8> {
    let mut out = Vec::with_capacity(19 * 8);
    for val in [
        limits.max_buffer_bytes as u64,
        limits.max_session_vram_bytes as u64,
        limits.max_total_vram_bytes as u64,
        limits.max_buffers_per_session as u64,
        limits.max_shaders_per_session as u64,
        limits.max_pipelines_per_session as u64,
        limits.max_shader_bytes as u64,
        limits.max_cmd_bytes as u64,
        limits.max_draw_calls_per_frame as u64,
        limits.max_vertices_per_frame as u64,
        limits.max_compute_dispatches_per_frame as u64,
        limits.max_workgroups_per_dim as u64,
        limits.max_total_workgroups_per_frame,
        budget.max_shader_compiles_per_session as u64,
        budget.max_shader_compiles_global as u64,
        budget.max_command_submissions_per_session as u64,
        budget.max_inflight_per_session as u64,
        budget.max_inflight_global as u64,
        budget.watchdog_timeout_ms,
    ] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

pub(super) fn decode_init_payload(p: &[u8]) -> Result<(GpuLimits, GpuExecutionBudget), GpuError> {
    if p.len() != 19 * 8 {
        return Err(GpuError::InvalidLimits);
    }
    let u = |idx: usize| read_u64(p, idx * 8);
    let limits = GpuLimits::new(
        u(0)? as usize,
        u(1)? as usize,
        u(2)? as usize,
        u(3)? as usize,
        u(4)? as usize,
        u(5)? as usize,
        u(6)? as usize,
        u(7)? as usize,
        u(8)? as usize,
        u(9)? as u32,
    )?
    .with_compute_limits(u(10)? as usize, u(11)? as u32, u(12)?)?;
    let budget = GpuExecutionBudget::new(
        u(13)? as usize,
        u(14)? as usize,
        u(15)? as usize,
        u(16)? as usize,
        u(17)? as usize,
        u(18)?,
    )?;
    Ok((limits, budget))
}

pub(super) fn encode_pipeline_desc(out: &mut Vec<u8>, desc: GpuPipelineDesc) {
    out.extend_from_slice(&desc.shader.0.to_le_bytes());
    out.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
    let flags = u32::from(desc.depth_test)
        | (u32::from(desc.cull_back) << 1)
        | (u32::from(desc.alpha_blend) << 2)
        | (u32::from(desc.line_list) << 3);
    out.extend_from_slice(&flags.to_le_bytes());
}

pub(super) fn decode_pipeline_desc(p: &[u8]) -> Result<GpuPipelineDesc, GpuError> {
    let shader = GpuHandle(read_u32(p, 0)?);
    let vertex_layout =
        GpuVertexLayout::from_u32(read_u32(p, 4)?).ok_or(GpuError::InvalidArgument)?;
    let flags = read_u32(p, 8)?;
    if flags & !0b1111 != 0 {
        return Err(GpuError::InvalidArgument);
    }
    Ok(GpuPipelineDesc {
        shader,
        vertex_layout,
        depth_test: flags & 1 != 0,
        cull_back: flags & 2 != 0,
        alpha_blend: flags & 4 != 0,
        line_list: flags & 8 != 0,
    })
}

pub(super) fn decode_handle(p: &[u8]) -> Result<GpuHandle, GpuError> {
    if p.len() != 4 {
        return Err(GpuError::DeviceUnavailable);
    }
    let raw = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
    if raw == 0 {
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(GpuHandle(raw))
}

pub(super) fn read_u32(p: &[u8], off: usize) -> Result<u32, GpuError> {
    let s = p.get(off..off + 4).ok_or(GpuError::InvalidArgument)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub(super) fn read_u64(p: &[u8], off: usize) -> Result<u64, GpuError> {
    let s = p.get(off..off + 8).ok_or(GpuError::InvalidArgument)?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

pub(super) fn encode_gpu_error(err: GpuError) -> u8 {
    match err {
        GpuError::Unavailable => 1,
        GpuError::InvalidLimits => 2,
        GpuError::InvalidArgument => 3,
        GpuError::InvalidHandle => 4,
        GpuError::PermissionDenied => 5,
        GpuError::QuotaExceeded => 6,
        GpuError::ShaderInvalid => 7,
        GpuError::MalformedCommandStream => 8,
        GpuError::DeviceUnavailable => 9,
        GpuError::RenderFailed => 10,
        GpuError::TimedOut => 11,
    }
}

pub(super) fn decode_gpu_error(code: u8) -> GpuError {
    match code {
        1 => GpuError::Unavailable,
        2 => GpuError::InvalidLimits,
        3 => GpuError::InvalidArgument,
        4 => GpuError::InvalidHandle,
        5 => GpuError::PermissionDenied,
        6 => GpuError::QuotaExceeded,
        7 => GpuError::ShaderInvalid,
        8 => GpuError::MalformedCommandStream,
        9 => GpuError::DeviceUnavailable,
        10 => GpuError::RenderFailed,
        11 => GpuError::TimedOut,
        _ => GpuError::DeviceUnavailable,
    }
}
