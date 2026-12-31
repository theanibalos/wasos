//! Hostcalls de reproducción multimedia (`media_*`) de `wasos_v0`.

use super::{AbiHostState, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, GpuHandle, MEDIA_ABI_EOF, MEDIA_ABI_ERR_BAD_HANDLE,
    MEDIA_ABI_ERR_INVALID_ARG, MEDIA_ABI_ERR_OOB, MEDIA_ABI_ERR_UNAVAILABLE,
    MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES, MEDIA_ABI_OK, MEDIA_ABI_PENDING,
    MEDIA_ABI_VIDEO_PLANES_BYTES, MediaFrameLeaseId, MediaGeneration, MediaPollStatus,
};

pub(super) fn register_media_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "media_open",
            |mut caller: Caller<'_, AbiHostState>, source_handle_raw: i64| -> i64 {
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE as i64;
                };
                let Ok(source_handle) = u64::try_from(source_handle_raw) else {
                    return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                };
                if source_handle == 0 {
                    return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                }
                let session = caller.data().session;
                let picked_file = caller
                    .data()
                    .owned_file_handles
                    .iter()
                    .find(|(tok, _, _)| *tok == source_handle_raw)
                    .map(|(_, fh, rights)| (*fh, *rights));
                let open_result = if let Some((file_handle, rights)) = picked_file {
                    if !rights.can_read() {
                        return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                    }
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    unsafe { (&mut *bridge_ptr).open_file(session, file_handle) }
                } else {
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    unsafe { (&mut *bridge_ptr).open(session, source_handle) }
                };
                match open_result {
                    Ok(handle) => {
                        let Ok(h_i64) = i64::try_from(handle) else {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                            return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                        };
                        if h_i64 <= 0 {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                            return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                        }
                        caller.data_mut().owned_media_handles.push(h_i64);
                        h_i64
                    }
                    Err(err) => err.to_abi_code() as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_open_url",
            |mut caller: Caller<'_, AbiHostState>, url_ptr: i32, url_len_raw: i32| -> i64 {
                const MAX_MEDIA_URL_BYTES: usize = 2048;
                let (Ok(start), Ok(len)) = (usize::try_from(url_ptr), usize::try_from(url_len_raw))
                else {
                    return MEDIA_ABI_ERR_OOB as i64;
                };
                if len == 0 || len > MAX_MEDIA_URL_BYTES {
                    return MEDIA_ABI_ERR_INVALID_ARG as i64;
                }
                let Some(end) = start.checked_add(len) else {
                    return MEDIA_ABI_ERR_OOB as i64;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return MEDIA_ABI_ERR_OOB as i64;
                };
                if end > mem.data(&caller).len() {
                    return MEDIA_ABI_ERR_OOB as i64;
                }
                let url_bytes = mem.data(&caller)[start..end].to_vec();
                let Ok(url) = core::str::from_utf8(&url_bytes) else {
                    return MEDIA_ABI_ERR_INVALID_ARG as i64;
                };
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE as i64;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                let open_result = unsafe { (&mut *bridge_ptr).open_url(session, url) };
                match open_result {
                    Ok(handle) => {
                        let Ok(h_i64) = i64::try_from(handle) else {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                            return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                        };
                        if h_i64 <= 0 {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                            return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                        }
                        caller.data_mut().owned_media_handles.push(h_i64);
                        h_i64
                    }
                    Err(err) => err.to_abi_code() as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_decode_image",
            |mut caller: Caller<'_, AbiHostState>,
             src_ptr: i32,
             src_len_raw: i32,
             max_w_raw: i32,
             max_h_raw: i32,
             dst_ptr: i32,
             dst_cap_raw: i32,
             meta_ptr: i32|
             -> i32 {
                const MAX_ENCODED_IMAGE_BYTES: usize = 2 * 1024 * 1024;
                let (
                    Ok(src_start),
                    Ok(src_len),
                    Ok(max_w),
                    Ok(max_h),
                    Ok(dst_start),
                    Ok(dst_cap),
                    Ok(meta_start),
                ) = (
                    usize::try_from(src_ptr),
                    usize::try_from(src_len_raw),
                    u32::try_from(max_w_raw),
                    u32::try_from(max_h_raw),
                    usize::try_from(dst_ptr),
                    usize::try_from(dst_cap_raw),
                    usize::try_from(meta_ptr),
                )
                else {
                    return MEDIA_ABI_ERR_OOB;
                };
                if src_len == 0 || src_len > MAX_ENCODED_IMAGE_BYTES || max_w == 0 || max_h == 0 {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                let Some(src_end) = src_start.checked_add(src_len) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(dst_end) = dst_start.checked_add(dst_cap) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(meta_end) = meta_start.checked_add(12) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let mem_len = mem.data(&caller).len();
                if src_end > mem_len || dst_end > mem_len || meta_end > mem_len {
                    return MEDIA_ABI_ERR_OOB;
                }
                let encoded = mem.data(&caller)[src_start..src_end].to_vec();
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                let decoded =
                    unsafe { (&mut *bridge_ptr).decode_image(session, &encoded, max_w, max_h) };
                match decoded {
                    Ok((w, h, rgba)) => {
                        if rgba.len() > dst_cap {
                            return MEDIA_ABI_ERR_INVALID_ARG;
                        }
                        let data = mem.data_mut(&mut caller);
                        data[dst_start..dst_start + rgba.len()].copy_from_slice(&rgba);
                        data[meta_start..meta_start + 4].copy_from_slice(&w.to_le_bytes());
                        data[meta_start + 4..meta_start + 8].copy_from_slice(&h.to_le_bytes());
                        data[meta_start + 8..meta_start + 12]
                            .copy_from_slice(&(rgba.len() as u32).to_le_bytes());
                        rgba.len() as i32
                    }
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_info",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i64,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                let (Ok(start), Ok(cap)) = (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(end) = start.checked_add(cap) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                if end > mem.data(&caller).len() {
                    return MEDIA_ABI_ERR_OOB;
                }
                if cap < MEDIA_ABI_INFO_BYTES {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&*bridge_ptr).info(session, handle as u64) } {
                    Ok(info) => {
                        let encoded = info.encode();
                        mem.data_mut(&mut caller)[start..start + MEDIA_ABI_INFO_BYTES]
                            .copy_from_slice(&encoded);
                        MEDIA_ABI_OK
                    }
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_set_paused",
            |caller: Caller<'_, AbiHostState>, handle: i64, paused: i32| -> i32 {
                if paused != 0 && paused != 1 {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).set_paused(session, handle as u64, paused == 1) }
                {
                    Ok(()) => MEDIA_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_set_volume",
            |caller: Caller<'_, AbiHostState>, handle: i64, volume_pct: i32| -> i32 {
                if !(0..=100).contains(&volume_pct) {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe {
                    (&mut *bridge_ptr).set_volume(session, handle as u64, volume_pct as u8)
                } {
                    Ok(()) => MEDIA_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_video_planes",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i64,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                let (Ok(start), Ok(cap)) = (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(end) = start.checked_add(cap) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                if end > mem.data(&caller).len() {
                    return MEDIA_ABI_ERR_OOB;
                }
                if cap < MEDIA_ABI_VIDEO_PLANES_BYTES {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).video_planes(session, handle as u64) } {
                    Ok(Some(planes)) => {
                        let ro = &mut caller.data_mut().readonly_gpu_handles;
                        for raw in [planes.y_handle, planes.u_handle, planes.v_handle] {
                            let h = GpuHandle(raw);
                            if !ro.contains(&h) {
                                ro.push(h);
                            }
                        }
                        let encoded = planes.encode();
                        mem.data_mut(&mut caller)[start..start + MEDIA_ABI_VIDEO_PLANES_BYTES]
                            .copy_from_slice(&encoded);
                        MEDIA_ABI_OK
                    }
                    Ok(None) => MEDIA_ABI_PENDING,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_seek",
            |caller: Caller<'_, AbiHostState>, handle: i64, pos_raw: i64| -> i32 {
                let Ok(pos_ms) = u64::try_from(pos_raw) else {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                };
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).seek(session, handle as u64, pos_ms) } {
                    Ok(_) => MEDIA_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_poll_frame",
            |mut caller: Caller<'_, AbiHostState>,
             handle: i64,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                let (Ok(start), Ok(cap)) = (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(end) = start.checked_add(cap) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return MEDIA_ABI_ERR_OOB;
                };
                if end > mem.data(&caller).len() {
                    return MEDIA_ABI_ERR_OOB;
                }
                if cap < MEDIA_ABI_FRAME_META_BYTES {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                }
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).poll_frame(session, handle as u64) } {
                    Ok(meta) => {
                        let encoded = meta.encode();
                        mem.data_mut(&mut caller)[start..start + MEDIA_ABI_FRAME_META_BYTES]
                            .copy_from_slice(&encoded);
                        match meta.status {
                            MediaPollStatus::Ready => MEDIA_ABI_OK,
                            MediaPollStatus::Pending => MEDIA_ABI_PENDING,
                            MediaPollStatus::Eof => MEDIA_ABI_EOF,
                        }
                    }
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_release_frame",
            |caller: Caller<'_, AbiHostState>, handle: i64, lease_raw: i64, gen_raw: i64| -> i32 {
                let (Ok(lease_id), Ok(generation)) =
                    (u64::try_from(lease_raw), u64::try_from(gen_raw))
                else {
                    return MEDIA_ABI_ERR_INVALID_ARG;
                };
                if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe {
                    (&mut *bridge_ptr).release_frame(
                        session,
                        handle as u64,
                        MediaFrameLeaseId(lease_id),
                        MediaGeneration(generation),
                    )
                } {
                    Ok(()) => MEDIA_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "media_close",
            |mut caller: Caller<'_, AbiHostState>, handle: i64| -> i32 {
                if handle <= 0 {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                }
                let Some(pos) = caller
                    .data()
                    .owned_media_handles
                    .iter()
                    .position(|h| *h == handle)
                else {
                    return MEDIA_ABI_ERR_BAD_HANDLE;
                };
                let Some(bridge_ptr) = caller.data().media_bridge else {
                    return MEDIA_ABI_ERR_UNAVAILABLE;
                };
                caller.data_mut().owned_media_handles.swap_remove(pos);
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).close(session, handle as u64) } {
                    Ok(()) => MEDIA_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
