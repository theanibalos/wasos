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

/// Límites del subconjunto universal WebGPU (GP07).
pub const GPU_MAX_BIND_GROUP_ENTRIES: usize = 8;
pub const GPU_MAX_BIND_GROUPS_PER_PIPELINE: usize = 2;
pub const GPU_MAX_BINDING_SLOT: u32 = 15;
pub const GPU_MAX_COMPUTE_ENTRY_BYTES: usize = 64;
pub const GPU_DEFAULT_MAX_BIND_GROUPS_PER_SESSION: usize = 64;
pub const GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME: usize = 8;
pub const GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM: u32 = 256;
pub const GPU_DEFAULT_MAX_TOTAL_WORKGROUPS_PER_FRAME: u64 = 4_096;
pub const GPU_HEAVY_MAX_COMPUTE_DISPATCHES_PER_FRAME: usize = 64;
pub const GPU_HEAVY_MAX_WORKGROUPS_PER_DIM: u32 = 1024;
pub const GPU_HEAVY_MAX_TOTAL_WORKGROUPS_PER_FRAME: u64 = 65_536;

/// Alineación interna por fila exigida para copias textura->búfer (`wgpu::COPY_BYTES_PER_ROW_ALIGNMENT`).
pub const GPU_TEXTURE_COPY_ROW_ALIGNMENT: u32 = 256;

/// Límites de readback acotado y perfil de cómputo consentido (CMP01).
pub const GPU_MAX_READBACK_BYTES: usize = 4 * 1024 * 1024;
pub const GPU_COMPUTE_MAX_BUFFER_BYTES: usize = 256 * 1024 * 1024;
#[cfg(target_pointer_width = "64")]
pub const GPU_COMPUTE_MAX_SESSION_VRAM_BYTES: usize = 16 * 1024 * 1024 * 1024;
#[cfg(not(target_pointer_width = "64"))]
pub const GPU_COMPUTE_MAX_SESSION_VRAM_BYTES: usize = 1024 * 1024 * 1024;
#[cfg(target_pointer_width = "64")]
pub const GPU_COMPUTE_MAX_TOTAL_VRAM_BYTES: usize = 24 * 1024 * 1024 * 1024;
#[cfg(not(target_pointer_width = "64"))]
pub const GPU_COMPUTE_MAX_TOTAL_VRAM_BYTES: usize = 2 * 1024 * 1024 * 1024;
pub const GPU_COMPUTE_MAX_DISPATCHES_PER_FRAME: usize = 256;
pub const GPU_COMPUTE_MAX_WORKGROUPS_PER_DIM: u32 = 4096;
pub const GPU_COMPUTE_MAX_TOTAL_WORKGROUPS_PER_FRAME: u64 = 262_144;

/// Límites de subida directa `FileHandle -> GPU buffer` por bloques (CMP02).
pub const GPU_MAX_FILE_UPLOAD_BYTES: usize = 16 * 1024 * 1024;
pub const GPU_FILE_UPLOAD_CHUNK_BYTES: usize = 1024 * 1024;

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
    Depth32Float = 3,
}

