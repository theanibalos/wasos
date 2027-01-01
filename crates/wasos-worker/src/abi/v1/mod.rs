//! Implementación de la ABI `wasos_v1` (20 imports estándar + 2 opcionales de hilos).

mod core_audio;
pub(super) mod gpu_media;
mod handles;
mod io_queue;

#[cfg(test)]
mod tests;

pub(crate) use handles::HandleTable;
pub(crate) use io_queue::IoQueueEngine;

use super::AbiHostState;
use wasmparser::ValType;
use wasmtime::Linker;
use wasos_abi::AbiStatus;
use wasos_protocol::{
    AbiError, AudioError, BlockError, FetchError, FileError, GpuError, GpuFileUploadError,
    InputError, LocalServerError, MediaError, StorageError, WsError,
};

/// Valida el nombre y la firma exacta de un import del módulo `wasos_v1`.
pub(crate) fn validate_v1_import(
    name: &str,
    params: &[ValType],
    results: &[ValType],
    threads_enabled: bool,
) -> bool {
    use ValType::{I32, I64};
    match name {
        // Cola asíncrona única (3)
        "io_submit" => params == [I32, I32] && results == [I32],
        "io_poll" => params == [I32, I32] && results == [I32],
        "io_cancel" => params == [I64] && results == [I32],

        // Handles uniformes (1)
        "handle_close" => params == [I64] && results == [I32],

        // Núcleo síncrono rápido (8)
        "surface_present" => params == [I32, I32, I32] && results == [I32],
        "input_poll" => params == [I32] && results == [I32],
        "input_capture" => params == [I32] && results == [I32],
        "gamepad_state" => params == [I32, I32] && results == [I32],
        "time_now_ms" => params.is_empty() && results == [I64],
        "random_get" => params == [I32, I32] && results == [I32],
        "log" => params == [I32, I32] && results == [I32],
        "nav_request" => params == [I32, I32, I32] && results == [I32],

        // GPU (5)
        "gpu_caps" => params == [I32, I32] && results == [I32],
        "gpu_create" => params == [I32, I32, I32] && results == [I64],
        "gpu_write" => params == [I64, I64, I32, I32, I32, I32] && results == [I32],
        "gpu_copy" => params == [I64, I64, I32, I32] && results == [I32],
        "gpu_submit" => params == [I32, I32, I32] && results == [I64],

        // Audio RT (2)
        "audio_write_pcm" => params == [I64, I32, I32] && results == [I32],
        "audio_clock_ms" => params == [I64] && results == [I64],

        // Media ruta caliente (1)
        "media_ctrl" => params == [I64, I32, I64, I32, I32] && results == [I32],

        // Hilos opcionales (2)
        "thread_spawn" | "thread_join" => threads_enabled && params == [I32] && results == [I32],

        _ => false,
    }
}

/// Indica si un import `wasos_v1` pertenece al conjunto `on_demand` (solo eventos).
pub(crate) fn is_event_only_v1_import(name: &str) -> bool {
    matches!(
        name,
        "surface_present" | "input_poll" | "input_capture" | "nav_request"
    )
}

/// Registra los 20 hostcalls estándar (+ 2 hilos) bajo el módulo `wasos_v1`.
pub(crate) fn register_v1_hostcalls(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    core_audio::register(linker)?;
    io_queue::register(linker)?;
    gpu_media::register(linker)?;
    Ok(())
}

pub(super) fn map_file_err(err: FileError) -> AbiStatus {
    match err {
        FileError::InvalidLimits => AbiStatus::InvalidArg,
        FileError::EscapeDenied | FileError::PermissionDenied | FileError::WrongOwner => {
            AbiStatus::PermissionDenied
        }
        FileError::SizeExceeded => AbiStatus::QuotaExceeded,
        FileError::Unavailable => AbiStatus::Unavailable,
        FileError::Revoked => AbiStatus::Closed,
        FileError::NotFound => AbiStatus::NotFound,
        FileError::Pending => AbiStatus::Busy,
        FileError::IoError => AbiStatus::IoError,
    }
}

