//! Hostcalls de recursos por bloques (`resource_*`) de `wasos_v0`.

use super::{AbiHostState, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, ABI_RESOURCE_INFO_BYTES, AbiError, BlockError, ByteRange, ReadPoll, ReadRequestId,
    ResourceId,
};

fn map_block_err_code(err: BlockError) -> i32 {
    match err {
        BlockError::InvalidLimits | BlockError::InvalidRange => -1,
        BlockError::InvalidContentRange | BlockError::SizeMismatch | BlockError::HashMismatch => -3,
        BlockError::QuotaExceeded => -4,
        BlockError::WrongOwner => -5,
        BlockError::Unavailable => -6,
        BlockError::StaleGeneration => -7,
        BlockError::NotFound => -8,
        BlockError::Cancelled => -9,
        BlockError::TransportFailed => -10,
    }
}

pub(super) fn register_block_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "resource_info",
            |mut caller: Caller<'_, AbiHostState>, index_raw: i32, out_ptr: i32| -> i32 {
                let Ok(index) = usize::try_from(index_raw) else {
                    return -1;
                };
                let Ok(start) = usize::try_from(out_ptr) else {
                    return -2;
                };
                let Some(end) = start.checked_add(ABI_RESOURCE_INFO_BYTES) else {
                    return -2;
                };
                let Some(mem) = guest_memory(&mut caller) else {
                    return -2;
                };
                if end > mem.data(&caller).len() {
                    return -2;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().resource_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                let res = unsafe { (&*bridge_ptr).resource_info(session, index) };
                match res {
                    Ok(Some(info)) => {
                        let encoded = info.encode();
                        mem.data_mut(&mut caller)[start..end].copy_from_slice(&encoded);
                        1
                    }
                    Ok(None) => 0,
                    Err(err) => map_block_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "resource_read_start",
            |mut caller: Caller<'_, AbiHostState>,
             res_id_raw: i64,
             offset_raw: i64,
             len_raw: i32|
             -> i64 {
                if res_id_raw <= 0 || offset_raw < 0 || len_raw <= 0 {
                    return -1;
                }
                let offset = offset_raw as u64;
                let len = len_raw as u64;
                let Some(end) = offset.checked_add(len - 1) else {
                    return -1;
                };
                let Ok(range) = ByteRange::new(offset, end) else {
                    return -1;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().resource_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                let res = unsafe {
                    (&mut *bridge_ptr).start_read(session, ResourceId(res_id_raw as u64), range)
                };
                match res {
                    Ok(req) => {
                        let Ok(ret) = i64::try_from(req.0) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; cancelamos la lectura si no cabe en i64.
                            let _ = unsafe { (&mut *bridge_ptr).cancel_read(session, req) };
                            return -4;
                        };
                        caller.data_mut().owned_read_requests.push(req);
                        ret
                    }
                    Err(err) => map_block_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "resource_read_poll",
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
                if cap == 0 {
                    return -3;
                }
                let req = ReadRequestId(req_id_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().resource_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).poll_read(session, req, cap) };
                match res {
                    Ok(ReadPoll::Pending) => 0,
                    Ok(ReadPoll::Ready(bytes)) => {
                        caller.data_mut().owned_read_requests.retain(|&r| r != req);
                        let Some(copy_end) = start.checked_add(bytes.len()) else {
                            return -2;
                        };
                        if bytes.len() > cap || copy_end > mem.data(&caller).len() {
                            return -3;
                        }
                        mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(&bytes);
                        i32::try_from(bytes.len()).unwrap_or(-3)
                    }
                    Err(err) => {
                        if !matches!(err, BlockError::SizeMismatch | BlockError::WrongOwner) {
                            caller.data_mut().owned_read_requests.retain(|&r| r != req);
                        }
                        map_block_err_code(err)
                    }
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "resource_read_cancel",
            |mut caller: Caller<'_, AbiHostState>, req_id_raw: i64| -> i32 {
                if req_id_raw <= 0 {
                    return -1;
                }
                let req = ReadRequestId(req_id_raw as u64);
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().resource_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).cancel_read(session, req) };
                match res {
                    Ok(cancelled) => {
                        caller.data_mut().owned_read_requests.retain(|&r| r != req);
                        i32::from(cancelled)
                    }
                    Err(err) => map_block_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
