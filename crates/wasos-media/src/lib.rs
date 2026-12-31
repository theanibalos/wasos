//! Proveedor opcional `wasos-media` (ID `21`) para ejecutar un auxiliar aislado sin códecs en host.

mod formats;
pub use formats::{is_hls_url, reject_unsupported_source_url};
mod image_job;
pub use image_job::ImageDecodeJob;
pub mod pcm;
mod prefetch;
pub use prefetch::{FrameBatch, MediaStreamPump, OpenedStreamMeta};
mod protocol;
mod transport;

pub use protocol::{
    AUDIO_FRAME_HEADER_BYTES, AudioFramePoll, AudioQueueStats, AudioStreamInfo, DecodedAudioFrame,
    DecodedVideoFrame, HELPER_HEADER_BYTES, HELPER_MAGIC, HELPER_PROTOCOL_VERSION,
    MEDIA_AUDIO_DEFAULT_MAX_CHUNK_BYTES, MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES,
    MEDIA_HELPER_MAX_SOURCE_READS, MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES, Mp4ProbeResult,
    TAG_AUDIO_EOF, TAG_AUDIO_FRAME_OK, TAG_AUDIO_OPEN_OK, TAG_BYE, TAG_BYE_OK, TAG_ERR, TAG_HELLO,
    TAG_HELLO_OK, TAG_NEXT_AUDIO_FRAME, TAG_NEXT_VIDEO_FRAME, TAG_OPEN_AUDIO, TAG_OPEN_MP4,
    TAG_OPEN_VIDEO, TAG_RANGE_OK, TAG_RANGE_REQ, TAG_RELEASE_AUDIO_FRAME, TAG_RELEASE_OK,
    TAG_RELEASE_VIDEO_FRAME, TAG_SEEK, TAG_SEEK_OK, TAG_SOURCE_READ_REQ, TAG_SOURCE_READ_RES,
    TAG_TRACKS_OK, TAG_VIDEO_EOF, TAG_VIDEO_FRAME_OK, TAG_VIDEO_FRAME_SHM_OK, TAG_VIDEO_OPEN_OK,
    VIDEO_FRAME_HEADER_BYTES, VideoFramePoll, VideoStreamInfo,
};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use transport::{HelperProcess, TransportErrorKind};
use wasos_protocol::{
    AudioFormat, AudioSampleFormat, MEDIA_MAX_PACKET_BYTES, MEDIA_PROVIDER_ID_RESERVED, MediaCodec,
    MediaDecoderId, MediaError, MediaFrameLeaseId, MediaGeneration, MediaLimits, MediaTrackConfig,
    MediaTrackLimits, Provider, SessionId,
};

