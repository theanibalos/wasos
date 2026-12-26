use crate::kernel::SessionId;

pub const GPU_MAX_SHADER_BYTES: usize = 64 * 1024;
pub const GPU_MAX_CMD_BYTES: usize = 64 * 1024;
pub const GPU_MAX_TEXTURE_DIMENSION: u32 = 4096;
pub const GPU_MAX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
pub const GPU_DEFAULT_SESSION_VRAM_BYTES: usize = 32 * 1024 * 1024;
pub const GPU_DEFAULT_TOTAL_VRAM_BYTES: usize = 128 * 1024 * 1024;
pub const GPU_DEFAULT_MAX_BUFFERS_PER_SESSION: usize = 64;
pub const GPU_DEFAULT_MAX_SHADERS_PER_SESSION: usize = 16;
pub const GPU_DEFAULT_MAX_PIPELINES_PER_SESSION: usize = 16;
pub const GPU_DEFAULT_MAX_DRAW_CALLS_PER_FRAME: usize = 1024;
pub const GPU_DEFAULT_MAX_VERTICES_PER_FRAME: u32 = 2_000_000;
pub const GPU_DEFAULT_MAX_SHADER_COMPILES_PER_SESSION: usize = 32;
pub const GPU_DEFAULT_MAX_SHADER_COMPILES_GLOBAL: usize = 128;
pub const GPU_DEFAULT_MAX_COMMAND_SUBMISSIONS_PER_SESSION: usize = 4096;
pub const GPU_DEFAULT_MAX_INFLIGHT_PER_SESSION: usize = 64;
pub const GPU_DEFAULT_MAX_INFLIGHT_GLOBAL: usize = 256;
pub const GPU_DEFAULT_WATCHDOG_TIMEOUT_MS: u64 = 2_000;

/// Flags de pipeline compatibles con `wasos_v0::gpu_create_pipeline`.
pub const GPU_PIPELINE_FLAG_DEPTH_TEST: u32 = 1 << 0;
pub const GPU_PIPELINE_FLAG_CULL_BACK: u32 = 1 << 1;
pub const GPU_PIPELINE_FLAG_ALPHA_BLEND: u32 = 1 << 2;
pub const GPU_PIPELINE_FLAG_LINE_LIST: u32 = 1 << 3;
pub const GPU_PIPELINE_FLAGS_MASK: u32 = GPU_PIPELINE_FLAG_DEPTH_TEST
    | GPU_PIPELINE_FLAG_CULL_BACK
    | GPU_PIPELINE_FLAG_ALPHA_BLEND
    | GPU_PIPELINE_FLAG_LINE_LIST;

/// Formato DRM ABGR8888 (bytes RGBA8 en little-endian).
pub const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
pub const DRM_FORMAT_MOD_LINEAR: u64 = 0;
pub const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// Descriptor universal de superficie compartida en VRAM entre `--gpu-child` y el host.
/// En Linux transporta un DMA-BUF; en otros sistemas servirá para DXGI o IOSurface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSharedSurfaceDesc {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub drm_fourcc: u32,
    pub modifier: u64,
    pub drm_vendor_id: u32,
    pub drm_device_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTextureFormat {
    Rgba8Unorm = 1,
    R8Unorm = 2,
}

impl GpuTextureFormat {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Rgba8Unorm),
            2 => Some(Self::R8Unorm),
            _ => None,
        }
    }

    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Unorm => 4,
            Self::R8Unorm => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: GpuTextureFormat,
}

impl GpuTextureDesc {
    /// Coste del plano sin padding. Los consumos incluyen los demás recursos GPU.
    pub fn vram_bytes(
        self,
        limits: &GpuLimits,
        session_used: usize,
        total_used: usize,
    ) -> Result<usize, GpuError> {
        if self.width == 0 || self.height == 0 {
            return Err(GpuError::InvalidArgument);
        }
        if self.width.max(self.height) > GPU_MAX_TEXTURE_DIMENSION {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(self.format.bytes_per_pixel()))
            .ok_or(GpuError::QuotaExceeded)?;
        if bytes > limits.max_session_vram_bytes.saturating_sub(session_used)
            || bytes > limits.max_total_vram_bytes.saturating_sub(total_used)
        {
            return Err(GpuError::QuotaExceeded);
        }
        Ok(bytes)
    }
}

