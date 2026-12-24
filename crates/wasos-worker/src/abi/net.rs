//! Hostcalls de red (`fetch_*` y `ws_*`) de `wasos_v0`.

use super::{AbiHostState, guest_bytes, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, FETCH_MAX_BODY_BYTES, FETCH_MAX_HEADER_NAME_BYTES,
    FETCH_MAX_HEADER_VALUE_BYTES, FETCH_MAX_HEADERS, FETCH_MAX_INFLIGHT_PER_SESSION,
    FETCH_MAX_INFLIGHT_TOTAL, FETCH_MAX_TIMEOUT_MS, FETCH_MAX_URL_BYTES, FETCH_META_HEADER_BYTES,
    FetchError, FetchLimits, FetchMethod, FetchPoll, FetchRequest, FetchRequestId,
    FetchResponseMeta, WS_MAX_MESSAGE_BYTES, WS_MAX_URL_BYTES, WsChannelId, WsError, WsMessage,
    WsMessageKind, WsPoll,
};

fn map_ws_err_code(err: WsError) -> i32 {
    match err {
        WsError::InvalidLimits
        | WsError::InvalidUrl
        | WsError::InvalidFrame
        | WsError::InvalidMessage
        | WsError::NotFound => -1,
        WsError::MessageTooLarge => -3,
        WsError::QuotaExceeded => -4,
        WsError::UnauthorizedOrigin | WsError::BlockedDestination | WsError::WrongOwner => -5,
        WsError::Unavailable => -6,
        WsError::StaleGeneration => -7,
        WsError::Cancelled => -8,
        WsError::Timeout => -9,
        WsError::TransportFailed | WsError::HandshakeFailed => -10,
        WsError::QueueFull => -11,
        WsError::Closed | WsError::NotOpen => -12,
    }
}

fn map_fetch_err_code(err: FetchError) -> i32 {
    match err {
        FetchError::InvalidLimits
        | FetchError::InvalidUrl
        | FetchError::InvalidMethod
        | FetchError::InvalidHeader
        | FetchError::ForbiddenHeader
        | FetchError::InvalidResponseMeta
        | FetchError::BodyNotAllowed
        | FetchError::NotFound => -1,
        FetchError::RequestTooLarge | FetchError::ResponseTooLarge => -3,
        FetchError::QuotaExceeded => -4,
        FetchError::UnauthorizedOrigin
        | FetchError::BlockedDestination
        | FetchError::WrongOwner => -5,
        FetchError::Unavailable => -6,
        FetchError::StaleGeneration => -7,
        FetchError::Cancelled => -8,
        FetchError::Timeout => -9,
        FetchError::TransportFailed => -10,
    }
}

