use super::GpuError;
use super::commands::scan_gpu_batch;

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

/// Parámetros del techo dinámico de VRAM para el perfil GPU Compute (CMP04).
pub const GPU_COMPUTE_VRAM_BUDGET_PERCENT: u64 = 85;
pub const GPU_COMPUTE_MIN_SESSION_VRAM_BYTES: usize = 512 * 1024 * 1024;
#[cfg(target_pointer_width = "64")]
pub const GPU_COMPUTE_ABSOLUTE_MAX_SESSION_VRAM_BYTES: usize = 64 * 1024 * 1024 * 1024;
#[cfg(not(target_pointer_width = "64"))]
pub const GPU_COMPUTE_ABSOLUTE_MAX_SESSION_VRAM_BYTES: usize = 1024 * 1024 * 1024;
#[cfg(target_pointer_width = "64")]
pub const GPU_COMPUTE_ABSOLUTE_MAX_TOTAL_VRAM_BYTES: usize = 96 * 1024 * 1024 * 1024;
#[cfg(not(target_pointer_width = "64"))]
pub const GPU_COMPUTE_ABSOLUTE_MAX_TOTAL_VRAM_BYTES: usize = 2 * 1024 * 1024 * 1024;

/// Límites de subida directa `FileHandle -> GPU buffer` por bloques (CMP02).
pub const GPU_MAX_FILE_UPLOAD_BYTES: usize = 16 * 1024 * 1024;
pub const GPU_FILE_UPLOAD_CHUNK_BYTES: usize = 1024 * 1024;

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

    /// Calcula el perfil GPU Compute a partir de la VRAM física detectada (CMP04).
    /// Reserva ~15 % para escritorio/compositor y usa `compute_profile()` como fallback si es 0.
    pub fn compute_profile_for_vram(physical_vram_bytes: u64) -> Self {
        if physical_vram_bytes == 0 {
            return Self::compute_profile();
        }
        let raw_budget =
            ((u128::from(physical_vram_bytes) * u128::from(GPU_COMPUTE_VRAM_BUDGET_PERCENT)) / 100)
                .min(u128::from(usize::MAX as u64)) as usize;
        let max_session_vram_bytes = raw_budget.clamp(
            GPU_COMPUTE_MIN_SESSION_VRAM_BYTES,
            GPU_COMPUTE_ABSOLUTE_MAX_SESSION_VRAM_BYTES,
        );
        let raw_total = physical_vram_bytes.min(usize::MAX as u64) as usize;
        let max_total_vram_bytes = raw_total
            .max(max_session_vram_bytes)
            .min(GPU_COMPUTE_ABSOLUTE_MAX_TOTAL_VRAM_BYTES)
            .max(max_session_vram_bytes);
        let gib = 1024 * 1024 * 1024usize;
        let max_buffers_per_session = if max_session_vram_bytes > 32 * gib {
            2048
        } else if max_session_vram_bytes > 16 * gib {
            1024
        } else {
            512
        };
        Self {
            max_buffer_bytes: GPU_COMPUTE_MAX_BUFFER_BYTES.min(max_session_vram_bytes),
            max_session_vram_bytes,
            max_total_vram_bytes,
            max_buffers_per_session,
            ..Self::compute_profile()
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

/// Trabajo aceptado durante un turno del host, independiente de la cola en vuelo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuTurnUsage {
    pub(super) draw_calls: usize,
    pub(super) total_vertices: u32,
    pub(super) compute_dispatches: usize,
    pub(super) total_workgroups: u64,
}

impl GpuTurnUsage {
    /// Solo confirmar el saldo devuelto si el proveedor acepta el lote.
    pub fn after_batch(self, bytes: &[u8], limits: &GpuLimits) -> Result<Self, GpuError> {
        scan_gpu_batch(self, bytes, limits, |_| {})
    }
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
