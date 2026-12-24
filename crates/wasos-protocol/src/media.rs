//! Contrato multimedia de WasOS (IS03 + MED01).
//!
//! Separa las primitivas de demultiplexado y decodificación de pistas (vídeo H.264/HEVC/VP9/AV1,
//! audio AAC/Opus/MP3), las referencias opacas con generación a planos YUV/RGBA y bloques PCM,
//! y el formato binario de ancho fijo previsto para el control del guest en `MED05`.
//!
//! No cruzan punteros nativos ni rutas de archivo. Todas las longitudes y desplazamientos
//! se comprueban antes de reservar o consumir salida.
//!
//! ## Firmas de control del guest previstas para `MED05` (`wasos_v0`, sin rutas ni píxeles)
//!
//! - `media_open(source_handle: i64) -> i64`: devuelve un identificador opaco `> 0` o un
//!   código negativo `MEDIA_ABI_ERR_*`. Solo acepta una referencia concedida por el host.
//! - `media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32`: escribe `MediaAbiInfo`
//!   (`MEDIA_ABI_INFO_BYTES` = 48 bytes little-endian) y devuelve `MEDIA_ABI_OK` o error.
//! - `media_set_paused(handle: i64, paused: i32) -> i32`: `0` reproduce, `1` pausa.
//! - `media_set_volume(handle: i64, volume_pct: i32) -> i32`: volumen de `0` a `100`.
//! - `media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32`: escribe
//!   `MediaAbiVideoPlanes` (`MEDIA_ABI_VIDEO_PLANES_BYTES` = 20 bytes LE: handles GPU
//!   opacos de solo lectura `y`, `u`, `v` y dimensiones `width`, `height`). Al invocarla,
//!   el guest asume el renderizado GPU del vídeo con `gpu_submit` y el host retira la
//!   vista previa automática. Devuelve `MEDIA_ABI_OK`, `MEDIA_ABI_PENDING` o error.
//! - `media_seek(handle: i64, position_ms: i64) -> i32`: avanza la generación e invalida
//!   frames y muestras pendientes de la posición anterior.
//! - `media_poll_frame(handle: i64, out_meta_ptr: i32, out_meta_cap: i32) -> i32`: escribe
//!   `MediaAbiFrameMeta` (`MEDIA_ABI_FRAME_META_BYTES` = 32 bytes LE) y devuelve
//!   `MEDIA_ABI_OK` (0 = frame listo), `MEDIA_ABI_PENDING` (1 = esperar),
//!   `MEDIA_ABI_EOF` (2 = fin de flujo) o un error negativo.
//! - `media_release_frame(handle: i64, lease_id: i64, generation: i64) -> i32`: devuelve
//!   `MEDIA_ABI_OK` al liberar o error si la referencia está caducada o ya fue liberada.
//! - `media_close(handle: i64) -> i32`: cierra la sesión, cancela trabajo y libera cuotas.

use crate::audio::{AudioFormat, AudioLimits};
use crate::kernel::SessionId;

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
const MEDIA_INFO_KNOWN_FLAGS: u32 =
    MEDIA_INFO_FLAG_HAS_VIDEO | MEDIA_INFO_FLAG_HAS_AUDIO | MEDIA_INFO_FLAG_EOF;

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
    /// Traduce un error interno de media a su código negativo estable para `wasos_v0`.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaLimits {
    pub max_decoders_per_session: usize,
    pub max_decoders_total: usize,
    pub max_packet_bytes: usize,
    pub max_frame_width: u32,
    pub max_frame_height: u32,
    pub max_frame_bytes: usize,
}

impl MediaLimits {
    pub const fn new(
        max_decoders_per_session: usize,
        max_decoders_total: usize,
        max_packet_bytes: usize,
        max_frame_width: u32,
        max_frame_height: u32,
        max_frame_bytes: usize,
    ) -> Result<Self, MediaError> {
        if max_decoders_per_session == 0
            || max_decoders_per_session > MEDIA_MAX_DECODERS_PER_SESSION
            || max_decoders_total < max_decoders_per_session
            || max_decoders_total > MEDIA_MAX_DECODERS_TOTAL
            || max_packet_bytes == 0
            || max_packet_bytes > MEDIA_MAX_PACKET_BYTES
            || max_frame_width == 0
            || max_frame_width > MEDIA_MAX_FRAME_WIDTH
            || max_frame_height == 0
            || max_frame_height > MEDIA_MAX_FRAME_HEIGHT
            || max_frame_bytes == 0
            || max_frame_bytes > MEDIA_MAX_FRAME_BYTES
        {
            return Err(MediaError::InvalidLimits);
        }
        Ok(Self {
            max_decoders_per_session,
            max_decoders_total,
            max_packet_bytes,
            max_frame_width,
            max_frame_height,
            max_frame_bytes,
        })
    }

    pub const fn validate_packet_len(&self, byte_len: usize) -> Result<(), MediaError> {
        if byte_len == 0 || byte_len > self.max_packet_bytes {
            Err(MediaError::InvalidPacket)
        } else {
            Ok(())
        }
    }

