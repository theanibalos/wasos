//! Enmarcado RPC v2 entre proceso padre y subproceso aislado `wasos_v1` (IPC01).
//!
//! Layout fijo little-endian de cabecera (20 bytes):
//! - `[0..2]`   `version`: `u16` (`ABI_IPC_VERSION = 2`)
//! - `[2]`      `class`: `u8` (`1 = Control`, `2 = BulkData`)
//! - `[3]`      `kind`: `u8` (`1 = HostCommand`, `2 = HostReply`, `3 = BridgeCall`, `4 = BridgeReply`)
//! - `[4..6]`   `op`: `u16`
//! - `[6..8]`   `flags`: `u16` (debe ser `0`)
//! - `[8..16]`  `correlation_id`: `u64` (debe ser `!= 0`)
//! - `[16..20]` `payload_len`: `u32`

use std::{
    error::Error,
    fmt,
    io::{self, Read, Write},
};
use wasos_protocol::{AbiEvent, AbiEventKind, SessionId};

pub const ABI_IPC_VERSION: u16 = 2;
pub const ABI_IPC_HEADER_BYTES: usize = 20;
pub const MAX_ABI_IPC_BYTES: usize = 66 * 1024 * 1024;
/// Tope ampliado solo para tramas de arranque/precompilación AOT (`OP_SPAWN`, `OP_REP_SPAWN_OK`, `OP_REP_PRECOMPILE_OK`).
pub const MAX_ABI_AOT_IPC_BYTES: usize = wasos_protocol::ABI_MAX_MODULE_BYTES
    + wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES
    + 4 * 1024 * 1024;
pub const MAX_ABI_CONTROL_PAYLOAD_BYTES: usize = 64 * 1024;
pub const MAX_ABI_BULK_PAYLOAD_BYTES: usize = MAX_ABI_IPC_BYTES - ABI_IPC_HEADER_BYTES;

pub const fn max_ipc_bytes_for(kind: AbiRpcKind, op: u16) -> usize {
    match (kind, op) {
        (AbiRpcKind::BridgeCall, OP_BRIDGE_GPU_SUBMIT | OP_BRIDGE_GPU_SUBMIT_TRACKED) => {
            ABI_IPC_HEADER_BYTES + wasos_protocol::GPU_MAX_CMD_BYTES
        }
        (AbiRpcKind::HostCommand, OP_SPAWN)
        | (AbiRpcKind::HostReply, OP_REP_SPAWN_OK)
        | (AbiRpcKind::HostReply, OP_REP_PRECOMPILE_OK) => MAX_ABI_AOT_IPC_BYTES,
        _ => MAX_ABI_IPC_BYTES,
    }
}

pub const OP_SPAWN: u16 = 1;
pub const OP_STEP: u16 = 2;
pub const OP_DESTROY: u16 = 3;
pub const OP_PRECOMPILE_AOT: u16 = 4;

pub const OP_REP_SPAWN_OK: u16 = 1;
pub const OP_REP_FRAME_OK: u16 = 2;
pub const OP_REP_DESTROY_OK: u16 = 3;
pub const OP_REP_ERR: u16 = 4;
pub const OP_REP_PRECOMPILE_OK: u16 = 5;

pub const OP_BRIDGE_PROBE: u16 = 0x0100;
pub const OP_BRIDGE_UNAVAILABLE: u16 = 0x0101;
pub const OP_BRIDGE_ACTIVATION_PROBE: u16 = 0x0102;

pub const OP_BRIDGE_RESOURCE_INFO: u16 = 0x0200;
pub const OP_BRIDGE_RESOURCE_READ_START: u16 = 0x0201;
pub const OP_BRIDGE_RESOURCE_READ_POLL: u16 = 0x0202;
pub const OP_BRIDGE_RESOURCE_READ_CANCEL: u16 = 0x0203;

pub fn encode_block_error(err: wasos_protocol::BlockError) -> u8 {
    use wasos_protocol::BlockError;
    match err {
        BlockError::InvalidLimits => 1,
        BlockError::InvalidRange => 2,
        BlockError::InvalidContentRange => 3,
        BlockError::SizeMismatch => 4,
        BlockError::HashMismatch => 5,
        BlockError::QuotaExceeded => 6,
        BlockError::TransportFailed => 7,
        BlockError::WrongOwner => 8,
        BlockError::StaleGeneration => 9,
        BlockError::NotFound => 10,
        BlockError::Cancelled => 11,
        BlockError::Unavailable => 12,
    }
}

pub fn decode_block_error(code: u8) -> Option<wasos_protocol::BlockError> {
    use wasos_protocol::BlockError;
    match code {
        1 => Some(BlockError::InvalidLimits),
        2 => Some(BlockError::InvalidRange),
        3 => Some(BlockError::InvalidContentRange),
        4 => Some(BlockError::SizeMismatch),
        5 => Some(BlockError::HashMismatch),
        6 => Some(BlockError::QuotaExceeded),
        7 => Some(BlockError::TransportFailed),
        8 => Some(BlockError::WrongOwner),
        9 => Some(BlockError::StaleGeneration),
        10 => Some(BlockError::NotFound),
        11 => Some(BlockError::Cancelled),
        12 => Some(BlockError::Unavailable),
        _ => None,
    }
}

