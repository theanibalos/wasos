//! Hostcalls GPU de `wasos_v0`.

use super::{AbiHostState, guest_bytes, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, FileError, GPU_FILE_UPLOAD_CHUNK_BYTES, GPU_MAX_BIND_GROUP_ENTRIES,
    GPU_MAX_BIND_GROUPS_PER_PIPELINE, GPU_MAX_COMPUTE_ENTRY_BYTES, GPU_MAX_FILE_UPLOAD_BYTES,
    GPU_MAX_READBACK_BYTES, GPU_PIPELINE_FLAG_ALPHA_BLEND, GPU_PIPELINE_FLAG_CULL_BACK,
    GPU_PIPELINE_FLAG_DEPTH_TEST, GPU_PIPELINE_FLAG_LINE_LIST, GPU_PIPELINE_FLAGS_MASK,
    GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage, GpuError, GpuFileUploadError, GpuHandle,
    GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
};

fn gpu_pipeline_desc(shader: i32, layout: i32, flags: i32) -> Option<GpuPipelineDesc> {
    let flags = u32::try_from(flags).ok()?;
    if (flags & !GPU_PIPELINE_FLAGS_MASK) != 0 {
        return None;
    }
    Some(GpuPipelineDesc {
        shader: GpuHandle(u32::try_from(shader).ok()?),
        vertex_layout: GpuVertexLayout::from_u32(u32::try_from(layout).ok()?)?,
        depth_test: flags & GPU_PIPELINE_FLAG_DEPTH_TEST != 0,
        cull_back: flags & GPU_PIPELINE_FLAG_CULL_BACK != 0,
        alpha_blend: flags & GPU_PIPELINE_FLAG_ALPHA_BLEND != 0,
        line_list: flags & GPU_PIPELINE_FLAG_LINE_LIST != 0,
    })
}