impl GpuTextureFormat {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Rgba8Unorm),
            2 => Some(Self::R8Unorm),
            3 => Some(Self::Depth32Float),
            _ => None,
        }
    }

    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Unorm => 4,
            Self::R8Unorm => 1,
            Self::Depth32Float => 4,
        }
    }

    pub const fn is_color(self) -> bool {
        matches!(self, Self::Rgba8Unorm | Self::R8Unorm)
    }

    pub const fn is_depth(self) -> bool {
        matches!(self, Self::Depth32Float)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl GpuTextureRegion {
    pub fn validate_against(self, desc: GpuTextureDesc) -> Result<(), GpuError> {
        if !desc.format.is_color() || self.width == 0 || self.height == 0 {
            return Err(GpuError::InvalidArgument);
        }
        let max_x = self
            .x
            .checked_add(self.width)
            .ok_or(GpuError::InvalidArgument)?;
        let max_y = self
            .y
            .checked_add(self.height)
            .ok_or(GpuError::InvalidArgument)?;
        if max_x > desc.width || max_y > desc.height {
            return Err(GpuError::InvalidArgument);
        }
        Ok(())
    }

    pub fn validate_rows(
        self,
        format: GpuTextureFormat,
        bytes_per_row: u32,
        data_len: usize,
    ) -> Result<usize, GpuError> {
        if !format.is_color() || self.width == 0 || self.height == 0 {
            return Err(GpuError::InvalidArgument);
        }
        let row_bytes = (self.width as usize)
            .checked_mul(format.bytes_per_pixel())
            .ok_or(GpuError::InvalidArgument)?;
        let stride = bytes_per_row as usize;
        if stride < row_bytes {
            return Err(GpuError::InvalidArgument);
        }
        let min_bytes = (self.height as usize - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(row_bytes))
            .ok_or(GpuError::InvalidArgument)?;
        let full_bytes = (self.height as usize)
            .checked_mul(stride)
            .ok_or(GpuError::InvalidArgument)?;
        if data_len != min_bytes && data_len != full_bytes {
            return Err(GpuError::InvalidArgument);
        }
        Ok(min_bytes)
    }

    /// Calcula `(bytes_por_fila_compactos, bytes_totales)` para exportar una región de color (GQ12).
    /// Orientación fija: fila 0 = `region.y` (arriba), columna 0 = `region.x` (izquierda), sin relleno.
    pub fn export_layout(self, desc: GpuTextureDesc) -> Result<(usize, usize), GpuError> {
        self.validate_against(desc)?;
        let row_bytes = (self.width as usize)
            .checked_mul(desc.format.bytes_per_pixel())
            .ok_or(GpuError::InvalidArgument)?;
        let total_bytes = row_bytes
            .checked_mul(self.height as usize)
            .ok_or(GpuError::QuotaExceeded)?;
        if total_bytes > GPU_MAX_READBACK_BYTES {
            return Err(GpuError::QuotaExceeded);
        }
        Ok((row_bytes, total_bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureCopy {
    pub src_x: u32,
    pub src_y: u32,
    pub dst_x: u32,
    pub dst_y: u32,
    pub width: u32,
    pub height: u32,
}

impl GpuTextureCopy {
    pub fn validate_against(
        self,
        src: GpuTextureDesc,
        dst: GpuTextureDesc,
    ) -> Result<(), GpuError> {
        if !src.format.is_color()
            || !dst.format.is_color()
            || src.format != dst.format
            || self.width == 0
            || self.height == 0
        {
            return Err(GpuError::InvalidArgument);
        }
        let src_max_x = self
            .src_x
            .checked_add(self.width)
            .ok_or(GpuError::InvalidArgument)?;
        let src_max_y = self
            .src_y
            .checked_add(self.height)
            .ok_or(GpuError::InvalidArgument)?;
        let dst_max_x = self
            .dst_x
            .checked_add(self.width)
            .ok_or(GpuError::InvalidArgument)?;
        let dst_max_y = self
            .dst_y
            .checked_add(self.height)
            .ok_or(GpuError::InvalidArgument)?;
        if src_max_x > src.width
            || src_max_y > src.height
            || dst_max_x > dst.width
            || dst_max_y > dst.height
        {
            return Err(GpuError::InvalidArgument);
        }
        Ok(())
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
                        .filter(|f| f.is_color())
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
    Storage = 4,
}

impl GpuBufferUsage {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Vertex),
            2 => Some(Self::Uniform),
            3 => Some(Self::Index),
            4 => Some(Self::Storage),
            _ => None,
        }
    }

    pub const fn can_copy_src(self) -> bool {
        matches!(self, Self::Storage)
    }

    pub const fn can_copy_dst(self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuBindEntryKind {
    UniformBuffer = 1,
    StorageBufferReadOnly = 2,
    StorageBufferReadWrite = 3,
    Texture2D = 4,
    SamplerLinear = 5,
}

impl GpuBindEntryKind {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::UniformBuffer),
            2 => Some(Self::StorageBufferReadOnly),
            3 => Some(Self::StorageBufferReadWrite),
            4 => Some(Self::Texture2D),
            5 => Some(Self::SamplerLinear),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBindGroupEntry {
    pub binding: u32,
    pub kind: GpuBindEntryKind,
    /// Handle del buffer o textura; debe ser `GpuHandle(0)` para `SamplerLinear`.
    pub handle: GpuHandle,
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
    pub max_compute_dispatches_per_frame: usize,
    pub max_workgroups_per_dim: u32,
    pub max_total_workgroups_per_frame: u64,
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
            || max_cmd_bytes > GPU_MAX_CMD_BYTES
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
            max_compute_dispatches_per_frame: GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME,
            max_workgroups_per_dim: GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM,
            max_total_workgroups_per_frame: GPU_DEFAULT_MAX_TOTAL_WORKGROUPS_PER_FRAME,
        })
    }
    pub fn with_compute_limits(
        mut self,
        max_compute_dispatches_per_frame: usize,
        max_workgroups_per_dim: u32,
        max_total_workgroups_per_frame: u64,
    ) -> Result<Self, GpuError> {
        if max_compute_dispatches_per_frame == 0
            || max_workgroups_per_dim == 0
            || max_total_workgroups_per_frame == 0
            || max_workgroups_per_dim > GPU_COMPUTE_MAX_WORKGROUPS_PER_DIM
            || max_total_workgroups_per_frame > GPU_COMPUTE_MAX_TOTAL_WORKGROUPS_PER_FRAME
            || max_compute_dispatches_per_frame > GPU_COMPUTE_MAX_DISPATCHES_PER_FRAME
        {
            return Err(GpuError::InvalidLimits);
        }
        self.max_compute_dispatches_per_frame = max_compute_dispatches_per_frame;
        self.max_workgroups_per_dim = max_workgroups_per_dim;
        self.max_total_workgroups_per_frame = max_total_workgroups_per_frame;
        Ok(self)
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
        )?
        .with_compute_limits(
            self.max_compute_dispatches_per_frame,
            self.max_workgroups_per_dim,
            self.max_total_workgroups_per_frame,
        )
    }

    /// Perfil GPU ampliado para cómputo WGSL (CMP01), solo asignable por el host con consentimiento.
    pub const fn compute_profile() -> Self {
        Self {
            max_buffer_bytes: GPU_COMPUTE_MAX_BUFFER_BYTES,
            max_session_vram_bytes: GPU_COMPUTE_MAX_SESSION_VRAM_BYTES,
            max_total_vram_bytes: GPU_COMPUTE_MAX_TOTAL_VRAM_BYTES,
            max_buffers_per_session: 512,
            max_shaders_per_session: 64,
            max_pipelines_per_session: 64,
            max_shader_bytes: GPU_MAX_SHADER_BYTES,
            max_cmd_bytes: GPU_MAX_CMD_BYTES,
            max_draw_calls_per_frame: 4096,
            max_vertices_per_frame: 8_000_000,
            max_compute_dispatches_per_frame: GPU_COMPUTE_MAX_DISPATCHES_PER_FRAME,
            max_workgroups_per_dim: GPU_COMPUTE_MAX_WORKGROUPS_PER_DIM,
            max_total_workgroups_per_frame: GPU_COMPUTE_MAX_TOTAL_WORKGROUPS_PER_FRAME,
        }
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
            max_compute_dispatches_per_frame: GPU_HEAVY_MAX_COMPUTE_DISPATCHES_PER_FRAME,
            max_workgroups_per_dim: GPU_HEAVY_MAX_WORKGROUPS_PER_DIM,
            max_total_workgroups_per_frame: GPU_HEAVY_MAX_TOTAL_WORKGROUPS_PER_FRAME,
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
            max_compute_dispatches_per_frame: GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME,
            max_workgroups_per_dim: GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM,
            max_total_workgroups_per_frame: GPU_DEFAULT_MAX_TOTAL_WORKGROUPS_PER_FRAME,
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

/// Error combinado de subida directa `FileHandle -> GPU buffer` (CMP02).
#[derive(Debug, PartialEq, Eq)]
pub enum GpuFileUploadError {
    File(crate::FileError),
    Gpu(GpuError),
    ShortRead,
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
        first_instance: u32,
        instance_count: u32,
    },
    DrawIndexed {
        index_count: u32,
        first_index: u32,
        first_instance: u32,
        instance_count: u32,
    },
    SetScissorRect {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    BeginRenderPassOffscreen {
        color: GpuHandle,
        /// `GpuHandle(0)` omite depth attachment; en otro caso debe ser `Depth32Float`.
        depth: GpuHandle,
        clear_r: f32,
        clear_g: f32,
        clear_b: f32,
        clear_a: f32,
    },
    EndRenderPass,
    SetViewport {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        min_depth: f32,
        max_depth: f32,
    },
    SetBindGroup {
        group: u32,
        bind_group: GpuHandle,
    },
    BeginComputePass,
    SetComputePipeline(GpuHandle),
    DispatchWorkgroups {
        x: u32,
        y: u32,
        z: u32,
    },
    EndComputePass,
}

/// El octeto de versión queda fuera de las etiquetas 1..=16.
/// La longitud LE excluye la cabecera. La cuota incluye los tres bytes.
pub const GPU_BATCH_VERSION: u8 = 0x82;
pub const GPU_BATCH_HEADER: usize = 3;

#[inline]
pub fn validate_gpu_batch(bytes: &[u8]) -> Result<(), GpuError> {
    match bytes {
        [GPU_BATCH_VERSION, lo, hi, body @ ..]
            if !body.is_empty() && body.len() == usize::from(u16::from_le_bytes([*lo, *hi])) =>
        {
            Ok(())
        }
        _ => Err(GpuError::MalformedCommandStream),
    }
}

/// Dos palabras LE, 24 bits de geometría y 8 de instancia por palabra.
/// Los límites de geometría del perfil pesado caben en 24 bits.
fn encode_draw(out: &mut Vec<u8>, count: u32, first: u32, instances: u32, start: u32) {
    if count > 0xffffff || first > 0xffffff || instances > 255 || start > 255 {
        // Rango de instancias siempre inválido, sin truncar valores del llamador.
        out.extend_from_slice(&[0xff; 8]);
        return;
    }
    out.extend_from_slice(&(count | instances << 24).to_le_bytes());
    out.extend_from_slice(&(first | start << 24).to_le_bytes());
}

pub fn encode_gpu_commands(cmds: &[GpuCommand]) -> Vec<u8> {
    let mut out = Vec::with_capacity(GPU_BATCH_HEADER + cmds.len() * 12);
    out.extend_from_slice(&[GPU_BATCH_VERSION, 0, 0]);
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
                first_instance,
                instance_count,
            } => {
                out.push(6);
                encode_draw(
                    &mut out,
                    vertex_count,
                    first_vertex,
                    instance_count,
                    first_instance,
                );
            }
            GpuCommand::DrawIndexed {
                index_count,
                first_index,
                first_instance,
                instance_count,
            } => {
                out.push(7);
                encode_draw(
                    &mut out,
                    index_count,
                    first_index,
                    instance_count,
                    first_instance,
                );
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
            GpuCommand::BeginRenderPassOffscreen {
                color,
                depth,
                clear_r,
                clear_g,
                clear_b,
                clear_a,
            } => {
                out.push(9);
                out.extend_from_slice(&color.0.to_le_bytes());
                out.extend_from_slice(&depth.0.to_le_bytes());
                out.extend_from_slice(&clear_r.to_le_bytes());
                out.extend_from_slice(&clear_g.to_le_bytes());
                out.extend_from_slice(&clear_b.to_le_bytes());
                out.extend_from_slice(&clear_a.to_le_bytes());
            }
            GpuCommand::EndRenderPass => {
                out.push(10);
            }
            GpuCommand::SetViewport {
                x,
                y,
                width,
                height,
                min_depth,
                max_depth,
            } => {
                out.push(11);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
                out.extend_from_slice(&min_depth.to_le_bytes());
                out.extend_from_slice(&max_depth.to_le_bytes());
            }
            GpuCommand::SetBindGroup { group, bind_group } => {
                out.push(12);
                out.extend_from_slice(&group.to_le_bytes());
                out.extend_from_slice(&bind_group.0.to_le_bytes());
            }
            GpuCommand::BeginComputePass => {
                out.push(13);
            }
            GpuCommand::SetComputePipeline(h) => {
                out.push(14);
                out.extend_from_slice(&h.0.to_le_bytes());
            }
            GpuCommand::DispatchWorkgroups { x, y, z } => {
                out.push(15);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&z.to_le_bytes());
            }
            GpuCommand::EndComputePass => {
                out.push(16);
            }
        }
    }
    // Un lote excesivo queda inválido sin truncar ni envolver su tamaño.
    if let Ok(len) = u16::try_from(out.len() - GPU_BATCH_HEADER) {
        out[1..GPU_BATCH_HEADER].copy_from_slice(&len.to_le_bytes());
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

fn read_finite_f32_le(bytes: &[u8], pos: &mut usize) -> Result<f32, GpuError> {
    let val = f32::from_bits(read_u32_le(bytes, pos)?);
    if !val.is_finite() {
        return Err(GpuError::MalformedCommandStream);
    }
    Ok(val)
}

pub fn decode_gpu_commands(bytes: &[u8], limits: &GpuLimits) -> Result<Vec<GpuCommand>, GpuError> {
    let mut cmds = Vec::new();
    scan_gpu_batch(GpuTurnUsage::default(), bytes, limits, |cmd| cmds.push(cmd))?;
    Ok(cmds)
}

/// Trabajo aceptado durante un turno del host, independiente de la cola en vuelo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuTurnUsage {
    draw_calls: usize,
    total_vertices: u32,
    compute_dispatches: usize,
    total_workgroups: u64,
}

impl GpuTurnUsage {
    /// Solo confirmar el saldo devuelto si el proveedor acepta el lote.
    pub fn after_batch(self, bytes: &[u8], limits: &GpuLimits) -> Result<Self, GpuError> {
        scan_gpu_batch(self, bytes, limits, |_| {})
    }
}

fn scan_gpu_batch(
    usage: GpuTurnUsage,
    bytes: &[u8],
    limits: &GpuLimits,
    mut emit: impl FnMut(GpuCommand),
) -> Result<GpuTurnUsage, GpuError> {
    if bytes.len() > limits.max_cmd_bytes {
        return Err(GpuError::QuotaExceeded);
    }
    validate_gpu_batch(bytes)?;
    let mut pos = GPU_BATCH_HEADER;
    let GpuTurnUsage {
        mut draw_calls,
        mut total_vertices,
        mut compute_dispatches,
        mut total_workgroups,
    } = usage;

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
            6 | 7 => {
                let a = read_u32_le(bytes, &mut pos)?;
                let b = read_u32_le(bytes, &mut pos)?;
                let (count, first) = (a & 0xffffff, b & 0xffffff);
                let (instance_count, first_instance) = (a >> 24, b >> 24);
                if count == 0 || instance_count == 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                if first_instance
                    .checked_add(instance_count)
                    .is_none_or(|end| end > 256)
                {
                    return Err(GpuError::QuotaExceeded);
                }
                let work = count
                    .checked_mul(instance_count)
                    .ok_or(GpuError::QuotaExceeded)?;
                total_vertices = total_vertices
                    .checked_add(work)
                    .ok_or(GpuError::QuotaExceeded)?;
                draw_calls = draw_calls.checked_add(1).ok_or(GpuError::QuotaExceeded)?;
                if draw_calls > limits.max_draw_calls_per_frame
                    || total_vertices > limits.max_vertices_per_frame
                {
                    return Err(GpuError::QuotaExceeded);
                }
                if tag == 6 {
                    GpuCommand::Draw {
                        vertex_count: count,
                        first_vertex: first,
                        instance_count,
                        first_instance,
                    }
                } else {
                    GpuCommand::DrawIndexed {
                        index_count: count,
                        first_index: first,
                        instance_count,
                        first_instance,
                    }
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
            9 => {
                let color = read_u32_le(bytes, &mut pos)?;
                if color == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                let depth = read_u32_le(bytes, &mut pos)?;
                let clear_r = read_unit_f32_le(bytes, &mut pos)?;
                let clear_g = read_unit_f32_le(bytes, &mut pos)?;
                let clear_b = read_unit_f32_le(bytes, &mut pos)?;
                let clear_a = read_unit_f32_le(bytes, &mut pos)?;
                GpuCommand::BeginRenderPassOffscreen {
                    color: GpuHandle(color),
                    depth: GpuHandle(depth),
                    clear_r,
                    clear_g,
                    clear_b,
                    clear_a,
                }
            }
            10 => GpuCommand::EndRenderPass,
            11 => {
                let x = read_finite_f32_le(bytes, &mut pos)?;
                let y = read_finite_f32_le(bytes, &mut pos)?;
                let width = read_finite_f32_le(bytes, &mut pos)?;
                let height = read_finite_f32_le(bytes, &mut pos)?;
                let min_depth = read_unit_f32_le(bytes, &mut pos)?;
                let max_depth = read_unit_f32_le(bytes, &mut pos)?;
                let max_dim = GPU_MAX_TEXTURE_DIMENSION as f32;
                if x < 0.0
                    || y < 0.0
                    || width <= 0.0
                    || height <= 0.0
                    || min_depth > max_depth
                    || x + width > max_dim
                    || y + height > max_dim
                {
                    return Err(GpuError::MalformedCommandStream);
                }
                GpuCommand::SetViewport {
                    x,
                    y,
                    width,
                    height,
                    min_depth,
                    max_depth,
                }
            }
            12 => {
                let group = read_u32_le(bytes, &mut pos)?;
                let raw = read_u32_le(bytes, &mut pos)?;
                if group as usize >= GPU_MAX_BIND_GROUPS_PER_PIPELINE {
                    return Err(GpuError::MalformedCommandStream);
                }
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetBindGroup {
                    group,
                    bind_group: GpuHandle(raw),
                }
            }
            13 => GpuCommand::BeginComputePass,
            14 => {
                let raw = read_u32_le(bytes, &mut pos)?;
                if raw == 0 {
                    return Err(GpuError::InvalidHandle);
                }
                GpuCommand::SetComputePipeline(GpuHandle(raw))
            }
            15 => {
                let x = read_u32_le(bytes, &mut pos)?;
                let y = read_u32_le(bytes, &mut pos)?;
                let z = read_u32_le(bytes, &mut pos)?;
                if x == 0 || y == 0 || z == 0 {
                    return Err(GpuError::MalformedCommandStream);
                }
                if x > limits.max_workgroups_per_dim
                    || y > limits.max_workgroups_per_dim
                    || z > limits.max_workgroups_per_dim
                {
                    return Err(GpuError::QuotaExceeded);
                }
                let groups = (x as u64)
                    .checked_mul(y as u64)
                    .and_then(|v| v.checked_mul(z as u64))
                    .ok_or(GpuError::QuotaExceeded)?;
                compute_dispatches = compute_dispatches
                    .checked_add(1)
                    .ok_or(GpuError::QuotaExceeded)?;
                total_workgroups = total_workgroups
                    .checked_add(groups)
                    .ok_or(GpuError::QuotaExceeded)?;
                if compute_dispatches > limits.max_compute_dispatches_per_frame
                    || total_workgroups > limits.max_total_workgroups_per_frame
                {
                    return Err(GpuError::QuotaExceeded);
                }
                GpuCommand::DispatchWorkgroups { x, y, z }
            }
            16 => GpuCommand::EndComputePass,
            _ => return Err(GpuError::MalformedCommandStream),
        };
        emit(cmd);
    }
    Ok(GpuTurnUsage {
        draw_calls,
        total_vertices,
        compute_dispatches,
        total_workgroups,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWindowHandle {
    Wayland { display: usize, surface: usize },
    X11 { display: usize, window: u64 },
}

/// Perfil portable de apertura. Los números son informativos, nunca autorizan
/// una operación. La sesión y las cuotas vigentes se comprueban en el proveedor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuProfile {
    pub features: u32,
    pub buffer_bytes: u32,
    pub command_bytes: u32,
    pub draws: u32,
    pub vertices: u32,
}

impl GpuProfile {
    pub const RENDER: u32 = 1;
    pub const VIDEO: u32 = 2;
    pub const BYTES: usize = 20;

    pub fn from_limits(l: GpuLimits) -> Self {
        // El perfil se limita a las operaciones de renderizado comunes a los
        // tres niveles de dispositivo solicitados por el proveedor.
        let ceiling = GpuLimits::heavy_app_profile();
        Self {
            features: Self::RENDER,
            buffer_bytes: l.max_buffer_bytes.min(ceiling.max_buffer_bytes) as u32,
            command_bytes: l.max_cmd_bytes.min(GPU_MAX_CMD_BYTES) as u32,
            draws: l
                .max_draw_calls_per_frame
                .min(ceiling.max_draw_calls_per_frame) as u32,
            vertices: l.max_vertices_per_frame.min(ceiling.max_vertices_per_frame),
        }
    }

    pub fn negotiate(
        mut self,
        required: u32,
        optional: u32,
        min_buffer: u32,
    ) -> Result<Self, GpuError> {
        if self.features == 0 || required & !self.features != 0 || min_buffer > self.buffer_bytes {
            return Err(GpuError::Unavailable);
        }
        self.features &= required | optional;
        Ok(self)
    }

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        for (slot, n) in bytes.chunks_exact_mut(4).zip([
            self.features,
            self.buffer_bytes,
            self.command_bytes,
            self.draws,
            self.vertices,
        ]) {
            slot.copy_from_slice(&n.to_le_bytes());
        }
        bytes
    }
}

/// Límites de lectura asíncrona acotada de buffers `Storage` (GQ08).
pub const GPU_MAX_ASYNC_READS_PER_SESSION: usize = 8;
pub const GPU_MAX_ASYNC_READS_GLOBAL: usize = 32;
pub const GPU_MAX_ASYNC_READ_BYTES_PER_SESSION: usize = GPU_MAX_READBACK_BYTES;
pub const GPU_MAX_ASYNC_READ_BYTES_GLOBAL: usize = 16 * 1024 * 1024;
/// Tope de tickets terminales retenidos sin consultar por sesión (GQ07).
pub const GPU_MAX_RETAINED_TICKETS_PER_SESSION: usize = 64;

/// Identidad opaca y monotónica de un envío GPU rastreado (GQ07).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuTicket(pub u64);

/// Estado de finalización observable de un envío rastreado (GQ07).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCompletionStatus {
    Pending = 0,
    Completed = 1,
    Failed = 2,
    Cancelled = 3,
}

impl GpuCompletionStatus {
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Pending),
            1 => Some(Self::Completed),
            2 => Some(Self::Failed),
            3 => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

/// Identidad opaca y monotónica de una lectura asíncrona de `Storage` (GQ08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuReadId(pub u64);

/// Estado de consulta no bloqueante de una lectura asíncrona de `Storage` (GQ08).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuReadStatus {
    Pending = 0,
    Ready = 1,
    Failed = 2,
}

