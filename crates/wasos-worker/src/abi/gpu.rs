//! Hostcalls GPU de `wasos_v0`.

use super::{AbiHostState, guest_bytes, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, GPU_PIPELINE_FLAG_ALPHA_BLEND, GPU_PIPELINE_FLAG_CULL_BACK,
    GPU_PIPELINE_FLAG_DEPTH_TEST, GPU_PIPELINE_FLAG_LINE_LIST, GPU_PIPELINE_FLAGS_MASK,
    GpuBufferUsage, GpuError, GpuHandle, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat,
    GpuVertexLayout,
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

fn map_gpu_err_code(err: GpuError) -> i32 {
    match err {
        GpuError::QuotaExceeded => -4,
        GpuError::ShaderInvalid | GpuError::MalformedCommandStream => -3,
        GpuError::PermissionDenied => -5,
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
                    slice.to_vec()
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
                    slice.to_vec()
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    return -1;
                };
                // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).submit_commands(session, &cmd_bytes) };
                match res {
                    Ok(()) => {
                        caller.data_mut().gpu_submitted = true;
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

    Ok(())
}
