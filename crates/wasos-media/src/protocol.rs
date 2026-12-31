//! Protocolo binario acotado y versionado para el proceso auxiliar `wasos-media` (`MED01A` + `MED02`).
//!
//! Una sola solicitud en vuelo por sesión de auxiliar. Ningún campo declara rutas,
//! argumentos ni punteros nativos. La longitud del payload se valida antes de reservar memoria.

use wasos_protocol::{
    AUDIO_DEFAULT_MAX_WRITE_BYTES, AUDIO_DEFAULT_RING_BUFFER_BYTES, AudioFormat, AudioLimits,
    AudioSampleFormat, MEDIA_DURATION_UNKNOWN, MediaAudioConfig, MediaAudioFrame, MediaBufferLease,
    MediaCodec, MediaContainerFormat, MediaDecoderId, MediaError, MediaFrameLeaseId,
    MediaGeneration, MediaLimits, MediaPixelFormat, MediaPlaneLayout, MediaTimeBase,
    MediaTrackConfig, MediaTrackId, MediaTrackInfo, MediaTrackLimits, MediaVideoConfig,
    MediaVideoFrame, SessionId,
};

pub const HELPER_MAGIC: [u8; 4] = *b"WM01";
pub const HELPER_PROTOCOL_VERSION: u16 = 1;
pub const HELPER_HEADER_BYTES: usize = 20;

pub const TAG_HELLO: u8 = 1;
pub const TAG_HELLO_OK: u8 = 2;
pub const TAG_RANGE_REQ: u8 = 3;
pub const TAG_RANGE_OK: u8 = 4;
pub const TAG_BYE: u8 = 5;
pub const TAG_BYE_OK: u8 = 6;
pub const TAG_ERR: u8 = 7;
pub const TAG_OPEN_MP4: u8 = 8;
pub const TAG_SOURCE_READ_REQ: u8 = 9;
pub const TAG_SOURCE_READ_RES: u8 = 10;
pub const TAG_TRACKS_OK: u8 = 11;
pub const TAG_OPEN_VIDEO: u8 = 12;
pub const TAG_VIDEO_OPEN_OK: u8 = 13;
pub const TAG_NEXT_VIDEO_FRAME: u8 = 14;
pub const TAG_VIDEO_FRAME_OK: u8 = 15;
pub const TAG_VIDEO_EOF: u8 = 16;
pub const TAG_RELEASE_VIDEO_FRAME: u8 = 17;
pub const TAG_RELEASE_OK: u8 = 18;
pub const TAG_OPEN_AUDIO: u8 = 19;
pub const TAG_AUDIO_OPEN_OK: u8 = 20;
pub const TAG_NEXT_AUDIO_FRAME: u8 = 21;
pub const TAG_AUDIO_FRAME_OK: u8 = 22;
pub const TAG_AUDIO_EOF: u8 = 23;
pub const TAG_RELEASE_AUDIO_FRAME: u8 = 24;
pub const TAG_VIDEO_FRAME_SHM_OK: u8 = 25;
pub const TAG_SEEK: u8 = 26;
pub const TAG_SEEK_OK: u8 = 27;
pub const TAG_DECODE_IMAGE: u8 = 28;
pub const TAG_IMAGE_OK: u8 = 29;
pub const IMAGE_DECODE_HEADER_BYTES: usize = 12;

pub const HELPER_ERR_FORMAT: u32 = 1;
pub const HELPER_ERR_INVALID: u32 = 2;
pub const HELPER_ERR_QUOTA: u32 = 3;
pub const HELPER_ERR_UNSUPPORTED: u32 = 4;
pub const HELPER_ERR_IO: u32 = 5;
pub const HELPER_ERR_DIMENSIONS: u32 = 6;

pub const HELLO_PAYLOAD_BYTES: usize = 6;
pub const RANGE_OFFSET_BYTES: usize = 8;
pub const RANGE_REQ_HEADER_BYTES: usize = 12;
pub const OPEN_MP4_PAYLOAD_BYTES: usize = 12;
pub const SOURCE_READ_REQ_BYTES: usize = 12;
pub const TRACKS_HEADER_BYTES: usize = 12;
pub const TRACK_ENTRY_BYTES: usize = 48;
pub const OPEN_VIDEO_PAYLOAD_BYTES: usize = 24;
pub const VIDEO_OPEN_OK_BYTES: usize = 24;
pub const VIDEO_FRAME_HEADER_BYTES: usize = 112;
pub const RELEASE_VIDEO_PAYLOAD_BYTES: usize = 16;
pub const OPEN_AUDIO_PAYLOAD_BYTES: usize = 24;
pub const AUDIO_OPEN_OK_BYTES: usize = 24;
pub const AUDIO_FRAME_HEADER_BYTES: usize = 64;
pub const RELEASE_AUDIO_PAYLOAD_BYTES: usize = 16;
pub const SEEK_PAYLOAD_BYTES: usize = 8;
pub const PIX_FMT_YUV420P: u32 = 1;
pub const MEDIA_AUDIO_DEFAULT_MAX_CHUNK_BYTES: usize = 16 * 1024;

