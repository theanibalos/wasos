use crate::kernel::SessionId;

pub const GPU_MAX_SHADER_BYTES: usize = 64 * 1024;
pub const GPU_MAX_CMD_BYTES: usize = 64 * 1024;
pub const GPU_MAX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
pub const GPU_DEFAULT_SESSION_VRAM_BYTES: usize = 32 * 1024 * 1024;
pub const GPU_DEFAULT_TOTAL_VRAM_BYTES: usize = 128 * 1024 * 1024;
pub const GPU_DEFAULT_MAX_BUFFERS_PER_SESSION: usize = 64;
pub const GPU_DEFAULT_MAX_SHADERS_PER_SESSION: usize = 16;
pub const GPU_DEFAULT_MAX_PIPELINES_PER_SESSION: usize = 16;
pub const GPU_DEFAULT_MAX_DRAW_CALLS_PER_FRAME: usize = 1024;
pub const GPU_DEFAULT_MAX_VERTICES_PER_FRAME: u32 = 2_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuBufferUsage {
    Vertex = 1,
    Uniform = 2,
    Index = 3,
}

impl GpuBufferUsage {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Vertex),
            2 => Some(Self::Uniform),
            3 => Some(Self::Index),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuVertexLayout {
    Pos3Color3 = 1,
    Pos3Normal3Color3 = 2,
}