impl GpuReadStatus {
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Pending),
            1 => Some(Self::Ready),
            2 => Some(Self::Failed),
            _ => None,
        }
    }
}

/// Límites numéricos saneados del dispositivo GPU (sin identificadores físicos ni VRAM libre ajena).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuDeviceCaps {
    pub max_buffer_size: u64,
    pub max_uniform_buffer_binding_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_texture_dimension_2d: u32,
    pub max_bind_groups: u32,
}

impl GpuDeviceCaps {
    pub const BYTES: usize = 32;

    /// Suelo conservador antes de abrir el dispositivo Vulkan.
    pub const fn conservative_baseline() -> Self {
        Self {
            max_buffer_size: 256 * 1024 * 1024,
            max_uniform_buffer_binding_size: 16 * 1024,
            max_storage_buffer_binding_size: 128 * 1024 * 1024,
            max_texture_dimension_2d: GPU_MAX_TEXTURE_DIMENSION,
            max_bind_groups: 4,
        }
    }

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut out = [0u8; Self::BYTES];
        out[0..8].copy_from_slice(&self.max_buffer_size.to_le_bytes());
        out[8..16].copy_from_slice(&self.max_uniform_buffer_binding_size.to_le_bytes());
        out[16..24].copy_from_slice(&self.max_storage_buffer_binding_size.to_le_bytes());
        out[24..28].copy_from_slice(&self.max_texture_dimension_2d.to_le_bytes());
        out[28..32].copy_from_slice(&self.max_bind_groups.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        Some(Self {
            max_buffer_size: u64::from_le_bytes(bytes[0..8].try_into().ok()?),
            max_uniform_buffer_binding_size: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
            max_storage_buffer_binding_size: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            max_texture_dimension_2d: u32::from_le_bytes(bytes[24..28].try_into().ok()?),
            max_bind_groups: u32::from_le_bytes(bytes[28..32].try_into().ok()?),
        })
    }
}