pub const MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES: usize = 256 * 1024;
pub const MEDIA_HELPER_MAX_SOURCE_READS: usize = 4096;
pub const MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mp4ProbeResult {
    pub duration_ms: Option<u64>,
    pub tracks: Vec<MediaTrackInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoStreamInfo {
    pub track_id: MediaTrackId,
    pub width: u32,
    pub height: u32,
    pub time_base: MediaTimeBase,
    pub frame_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedVideoFrame {
    pub meta: MediaVideoFrame,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoFramePoll {
    Frame(DecodedVideoFrame),
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioStreamInfo {
    pub track_id: MediaTrackId,
    pub format: AudioFormat,
    pub time_base: MediaTimeBase,
    pub max_chunk_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedAudioFrame {
    pub meta: MediaAudioFrame,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioFramePoll {
    Frame(DecodedAudioFrame),
    Eof,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioQueueStats {
    pub queued_chunks: usize,
    pub queued_bytes: usize,
    pub max_queued_bytes: usize,
    pub peak_in_flight_bytes: usize,
    pub active_lease: bool,
    pub helper_requests: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HelperHeader {
    pub version: u16,
    pub tag: u8,
    pub correlation: u64,
    pub payload_len: usize,
}

impl HelperHeader {
    pub fn encode(self) -> Result<[u8; HELPER_HEADER_BYTES], MediaError> {
        let payload_len = u32::try_from(self.payload_len).map_err(|_| MediaError::QuotaExceeded)?;
        let mut buf = [0u8; HELPER_HEADER_BYTES];
        buf[0..4].copy_from_slice(&HELPER_MAGIC);
        buf[4..6].copy_from_slice(&self.version.to_le_bytes());
        buf[6] = self.tag;
        buf[7] = 0;
        buf[8..16].copy_from_slice(&self.correlation.to_le_bytes());
        buf[16..20].copy_from_slice(&payload_len.to_le_bytes());
        Ok(buf)
    }

    /// Valida magia, versión, byte reservado, tag conocido y límite de payload
    /// **antes** de reservar cualquier búfer de entrada.
    pub fn decode(
        buf: &[u8; HELPER_HEADER_BYTES],
        max_payload_bytes: usize,
    ) -> Result<Self, MediaError> {
        if buf[0..4] != HELPER_MAGIC {
            return Err(MediaError::InvalidPacket);
        }
        let version = u16::from_le_bytes([buf[4], buf[5]]);
        if version != HELPER_PROTOCOL_VERSION {
            return Err(MediaError::Unsupported);
        }
        let tag = buf[6];
        if !matches!(
            tag,
            TAG_HELLO
                | TAG_HELLO_OK
                | TAG_RANGE_REQ
                | TAG_RANGE_OK
                | TAG_BYE
                | TAG_BYE_OK
                | TAG_ERR
                | TAG_OPEN_MP4
                | TAG_SOURCE_READ_REQ
                | TAG_SOURCE_READ_RES
                | TAG_TRACKS_OK
                | TAG_OPEN_VIDEO
                | TAG_VIDEO_OPEN_OK
                | TAG_NEXT_VIDEO_FRAME
                | TAG_VIDEO_FRAME_OK
                | TAG_VIDEO_EOF
                | TAG_RELEASE_VIDEO_FRAME
                | TAG_RELEASE_OK
                | TAG_OPEN_AUDIO
                | TAG_AUDIO_OPEN_OK
                | TAG_NEXT_AUDIO_FRAME
                | TAG_AUDIO_FRAME_OK
                | TAG_AUDIO_EOF
                | TAG_RELEASE_AUDIO_FRAME
                | TAG_VIDEO_FRAME_SHM_OK
                | TAG_SEEK
                | TAG_SEEK_OK
                | TAG_DECODE_IMAGE
                | TAG_IMAGE_OK
        ) {
            return Err(MediaError::InvalidPacket);
        }
        if buf[7] != 0 {
            return Err(MediaError::InvalidPacket);
        }
        let correlation = u64::from_le_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]);
        let payload_len = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]) as usize;
        if payload_len > max_payload_bytes {
            return Err(MediaError::QuotaExceeded);
        }
        Ok(Self {
            version,
            tag,
            correlation,
            payload_len,
        })
    }
}

pub fn encode_hello(max_payload_bytes: usize) -> Result<[u8; HELLO_PAYLOAD_BYTES], MediaError> {
    let max_u32 = u32::try_from(max_payload_bytes).map_err(|_| MediaError::InvalidLimits)?;
    if max_u32 == 0 {
        return Err(MediaError::InvalidLimits);
    }
    let mut buf = [0u8; HELLO_PAYLOAD_BYTES];
    buf[0..2].copy_from_slice(&HELPER_PROTOCOL_VERSION.to_le_bytes());
    buf[2..6].copy_from_slice(&max_u32.to_le_bytes());
    Ok(buf)
}

pub fn decode_hello_ok(payload: &[u8], client_max_payload: usize) -> Result<usize, MediaError> {
    if payload.len() != HELLO_PAYLOAD_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let server_version = u16::from_le_bytes([payload[0], payload[1]]);
    if server_version != HELPER_PROTOCOL_VERSION {
        return Err(MediaError::Unsupported);
    }
    let server_max = u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]) as usize;
    if server_max == 0 {
        return Err(MediaError::InvalidConfig);
    }
    Ok(client_max_payload.min(server_max))
}

pub fn encode_range_req(
    offset: u64,
    data: &[u8],
    max_payload_bytes: usize,
) -> Result<Vec<u8>, MediaError> {
    let data_len = u32::try_from(data.len()).map_err(|_| MediaError::QuotaExceeded)?;
    let total = RANGE_REQ_HEADER_BYTES
        .checked_add(data.len())
        .ok_or(MediaError::QuotaExceeded)?;
    if total > max_payload_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let mut buf = Vec::with_capacity(total);
    buf.extend_from_slice(&offset.to_le_bytes());
    buf.extend_from_slice(&data_len.to_le_bytes());
    buf.extend_from_slice(data);
    Ok(buf)
}

pub fn decode_range_ok(payload: &[u8]) -> Result<(u64, Vec<u8>), MediaError> {
    if payload.len() < RANGE_OFFSET_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let offset = u64::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3], payload[4], payload[5], payload[6],
        payload[7],
    ]);
    Ok((offset, payload[RANGE_OFFSET_BYTES..].to_vec()))
}