impl GpuVertexLayout {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Pos3Color3),
            2 => Some(Self::Pos3Normal3Color3),
            _ => None,
        }
    }

    pub const fn stride_bytes(self) -> usize {
        match self {
            Self::Pos3Color3 => 24,
            Self::Pos3Normal3Color3 => 36,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuPipelineDesc {
    pub shader: GpuHandle,
    pub vertex_layout: GpuVertexLayout,
    pub depth_test: bool,
    pub cull_back: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuLimits {
    pub max_buffer_bytes: usize,
    pub max_session_vram_bytes: usize,
    pub max_total_vram_bytes: usize,
    pub max_buffers_per_session: usize,
    pub max_shaders_per_session: usize,
    pub max_pipelines_per_session: usize,
    pub max_shader_bytes: usize,
    pub max_cmd_bytes: usize,
    pub max_draw_calls_per_frame: usize,
    pub max_vertices_per_frame: u32,
}

impl GpuLimits {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        max_buffer_bytes: usize,
        max_session_vram_bytes: usize,
        max_total_vram_bytes: usize,
        max_buffers_per_session: usize,
        max_shaders_per_session: usize,
        max_pipelines_per_session: usize,
        max_shader_bytes: usize,
        max_cmd_bytes: usize,
        max_draw_calls_per_frame: usize,
        max_vertices_per_frame: u32,
    ) -> Result<Self, GpuError> {
        if max_buffer_bytes == 0
            || max_session_vram_bytes == 0
            || max_total_vram_bytes == 0
            || max_buffers_per_session == 0
            || max_shaders_per_session == 0
            || max_pipelines_per_session == 0
            || max_shader_bytes == 0
            || max_cmd_bytes == 0
            || max_draw_calls_per_frame == 0
            || max_vertices_per_frame == 0
            || max_buffer_bytes > max_session_vram_bytes
            || max_session_vram_bytes > max_total_vram_bytes
        {
            return Err(GpuError::InvalidLimits);
        }
        Ok(Self {
            max_buffer_bytes,
            max_session_vram_bytes,
            max_total_vram_bytes,
            max_buffers_per_session,
            max_shaders_per_session,
            max_pipelines_per_session,
            max_shader_bytes,
            max_cmd_bytes,
            max_draw_calls_per_frame,
            max_vertices_per_frame,
        })
    }
}

impl Default for GpuLimits {
    fn default() -> Self {
        Self {
            max_buffer_bytes: GPU_MAX_BUFFER_BYTES,
            max_session_vram_bytes: GPU_DEFAULT_SESSION_VRAM_BYTES,
            max_total_vram_bytes: GPU_DEFAULT_TOTAL_VRAM_BYTES,
            max_buffers_per_session: GPU_DEFAULT_MAX_BUFFERS_PER_SESSION,
            max_shaders_per_session: GPU_DEFAULT_MAX_SHADERS_PER_SESSION,
            max_pipelines_per_session: GPU_DEFAULT_MAX_PIPELINES_PER_SESSION,
            max_shader_bytes: GPU_MAX_SHADER_BYTES,
            max_cmd_bytes: GPU_MAX_CMD_BYTES,
            max_draw_calls_per_frame: GPU_DEFAULT_MAX_DRAW_CALLS_PER_FRAME,
            max_vertices_per_frame: GPU_DEFAULT_MAX_VERTICES_PER_FRAME,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuError {
    Unavailable,
    InvalidLimits,
    InvalidArgument,
    InvalidHandle,
    PermissionDenied,
    QuotaExceeded,
    ShaderInvalid,
    MalformedCommandStream,
    DeviceUnavailable,
    RenderFailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GpuCommand {
    Clear {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
    },
    SetPipeline(GpuHandle),
    SetVertexBuffer {
        slot: u32,
        buffer: GpuHandle,
    },
    SetUniformBuffer {
        binding: u32,
        buffer: GpuHandle,
    },
    SetIndexBuffer {
        buffer: GpuHandle,
    },
    Draw {
        vertex_count: u32,
        first_vertex: u32,
    },
    DrawIndexed {
        index_count: u32,
        first_index: u32,
    },
}

pub fn encode_gpu_commands(cmds: &[GpuCommand]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cmds.len() * 12);
    for cmd in cmds {
        match *cmd {
            GpuCommand::Clear { r, g, b, a } => {
                out.push(1);
                out.extend_from_slice(&r.to_le_bytes());
                out.extend_from_slice(&g.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&a.to_le_bytes());
            }
            GpuCommand::SetPipeline(h) => {
                out.push(2);
                out.extend_from_slice(&h.0.to_le_bytes());
            }
            GpuCommand::SetVertexBuffer { slot, buffer } => {
                out.push(3);
                out.extend_from_slice(&slot.to_le_bytes());
                out.extend_from_slice(&buffer.0.to_le_bytes());
            }
            GpuCommand::SetUniformBuffer { binding, buffer } => {
                out.push(4);
                out.extend_from_slice(&binding.to_le_bytes());
                out.extend_from_slice(&buffer.0.to_le_bytes());
            }
            GpuCommand::SetIndexBuffer { buffer } => {
                out.push(5);
                out.extend_from_slice(&buffer.0.to_le_bytes());
            }
            GpuCommand::Draw {
                vertex_count,
                first_vertex,
            } => {
                out.push(6);
                out.extend_from_slice(&vertex_count.to_le_bytes());
                out.extend_from_slice(&first_vertex.to_le_bytes());
            }
            GpuCommand::DrawIndexed {
                index_count,
                first_index,
            } => {
                out.push(7);
                out.extend_from_slice(&index_count.to_le_bytes());
                out.extend_from_slice(&first_index.to_le_bytes());
            }
        }
    }
    out
}

fn read_u32_le(bytes: &[u8], pos: &mut usize) -> Result<u32, GpuError> {
    let end = pos.checked_add(4).ok_or(GpuError::MalformedCommandStream)?;
    let slice = bytes
        .get(*pos..end)
        .ok_or(GpuError::MalformedCommandStream)?;
    *pos = end;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_unit_f32_le(bytes: &[u8], pos: &mut usize) -> Result<f32, GpuError> {
    let val = f32::from_bits(read_u32_le(bytes, pos)?);
    if !val.is_finite() || !(0.0..=1.0).contains(&val) {
        return Err(GpuError::MalformedCommandStream);
    }
    Ok(val)
}

pub fn decode_gpu_commands(bytes: &[u8], limits: &GpuLimits) -> Result<Vec<GpuCommand>, GpuError> {
    if bytes.len() > limits.max_cmd_bytes {
        return Err(GpuError::QuotaExceeded);
    }
    let mut cmds = Vec::new();
    let mut pos = 0usize;
    let mut draw_calls = 0usize;
    let mut total_vertices = 0u32;

    while pos < bytes.len() {
        let tag = bytes[pos];
        pos += 1;
        let cmd = match tag {
            1 => {
                let r = read_unit_f32_le(bytes, &mut pos)?;
                let g = read_unit_f32_le(bytes, &mut pos)?;
                let b = read_unit_f32_le(bytes, &mut pos)?;
                let a = read_unit_f32_le(bytes, &mut pos)?;
                GpuCommand::Clear { r, g, b, a }
            }
            2 => {
                let raw = read_u32_le(bytes, &mut pos)?;
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetPipeline(GpuHandle(raw))
            }
            3 => {
                let slot = read_u32_le(bytes, &mut pos)?;
                let raw = read_u32_le(bytes, &mut pos)?;
                if slot != 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetVertexBuffer {
                    slot,
                    buffer: GpuHandle(raw),
                }
            }
            4 => {
                let binding = read_u32_le(bytes, &mut pos)?;
                let raw = read_u32_le(bytes, &mut pos)?;
                if binding != 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetUniformBuffer {
                    binding,
                    buffer: GpuHandle(raw),
                }
            }
            5 => {
                let raw = read_u32_le(bytes, &mut pos)?;
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetIndexBuffer {
                    buffer: GpuHandle(raw),
                }
            }
            6 => {
                let vertex_count = read_u32_le(bytes, &mut pos)?;
                let first_vertex = read_u32_le(bytes, &mut pos)?;
                if vertex_count == 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                draw_calls = draw_calls.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
                total_vertices = total_vertices
                    .checked_add(vertex_count)
                    .ok_or(GpuError::QuotaExceeded)?;
                if draw_calls > limits.max_draw_calls_per_frame
                    || total_vertices > limits.max_vertices_per_frame
                {
                    return Err(GpuError::QuotaExceeded);
                }
                GpuCommand::Draw {
                    vertex_count,
                    first_vertex,
                }
            }
            7 => {
                let index_count = read_u32_le(bytes, &mut pos)?;
                let first_index = read_u32_le(bytes, &mut pos)?;
                if index_count == 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                draw_calls = draw_calls.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
                total_vertices = total_vertices
                    .checked_add(index_count)
                    .ok_or(GpuError::QuotaExceeded)?;
                if draw_calls > limits.max_draw_calls_per_frame
                    || total_vertices > limits.max_vertices_per_frame
                {
                    return Err(GpuError::QuotaExceeded);
                }
                GpuCommand::DrawIndexed {
                    index_count,
                    first_index,
                }
            }
            _ => return Err(GpuError::MalformedCommandStream),
        };
        cmds.push(cmd);
    }
    Ok(cmds)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWindowHandle {
    Wayland { display: usize, surface: usize },
    X11 { display: usize, window: u64 },
}

pub trait GpuBridge {
    fn create_buffer(
        &mut self,
        session: SessionId,
        usage: GpuBufferUsage,
        size: usize,
    ) -> Result<GpuHandle, GpuError>;
    fn write_buffer(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), GpuError>;
    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError>;
    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError>;
    fn submit_commands(&mut self, session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError>;
    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError>;
}