/// Capacidades efectivas por sesión (GQ06): intersección de operación, dispositivo, perfil y permiso.
/// No expone `vendor_id`, `device_id`, índice de adaptador, driver ni memoria libre de terceros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuEffectiveCaps {
    pub operations: u32,
    pub texture_sample_formats: u32,
    pub texture_write_formats: u32,
    pub render_target_color_formats: u32,
    pub render_target_depth_formats: u32,
    pub max_buffer_bytes: u64,
    pub max_uniform_bind_bytes: u64,
    pub max_storage_bind_bytes: u64,
    pub max_texture_dimension: u32,
    pub max_bind_groups_per_pipeline: u32,
    pub max_bind_group_entries: u32,
    pub max_bind_groups_per_session: u32,
    pub max_buffers_per_session: u32,
    pub max_shaders_per_session: u32,
    pub max_pipelines_per_session: u32,
    pub max_shader_bytes: u32,
    pub max_cmd_bytes: u32,
    pub max_draw_calls_per_turn: u32,
    pub max_vertices_per_turn: u32,
    pub max_compute_dispatches_per_turn: u32,
    pub max_workgroups_per_dim: u32,
    pub max_total_workgroups_per_turn: u64,
    pub max_readback_bytes: u32,
    pub max_file_upload_bytes: u32,
    pub max_session_vram_bytes: u64,
    pub max_inflight_per_session: u32,
    pub max_async_reads_per_session: u32,
    pub revision: u64,
}

