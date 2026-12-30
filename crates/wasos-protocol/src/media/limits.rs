use crate::audio::{AudioFormat, AudioLimits};

use super::types::{
    MEDIA_MAX_CODEC_EXTRA_BYTES, MEDIA_MAX_DECODERS_PER_SESSION, MEDIA_MAX_DECODERS_TOTAL,
    MEDIA_MAX_FRAME_BYTES, MEDIA_MAX_FRAME_HEIGHT, MEDIA_MAX_FRAME_WIDTH,
    MEDIA_MAX_LEASES_PER_SESSION, MEDIA_MAX_LEASES_TOTAL, MEDIA_MAX_OUTPUTS_PER_POLL,
    MEDIA_MAX_PACKET_BYTES, MEDIA_MAX_TRACKS_PER_SOURCE, MediaCodec, MediaContainerFormat,
    MediaError, MediaPixelFormat, MediaTrackId, MediaTrackKind,
};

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

pub(super) const fn expected_video_bytes(
    width: u32,
    height: u32,
    format: MediaPixelFormat,
) -> Option<usize> {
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