pub const OP_BRIDGE_AUDIO_OPEN: u16 = 0x0300;
pub const OP_BRIDGE_AUDIO_WRITE: u16 = 0x0301;
pub const OP_BRIDGE_AUDIO_CLOCK: u16 = 0x0302;
pub const OP_BRIDGE_AUDIO_CLOSE: u16 = 0x0303;

pub fn encode_audio_error(err: wasos_protocol::AudioError) -> u8 {
    use wasos_protocol::AudioError;
    match err {
        AudioError::Unavailable => 1,
        AudioError::InvalidLimits => 2,
        AudioError::InvalidFormat => 3,
        AudioError::InvalidArgument => 4,
        AudioError::InvalidHandle => 5,
        AudioError::MisalignedPcm => 6,
        AudioError::WrongOwner => 7,
        AudioError::StreamNotFound => 8,
        AudioError::QuotaExceeded => 9,
        AudioError::BufferFull => 10,
        AudioError::OutputFailed => 11,
    }
}

pub fn decode_audio_error(code: u8) -> Option<wasos_protocol::AudioError> {
    use wasos_protocol::AudioError;
    match code {
        1 => Some(AudioError::Unavailable),
        2 => Some(AudioError::InvalidLimits),
        3 => Some(AudioError::InvalidFormat),
        4 => Some(AudioError::InvalidArgument),
        5 => Some(AudioError::InvalidHandle),
        6 => Some(AudioError::MisalignedPcm),
        7 => Some(AudioError::WrongOwner),
        8 => Some(AudioError::StreamNotFound),
        9 => Some(AudioError::QuotaExceeded),
        10 => Some(AudioError::BufferFull),
        11 => Some(AudioError::OutputFailed),
        _ => None,
    }
}

pub const OP_BRIDGE_FETCH_RESOLVE_URL: u16 = 0x0400;
pub const OP_BRIDGE_FETCH_START: u16 = 0x0401;
pub const OP_BRIDGE_FETCH_POLL: u16 = 0x0402;
pub const OP_BRIDGE_FETCH_CANCEL: u16 = 0x0403;

pub fn encode_fetch_error(err: wasos_protocol::FetchError) -> u8 {
    use wasos_protocol::FetchError;
    match err {
        FetchError::InvalidLimits => 1,
        FetchError::InvalidUrl => 2,
        FetchError::InvalidMethod => 3,
        FetchError::InvalidHeader => 4,
        FetchError::ForbiddenHeader => 5,
        FetchError::InvalidResponseMeta => 6,
        FetchError::BodyNotAllowed => 7,
        FetchError::RequestTooLarge => 8,
        FetchError::ResponseTooLarge => 9,
        FetchError::UnauthorizedOrigin => 10,
        FetchError::BlockedDestination => 11,
        FetchError::QuotaExceeded => 12,
        FetchError::StaleGeneration => 13,
        FetchError::WrongOwner => 14,
        FetchError::NotFound => 15,
        FetchError::Cancelled => 16,
        FetchError::Timeout => 17,
        FetchError::TransportFailed => 18,
        FetchError::Unavailable => 19,
    }
}

pub fn decode_fetch_error(code: u8) -> Option<wasos_protocol::FetchError> {
    use wasos_protocol::FetchError;
    match code {
        1 => Some(FetchError::InvalidLimits),
        2 => Some(FetchError::InvalidUrl),
        3 => Some(FetchError::InvalidMethod),
        4 => Some(FetchError::InvalidHeader),
        5 => Some(FetchError::ForbiddenHeader),
        6 => Some(FetchError::InvalidResponseMeta),
        7 => Some(FetchError::BodyNotAllowed),
        8 => Some(FetchError::RequestTooLarge),
        9 => Some(FetchError::ResponseTooLarge),
        10 => Some(FetchError::UnauthorizedOrigin),
        11 => Some(FetchError::BlockedDestination),
        12 => Some(FetchError::QuotaExceeded),
        13 => Some(FetchError::StaleGeneration),
        14 => Some(FetchError::WrongOwner),
        15 => Some(FetchError::NotFound),
        16 => Some(FetchError::Cancelled),
        17 => Some(FetchError::Timeout),
        18 => Some(FetchError::TransportFailed),
        19 => Some(FetchError::Unavailable),
        _ => None,
    }
}

pub const OP_BRIDGE_WS_RESOLVE_URL: u16 = 0x0500;
pub const OP_BRIDGE_WS_OPEN: u16 = 0x0501;
pub const OP_BRIDGE_WS_SEND: u16 = 0x0502;
pub const OP_BRIDGE_WS_RECV: u16 = 0x0503;
pub const OP_BRIDGE_WS_CLOSE: u16 = 0x0504;

