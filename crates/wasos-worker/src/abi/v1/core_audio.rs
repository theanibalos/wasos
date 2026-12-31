//! Hostcalls núcleo, cierre uniforme de handles, audio RT e hilos de `wasos_v1`.

use super::super::{AbiHostState, guest_memory_len, guest_read_vec, guest_write_slice};
use super::{HandleTable, map_audio_err};
use wasmtime::{Caller, Linker};
use wasos_abi::{ABI_V1_MODULE, AbiStatus};
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, ABI_MAX_RANDOM_BYTES, AbiError, AbiEventKind,
    AbiNavRequest, NavMode,
};

pub(super) fn register(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_V1_MODULE,
            "handle_close",
            |mut caller: Caller<'_, AbiHostState>, handle: i64| -> i32 {
                HandleTable::close_with_state(caller.data_mut(), handle).as_i32()
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "surface_present",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, w: i32, h: i32| -> i32 {
                let (Ok(w_u32), Ok(h_u32)) = (u32::try_from(w), u32::try_from(h)) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Ok(byte_len) = caller.data().limits.validate_surface_bytes(w_u32, h_u32) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(copied) = guest_read_vec(&mut caller, ptr, byte_len) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let state = caller.data_mut();
                state.frame_seq = state.frame_seq.saturating_add(1);
                state.pending_frame = Some((w_u32, h_u32, copied));
                state.frame_seq.min(i32::MAX as u64) as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "input_poll",
            |mut caller: Caller<'_, AbiHostState>, out_ptr: i32| -> i32 {
                let Ok(start) = usize::try_from(out_ptr) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Some(end) = start.checked_add(ABI_EVENT_BYTES) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                if end > guest_memory_len(&mut caller).unwrap_or(0) {
                    return AbiStatus::MemoryFault.as_i32();
                }
                let Some(ev) = caller.data_mut().events.pop_front() else {
                    return 0;
                };
                if matches!(ev.kind, AbiEventKind::MouseDown | AbiEventKind::KeyDown)
                    && !caller.data().activation_used_in_frame
                {
                    caller.data_mut().user_activated = true;
                }
                let encoded = ev.encode();
                if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                    return AbiStatus::MemoryFault.as_i32();
                }
                caller.data_mut().events_consumed += 1;
                1
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "input_capture",
            |mut caller: Caller<'_, AbiHostState>, enable: i32| -> i32 {
                if enable != 0 && enable != 1 {
                    return AbiStatus::InvalidArg.as_i32();
                }
                caller.data_mut().pending_pointer_capture = Some(enable == 1);
                AbiStatus::Ok.as_i32()
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "gamepad_state",
            |mut caller: Caller<'_, AbiHostState>, pad: i32, out_ptr: i32| -> i32 {
                if !(0..4).contains(&pad) {
                    return AbiStatus::InvalidArg.as_i32();
                }
                let snap = caller.data().gamepads[pad as usize];
                let encoded = snap.encode();
                if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                    return AbiStatus::MemoryFault.as_i32();
                }
                i32::from(snap.connected)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "time_now_ms",
            |caller: Caller<'_, AbiHostState>| -> i64 {
                caller.data().now_ms.min(i64::MAX as u64) as i64
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "random_get",
            |mut caller: Caller<'_, AbiHostState>, buf_ptr: i32, buf_len: i32| -> i32 {
                let Ok(len) = usize::try_from(buf_len) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if len > ABI_MAX_RANDOM_BYTES {
                    return AbiStatus::QuotaExceeded.as_i32();
                }
                let Ok(start) = usize::try_from(buf_ptr) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Some(end) = start.checked_add(len) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                if end > guest_memory_len(&mut caller).unwrap_or(0) {
                    return AbiStatus::MemoryFault.as_i32();
                }
                if len == 0 {
                    return AbiStatus::Ok.as_i32();
                }
                let mut buf = vec![0u8; len];
                if super::super::wasi_lite::fill_csprng(&mut buf).is_err() {
                    buf.fill(0);
                    return AbiStatus::Unavailable.as_i32();
                }
                let ok = guest_write_slice(&mut caller, buf_ptr, &buf);
                buf.fill(0);
                if !ok {
                    return AbiStatus::MemoryFault.as_i32();
                }
                len as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "log",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                let Ok(len_usize) = usize::try_from(len) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if len_usize > caller.data().limits.max_log_bytes {
                    return AbiStatus::QuotaExceeded.as_i32();
                }
                let Some(bytes) = guest_read_vec(&mut caller, ptr, len_usize) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Ok(text) = String::from_utf8(bytes) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let state = caller.data_mut();
                if state.logs.len() >= state.limits.max_logs_per_frame {
                    return AbiStatus::QuotaExceeded.as_i32();
                }
                state.logs.push(text);
                AbiStatus::Ok.as_i32()
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "nav_request",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32, mode_raw: i32| -> i32 {
                let Ok(len_usize) = usize::try_from(len) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if len_usize == 0 || len_usize > ABI_MAX_NAV_BYTES {
                    return AbiStatus::InvalidArg.as_i32();
                }
                let mode = match mode_raw {
                    0 => NavMode::Push,
                    1 => NavMode::Replace,
                    _ => return AbiStatus::InvalidArg.as_i32(),
                };
                if !caller.data().user_activated {
                    return AbiStatus::PermissionDenied.as_i32();
                }
                let Some(bytes) = guest_read_vec(&mut caller, ptr, len_usize) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Ok(raw) = String::from_utf8(bytes) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Ok(req) = AbiNavRequest::parse(&raw, mode) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let state = caller.data_mut();
                state.user_activated = false;
                state.activation_used_in_frame = true;
                state.pending_nav = Some(req);
                AbiStatus::Ok.as_i32()
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "audio_write_pcm",
            |mut caller: Caller<'_, AbiHostState>, handle: i64, ptr: i32, len_raw: i32| -> i32 {
                let Some(stream) = caller.data().v1_handles.get_audio(handle) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Ok(len) = usize::try_from(len_raw) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                let Some(pcm) = guest_read_vec(&mut caller, ptr, len) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return AbiStatus::Unavailable.as_i32();
                };
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada.
                match unsafe { (&mut *bridge_ptr).write_pcm(session, stream, &pcm) } {
                    Ok(frames) => i32::try_from(frames).unwrap_or(i32::MAX),
                    Err(err) => map_audio_err(err).as_i32(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "audio_clock_ms",
            |caller: Caller<'_, AbiHostState>, handle: i64| -> i64 {
                let Some(stream) = caller.data().v1_handles.get_audio(handle) else {
                    return AbiStatus::InvalidArg.as_i32() as i64;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return AbiStatus::Unavailable.as_i32() as i64;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada.
                match unsafe { (&mut *bridge_ptr).clock_ms(session, stream) } {
                    Ok(ms) => ms.min(i64::MAX as u64) as i64,
                    Err(err) => map_audio_err(err).as_i32() as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "thread_spawn",
            |caller: Caller<'_, AbiHostState>, arg: i32| -> i32 {
                let st = caller.data();
                if !st.limits.wasm_threads_enabled() {
                    return AbiStatus::PermissionDenied.as_i32();
                }
                let (Some(pool), Some(module), Some(shared_mem)) = (
                    st.thread_pool.as_ref(),
                    st.thread_module.as_ref(),
                    st.shared_memory.as_ref(),
                ) else {
                    return AbiStatus::Unavailable.as_i32();
                };
                let deadline = st.frame_deadline.unwrap_or_else(std::time::Instant::now);
                pool.spawn_task(
                    caller.engine(),
                    module,
                    shared_mem,
                    st.limits,
                    arg,
                    st.now_ms,
                    deadline,
                )
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "thread_join",
            |caller: Caller<'_, AbiHostState>, id: i32| -> i32 {
                let st = caller.data();
                if !st.limits.wasm_threads_enabled() {
                    return AbiStatus::PermissionDenied.as_i32();
                }
                let Some(pool) = st.thread_pool.as_ref() else {
                    return AbiStatus::Unavailable.as_i32();
                };
                let deadline = st.frame_deadline.unwrap_or_else(std::time::Instant::now);
                pool.join_until(id, caller.engine(), deadline)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
