use crate::kernel::SessionId;

use super::commands::{GpuBindGroupEntry, GpuBufferUsage, GpuPipelineDesc};
use super::limits::{
    GPU_MAX_BIND_GROUP_ENTRIES, GPU_MAX_BIND_GROUPS_PER_PIPELINE, GPU_MAX_READBACK_BYTES,
    GPU_MAX_TEXTURE_DIMENSION, GpuExecutionBudget, GpuLimits, GpuProfile,
};
use super::{
    GpuError, GpuFileUploadError, GpuHandle, GpuTextureCopy, GpuTextureDesc, GpuTextureFormat,
};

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
