pub const MEDIA_PROVIDER_ID_RESERVED: u64 = 21;
pub const MEDIA_MAX_PACKET_BYTES: usize = 4 * 1024 * 1024;
pub const MEDIA_MAX_FRAME_WIDTH: u32 = 3840;
pub const MEDIA_MAX_FRAME_HEIGHT: u32 = 2160;
pub const MEDIA_MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
pub const MEDIA_MAX_DECODERS_PER_SESSION: usize = 2;
pub const MEDIA_MAX_DECODERS_TOTAL: usize = 4;

pub const MEDIA_MAX_TRACKS_PER_SOURCE: usize = 8;
pub const MEDIA_MAX_CODEC_EXTRA_BYTES: usize = 64 * 1024;
pub const MEDIA_MAX_OUTPUTS_PER_POLL: usize = 8;
pub const MEDIA_MAX_LEASES_PER_SESSION: usize = 16;
pub const MEDIA_MAX_LEASES_TOTAL: usize = 32;

pub const MEDIA_ABI_VERSION: u32 = 1;
pub const MEDIA_ABI_INFO_BYTES: usize = 48;
pub const MEDIA_ABI_FRAME_META_BYTES: usize = 32;
pub const MEDIA_ABI_VIDEO_PLANES_BYTES: usize = 20;
pub const MEDIA_DURATION_UNKNOWN: u64 = u64::MAX;

pub const MEDIA_INFO_FLAG_HAS_VIDEO: u32 = 1 << 0;
pub const MEDIA_INFO_FLAG_HAS_AUDIO: u32 = 1 << 1;
pub const MEDIA_INFO_FLAG_EOF: u32 = 1 << 2;

pub const MEDIA_ABI_OK: i32 = 0;
pub const MEDIA_ABI_PENDING: i32 = 1;
pub const MEDIA_ABI_EOF: i32 = 2;

pub const MEDIA_ABI_ERR_INVALID_ARG: i32 = -1;
pub const MEDIA_ABI_ERR_OOB: i32 = -2;
pub const MEDIA_ABI_ERR_BAD_HANDLE: i32 = -3;
pub const MEDIA_ABI_ERR_STALE_GEN: i32 = -4;
pub const MEDIA_ABI_ERR_UNSUPPORTED: i32 = -5;
pub const MEDIA_ABI_ERR_QUOTA: i32 = -6;
pub const MEDIA_ABI_ERR_UNAVAILABLE: i32 = -7;
pub const MEDIA_ABI_ERR_FAILED: i32 = -8;
pub const MEDIA_ABI_ERR_BAD_STATE: i32 = -9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaDecoderId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaTrackId(pub u32);

impl MediaTrackId {
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaFrameLeaseId(pub u64);

impl MediaFrameLeaseId {
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaGeneration(pub u64);

impl MediaGeneration {
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }

    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MediaContainerFormat {
    Mp4 = 1,
    Webm = 2,
    Mp3 = 3,
}

impl MediaContainerFormat {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Mp4),
            2 => Some(Self::Webm),
            3 => Some(Self::Mp3),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MediaTrackKind {
    Video = 1,
    Audio = 2,
}

impl MediaTrackKind {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Video),
            2 => Some(Self::Audio),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCodec {
    Av1,
    Vp9,
    H264,
    Hevc,
    Opus,
    Aac,
    Mp3,
}

impl MediaCodec {
    pub const fn kind(self) -> MediaTrackKind {
        match self {
            Self::Av1 | Self::Vp9 | Self::H264 | Self::Hevc => MediaTrackKind::Video,
            Self::Opus | Self::Aac | Self::Mp3 => MediaTrackKind::Audio,
        }
    }

    pub const fn is_video(self) -> bool {
        matches!(self.kind(), MediaTrackKind::Video)
    }

    pub const fn is_audio(self) -> bool {
        matches!(self.kind(), MediaTrackKind::Audio)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaPixelFormat {
    Yuv420p,
    Rgba8,
    PcmF32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MediaStreamState {
    Opening = 1,
    Ready = 2,
    Playing = 3,
    Paused = 4,
    Seeking = 5,
    Draining = 6,
    Ended = 7,
    Closed = 8,
    Failed = 9,
}

impl MediaStreamState {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Opening),
            2 => Some(Self::Ready),
            3 => Some(Self::Playing),
            4 => Some(Self::Paused),
            5 => Some(Self::Seeking),
            6 => Some(Self::Draining),
            7 => Some(Self::Ended),
            8 => Some(Self::Closed),
            9 => Some(Self::Failed),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MediaPollStatus {
    Pending = 0,
    Ready = 1,
    Eof = 2,
}

impl MediaPollStatus {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Pending),
            1 => Some(Self::Ready),
            2 => Some(Self::Eof),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaSubmitStatus {
    /// Paquete aceptado; la salida aún no está lista.
    Accepted,
    /// Paquete aceptado; se necesitan más paquetes antes de emitir salida.
    NeedMoreInput,
    /// Existen una o más salidas disponibles para recoger con `poll_output`.
    OutputPending,
    /// Cola de salida llena; consumir antes de reintentar.
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaError {
    InvalidLimits,
    InvalidCodec,
    InvalidPacket,
    InvalidDimensions,
    InvalidTrack,
    InvalidTimeBase,
    InvalidConfig,
    InvalidState,
    InvalidRange,
    InvalidLease,
    LeaseExpired,
    LeaseAlreadyReleased,
    StaleGeneration,
    BufferFull,
    EndOfStream,
    QuotaExceeded,
    DecoderNotFound,
    WrongOwner,
    Crashed,
    Unsupported,
    Unavailable,
}

impl MediaError {
    /// Traduce un error interno de media a su código negativo estable para `wasos_v1`.
    pub const fn to_abi_code(self) -> i32 {
        match self {
            Self::InvalidLimits
            | Self::InvalidPacket
            | Self::InvalidDimensions
            | Self::InvalidTrack
            | Self::InvalidTimeBase
            | Self::InvalidConfig
            | Self::InvalidRange => MEDIA_ABI_ERR_INVALID_ARG,
            Self::InvalidState | Self::EndOfStream => MEDIA_ABI_ERR_BAD_STATE,
            Self::InvalidLease
            | Self::LeaseExpired
            | Self::LeaseAlreadyReleased
            | Self::DecoderNotFound
            | Self::WrongOwner => MEDIA_ABI_ERR_BAD_HANDLE,
            Self::StaleGeneration => MEDIA_ABI_ERR_STALE_GEN,
            Self::InvalidCodec | Self::Unsupported => MEDIA_ABI_ERR_UNSUPPORTED,
            Self::QuotaExceeded | Self::BufferFull => MEDIA_ABI_ERR_QUOTA,
            Self::Unavailable => MEDIA_ABI_ERR_UNAVAILABLE,
            Self::Crashed => MEDIA_ABI_ERR_FAILED,
        }
    }
}
