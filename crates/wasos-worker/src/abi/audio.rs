//! Hostcalls de audio (`audio_*`) de `wasos_v0`.

use super::{AbiHostState, guest_memory};
use wasmtime::{Caller, Linker};
use wasos_protocol::{
    ABI_MODULE, AbiError, AudioError, AudioFormat, AudioSampleFormat, AudioStreamId,
};

fn map_audio_err_code(err: AudioError) -> i32 {
    match err {
        AudioError::InvalidHandle | AudioError::InvalidArgument | AudioError::InvalidLimits => -1,
        AudioError::InvalidFormat | AudioError::MisalignedPcm => -3,
        AudioError::QuotaExceeded => -4,
        AudioError::WrongOwner => -5,
        AudioError::Unavailable => -6,
        AudioError::BufferFull => -7,
        AudioError::StreamNotFound => -8,
        AudioError::OutputFailed => -10,
    }
}

pub(super) fn register_audio_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_MODULE,
            "audio_open",
            |mut caller: Caller<'_, AbiHostState>,
             sample_rate_raw: i32,
             channels_raw: i32,
             sample_format_raw: i32,
             ring_buffer_raw: i32|
             -> i32 {
                let (Ok(sample_rate_hz), Ok(channels), Ok(fmt_u32), Ok(ring_buffer_bytes)) = (
                    u32::try_from(sample_rate_raw),
                    u8::try_from(channels_raw),
                    u32::try_from(sample_format_raw),
                    usize::try_from(ring_buffer_raw),
                ) else {
                    return -1;
                };
                let Some(sample_format) = AudioSampleFormat::from_u32(fmt_u32) else {
                    return -3;
                };
                let Ok(format) = AudioFormat::new(sample_rate_hz, channels, sample_format) else {
                    return -3;
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return -6;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                let res =
                    unsafe { (&mut *bridge_ptr).open_stream(session, format, ring_buffer_bytes) };
                match res {
                    Ok(stream) => {
                        let Ok(ret) = i32::try_from(stream.0) else {
                            // SAFETY: `HostBridgeScope` sigue vivo; cerramos el stream si no cabe en i32.
                            let _ = unsafe { (&mut *bridge_ptr).close_stream(session, stream) };
                            return -4;
                        };
                        caller.data_mut().owned_audio_streams.push(stream);
                        ret
                    }
                    Err(err) => map_audio_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "audio_write_pcm",
            |mut caller: Caller<'_, AbiHostState>,
             stream_raw: i32,
             ptr: i32,
             len_raw: i32|
             -> i32 {
                if stream_raw <= 0 {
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
                let pcm = {
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    slice.to_vec()
                };
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return -6;
                };
                let stream = AudioStreamId(stream_raw as u32);
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).write_pcm(session, stream, &pcm) };
                match res {
                    Ok(frames) => i32::try_from(frames).unwrap_or(i32::MAX),
                    Err(err) => map_audio_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "audio_clock_ms",
            |caller: Caller<'_, AbiHostState>, stream_raw: i32| -> i64 {
                if stream_raw <= 0 {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return -6;
                };
                let stream = AudioStreamId(stream_raw as u32);
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).clock_ms(session, stream) };
                match res {
                    Ok(ms) => ms.min(i64::MAX as u64) as i64,
                    Err(err) => map_audio_err_code(err) as i64,
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_MODULE,
            "audio_close",
            |mut caller: Caller<'_, AbiHostState>, stream_raw: i32| -> i32 {
                if stream_raw <= 0 {
                    return -1;
                }
                let session = caller.data().session;
                let Some(bridge_ptr) = caller.data().audio_bridge else {
                    return -6;
                };
                let stream = AudioStreamId(stream_raw as u32);
                // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                let res = unsafe { (&mut *bridge_ptr).close_stream(session, stream) };
                match res {
                    Ok(()) => {
                        caller
                            .data_mut()
                            .owned_audio_streams
                            .retain(|&s| s != stream);
                        0
                    }
                    Err(err) => map_audio_err_code(err),
                }
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