pub fn encode_open_mp4(
    source_size: u64,
    max_chunk_bytes: usize,
) -> Result<[u8; OPEN_MP4_PAYLOAD_BYTES], MediaError> {
    if source_size == 0 {
        return Err(MediaError::InvalidRange);
    }
    let chunk = u32::try_from(max_chunk_bytes).map_err(|_| MediaError::InvalidLimits)?;
    if chunk == 0 || chunk as usize > MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES {
        return Err(MediaError::InvalidLimits);
    }
    let mut buf = [0u8; OPEN_MP4_PAYLOAD_BYTES];
    buf[0..8].copy_from_slice(&source_size.to_le_bytes());
    buf[8..12].copy_from_slice(&chunk.to_le_bytes());
    Ok(buf)
}

pub fn decode_source_read_req(payload: &[u8]) -> Result<(u64, u32), MediaError> {
    if payload.len() != SOURCE_READ_REQ_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let offset = u64::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3], payload[4], payload[5], payload[6],
        payload[7],
    ]);
    let len = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
    Ok((offset, len))
}

pub fn encode_source_read_res(
    offset: u64,
    data: &[u8],
    max_payload_bytes: usize,
) -> Result<Vec<u8>, MediaError> {
    let total = RANGE_OFFSET_BYTES
        .checked_add(data.len())
        .ok_or(MediaError::QuotaExceeded)?;
    if total > max_payload_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let mut buf = Vec::with_capacity(total);
    buf.extend_from_slice(&offset.to_le_bytes());
    buf.extend_from_slice(data);
    Ok(buf)
}

pub fn decode_helper_err(payload: &[u8]) -> MediaError {
    if payload.len() != 4 {
        return MediaError::InvalidPacket;
    }
    let code = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
    match code {
        HELPER_ERR_FORMAT | HELPER_ERR_UNSUPPORTED => MediaError::Unsupported,
        HELPER_ERR_INVALID => MediaError::InvalidPacket,
        HELPER_ERR_QUOTA => MediaError::QuotaExceeded,
        HELPER_ERR_IO => MediaError::Crashed,
        HELPER_ERR_DIMENSIONS => MediaError::InvalidDimensions,
        _ => MediaError::InvalidPacket,
    }
}