    pub const fn validate_frame_bytes(
        &self,
        width: u32,
        height: u32,
        format: MediaPixelFormat,
    ) -> Result<usize, MediaError> {
        let Some(bytes) = expected_video_bytes(width, height, format) else {
            return Err(MediaError::InvalidDimensions);
        };
        if width > self.max_frame_width || height > self.max_frame_height {
            return Err(MediaError::InvalidDimensions);
        }
        if bytes > self.max_frame_bytes {
            return Err(MediaError::QuotaExceeded);
        }
        Ok(bytes)
    }
}

impl Default for MediaLimits {
    fn default() -> Self {
        Self {
            max_decoders_per_session: MEDIA_MAX_DECODERS_PER_SESSION,
            max_decoders_total: MEDIA_MAX_DECODERS_TOTAL,
            max_packet_bytes: MEDIA_MAX_PACKET_BYTES,
            max_frame_width: MEDIA_MAX_FRAME_WIDTH,
            max_frame_height: MEDIA_MAX_FRAME_HEIGHT,
            max_frame_bytes: MEDIA_MAX_FRAME_BYTES,
        }
    }
}

/// Límites de pistas, datos de configuración, colas de salida y préstamos opacos (`MED01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaTrackLimits {
    pub max_tracks_per_source: usize,
    pub max_codec_extra_bytes: usize,
    pub max_pending_outputs: usize,
    pub max_leases_per_session: usize,
    pub max_leases_total: usize,
}

impl MediaTrackLimits {
    pub const fn new(
        max_tracks_per_source: usize,
        max_codec_extra_bytes: usize,
        max_pending_outputs: usize,
        max_leases_per_session: usize,
        max_leases_total: usize,
    ) -> Result<Self, MediaError> {
        if max_tracks_per_source == 0
            || max_tracks_per_source > MEDIA_MAX_TRACKS_PER_SOURCE
            || max_codec_extra_bytes > MEDIA_MAX_CODEC_EXTRA_BYTES
            || max_pending_outputs == 0
            || max_pending_outputs > MEDIA_MAX_OUTPUTS_PER_POLL
            || max_leases_per_session == 0
            || max_leases_per_session > MEDIA_MAX_LEASES_PER_SESSION
            || max_leases_total < max_leases_per_session
            || max_leases_total > MEDIA_MAX_LEASES_TOTAL
        {
            return Err(MediaError::InvalidLimits);
        }
        Ok(Self {
            max_tracks_per_source,
            max_codec_extra_bytes,
            max_pending_outputs,
            max_leases_per_session,
            max_leases_total,
        })
    }
}

impl Default for MediaTrackLimits {
    fn default() -> Self {
        Self {
            max_tracks_per_source: MEDIA_MAX_TRACKS_PER_SOURCE,
            max_codec_extra_bytes: MEDIA_MAX_CODEC_EXTRA_BYTES,
            max_pending_outputs: MEDIA_MAX_OUTPUTS_PER_POLL,
            max_leases_per_session: MEDIA_MAX_LEASES_PER_SESSION,
            max_leases_total: MEDIA_MAX_LEASES_TOTAL,
        }
    }
}

/// Base temporal racional (`num / den` segundos por tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaTimeBase {
    pub num: u32,
    pub den: u32,
}

impl MediaTimeBase {
    pub const fn new(num: u32, den: u32) -> Result<Self, MediaError> {
        if num == 0 || den == 0 {
            return Err(MediaError::InvalidTimeBase);
        }
        Ok(Self { num, den })
    }

    pub const fn validate(self) -> Result<(), MediaError> {
        if self.num == 0 || self.den == 0 {
            Err(MediaError::InvalidTimeBase)
        } else {
            Ok(())
        }
    }

    /// Convierte ticks no negativos a milisegundos con aritmética `u128` comprobada.
    pub fn ticks_to_ms(self, ticks: u64) -> Option<u64> {
        if self.num == 0 || self.den == 0 {
            return None;
        }
        let scaled = (ticks as u128)
            .checked_mul(self.num as u128)?
            .checked_mul(1_000)?;
        let ms = scaled / (self.den as u128);
        u64::try_from(ms).ok()
    }