impl GpuEffectiveCaps {
    pub const OP_RENDER: u32 = 1 << 0;
    pub const OP_COMPUTE: u32 = 1 << 1;
    pub const OP_STORAGE: u32 = 1 << 2;
    pub const OP_READBACK: u32 = 1 << 3;
    pub const OP_VIDEO: u32 = 1 << 4;
    pub const OP_FILE_UPLOAD: u32 = 1 << 5;
    pub const OP_ASYNC_COMPLETION: u32 = 1 << 6;
    pub const OP_ASYNC_READ: u32 = 1 << 7;
    pub const OP_TEXTURE_REGION: u32 = 1 << 8;
    pub const OP_BUFFER_COPY: u32 = 1 << 9;
    pub const OP_TEXTURE_COPY: u32 = 1 << 10;
    pub const OP_TEXTURE_EXPORT: u32 = 1 << 11;

    pub const FMT_RGBA8_UNORM: u32 = 1 << 0;
    pub const FMT_R8_UNORM: u32 = 1 << 1;
    pub const FMT_DEPTH32_FLOAT: u32 = 1 << 2;

    pub const BYTES: usize = 136;

    pub const fn unavailable(revision: u64) -> Self {
        Self {
            operations: 0,
            texture_sample_formats: 0,
            texture_write_formats: 0,
            render_target_color_formats: 0,
            render_target_depth_formats: 0,
            max_buffer_bytes: 0,
            max_uniform_bind_bytes: 0,
            max_storage_bind_bytes: 0,
            max_texture_dimension: 0,
            max_bind_groups_per_pipeline: 0,
            max_bind_group_entries: 0,
            max_bind_groups_per_session: 0,
            max_buffers_per_session: 0,
            max_shaders_per_session: 0,
            max_pipelines_per_session: 0,
            max_shader_bytes: 0,
            max_cmd_bytes: 0,
            max_draw_calls_per_turn: 0,
            max_vertices_per_turn: 0,
            max_compute_dispatches_per_turn: 0,
            max_workgroups_per_dim: 0,
            max_total_workgroups_per_turn: 0,
            max_readback_bytes: 0,
            max_file_upload_bytes: 0,
            max_session_vram_bytes: 0,
            max_inflight_per_session: 0,
            max_async_reads_per_session: 0,
            revision,
        }
    }