fn decode_codec(raw: u32) -> Result<MediaCodec, MediaError> {
    match raw {
        1 => Ok(MediaCodec::H264),
        2 => Ok(MediaCodec::Vp9),
        3 => Ok(MediaCodec::Av1),
        4 => Ok(MediaCodec::Aac),
        5 => Ok(MediaCodec::Opus),
        6 => Ok(MediaCodec::Mp3),
        7 => Ok(MediaCodec::Hevc),
        _ => Err(MediaError::Unsupported),
    }
}

pub fn decode_tracks_ok(
    payload: &[u8],
    limits: &MediaLimits,
    track_limits: &MediaTrackLimits,
) -> Result<Mp4ProbeResult, MediaError> {
    if payload.len() < TRACKS_HEADER_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let raw_duration = u64::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3], payload[4], payload[5], payload[6],
        payload[7],
    ]);
    let track_count =
        u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
    if track_count == 0 || track_count > track_limits.max_tracks_per_source {
        return Err(MediaError::QuotaExceeded);
    }
    let expected_len = TRACKS_HEADER_BYTES
        .checked_add(
            track_count
                .checked_mul(TRACK_ENTRY_BYTES)
                .ok_or(MediaError::InvalidPacket)?,
        )
        .ok_or(MediaError::InvalidPacket)?;
    if payload.len() != expected_len {
        return Err(MediaError::InvalidPacket);
    }

    let mut tracks = Vec::with_capacity(track_count);
    for i in 0..track_count {
        let base = TRACKS_HEADER_BYTES + i * TRACK_ENTRY_BYTES;
        let slot = &payload[base..base + TRACK_ENTRY_BYTES];
        let track_id = MediaTrackId(u32::from_le_bytes([slot[0], slot[1], slot[2], slot[3]]));
        let kind_raw = u32::from_le_bytes([slot[4], slot[5], slot[6], slot[7]]);
        let codec = decode_codec(u32::from_le_bytes([slot[8], slot[9], slot[10], slot[11]]))?;
        let tb_num = u32::from_le_bytes([slot[12], slot[13], slot[14], slot[15]]);
        let tb_den = u32::from_le_bytes([slot[16], slot[17], slot[18], slot[19]]);
        let width = u32::from_le_bytes([slot[20], slot[21], slot[22], slot[23]]);
        let height = u32::from_le_bytes([slot[24], slot[25], slot[26], slot[27]]);
        let sample_rate_hz = u32::from_le_bytes([slot[28], slot[29], slot[30], slot[31]]);
        let channels = u32::from_le_bytes([slot[32], slot[33], slot[34], slot[35]]);
        let extra_data_len = u32::from_le_bytes([slot[36], slot[37], slot[38], slot[39]]) as usize;
        let raw_track_dur = u64::from_le_bytes([
            slot[40], slot[41], slot[42], slot[43], slot[44], slot[45], slot[46], slot[47],
        ]);

        let time_base = MediaTimeBase::new(tb_num, tb_den)?;
        let duration_ticks = (raw_track_dur != MEDIA_DURATION_UNKNOWN).then_some(raw_track_dur);
        let config = match kind_raw {
            1 => {
                let vcfg = MediaVideoConfig::new(
                    codec,
                    width,
                    height,
                    MediaPixelFormat::Yuv420p,
                    time_base,
                    extra_data_len,
                    limits,
                    track_limits,
                )?;
                MediaTrackConfig::Video(vcfg)
            }
            2 => {
                let ch = u8::try_from(channels).map_err(|_| MediaError::InvalidConfig)?;
                let fmt = AudioFormat::new(sample_rate_hz, ch, AudioSampleFormat::PcmF32)
                    .map_err(|_| MediaError::InvalidConfig)?;
                let acfg =
                    MediaAudioConfig::new(codec, fmt, time_base, extra_data_len, track_limits)?;
                MediaTrackConfig::Audio(acfg)
            }
            _ => return Err(MediaError::InvalidTrack),
        };
        let info =
            MediaTrackInfo::new(track_id, MediaContainerFormat::Mp4, duration_ticks, config)?;
        info.validate(limits, track_limits)?;
        tracks.push(info);
    }

    let duration_ms = (raw_duration != MEDIA_DURATION_UNKNOWN).then_some(raw_duration);
    Ok(Mp4ProbeResult {
        duration_ms,
        tracks,
    })
}