    /// Convierte milisegundos a ticks con aritmética `u128` comprobada.
    pub fn ms_to_ticks(self, ms: u64) -> Option<u64> {
        if self.num == 0 || self.den == 0 {
            return None;
        }
        let scaled = (ms as u128).checked_mul(self.den as u128)?;
        let denom = (self.num as u128).checked_mul(1_000)?;
        let ticks = scaled / denom;
        u64::try_from(ticks).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaVideoConfig {
    pub codec: MediaCodec,
    pub width: u32,
    pub height: u32,
    pub pixel_format: MediaPixelFormat,
    pub time_base: MediaTimeBase,
    /// Longitud acotada de metadatos del códec (p. ej. AVCC/SPS/PPS en H.264).
    pub extra_data_len: usize,
}

impl MediaVideoConfig {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        codec: MediaCodec,
        width: u32,
        height: u32,
        pixel_format: MediaPixelFormat,
        time_base: MediaTimeBase,
        extra_data_len: usize,
        limits: &MediaLimits,
        track_limits: &MediaTrackLimits,
    ) -> Result<Self, MediaError> {
        let cfg = Self {
            codec,
            width,
            height,
            pixel_format,
            time_base,
            extra_data_len,
        };
        if let Err(err) = cfg.validate(limits, track_limits) {
            return Err(err);
        }
        Ok(cfg)
    }

    pub const fn validate(
        &self,
        limits: &MediaLimits,
        track_limits: &MediaTrackLimits,
    ) -> Result<(), MediaError> {
        if !self.codec.is_video() {
            return Err(MediaError::InvalidCodec);
        }
        if let Err(err) = self.time_base.validate() {
            return Err(err);
        }
        if self.extra_data_len > track_limits.max_codec_extra_bytes {
            return Err(MediaError::InvalidConfig);
        }
        match limits.validate_frame_bytes(self.width, self.height, self.pixel_format) {
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAudioConfig {
    pub codec: MediaCodec,
    pub format: AudioFormat,
    pub time_base: MediaTimeBase,
    /// Longitud acotada de metadatos del códec (p. ej. AudioSpecificConfig en AAC).
    pub extra_data_len: usize,
}

impl MediaAudioConfig {
    pub fn new(
        codec: MediaCodec,
        format: AudioFormat,
        time_base: MediaTimeBase,
        extra_data_len: usize,
        track_limits: &MediaTrackLimits,
    ) -> Result<Self, MediaError> {
        let cfg = Self {
            codec,
            format,
            time_base,
            extra_data_len,
        };
        cfg.validate(track_limits)?;
        Ok(cfg)
    }

    pub fn validate(&self, track_limits: &MediaTrackLimits) -> Result<(), MediaError> {
        if !self.codec.is_audio() {
            return Err(MediaError::InvalidCodec);
        }
        self.time_base.validate()?;
        if self.extra_data_len > track_limits.max_codec_extra_bytes {
            return Err(MediaError::InvalidConfig);
        }
        let audio_limits = AudioLimits::default();
        self.format
            .validate(&audio_limits)
            .map_err(|_| MediaError::InvalidConfig)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaTrackConfig {
    Video(MediaVideoConfig),
    Audio(MediaAudioConfig),
}

impl MediaTrackConfig {
    pub const fn kind(self) -> MediaTrackKind {
        match self {
            Self::Video(_) => MediaTrackKind::Video,
            Self::Audio(_) => MediaTrackKind::Audio,
        }
    }

    pub const fn codec(self) -> MediaCodec {
        match self {
            Self::Video(v) => v.codec,
            Self::Audio(a) => a.codec,
        }
    }

    pub const fn time_base(self) -> MediaTimeBase {
        match self {
            Self::Video(v) => v.time_base,
            Self::Audio(a) => a.time_base,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaTrackInfo {
    pub id: MediaTrackId,
    pub container: MediaContainerFormat,
    pub kind: MediaTrackKind,
    pub codec: MediaCodec,
    pub time_base: MediaTimeBase,
    pub duration_ticks: Option<u64>,
    pub config: MediaTrackConfig,
}

impl MediaTrackInfo {
    pub fn new(
        id: MediaTrackId,
        container: MediaContainerFormat,
        duration_ticks: Option<u64>,
        config: MediaTrackConfig,
    ) -> Result<Self, MediaError> {
        let info = Self {
            id,
            container,
            kind: config.kind(),
            codec: config.codec(),
            time_base: config.time_base(),
            duration_ticks,
            config,
        };
        info.validate(&MediaLimits::default(), &MediaTrackLimits::default())?;
        Ok(info)
    }

    pub fn validate(
        &self,
        limits: &MediaLimits,
        track_limits: &MediaTrackLimits,
    ) -> Result<(), MediaError> {
        if !self.id.is_valid() {
            return Err(MediaError::InvalidTrack);
        }
        if self.kind != self.config.kind() {
            return Err(MediaError::InvalidTrack);
        }
        if self.codec != self.config.codec() {
            return Err(MediaError::InvalidCodec);
        }
        if self.time_base != self.config.time_base() {
            return Err(MediaError::InvalidTimeBase);
        }
        self.time_base.validate()?;
        match self.config {
            MediaTrackConfig::Video(v) => v.validate(limits, track_limits),
            MediaTrackConfig::Audio(a) => a.validate(track_limits),
        }
    }
}

const fn expected_video_bytes(width: u32, height: u32, format: MediaPixelFormat) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    let Some(pixels) = (width as usize).checked_mul(height as usize) else {
        return None;
    };
    match format {
        MediaPixelFormat::Rgba8 => pixels.checked_mul(4),
        MediaPixelFormat::Yuv420p => {
            if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
                return None;
            }
            let Some(chroma) = pixels.checked_div(2) else {
                return None;
            };
            pixels.checked_add(chroma)
        }
        MediaPixelFormat::PcmF32 => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPacketHeader {
    pub pts_ms: u64,
    pub keyframe: bool,
    pub byte_len: usize,
}

impl MediaPacketHeader {
    pub const fn new(
        pts_ms: u64,
        keyframe: bool,
        byte_len: usize,
        limits: &MediaLimits,
    ) -> Result<Self, MediaError> {
        if let Err(err) = limits.validate_packet_len(byte_len) {
            return Err(err);
        }
        Ok(Self {
            pts_ms,
            keyframe,
            byte_len,
        })
    }

    pub const fn validate(&self, limits: &MediaLimits) -> Result<(), MediaError> {
        limits.validate_packet_len(self.byte_len)
    }
}

/// Metadatos de paquete comprimido con pista, PTS/DTS (admite reordenamiento B-frame) y duración.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPacketMeta {
    pub track: MediaTrackId,
    pub pts: i64,
    pub dts: i64,
    pub duration_ticks: u64,
    pub keyframe: bool,
    pub byte_len: usize,
}

impl MediaPacketMeta {
    pub const fn new(
        track: MediaTrackId,
        pts: i64,
        dts: i64,
        duration_ticks: u64,
        keyframe: bool,
        byte_len: usize,
        limits: &MediaLimits,
    ) -> Result<Self, MediaError> {
        let meta = Self {
            track,
            pts,
            dts,
            duration_ticks,
            keyframe,
            byte_len,
        };
        if let Err(err) = meta.validate(limits) {
            return Err(err);
        }
        Ok(meta)
    }

    pub const fn validate(&self, limits: &MediaLimits) -> Result<(), MediaError> {
        if !self.track.is_valid() {
            return Err(MediaError::InvalidTrack);
        }
        limits.validate_packet_len(self.byte_len)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaDecodedMeta {
    pub width: u32,
    pub height: u32,
    pub format: MediaPixelFormat,
    pub pts_ms: u64,
    pub byte_len: usize,
}

impl MediaDecodedMeta {
    pub const fn new(
        width: u32,
        height: u32,
        format: MediaPixelFormat,
        pts_ms: u64,
        byte_len: usize,
    ) -> Result<Self, MediaError> {
        match format {
            MediaPixelFormat::PcmF32 => {
                if width != 0 || height != 0 {
                    return Err(MediaError::InvalidDimensions);
                }
                if byte_len == 0 || !byte_len.is_multiple_of(4) {
                    return Err(MediaError::InvalidPacket);
                }
            }
            MediaPixelFormat::Yuv420p | MediaPixelFormat::Rgba8 => {
                let Some(expected) = expected_video_bytes(width, height, format) else {
                    return Err(MediaError::InvalidDimensions);
                };
                if byte_len != expected {
                    return Err(MediaError::InvalidDimensions);
                }
            }
        }
        Ok(Self {
            width,
            height,
            format,
            pts_ms,
            byte_len,
        })
    }

    pub const fn validate(&self, limits: &MediaLimits) -> Result<(), MediaError> {
        match self.format {
            MediaPixelFormat::PcmF32 => {
                if self.width != 0 || self.height != 0 {
                    return Err(MediaError::InvalidDimensions);
                }
                if self.byte_len == 0 || !self.byte_len.is_multiple_of(4) {
                    return Err(MediaError::InvalidPacket);
                }
                if self.byte_len > limits.max_frame_bytes {
                    return Err(MediaError::QuotaExceeded);
                }
                Ok(())
            }
            MediaPixelFormat::Yuv420p | MediaPixelFormat::Rgba8 => {
                match limits.validate_frame_bytes(self.width, self.height, self.format) {
                    Ok(expected) if self.byte_len == expected => Ok(()),
                    Ok(_) => Err(MediaError::InvalidDimensions),
                    Err(err) => Err(err),
                }
            }
        }
    }
}

/// Referencia opaca a un búfer de frame propiedad del proveedor (sin punteros nativos).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaBufferLease {
    pub id: MediaFrameLeaseId,
    pub session: SessionId,
    pub decoder: MediaDecoderId,
    pub generation: MediaGeneration,
    pub track: MediaTrackId,
    pub capacity_bytes: usize,
}

impl MediaBufferLease {
    pub const fn new(
        id: MediaFrameLeaseId,
        session: SessionId,
        decoder: MediaDecoderId,
        generation: MediaGeneration,
        track: MediaTrackId,
        capacity_bytes: usize,
    ) -> Result<Self, MediaError> {
        if !id.is_valid() || !generation.is_valid() {
            return Err(MediaError::InvalidLease);
        }
        if !track.is_valid() {
            return Err(MediaError::InvalidTrack);
        }
        if capacity_bytes == 0 {
            return Err(MediaError::InvalidRange);
        }
        Ok(Self {
            id,
            session,
            decoder,
            generation,
            track,
            capacity_bytes,
        })
    }

    pub const fn validate(&self) -> Result<(), MediaError> {
        if !self.id.is_valid() || !self.generation.is_valid() {
            return Err(MediaError::InvalidLease);
        }
        if !self.track.is_valid() {
            return Err(MediaError::InvalidTrack);
        }
        if self.capacity_bytes == 0 {
            return Err(MediaError::InvalidRange);
        }
        Ok(())
    }
}

/// Disposición acotada de un plano de vídeo dentro del búfer referenciado por `MediaBufferLease`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPlaneLayout {
    pub offset_bytes: usize,
    pub stride_bytes: usize,
    pub row_bytes: usize,
    pub rows: u32,
}

impl MediaPlaneLayout {
    pub const EMPTY: Self = Self {
        offset_bytes: 0,
        stride_bytes: 0,
        row_bytes: 0,
        rows: 0,
    };

    pub const fn new(
        offset_bytes: usize,
        stride_bytes: usize,
        row_bytes: usize,
        rows: u32,
    ) -> Result<Self, MediaError> {
        if row_bytes == 0 || rows == 0 || stride_bytes < row_bytes {
            return Err(MediaError::InvalidRange);
        }
        let Some(span) = stride_bytes.checked_mul(rows as usize) else {
            return Err(MediaError::InvalidRange);
        };
        if offset_bytes.checked_add(span).is_none() {
            return Err(MediaError::InvalidRange);
        }
        Ok(Self {
            offset_bytes,
            stride_bytes,
            row_bytes,
            rows,
        })
    }

    pub const fn byte_span(&self) -> Option<usize> {
        self.stride_bytes.checked_mul(self.rows as usize)
    }

    pub const fn end_offset(&self) -> Option<usize> {
        match self.byte_span() {
            Some(span) => self.offset_bytes.checked_add(span),
            None => None,
        }
    }

    pub const fn validate_within(&self, capacity_bytes: usize) -> Result<usize, MediaError> {
        if self.row_bytes == 0 || self.rows == 0 || self.stride_bytes < self.row_bytes {
            return Err(MediaError::InvalidRange);
        }
        let Some(span) = self.byte_span() else {
            return Err(MediaError::InvalidRange);
        };
        let Some(end) = self.offset_bytes.checked_add(span) else {
            return Err(MediaError::InvalidRange);
        };
        if end > capacity_bytes {
            return Err(MediaError::InvalidRange);
        }
        Ok(end)
    }
}

const fn planes_overlap(a: MediaPlaneLayout, b: MediaPlaneLayout) -> bool {
    let (Some(a_end), Some(b_end)) = (a.end_offset(), b.end_offset()) else {
        return true;
    };
    a.offset_bytes < b_end && b.offset_bytes < a_end
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaVideoFrame {
    pub lease: MediaBufferLease,
    pub format: MediaPixelFormat,
    pub width: u32,
    pub height: u32,
    pub pts: i64,
    pub pts_ms: u64,
    pub duration_ticks: u64,
    pub plane_count: u8,
    pub planes: [MediaPlaneLayout; 3],
}

impl MediaVideoFrame {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        lease: MediaBufferLease,
        format: MediaPixelFormat,
        width: u32,
        height: u32,
        pts: i64,
        pts_ms: u64,
        duration_ticks: u64,
        plane_count: u8,
        planes: [MediaPlaneLayout; 3],
        limits: &MediaLimits,
    ) -> Result<Self, MediaError> {
        let frame = Self {
            lease,
            format,
            width,
            height,
            pts,
            pts_ms,
            duration_ticks,
            plane_count,
            planes,
        };
        if let Err(err) = frame.validate(limits) {
            return Err(err);
        }
        Ok(frame)
    }

    pub const fn validate(&self, limits: &MediaLimits) -> Result<(), MediaError> {
        if let Err(err) = self.lease.validate() {
            return Err(err);
        }
        if let Err(err) = limits.validate_frame_bytes(self.width, self.height, self.format) {
            return Err(err);
        }
        if self.lease.capacity_bytes > limits.max_frame_bytes {
            return Err(MediaError::QuotaExceeded);
        }
        match self.format {
            MediaPixelFormat::Yuv420p => {
                if self.plane_count != 3 {
                    return Err(MediaError::InvalidRange);
                }
                let y = self.planes[0];
                let u = self.planes[1];
                let v = self.planes[2];
                if y.row_bytes != self.width as usize
                    || y.rows != self.height
                    || u.row_bytes != (self.width as usize) / 2
                    || u.rows != self.height / 2
                    || v.row_bytes != (self.width as usize) / 2
                    || v.rows != self.height / 2
                {
                    return Err(MediaError::InvalidDimensions);
                }
                if let Err(err) = y.validate_within(self.lease.capacity_bytes) {
                    return Err(err);
                }
                if let Err(err) = u.validate_within(self.lease.capacity_bytes) {
                    return Err(err);
                }
                if let Err(err) = v.validate_within(self.lease.capacity_bytes) {
                    return Err(err);
                }
                if planes_overlap(y, u) || planes_overlap(y, v) || planes_overlap(u, v) {
                    return Err(MediaError::InvalidRange);
                }
                Ok(())
            }
            MediaPixelFormat::Rgba8 => {
                if self.plane_count != 1 {
                    return Err(MediaError::InvalidRange);
                }
                let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
                    return Err(MediaError::InvalidDimensions);
                };
                let p0 = self.planes[0];
                if p0.row_bytes != row_bytes || p0.rows != self.height {
                    return Err(MediaError::InvalidDimensions);
                }
                if let Err(err) = p0.validate_within(self.lease.capacity_bytes) {
                    return Err(err);
                }
                if self.planes[1].row_bytes != 0
                    || self.planes[1].rows != 0
                    || self.planes[2].row_bytes != 0
                    || self.planes[2].rows != 0
                {
                    return Err(MediaError::InvalidRange);
                }
                Ok(())
            }
            MediaPixelFormat::PcmF32 => Err(MediaError::InvalidDimensions),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAudioFrame {
    pub lease: MediaBufferLease,
    pub format: AudioFormat,
    pub frame_count: u32,
    pub offset_bytes: usize,
    pub byte_len: usize,
    pub pts: i64,
    pub pts_ms: u64,
    pub duration_ticks: u64,
}

impl MediaAudioFrame {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lease: MediaBufferLease,
        format: AudioFormat,
        frame_count: u32,
        offset_bytes: usize,
        byte_len: usize,
        pts: i64,
        pts_ms: u64,
        duration_ticks: u64,
        limits: &MediaLimits,
    ) -> Result<Self, MediaError> {
        let frame = Self {
            lease,
            format,
            frame_count,
            offset_bytes,
            byte_len,
            pts,
            pts_ms,
            duration_ticks,
        };
        frame.validate(limits)?;
        Ok(frame)
    }

    pub fn validate(&self, limits: &MediaLimits) -> Result<(), MediaError> {
        self.lease.validate()?;
        let audio_limits = AudioLimits::default();
        self.format
            .validate(&audio_limits)
            .map_err(|_| MediaError::InvalidConfig)?;
        if self.frame_count == 0 || self.byte_len == 0 {
            return Err(MediaError::InvalidPacket);
        }
        let expected = self
            .format
            .frames_to_bytes(self.frame_count as usize)
            .ok_or(MediaError::InvalidRange)?;
        if self.byte_len != expected {
            return Err(MediaError::InvalidPacket);
        }
        if self.byte_len > limits.max_frame_bytes {
            return Err(MediaError::QuotaExceeded);
        }
        let end = self
            .offset_bytes
            .checked_add(self.byte_len)
            .ok_or(MediaError::InvalidRange)?;
        if end > self.lease.capacity_bytes {
            return Err(MediaError::InvalidRange);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaOutputFrame {
    Video(MediaVideoFrame),
    Audio(MediaAudioFrame),
}

impl MediaOutputFrame {
    pub const fn lease(&self) -> MediaBufferLease {
        match self {
            Self::Video(v) => v.lease,
            Self::Audio(a) => a.lease,
        }
    }

    pub const fn pts_ms(&self) -> u64 {
        match self {
            Self::Video(v) => v.pts_ms,
            Self::Audio(a) => a.pts_ms,
        }
    }

    pub const fn kind(&self) -> MediaTrackKind {
        match self {
            Self::Video(_) => MediaTrackKind::Video,
            Self::Audio(_) => MediaTrackKind::Audio,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaPollResult {
    Pending,
    Frame(MediaOutputFrame),
    EndOfStream,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaSeekRequest {
    pub position_ms: u64,
    pub accurate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPlaybackInfo {
    pub state: MediaStreamState,
    pub generation: MediaGeneration,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub video_track: Option<MediaTrackId>,
    pub audio_track: Option<MediaTrackId>,
    pub active_leases: usize,
    pub pending_outputs: usize,
}

/// Bloque de estado de ancho fijo (48 bytes LE) entregado al guest en `media_info`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAbiInfo {
    pub state: MediaStreamState,
    pub has_video: bool,
    pub has_audio: bool,
    pub eof: bool,
    pub width: u32,
    pub height: u32,
    pub sample_rate_hz: u32,
    pub channels: u32,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub generation: MediaGeneration,
}

impl MediaAbiInfo {
    pub const fn encode(self) -> [u8; MEDIA_ABI_INFO_BYTES] {
        let mut out = [0u8; MEDIA_ABI_INFO_BYTES];
        let mut flags = 0u32;
        if self.has_video {
            flags |= MEDIA_INFO_FLAG_HAS_VIDEO;
        }
        if self.has_audio {
            flags |= MEDIA_INFO_FLAG_HAS_AUDIO;
        }
        if self.eof {
            flags |= MEDIA_INFO_FLAG_EOF;
        }
        let duration = match self.duration_ms {
            Some(ms) => ms,
            None => MEDIA_DURATION_UNKNOWN,
        };
        let state = self.state.to_u32().to_le_bytes();
        let flags = flags.to_le_bytes();
        let width = self.width.to_le_bytes();
        let height = self.height.to_le_bytes();
        let rate = self.sample_rate_hz.to_le_bytes();
        let ch = self.channels.to_le_bytes();
        let pos = self.position_ms.to_le_bytes();
        let dur = duration.to_le_bytes();
        let generation_bytes = self.generation.0.to_le_bytes();

        out[0] = state[0];
        out[1] = state[1];
        out[2] = state[2];
        out[3] = state[3];
        out[4] = flags[0];
        out[5] = flags[1];
        out[6] = flags[2];
        out[7] = flags[3];
        out[8] = width[0];
        out[9] = width[1];
        out[10] = width[2];
        out[11] = width[3];
        out[12] = height[0];
        out[13] = height[1];
        out[14] = height[2];
        out[15] = height[3];
        out[16] = rate[0];
        out[17] = rate[1];
        out[18] = rate[2];
        out[19] = rate[3];
        out[20] = ch[0];
        out[21] = ch[1];
        out[22] = ch[2];
        out[23] = ch[3];
        out[24] = pos[0];
        out[25] = pos[1];
        out[26] = pos[2];
        out[27] = pos[3];
        out[28] = pos[4];
        out[29] = pos[5];
        out[30] = pos[6];
        out[31] = pos[7];
        out[32] = dur[0];
        out[33] = dur[1];
        out[34] = dur[2];
        out[35] = dur[3];
        out[36] = dur[4];
        out[37] = dur[5];
        out[38] = dur[6];
        out[39] = dur[7];
        out[40] = generation_bytes[0];
        out[41] = generation_bytes[1];
        out[42] = generation_bytes[2];
        out[43] = generation_bytes[3];
        out[44] = generation_bytes[4];
        out[45] = generation_bytes[5];
        out[46] = generation_bytes[6];
        out[47] = generation_bytes[7];
        out
    }

    pub const fn decode(bytes: &[u8; MEDIA_ABI_INFO_BYTES]) -> Result<Self, MediaError> {
        let state_raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let Some(state) = MediaStreamState::from_u32(state_raw) else {
            return Err(MediaError::InvalidState);
        };
        let flags = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if flags & !MEDIA_INFO_KNOWN_FLAGS != 0 {
            return Err(MediaError::InvalidConfig);
        }
        let width = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let height = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let sample_rate_hz = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let channels = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        let position_ms = u64::from_le_bytes([
            bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31],
        ]);
        let raw_duration = u64::from_le_bytes([
            bytes[32], bytes[33], bytes[34], bytes[35], bytes[36], bytes[37], bytes[38], bytes[39],
        ]);
        let generation = MediaGeneration(u64::from_le_bytes([
            bytes[40], bytes[41], bytes[42], bytes[43], bytes[44], bytes[45], bytes[46], bytes[47],
        ]));
        if !generation.is_valid() {
            return Err(MediaError::InvalidLease);
        }
        let has_video = flags & MEDIA_INFO_FLAG_HAS_VIDEO != 0;
        let has_audio = flags & MEDIA_INFO_FLAG_HAS_AUDIO != 0;
        if has_video && (width == 0 || height == 0) {
            return Err(MediaError::InvalidDimensions);
        }
        if has_audio && (sample_rate_hz == 0 || channels == 0) {
            return Err(MediaError::InvalidConfig);
        }
        let duration_ms = if raw_duration == MEDIA_DURATION_UNKNOWN {
            None
        } else {
            Some(raw_duration)
        };
        Ok(Self {
            state,
            has_video,
            has_audio,
            eof: flags & MEDIA_INFO_FLAG_EOF != 0,
            width,
            height,
            sample_rate_hz,
            channels,
            position_ms,
            duration_ms,
            generation,
        })
    }
}

/// Metadatos opacos de ancho fijo (32 bytes LE) devueltos al guest en `media_poll_frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAbiFrameMeta {
    pub lease_id: MediaFrameLeaseId,
    pub pts_ms: u64,
    pub generation: MediaGeneration,
    pub kind: MediaTrackKind,
    pub status: MediaPollStatus,
}

impl MediaAbiFrameMeta {
    pub const fn encode(self) -> [u8; MEDIA_ABI_FRAME_META_BYTES] {
        let mut out = [0u8; MEDIA_ABI_FRAME_META_BYTES];
        let lease = self.lease_id.0.to_le_bytes();
        let pts = self.pts_ms.to_le_bytes();
        let generation_bytes = self.generation.0.to_le_bytes();
        let kind = self.kind.to_u32().to_le_bytes();
        let status = self.status.to_u32().to_le_bytes();
        out[0] = lease[0];
        out[1] = lease[1];
        out[2] = lease[2];
        out[3] = lease[3];
        out[4] = lease[4];
        out[5] = lease[5];
        out[6] = lease[6];
        out[7] = lease[7];
        out[8] = pts[0];
        out[9] = pts[1];
        out[10] = pts[2];
        out[11] = pts[3];
        out[12] = pts[4];
        out[13] = pts[5];
        out[14] = pts[6];
        out[15] = pts[7];
        out[16] = generation_bytes[0];
        out[17] = generation_bytes[1];
        out[18] = generation_bytes[2];
        out[19] = generation_bytes[3];
        out[20] = generation_bytes[4];
        out[21] = generation_bytes[5];
        out[22] = generation_bytes[6];
        out[23] = generation_bytes[7];
        out[24] = kind[0];
        out[25] = kind[1];
        out[26] = kind[2];
        out[27] = kind[3];
        out[28] = status[0];
        out[29] = status[1];
        out[30] = status[2];
        out[31] = status[3];
        out
    }

    pub const fn decode(bytes: &[u8; MEDIA_ABI_FRAME_META_BYTES]) -> Result<Self, MediaError> {
        let lease_id = MediaFrameLeaseId(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]));
        let pts_ms = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        let generation = MediaGeneration(u64::from_le_bytes([
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]));
        let kind_raw = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        let Some(kind) = MediaTrackKind::from_u32(kind_raw) else {
            return Err(MediaError::InvalidTrack);
        };
        let status_raw = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
        let Some(status) = MediaPollStatus::from_u32(status_raw) else {
            return Err(MediaError::InvalidState);
        };
        match status {
            MediaPollStatus::Ready => {
                if !lease_id.is_valid() || !generation.is_valid() {
                    return Err(MediaError::InvalidLease);
                }
            }
            MediaPollStatus::Pending | MediaPollStatus::Eof => {
                if lease_id.is_valid() {
                    return Err(MediaError::InvalidLease);
                }
            }
        }
        Ok(Self {
            lease_id,
            pts_ms,
            generation,
            kind,
            status,
        })
    }
}

/// Frontera mínima IS03 conservada para compatibilidad de pruebas previas.
pub trait MediaBridge {
    fn open_decoder(
        &mut self,
        session: SessionId,
        codec: MediaCodec,
    ) -> Result<MediaDecoderId, MediaError>;
    fn decode_packet(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        header: MediaPacketHeader,
        payload: &[u8],
    ) -> Result<MediaDecodedMeta, MediaError>;
    fn close_decoder(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<(), MediaError>;
    fn close_session(&mut self, session: SessionId);
}

/// Frontera ampliada de `MED01` para pistas MP4, reordenamiento, drenado, búsqueda y
/// liberación explícita de referencias opacas sin punteros nativos.
pub trait MediaControlBridge {
    fn open_track_decoder(
        &mut self,
        session: SessionId,
        track: MediaTrackInfo,
    ) -> Result<MediaDecoderId, MediaError>;
    fn submit_packet(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        meta: MediaPacketMeta,
        payload: &[u8],
    ) -> Result<MediaSubmitStatus, MediaError>;
    fn drain(&mut self, session: SessionId, decoder: MediaDecoderId) -> Result<(), MediaError>;
    fn poll_output(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaPollResult, MediaError>;
    fn release_frame(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError>;
    fn seek(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        request: MediaSeekRequest,
    ) -> Result<MediaGeneration, MediaError>;
    fn pause(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaStreamState, MediaError>;
    fn resume(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaStreamState, MediaError>;
    fn playback_info(
        &self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaPlaybackInfo, MediaError>;
    fn close_decoder(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<(), MediaError>;
    fn close_session(&mut self, session: SessionId);
}

/// Descriptores GPU opacos de solo lectura para los planos Y, U, V de un vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAbiVideoPlanes {
    pub y_handle: u32,
    pub u_handle: u32,
    pub v_handle: u32,
    pub width: u32,
    pub height: u32,
}

impl MediaAbiVideoPlanes {
    pub const fn encode(self) -> [u8; MEDIA_ABI_VIDEO_PLANES_BYTES] {
        let y = self.y_handle.to_le_bytes();
        let u = self.u_handle.to_le_bytes();
        let v = self.v_handle.to_le_bytes();
        let w = self.width.to_le_bytes();
        let h = self.height.to_le_bytes();
        [
            y[0], y[1], y[2], y[3], u[0], u[1], u[2], u[3], v[0], v[1], v[2], v[3], w[0], w[1],
            w[2], w[3], h[0], h[1], h[2], h[3],
        ]
    }

    pub const fn decode(bytes: &[u8; MEDIA_ABI_VIDEO_PLANES_BYTES]) -> Result<Self, MediaError> {
        let y_handle = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let u_handle = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let v_handle = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let width = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let height = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        if y_handle == 0 || u_handle == 0 || v_handle == 0 || width == 0 || height == 0 {
            return Err(MediaError::InvalidConfig);
        }
        Ok(Self {
            y_handle,
            u_handle,
            v_handle,
            width,
            height,
        })
    }
}

/// Frontera de control `wasos_v0` (`MED05`) sin rutas, URLs ni píxeles.
pub trait MediaAbiBridge {
    fn open(&mut self, session: SessionId, source_handle: u64) -> Result<u64, MediaError>;
    fn open_file(
        &mut self,
        _session: SessionId,
        _file: crate::fs::FileHandle,
    ) -> Result<u64, MediaError> {
        Err(MediaError::Unsupported)
    }
    fn info(&self, session: SessionId, handle: u64) -> Result<MediaAbiInfo, MediaError>;
    fn video_planes(
        &mut self,
        _session: SessionId,
        _handle: u64,
    ) -> Result<Option<MediaAbiVideoPlanes>, MediaError> {
        Err(MediaError::Unsupported)
    }
    fn set_paused(
        &mut self,
        session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError>;
    fn set_volume(
        &mut self,
        _session: SessionId,
        _handle: u64,
        _volume_pct: u8,
    ) -> Result<(), MediaError> {
        Err(MediaError::Unsupported)
    }
    fn seek(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError>;
    fn poll_frame(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError>;
    fn release_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError>;
    fn close(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError>;
}