pub fn encode_ws_error(err: wasos_protocol::WsError) -> u8 {
    use wasos_protocol::WsError;
    match err {
        WsError::InvalidLimits => 1,
        WsError::InvalidUrl => 2,
        WsError::InvalidFrame => 3,
        WsError::InvalidMessage => 4,
        WsError::MessageTooLarge => 5,
        WsError::QueueFull => 6,
        WsError::QuotaExceeded => 7,
        WsError::UnauthorizedOrigin => 8,
        WsError::BlockedDestination => 9,
        WsError::WrongOwner => 10,
        WsError::NotFound => 11,
        WsError::NotOpen => 12,
        WsError::StaleGeneration => 13,
        WsError::Cancelled => 14,
        WsError::Timeout => 15,
        WsError::Unavailable => 16,
        WsError::TransportFailed => 17,
        WsError::HandshakeFailed => 18,
        WsError::Closed => 19,
    }
}

pub fn decode_ws_error(code: u8) -> Option<wasos_protocol::WsError> {
    use wasos_protocol::WsError;
    match code {
        1 => Some(WsError::InvalidLimits),
        2 => Some(WsError::InvalidUrl),
        3 => Some(WsError::InvalidFrame),
        4 => Some(WsError::InvalidMessage),
        5 => Some(WsError::MessageTooLarge),
        6 => Some(WsError::QueueFull),
        7 => Some(WsError::QuotaExceeded),
        8 => Some(WsError::UnauthorizedOrigin),
        9 => Some(WsError::BlockedDestination),
        10 => Some(WsError::WrongOwner),
        11 => Some(WsError::NotFound),
        12 => Some(WsError::NotOpen),
        13 => Some(WsError::StaleGeneration),
        14 => Some(WsError::Cancelled),
        15 => Some(WsError::Timeout),
        16 => Some(WsError::Unavailable),
        17 => Some(WsError::TransportFailed),
        18 => Some(WsError::HandshakeFailed),
        19 => Some(WsError::Closed),
        _ => None,
    }
}

pub const OP_BRIDGE_FS_PICK_START: u16 = 0x0600;
pub const OP_BRIDGE_FS_PICK_POLL: u16 = 0x0601;
pub const OP_BRIDGE_FS_PICK_CANCEL: u16 = 0x0602;
pub const OP_BRIDGE_FS_READ_RANGE: u16 = 0x0603;
pub const OP_BRIDGE_FS_WRITE: u16 = 0x0604;
pub const OP_BRIDGE_FS_EXPORT: u16 = 0x0605;
pub const OP_BRIDGE_FS_REVOKE: u16 = 0x0606;
pub const OP_BRIDGE_FS_DIR_PICK_START: u16 = 0x0607;
pub const OP_BRIDGE_FS_DIR_PICK_POLL: u16 = 0x0608;
pub const OP_BRIDGE_FS_DIR_PICK_CANCEL: u16 = 0x0609;
pub const OP_BRIDGE_FS_DIR_LIST: u16 = 0x060A;
pub const OP_BRIDGE_FS_DIR_OPEN_FILE: u16 = 0x060B;
pub const OP_BRIDGE_FS_DIR_REVOKE: u16 = 0x060C;

pub fn encode_file_error(err: wasos_protocol::FileError) -> u8 {
    use wasos_protocol::FileError;
    match err {
        FileError::InvalidLimits => 1,
        FileError::EscapeDenied => 2,
        FileError::PermissionDenied => 3,
        FileError::WrongOwner => 4,
        FileError::SizeExceeded => 5,
        FileError::Revoked => 6,
        FileError::NotFound => 7,
        FileError::Pending => 8,
        FileError::IoError => 9,
        FileError::Unavailable => 10,
    }
}

pub fn decode_file_error(code: u8) -> Option<wasos_protocol::FileError> {
    use wasos_protocol::FileError;
    match code {
        1 => Some(FileError::InvalidLimits),
        2 => Some(FileError::EscapeDenied),
        3 => Some(FileError::PermissionDenied),
        4 => Some(FileError::WrongOwner),
        5 => Some(FileError::SizeExceeded),
        6 => Some(FileError::Revoked),
        7 => Some(FileError::NotFound),
        8 => Some(FileError::Pending),
        9 => Some(FileError::IoError),
        10 => Some(FileError::Unavailable),
        _ => None,
    }
}

pub const OP_BRIDGE_CLIPBOARD_READ: u16 = 0x0700;
pub const OP_BRIDGE_CLIPBOARD_WRITE: u16 = 0x0701;

pub fn encode_input_error(err: wasos_protocol::InputError) -> u8 {
    use wasos_protocol::InputError;
    match err {
        InputError::InvalidLimits => 1,
        InputError::InvalidEvent => 2,
        InputError::NoFocus => 3,
        InputError::NotFocused => 4,
        InputError::QueueFull => 5,
        InputError::HostDialogActive => 6,
        InputError::Unavailable => 7,
    }
}

pub fn decode_input_error(code: u8) -> Option<wasos_protocol::InputError> {
    use wasos_protocol::InputError;
    match code {
        1 => Some(InputError::InvalidLimits),
        2 => Some(InputError::InvalidEvent),
        3 => Some(InputError::NoFocus),
        4 => Some(InputError::NotFocused),
        5 => Some(InputError::QueueFull),
        6 => Some(InputError::HostDialogActive),
        7 => Some(InputError::Unavailable),
        _ => None,
    }
}