pub fn encode_open_video(
    source_size: u64,
    max_chunk_bytes: usize,
    limits: &MediaLimits,
) -> Result<[u8; OPEN_VIDEO_PAYLOAD_BYTES], MediaError> {
    if source_size == 0 {
        return Err(MediaError::InvalidRange);
    }
    let chunk = u32::try_from(max_chunk_bytes).map_err(|_| MediaError::InvalidLimits)?;
    if chunk == 0 || chunk as usize > MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES {
        return Err(MediaError::InvalidLimits);
    }
    let max_frame_bytes =
        u32::try_from(limits.max_frame_bytes).map_err(|_| MediaError::InvalidLimits)?;
    let mut buf = [0u8; OPEN_VIDEO_PAYLOAD_BYTES];
    buf[0..8].copy_from_slice(&source_size.to_le_bytes());
    buf[8..12].copy_from_slice(&chunk.to_le_bytes());
    buf[12..16].copy_from_slice(&limits.max_frame_width.to_le_bytes());
    buf[16..20].copy_from_slice(&limits.max_frame_height.to_le_bytes());
    buf[20..24].copy_from_slice(&max_frame_bytes.to_le_bytes());
    Ok(buf)
}

pub fn decode_video_open_ok(
    payload: &[u8],
    limits: &MediaLimits,
    max_payload_bytes: usize,
    shm_capacity_bytes: usize,
) -> Result<VideoStreamInfo, MediaError> {
    if payload.len() != VIDEO_OPEN_OK_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let track_id = MediaTrackId(u32::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3],
    ]));
    if !track_id.is_valid() {
        return Err(MediaError::InvalidTrack);
    }
    let width = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
    let height = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
    let tb_num = u32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
    let tb_den = u32::from_le_bytes([payload[16], payload[17], payload[18], payload[19]]);
    let frame_bytes =
        u32::from_le_bytes([payload[20], payload[21], payload[22], payload[23]]) as usize;

    let time_base = MediaTimeBase::new(tb_num, tb_den)?;
    let min_bytes = limits.validate_frame_bytes(width, height, MediaPixelFormat::Yuv420p)?;
    if frame_bytes < min_bytes {
        return Err(MediaError::InvalidDimensions);
    }
    if frame_bytes > limits.max_frame_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let fits_shm = shm_capacity_bytes >= frame_bytes;
    let fits_pipe = VIDEO_FRAME_HEADER_BYTES
        .checked_add(frame_bytes)
        .is_some_and(|wire_bytes| wire_bytes <= max_payload_bytes);
    if !fits_shm && !fits_pipe {
        return Err(MediaError::QuotaExceeded);
    }
    Ok(VideoStreamInfo {
        track_id,
        width,
        height,
        time_base,
        frame_bytes,
    })
}

pub fn encode_release_video(
    lease_id: MediaFrameLeaseId,
    generation: MediaGeneration,
) -> [u8; RELEASE_VIDEO_PAYLOAD_BYTES] {
    let mut buf = [0u8; RELEASE_VIDEO_PAYLOAD_BYTES];
    buf[0..8].copy_from_slice(&lease_id.0.to_le_bytes());
    buf[8..16].copy_from_slice(&generation.0.to_le_bytes());
    buf
}

fn read_plane(slot: &[u8]) -> Result<MediaPlaneLayout, MediaError> {
    let offset = u32::from_le_bytes([slot[0], slot[1], slot[2], slot[3]]) as usize;
    let stride = u32::from_le_bytes([slot[4], slot[5], slot[6], slot[7]]) as usize;
    let row_bytes = u32::from_le_bytes([slot[8], slot[9], slot[10], slot[11]]) as usize;
    let rows = u32::from_le_bytes([slot[12], slot[13], slot[14], slot[15]]);
    MediaPlaneLayout::new(offset, stride, row_bytes, rows)
}

