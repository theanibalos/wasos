//! Hostcalls núcleo de `wasos_v0`: surface, input, time, log, nav y threads.

use super::{AbiHostState, guest_read_vec, guest_write_slice};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, ABI_MAX_RANDOM_BYTES, ABI_MODULE, AbiError, AbiEventKind,
    AbiNavRequest, NavMode,
};

pub(super) fn register_core_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "surface_present",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, w: i32, h: i32| -> i32 {
                let (Ok(w_u32), Ok(h_u32)) = (u32::try_from(w), u32::try_from(h)) else {
                    return -1;
                };
                let Ok(byte_len) = caller.data().limits.validate_surface_bytes(w_u32, h_u32) else {
                    return -1;
                };
                let Some(copied) = guest_read_vec(&mut caller, ptr, byte_len) else {
                    return -2;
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
            ABI_MODULE,
            "input_poll",
            |mut caller: Caller<'_, AbiHostState>, out_ptr: i32| -> i32 {
                let Ok(start) = usize::try_from(out_ptr) else {
                    return -2;
                };
                let Some(end) = start.checked_add(ABI_EVENT_BYTES) else {
                    return -2;
                };
                if end > super::guest_memory_len(&mut caller).unwrap_or(0) {
                    return -2;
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
                    return -2;
                }
                caller.data_mut().events_consumed += 1;
                1
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "input_capture",
            |mut caller: Caller<'_, AbiHostState>, enable: i32| -> i32 {
                if enable != 0 && enable != 1 {
                    return -1;
                }
                caller.data_mut().pending_pointer_capture = Some(enable == 1);
                0
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "gamepad_state",
            |mut caller: Caller<'_, AbiHostState>, pad: i32, out_ptr: i32| -> i32 {
                if !(0..4).contains(&pad) {
                    return -1;
                }
                let snap = caller.data().gamepads[pad as usize];
                let encoded = snap.encode();
                if !guest_write_slice(&mut caller, out_ptr, &encoded) {
                    return -2;
                }
                i32::from(snap.connected)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "time_now_ms",
            |caller: Caller<'_, AbiHostState>| -> i64 {
                caller.data().now_ms.min(i64::MAX as u64) as i64
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "random_get",
            |mut caller: Caller<'_, AbiHostState>, buf_ptr: i32, buf_len: i32| -> i32 {
                let Ok(len) = usize::try_from(buf_len) else {
                    return -2;
                };
                if len > ABI_MAX_RANDOM_BYTES {
                    return -1;
                }
                if !super::wasi_lite::check_ptr_range(&mut caller, buf_ptr, len) {
                    return -2;
                }
                if len == 0 {
                    return 0;
                }
                let mut tmp = vec![0u8; len];
                if super::wasi_lite::fill_csprng(&mut tmp).is_err() {
                    tmp.fill(0);
                    return -3;
                }
                let ok = guest_write_slice(&mut caller, buf_ptr, &tmp);
                tmp.fill(0);
                if !ok {
                    return -2;
                }
                len as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "log",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                let Ok(byte_len) = usize::try_from(len) else {
                    return -2;
                };
                let (max_len, max_logs, current_logs) = {
                    let st = caller.data();
                    (
                        st.limits.max_log_bytes,
                        st.limits.max_logs_per_frame,
                        st.logs.len(),
                    )
                };
                if byte_len > max_len || current_logs >= max_logs {
                    return -1;
                }
                let Some(slice) = guest_read_vec(&mut caller, ptr, byte_len) else {
                    return -2;
                };
                let Ok(text) = std::str::from_utf8(&slice) else {
                    return -3;
                };
                if text.chars().any(|c| c.is_control() && c != '\t') {
                    return -3;
                }
                caller.data_mut().logs.push(text.to_owned());
                len
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "nav_request",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32, mode: i32| -> i32 {
                if !caller.data().user_activated {
                    return -4;
                }
                if caller.data().pending_nav.is_some() {
                    return -5;
                }
                let nav_mode = match mode {
                    0 => NavMode::Push,
                    1 => NavMode::Replace,
                    _ => return -1,
                };
                let Ok(byte_len) = usize::try_from(len) else {
                    return -2;
                };
                if byte_len == 0 || byte_len > ABI_MAX_NAV_BYTES {
                    return -1;
                }
                let Some(slice) = guest_read_vec(&mut caller, ptr, byte_len) else {
                    return -2;
                };
                let Ok(raw) = std::str::from_utf8(&slice) else {
                    return -3;
                };
                let Ok(req) = AbiNavRequest::parse(raw, nav_mode) else {
                    return -3;
                };
                let st = caller.data_mut();
                st.user_activated = false;
                st.activation_used_in_frame = true;
                st.pending_nav = Some(req);
                1
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}

pub(super) fn register_thread_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "thread_spawn",
            |caller: Caller<'_, AbiHostState>, arg: i32| -> i32 {
                let st = caller.data();
                if !st.limits.wasm_threads_enabled() {
                    return -1;
                }
                let (Some(pool), Some(module), Some(shared_mem)) = (
                    st.thread_pool.as_ref(),
                    st.thread_module.as_ref(),
                    st.shared_memory.as_ref(),
                ) else {
                    return -1;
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
            ABI_MODULE,
            "thread_join",
            |caller: Caller<'_, AbiHostState>, handle: i32| -> i32 {
                let st = caller.data();
                if !st.limits.wasm_threads_enabled() {
                    return -1;
                }
                let Some(pool) = st.thread_pool.as_ref() else {
                    return -1;
                };
                let deadline = st.frame_deadline.unwrap_or_else(std::time::Instant::now);
                pool.join_until(handle, caller.engine(), deadline)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