pub(super) fn register_net_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "fetch_start",
            |mut caller: Caller<'_, AbiHostState>,
             method_raw: i32,
             url_ptr: i32,
             url_len: i32,
             body_ptr: i32,
             body_len: i32|
             -> i64 {
                let Ok(method_u32) = u32::try_from(method_raw) else {
                    return -1;
                };
                let Some(method) = FetchMethod::from_u32(method_u32) else {
                    return -1;
                };
                let Ok(url_len_usize) = usize::try_from(url_len) else {
                    return -2;
                };
                if url_len_usize == 0 || url_len_usize > FETCH_MAX_URL_BYTES {
                    return -1;
                }
                let Ok(body_len_usize) = usize::try_from(body_len) else {
                    return -2;
                };
                if body_len_usize > FETCH_MAX_BODY_BYTES {
                    return -3;
                }
                let Some(url_slice) = guest_bytes(&mut caller, url_ptr, url_len) else {
                    return -2;
                };
                let Ok(url_str) = std::str::from_utf8(url_slice) else {
                    return -1;
                };
                let url_owned = url_str.to_owned();
                let body = if body_len_usize == 0 {
                    Vec::new()
                } else {
                    let Some(slice) = guest_bytes(&mut caller, body_ptr, body_len) else {
                        return -2;
                    };
                    slice.to_vec()
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fetch_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                let url = match unsafe { (&*bridge_ptr).resolve_url(session, &url_owned) } {
                    Ok(u) => u,
                    Err(err) => return map_fetch_err_code(err) as i64,
                };
                let req = FetchRequest::new(url, method, Vec::new(), body);
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).start_fetch(session, req) };
                match res {
                    Ok(req_id) => {
                        let Ok(ret) = i64::try_from(req_id.0) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; cancelamos si no cabe en i64.
                            let _ = unsafe { (&mut *bridge_ptr).cancel_fetch(session, req_id) };
                            return -4;
                        };
                        caller.data_mut().owned_fetch_requests.push(req_id);
                        ret
                    }
                    Err(err) => map_fetch_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fetch_poll",
            |mut caller: Caller<'_, AbiHostState>,
             req_id_raw: i64,
             out_ptr: i32,
             out_cap_raw: i32|
             -> i32 {
                if req_id_raw <= 0 {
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
                if cap < FETCH_META_HEADER_BYTES {
                    return -3;
                }
                let req_id = FetchRequestId(req_id_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fetch_bridge else {
                    return -6;
                };
                let max_body = cap.saturating_sub(FETCH_META_HEADER_BYTES);
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).poll_fetch(session, req_id, max_body) };
                match res {
                    Ok(FetchPoll::Pending) => 0,
                    Ok(FetchPoll::Ready {
                        status,
                        content_type,
                        body,
                    }) => {
                        caller
                            .data_mut()
                            .owned_fetch_requests
                            .retain(|&r| r != req_id);
                        let encode_limits = FetchLimits {
                            max_url_bytes: FETCH_MAX_URL_BYTES,
                            max_headers: FETCH_MAX_HEADERS,
                            max_header_name_bytes: FETCH_MAX_HEADER_NAME_BYTES,
                            max_header_value_bytes: FETCH_MAX_HEADER_VALUE_BYTES,
                            max_request_body_bytes: FETCH_MAX_BODY_BYTES,
                            max_response_body_bytes: FETCH_MAX_BODY_BYTES,
                            max_inflight_per_session: FETCH_MAX_INFLIGHT_PER_SESSION,
                            max_inflight_total: FETCH_MAX_INFLIGHT_TOTAL,
                            timeout_ms: FETCH_MAX_TIMEOUT_MS,
                        };
                        let Ok(meta) = FetchResponseMeta::new(
                            status,
                            content_type,
                            body.len() as u64,
                            &encode_limits,
                        ) else {
                            return -1;
                        };
                        let Ok(meta_bytes) = meta.encode() else {
                            return -1;
                        };
                        let Some(total) = meta_bytes.len().checked_add(body.len()) else {
                            return -3;
                        };
                        if total > cap {
                            return -3;
                        }
                        let Some(copy_end) = start.checked_add(total) else {
                            return -2;
                        };
                        if copy_end > mem.data(&caller).len() {
                            return -2;
                        }
                        let data = mem.data_mut(&mut caller);
                        let meta_end = start + meta_bytes.len();
                        data[start..meta_end].copy_from_slice(&meta_bytes);
                        data[meta_end..copy_end].copy_from_slice(&body);
                        i32::try_from(total).unwrap_or(-3)
                    }
                    Ok(FetchPoll::Failed(err)) => {
                        caller
                            .data_mut()
                            .owned_fetch_requests
                            .retain(|&r| r != req_id);
                        map_fetch_err_code(err)
                    }
                    Err(err) => {
                        if err != FetchError::WrongOwner {
                            caller
                                .data_mut()
                                .owned_fetch_requests
                                .retain(|&r| r != req_id);
                        }
                        map_fetch_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "fetch_cancel",
            |mut caller: Caller<'_, AbiHostState>, req_id_raw: i64| -> i32 {
                if req_id_raw <= 0 {
                    return -1;
                }
                let req_id = FetchRequestId(req_id_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().fetch_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).cancel_fetch(session, req_id) };
                match res {
                    Ok(cancelled) => {
                        caller
                            .data_mut()
                            .owned_fetch_requests
                            .retain(|&r| r != req_id);
                        i32::from(cancelled)
                    }
                    Err(err) => map_fetch_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "ws_open",
            |mut caller: Caller<'_, AbiHostState>, url_ptr: i32, url_len: i32| -> i64 {
                if url_ptr < 0 || url_len < 0 {
                    return -1;
                }
                let url_len = url_len as usize;
                if url_len == 0 || url_len > WS_MAX_URL_BYTES {
                    return -1;
                }
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                let mut url_bytes = vec![0u8; url_len];
                if mem.read(&caller, url_ptr as usize, &mut url_bytes).is_err() {
                    return -2;
                }
                let Ok(raw_url) = std::str::from_utf8(&url_bytes) else {
                    return -1;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().ws_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                let url = match unsafe { (&*bridge_ptr).resolve_url(session, raw_url) } {
                    Ok(u) => u,
                    Err(err) => return map_ws_err_code(err) as i64,
                };
                // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).open_ws(session, url) };
                match res {
                    Ok(ch_id) => {
                        let Ok(signed) = i64::try_from(ch_id.0) else {
                            // SAFETY: `bridge_ptr` sigue siendo válido.
                            let _ = unsafe { (&mut *bridge_ptr).close_ws(session, ch_id) };
                            return -4;
                        };
                        caller.data_mut().owned_ws_channels.push(ch_id);
                        signed
                    }
                    Err(err) => map_ws_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "ws_send",
            |mut caller: Caller<'_, AbiHostState>,
             ch_raw: i64,
             kind_raw: i32,
             ptr: i32,
             len: i32|
             -> i32 {
                if ch_raw <= 0 || ptr < 0 || len < 0 {
                    return -1;
                }
                let Ok(kind) = WsMessageKind::from_i32(kind_raw) else {
                    return -1;
                };
                let len = len as usize;
                if len > WS_MAX_MESSAGE_BYTES {
                    return -3;
                }
                let mut payload = vec![0u8; len];
                if len > 0 {
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if mem.read(&caller, ptr as usize, &mut payload).is_err() {
                        return -2;
                    }
                }
                let ch_id = WsChannelId(ch_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().ws_bridge else {
                    return -6;
                };
                let msg = WsMessage { kind, payload };
                // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).send_ws(session, ch_id, msg) } {
                    Ok(()) => 0,
                    Err(err) => {
                        if matches!(
                            err,
                            WsError::Closed | WsError::StaleGeneration | WsError::Cancelled
                        ) {
                            caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                        }
                        map_ws_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "ws_recv",
            |mut caller: Caller<'_, AbiHostState>,
             ch_raw: i64,
             out_ptr: i32,
             out_cap: i32|
             -> i32 {
                if ch_raw <= 0 || out_ptr < 0 || out_cap < 0 {
                    return -1;
                }
                let out_cap = out_cap as usize;
                if out_cap == 0 {
                    return -3;
                }
                let max_payload = out_cap - 1;
                let ch_id = WsChannelId(ch_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().ws_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).recv_ws(session, ch_id, max_payload) };
                match res {
                    Ok(WsPoll::Pending) => 0,
                    Ok(WsPoll::Closed) => {
                        caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                        -12
                    }
                    Ok(WsPoll::Message(msg)) => {
                        let total = match 1usize.checked_add(msg.payload.len()) {
                            Some(n) if n <= out_cap => n,
                            _ => return -3,
                        };
                        let Ok(signed_len) = i32::try_from(total) else {
                            return -3;
                        };
                        let Some(mem) = guest_memory(&mut caller) else {
                            return -2;
                        };
                        let mut wire = Vec::with_capacity(total);
                        wire.push(msg.kind.as_u8());
                        wire.extend_from_slice(&msg.payload);
                        if mem.write(&mut caller, out_ptr as usize, &wire).is_err() {
                            return -2;
                        }
                        signed_len
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            WsError::Closed
                                | WsError::StaleGeneration
                                | WsError::Cancelled
                                | WsError::InvalidFrame
                                | WsError::InvalidMessage
                                | WsError::TransportFailed
                                | WsError::HandshakeFailed
                        ) {
                            caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                        }
                        map_ws_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "ws_close",
            |mut caller: Caller<'_, AbiHostState>, ch_raw: i64| -> i32 {
                if ch_raw <= 0 {
                    return -1;
                }
                let ch_id = WsChannelId(ch_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().ws_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).close_ws(session, ch_id) } {
                    Ok(closed) => {
                        caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                        i32::from(closed)
                    }
                    Err(err) => map_ws_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