    pub fn from_limits_and_device(
        limits: GpuLimits,
        budget: GpuExecutionBudget,
        device: GpuDeviceCaps,
        revision: u64,
    ) -> Self {
        let max_buffer_bytes = (limits.max_buffer_bytes as u64).min(device.max_buffer_size);
        let max_uniform_bind_bytes = max_buffer_bytes.min(device.max_uniform_buffer_binding_size);
        let max_storage_bind_bytes = max_buffer_bytes.min(device.max_storage_buffer_binding_size);
        let max_texture_dimension = GPU_MAX_TEXTURE_DIMENSION.min(device.max_texture_dimension_2d);
        let max_bind_groups_per_pipeline =
            (GPU_MAX_BIND_GROUPS_PER_PIPELINE as u32).min(device.max_bind_groups);
        let max_readback_bytes = (GPU_MAX_READBACK_BYTES as u64).min(max_buffer_bytes) as u32;
        Self {
            operations: Self::OP_RENDER
                | Self::OP_COMPUTE
                | Self::OP_STORAGE
                | Self::OP_READBACK
                | Self::OP_ASYNC_COMPLETION
                | Self::OP_ASYNC_READ
                | Self::OP_TEXTURE_REGION
                | Self::OP_BUFFER_COPY
                | Self::OP_TEXTURE_COPY
                | Self::OP_TEXTURE_EXPORT,
            texture_sample_formats: Self::FMT_RGBA8_UNORM | Self::FMT_R8_UNORM,
            texture_write_formats: Self::FMT_RGBA8_UNORM | Self::FMT_R8_UNORM,
            render_target_color_formats: Self::FMT_RGBA8_UNORM | Self::FMT_R8_UNORM,
            render_target_depth_formats: Self::FMT_DEPTH32_FLOAT,
            max_buffer_bytes,
            max_uniform_bind_bytes,
            max_storage_bind_bytes,
            max_texture_dimension,
            max_bind_groups_per_pipeline,
            max_bind_group_entries: GPU_MAX_BIND_GROUP_ENTRIES as u32,
            max_bind_groups_per_session: limits.max_buffers_per_session as u32,
            max_buffers_per_session: limits.max_buffers_per_session as u32,
            max_shaders_per_session: limits.max_shaders_per_session as u32,
            max_pipelines_per_session: limits.max_pipelines_per_session as u32,
            max_shader_bytes: limits.max_shader_bytes as u32,
            max_cmd_bytes: limits.max_cmd_bytes as u32,
            max_draw_calls_per_turn: limits.max_draw_calls_per_frame as u32,
            max_vertices_per_turn: limits.max_vertices_per_frame,
            max_compute_dispatches_per_turn: limits.max_compute_dispatches_per_frame as u32,
            max_workgroups_per_dim: limits.max_workgroups_per_dim,
            max_total_workgroups_per_turn: limits.max_total_workgroups_per_frame,
            max_readback_bytes,
            max_file_upload_bytes: 0,
            max_session_vram_bytes: limits.max_session_vram_bytes as u64,
            max_inflight_per_session: budget.max_inflight_per_session as u32,
            max_async_reads_per_session: GPU_MAX_ASYNC_READS_PER_SESSION as u32,
            revision,
        }
    }