/// Valida cabecera, dimensiones, disposición/no-solapamiento de planos y cuota
/// **antes** de copiar o consumir los píxeles del frame.
pub fn decode_video_frame_ok(
    payload: Vec<u8>,
    session: SessionId,
    decoder: MediaDecoderId,
    expected: &VideoStreamInfo,
    limits: &MediaLimits,
) -> Result<DecodedVideoFrame, MediaError> {
    if payload.len() < VIDEO_FRAME_HEADER_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let hdr = &payload[..VIDEO_FRAME_HEADER_BYTES];
    let lease_id = MediaFrameLeaseId(u64::from_le_bytes([
        hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
    ]));
    let generation = MediaGeneration(u64::from_le_bytes([
        hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15],
    ]));
    let track_id = MediaTrackId(u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]));
    let width = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
    let height = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
    let pix_fmt = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]);
    let pts = i64::from_le_bytes([
        hdr[32], hdr[33], hdr[34], hdr[35], hdr[36], hdr[37], hdr[38], hdr[39],
    ]);
    let pts_ms = u64::from_le_bytes([
        hdr[40], hdr[41], hdr[42], hdr[43], hdr[44], hdr[45], hdr[46], hdr[47],
    ]);
    let duration_ticks = u64::from_le_bytes([
        hdr[48], hdr[49], hdr[50], hdr[51], hdr[52], hdr[53], hdr[54], hdr[55],
    ]);
    let capacity_bytes = u32::from_le_bytes([hdr[56], hdr[57], hdr[58], hdr[59]]) as usize;
    let plane_count_u32 = u32::from_le_bytes([hdr[60], hdr[61], hdr[62], hdr[63]]);

    if pix_fmt != PIX_FMT_YUV420P {
        return Err(MediaError::Unsupported);
    }
    if width != expected.width || height != expected.height {
        return Err(MediaError::InvalidDimensions);
    }
    if track_id != expected.track_id {
        return Err(MediaError::InvalidTrack);
    }
    if plane_count_u32 != 3 {
        return Err(MediaError::InvalidRange);
    }
    if capacity_bytes > limits.max_frame_bytes || capacity_bytes != expected.frame_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let expected_payload_len = VIDEO_FRAME_HEADER_BYTES
        .checked_add(capacity_bytes)
        .ok_or(MediaError::QuotaExceeded)?;
    if payload.len() != expected_payload_len {
        return Err(MediaError::InvalidPacket);
    }

    let y = read_plane(&hdr[64..80])?;
    let u = read_plane(&hdr[80..96])?;
    let v = read_plane(&hdr[96..112])?;

    let lease = MediaBufferLease::new(
        lease_id,
        session,
        decoder,
        generation,
        track_id,
        capacity_bytes,
    )?;
    let meta = MediaVideoFrame::new(
        lease,
        MediaPixelFormat::Yuv420p,
        width,
        height,
        pts,
        pts_ms,
        duration_ticks,
        3,
        [y, u, v],
        limits,
    )?;
    // Recorta la cabecera reutilizando el búfer ya validado (sin reserva nueva).
    let mut data = payload;
    data.drain(..VIDEO_FRAME_HEADER_BYTES);
    Ok(DecodedVideoFrame { meta, data })
}

/// Valida una cabecera recibida por `TAG_VIDEO_FRAME_SHM_OK` (0 bytes de píxeles en el pipe)
/// y copia el snapshot desde la región `memfd` sellada de solo lectura del padre.
pub fn decode_video_frame_shm_ok(
    payload: &[u8],
    shm_slice: &[u8],
    session: SessionId,
    decoder: MediaDecoderId,
    expected: &VideoStreamInfo,
    limits: &MediaLimits,
) -> Result<DecodedVideoFrame, MediaError> {
    if payload.len() != VIDEO_FRAME_HEADER_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let hdr = payload;
    let lease_id = MediaFrameLeaseId(u64::from_le_bytes([
        hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
    ]));
    let generation = MediaGeneration(u64::from_le_bytes([
        hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15],
    ]));
    let track_id = MediaTrackId(u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]));
    let width = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
    let height = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
    let pix_fmt = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]);
    let pts = i64::from_le_bytes([
        hdr[32], hdr[33], hdr[34], hdr[35], hdr[36], hdr[37], hdr[38], hdr[39],
    ]);
    let pts_ms = u64::from_le_bytes([
        hdr[40], hdr[41], hdr[42], hdr[43], hdr[44], hdr[45], hdr[46], hdr[47],
    ]);
    let duration_ticks = u64::from_le_bytes([
        hdr[48], hdr[49], hdr[50], hdr[51], hdr[52], hdr[53], hdr[54], hdr[55],
    ]);
    let capacity_bytes = u32::from_le_bytes([hdr[56], hdr[57], hdr[58], hdr[59]]) as usize;
    let plane_count_u32 = u32::from_le_bytes([hdr[60], hdr[61], hdr[62], hdr[63]]);

    if pix_fmt != PIX_FMT_YUV420P {
        return Err(MediaError::Unsupported);
    }
    if width != expected.width || height != expected.height {
        return Err(MediaError::InvalidDimensions);
    }
    if track_id != expected.track_id {
        return Err(MediaError::InvalidTrack);
    }
    if plane_count_u32 != 3 {
        return Err(MediaError::InvalidRange);
    }
    if capacity_bytes > limits.max_frame_bytes
        || capacity_bytes != expected.frame_bytes
        || capacity_bytes > shm_slice.len()
    {
        return Err(MediaError::QuotaExceeded);
    }

    let y = read_plane(&hdr[64..80])?;
    let u = read_plane(&hdr[80..96])?;
    let v = read_plane(&hdr[96..112])?;

    let lease = MediaBufferLease::new(
        lease_id,
        session,
        decoder,
        generation,
        track_id,
        capacity_bytes,
    )?;
    let meta = MediaVideoFrame::new(
        lease,
        MediaPixelFormat::Yuv420p,
        width,
        height,
        pts,
        pts_ms,
        duration_ticks,
        3,
        [y, u, v],
        limits,
    )?;
    // Snapshot seguro en memoria del padre frente a mutación concurrente del hijo.
    let data = shm_slice[..capacity_bytes].to_vec();
    Ok(DecodedVideoFrame { meta, data })
}

