//! Dominio multimedia del host dividido en `bridge`, `playback` y `fixture`.

mod bridge;
mod fixture;
mod hls;
mod http_range;
mod images;
pub mod ops;
mod playback;
mod source;
mod streaming;

pub(in crate::host) use bridge::HostMediaAbiBridge;
use fixture::PlaybackSourceState;
pub(in crate::host) use http_range::AuthorizedRangeOpener;
pub use source::{FileMediaReader, MediaRangeReader, MediaReaderCancel, MemoryMediaReader};

use crate::host::Host;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use wasos_protocol::{
    AudioFormat, AudioStreamId, DuplicateProvider, GpuHandle, MediaAudioFrame, MediaError,
    MediaFrameLeaseId, MediaGeneration, MediaStreamState, MediaTimeBase, MediaTrackId,
    MediaTrackInfo, MediaVideoFrame, NavGeneration, Provider, SessionId,
};

pub const MEDIA_PLAYBACK_MAX_PENDING_VIDEO: usize = 4;
pub const MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES: usize = 48 * 1024 * 1024;
pub const MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES: usize = 64 * 1024;
pub const MEDIA_PLAYBACK_AUDIO_RING_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mp4ProbeResult {
    pub duration_ms: Option<u64>,
    pub tracks: Vec<MediaTrackInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenedStreamMeta {
    pub width: u32,
    pub height: u32,
    pub duration_ms: Option<u64>,
    pub audio_format: Option<AudioFormat>,
    pub len: u64,
}

pub(crate) trait MediaImageJob: Send {
    fn try_poll(&mut self) -> Option<Result<(u32, u32, Vec<u8>), MediaError>>;
}

pub(crate) trait MediaStreamHandle {
    fn try_ready(&self) -> Result<Option<OpenedStreamMeta>, MediaError>;
    fn request_seek(&mut self, position_ms: u64);
    fn poll(
        &mut self,
        video_slots: usize,
        audio_bytes: usize,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError>;
    fn cancel(&self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenedMediaTracks {
    pub duration_ms: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub audio_format: Option<AudioFormat>,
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
pub struct MediaPlaybackSnapshot {
    pub state: MediaStreamState,
    pub generation: MediaGeneration,
    pub nav_generation: NavGeneration,
    pub position_ms: u64,
    pub clock_ms: u64,
    pub paused: bool,
    pub volume_pct: u8,
    pub audio_stream: Option<AudioStreamId>,
    pub plane_handles: Option<[GpuHandle; 3]>,
    pub width: u32,
    pub height: u32,
    pub last_presented_pts_ms: Option<u64>,
    pub pending_video_frames: usize,
    pub pending_video_bytes: usize,
    pub pending_audio_bytes: usize,
    pub frames_presented: u64,
    pub frames_dropped_late: u64,
    pub stale_outputs_rejected: u64,
    pub video_bytes_copied: u64,
    pub audio_bytes_copied: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaPlaybackStats {
    pub active_playbacks: usize,
    pub active_plane_textures: usize,
    pub active_audio_streams: usize,
    pub pending_video_frames: usize,
    pub pending_video_bytes: usize,
    pub pending_audio_bytes: usize,
    pub frames_presented: u64,
    pub frames_dropped_late: u64,
    pub stale_outputs_rejected: u64,
    pub video_bytes_copied: u64,
    pub audio_bytes_copied: u64,
}

pub(super) struct MediaPlaybackSlot {
    pub(super) owner: SessionId,
    pub(super) state: MediaStreamState,
    pub(super) generation: MediaGeneration,
    pub(super) nav_generation: NavGeneration,
    pub(super) position_ms: u64,
    pub(super) clock_ms: u64,
    pub(super) paused: bool,
    pub(super) volume_pct: u8,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) duration_ms: Option<u64>,
    pub(super) audio_format: Option<AudioFormat>,
    pub(super) audio_stream: Option<AudioStreamId>,
    pub(super) plane_handles: Option<[GpuHandle; 3]>,
    pub(super) preview_handles: Option<[GpuHandle; 3]>,
    pub(super) guest_renders_video: bool,
    pub(in crate::host::media) fixture: Option<PlaybackSourceState>,
    pub(super) last_presented_pts_ms: Option<u64>,
    pub(super) pending_video: VecDeque<DecodedVideoFrame>,
    pub(super) pending_video_bytes: usize,
    pub(super) pending_audio: VecDeque<Vec<u8>>,
    pub(super) pending_audio_bytes: usize,
    pub(super) frames_presented: u64,
    pub(super) frames_dropped_late: u64,
    pub(super) stale_outputs_rejected: u64,
    pub(super) video_bytes_copied: u64,
    pub(super) audio_bytes_copied: u64,
    pub(super) guest_lease: Option<(MediaFrameLeaseId, MediaGeneration)>,
    pub(super) last_leased_pts_ms: Option<u64>,
    pub(super) next_guest_lease_id: u64,
    hls: Option<Box<hls::Playlist>>,
    remote: Option<std::rc::Rc<std::cell::RefCell<streaming::RemoteStream>>>,
    pub(super) source_file: Option<wasos_protocol::FileHandle>,
}

impl MediaPlaybackSlot {
    fn snapshot(&self) -> MediaPlaybackSnapshot {
        MediaPlaybackSnapshot {
            state: self.state,
            generation: self.generation,
            nav_generation: self.nav_generation,
            position_ms: self.position_ms,
            clock_ms: self.clock_ms,
            paused: self.paused,
            volume_pct: self.volume_pct,
            audio_stream: self.audio_stream,
            plane_handles: self.plane_handles,
            width: self.width,
            height: self.height,
            last_presented_pts_ms: self.last_presented_pts_ms,
            pending_video_frames: self.pending_video.len(),
            pending_video_bytes: self.pending_video_bytes,
            pending_audio_bytes: self.pending_audio_bytes,
            frames_presented: self.frames_presented,
            frames_dropped_late: self.frames_dropped_late,
            stale_outputs_rejected: self.stale_outputs_rejected,
            video_bytes_copied: self.video_bytes_copied,
            audio_bytes_copied: self.audio_bytes_copied,
        }
    }
}

#[derive(Clone, Copy, Debug)]

pub(super) struct MediaSourceGrant {
    pub(super) owner: SessionId,
    pub(super) nav_generation: NavGeneration,
    pub(super) playback_id: u64,
    pub(super) revoked: bool,
}

pub(in crate::host) struct MediaPlaybackState {
    pub(super) next_id: u64,
    pub(super) slots: BTreeMap<u64, MediaPlaybackSlot>,
    pub(super) next_source_token: u64,
    pub(super) sources: BTreeMap<u64, MediaSourceGrant>,
    pub(super) next_open_token: u64,
    pub(super) open_handles: BTreeMap<u64, (SessionId, u64)>,
    pub(super) dirty_closes: Vec<MediaPlaybackSlot>,
    pub(super) dirty_opens: Vec<(u64, SessionId, NavGeneration, wasos_protocol::FileHandle)>,
    images: BTreeMap<u64, images::ImageJob>,
    pub(super) direct_readers: Vec<(
        SessionId,
        String,
        std::sync::Weak<std::sync::atomic::AtomicBool>,
    )>,
    pub(super) dirty_url_opens: Vec<(u64, SessionId, NavGeneration, String)>,
    pub(super) dirty_seeks: Vec<u64>,
    pub(super) dirty_pauses: Vec<(u64, bool)>,
    pub(super) dirty_preview_releases: Vec<(SessionId, [GpuHandle; 3])>,
    pub(super) async_media_open: bool,
}

impl Default for MediaPlaybackState {
    fn default() -> Self {
        Self {
            next_id: 1,
            slots: BTreeMap::new(),
            next_source_token: 1,
            sources: BTreeMap::new(),
            next_open_token: 1,
            open_handles: BTreeMap::new(),
            dirty_closes: Vec::new(),
            dirty_opens: Vec::new(),
            direct_readers: Vec::new(),
            dirty_url_opens: Vec::new(),
            images: BTreeMap::new(),
            dirty_seeks: Vec::new(),
            dirty_pauses: Vec::new(),
            dirty_preview_releases: Vec::new(),
            async_media_open: false,
        }
    }
}

impl MediaPlaybackState {
    /// La instancia puede adivinar un identificador antes de pedir los planos.
    /// Conservar la protección hasta que termine el turno, también tras un cierre diferido.
    pub(in crate::host) fn gpu_handles(&self, owner: SessionId) -> Vec<GpuHandle> {
        self.slots
            .values()
            .chain(&self.dirty_closes)
            .filter(|slot| slot.owner == owner)
            .flat_map(|slot| {
                slot.plane_handles
                    .into_iter()
                    .chain(slot.preview_handles)
                    .flatten()
            })
            .chain(
                self.dirty_preview_releases
                    .iter()
                    .filter(|(session, _)| *session == owner)
                    .flat_map(|(_, handles)| handles.iter().copied()),
            )
            .collect()
    }

    fn stats(&self) -> MediaPlaybackStats {
        let mut s = MediaPlaybackStats {
            active_playbacks: self.slots.len(),
            ..Default::default()
        };
        for slot in self.slots.values() {
            if slot.plane_handles.is_some() {
                s.active_plane_textures += 3;
            }
            if slot.audio_stream.is_some() {
                s.active_audio_streams += 1;
            }
            s.pending_video_frames += slot.pending_video.len();
            s.pending_video_bytes += slot.pending_video_bytes;
            s.pending_audio_bytes += slot.pending_audio_bytes;
            s.frames_presented = s.frames_presented.saturating_add(slot.frames_presented);
            s.frames_dropped_late = s
                .frames_dropped_late
                .saturating_add(slot.frames_dropped_late);
            s.stale_outputs_rejected = s
                .stale_outputs_rejected
                .saturating_add(slot.stale_outputs_rejected);
            s.video_bytes_copied = s.video_bytes_copied.saturating_add(slot.video_bytes_copied);
            s.audio_bytes_copied = s.audio_bytes_copied.saturating_add(slot.audio_bytes_copied);
        }
        s
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaStats {
    pub helper_configured: bool,
    pub active_sessions: usize,
    pub active_helpers: usize,
    pub total_requests: u64,
    pub timeouts: u64,
    pub protocol_errors: u64,
}

#[allow(dead_code)]

pub(crate) trait MediaBackend {
    fn helper_path(&self) -> Option<&std::path::Path>;
    fn worker_for(&self, owner: SessionId) -> Result<Box<dyn MediaBackend + Send>, MediaError>;
    fn spawn_stream_pump(
        &self,
        session: SessionId,
        helper_path_fallback: Option<PathBuf>,
        max_audio_queued_bytes: usize,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        open_reader: Box<
            dyn FnOnce() -> Result<(Box<dyn MediaRangeReader>, u64), MediaError> + Send,
        >,
    ) -> Result<Box<dyn MediaStreamHandle>, MediaError>;
    fn spawn_image_decode(
        &self,
        session: SessionId,
        path: &std::path::Path,
        encoded: std::sync::Arc<[u8]>,
        w: u32,
        h: u32,
    ) -> Result<Box<dyn MediaImageJob>, MediaError>;
    fn scale_pcm_f32le(&mut self, bytes: &mut [u8], volume_pct: u8);
    fn decode_image(
        &self,
        path: &std::path::Path,
        bytes: &[u8],
        w: u32,
        h: u32,
    ) -> Result<(u32, u32, Vec<u8>), MediaError>;
    fn poll_frames(
        &mut self,
        session: SessionId,
        handle: u64,
        video_slots: usize,
        video_bytes: usize,
        audio_bytes: usize,
        make_reader: &mut dyn FnMut() -> Result<Box<dyn MediaRangeReader>, MediaError>,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError>;
    fn stats(&self) -> MediaStats;
    fn configure_helper(
        &mut self,
        path: PathBuf,
        io_timeout: Duration,
        max_payload_bytes: usize,
    ) -> Result<(), MediaError>;
    fn open_helper_session(&mut self, session: SessionId) -> Result<u64, MediaError>;
    fn exchange_range(
        &mut self,
        session: SessionId,
        handle: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), MediaError>;
    fn check_source_format(&self, raw_url: &str) -> Result<(), MediaError>;
    fn open_supported_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        max_audio_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<OpenedMediaTracks, MediaError>;
    fn probe_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<Mp4ProbeResult, MediaError>;
    fn open_h264_video(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoStreamInfo, MediaError>;
    fn next_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoFramePoll, MediaError>;
    fn release_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError>;
    fn open_aac_audio(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        target_format: AudioFormat,
        max_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioStreamInfo, MediaError>;
    fn next_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioFramePoll, MediaError>;
    fn release_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError>;
    fn pump_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<bool, MediaError>;
    fn pop_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<DecodedAudioFrame>, MediaError>;
    fn audio_queue_stats(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<AudioQueueStats, MediaError>;
    fn seek_streams(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<(), MediaError>;
    fn close_helper_session(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_media_backend(
        &self,
        backend: Box<dyn MediaBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.media.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.media.replace(Some((id, backend)));
        Ok(())
    }

    pub fn set_async_media_open(&self, enabled: bool) {
        self.media_playback.borrow_mut().async_media_open = enabled;
    }

    pub fn has_media_backend(&self) -> bool {
        self.media.borrow().is_some()
    }

    pub fn media_stats(&self) -> Result<MediaStats, MediaError> {
        let media = self.media.borrow();
        let (_, backend) = media.as_ref().ok_or(MediaError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn configure_media_helper(
        &self,
        path: impl Into<PathBuf>,
        io_timeout: Duration,
        max_payload_bytes: usize,
    ) -> Result<(), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.configure_helper(path.into(), io_timeout, max_payload_bytes)
    }

    pub fn media_open_helper_session(&self, session: SessionId) -> Result<u64, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.open_helper_session(session)
    }

    pub fn media_exchange_range(
        &self,
        session: SessionId,
        handle: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.exchange_range(session, handle, offset, data)
    }

    pub(super) fn media_check_source_format(&self, raw_url: &str) -> Result<(), MediaError> {
        let media = self.media.borrow();
        let (_, backend) = media.as_ref().ok_or(MediaError::Unavailable)?;
        backend.check_source_format(raw_url)
    }

    pub(super) fn media_open_supported_mp4_tracks(
        &self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        max_audio_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<OpenedMediaTracks, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.open_supported_mp4_tracks(
            session,
            handle,
            source_size,
            max_audio_queued_bytes,
            read_range,
        )
    }

    pub fn media_probe_mp4_tracks(
        &self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<Mp4ProbeResult, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.probe_mp4_tracks(session, handle, source_size, read_range)
    }

    pub fn media_open_h264_video(
        &self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoStreamInfo, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.open_h264_video(session, handle, source_size, read_range)
    }

    pub fn media_next_video_frame(
        &self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoFramePoll, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.next_video_frame(session, handle, read_range)
    }

    pub fn media_release_video_frame(
        &self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.release_video_frame(session, handle, lease_id, generation)
    }

    pub fn media_open_aac_audio(
        &self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        target_format: AudioFormat,
        max_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioStreamInfo, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.open_aac_audio(
            session,
            handle,
            source_size,
            target_format,
            max_queued_bytes,
            read_range,
        )
    }

    pub fn media_next_audio_frame(
        &self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioFramePoll, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.next_audio_frame(session, handle, read_range)
    }

    pub fn media_release_audio_frame(
        &self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.release_audio_frame(session, handle, lease_id, generation)
    }

    pub fn media_pump_audio_queue(
        &self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<bool, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.pump_audio_queue(session, handle, read_range)
    }

    pub fn media_pop_audio_queue(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<DecodedAudioFrame>, MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.pop_audio_queue(session, handle)
    }

    pub fn media_audio_queue_stats(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<AudioQueueStats, MediaError> {
        let media = self.media.borrow();
        let (_, backend) = media.as_ref().ok_or(MediaError::Unavailable)?;
        backend.audio_queue_stats(session, handle)
    }

    pub fn media_seek_streams(
        &self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<(), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.seek_streams(session, handle, position_ms, read_range)
    }

    pub fn media_close_helper_session(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<(), MediaError> {
        let mut media = self.media.borrow_mut();
        let (_, backend) = media.as_mut().ok_or(MediaError::Unavailable)?;
        backend.close_helper_session(session, handle)
    }

    pub fn remove_media(&self) -> bool {
        let Some((id, mut backend)) = self.media.take() else {
            return false;
        };
        self.clear_media_playbacks();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
