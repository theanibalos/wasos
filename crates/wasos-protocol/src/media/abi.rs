use crate::kernel::SessionId;

use super::types::{
    MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES, MEDIA_ABI_VIDEO_PLANES_BYTES,
    MEDIA_DURATION_UNKNOWN, MEDIA_INFO_FLAG_EOF, MEDIA_INFO_FLAG_HAS_AUDIO,
    MEDIA_INFO_FLAG_HAS_VIDEO, MediaError, MediaFrameLeaseId, MediaGeneration, MediaPollStatus,
    MediaStreamState, MediaTrackKind,
};

const MEDIA_INFO_KNOWN_FLAGS: u32 =
    MEDIA_INFO_FLAG_HAS_VIDEO | MEDIA_INFO_FLAG_HAS_AUDIO | MEDIA_INFO_FLAG_EOF;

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

/// Frontera de control `wasos_v1` (`MED05`) sin rutas, URLs ni píxeles.
pub trait MediaAbiBridge {
    fn open(&mut self, session: SessionId, source_handle: u64) -> Result<u64, MediaError>;
    fn open_file(
        &mut self,
        _session: SessionId,
        _file: crate::fs::FileHandle,
    ) -> Result<u64, MediaError> {
        Err(MediaError::Unsupported)
    }
    fn open_url(&mut self, _session: SessionId, _url: &str) -> Result<u64, MediaError> {
        Err(MediaError::Unsupported)
    }
    fn decode_image(
        &mut self,
        _session: SessionId,
        _encoded: &[u8],
        _max_width: u32,
        _max_height: u32,
    ) -> Result<(u32, u32, Vec<u8>), MediaError> {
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