/// Una cabecera por operación de recurso, separada del stream de dibujo.
/// Los píxeles de Write se suministran aparte. El servicio comprueba el
/// titular, el stride y el tamaño contra el descriptor del handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTextureCommand {
    Create(GpuTextureDesc),
    Write {
        texture: GpuHandle,
        bytes_per_row: u32,
        byte_len: u32,
    },
}

impl GpuTextureCommand {
    pub fn encode(self) -> [u8; 13] {
        let (tag, fields) = match self {
            Self::Create(desc) => (1, [desc.width, desc.height, desc.format as u32]),
            Self::Write {
                texture,
                bytes_per_row,
                byte_len,
            } => (2, [texture.0, bytes_per_row, byte_len]),
        };
        let mut bytes = [0; 13];
        bytes[0] = tag;
        for (dst, field) in bytes[1..].chunks_exact_mut(4).zip(fields) {
            dst.copy_from_slice(&field.to_le_bytes());
        }
        bytes
    }

    pub fn decode(bytes: &[u8], limits: &GpuLimits) -> Result<Self, GpuError> {
        if bytes.len() > limits.max_cmd_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        if bytes.len() != 13 {
            return Err(GpuError::MalformedCommandStream);
        }
        let mut pos = 1;
        match bytes[0] {
            1 => {
                let desc = GpuTextureDesc {
                    width: read_u32_le(bytes, &mut pos)?,
                    height: read_u32_le(bytes, &mut pos)?,
                    format: GpuTextureFormat::from_u32(read_u32_le(bytes, &mut pos)?)
                        .ok_or(GpuError::MalformedCommandStream)?,
                };
                desc.vram_bytes(limits, 0, 0)?;
                Ok(Self::Create(desc))
            }
            2 => {
                let texture = GpuHandle(read_u32_le(bytes, &mut pos)?);
                let bytes_per_row = read_u32_le(bytes, &mut pos)?;
                let byte_len = read_u32_le(bytes, &mut pos)?;
                if texture.0 == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                if bytes_per_row == 0 || byte_len < bytes_per_row {
                    return Err(GpuError::InvalidArgument);
                }
                if byte_len as usize
                    > limits
                        .max_session_vram_bytes
                        .min(limits.max_total_vram_bytes)
                {
                    return Err(GpuError::QuotaExceeded);
                }
                Ok(Self::Write {
                    texture,
                    bytes_per_row,
                    byte_len,
                })
            }
            _ => Err(GpuError::MalformedCommandStream),
        }
    }
}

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
    Pos3Uv2 = 3,
    Pos3Normal3Uv2 = 4,
}