pub(super) fn map_gpu_err(err: GpuError) -> AbiStatus {
    match err {
        GpuError::InvalidLimits
        | GpuError::InvalidArgument
        | GpuError::InvalidHandle
        | GpuError::ShaderInvalid
        | GpuError::MalformedCommandStream => AbiStatus::InvalidArg,
        GpuError::QuotaExceeded => AbiStatus::QuotaExceeded,
        GpuError::PermissionDenied => AbiStatus::PermissionDenied,
        GpuError::Unavailable | GpuError::DeviceUnavailable => AbiStatus::Unavailable,
        GpuError::RenderFailed => AbiStatus::IoError,
        GpuError::TimedOut => AbiStatus::Timeout,
    }
}

pub(super) fn map_gpu_upload_err(err: GpuFileUploadError) -> AbiStatus {
    match err {
        GpuFileUploadError::File(e) => map_file_err(e),
        GpuFileUploadError::Gpu(e) => map_gpu_err(e),
        GpuFileUploadError::ShortRead => AbiStatus::IoError,
    }
}

pub(super) fn map_input_err(err: InputError) -> AbiStatus {
    match err {
        InputError::InvalidLimits | InputError::InvalidEvent => AbiStatus::InvalidArg,
        InputError::NoFocus | InputError::NotFocused | InputError::HostDialogActive => {
            AbiStatus::PermissionDenied
        }
        InputError::QueueFull => AbiStatus::QuotaExceeded,
        InputError::Unavailable => AbiStatus::Unavailable,
    }
}

pub(super) fn map_media_err(err: MediaError) -> AbiStatus {
    match err {
        MediaError::InvalidLimits
        | MediaError::InvalidCodec
        | MediaError::InvalidPacket
        | MediaError::InvalidDimensions
        | MediaError::InvalidTrack
        | MediaError::InvalidTimeBase
        | MediaError::InvalidConfig
        | MediaError::InvalidState
        | MediaError::InvalidRange
        | MediaError::InvalidLease
        | MediaError::LeaseExpired
        | MediaError::LeaseAlreadyReleased => AbiStatus::InvalidArg,
        MediaError::StaleGeneration => AbiStatus::StaleGeneration,
        MediaError::BufferFull => AbiStatus::Busy,
        MediaError::EndOfStream => AbiStatus::Closed,
        MediaError::QuotaExceeded => AbiStatus::QuotaExceeded,
        MediaError::DecoderNotFound => AbiStatus::NotFound,
        MediaError::WrongOwner => AbiStatus::PermissionDenied,
        MediaError::Crashed => AbiStatus::IoError,
        MediaError::Unsupported => AbiStatus::Unsupported,
        MediaError::Unavailable => AbiStatus::Unavailable,
    }
}

pub(super) fn map_audio_err(err: AudioError) -> AbiStatus {
    match err {
        AudioError::InvalidHandle
        | AudioError::InvalidArgument
        | AudioError::InvalidLimits
        | AudioError::InvalidFormat
        | AudioError::MisalignedPcm => AbiStatus::InvalidArg,
        AudioError::QuotaExceeded => AbiStatus::QuotaExceeded,
        AudioError::WrongOwner => AbiStatus::PermissionDenied,
        AudioError::Unavailable => AbiStatus::Unavailable,
        AudioError::BufferFull => AbiStatus::Busy,
        AudioError::StreamNotFound => AbiStatus::NotFound,
        AudioError::OutputFailed => AbiStatus::IoError,
    }
}

pub(super) fn map_storage_err(err: StorageError) -> AbiStatus {
    match err {
        StorageError::InvalidLimits | StorageError::InvalidKey => AbiStatus::InvalidArg,
        StorageError::InvalidOrigin | StorageError::SymlinkDenied => AbiStatus::PermissionDenied,
        StorageError::QuotaExceeded
        | StorageError::KeyLimitReached
        | StorageError::OriginLimitReached
        | StorageError::ValueTooLarge => AbiStatus::QuotaExceeded,
        StorageError::NotFound => AbiStatus::NotFound,
        StorageError::Unavailable => AbiStatus::Unavailable,
        StorageError::CorruptedState | StorageError::IoError => AbiStatus::IoError,
    }
}

