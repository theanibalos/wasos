//! Hostcalls consolidados `gpu_*` y `media_ctrl` de `wasos_v1`.

use super::super::{AbiHostState, guest_read_vec, guest_write_slice};
use super::{map_gpu_err, map_media_err};
use wasmtime::{Caller, Linker};
use wasos_abi::{ABI_V1_MODULE, AbiStatus, GpuCreateKind, MediaCtrlOp};
use wasos_protocol::{
    AbiError, GPU_MAX_BIND_GROUP_ENTRIES, GPU_MAX_BIND_GROUPS_PER_PIPELINE,
    GPU_MAX_COMPUTE_ENTRY_BYTES, GPU_PIPELINE_FLAG_ALPHA_BLEND, GPU_PIPELINE_FLAG_CULL_BACK,
    GPU_PIPELINE_FLAG_DEPTH_TEST, GPU_PIPELINE_FLAG_LINE_LIST, GPU_PIPELINE_FLAGS_MASK,
    GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage, GpuHandle, GpuPipelineDesc,
    GpuTextureCopy, GpuTextureDesc, GpuTextureFormat, GpuTextureRegion, GpuVertexLayout,
    MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES, MEDIA_ABI_VIDEO_PLANES_BYTES,
    MediaFrameLeaseId, MediaGeneration, MediaPollStatus,
};

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i64_le(bytes: &[u8], off: usize) -> Option<i64> {
    let slice = bytes.get(off..off + 8)?;
    Some(i64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn parse_pipeline_desc(shader_raw: u32, layout_raw: u32, flags: u32) -> Option<GpuPipelineDesc> {
    if (flags & !GPU_PIPELINE_FLAGS_MASK) != 0 {
        return None;
    }
    Some(GpuPipelineDesc {
        shader: GpuHandle(shader_raw),
        vertex_layout: GpuVertexLayout::from_u32(layout_raw)?,
        depth_test: flags & GPU_PIPELINE_FLAG_DEPTH_TEST != 0,
        cull_back: flags & GPU_PIPELINE_FLAG_CULL_BACK != 0,
        alpha_blend: flags & GPU_PIPELINE_FLAG_ALPHA_BLEND != 0,
        line_list: flags & GPU_PIPELINE_FLAG_LINE_LIST != 0,
    })
}

fn parse_bind_group_entries(desc: &[u8]) -> Option<Vec<GpuBindGroupEntry>> {
    if desc.len() < 4 {
        return None;
    }
    let count = read_u32_le(desc, 0)? as usize;
    if count == 0 || count > GPU_MAX_BIND_GROUP_ENTRIES {
        return None;
    }
    const ENTRY_BYTES: usize = 20;
    if desc.len() != 4 + count * ENTRY_BYTES {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 4 + i * ENTRY_BYTES;
        let binding = read_u32_le(desc, base)?;
        let kind_raw = read_u32_le(desc, base + 4)?;
        let handle_raw = read_u32_le(desc, base + 8)?;
        let kind = GpuBindEntryKind::from_u32(kind_raw)?;
        entries.push(GpuBindGroupEntry {
            binding,
            kind,
            handle: GpuHandle(handle_raw),
        });
    }
    Some(entries)
}

fn register_gpu_result(
    st: &mut AbiHostState,
    res: Result<GpuHandle, wasos_protocol::GpuError>,
    dep_planes: [GpuHandle; 3],
) -> i64 {
    match res {
        Ok(handle) => match st.v1_handles.insert_gpu(handle, dep_planes, false) {
            Ok(id) => id,
            Err(status) => {
                if let Some(bridge_ptr) = st.gpu_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    let _ = unsafe { (&mut *bridge_ptr).destroy_handle(st.session, handle) };
                }
                status.as_i32() as i64
            }
        },
        Err(err) => map_gpu_err(err).as_i32() as i64,
    }
}

/// Devuelve `true` cuando un lote GPU `0x82` ya validado contiene
/// únicamente pases de cómputo (`BeginComputePass ... EndComputePass`),
/// sin comandos de renderizado.
pub(crate) fn batch_is_compute_only(bytes: &[u8]) -> bool {
    let Some(body) = bytes.get(3..) else {
        return false;
    };
    if body.is_empty() {
        return false;
    }
    let mut pos = 0usize;
    let mut in_compute = false;
    let mut saw_compute = false;
    while pos < body.len() {
        let op = body[pos];
        pos += 1;
        match op {
            13 => {
                in_compute = true;
                saw_compute = true;
            }
            16 if in_compute => {
                in_compute = false;
            }
            14 if in_compute => {
                let Some(next) = pos.checked_add(4) else {
                    return false;
                };
                if next > body.len() {
                    return false;
                }
                pos = next;
            }
            12 if in_compute => {
                let Some(next) = pos.checked_add(8) else {
                    return false;
                };
                if next > body.len() {
                    return false;
                }
                pos = next;
            }
            15 if in_compute => {
                let Some(next) = pos.checked_add(12) else {
                    return false;
                };
                if next > body.len() {
                    return false;
                }
                pos = next;
            }
            _ => return false,
        }
    }
    saw_compute && !in_compute
}

pub(super) fn register(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gpu_caps",
            |mut caller: Caller<'_, AbiHostState>, out_ptr: i32, out_cap: i32| -> i32 {
                let Ok(cap) = usize::try_from(out_cap) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let session = caller.data().session;
                let caps = match caller.data().gpu_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    Some(ptr) => unsafe { (&mut *ptr).refresh_effective_caps(session) },
                    None => wasos_protocol::GpuEffectiveCaps::unavailable(0),
                };
                let encoded = caps.encode();
                if cap == 0 {
                    return encoded.len() as i32;
                }
                if cap < encoded.len() {
                    return AbiStatus::QuotaExceeded.as_i32();
                }
                if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                    return AbiStatus::MemoryFault.as_i32();
                }
                encoded.len() as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gpu_create",
            |mut caller: Caller<'_, AbiHostState>,
             kind_raw: i32,
             desc_ptr: i32,
             desc_len: i32|
             -> i64 {
                let Some(kind) = GpuCreateKind::from_i32(kind_raw) else {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                };
                let Ok(dlen) = usize::try_from(desc_len) else {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                };
                let Some(desc) = guest_read_vec(&mut caller, desc_ptr, dlen) else {
                    return AbiStatus::MemoryFault.as_i32() as i64;
                };
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return AbiStatus::Unavailable.as_i32() as i64;
                };
                let session = caller.data().session;
                match kind {
                    // [usage: u32, size: u32] = 8 bytes
                    GpuCreateKind::Buffer => {
                        if desc.len() != 8 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(usage_raw), Some(size)) =
                            (read_u32_le(&desc, 0), read_u32_le(&desc, 4))
                        else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let Some(usage) = GpuBufferUsage::from_u32(usage_raw) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe {
                            (&mut *bridge_ptr).create_buffer(session, usage, size as usize)
                        };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [width: u32, height: u32, format: u32] = 12 bytes
                    GpuCreateKind::Texture => {
                        if desc.len() != 12 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(width), Some(height), Some(fmt_raw)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let Some(format) = GpuTextureFormat::from_u32(fmt_raw) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let tex_desc = GpuTextureDesc {
                            width,
                            height,
                            format,
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe { (&mut *bridge_ptr).create_texture(session, tex_desc) };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [width: u32, height: u32, format: u32] = 12 bytes
                    GpuCreateKind::RenderTarget => {
                        if desc.len() != 12 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(width), Some(height), Some(fmt_raw)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let Some(format) = GpuTextureFormat::from_u32(fmt_raw) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let tex_desc = GpuTextureDesc {
                            width,
                            height,
                            format,
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res =
                            unsafe { (&mut *bridge_ptr).create_render_target(session, tex_desc) };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [count: u32, entries: count * 20B]
                    GpuCreateKind::BindGroup => {
                        let Some(entries) = parse_bind_group_entries(&desc) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res =
                            unsafe { (&mut *bridge_ptr).create_bind_group(session, &entries) };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // UTF-8 WGSL source
                    GpuCreateKind::Shader => {
                        let Ok(wgsl) = std::str::from_utf8(&desc) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe { (&mut *bridge_ptr).create_shader(session, wgsl) };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [shader: u32, layout: u32, flags: u32] = 12 bytes
                    GpuCreateKind::RenderPipeline => {
                        if desc.len() != 12 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(sh), Some(lay), Some(fl)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let Some(pdesc) = parse_pipeline_desc(sh, lay, fl) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe { (&mut *bridge_ptr).create_pipeline(session, pdesc) };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [shader: u32, layout: u32, flags: u32, count: u32, planes: count * u32]
                    GpuCreateKind::TexturePipeline => {
                        if desc.len() < 16 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(sh), Some(lay), Some(fl), Some(count)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                            read_u32_le(&desc, 12),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let count = count as usize;
                        if (count != 1 && count != 3) || desc.len() != 16 + count * 4 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let Some(pdesc) = parse_pipeline_desc(sh, lay, fl) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let mut planes = Vec::with_capacity(count);
                        let mut dep = [GpuHandle(0); 3];
                        for i in 0..count {
                            let Some(raw) = read_u32_le(&desc, 16 + i * 4) else {
                                return AbiStatus::InvalidArg.as_i32() as i64;
                            };
                            let h = GpuHandle(raw);
                            planes.push(h);
                            dep[i] = h;
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe {
                            (&mut *bridge_ptr).create_texture_pipeline(session, pdesc, &planes)
                        };
                        register_gpu_result(caller.data_mut(), res, dep)
                    }
                    // [shader: u32, layout: u32, flags: u32, count: u32, bind_groups: count * u32]
                    GpuCreateKind::BindGroupPipeline => {
                        if desc.len() < 16 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(sh), Some(lay), Some(fl), Some(count)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                            read_u32_le(&desc, 12),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let count = count as usize;
                        if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE || desc.len() != 16 + count * 4
                        {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let Some(pdesc) = parse_pipeline_desc(sh, lay, fl) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let mut bgs = Vec::with_capacity(count);
                        for i in 0..count {
                            let Some(raw) = read_u32_le(&desc, 16 + i * 4) else {
                                return AbiStatus::InvalidArg.as_i32() as i64;
                            };
                            bgs.push(GpuHandle(raw));
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe {
                            (&mut *bridge_ptr).create_bind_group_pipeline(session, pdesc, &bgs)
                        };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                    // [shader: u32, entry_len: u32, bg_count: u32, bgs: bg_count*u32, entry_utf8]
                    GpuCreateKind::ComputePipeline => {
                        if desc.len() < 12 {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let (Some(sh), Some(entry_len), Some(bg_count)) = (
                            read_u32_le(&desc, 0),
                            read_u32_le(&desc, 4),
                            read_u32_le(&desc, 8),
                        ) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        let entry_len = entry_len as usize;
                        let bg_count = bg_count as usize;
                        if entry_len == 0
                            || entry_len > GPU_MAX_COMPUTE_ENTRY_BYTES
                            || bg_count > GPU_MAX_BIND_GROUPS_PER_PIPELINE
                        {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let entry_start = 12 + bg_count * 4;
                        if desc.len() != entry_start + entry_len {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        }
                        let mut bgs = Vec::with_capacity(bg_count);
                        for i in 0..bg_count {
                            let Some(raw) = read_u32_le(&desc, 12 + i * 4) else {
                                return AbiStatus::InvalidArg.as_i32() as i64;
                            };
                            bgs.push(GpuHandle(raw));
                        }
                        let Ok(entry_point) = std::str::from_utf8(&desc[entry_start..]) else {
                            return AbiStatus::InvalidArg.as_i32() as i64;
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        let res = unsafe {
                            (&mut *bridge_ptr).create_compute_pipeline(
                                session,
                                GpuHandle(sh),
                                entry_point,
                                &bgs,
                            )
                        };
                        register_gpu_result(caller.data_mut(), res, [GpuHandle(0); 3])
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gpu_write",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i64,
             dst_offset: i64,
             data_ptr: i32,
             data_len: i32,
             meta_ptr: i32,
             meta_len: i32|
             -> i32 {
                let Some((gpu_handle, readonly)) = caller.data().v1_handles.get_gpu(handle) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if readonly {
                    return AbiStatus::PermissionDenied.as_i32();
                }
                let (Ok(dlen), Ok(mlen)) = (usize::try_from(data_len), usize::try_from(meta_len))
                else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(data) = guest_read_vec(&mut caller, data_ptr, dlen) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let meta = if mlen > 0 {
                    let Some(m) = guest_read_vec(&mut caller, meta_ptr, mlen) else {
                        return AbiStatus::MemoryFault.as_i32();
                    };
                    m
                } else {
                    Vec::new()
                };
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return AbiStatus::Unavailable.as_i32();
                };
                let session = caller.data().session;
                if meta.is_empty() {
                    let Ok(offset) = usize::try_from(dst_offset) else {
                        return AbiStatus::InvalidArg.as_i32();
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe {
                        (&mut *bridge_ptr).write_buffer(session, gpu_handle, offset, &data)
                    } {
                        Ok(()) => AbiStatus::Ok.as_i32(),
                        Err(e) => map_gpu_err(e).as_i32(),
                    }
                } else if meta.len() == 4 {
                    let Some(bytes_per_row) = read_u32_le(&meta, 0) else {
                        return AbiStatus::InvalidArg.as_i32();
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe {
                        (&mut *bridge_ptr).write_texture(session, gpu_handle, bytes_per_row, &data)
                    } {
                        Ok(()) => AbiStatus::Ok.as_i32(),
                        Err(e) => map_gpu_err(e).as_i32(),
                    }
                } else if meta.len() == 20 {
                    let (Some(x), Some(y), Some(width), Some(height), Some(bytes_per_row)) = (
                        read_u32_le(&meta, 0),
                        read_u32_le(&meta, 4),
                        read_u32_le(&meta, 8),
                        read_u32_le(&meta, 12),
                        read_u32_le(&meta, 16),
                    ) else {
                        return AbiStatus::InvalidArg.as_i32();
                    };
                    let region = GpuTextureRegion {
                        x,
                        y,
                        width,
                        height,
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe {
                        (&mut *bridge_ptr).write_texture_region(
                            session,
                            gpu_handle,
                            region,
                            bytes_per_row,
                            &data,
                        )
                    } {
                        Ok(()) => AbiStatus::Ok.as_i32(),
                        Err(e) => map_gpu_err(e).as_i32(),
                    }
                } else {
                    AbiStatus::InvalidArg.as_i32()
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gpu_copy",
            |mut caller: Caller<'_, AbiHostState>,
             src: i64,
             dst: i64,
             desc_ptr: i32,
             desc_len: i32|
             -> i32 {
                let Some((src_h, _)) = caller.data().v1_handles.get_gpu(src) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some((dst_h, dst_readonly)) = caller.data().v1_handles.get_gpu(dst) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if dst_readonly {
                    return AbiStatus::PermissionDenied.as_i32();
                }
                let Ok(dlen) = usize::try_from(desc_len) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(desc) = guest_read_vec(&mut caller, desc_ptr, dlen) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return AbiStatus::Unavailable.as_i32();
                };
                let session = caller.data().session;
                if desc.len() == 12 {
                    let (Some(src_off), Some(dst_off), Some(len)) = (
                        read_u32_le(&desc, 0),
                        read_u32_le(&desc, 4),
                        read_u32_le(&desc, 8),
                    ) else {
                        return AbiStatus::InvalidArg.as_i32();
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe {
                        (&mut *bridge_ptr).copy_buffer(
                            session,
                            src_h,
                            src_off as usize,
                            dst_h,
                            dst_off as usize,
                            len as usize,
                        )
                    } {
                        Ok(()) => AbiStatus::Ok.as_i32(),
                        Err(e) => map_gpu_err(e).as_i32(),
                    }
                } else if desc.len() == 24 {
                    let (Some(sx), Some(sy), Some(dx), Some(dy), Some(w), Some(h)) = (
                        read_u32_le(&desc, 0),
                        read_u32_le(&desc, 4),
                        read_u32_le(&desc, 8),
                        read_u32_le(&desc, 12),
                        read_u32_le(&desc, 16),
                        read_u32_le(&desc, 20),
                    ) else {
                        return AbiStatus::InvalidArg.as_i32();
                    };
                    let copy = GpuTextureCopy {
                        src_x: sx,
                        src_y: sy,
                        dst_x: dx,
                        dst_y: dy,
                        width: w,
                        height: h,
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe { (&mut *bridge_ptr).copy_texture(session, src_h, dst_h, copy) } {
                        Ok(()) => AbiStatus::Ok.as_i32(),
                        Err(e) => map_gpu_err(e).as_i32(),
                    }
                } else {
                    AbiStatus::InvalidArg.as_i32()
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gpu_submit",
            |mut caller: Caller<'_, AbiHostState>, cmd_ptr: i32, cmd_len: i32, flags: i32| -> i64 {
                if (flags & !1) != 0 {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                }
                let Ok(clen) = usize::try_from(cmd_len) else {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                };
                if clen == 0 {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                }
                if clen > wasos_protocol::GPU_MAX_CMD_BYTES {
                    return AbiStatus::QuotaExceeded.as_i32() as i64;
                }
                let Some(cmds) = guest_read_vec(&mut caller, cmd_ptr, clen) else {
                    return AbiStatus::MemoryFault.as_i32() as i64;
                };
                if cmds.first().copied() != Some(wasos_protocol::GPU_BATCH_VERSION) {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                }
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return AbiStatus::Unavailable.as_i32() as i64;
                };
                let session = caller.data().session;
                let tracked = (flags & 1) != 0;
                let ret = if tracked {
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe { (&mut *bridge_ptr).submit_commands_tracked(session, &cmds) } {
                        Ok(ticket) => ticket.0.min(i64::MAX as u64) as i64,
                        Err(e) => return map_gpu_err(e).as_i32() as i64,
                    }
                } else {
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                    match unsafe { (&mut *bridge_ptr).submit_commands(session, &cmds) } {
                        Ok(()) => 0,
                        Err(e) => return map_gpu_err(e).as_i32() as i64,
                    }
                };
                if !batch_is_compute_only(&cmds) {
                    caller.data_mut().gpu_submitted = true;
                }
                ret
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "media_ctrl",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i64,
             op_raw: i32,
             arg0: i64,
             out_ptr: i32,
             out_cap: i32|
             -> i32 {
                let Some(media_handle) = caller.data().v1_handles.get_media(handle) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(op) = MediaCtrlOp::from_i32(op_raw) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return AbiStatus::Unavailable.as_i32();
                };
                let session = caller.data().session;
                match op {
                    MediaCtrlOp::Info => {
                        let Ok(cap) = usize::try_from(out_cap) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        if cap < MEDIA_ABI_INFO_BYTES {
                            return AbiStatus::QuotaExceeded.as_i32();
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        let info = match unsafe { (&*bridge_ptr).info(session, media_handle) } {
                            Ok(i) => i,
                            Err(e) => return map_media_err(e).as_i32(),
                        };
                        let encoded = info.encode();
                        if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                            return AbiStatus::MemoryFault.as_i32();
                        }
                        encoded.len() as i32
                    }
                    MediaCtrlOp::SetPaused => {
                        if arg0 != 0 && arg0 != 1 {
                            return AbiStatus::InvalidArg.as_i32();
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        match unsafe {
                            (&mut *bridge_ptr).set_paused(session, media_handle, arg0 == 1)
                        } {
                            Ok(()) => AbiStatus::Ok.as_i32(),
                            Err(e) => map_media_err(e).as_i32(),
                        }
                    }
                    MediaCtrlOp::SetVolume => {
                        let Ok(vol) = u8::try_from(arg0) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        if vol > 100 {
                            return AbiStatus::InvalidArg.as_i32();
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        match unsafe { (&mut *bridge_ptr).set_volume(session, media_handle, vol) } {
                            Ok(()) => AbiStatus::Ok.as_i32(),
                            Err(e) => map_media_err(e).as_i32(),
                        }
                    }
                    MediaCtrlOp::VideoPlanes => {
                        let Ok(cap) = usize::try_from(out_cap) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        if cap < MEDIA_ABI_VIDEO_PLANES_BYTES {
                            return AbiStatus::QuotaExceeded.as_i32();
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        let opt =
                            match unsafe { (&mut *bridge_ptr).video_planes(session, media_handle) }
                            {
                                Ok(v) => v,
                                Err(e) => return map_media_err(e).as_i32(),
                            };
                        let Some(planes) = opt else {
                            return 0;
                        };
                        for plane_id in [planes.y_handle, planes.u_handle, planes.v_handle] {
                            let _ = caller.data_mut().v1_handles.insert_gpu(
                                GpuHandle(plane_id),
                                [GpuHandle(0); 3],
                                true,
                            );
                        }
                        let encoded = planes.encode();
                        if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                            return AbiStatus::MemoryFault.as_i32();
                        }
                        1
                    }
                    MediaCtrlOp::PollFrame => {
                        let Ok(cap) = usize::try_from(out_cap) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        if cap < MEDIA_ABI_FRAME_META_BYTES {
                            return AbiStatus::QuotaExceeded.as_i32();
                        }
                        let Some(mem_len) = super::super::guest_memory_len(&mut caller) else {
                            return AbiStatus::MemoryFault.as_i32();
                        };
                        let Ok(start) = usize::try_from(out_ptr) else {
                            return AbiStatus::MemoryFault.as_i32();
                        };
                        let Some(end) = start.checked_add(MEDIA_ABI_FRAME_META_BYTES) else {
                            return AbiStatus::MemoryFault.as_i32();
                        };
                        if end > mem_len {
                            return AbiStatus::MemoryFault.as_i32();
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        let meta =
                            match unsafe { (&mut *bridge_ptr).poll_frame(session, media_handle) } {
                                Ok(m) => m,
                                Err(e) => return map_media_err(e).as_i32(),
                            };
                        let encoded = meta.encode();
                        if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                            return AbiStatus::MemoryFault.as_i32();
                        }
                        match meta.status {
                            MediaPollStatus::Pending => 0,
                            MediaPollStatus::Ready => 1,
                            MediaPollStatus::Eof => 2,
                        }
                    }
                    MediaCtrlOp::ReleaseFrame => {
                        let Ok(gen_len) = usize::try_from(out_cap) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        if gen_len != 8 {
                            return AbiStatus::InvalidArg.as_i32();
                        }
                        let Some(gen_bytes) = guest_read_vec(&mut caller, out_ptr, 8) else {
                            return AbiStatus::MemoryFault.as_i32();
                        };
                        let Some(gen_raw) = read_i64_le(&gen_bytes, 0) else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        let (Ok(lease_u64), Ok(gen_u64)) =
                            (u64::try_from(arg0), u64::try_from(gen_raw))
                        else {
                            return AbiStatus::InvalidArg.as_i32();
                        };
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                        match unsafe {
                            (&mut *bridge_ptr).release_frame(
                                session,
                                media_handle,
                                MediaFrameLeaseId(lease_u64),
                                MediaGeneration(gen_u64),
                            )
                        } {
                            Ok(()) => AbiStatus::Ok.as_i32(),
                            Err(e) => map_media_err(e).as_i32(),
                        }
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