impl GpuVertexLayout {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Pos3Color3),
            2 => Some(Self::Pos3Normal3Color3),
            3 => Some(Self::Pos3Uv2),
            4 => Some(Self::Pos3Normal3Uv2),
            _ => None,
        }
    }

    pub const fn stride_bytes(self) -> usize {
        match self {
            Self::Pos3Color3 => 24,
            Self::Pos3Normal3Color3 => 36,
            Self::Pos3Uv2 => 20,
            Self::Pos3Normal3Uv2 => 32,
        }
    }

    pub const fn has_uv(self) -> bool {
        matches!(self, Self::Pos3Uv2 | Self::Pos3Normal3Uv2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuPipelineDesc {
    pub shader: GpuHandle,
    pub vertex_layout: GpuVertexLayout,
    pub depth_test: bool,
    pub cull_back: bool,
    pub alpha_blend: bool,
    pub line_list: bool,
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
    pub fn validate(self) -> Result<Self, GpuError> {
        Self::new(
            self.max_buffer_bytes,
            self.max_session_vram_bytes,
            self.max_total_vram_bytes,
            self.max_buffers_per_session,
            self.max_shaders_per_session,
            self.max_pipelines_per_session,
            self.max_shader_bytes,
            self.max_cmd_bytes,
            self.max_draw_calls_per_frame,
            self.max_vertices_per_frame,
        )
    }

    /// Perfil GPU ampliado para apps pesadas (CAD 3D, emuladores), solo asignable por el host.
    pub const fn heavy_app_profile() -> Self {
        Self {
            max_buffer_bytes: 64 * 1024 * 1024,
            max_session_vram_bytes: 256 * 1024 * 1024,
            max_total_vram_bytes: 512 * 1024 * 1024,
            max_buffers_per_session: 256,
            max_shaders_per_session: 64,
            max_pipelines_per_session: 64,
            max_shader_bytes: GPU_MAX_SHADER_BYTES,
            max_cmd_bytes: GPU_MAX_CMD_BYTES,
            max_draw_calls_per_frame: 4096,
            max_vertices_per_frame: 8_000_000,
        }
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
    TimedOut,
}

/// Presupuesto de ejecución y watchdog GPU por sesión y global (GP03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuExecutionBudget {
    pub max_shader_compiles_per_session: usize,
    pub max_shader_compiles_global: usize,
    pub max_command_submissions_per_session: usize,
    pub max_inflight_per_session: usize,
    pub max_inflight_global: usize,
    pub watchdog_timeout_ms: u64,
}

impl GpuExecutionBudget {
    pub fn new(
        max_shader_compiles_per_session: usize,
        max_shader_compiles_global: usize,
        max_command_submissions_per_session: usize,
        max_inflight_per_session: usize,
        max_inflight_global: usize,
        watchdog_timeout_ms: u64,
    ) -> Result<Self, GpuError> {
        if max_shader_compiles_per_session == 0
            || max_shader_compiles_global == 0
            || max_command_submissions_per_session == 0
            || max_inflight_per_session == 0
            || max_inflight_global == 0
            || watchdog_timeout_ms == 0
            || max_shader_compiles_per_session > max_shader_compiles_global
            || max_inflight_per_session > max_inflight_global
        {
            return Err(GpuError::InvalidLimits);
        }
        Ok(Self {
            max_shader_compiles_per_session,
            max_shader_compiles_global,
            max_command_submissions_per_session,
            max_inflight_per_session,
            max_inflight_global,
            watchdog_timeout_ms,
        })
    }
}

impl Default for GpuExecutionBudget {
    fn default() -> Self {
        Self {
            max_shader_compiles_per_session: GPU_DEFAULT_MAX_SHADER_COMPILES_PER_SESSION,
            max_shader_compiles_global: GPU_DEFAULT_MAX_SHADER_COMPILES_GLOBAL,
            max_command_submissions_per_session: GPU_DEFAULT_MAX_COMMAND_SUBMISSIONS_PER_SESSION,
            max_inflight_per_session: GPU_DEFAULT_MAX_INFLIGHT_PER_SESSION,
            max_inflight_global: GPU_DEFAULT_MAX_INFLIGHT_GLOBAL,
            watchdog_timeout_ms: GPU_DEFAULT_WATCHDOG_TIMEOUT_MS,
        }
    }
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
    SetScissorRect {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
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
            GpuCommand::SetScissorRect {
                x,
                y,
                width,
                height,
            } => {
                out.push(8);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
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
            8 => {
                let x = read_u32_le(bytes, &mut pos)?;
                let y = read_u32_le(bytes, &mut pos)?;
                let width = read_u32_le(bytes, &mut pos)?;
                let height = read_u32_le(bytes, &mut pos)?;
                if width == 0 || height == 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                let Some(max_x) = x.checked_add(width) else {
                    return Err(GpuError::MalformedCommandStream);
                };
                let Some(max_y) = y.checked_add(height) else {
                    return Err(GpuError::MalformedCommandStream);
                };
                if max_x > GPU_MAX_TEXTURE_DIMENSION || max_y > GPU_MAX_TEXTURE_DIMENSION {
                    return Err(GpuError::MalformedCommandStream);
                }
                GpuCommand::SetScissorRect {
                    x,
                    y,
                    width,
                    height,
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
    /// Crea un plano mutable con cargo a las cuotas de la sesión y del dispositivo.
    fn create_texture(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError>;
    /// Sustituye el plano completo con filas compactas del formato original.
    fn write_texture(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError>;
    /// Enlaza una textura RGBA8 o tres planos R8 en orden Y, U, V de la misma sesión.
    fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError>;
    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError>;
    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError>;
    fn submit_commands(&mut self, session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError>;
    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError>;
}