    pub fn encode(self) -> [u8; Self::BYTES] {
        let mut b = [0u8; Self::BYTES];
        let mut p = 0;
        macro_rules! put_u32 {
            ($v:expr) => {
                b[p..p + 4].copy_from_slice(&($v).to_le_bytes());
                p += 4;
            };
        }
        macro_rules! put_u64 {
            ($v:expr) => {
                b[p..p + 8].copy_from_slice(&($v).to_le_bytes());
                p += 8;
            };
        }
        put_u32!(self.operations);
        put_u32!(self.texture_sample_formats);
        put_u32!(self.texture_write_formats);
        put_u32!(self.render_target_color_formats);
        put_u32!(self.render_target_depth_formats);
        put_u64!(self.max_buffer_bytes);
        put_u64!(self.max_uniform_bind_bytes);
        put_u64!(self.max_storage_bind_bytes);
        put_u32!(self.max_texture_dimension);
        put_u32!(self.max_bind_groups_per_pipeline);
        put_u32!(self.max_bind_group_entries);
        put_u32!(self.max_bind_groups_per_session);
        put_u32!(self.max_buffers_per_session);
        put_u32!(self.max_shaders_per_session);
        put_u32!(self.max_pipelines_per_session);
        put_u32!(self.max_shader_bytes);
        put_u32!(self.max_cmd_bytes);
        put_u32!(self.max_draw_calls_per_turn);
        put_u32!(self.max_vertices_per_turn);
        put_u32!(self.max_compute_dispatches_per_turn);
        put_u32!(self.max_workgroups_per_dim);
        put_u64!(self.max_total_workgroups_per_turn);
        put_u32!(self.max_readback_bytes);
        put_u32!(self.max_file_upload_bytes);
        put_u64!(self.max_session_vram_bytes);
        put_u32!(self.max_inflight_per_session);
        put_u32!(self.max_async_reads_per_session);
        put_u64!(self.revision);
        debug_assert_eq!(p, Self::BYTES);
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() != Self::BYTES {
            return None;
        }
        let mut p = 0;
        macro_rules! get_u32 {
            () => {{
                let v = u32::from_le_bytes(b[p..p + 4].try_into().ok()?);
                p += 4;
                v
            }};
        }
        macro_rules! get_u64 {
            () => {{
                let v = u64::from_le_bytes(b[p..p + 8].try_into().ok()?);
                p += 8;
                v
            }};
        }
        let out = Self {
            operations: get_u32!(),
            texture_sample_formats: get_u32!(),
            texture_write_formats: get_u32!(),
            render_target_color_formats: get_u32!(),
            render_target_depth_formats: get_u32!(),
            max_buffer_bytes: get_u64!(),
            max_uniform_bind_bytes: get_u64!(),
            max_storage_bind_bytes: get_u64!(),
            max_texture_dimension: get_u32!(),
            max_bind_groups_per_pipeline: get_u32!(),
            max_bind_group_entries: get_u32!(),
            max_bind_groups_per_session: get_u32!(),
            max_buffers_per_session: get_u32!(),
            max_shaders_per_session: get_u32!(),
            max_pipelines_per_session: get_u32!(),
            max_shader_bytes: get_u32!(),
            max_cmd_bytes: get_u32!(),
            max_draw_calls_per_turn: get_u32!(),
            max_vertices_per_turn: get_u32!(),
            max_compute_dispatches_per_turn: get_u32!(),
            max_workgroups_per_dim: get_u32!(),
            max_total_workgroups_per_turn: get_u64!(),
            max_readback_bytes: get_u32!(),
            max_file_upload_bytes: get_u32!(),
            max_session_vram_bytes: get_u64!(),
            max_inflight_per_session: get_u32!(),
            max_async_reads_per_session: get_u32!(),
            revision: get_u64!(),
        };
        debug_assert_eq!(p, Self::BYTES);
        Some(out)
    }
}