pub(super) fn map_fetch_err(err: FetchError) -> AbiStatus {
    match err {
        FetchError::InvalidLimits
        | FetchError::InvalidUrl
        | FetchError::InvalidMethod
        | FetchError::InvalidHeader
        | FetchError::ForbiddenHeader
        | FetchError::InvalidResponseMeta
        | FetchError::BodyNotAllowed => AbiStatus::InvalidArg,
        FetchError::NotFound => AbiStatus::NotFound,
        FetchError::RequestTooLarge | FetchError::ResponseTooLarge | FetchError::QuotaExceeded => {
            AbiStatus::QuotaExceeded
        }
        FetchError::UnauthorizedOrigin
        | FetchError::BlockedDestination
        | FetchError::WrongOwner => AbiStatus::PermissionDenied,
        FetchError::Unavailable => AbiStatus::Unavailable,
        FetchError::StaleGeneration => AbiStatus::StaleGeneration,
        FetchError::Cancelled => AbiStatus::Canceled,
        FetchError::Timeout => AbiStatus::Timeout,
        FetchError::TransportFailed => AbiStatus::IoError,
    }
}

pub(super) fn map_ws_err(err: WsError) -> AbiStatus {
    match err {
        WsError::InvalidLimits
        | WsError::InvalidUrl
        | WsError::InvalidFrame
        | WsError::InvalidMessage => AbiStatus::InvalidArg,
        WsError::NotFound => AbiStatus::NotFound,
        WsError::MessageTooLarge | WsError::QuotaExceeded => AbiStatus::QuotaExceeded,
        WsError::UnauthorizedOrigin | WsError::BlockedDestination | WsError::WrongOwner => {
            AbiStatus::PermissionDenied
        }
        WsError::Unavailable => AbiStatus::Unavailable,
        WsError::StaleGeneration => AbiStatus::StaleGeneration,
        WsError::Cancelled => AbiStatus::Canceled,
        WsError::Timeout => AbiStatus::Timeout,
        WsError::QueueFull => AbiStatus::Busy,
        WsError::Closed | WsError::NotOpen => AbiStatus::Closed,
        WsError::TransportFailed | WsError::HandshakeFailed => AbiStatus::IoError,
    }
}

pub(super) fn map_block_err(err: BlockError) -> AbiStatus {
    match err {
        BlockError::InvalidLimits
        | BlockError::InvalidRange
        | BlockError::InvalidContentRange
        | BlockError::SizeMismatch
        | BlockError::HashMismatch => AbiStatus::InvalidArg,
        BlockError::QuotaExceeded => AbiStatus::QuotaExceeded,
        BlockError::WrongOwner => AbiStatus::PermissionDenied,
        BlockError::Unavailable => AbiStatus::Unavailable,
        BlockError::StaleGeneration => AbiStatus::StaleGeneration,
        BlockError::NotFound => AbiStatus::NotFound,
        BlockError::Cancelled => AbiStatus::Canceled,
        BlockError::TransportFailed => AbiStatus::IoError,
    }
}

pub(super) fn map_local_server_err(err: LocalServerError) -> AbiStatus {
    match err {
        LocalServerError::InvalidLimits => AbiStatus::InvalidArg,
        LocalServerError::NotFound => AbiStatus::NotFound,
        LocalServerError::ChunkTooLarge | LocalServerError::QuotaExceeded => {
            AbiStatus::QuotaExceeded
        }
        LocalServerError::ForbiddenBindHost
        | LocalServerError::ForbiddenPort
        | LocalServerError::AirgapBlocked
        | LocalServerError::WrongOwner
        | LocalServerError::ConsentRequired => AbiStatus::PermissionDenied,
        LocalServerError::Unavailable => AbiStatus::Unavailable,
        LocalServerError::StaleGeneration => AbiStatus::StaleGeneration,
        LocalServerError::Closed => AbiStatus::Closed,
        LocalServerError::BindFailed | LocalServerError::IoFailed => AbiStatus::IoError,
    }
}