pub const OP_BRIDGE_STORAGE_GET: u16 = 0x0A00;
pub const OP_BRIDGE_STORAGE_SET: u16 = 0x0A01;
pub const OP_BRIDGE_STORAGE_DELETE: u16 = 0x0A02;

pub const OP_BRIDGE_LOCAL_LISTEN: u16 = 0x0B00;
pub const OP_BRIDGE_LOCAL_ACCEPT: u16 = 0x0B01;
pub const OP_BRIDGE_LOCAL_RECV: u16 = 0x0B02;
pub const OP_BRIDGE_LOCAL_SEND: u16 = 0x0B03;
pub const OP_BRIDGE_LOCAL_CLOSE_CONN: u16 = 0x0B04;
pub const OP_BRIDGE_LOCAL_CLOSE_LISTENER: u16 = 0x0B05;

pub fn encode_local_server_error(err: wasos_protocol::LocalServerError) -> u8 {
    use wasos_protocol::LocalServerError;
    match err {
        LocalServerError::InvalidLimits => 1,
        LocalServerError::ForbiddenBindHost => 2,
        LocalServerError::ForbiddenPort => 3,
        LocalServerError::ConsentRequired => 4,
        LocalServerError::AirgapBlocked => 5,
        LocalServerError::QuotaExceeded => 6,
        LocalServerError::BindFailed => 7,
        LocalServerError::NotFound => 8,
        LocalServerError::WrongOwner => 9,
        LocalServerError::StaleGeneration => 10,
        LocalServerError::ChunkTooLarge => 11,
        LocalServerError::Closed => 12,
        LocalServerError::IoFailed => 13,
        LocalServerError::Unavailable => 14,
    }
}

pub fn decode_local_server_error(code: u8) -> Option<wasos_protocol::LocalServerError> {
    use wasos_protocol::LocalServerError;
    match code {
        1 => Some(LocalServerError::InvalidLimits),
        2 => Some(LocalServerError::ForbiddenBindHost),
        3 => Some(LocalServerError::ForbiddenPort),
        4 => Some(LocalServerError::ConsentRequired),
        5 => Some(LocalServerError::AirgapBlocked),
        6 => Some(LocalServerError::QuotaExceeded),
        7 => Some(LocalServerError::BindFailed),
        8 => Some(LocalServerError::NotFound),
        9 => Some(LocalServerError::WrongOwner),
        10 => Some(LocalServerError::StaleGeneration),
        11 => Some(LocalServerError::ChunkTooLarge),
        12 => Some(LocalServerError::Closed),
        13 => Some(LocalServerError::IoFailed),
        14 => Some(LocalServerError::Unavailable),
        _ => None,
    }
}

pub fn encode_storage_error(err: wasos_protocol::StorageError) -> u8 {
    use wasos_protocol::StorageError;
    match err {
        StorageError::InvalidLimits => 1,
        StorageError::InvalidKey => 2,
        StorageError::InvalidOrigin => 3,
        StorageError::QuotaExceeded => 4,
        StorageError::KeyLimitReached => 5,
        StorageError::OriginLimitReached => 6,
        StorageError::ValueTooLarge => 7,
        StorageError::NotFound => 8,
        StorageError::SymlinkDenied => 9,
        StorageError::CorruptedState => 10,
        StorageError::IoError => 11,
        StorageError::Unavailable => 12,
    }
}

pub fn decode_storage_error(code: u8) -> Option<wasos_protocol::StorageError> {
    use wasos_protocol::StorageError;
    match code {
        1 => Some(StorageError::InvalidLimits),
        2 => Some(StorageError::InvalidKey),
        3 => Some(StorageError::InvalidOrigin),
        4 => Some(StorageError::QuotaExceeded),
        5 => Some(StorageError::KeyLimitReached),
        6 => Some(StorageError::OriginLimitReached),
        7 => Some(StorageError::ValueTooLarge),
        8 => Some(StorageError::NotFound),
        9 => Some(StorageError::SymlinkDenied),
        10 => Some(StorageError::CorruptedState),
        11 => Some(StorageError::IoError),
        12 => Some(StorageError::Unavailable),
        _ => None,
    }
}