fn record_gpu_handle(
    st: &mut AbiHostState,
    result: Result<GpuHandle, GpuError>,
    planes: &[GpuHandle],
) -> i32 {
    match result {
        Ok(handle) => {
            let mut bindings = [GpuHandle(0); 3];
            bindings[..planes.len()].copy_from_slice(planes);
            st.owned_gpu_handles.push((handle, bindings));
            i32::try_from(handle.0).unwrap_or(-1)
        }
        Err(err) => map_gpu_err_code(err),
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

fn map_gpu_err_code(err: GpuError) -> i32 {
    match err {
        GpuError::QuotaExceeded => -4,
        GpuError::ShaderInvalid | GpuError::MalformedCommandStream => -3,
        GpuError::PermissionDenied => -5,
        GpuError::DeviceUnavailable | GpuError::TimedOut => -12,
        _ => -1,
    }
}

pub(super) fn register_gpu_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_buffer",
            |mut caller: Caller<'_, AbiHostState>, usage_raw: i32, size_raw: i32| -> i32 {
                let (Ok(usage_u32), Ok(size)) =
                    (u32::try_from(usage_raw), usize::try_from(size_raw))
                else {
                    return -1;
                };
                let Some(usage) = GpuBufferUsage::from_u32(usage_u32) else {
                    return -1;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` garantiza que `gpu_bridge` apunta a un `&mut dyn GpuBridge` vivo durante esta llamada.
                let res = unsafe { (&mut *bridge_ptr).create_buffer(session, usage, size) };
                record_gpu_handle(caller.data_mut(), res, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_write_buffer",
            |mut caller: Caller<'_, AbiHostState>,
             handle_raw: i32,
             offset_raw: i32,
             ptr: i32,
             len: i32|
             -> i32 {
                let (Ok(handle_u32), Ok(offset), Ok(start), Ok(byte_len)) = (
                    u32::try_from(handle_raw),
                    usize::try_from(offset_raw),
                    usize::try_from(ptr),
                    usize::try_from(len),
                ) else {
                    return -2;
                };
                let Some(end) = start.checked_add(byte_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let bytes = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    // Memory excluye memoria compartida. Durante el préstamo
                    // síncrono el guest está suspendido y no puede mutar el lote.
                    slice
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe {
                    (&mut *bridge_ptr).write_buffer(session, GpuHandle(handle_u32), offset, &bytes)
                };
                match res {
                    Ok(()) => 0,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_buffer",
            |mut caller: Caller<'_, AbiHostState>,
             handle_raw: i32,
             offset_raw: i32,
             dst_ptr: i32,
             len: i32|
             -> i32 {
                let (Ok(handle_u32), Ok(offset), Ok(start), Ok(byte_len)) = (
                    u32::try_from(handle_raw),
                    usize::try_from(offset_raw),
                    usize::try_from(dst_ptr),
                    usize::try_from(len),
                ) else {
                    return -2;
                };
                if handle_u32 == 0
                    || byte_len == 0
                    || !offset.is_multiple_of(4)
                    || !byte_len.is_multiple_of(4)
                {
                    return -1;
                }
                if byte_len > GPU_MAX_READBACK_BYTES {
                    return -4;
                }
                let Some(end) = start.checked_add(byte_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data_size(&caller) {
                    return -2;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe {
                    (&mut *bridge_ptr).read_buffer(session, GpuHandle(handle_u32), offset, byte_len)
                };
                match res {
                    Ok(bytes) if bytes.len() == byte_len => {
                        let data = mem.data_mut(&mut caller);
                        if let Some(dst) = data.get_mut(start..end) {
                            dst.copy_from_slice(&bytes);
                            0
                        } else {
                            -2
                        }
                    }
                    Ok(_) => -1,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_upload_from_file",
            |mut caller: Caller<'_, AbiHostState>,
             file_token: i64,
             file_offset_raw: i64,
             gpu_buf_raw: i32,
             gpu_offset_raw: i32,
             len_raw: i32|
             -> i32 {
                if file_token <= 0 || file_offset_raw < 0 {
                    return -1;
                }
                let (Ok(gpu_buf), Ok(gpu_offset), Ok(byte_len)) = (
                    u32::try_from(gpu_buf_raw),
                    usize::try_from(gpu_offset_raw),
                    usize::try_from(len_raw),
                ) else {
                    return -1;
                };
                if gpu_buf == 0
                    || byte_len == 0
                    || !gpu_offset.is_multiple_of(4)
                    || !byte_len.is_multiple_of(4)
                {
                    return -1;
                }
                if byte_len > GPU_MAX_FILE_UPLOAD_BYTES {
                    return -4;
                }
                let file_offset = file_offset_raw as u64;
                let Ok(len_u64) = u64::try_from(byte_len) else {
                    return -1;
                };
                if file_offset
                    .checked_add(len_u64)
                    .and_then(|sum| i64::try_from(sum).ok())
                    .is_none()
                {
                    return -1;
                }
                let Some(gpu_end) = gpu_offset.checked_add(byte_len) else {
                    return -1;
                };
                let Some(&(_, file_handle, rights)) = caller
                    .data()
                    .owned_file_handles
                    .iter()
                    .find(|(t, _, _)| *t == file_token)
                else {
                    return -7;
                };
                if !rights.can_read() {
                    return -5;
                }
                let session = caller.data().session;
                let Some(gpu_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                let Some(fs_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válidos `gpu_bridge` y `fs_bridge` durante la llamada al host.
                let mut res = unsafe {
                    (&mut *gpu_ptr).upload_from_file(
                        session,
                        file_handle,
                        file_offset,
                        GpuHandle(gpu_buf),
                        gpu_offset,
                        byte_len,
                    )
                };
                if matches!(res, Err(GpuFileUploadError::Gpu(GpuError::Unavailable))) {
                    // Fallback en proceso (`AbiManager`): orquesta lectura FS y escritura GPU en bloques sin tocar memoria del guest.
                    res = (|| {
                        // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                        let _ = unsafe {
                            (&*fs_ptr).read_file_range(session, file_handle, file_offset, 0)
                        }
                        .map_err(GpuFileUploadError::File)?;
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        unsafe {
                            (&mut *gpu_ptr).write_buffer(session, GpuHandle(gpu_buf), gpu_end, &[])
                        }
                        .map_err(GpuFileUploadError::Gpu)?;
                        let mut done = 0usize;
                        while done < byte_len {
                            let chunk_len = (byte_len - done).min(GPU_FILE_UPLOAD_CHUNK_BYTES);
                            let chunk_off = file_offset
                                .checked_add(done as u64)
                                .ok_or(GpuFileUploadError::File(FileError::InvalidLimits))?;
                            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                            let bytes = unsafe {
                                (&*fs_ptr).read_file_range(
                                    session,
                                    file_handle,
                                    chunk_off,
                                    chunk_len,
                                )
                            }
                            .map_err(GpuFileUploadError::File)?;
                            if bytes.len() != chunk_len {
                                return Err(GpuFileUploadError::ShortRead);
                            }
                            // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                            unsafe {
                                (&mut *gpu_ptr).write_buffer(
                                    session,
                                    GpuHandle(gpu_buf),
                                    gpu_offset + done,
                                    &bytes,
                                )
                            }
                            .map_err(GpuFileUploadError::Gpu)?;
                            done += chunk_len;
                        }
                        Ok(())
                    })();
                }
                match res {
                    Ok(()) => 0,
                    Err(GpuFileUploadError::File(err)) => {
                        if err == FileError::Revoked {
                            caller
                                .data_mut()
                                .owned_file_handles
                                .retain(|(t, _, _)| *t != file_token);
                        }
                        super::fs::map_fs_err_code(err)
                    }
                    Err(GpuFileUploadError::Gpu(err)) => map_gpu_err_code(err),
                    Err(GpuFileUploadError::ShortRead) => -1,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_texture",
            |mut caller: Caller<'_, AbiHostState>, width: i32, height: i32, format: i32| -> i32 {
                let (Ok(width), Ok(height), Some(format)) = (
                    u32::try_from(width),
                    u32::try_from(height),
                    GpuTextureFormat::from_u32(format as u32),
                ) else {
                    return -1;
                };
                let desc = GpuTextureDesc {
                    width,
                    height,
                    format,
                };
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe { (&mut *bridge).create_texture(session, desc) };
                record_gpu_handle(caller.data_mut(), result, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_write_texture",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i32,
             stride: i32,
             ptr: i32,
             len: i32|
             -> i32 {
                let (Ok(handle), Ok(stride)) = (u32::try_from(handle), u32::try_from(stride))
                else {
                    return -1;
                };
                if caller
                    .data()
                    .readonly_gpu_handles
                    .contains(&GpuHandle(handle))
                {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                let Some(bytes) = guest_bytes(&mut caller, ptr, len) else {
                    return -2;
                };
                // SAFETY: HostBridgeScope mantiene vivo el puente. La subida es síncrona
                // y el invitado no puede modificar la memoria prestada durante la llamada.
                let result = unsafe {
                    (&mut *bridge).write_texture(session, GpuHandle(handle), stride, bytes)
                };
                result.map_or_else(map_gpu_err_code, |_| 0)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_texture_pipeline",
            |mut caller: Caller<'_, AbiHostState>,
             shader: i32,
             layout: i32,
             flags: i32,
             ptr: i32,
             count: i32|
             -> i32 {
                let Some(desc) = gpu_pipeline_desc(shader, layout, flags) else {
                    return -1;
                };
                // Lista compacta de handles u32 LE: RGBA o Y, U, V.
                if !matches!(count, 1 | 3) {
                    return -1;
                }
                let Some(bytes) = guest_bytes(&mut caller, ptr, count * 4) else {
                    return -2;
                };
                let mut planes = [GpuHandle(0); 3];
                for (handle, raw) in planes.iter_mut().zip(bytes.as_chunks::<4>().0) {
                    *handle = GpuHandle(u32::from_le_bytes(*raw));
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe {
                    (&mut *bridge).create_texture_pipeline(session, desc, &planes[..count as usize])
                };
                record_gpu_handle(caller.data_mut(), result, &planes[..count as usize])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_render_target",
            |mut caller: Caller<'_, AbiHostState>, width: i32, height: i32, format: i32| -> i32 {
                let (Ok(width), Ok(height), Some(format)) = (
                    u32::try_from(width),
                    u32::try_from(height),
                    GpuTextureFormat::from_u32(format as u32),
                ) else {
                    return -1;
                };
                let desc = GpuTextureDesc {
                    width,
                    height,
                    format,
                };
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe { (&mut *bridge).create_render_target(session, desc) };
                record_gpu_handle(caller.data_mut(), result, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_bind_group",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, count: i32| -> i32 {
                let Ok(count) = usize::try_from(count) else {
                    return -1;
                };
                if count == 0 || count > GPU_MAX_BIND_GROUP_ENTRIES {
                    return -1;
                }
                let Some(byte_len) = count.checked_mul(12).and_then(|v| i32::try_from(v).ok())
                else {
                    return -1;
                };
                let Some(bytes) = guest_bytes(&mut caller, ptr, byte_len) else {
                    return -2;
                };
                let mut entries = Vec::with_capacity(count);
                for chunk in bytes.chunks_exact(12) {
                    let binding = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let Some(kind) = GpuBindEntryKind::from_u32(u32::from_le_bytes([
                        chunk[4], chunk[5], chunk[6], chunk[7],
                    ])) else {
                        return -1;
                    };
                    let handle = GpuHandle(u32::from_le_bytes([
                        chunk[8], chunk[9], chunk[10], chunk[11],
                    ]));
                    entries.push(GpuBindGroupEntry {
                        binding,
                        kind,
                        handle,
                    });
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe { (&mut *bridge).create_bind_group(session, &entries) };
                record_gpu_handle(caller.data_mut(), result, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_bind_group_pipeline",
            |mut caller: Caller<'_, AbiHostState>,
             shader: i32,
             layout: i32,
             flags: i32,
             bg_ptr: i32,
             bg_count: i32|
             -> i32 {
                let Some(desc) = gpu_pipeline_desc(shader, layout, flags) else {
                    return -1;
                };
                let Ok(count) = usize::try_from(bg_count) else {
                    return -1;
                };
                if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE {
                    return -1;
                }
                let mut bgs = [GpuHandle(0); GPU_MAX_BIND_GROUPS_PER_PIPELINE];
                if count > 0 {
                    let Some(bytes) = guest_bytes(&mut caller, bg_ptr, (count * 4) as i32) else {
                        return -2;
                    };
                    for (handle, raw) in bgs[..count].iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *handle = GpuHandle(u32::from_le_bytes(*raw));
                    }
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe {
                    (&mut *bridge).create_bind_group_pipeline(session, desc, &bgs[..count])
                };
                record_gpu_handle(caller.data_mut(), result, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_compute_pipeline",
            |mut caller: Caller<'_, AbiHostState>,
             shader: i32,
             entry_ptr: i32,
             entry_len: i32,
             bg_ptr: i32,
             bg_count: i32|
             -> i32 {
                let (Ok(shader_u32), Ok(entry_len_usize), Ok(count)) = (
                    u32::try_from(shader),
                    usize::try_from(entry_len),
                    usize::try_from(bg_count),
                ) else {
                    return -1;
                };
                if entry_len_usize > GPU_MAX_COMPUTE_ENTRY_BYTES
                    || count > GPU_MAX_BIND_GROUPS_PER_PIPELINE
                {
                    return -1;
                }
                let entry_point = if entry_len_usize == 0 {
                    String::new()
                } else {
                    let Some(slice) = guest_bytes(&mut caller, entry_ptr, entry_len) else {
                        return -2;
                    };
                    let Ok(text) = std::str::from_utf8(slice) else {
                        return -3;
                    };
                    text.to_owned()
                };
                let mut bgs = [GpuHandle(0); GPU_MAX_BIND_GROUPS_PER_PIPELINE];
                if count > 0 {
                    let Some(bytes) = guest_bytes(&mut caller, bg_ptr, (count * 4) as i32) else {
                        return -2;
                    };
                    for (handle, raw) in bgs[..count].iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *handle = GpuHandle(u32::from_le_bytes(*raw));
                    }
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                let result = unsafe {
                    (&mut *bridge).create_compute_pipeline(
                        session,
                        GpuHandle(shader_u32),
                        &entry_point,
                        &bgs[..count],
                    )
                };
                record_gpu_handle(caller.data_mut(), result, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_shader",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
                    return -2;
                };
                let Some(end) = start.checked_add(byte_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let wgsl = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    let Ok(text) = std::str::from_utf8(slice) else {
                        return -3;
                    };
                    text.to_owned()
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).create_shader(session, &wgsl) };
                record_gpu_handle(caller.data_mut(), res, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_create_pipeline",
            |mut caller: Caller<'_, AbiHostState>,
             shader_raw: i32,
             layout_raw: i32,
             flags_raw: i32|
             -> i32 {
                let Some(desc) = gpu_pipeline_desc(shader_raw, layout_raw, flags_raw) else {
                    return -1;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).create_pipeline(session, desc) };
                record_gpu_handle(caller.data_mut(), res, &[])
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_submit",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
                    return -2;
                };
                let Some(end) = start.checked_add(byte_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let cmd_bytes = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    if byte_len > wasos_protocol::GPU_MAX_CMD_BYTES {
                        return map_gpu_err_code(GpuError::QuotaExceeded);
                    }
                    if let Err(err) = wasos_protocol::validate_gpu_batch(slice) {
                        return map_gpu_err_code(err);
                    }
                    // Memory excluye memoria compartida. Durante el préstamo
                    // síncrono el guest está suspendido y no puede mutar el lote.
                    slice
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).submit_commands(session, cmd_bytes) };
                match res {
                    Ok(()) => {
                        if !batch_is_compute_only(cmd_bytes) {
                            caller.data_mut().gpu_submitted = true;
                        }
                        0
                    }
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_destroy",
            |mut caller: Caller<'_, AbiHostState>, handle_raw: i32| -> i32 {
                let Ok(handle_u32) = u32::try_from(handle_raw) else {
                    return -1;
                };
                let handle = GpuHandle(handle_u32);
                if caller.data().readonly_gpu_handles.contains(&handle) {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).destroy_handle(session, handle) };
                match res {
                    Ok(()) => {
                        caller
                            .data_mut()
                            .owned_gpu_handles
                            .retain(|(h, planes)| *h != handle && !planes.contains(&handle));
                        0
                    }
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_caps",
            |mut caller: Caller<'_, AbiHostState>, out_ptr: i32, out_len: i32| -> i32 {
                let (Ok(start), Ok(len)) = (usize::try_from(out_ptr), usize::try_from(out_len))
                else {
                    return -2;
                };
                if len < wasos_protocol::GpuEffectiveCaps::BYTES {
                    return -1;
                }
                let Some(end) = start.checked_add(wasos_protocol::GpuEffectiveCaps::BYTES) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data_size(&caller) {
                    return -2;
                }
                let session = caller.data().session;
                let caps = match caller.data().gpu_bridge {
                    Some(bridge_ptr) => {
                        // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                        unsafe { (&mut *bridge_ptr).refresh_effective_caps(session) }
                    }
                    None => wasos_protocol::GpuEffectiveCaps::unavailable(0),
                };
                let encoded = caps.encode();
                let data = mem.data_mut(&mut caller);
                let Some(dst) = data.get_mut(start..end) else {
                    return -2;
                };
                dst.copy_from_slice(&encoded);
                wasos_protocol::GpuEffectiveCaps::BYTES as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_submit_tracked",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i64 {
                let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len)) else {
                    return -2;
                };
                let Some(end) = start.checked_add(byte_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let cmd_bytes = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    if byte_len > wasos_protocol::GPU_MAX_CMD_BYTES {
                        return map_gpu_err_code(GpuError::QuotaExceeded) as i64;
                    }
                    if let Err(err) = wasos_protocol::validate_gpu_batch(slice) {
                        return map_gpu_err_code(err) as i64;
                    }
                    slice
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe { (&mut *bridge_ptr).submit_commands_tracked(session, cmd_bytes) };
                match res {
                    Ok(ticket) => {
                        if !batch_is_compute_only(cmd_bytes) {
                            caller.data_mut().gpu_submitted = true;
                        }
                        i64::try_from(ticket.0).unwrap_or(-4)
                    }
                    Err(err) => map_gpu_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_poll_ticket",
            |caller: Caller<'_, AbiHostState>, ticket_raw: i64| -> i32 {
                if ticket_raw <= 0 {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr)
                        .poll_ticket(session, wasos_protocol::GpuTicket(ticket_raw as u64))
                };
                match res {
                    Ok(status) => status as i32,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_start",
            |caller: Caller<'_, AbiHostState>,
             handle_raw: i32,
             offset_raw: i32,
             len_raw: i32|
             -> i64 {
                let (Ok(handle_u32), Ok(offset), Ok(byte_len)) = (
                    u32::try_from(handle_raw),
                    usize::try_from(offset_raw),
                    usize::try_from(len_raw),
                ) else {
                    return -1;
                };
                if handle_u32 == 0
                    || byte_len == 0
                    || !offset.is_multiple_of(4)
                    || !byte_len.is_multiple_of(4)
                {
                    return -1;
                }
                if byte_len > GPU_MAX_READBACK_BYTES {
                    return -4;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr).read_buffer_start(
                        session,
                        GpuHandle(handle_u32),
                        offset,
                        byte_len,
                    )
                };
                match res {
                    Ok(id) => i64::try_from(id.0).unwrap_or(-4),
                    Err(err) => map_gpu_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_texture_start",
            |caller: Caller<'_, AbiHostState>,
             handle_raw: i32,
             x_raw: i32,
             y_raw: i32,
             width_raw: i32,
             height_raw: i32|
             -> i64 {
                let (Ok(handle_u32), Ok(x), Ok(y), Ok(width), Ok(height)) = (
                    u32::try_from(handle_raw),
                    u32::try_from(x_raw),
                    u32::try_from(y_raw),
                    u32::try_from(width_raw),
                    u32::try_from(height_raw),
                ) else {
                    return -1;
                };
                if handle_u32 == 0
                    || width == 0
                    || height == 0
                    || x.checked_add(width).is_none()
                    || y.checked_add(height).is_none()
                {
                    return -1;
                }
                // Impedir exportar píxeles de planos de vídeo prestados (solo lectura para muestreo).
                if caller
                    .data()
                    .readonly_gpu_handles
                    .contains(&GpuHandle(handle_u32))
                {
                    return -5;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                let region = wasos_protocol::GpuTextureRegion {
                    x,
                    y,
                    width,
                    height,
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr).read_texture_start(session, GpuHandle(handle_u32), region)
                };
                match res {
                    Ok(id) => i64::try_from(id.0).unwrap_or(-4),
                    Err(err) => map_gpu_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_poll",
            |caller: Caller<'_, AbiHostState>, read_id_raw: i64| -> i32 {
                if read_id_raw <= 0 {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr)
                        .read_buffer_poll(session, wasos_protocol::GpuReadId(read_id_raw as u64))
                };
                match res {
                    Ok(status) => status as i32,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_take",
            |mut caller: Caller<'_, AbiHostState>,
             read_id_raw: i64,
             dst_ptr: i32,
             dst_cap: i32|
             -> i32 {
                if read_id_raw <= 0 {
                    return -1;
                }
                let (Ok(start), Ok(cap)) = (usize::try_from(dst_ptr), usize::try_from(dst_cap))
                else {
                    return -2;
                };
                if cap == 0 {
                    return -3;
                }
                let Some(end) = start.checked_add(cap) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data_size(&caller) {
                    return -2;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr).read_buffer_take(
                        session,
                        wasos_protocol::GpuReadId(read_id_raw as u64),
                        cap,
                    )
                };
                match res {
                    Ok(bytes) => {
                        if bytes.len() > cap {
                            return -3;
                        }
                        let Some(copy_end) = start.checked_add(bytes.len()) else {
                            return -2;
                        };
                        let data = mem.data_mut(&mut caller);
                        if let Some(dst) = data.get_mut(start..copy_end) {
                            dst.copy_from_slice(&bytes);
                            bytes.len() as i32
                        } else {
                            -2
                        }
                    }
                    Err(GpuError::InvalidArgument) => -3,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_read_cancel",
            |caller: Caller<'_, AbiHostState>, read_id_raw: i64| -> i32 {
                if read_id_raw <= 0 {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada.
                let res = unsafe {
                    (&mut *bridge_ptr)
                        .read_buffer_cancel(session, wasos_protocol::GpuReadId(read_id_raw as u64))
                };
                match res {
                    Ok(()) => 0,
                    Err(err) => map_gpu_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_write_texture_region",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i32,
             x: i32,
             y: i32,
             width: i32,
             height: i32,
             stride: i32,
             ptr: i32,
             len: i32|
             -> i32 {
                let (Ok(handle), Ok(x), Ok(y), Ok(width), Ok(height), Ok(stride)) = (
                    u32::try_from(handle),
                    u32::try_from(x),
                    u32::try_from(y),
                    u32::try_from(width),
                    u32::try_from(height),
                    u32::try_from(stride),
                ) else {
                    return -1;
                };
                if handle == 0
                    || width == 0
                    || height == 0
                    || x.checked_add(width).is_none()
                    || y.checked_add(height).is_none()
                {
                    return -1;
                }
                if caller
                    .data()
                    .readonly_gpu_handles
                    .contains(&GpuHandle(handle))
                {
                    return -5;
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                let Some(bytes) = guest_bytes(&mut caller, ptr, len) else {
                    return -2;
                };
                let region = wasos_protocol::GpuTextureRegion {
                    x,
                    y,
                    width,
                    height,
                };
                // SAFETY: `HostBridgeScope` mantiene vivo el puente durante la llamada síncrona.
                let result = unsafe {
                    (&mut *bridge).write_texture_region(
                        session,
                        GpuHandle(handle),
                        region,
                        stride,
                        bytes,
                    )
                };
                result.map_or_else(map_gpu_err_code, |_| 0)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_copy_buffer",
            |caller: Caller<'_, AbiHostState>,
             src: i32,
             src_offset: i32,
             dst: i32,
             dst_offset: i32,
             len: i32|
             -> i32 {
                let (Ok(src), Ok(src_offset), Ok(dst), Ok(dst_offset), Ok(len)) = (
                    u32::try_from(src),
                    usize::try_from(src_offset),
                    u32::try_from(dst),
                    usize::try_from(dst_offset),
                    usize::try_from(len),
                ) else {
                    return -1;
                };
                if src == 0
                    || dst == 0
                    || len == 0
                    || src == dst
                    || !src_offset.is_multiple_of(4)
                    || !dst_offset.is_multiple_of(4)
                    || !len.is_multiple_of(4)
                    || src_offset.checked_add(len).is_none()
                    || dst_offset.checked_add(len).is_none()
                {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `HostBridgeScope` mantiene vivo el puente durante la llamada síncrona.
                let result = unsafe {
                    (&mut *bridge).copy_buffer(
                        session,
                        GpuHandle(src),
                        src_offset,
                        GpuHandle(dst),
                        dst_offset,
                        len,
                    )
                };
                result.map_or_else(map_gpu_err_code, |_| 0)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gpu_copy_texture",
            |caller: Caller<'_, AbiHostState>,
             src: i32,
             src_x: i32,
             src_y: i32,
             dst: i32,
             dst_x: i32,
             dst_y: i32,
             width: i32,
             height: i32|
             -> i32 {
                let (
                    Ok(src),
                    Ok(src_x),
                    Ok(src_y),
                    Ok(dst),
                    Ok(dst_x),
                    Ok(dst_y),
                    Ok(width),
                    Ok(height),
                ) = (
                    u32::try_from(src),
                    u32::try_from(src_x),
                    u32::try_from(src_y),
                    u32::try_from(dst),
                    u32::try_from(dst_x),
                    u32::try_from(dst_y),
                    u32::try_from(width),
                    u32::try_from(height),
                )
                else {
                    return -1;
                };
                if src == 0
                    || dst == 0
                    || src == dst
                    || width == 0
                    || height == 0
                    || src_x.checked_add(width).is_none()
                    || src_y.checked_add(height).is_none()
                    || dst_x.checked_add(width).is_none()
                    || dst_y.checked_add(height).is_none()
                {
                    return -1;
                }
                // Impedir escritura sobre planos prestados y evitar ampliar permisos copiando desde ellos.
                if caller.data().readonly_gpu_handles.contains(&GpuHandle(src))
                    || caller.data().readonly_gpu_handles.contains(&GpuHandle(dst))
                {
                    return -5;
                }
                let session = caller.data().session;
                let Some(bridge) = caller.data().gpu_bridge else {
                    return -1;
                };
                let copy = wasos_protocol::GpuTextureCopy {
                    src_x,
                    src_y,
                    dst_x,
                    dst_y,
                    width,
                    height,
                };
                // SAFETY: `HostBridgeScope` mantiene vivo el puente durante la llamada síncrona.
                let result = unsafe {
                    (&mut *bridge).copy_texture(session, GpuHandle(src), GpuHandle(dst), copy)
                };
                result.map_or_else(map_gpu_err_code, |_| 0)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