pub fn encode_open_audio(
    source_size: u64,
    max_chunk_bytes: usize,
    target_format: AudioFormat,
    max_queued_bytes: usize,
) -> Result<([u8; OPEN_AUDIO_PAYLOAD_BYTES], usize), MediaError> {
    if source_size == 0 {
        return Err(MediaError::InvalidRange);
    }
    let chunk = u32::try_from(max_chunk_bytes).map_err(|_| MediaError::InvalidLimits)?;
    if chunk == 0 || chunk as usize > MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES {
        return Err(MediaError::InvalidLimits);
    }
    if target_format.sample_format != AudioSampleFormat::PcmF32 {
        return Err(MediaError::InvalidConfig);
    }
    let audio_limits = AudioLimits::default();
    target_format
        .validate(&audio_limits)
        .map_err(|_| MediaError::InvalidConfig)?;
    let bpf = target_format.bytes_per_frame();
    if max_queued_bytes < bpf || max_queued_bytes > AUDIO_DEFAULT_RING_BUFFER_BYTES {
        return Err(MediaError::InvalidLimits);
    }
    let raw_cap = max_queued_bytes
        .min(AUDIO_DEFAULT_MAX_WRITE_BYTES)
        .min(MEDIA_AUDIO_DEFAULT_MAX_CHUNK_BYTES);
    let max_audio_bytes = (raw_cap / bpf) * bpf;
    if max_audio_bytes == 0 {
        return Err(MediaError::InvalidLimits);
    }
    let max_audio_u32 = u32::try_from(max_audio_bytes).map_err(|_| MediaError::InvalidLimits)?;
    let mut buf = [0u8; OPEN_AUDIO_PAYLOAD_BYTES];
    buf[0..8].copy_from_slice(&source_size.to_le_bytes());
    buf[8..12].copy_from_slice(&chunk.to_le_bytes());
    buf[12..16].copy_from_slice(&target_format.sample_rate_hz.to_le_bytes());
    buf[16..20].copy_from_slice(&(target_format.channels as u32).to_le_bytes());
    buf[20..24].copy_from_slice(&max_audio_u32.to_le_bytes());
    Ok((buf, max_audio_bytes))
}

pub fn decode_audio_open_ok(
    payload: &[u8],
    target_format: AudioFormat,
    max_audio_bytes: usize,
    max_payload_bytes: usize,
) -> Result<AudioStreamInfo, MediaError> {
    if payload.len() != AUDIO_OPEN_OK_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let track_id = MediaTrackId(u32::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3],
    ]));
    if !track_id.is_valid() {
        return Err(MediaError::InvalidTrack);
    }
    let sample_rate_hz = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
    let channels_u32 = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
    let tb_num = u32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]);
    let tb_den = u32::from_le_bytes([payload[16], payload[17], payload[18], payload[19]]);
    let max_chunk_bytes =
        u32::from_le_bytes([payload[20], payload[21], payload[22], payload[23]]) as usize;

    let channels = u8::try_from(channels_u32).map_err(|_| MediaError::InvalidConfig)?;
    let actual_format = AudioFormat::new(sample_rate_hz, channels, AudioSampleFormat::PcmF32)
        .map_err(|_| MediaError::InvalidConfig)?;
    if actual_format != target_format {
        return Err(MediaError::InvalidConfig);
    }
    let time_base = MediaTimeBase::new(tb_num, tb_den)?;
    let bpf = actual_format.bytes_per_frame();
    if max_chunk_bytes == 0 || !max_chunk_bytes.is_multiple_of(bpf) {
        return Err(MediaError::InvalidConfig);
    }
    if max_chunk_bytes > max_audio_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let wire_bytes = AUDIO_FRAME_HEADER_BYTES
        .checked_add(max_chunk_bytes)
        .ok_or(MediaError::QuotaExceeded)?;
    if wire_bytes > max_payload_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    Ok(AudioStreamInfo {
        track_id,
        format: actual_format,
        time_base,
        max_chunk_bytes,
    })
}

