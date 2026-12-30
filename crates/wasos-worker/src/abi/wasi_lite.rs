//! Shim opcional `wasi-lite` (`wasi_snapshot_preview1`) sin autoridad ambiental (WASI01).
//!
//! Solo se habilita explícitamente mediante `AbiLimits::with_wasi_lite(true)`.
//! Cualquier import de sistema de archivos ambiental (`path_*`, `fd_open`, `fd_read`, ...),
//! red ambiental (`sock_*`) o firma inválida sigue rechazándose en `ValidatedAbiModule`.

use super::{AbiHostState, guest_memory_len, guest_read_vec, guest_write_slice};
use std::fmt;
use wasmparser::ValType;
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    AbiError, WASI_CLOCK_MONOTONIC, WASI_CLOCK_REALTIME, WASI_ERRNO_BADF, WASI_ERRNO_FAULT,
    WASI_ERRNO_INVAL, WASI_ERRNO_IO, WASI_ERRNO_SUCCESS, WASI_LITE_MAX_IOVS,
    WASI_LITE_MAX_RANDOM_BYTES, WASI_LITE_MODULE, WASI_STDERR_FD, WASI_STDOUT_FD,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WasiProcExit(pub i32);

impl fmt::Display for WasiProcExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "wasi proc_exit({})", self.0)
    }
}

impl std::error::Error for WasiProcExit {}