pub const OP_BRIDGE_GPU_CREATE_BUFFER: u16 = 0x0800;
pub const OP_BRIDGE_GPU_WRITE_BUFFER: u16 = 0x0801;
pub const OP_BRIDGE_GPU_CREATE_TEXTURE: u16 = 0x0802;
pub const OP_BRIDGE_GPU_WRITE_TEXTURE: u16 = 0x0803;
pub const OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE: u16 = 0x0804;
pub const OP_BRIDGE_GPU_CREATE_SHADER: u16 = 0x0805;
pub const OP_BRIDGE_GPU_CREATE_PIPELINE: u16 = 0x0806;
pub const OP_BRIDGE_GPU_SUBMIT: u16 = 0x0807;
pub const OP_BRIDGE_GPU_DESTROY: u16 = 0x0808;
pub const OP_BRIDGE_GPU_CREATE_RENDER_TARGET: u16 = 0x0809;
pub const OP_BRIDGE_GPU_CREATE_BIND_GROUP: u16 = 0x080A;
pub const OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE: u16 = 0x080B;
pub const OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE: u16 = 0x080C;
pub const OP_BRIDGE_GPU_READ_BUFFER: u16 = 0x080D;
pub const OP_BRIDGE_GPU_UPLOAD_FROM_FILE: u16 = 0x080E;
pub const OP_BRIDGE_GPU_CAPS: u16 = 0x080F;
pub const OP_BRIDGE_GPU_SUBMIT_TRACKED: u16 = 0x0810;
pub const OP_BRIDGE_GPU_POLL_TICKET: u16 = 0x0811;
pub const OP_BRIDGE_GPU_READ_START: u16 = 0x0812;
pub const OP_BRIDGE_GPU_READ_POLL: u16 = 0x0813;
pub const OP_BRIDGE_GPU_READ_TAKE: u16 = 0x0814;
pub const OP_BRIDGE_GPU_READ_CANCEL: u16 = 0x0815;
pub const OP_BRIDGE_GPU_WRITE_TEXTURE_REGION: u16 = 0x0816;
pub const OP_BRIDGE_GPU_COPY_BUFFER: u16 = 0x0817;
pub const OP_BRIDGE_GPU_COPY_TEXTURE: u16 = 0x0818;
pub const OP_BRIDGE_GPU_READ_TEXTURE_START: u16 = 0x0819;

pub fn encode_gpu_error(err: wasos_protocol::GpuError) -> u8 {
    use wasos_protocol::GpuError;
    match err {
        GpuError::Unavailable => 1,
        GpuError::InvalidLimits => 2,
        GpuError::InvalidArgument => 3,
        GpuError::InvalidHandle => 4,
        GpuError::PermissionDenied => 5,
        GpuError::QuotaExceeded => 6,
        GpuError::ShaderInvalid => 7,
        GpuError::MalformedCommandStream => 8,
        GpuError::DeviceUnavailable => 9,
        GpuError::RenderFailed => 10,
        GpuError::TimedOut => 11,
    }
}

pub fn decode_gpu_error(code: u8) -> Option<wasos_protocol::GpuError> {
    use wasos_protocol::GpuError;
    match code {
        1 => Some(GpuError::Unavailable),
        2 => Some(GpuError::InvalidLimits),
        3 => Some(GpuError::InvalidArgument),
        4 => Some(GpuError::InvalidHandle),
        5 => Some(GpuError::PermissionDenied),
        6 => Some(GpuError::QuotaExceeded),
        7 => Some(GpuError::ShaderInvalid),
        8 => Some(GpuError::MalformedCommandStream),
        9 => Some(GpuError::DeviceUnavailable),
        10 => Some(GpuError::RenderFailed),
        11 => Some(GpuError::TimedOut),
        _ => None,
    }
}

pub const OP_BRIDGE_MEDIA_OPEN: u16 = 0x0900;
pub const OP_BRIDGE_MEDIA_OPEN_FILE: u16 = 0x0901;
pub const OP_BRIDGE_MEDIA_INFO: u16 = 0x0902;
pub const OP_BRIDGE_MEDIA_VIDEO_PLANES: u16 = 0x0903;
pub const OP_BRIDGE_MEDIA_SET_PAUSED: u16 = 0x0904;
pub const OP_BRIDGE_MEDIA_SET_VOLUME: u16 = 0x0905;
pub const OP_BRIDGE_MEDIA_SEEK: u16 = 0x0906;
pub const OP_BRIDGE_MEDIA_POLL_FRAME: u16 = 0x0907;
pub const OP_BRIDGE_MEDIA_RELEASE_FRAME: u16 = 0x0908;
pub const OP_BRIDGE_MEDIA_CLOSE: u16 = 0x0909;
pub const OP_BRIDGE_MEDIA_OPEN_URL: u16 = 0x090A;
pub const OP_BRIDGE_MEDIA_DECODE_IMAGE: u16 = 0x090B;

pub fn encode_media_error(err: wasos_protocol::MediaError) -> u8 {
    use wasos_protocol::MediaError;
    match err {
        MediaError::InvalidLimits => 1,
        MediaError::InvalidCodec => 2,
        MediaError::InvalidPacket => 3,
        MediaError::InvalidDimensions => 4,
        MediaError::InvalidTrack => 5,
        MediaError::InvalidTimeBase => 6,
        MediaError::InvalidConfig => 7,
        MediaError::InvalidState => 8,
        MediaError::InvalidRange => 9,
        MediaError::InvalidLease => 10,
        MediaError::LeaseExpired => 11,
        MediaError::LeaseAlreadyReleased => 12,
        MediaError::StaleGeneration => 13,
        MediaError::BufferFull => 14,
        MediaError::EndOfStream => 15,
        MediaError::QuotaExceeded => 16,
        MediaError::DecoderNotFound => 17,
        MediaError::WrongOwner => 18,
        MediaError::Crashed => 19,
        MediaError::Unsupported => 20,
        MediaError::Unavailable => 21,
    }
}

