use super::limits::{
    GPU_MAX_BIND_GROUPS_PER_PIPELINE, GPU_MAX_TEXTURE_DIMENSION, GpuLimits, GpuTurnUsage,
};
use super::{GpuError, GpuHandle, GpuTextureDesc, GpuTextureFormat};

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

pub(super) fn scan_gpu_batch(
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