pub(super) fn is_allowed_wasi_lite_import(
    name: &str,
    params: &[ValType],
    results: &[ValType],
) -> bool {
    match name {
        "clock_time_get" => {
            params == [ValType::I32, ValType::I64, ValType::I32] && results == [ValType::I32]
        }
        "fd_write" => {
            params == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                && results == [ValType::I32]
        }
        "random_get" => params == [ValType::I32, ValType::I32] && results == [ValType::I32],
        "args_sizes_get" | "environ_sizes_get" => {
            params == [ValType::I32, ValType::I32] && results == [ValType::I32]
        }
        "args_get" | "environ_get" => {
            params == [ValType::I32, ValType::I32] && results == [ValType::I32]
        }
        "proc_exit" => params == [ValType::I32] && results.is_empty(),
        _ => false,
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) fn fill_csprng(buf: &mut [u8]) -> Result<(), u16> {
    let mut offset = 0usize;
    while offset < buf.len() {
        let rem = buf.len() - offset;
        // SAFETY: `buf[offset..]` es memoria válida escribible con longitud `rem`.
        // `SYS_getrandom` está permitido en `sandbox.rs` sin relajar seccomp.
        let rc = unsafe { libc::getrandom(buf[offset..].as_mut_ptr().cast(), rem, 0) };
        if rc > 0 {
            offset += rc as usize;
        } else if rc == 0 {
            return Err(WASI_ERRNO_IO);
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(WASI_ERRNO_IO);
        }
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn fill_csprng(_buf: &mut [u8]) -> Result<(), u16> {
    Err(wasos_protocol::WASI_ERRNO_NOSYS)
}

pub(super) fn check_ptr_range(caller: &mut Caller<'_, AbiHostState>, ptr: i32, len: usize) -> bool {
    let Some(mem_len) = guest_memory_len(caller) else {
        return false;
    };
    let Ok(start) = usize::try_from(ptr) else {
        return false;
    };
    start.checked_add(len).is_some_and(|end| end <= mem_len)
}

pub(super) fn register_wasi_lite_hostcalls(
    linker: &mut Linker<AbiHostState>,
    enabled: bool,
) -> Result<(), AbiError> {
    if !enabled {
        return Ok(());
    }

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "clock_time_get",
            |mut caller: Caller<'_, AbiHostState>,
             clock_id: i32,
             _precision: i64,
             ret_ptr: i32|
             -> i32 {
                let Ok(id) = u32::try_from(clock_id) else {
                    return i32::from(WASI_ERRNO_INVAL);
                };
                if id != WASI_CLOCK_REALTIME && id != WASI_CLOCK_MONOTONIC {
                    return i32::from(WASI_ERRNO_INVAL);
                }
                let ns = caller.data().now_ms.saturating_mul(1_000_000);
                if !guest_write_slice(&mut caller, ret_ptr, &ns.to_le_bytes()) {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "fd_write",
            |mut caller: Caller<'_, AbiHostState>,
             fd: i32,
             iovs_ptr: i32,
             iovs_len: i32,
             nwritten_ptr: i32|
             -> i32 {
                let Ok(fd_u32) = u32::try_from(fd) else {
                    return i32::from(WASI_ERRNO_BADF);
                };
                if fd_u32 != WASI_STDOUT_FD && fd_u32 != WASI_STDERR_FD {
                    return i32::from(WASI_ERRNO_BADF);
                }
                let Ok(count) = usize::try_from(iovs_len) else {
                    return i32::from(WASI_ERRNO_INVAL);
                };
                if count > WASI_LITE_MAX_IOVS {
                    return i32::from(WASI_ERRNO_INVAL);
                }
                if !check_ptr_range(&mut caller, nwritten_ptr, 4) {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                let Some(iovs_bytes_len) = count.checked_mul(8) else {
                    return i32::from(WASI_ERRNO_FAULT);
                };
                let Some(iovs_raw) = guest_read_vec(&mut caller, iovs_ptr, iovs_bytes_len) else {
                    return i32::from(WASI_ERRNO_FAULT);
                };

                let (max_log_bytes, max_logs, current_logs) = {
                    let st = caller.data();
                    (
                        st.limits.max_log_bytes,
                        st.limits.max_logs_per_frame,
                        st.logs.len(),
                    )
                };

                let mut combined = Vec::new();
                for chunk in iovs_raw.chunks_exact(8) {
                    let buf_ptr = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let buf_len =
                        u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
                    if buf_len == 0 {
                        continue;
                    }
                    let Some(new_total) = combined.len().checked_add(buf_len) else {
                        return i32::from(WASI_ERRNO_INVAL);
                    };
                    if new_total > max_log_bytes {
                        return i32::from(WASI_ERRNO_INVAL);
                    }
                    let Ok(ptr_i32) = i32::try_from(buf_ptr) else {
                        return i32::from(WASI_ERRNO_FAULT);
                    };
                    let Some(data) = guest_read_vec(&mut caller, ptr_i32, buf_len) else {
                        return i32::from(WASI_ERRNO_FAULT);
                    };
                    combined.extend_from_slice(&data);
                }

                let total_bytes = combined.len();
                if total_bytes > 0 {
                    let Ok(text) = std::str::from_utf8(&combined) else {
                        return i32::from(WASI_ERRNO_INVAL);
                    };
                    if text
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                    {
                        return i32::from(WASI_ERRNO_INVAL);
                    }
                    let mut lines = Vec::new();
                    for raw_line in text.split('\n') {
                        let clean = raw_line.strip_suffix('\r').unwrap_or(raw_line);
                        if !clean.is_empty() {
                            lines.push(clean.to_owned());
                        }
                    }
                    if current_logs.saturating_add(lines.len()) > max_logs {
                        return i32::from(WASI_ERRNO_IO);
                    }
                    caller.data_mut().logs.extend(lines);
                }

                let written = (total_bytes as u32).to_le_bytes();
                if !guest_write_slice(&mut caller, nwritten_ptr, &written) {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "random_get",
            |mut caller: Caller<'_, AbiHostState>, buf_ptr: i32, buf_len: i32| -> i32 {
                let Ok(len) = usize::try_from(buf_len) else {
                    return i32::from(WASI_ERRNO_INVAL);
                };
                if len > WASI_LITE_MAX_RANDOM_BYTES {
                    return i32::from(WASI_ERRNO_INVAL);
                }
                if !check_ptr_range(&mut caller, buf_ptr, len) {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                if len == 0 {
                    return i32::from(WASI_ERRNO_SUCCESS);
                }
                let mut tmp = vec![0u8; len];
                if let Err(errno) = fill_csprng(&mut tmp) {
                    tmp.fill(0);
                    return i32::from(errno);
                }
                let ok = guest_write_slice(&mut caller, buf_ptr, &tmp);
                tmp.fill(0);
                if !ok {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "args_sizes_get",
            |mut caller: Caller<'_, AbiHostState>, argc_ptr: i32, argv_buf_size_ptr: i32| -> i32 {
                if !check_ptr_range(&mut caller, argc_ptr, 4)
                    || !check_ptr_range(&mut caller, argv_buf_size_ptr, 4)
                {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                let zero = 0u32.to_le_bytes();
                let _ = guest_write_slice(&mut caller, argc_ptr, &zero);
                let _ = guest_write_slice(&mut caller, argv_buf_size_ptr, &zero);
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "args_get",
            |mut caller: Caller<'_, AbiHostState>, argv_ptr: i32, argv_buf_ptr: i32| -> i32 {
                if !check_ptr_range(&mut caller, argv_ptr, 0)
                    || !check_ptr_range(&mut caller, argv_buf_ptr, 0)
                {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "environ_sizes_get",
            |mut caller: Caller<'_, AbiHostState>,
             environc_ptr: i32,
             environ_buf_size_ptr: i32|
             -> i32 {
                if !check_ptr_range(&mut caller, environc_ptr, 4)
                    || !check_ptr_range(&mut caller, environ_buf_size_ptr, 4)
                {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                let zero = 0u32.to_le_bytes();
                let _ = guest_write_slice(&mut caller, environc_ptr, &zero);
                let _ = guest_write_slice(&mut caller, environ_buf_size_ptr, &zero);
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "environ_get",
            |mut caller: Caller<'_, AbiHostState>, environ_ptr: i32, environ_buf_ptr: i32| -> i32 {
                if !check_ptr_range(&mut caller, environ_ptr, 0)
                    || !check_ptr_range(&mut caller, environ_buf_ptr, 0)
                {
                    return i32::from(WASI_ERRNO_FAULT);
                }
                i32::from(WASI_ERRNO_SUCCESS)
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            WASI_LITE_MODULE,
            "proc_exit",
            |mut caller: Caller<'_, AbiHostState>, rval: i32| -> Result<(), wasmtime::Error> {
                caller.data_mut().wasi_exit_code = Some(rval);
                Err(wasmtime::Error::from(WasiProcExit(rval)))
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
