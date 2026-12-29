//! Hostcalls de archivos (`fs_*`) y portapapeles (`clipboard_*`) de `wasos_v0`.

use super::{AbiHostState, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, DirPickPoll, FileError, FilePickPoll, FileRights, InputError,
    MAX_CLIPBOARD_BYTES, MAX_DIR_REL_PATH_BYTES, encode_dir_entries, validate_clipboard_text,
};

fn map_clipboard_err_code(err: InputError) -> i32 {
    match err {
        InputError::InvalidLimits => -1,
        InputError::InvalidEvent => -3,
        InputError::NoFocus | InputError::NotFocused | InputError::HostDialogActive => -5,
        InputError::QueueFull => -4,
        InputError::Unavailable => -6,
    }
}

pub(super) fn map_fs_err_code(err: FileError) -> i32 {
    match err {
        FileError::InvalidLimits => -1,
        FileError::EscapeDenied => -3,
        FileError::SizeExceeded => -4,
        FileError::PermissionDenied | FileError::WrongOwner => -5,
        FileError::Unavailable => -6,
        FileError::Revoked => -7,
        FileError::NotFound => -8,
        FileError::Pending => -11,
        FileError::IoError => -10,
    }
}

pub(super) fn register_fs_and_clipboard_hostcalls(
    linker: &mut Linker<AbiHostState>,
) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "fs_pick_open",
            |mut caller: Caller<'_, AbiHostState>, rights_raw: i32| -> i64 {
                if !caller.data().user_activated {
                    return -9;
                }
                let Ok(rights_u32) = u32::try_from(rights_raw) else {
                    return -1;
                };
                let Some(rights) = FileRights::from_u32(rights_u32) else {
                    return -1;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                }
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).start_pick_file(session, rights) };
                match res {
                    Ok(FilePickPoll::Pending) => {
                        caller.data_mut().pending_file_pick_rights = Some(rights);
                        0
                    }
                    Ok(FilePickPoll::Cancelled) => -8,
                    Ok(FilePickPoll::Ready(handle)) => {
                        let st = caller.data_mut();
                        let Some(next) = st.next_file_token.checked_add(1) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                            return -4;
                        };
                        let token = st.next_file_token;
                        st.next_file_token = next;
                        st.owned_file_handles.push((token, handle, rights));
                        token
                    }
                    Err(err) => map_fs_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_pick_poll",
            |mut caller: Caller<'_, AbiHostState>| -> i64 {
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).poll_pick_file(session) };
                match res {
                    Ok(FilePickPoll::Pending) => 0,
                    Ok(FilePickPoll::Cancelled) => {
                        caller.data_mut().pending_file_pick_rights = None;
                        -8
                    }
                    Ok(FilePickPoll::Ready(handle)) => {
                        let Some(rights) = caller.data_mut().pending_file_pick_rights.take() else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si no hay solicitud registrada.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                            return -7;
                        };
                        let st = caller.data_mut();
                        let Some(next) = st.next_file_token.checked_add(1) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                            return -4;
                        };
                        let token = st.next_file_token;
                        st.next_file_token = next;
                        st.owned_file_handles.push((token, handle, rights));
                        token
                    }
                    Err(err) => {
                        caller.data_mut().pending_file_pick_rights = None;
                        map_fs_err_code(err) as i64
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_pick_cancel",
            |mut caller: Caller<'_, AbiHostState>| -> i32 {
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                caller.data_mut().pending_file_pick_rights = None;
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).cancel_pick_file(session) } {
                    Ok(cancelled) => i32::from(cancelled),
                    Err(err) => map_fs_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_read",
            |mut caller: Caller<'_, AbiHostState>,
             token: i64,
             offset_raw: i64,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                if token <= 0 || offset_raw < 0 {
                    return -1;
                }
                let (Ok(start), Ok(cap)) = (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return -2;
                };
                let Some(end) = start.checked_add(cap) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data(&caller).len() {
                    return -2;
                }
                let offset = offset_raw as u64;
                let Ok(cap_u64) = u64::try_from(cap) else {
                    return -1;
                };
                if offset
                    .checked_add(cap_u64)
                    .and_then(|sum| i64::try_from(sum).ok())
                    .is_none()
                {
                    return -1;
                }
                let Some(&(_, handle, _)) = caller
                    .data()
                    .owned_file_handles
                    .iter()
                    .find(|(t, _, _)| *t == token)
                else {
                    return -7;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&*bridge_ptr).read_file_range(session, handle, offset, cap) };
                match res {
                    Ok(bytes) => {
                        if bytes.is_empty() {
                            return 0;
                        }
                        if bytes.len() > cap {
                            return -4;
                        }
                        let Some(copy_end) = start.checked_add(bytes.len()) else {
                            return -2;
                        };
                        mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(&bytes);
                        i32::try_from(bytes.len()).unwrap_or(-4)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            caller
                                .data_mut()
                                .owned_file_handles
                                .retain(|(t, _, _)| *t != token);
                        }
                        map_fs_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_write",
            |mut caller: Caller<'_, AbiHostState>, token: i64, ptr: i32, len_raw: i32| -> i32 {
                if token <= 0 {
                    return -1;
                }
                let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len_raw)) else {
                    return -2;
                };
                let Some(end) = start.checked_add(len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let payload = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    slice.to_vec()
                };
                let Some(&(_, handle, rights)) = caller
                    .data()
                    .owned_file_handles
                    .iter()
                    .find(|(t, _, _)| *t == token)
                else {
                    return -7;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe {
                    if rights == FileRights::Export {
                        (&mut *bridge_ptr).export_file(session, handle, &payload)
                    } else {
                        (&mut *bridge_ptr).write_file(session, handle, &payload)
                    }
                };
                match res {
                    Ok(()) => i32::try_from(payload.len()).unwrap_or(i32::MAX),
                    Err(err) => {
                        if err == FileError::Revoked {
                            caller
                                .data_mut()
                                .owned_file_handles
                                .retain(|(t, _, _)| *t != token);
                        }
                        map_fs_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_close",
            |mut caller: Caller<'_, AbiHostState>, token: i64| -> i32 {
                if token <= 0 {
                    return -1;
                }
                let Some(pos) = caller
                    .data()
                    .owned_file_handles
                    .iter()
                    .position(|(t, _, _)| *t == token)
                else {
                    return -7;
                };
                let (_, handle, _) = caller.data_mut().owned_file_handles.remove(pos);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                match res {
                    Ok(()) => 0,
                    Err(err) => map_fs_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_pick_open",
            |mut caller: Caller<'_, AbiHostState>, rights_raw: i32| -> i64 {
                if !caller.data().user_activated {
                    return -9;
                }
                let Ok(rights_u32) = u32::try_from(rights_raw) else {
                    return -1;
                };
                let Some(rights) = FileRights::from_u32(rights_u32) else {
                    return -1;
                };
                if rights == FileRights::Export {
                    return -5;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                }
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).start_pick_dir(session, rights) };
                match res {
                    Ok(DirPickPoll::Pending) => {
                        caller.data_mut().pending_dir_pick_rights = Some(rights);
                        0
                    }
                    Ok(DirPickPoll::Cancelled) => -8,
                    Ok(DirPickPoll::Ready(handle)) => {
                        let st = caller.data_mut();
                        let Some(next) = st.next_dir_token.checked_add(1) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_dir(session, handle) };
                            return -4;
                        };
                        let token = st.next_dir_token;
                        st.next_dir_token = next;
                        st.owned_dir_handles.push((token, handle, rights));
                        token
                    }
                    Err(err) => map_fs_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_pick_poll",
            |mut caller: Caller<'_, AbiHostState>| -> i64 {
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).poll_pick_dir(session) };
                match res {
                    Ok(DirPickPoll::Pending) => 0,
                    Ok(DirPickPoll::Cancelled) => {
                        caller.data_mut().pending_dir_pick_rights = None;
                        -8
                    }
                    Ok(DirPickPoll::Ready(handle)) => {
                        let Some(rights) = caller.data_mut().pending_dir_pick_rights.take() else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si no hay solicitud.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_dir(session, handle) };
                            return -7;
                        };
                        let st = caller.data_mut();
                        let Some(next) = st.next_dir_token.checked_add(1) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_dir(session, handle) };
                            return -4;
                        };
                        let token = st.next_dir_token;
                        st.next_dir_token = next;
                        st.owned_dir_handles.push((token, handle, rights));
                        token
                    }
                    Err(err) => {
                        caller.data_mut().pending_dir_pick_rights = None;
                        map_fs_err_code(err) as i64
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_pick_cancel",
            |mut caller: Caller<'_, AbiHostState>| -> i32 {
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                caller.data_mut().pending_dir_pick_rights = None;
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).cancel_pick_dir(session) } {
                    Ok(cancelled) => i32::from(cancelled),
                    Err(err) => map_fs_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_list",
            |mut caller: Caller<'_, AbiHostState>,
             dir_token: i64,
             sub_ptr: i32,
             sub_len_raw: i32,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                if dir_token <= 0 {
                    return -1;
                }
                let (Ok(sub_start), Ok(sub_len)) =
                    (usize::try_from(sub_ptr), usize::try_from(sub_len_raw))
                else {
                    return -2;
                };
                if sub_len > MAX_DIR_REL_PATH_BYTES {
                    return -3;
                }
                let Some(sub_end) = sub_start.checked_add(sub_len) else {
                    return -2;
                };
                let (Ok(out_start), Ok(out_cap)) =
                    (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return -2;
                };
                let Some(out_end) = out_start.checked_add(out_cap) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let subpath = {
                    let data = mem.data(&caller);
                    if out_end > data.len() {
                        return -2;
                    }
                    let Some(slice) = data.get(sub_start..sub_end) else {
                        return -2;
                    };
                    let Ok(s) = std::str::from_utf8(slice) else {
                        return -3;
                    };
                    s.to_owned()
                };
                let Some(&(_, dir_handle, _)) = caller
                    .data()
                    .owned_dir_handles
                    .iter()
                    .find(|(t, _, _)| *t == dir_token)
                else {
                    return -7;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&*bridge_ptr).list_dir(session, dir_handle, &subpath) };
                match res {
                    Ok(entries) => {
                        let Ok(encoded) = encode_dir_entries(&entries, out_cap) else {
                            return -4;
                        };
                        let Some(copy_end) = out_start.checked_add(encoded.len()) else {
                            return -2;
                        };
                        mem.data_mut(&mut caller)[out_start..copy_end].copy_from_slice(&encoded);
                        i32::try_from(encoded.len()).unwrap_or(-4)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            caller
                                .data_mut()
                                .owned_dir_handles
                                .retain(|(t, _, _)| *t != dir_token);
                        }
                        map_fs_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_open_file",
            |mut caller: Caller<'_, AbiHostState>,
             dir_token: i64,
             path_ptr: i32,
             path_len_raw: i32,
             rights_raw: i32|
             -> i64 {
                if dir_token <= 0 {
                    return -1;
                }
                let Ok(rights_u32) = u32::try_from(rights_raw) else {
                    return -1;
                };
                let Some(rights) = FileRights::from_u32(rights_u32) else {
                    return -1;
                };
                if rights == FileRights::Export {
                    return -5;
                }
                let (Ok(p_start), Ok(p_len)) =
                    (usize::try_from(path_ptr), usize::try_from(path_len_raw))
                else {
                    return -2;
                };
                if p_len > MAX_DIR_REL_PATH_BYTES {
                    return -3;
                }
                let Some(p_end) = p_start.checked_add(p_len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let rel_path = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(p_start..p_end) else {
                        return -2;
                    };
                    let Ok(s) = std::str::from_utf8(slice) else {
                        return -3;
                    };
                    s.to_owned()
                };
                let Some(&(_, dir_handle, _)) = caller
                    .data()
                    .owned_dir_handles
                    .iter()
                    .find(|(t, _, _)| *t == dir_token)
                else {
                    return -7;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe {
                    (&mut *bridge_ptr).open_dir_file(session, dir_handle, &rel_path, rights)
                };
                match res {
                    Ok(handle) => {
                        let st = caller.data_mut();
                        let Some(next) = st.next_file_token.checked_add(1) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                            return -4;
                        };
                        let token = st.next_file_token;
                        st.next_file_token = next;
                        st.owned_file_handles.push((token, handle, rights));
                        token
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            caller
                                .data_mut()
                                .owned_dir_handles
                                .retain(|(t, _, _)| *t != dir_token);
                        }
                        map_fs_err_code(err) as i64
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fs_dir_close",
            |mut caller: Caller<'_, AbiHostState>, dir_token: i64| -> i32 {
                if dir_token <= 0 {
                    return -1;
                }
                let Some(pos) = caller
                    .data()
                    .owned_dir_handles
                    .iter()
                    .position(|(t, _, _)| *t == dir_token)
                else {
                    return -7;
                };
                let (_, dir_handle, _) = caller.data_mut().owned_dir_handles.remove(pos);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).revoke_dir(session, dir_handle) };
                match res {
                    Ok(()) => 0,
                    Err(err) => map_fs_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "clipboard_read",
            |mut caller: Caller<'_, AbiHostState>, out_ptr: i32, out_cap_raw: i32| -> i32 {
                if !caller.data().user_activated {
                    return -9;
                }
                let (Ok(start), Ok(cap)) = (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                else {
                    return -2;
                };
                let Some(end) = start.checked_add(cap) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data(&caller).len() {
                    return -2;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                    return -6;
                };
                {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                }
                // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge` durante la llamada al host.
                let res = unsafe { (&*bridge_ptr).read_text(session) };
                match res {
                    Ok(text) => {
                        let bytes = text.as_bytes();
                        if bytes.len() > cap {
                            return -4;
                        }
                        if bytes.is_empty() {
                            return 0;
                        }
                        let Some(copy_end) = start.checked_add(bytes.len()) else {
                            return -2;
                        };
                        mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(bytes);
                        i32::try_from(bytes.len()).unwrap_or(-4)
                    }
                    Err(err) => map_clipboard_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "clipboard_write",
            |mut caller: Caller<'_, AbiHostState>, ptr: i32, len_raw: i32| -> i32 {
                if !caller.data().user_activated {
                    return -9;
                }
                let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len_raw)) else {
                    return -2;
                };
                if len > MAX_CLIPBOARD_BYTES {
                    return -4;
                }
                let Some(end) = start.checked_add(len) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let text = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    let Ok(s) = std::str::from_utf8(slice) else {
                        return -3;
                    };
                    if validate_clipboard_text(s, MAX_CLIPBOARD_BYTES).is_err() {
                        return -3;
                    }
                    s.to_owned()
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                    return -6;
                };
                {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                }
                // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).write_text(session, &text) };
                match res {
                    Ok(()) => i32::try_from(text.len()).unwrap_or(i32::MAX),
                    Err(err) => map_clipboard_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
