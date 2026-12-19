use crate::kernel::SessionId;

pub const MEDIA_PROVIDER_ID_RESERVED: u64 = 21;
pub const MEDIA_MAX_PACKET_BYTES: usize = 4 * 1024 * 1024;
pub const MEDIA_MAX_FRAME_WIDTH: u32 = 3840;
pub const MEDIA_MAX_FRAME_HEIGHT: u32 = 2160;
pub const MEDIA_MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
pub const MEDIA_MAX_DECODERS_PER_SESSION: usize = 2;
pub const MEDIA_MAX_DECODERS_TOTAL: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaDecoderId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCodec {
    Av1,
    Vp9,
    H264,
    Opus,
    Aac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaPixelFormat {
    Yuv420p,
    Rgba8,
    PcmF32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaError {
    InvalidLimits,
    InvalidCodec,
    InvalidPacket,
    InvalidDimensions,
    QuotaExceeded,
    DecoderNotFound,
    WrongOwner,
    Crashed,
    Unsupported,
    Unavailable,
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

/// Frontera opcional para un futuro servicio `wasos-media` aislado en proceso hijo (ID `21`).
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