pub fn decode_media_error(code: u8) -> Option<wasos_protocol::MediaError> {
    use wasos_protocol::MediaError;
    match code {
        1 => Some(MediaError::InvalidLimits),
        2 => Some(MediaError::InvalidCodec),
        3 => Some(MediaError::InvalidPacket),
        4 => Some(MediaError::InvalidDimensions),
        5 => Some(MediaError::InvalidTrack),
        6 => Some(MediaError::InvalidTimeBase),
        7 => Some(MediaError::InvalidConfig),
        8 => Some(MediaError::InvalidState),
        9 => Some(MediaError::InvalidRange),
        10 => Some(MediaError::InvalidLease),
        11 => Some(MediaError::LeaseExpired),
        12 => Some(MediaError::LeaseAlreadyReleased),
        13 => Some(MediaError::StaleGeneration),
        14 => Some(MediaError::BufferFull),
        15 => Some(MediaError::EndOfStream),
        16 => Some(MediaError::QuotaExceeded),
        17 => Some(MediaError::DecoderNotFound),
        18 => Some(MediaError::WrongOwner),
        19 => Some(MediaError::Crashed),
        20 => Some(MediaError::Unsupported),
        21 => Some(MediaError::Unavailable),
        _ => None,
    }
}

/// Activación de usuario (ratón o teclado) propiedad del padre, consumible una vez
/// por frame y sesión y compartida entre navegación, selector y portapapeles.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AbiTurnActivation {
    armed_session: Option<SessionId>,
}

impl AbiTurnActivation {
    pub const fn new() -> Self {
        Self {
            armed_session: None,
        }
    }

    pub fn events_have_activation(events: &[AbiEvent]) -> bool {
        events
            .iter()
            .any(|ev| matches!(ev.kind, AbiEventKind::MouseDown | AbiEventKind::KeyDown))
    }

    pub fn arm(&mut self, session: SessionId, focused: bool, events: &[AbiEvent]) {
        self.armed_session = (focused && Self::events_have_activation(events)).then_some(session);
    }

    pub fn consume(&mut self, session: SessionId) -> bool {
        if self.armed_session == Some(session) {
            self.armed_session = None;
            true
        } else {
            false
        }
    }

    pub fn is_armed_for(&self, session: SessionId) -> bool {
        self.armed_session == Some(session)
    }

    pub fn clear(&mut self) {
        self.armed_session = None;
    }
}

pub const BRIDGE_STATUS_OK: u8 = 0;
pub const BRIDGE_STATUS_UNAVAILABLE: u8 = 1;
pub const BRIDGE_STATUS_DENIED: u8 = 2;
pub const BRIDGE_STATUS_INVALID_INPUT: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbiRpcTurnLimits {
    pub max_calls_per_turn: usize,
    pub max_bytes_per_turn: usize,
}

