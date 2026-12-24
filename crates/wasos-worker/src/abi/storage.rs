//! Hostcalls de almacenamiento persistente (`storage_*`) de `wasos_v0`.

use super::AbiHostState;
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, STORAGE_ABI_BUFFER_TOO_SMALL, STORAGE_ABI_INVALID_PTR,
    STORAGE_ABI_NOT_FOUND, STORAGE_ABI_UNAVAILABLE, STORAGE_KEY_MAX_BYTES,
};

pub(super) fn register_storage_hostcalls(
    linker: &mut Linker<AbiHostState>,
) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "storage_get",
            |mut caller: Caller<'_, AbiHostState>,
             key_ptr: i32,
             key_len: i32,
             out_ptr: i32,
             out_cap: i32|
             -> i32 {
                let (Ok(kptr), Ok(klen), Ok(optr), Ok(ocap)) = (
                    usize::try_from(key_ptr),
                    usize::try_from(key_len),
                    usize::try_from(out_ptr),
                    usize::try_from(out_cap),
                ) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                }
                let Some(kend) = kptr.checked_add(klen) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                if ocap > 0 && optr.checked_add(ocap).is_none() {
                    return STORAGE_ABI_INVALID_PTR;
                }
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                let mem_len = memory.data(&caller).len();
                if kend > mem_len || (ocap > 0 && optr + ocap > mem_len) {
                    return STORAGE_ABI_INVALID_PTR;
                }
                let key_bytes = match memory.data(&caller).get(kptr..kend) {
                    Some(b) => b.to_vec(),
                    None => return STORAGE_ABI_INVALID_PTR,
                };
                let Ok(key) = core::str::from_utf8(&key_bytes) else {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                };
                let Some(bridge_ptr) = caller.data().storage_bridge else {
                    return STORAGE_ABI_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                let val = match unsafe { (&*bridge_ptr).get(session, key) } {
                    Ok(Some(v)) => v,
                    Ok(None) => return STORAGE_ABI_NOT_FOUND,
                    Err(err) => return err.to_abi_code(),
                };
                let Ok(len_i32) = i32::try_from(val.len()) else {
                    return wasos_protocol::STORAGE_ABI_QUOTA;
                };
                // `out_cap == 0` permite consultar el tamaño antes de reservar.
                if ocap == 0 {
                    return len_i32;
                }
                if ocap < val.len() {
                    return STORAGE_ABI_BUFFER_TOO_SMALL;
                }
                if !val.is_empty() {
                    let Some(dst) = memory.data_mut(&mut caller).get_mut(optr..optr + val.len())
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    dst.copy_from_slice(&val);
                }
                len_i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "storage_set",
            |mut caller: Caller<'_, AbiHostState>,
             key_ptr: i32,
             key_len: i32,
             val_ptr: i32,
             val_len: i32|
             -> i32 {
                let (Ok(kptr), Ok(klen), Ok(vptr), Ok(vlen)) = (
                    usize::try_from(key_ptr),
                    usize::try_from(key_len),
                    usize::try_from(val_ptr),
                    usize::try_from(val_len),
                ) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                }
                let (Some(kend), Some(vend)) = (kptr.checked_add(klen), vptr.checked_add(vlen))
                else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                let data = memory.data(&caller);
                if kend > data.len() || (vlen > 0 && vend > data.len()) {
                    return STORAGE_ABI_INVALID_PTR;
                }
                let key_bytes = data[kptr..kend].to_vec();
                let val_bytes = if vlen > 0 {
                    data[vptr..vend].to_vec()
                } else {
                    Vec::new()
                };
                let Ok(key) = core::str::from_utf8(&key_bytes) else {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                };
                let Some(bridge_ptr) = caller.data().storage_bridge else {
                    return STORAGE_ABI_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).set(session, key, &val_bytes) } {
                    Ok(()) => wasos_protocol::STORAGE_ABI_OK,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "storage_delete",
            |mut caller: Caller<'_, AbiHostState>, key_ptr: i32, key_len: i32| -> i32 {
                let (Ok(kptr), Ok(klen)) = (usize::try_from(key_ptr), usize::try_from(key_len))
                else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                }
                let Some(kend) = kptr.checked_add(klen) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return STORAGE_ABI_INVALID_PTR;
                };
                let data = memory.data(&caller);
                if kend > data.len() {
                    return STORAGE_ABI_INVALID_PTR;
                }
                let key_bytes = data[kptr..kend].to_vec();
                let Ok(key) = core::str::from_utf8(&key_bytes) else {
                    return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                };
                let Some(bridge_ptr) = caller.data().storage_bridge else {
                    return STORAGE_ABI_UNAVAILABLE;
                };
                let session = caller.data().session;
                // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                match unsafe { (&mut *bridge_ptr).delete(session, key) } {
                    Ok(true) => 1,
                    Ok(false) => 0,
                    Err(err) => err.to_abi_code(),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