pub fn encode_release_audio(
    lease_id: MediaFrameLeaseId,
    generation: MediaGeneration,
) -> [u8; RELEASE_AUDIO_PAYLOAD_BYTES] {
    encode_release_video(lease_id, generation)
}

pub fn encode_seek_payload(position_ms: u64) -> [u8; SEEK_PAYLOAD_BYTES] {
    position_ms.to_le_bytes()
}

/// Valida cabecera, formato PCM f32 intercalado, alineación, cuota y finitud de cada muestra
/// **antes** de entregar o encolar el bloque decodificado.
pub fn decode_audio_frame_ok(
    payload: Vec<u8>,
    session: SessionId,
    decoder: MediaDecoderId,
    expected: &AudioStreamInfo,
    limits: &MediaLimits,
) -> Result<DecodedAudioFrame, MediaError> {
    if payload.len() < AUDIO_FRAME_HEADER_BYTES {
        return Err(MediaError::InvalidPacket);
    }
    let hdr = &payload[..AUDIO_FRAME_HEADER_BYTES];
    let lease_id = MediaFrameLeaseId(u64::from_le_bytes([
        hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
    ]));
    let generation = MediaGeneration(u64::from_le_bytes([
        hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15],
    ]));
    let track_id = MediaTrackId(u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]));
    let sample_rate_hz = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
    let channels_u32 = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
    let sample_fmt_raw = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]);
    let frame_count = u32::from_le_bytes([hdr[32], hdr[33], hdr[34], hdr[35]]);
    let byte_len = u32::from_le_bytes([hdr[36], hdr[37], hdr[38], hdr[39]]) as usize;
    let pts = i64::from_le_bytes([
        hdr[40], hdr[41], hdr[42], hdr[43], hdr[44], hdr[45], hdr[46], hdr[47],
    ]);
    let pts_ms = u64::from_le_bytes([
        hdr[48], hdr[49], hdr[50], hdr[51], hdr[52], hdr[53], hdr[54], hdr[55],
    ]);
    let duration_ticks = u64::from_le_bytes([
        hdr[56], hdr[57], hdr[58], hdr[59], hdr[60], hdr[61], hdr[62], hdr[63],
    ]);

    if track_id != expected.track_id {
        return Err(MediaError::InvalidTrack);
    }
    let channels = u8::try_from(channels_u32).map_err(|_| MediaError::InvalidConfig)?;
    let Some(sample_format) = AudioSampleFormat::from_u32(sample_fmt_raw) else {
        return Err(MediaError::InvalidConfig);
    };
    let actual_format = AudioFormat::new(sample_rate_hz, channels, sample_format)
        .map_err(|_| MediaError::InvalidConfig)?;
    if actual_format != expected.format {
        return Err(MediaError::InvalidConfig);
    }
    if byte_len == 0 || byte_len > expected.max_chunk_bytes {
        return Err(MediaError::QuotaExceeded);
    }
    let expected_payload_len = AUDIO_FRAME_HEADER_BYTES
        .checked_add(byte_len)
        .ok_or(MediaError::QuotaExceeded)?;
    if payload.len() != expected_payload_len {
        return Err(MediaError::InvalidPacket);
    }

    let lease = MediaBufferLease::new(lease_id, session, decoder, generation, track_id, byte_len)?;
    let meta = MediaAudioFrame::new(
        lease,
        actual_format,
        frame_count,
        0,
        byte_len,
        pts,
        pts_ms,
        duration_ticks,
        limits,
    )?;

    let pcm = &payload[AUDIO_FRAME_HEADER_BYTES..];
    for chunk in pcm.chunks_exact(4) {
        let sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if !sample.is_finite() {
            return Err(MediaError::InvalidPacket);
        }
    }

    let mut data = payload;
    data.drain(..AUDIO_FRAME_HEADER_BYTES);
    Ok(DecodedAudioFrame { meta, data })
}
