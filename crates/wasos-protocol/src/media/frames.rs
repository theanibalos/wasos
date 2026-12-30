use crate::audio::{AudioFormat, AudioLimits};
use crate::kernel::SessionId;

use super::limits::{MediaLimits, MediaTrackInfo, expected_video_bytes};
use super::types::{
    MediaCodec, MediaDecoderId, MediaError, MediaFrameLeaseId, MediaGeneration, MediaPixelFormat,
    MediaStreamState, MediaSubmitStatus, MediaTrackId, MediaTrackKind,
};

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