impl Default for AbiRpcTurnLimits {
    fn default() -> Self {
        Self {
            max_calls_per_turn: 256,
            max_bytes_per_turn: MAX_ABI_IPC_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiBridgeOutcome {
    Ok(Vec<u8>),
    Unavailable,
    Denied,
    InvalidInput,
}

impl AbiBridgeOutcome {
    pub fn encode_reply_payload(&self) -> Vec<u8> {
        match self {
            Self::Ok(data) => {
                let mut out = Vec::with_capacity(1 + data.len());
                out.push(BRIDGE_STATUS_OK);
                out.extend_from_slice(data);
                out
            }
            Self::Unavailable => vec![BRIDGE_STATUS_UNAVAILABLE],
            Self::Denied => vec![BRIDGE_STATUS_DENIED],
            Self::InvalidInput => vec![BRIDGE_STATUS_INVALID_INPUT],
        }
    }

    pub fn decode_reply_payload(bytes: &[u8]) -> Result<Self, AbiIpcError> {
        let (&status, rest) = bytes.split_first().ok_or(AbiIpcError::Truncated)?;
        match status {
            BRIDGE_STATUS_OK => Ok(Self::Ok(rest.to_vec())),
            BRIDGE_STATUS_UNAVAILABLE if rest.is_empty() => Ok(Self::Unavailable),
            BRIDGE_STATUS_DENIED if rest.is_empty() => Ok(Self::Denied),
            BRIDGE_STATUS_INVALID_INPUT if rest.is_empty() => Ok(Self::InvalidInput),
            BRIDGE_STATUS_UNAVAILABLE | BRIDGE_STATUS_DENIED | BRIDGE_STATUS_INVALID_INPUT => {
                Err(AbiIpcError::TrailingBytes(rest.len()))
            }
            _ => Err(AbiIpcError::InvalidKind(status)),
        }
    }
}

/// Despachador de llamadas `BridgeCall` atendidas en el proceso padre.
pub trait AbiRpcDispatcher {
    fn gpu_profile(&self, _owner: SessionId) -> wasos_protocol::GpuProfile {
        wasos_protocol::GpuProfile::default()
    }
    fn dispatch(&mut self, owner: SessionId, op: u16, payload: &[u8]) -> AbiBridgeOutcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AbiRpcClass {
    Control = 1,
    BulkData = 2,
}

impl AbiRpcClass {
    pub fn from_u8(raw: u8) -> Result<Self, AbiIpcError> {
        match raw {
            1 => Ok(Self::Control),
            2 => Ok(Self::BulkData),
            _ => Err(AbiIpcError::InvalidClass(raw)),
        }
    }

    pub const fn max_payload_bytes(self) -> usize {
        match self {
            Self::Control => MAX_ABI_CONTROL_PAYLOAD_BYTES,
            Self::BulkData => MAX_ABI_BULK_PAYLOAD_BYTES,
        }
    }

    /// Selecciona `Control` si cabe en el límite de control; en caso contrario `BulkData`.
    pub const fn for_payload_len(len: usize) -> Self {
        if len <= MAX_ABI_CONTROL_PAYLOAD_BYTES {
            Self::Control
        } else {
            Self::BulkData
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AbiRpcKind {
    HostCommand = 1,
    HostReply = 2,
    BridgeCall = 3,
    BridgeReply = 4,
}

impl AbiRpcKind {
    pub fn from_u8(raw: u8) -> Result<Self, AbiIpcError> {
        match raw {
            1 => Ok(Self::HostCommand),
            2 => Ok(Self::HostReply),
            3 => Ok(Self::BridgeCall),
            4 => Ok(Self::BridgeReply),
            _ => Err(AbiIpcError::InvalidKind(raw)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiIpcError {
    UnsupportedVersion(u16),
    InvalidClass(u8),
    InvalidKind(u8),
    InvalidFlags(u16),
    InvalidCorrelation,
    FrameTooLarge { len: usize, max: usize },
    ControlPayloadTooLarge { len: usize, max: usize },
    Truncated,
    TrailingBytes(usize),
    Io(io::ErrorKind),
}

impl fmt::Display for AbiIpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "versión IPC ABI no soportada: {v}"),
            Self::InvalidClass(c) => write!(f, "clase IPC ABI inválida: {c}"),
            Self::InvalidKind(k) => write!(f, "tipo IPC ABI inválido: {k}"),
            Self::InvalidFlags(fl) => write!(f, "flags IPC ABI reservados no nulos: {fl:#x}"),
            Self::InvalidCorrelation => write!(f, "correlation_id IPC ABI nulo"),
            Self::FrameTooLarge { len, max } => {
                write!(f, "trama IPC ABI demasiado grande: {len} (máx {max})")
            }
            Self::ControlPayloadTooLarge { len, max } => {
                write!(
                    f,
                    "payload de control IPC ABI excede cuota: {len} (máx {max})"
                )
            }
            Self::Truncated => write!(f, "trama IPC ABI truncada"),
            Self::TrailingBytes(n) => write!(f, "bytes sobrantes en trama IPC ABI: {n}"),
            Self::Io(kind) => write!(f, "error de E/S en IPC ABI: {kind:?}"),
        }
    }
}

impl Error for AbiIpcError {}

impl From<io::Error> for AbiIpcError {
    fn from(err: io::Error) -> Self {
        Self::Io(err.kind())
    }
}

fn validate_payload_len(
    class: AbiRpcClass,
    kind: AbiRpcKind,
    op: u16,
    payload_len: usize,
) -> Result<(), AbiIpcError> {
    let max_frame = max_ipc_bytes_for(kind, op);
    let total = ABI_IPC_HEADER_BYTES.checked_add(payload_len);
    if total.is_none_or(|n| n > max_frame) {
        return Err(AbiIpcError::FrameTooLarge {
            len: payload_len,
            max: max_frame,
        });
    }
    let max_class_payload = match class {
        AbiRpcClass::Control => MAX_ABI_CONTROL_PAYLOAD_BYTES,
        AbiRpcClass::BulkData => max_frame - ABI_IPC_HEADER_BYTES,
    };
    if payload_len > max_class_payload {
        return Err(AbiIpcError::ControlPayloadTooLarge {
            len: payload_len,
            max: max_class_payload,
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbiRpcHeader {
    pub version: u16,
    pub class: AbiRpcClass,
    pub kind: AbiRpcKind,
    pub op: u16,
    pub flags: u16,
    pub correlation_id: u64,
    pub payload_len: u32,
}

impl AbiRpcHeader {
    pub fn new(
        class: AbiRpcClass,
        kind: AbiRpcKind,
        op: u16,
        correlation_id: u64,
        payload_len: usize,
    ) -> Result<Self, AbiIpcError> {
        if correlation_id == 0 {
            return Err(AbiIpcError::InvalidCorrelation);
        }
        validate_payload_len(class, kind, op, payload_len)?;
        let max_frame = max_ipc_bytes_for(kind, op);
        let payload_len = u32::try_from(payload_len).map_err(|_| AbiIpcError::FrameTooLarge {
            len: payload_len,
            max: max_frame,
        })?;
        Ok(Self {
            version: ABI_IPC_VERSION,
            class,
            kind,
            op,
            flags: 0,
            correlation_id,
            payload_len,
        })
    }

    pub fn validate(&self) -> Result<(), AbiIpcError> {
        if self.version != ABI_IPC_VERSION {
            return Err(AbiIpcError::UnsupportedVersion(self.version));
        }
        if self.flags != 0 {
            return Err(AbiIpcError::InvalidFlags(self.flags));
        }
        if self.correlation_id == 0 {
            return Err(AbiIpcError::InvalidCorrelation);
        }
        validate_payload_len(self.class, self.kind, self.op, self.payload_len as usize)
    }

    pub fn encode(&self) -> [u8; ABI_IPC_HEADER_BYTES] {
        let mut raw = [0u8; ABI_IPC_HEADER_BYTES];
        raw[0..2].copy_from_slice(&self.version.to_le_bytes());
        raw[2] = self.class as u8;
        raw[3] = self.kind as u8;
        raw[4..6].copy_from_slice(&self.op.to_le_bytes());
        raw[6..8].copy_from_slice(&self.flags.to_le_bytes());
        raw[8..16].copy_from_slice(&self.correlation_id.to_le_bytes());
        raw[16..20].copy_from_slice(&self.payload_len.to_le_bytes());
        raw
    }

    /// Decodifica y valida la cabecera de 20 bytes sin asignar memoria.
    pub fn decode(raw: &[u8; ABI_IPC_HEADER_BYTES]) -> Result<Self, AbiIpcError> {
        let version = u16::from_le_bytes([raw[0], raw[1]]);
        if version != ABI_IPC_VERSION {
            return Err(AbiIpcError::UnsupportedVersion(version));
        }
        let class = AbiRpcClass::from_u8(raw[2])?;
        let kind = AbiRpcKind::from_u8(raw[3])?;
        let op = u16::from_le_bytes([raw[4], raw[5]]);
        let flags = u16::from_le_bytes([raw[6], raw[7]]);
        if flags != 0 {
            return Err(AbiIpcError::InvalidFlags(flags));
        }
        let correlation_id = u64::from_le_bytes([
            raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
        ]);
        if correlation_id == 0 {
            return Err(AbiIpcError::InvalidCorrelation);
        }
        let payload_len = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
        validate_payload_len(class, kind, op, payload_len as usize)?;
        Ok(Self {
            version,
            class,
            kind,
            op,
            flags,
            correlation_id,
            payload_len,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbiRpcFrame {
    pub header: AbiRpcHeader,
    pub payload: Vec<u8>,
}

impl AbiRpcFrame {
    pub fn new(
        class: AbiRpcClass,
        kind: AbiRpcKind,
        op: u16,
        correlation_id: u64,
        payload: Vec<u8>,
    ) -> Result<Self, AbiIpcError> {
        let header = AbiRpcHeader::new(class, kind, op, correlation_id, payload.len())?;
        Ok(Self { header, payload })
    }

    pub fn encode(&self) -> Result<Vec<u8>, AbiIpcError> {
        self.header.validate()?;
        if self.header.payload_len as usize != self.payload.len() {
            return Err(AbiIpcError::Truncated);
        }
        let mut out = Vec::with_capacity(ABI_IPC_HEADER_BYTES + self.payload.len());
        out.extend_from_slice(&self.header.encode());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AbiIpcError> {
        if bytes.len() < ABI_IPC_HEADER_BYTES {
            return Err(AbiIpcError::Truncated);
        }
        let raw_header: &[u8; ABI_IPC_HEADER_BYTES] = bytes[..ABI_IPC_HEADER_BYTES]
            .try_into()
            .map_err(|_| AbiIpcError::Truncated)?;
        let header = AbiRpcHeader::decode(raw_header)?;
        let payload_bytes = &bytes[ABI_IPC_HEADER_BYTES..];
        let expected = header.payload_len as usize;
        if payload_bytes.len() < expected {
            return Err(AbiIpcError::Truncated);
        }
        if payload_bytes.len() > expected {
            return Err(AbiIpcError::TrailingBytes(payload_bytes.len() - expected));
        }
        Ok(Self {
            header,
            payload: payload_bytes.to_vec(),
        })
    }

    pub fn write_to(&self, out: &mut impl Write) -> Result<(), AbiIpcError> {
        self.header.validate()?;
        if self.header.payload_len as usize != self.payload.len() {
            return Err(AbiIpcError::Truncated);
        }
        out.write_all(&self.header.encode())?;
        if !self.payload.is_empty() {
            out.write_all(&self.payload)?;
        }
        out.flush()?;
        Ok(())
    }

    pub fn read_from(input: &mut impl Read) -> Result<Option<Self>, AbiIpcError> {
        let mut raw_header = [0u8; ABI_IPC_HEADER_BYTES];
        let mut read = 0usize;
        while read < ABI_IPC_HEADER_BYTES {
            match input.read(&mut raw_header[read..]) {
                Ok(0) if read == 0 => return Ok(None),
                Ok(0) => return Err(AbiIpcError::Truncated),
                Ok(n) => read += n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(AbiIpcError::Io(err.kind())),
            }
        }
        let header = AbiRpcHeader::decode(&raw_header)?;
        let len = header.payload_len as usize;
        let mut payload = vec![0u8; len];
        if len > 0 {
            input.read_exact(&mut payload).map_err(|err| {
                if err.kind() == io::ErrorKind::UnexpectedEof {
                    AbiIpcError::Truncated
                } else {
                    AbiIpcError::Io(err.kind())
                }
            })?;
        }
        Ok(Some(Self { header, payload }))
    }
}