pub const MEDIA_PROVIDER_ID: u64 = MEDIA_PROVIDER_ID_RESERVED;
pub const MEDIA_DEFAULT_HELPER_TIMEOUT: Duration = Duration::from_secs(2);
pub const MEDIA_MAX_HELPER_TIMEOUT: Duration = Duration::from_secs(30);
pub const MEDIA_DEFAULT_HELPER_MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Comprueba mediante `TAG_HELLO`/`TAG_HELLO_OK` que `wasos-media-helper` existe
/// y habla exactamente `HELPER_PROTOCOL_VERSION`, sin entregar datos del guest (REL04).
pub fn check_media_helper_protocol(
    path: &std::path::Path,
    io_timeout: Duration,
    max_payload_bytes: usize,
) -> Result<u16, MediaError> {
    if !path.is_absolute() || !path.is_file() {
        return Err(MediaError::Unavailable);
    }
    if io_timeout.is_zero() || io_timeout > MEDIA_MAX_HELPER_TIMEOUT || max_payload_bytes == 0 {
        return Err(MediaError::InvalidConfig);
    }
    let proc = HelperProcess::spawn_and_handshake(
        path,
        io_timeout,
        max_payload_bytes,
        MediaLimits::default().max_frame_bytes,
    )
    .map_err(|e| e.err)?;
    proc.close_and_reap();
    Ok(HELPER_PROTOCOL_VERSION)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaServiceStats {
    pub helper_configured: bool,
    pub active_sessions: usize,
    pub active_helpers: usize,
    pub total_requests: u64,
    pub timeouts: u64,
    pub protocol_errors: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenedMediaTracks {
    pub duration_ms: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub audio_format: Option<AudioFormat>,
}

#[derive(Clone, Debug)]
struct HelperConfig {
    path: PathBuf,
    io_timeout: Duration,
    max_payload_bytes: usize,
}

struct VideoState {
    source_size: u64,
    info: VideoStreamInfo,
    active_lease: Option<(MediaFrameLeaseId, MediaGeneration)>,
    had_lease: bool,
}

struct AudioState {
    source_size: u64,
    info: AudioStreamInfo,
    active_lease: Option<(MediaFrameLeaseId, MediaGeneration)>,
    had_lease: bool,
    max_queued_bytes: usize,
    queue: VecDeque<DecodedAudioFrame>,
    queued_bytes: usize,
    peak_in_flight_bytes: usize,
    helper_requests: u64,
}

// Los auxiliares locales y los trabajos en otros hilos comparten la misma cuota.
type Owners = std::sync::Arc<std::sync::Mutex<Vec<SessionId>>>;
struct Permit(Owners, SessionId);
impl Drop for Permit {
    fn drop(&mut self) {
        let mut owners = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = owners.iter().position(|owner| *owner == self.1) {
            owners.swap_remove(i);
        }
    }
}
struct HelperSlot {
    _permit: Permit,
    owner: SessionId,
    process: HelperProcess,
    video: Option<VideoState>,
    audio: Option<AudioState>,
}

/// Servicio de ciclo de vida y transporte hacia el ejecutable auxiliar elegido por el host.
pub struct MediaService {
    owners: Owners,
    reserved: Option<Permit>,
    limits: MediaLimits,
    config: Option<HelperConfig>,
    next_handle: u64,
    helpers: BTreeMap<u64, HelperSlot>,
    workers: BTreeMap<u64, prefetch::Worker>,
    total_requests: u64,
    timeouts: u64,
    protocol_errors: u64,
}

impl Default for MediaService {
    fn default() -> Self {
        Self::with_limits(MediaLimits::default())
    }
}

impl Provider for MediaService {
    fn id(&self) -> u64 {
        MEDIA_PROVIDER_ID
    }
}

impl MediaService {
    pub fn with_limits(limits: MediaLimits) -> Self {
        Self {
            limits,
            config: None,
            owners: Owners::default(),
            reserved: None,
            next_handle: 1,
            helpers: BTreeMap::new(),
            workers: BTreeMap::new(),
            total_requests: 0,
            timeouts: 0,
            protocol_errors: 0,
        }
    }

    fn reserve(&self, owner: SessionId) -> Result<Permit, MediaError> {
        let mut owners = self.owners.lock().map_err(|_| MediaError::Unavailable)?;
        if owners.len() >= self.limits.max_decoders_total
            || owners.iter().filter(|id| **id == owner).count()
                >= self.limits.max_decoders_per_session
        {
            return Err(MediaError::QuotaExceeded);
        }
        owners.push(owner);
        Ok(Permit(self.owners.clone(), owner))
    }
    pub fn configured_helper_path(&self) -> Option<&std::path::Path> {
        self.config.as_ref().map(|cfg| cfg.path.as_path())
    }
    /// Reserva antes de crear un hilo, incluso durante DNS y la apertura del auxiliar.
    pub fn worker_for(&self, owner: SessionId) -> Result<Self, MediaError> {
        let mut worker = Self::with_limits(self.limits);
        worker.owners = self.owners.clone();
        worker.reserved = Some(self.reserve(owner)?);
        worker.config = self.config.clone();
        Ok(worker)
    }
    pub fn stats(&self) -> MediaServiceStats {
        let owners = self.owners.lock().unwrap_or_else(|e| e.into_inner());
        let sessions: BTreeSet<_> = owners.iter().map(|s| s.0).collect();
        MediaServiceStats {
            helper_configured: self.config.is_some(),
            active_sessions: sessions.len(),
            active_helpers: owners.len(),
            total_requests: self.total_requests,
            timeouts: self.timeouts,
            protocol_errors: self.protocol_errors,
        }
    }

    /// Configura la ruta absoluta del auxiliar bajo autoridad exclusiva del host.
    pub fn configure_helper(
        &mut self,
        path: PathBuf,
        io_timeout: Duration,
        max_payload_bytes: usize,
    ) -> Result<(), MediaError> {
        if !path.is_absolute() || !path.is_file() {
            return Err(MediaError::InvalidConfig);
        }
        if io_timeout.is_zero() || io_timeout > MEDIA_MAX_HELPER_TIMEOUT {
            return Err(MediaError::InvalidLimits);
        }
        if max_payload_bytes == 0
            || max_payload_bytes > self.limits.max_packet_bytes
            || max_payload_bytes > MEDIA_MAX_PACKET_BYTES
        {
            return Err(MediaError::InvalidLimits);
        }
        self.config = Some(HelperConfig {
            path,
            io_timeout,
            max_payload_bytes,
        });
        Ok(())
    }

    pub fn open_helper_session(&mut self, session: SessionId) -> Result<u64, MediaError> {
        let Some(cfg) = self.config.clone() else {
            return Err(MediaError::Unavailable);
        };
        let permit = match self.reserved.take() {
            Some(p) if p.1 == session => p,
            Some(_) => return Err(MediaError::WrongOwner),
            None => self.reserve(session)?,
        };
        let process = match HelperProcess::spawn_and_handshake(
            &cfg.path,
            cfg.io_timeout,
            cfg.max_payload_bytes,
            self.limits.max_frame_bytes,
        ) {
            Ok(proc) => proc,
            Err(err) => {
                self.record_error(err.kind);
                return Err(err.err);
            }
        };
        let handle = self.next_handle;
        self.next_handle = self.next_handle.checked_add(1).unwrap_or(1);
        self.helpers.insert(
            handle,
            HelperSlot {
                _permit: permit,
                owner: session,
                process,
                video: None,
                audio: None,
            },
        );
        Ok(handle)
    }

    pub fn exchange_range(
        &mut self,
        session: SessionId,
        handle: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        self.total_requests = self.total_requests.saturating_add(1);
        match slot.process.exchange_range(offset, data) {
            Ok(reply) => Ok(reply),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn probe_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<Mp4ProbeResult, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let limits = self.limits;
        let track_limits = MediaTrackLimits::default();
        self.total_requests = self.total_requests.saturating_add(1);
        match slot
            .process
            .probe_mp4_tracks(source_size, read_range, &limits, &track_limits)
        {
            Ok(info) => Ok(info),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn open_supported_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        max_audio_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<OpenedMediaTracks, MediaError> {
        let probe = self.probe_mp4_tracks(session, handle, source_size, read_range)?;
        let has_video = probe.tracks.iter().any(|t| {
            matches!(
                t.config,
                MediaTrackConfig::Video(v)
                    if matches!(
                        v.codec,
                        MediaCodec::H264 | MediaCodec::Hevc | MediaCodec::Vp9 | MediaCodec::Av1
                    )
            )
        });
        let has_audio = probe.tracks.iter().any(|t| {
            matches!(
                t.config,
                MediaTrackConfig::Audio(a)
                    if matches!(a.codec, MediaCodec::Aac | MediaCodec::Opus | MediaCodec::Mp3)
            )
        });
        if !has_video && !has_audio {
            return Err(MediaError::Unsupported);
        }
        let (width, height) = if has_video {
            let v = self.open_h264_video(session, handle, source_size, read_range)?;
            (v.width, v.height)
        } else {
            (0, 0)
        };
        let audio_format = if has_audio {
            let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32)
                .map_err(|_| MediaError::InvalidConfig)?;
            self.open_aac_audio(
                session,
                handle,
                source_size,
                fmt,
                max_audio_queued_bytes,
                read_range,
            )?;
            Some(fmt)
        } else {
            None
        };
        Ok(OpenedMediaTracks {
            duration_ms: probe.duration_ms,
            width,
            height,
            has_video,
            audio_format,
        })
    }

    pub fn open_h264_video(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoStreamInfo, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let limits = self.limits;
        self.total_requests = self.total_requests.saturating_add(1);
        match slot
            .process
            .open_h264_video(source_size, read_range, &limits)
        {
            Ok(info) => {
                slot.video = Some(VideoState {
                    source_size,
                    info,
                    active_lease: None,
                    had_lease: false,
                });
                Ok(info)
            }
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn next_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoFramePoll, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(video) = slot.video.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        if video.active_lease.is_some() {
            return Err(MediaError::BufferFull);
        }
        let limits = self.limits;
        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        self.total_requests = self.total_requests.saturating_add(1);
        let result = slot.process.next_video_frame(
            session,
            MediaDecoderId(handle),
            video.source_size,
            &video.info,
            read_range,
            &limits,
            &mut reads,
            &mut total_bytes,
        );
        match result {
            Ok(VideoFramePoll::Frame(frame)) => {
                video.active_lease = Some((frame.meta.lease.id, frame.meta.lease.generation));
                video.had_lease = true;
                Ok(VideoFramePoll::Frame(frame))
            }
            Ok(VideoFramePoll::Eof) => Ok(VideoFramePoll::Eof),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn release_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(video) = slot.video.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        let Some((active_id, active_gen)) = video.active_lease else {
            return Err(if video.had_lease {
                MediaError::LeaseAlreadyReleased
            } else {
                MediaError::InvalidLease
            });
        };
        if generation != active_gen {
            return Err(MediaError::StaleGeneration);
        }
        if lease_id != active_id {
            return Err(MediaError::InvalidLease);
        }
        self.total_requests = self.total_requests.saturating_add(1);
        match slot.process.release_video_frame(lease_id, generation) {
            Ok(()) => {
                video.active_lease = None;
                Ok(())
            }
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn open_aac_audio(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        target_format: AudioFormat,
        max_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioStreamInfo, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        self.total_requests = self.total_requests.saturating_add(1);
        match slot
            .process
            .open_aac_audio(source_size, target_format, max_queued_bytes, read_range)
        {
            Ok(info) => {
                slot.audio = Some(AudioState {
                    source_size,
                    info,
                    active_lease: None,
                    had_lease: false,
                    max_queued_bytes,
                    queue: VecDeque::new(),
                    queued_bytes: 0,
                    peak_in_flight_bytes: 0,
                    helper_requests: 0,
                });
                Ok(info)
            }
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn next_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioFramePoll, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(audio) = slot.audio.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        if audio.active_lease.is_some() {
            return Err(MediaError::BufferFull);
        }
        let limits = self.limits;
        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        self.total_requests = self.total_requests.saturating_add(1);
        audio.helper_requests = audio.helper_requests.saturating_add(1);
        let result = slot.process.next_audio_frame(
            session,
            MediaDecoderId(handle),
            audio.source_size,
            &audio.info,
            read_range,
            &limits,
            &mut reads,
            &mut total_bytes,
        );
        match result {
            Ok(AudioFramePoll::Frame(frame)) => {
                audio.active_lease = Some((frame.meta.lease.id, frame.meta.lease.generation));
                audio.had_lease = true;
                audio.peak_in_flight_bytes = audio
                    .peak_in_flight_bytes
                    .max(audio.queued_bytes.saturating_add(frame.data.len()));
                Ok(AudioFramePoll::Frame(frame))
            }
            Ok(AudioFramePoll::Eof) => Ok(AudioFramePoll::Eof),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn release_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(audio) = slot.audio.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        let Some((active_id, active_gen)) = audio.active_lease else {
            return Err(if audio.had_lease {
                MediaError::LeaseAlreadyReleased
            } else {
                MediaError::InvalidLease
            });
        };
        if generation != active_gen {
            return Err(MediaError::StaleGeneration);
        }
        if lease_id != active_id {
            return Err(MediaError::InvalidLease);
        }
        self.total_requests = self.total_requests.saturating_add(1);
        match slot.process.release_audio_frame(lease_id, generation) {
            Ok(()) => {
                audio.active_lease = None;
                Ok(())
            }
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    /// Extrae un bloque hacia la cola acotada de la sesión solo si cabe el tamaño máximo
    /// de bloque, garantizando contrapresión sin pedir más trabajo al auxiliar.
    pub fn pump_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<bool, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(audio) = slot.audio.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        if audio.active_lease.is_some() {
            return Err(MediaError::BufferFull);
        }
        let needed = audio
            .queued_bytes
            .checked_add(audio.info.max_chunk_bytes)
            .ok_or(MediaError::BufferFull)?;
        if needed > audio.max_queued_bytes {
            return Err(MediaError::BufferFull);
        }

        let limits = self.limits;
        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        self.total_requests = self.total_requests.saturating_add(1);
        audio.helper_requests = audio.helper_requests.saturating_add(1);
        let polled = slot.process.next_audio_frame(
            session,
            MediaDecoderId(handle),
            audio.source_size,
            &audio.info,
            read_range,
            &limits,
            &mut reads,
            &mut total_bytes,
        );
        match polled {
            Ok(AudioFramePoll::Frame(frame)) => {
                let lease = frame.meta.lease;
                if let Err(err) = slot.process.release_audio_frame(lease.id, lease.generation) {
                    self.record_error(err.kind);
                    if let Some(dead) = self.helpers.remove(&handle) {
                        drop(dead.process);
                    }
                    return Err(err.err);
                }
                audio.queued_bytes = audio.queued_bytes.saturating_add(frame.data.len());
                audio.peak_in_flight_bytes = audio.peak_in_flight_bytes.max(audio.queued_bytes);
                audio.queue.push_back(frame);
                audio.had_lease = true;
                Ok(true)
            }
            Ok(AudioFramePoll::Eof) => Ok(false),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn pop_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<DecodedAudioFrame>, MediaError> {
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(audio) = slot.audio.as_mut() else {
            return Err(MediaError::InvalidState);
        };
        let frame = audio.queue.pop_front();
        if let Some(f) = &frame {
            audio.queued_bytes = audio.queued_bytes.saturating_sub(f.data.len());
        }
        Ok(frame)
    }

    pub fn audio_queue_stats(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<AudioQueueStats, MediaError> {
        let Some(slot) = self.helpers.get(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let Some(audio) = slot.audio.as_ref() else {
            return Err(MediaError::InvalidState);
        };
        Ok(AudioQueueStats {
            queued_chunks: audio.queue.len(),
            queued_bytes: audio.queued_bytes,
            max_queued_bytes: audio.max_queued_bytes,
            peak_in_flight_bytes: audio.peak_in_flight_bytes,
            active_lease: audio.active_lease.is_some(),
            helper_requests: audio.helper_requests,
        })
    }

    pub fn seek_streams(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<(), MediaError> {
        self.finish_prefetch(session, handle, false)?;
        let Some(slot) = self.helpers.get_mut(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.video.is_none() && slot.audio.is_none() {
            return Err(MediaError::InvalidState);
        }
        if slot
            .video
            .as_ref()
            .is_some_and(|v| v.active_lease.is_some())
            || slot
                .audio
                .as_ref()
                .is_some_and(|a| a.active_lease.is_some())
        {
            return Err(MediaError::BufferFull);
        }
        let source_size = slot
            .video
            .as_ref()
            .map(|v| v.source_size)
            .or_else(|| slot.audio.as_ref().map(|a| a.source_size))
            .ok_or(MediaError::InvalidState)?;
        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        self.total_requests = self.total_requests.saturating_add(1);
        match slot.process.seek_streams(
            source_size,
            position_ms,
            read_range,
            &mut reads,
            &mut total_bytes,
        ) {
            Ok(()) => Ok(()),
            Err(err) => {
                self.record_error(err.kind);
                if let Some(dead) = self.helpers.remove(&handle) {
                    drop(dead.process);
                }
                Err(err.err)
            }
        }
    }

    pub fn close_helper_session(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<(), MediaError> {
        if self.workers.contains_key(&handle) {
            return self.finish_prefetch(session, handle, true);
        }
        let Some(slot) = self.helpers.get(&handle) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if let Some(removed) = self.helpers.remove(&handle) {
            removed.process.close_and_reap();
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.workers.retain(|_, w| w.owner != session);
        let handles: Vec<u64> = self
            .helpers
            .iter()
            .filter(|(_, s)| s.owner == session)
            .map(|(id, _)| *id)
            .collect();
        for handle in handles {
            if let Some(removed) = self.helpers.remove(&handle) {
                removed.process.close_and_reap();
            }
        }
    }

    pub fn clear_all(&mut self) {
        self.workers.clear();
        let helpers = std::mem::take(&mut self.helpers);
        for (_, slot) in helpers {
            slot.process.close_and_reap();
        }
    }

    fn record_error(&mut self, kind: TransportErrorKind) {
        match kind {
            TransportErrorKind::Timeout => self.timeouts = self.timeouts.saturating_add(1),
            TransportErrorKind::Protocol => {
                self.protocol_errors = self.protocol_errors.saturating_add(1)
            }
            TransportErrorKind::Other => {}
        }
    }
}

impl Drop for MediaService {
    fn drop(&mut self) {
        self.clear_all();
    }
}

/// Decodifica una imagen JPEG o WebP a `RGBA8` usando el proceso auxiliar aislado `wasos-media-helper`.
pub fn decode_image_with_helper(
    helper_path: &std::path::Path,
    encoded: &[u8],
    max_width: u32,
    max_height: u32,
    max_payload: usize,
    timeout: Duration,
) -> Result<(u32, u32, Vec<u8>), MediaError> {
    if !helper_path.is_absolute() {
        return Err(MediaError::InvalidConfig);
    }
    let mut process = HelperProcess::spawn_and_handshake(helper_path, timeout, max_payload, 0)
        .map_err(|err| err.err)?;
    let res = process
        .decode_image(encoded, max_width, max_height)
        .map_err(|err| err.err);
    process.close_and_reap();
    res
}

#[cfg(test)]
mod quota_tests {
    use super::*;
    #[test]
    fn stream_workers_share_and_release_quota() {
        let service = MediaService::default();
        let owner = SessionId(1);
        let first = service.worker_for(owner).unwrap();
        let second = service.worker_for(owner).unwrap();
        assert!(matches!(
            service.worker_for(owner),
            Err(MediaError::QuotaExceeded)
        ));
        let neighbor = service.worker_for(SessionId(2)).unwrap();
        let last = service.worker_for(SessionId(3)).unwrap();
        assert!(matches!(
            service.worker_for(SessionId(4)),
            Err(MediaError::QuotaExceeded)
        ));
        drop(first);
        let replacement = service.worker_for(owner).unwrap();
        drop((second, neighbor, last, replacement));
        assert_eq!(service.stats().active_helpers, 0);
    }
}