pub trait GpuBridge {
    fn profile(&self, _session: SessionId) -> GpuProfile {
        GpuProfile::default()
    }

    /// Instantánea de capacidades efectivas por sesión (GQ06).
    fn effective_caps(&self, _session: SessionId) -> GpuEffectiveCaps {
        GpuEffectiveCaps::unavailable(0)
    }

    /// Actualiza límites del dispositivo si procede y devuelve las capacidades efectivas (GQ06).
    fn refresh_effective_caps(&mut self, session: SessionId) -> GpuEffectiveCaps {
        self.effective_caps(session)
    }

    /// Envía comandos devolviendo un ticket opaco para consulta no bloqueante (GQ07).
    fn submit_commands_tracked(
        &mut self,
        session: SessionId,
        cmd_bytes: &[u8],
    ) -> Result<GpuTicket, GpuError> {
        self.submit_commands(session, cmd_bytes)?;
        Ok(GpuTicket(0))
    }

    /// Consulta sin bloquear el estado de un envío rastreado (GQ07).
    fn poll_ticket(
        &mut self,
        _session: SessionId,
        _ticket: GpuTicket,
    ) -> Result<GpuCompletionStatus, GpuError> {
        Err(GpuError::Unavailable)
    }

    /// Inicia una lectura asíncrona de un rango de `Storage` sin retener memoria del guest (GQ08).
    fn read_buffer_start(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _offset: usize,
        _len: usize,
    ) -> Result<GpuReadId, GpuError> {
        Err(GpuError::Unavailable)
    }

    /// Inicia una lectura asíncrona de una región rectangular de textura de color propia (GQ12).
    /// Reutiliza `read_buffer_poll`, `read_buffer_take` (sin relleno interno) y `read_buffer_cancel`.
    fn read_texture_start(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _region: GpuTextureRegion,
    ) -> Result<GpuReadId, GpuError> {
        Err(GpuError::Unavailable)
    }

    /// Consulta sin bloquear el estado de una lectura asíncrona (GQ08).
    fn read_buffer_poll(
        &mut self,
        _session: SessionId,
        _read_id: GpuReadId,
    ) -> Result<GpuReadStatus, GpuError> {
        Err(GpuError::Unavailable)
    }

    /// Recoge exactamente los bytes comprometidos si el destino admite `max_len` (GQ08).
    fn read_buffer_take(
        &mut self,
        _session: SessionId,
        _read_id: GpuReadId,
        _max_len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        Err(GpuError::Unavailable)
    }

    /// Cancela una lectura asíncrona y libera su reserva temporal (GQ08).
    fn read_buffer_cancel(
        &mut self,
        _session: SessionId,
        _read_id: GpuReadId,
    ) -> Result<(), GpuError> {
        Err(GpuError::Unavailable)
    }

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
    /// Sustituye una región rectangular `(x, y, width, height)` de una textura de color propia (GQ09).
    fn write_texture_region(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _region: GpuTextureRegion,
        _bytes_per_row: u32,
        _data: &[u8],
    ) -> Result<(), GpuError> {
        Err(GpuError::Unavailable)
    }
    /// Copia un rango alineado a 4 bytes entre dos búferes propios sin pasar por memoria del guest (GQ10).
    fn copy_buffer(
        &mut self,
        _session: SessionId,
        _src: GpuHandle,
        _src_offset: usize,
        _dst: GpuHandle,
        _dst_offset: usize,
        _len: usize,
    ) -> Result<(), GpuError> {
        Err(GpuError::Unavailable)
    }
    /// Copia una región rectangular entre dos texturas compatibles propias sin descarga al guest (GQ11).
    fn copy_texture(
        &mut self,
        _session: SessionId,
        _src: GpuHandle,
        _dst: GpuHandle,
        _copy: GpuTextureCopy,
    ) -> Result<(), GpuError> {
        Err(GpuError::Unavailable)
    }
    /// Enlaza una textura RGBA8 o tres planos R8 en orden Y, U, V de la misma sesión.
    fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError>;
    /// Crea un render target offscreen (`RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_DST`).
    fn create_render_target(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError>;
    /// Crea un bind group flexible con buffers uniform/storage, texturas y sampler lineal.
    fn create_bind_group(
        &mut self,
        session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError>;
    /// Crea una pipeline gráfica con 0..=2 layouts derivados de bind groups de la misma sesión.
    fn create_bind_group_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError>;
    /// Crea una pipeline de cómputo validada por Naga con 0..=2 layouts derivados de bind groups.
    fn create_compute_pipeline(
        &mut self,
        session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError>;
    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError>;
    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError>;
    fn submit_commands(&mut self, session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError>;
    /// Lee un rango acotado y alineado a 4 bytes de un buffer `Storage` de la propia sesión (CMP01).
    fn read_buffer(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _offset: usize,
        _len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        Err(GpuError::Unavailable)
    }
    /// Sube un rango alineado a 4 bytes desde un `FileHandle` directamente a un buffer GPU (CMP02).
    fn upload_from_file(
        &mut self,
        _session: SessionId,
        _file: crate::FileHandle,
        _file_offset: u64,
        _gpu_buffer: GpuHandle,
        _gpu_offset: usize,
        _len: usize,
    ) -> Result<(), GpuFileUploadError> {
        Err(GpuFileUploadError::Gpu(GpuError::Unavailable))
    }
    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError>;
}
