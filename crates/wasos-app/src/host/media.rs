use super::Host;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use wasos_protocol::{
    AudioFormat, AudioSampleFormat, AudioStreamId, BlockError, DuplicateProvider, GpuBufferUsage,
    GpuHandle, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout, MediaAbiBridge,
    MediaAbiFrameMeta, MediaAbiInfo, MediaAudioFrame, MediaCodec, MediaError, MediaFrameLeaseId,
    MediaGeneration, MediaLimits, MediaPixelFormat, MediaPollStatus, MediaStreamState,
    MediaTimeBase, MediaTrackConfig, MediaTrackId, MediaTrackInfo, MediaTrackKind, MediaVideoFrame,
    NavGeneration, Provider, SessionId, VerifiedOrigin,
};

const WGSL_MEDIA_YUV: &str = "@group(0) @binding(0) var y: texture_2d<f32>; @group(0) @binding(1) var u: texture_2d<f32>; @group(0) @binding(2) var v: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }; @vertex fn vs_main(@location(0) p: vec3f) -> VOut { var o: VOut; o.pos = vec4f(p, 1.); o.uv = vec2f((p.x + 1.) * 0.5, (1. - p.y) * 0.5); return o; } @fragment fn fs_main(i: VOut) -> @location(0) vec4f { let l = textureSample(y, smp, i.uv).r; let cb = textureSample(u, smp, i.uv).r - 0.5; let cr = textureSample(v, smp, i.uv).r - 0.5; return vec4f(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.); }";
const MEDIA_QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];
const MEDIA_FIXTURE_HELPER_MAX_PAYLOAD: usize = 2 * 1024 * 1024;
const MEDIA_FIXTURE_HELPER_TIMEOUT: Duration = Duration::from_secs(10);

pub const MEDIA_PLAYBACK_MAX_PENDING_VIDEO: usize = 4;
pub const MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES: usize = 8 * 1024 * 1024;
pub const MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES: usize = 64 * 1024;
pub const MEDIA_PLAYBACK_AUDIO_RING_BYTES: usize = 256 * 1024;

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

struct MediaFixturePump {
    helper_handle: u64,
    file: Rc<RefCell<std::fs::File>>,
    file_len: u64,
    has_video: bool,
    has_audio: bool,
    video_eof: bool,
    audio_eof: bool,
    ended_notified: bool,
    skip_video_until_ms: Option<u64>,
    skip_audio_until_ms: Option<u64>,
}

fn scale_pcm_f32le(bytes: &[u8], volume_pct: u8) -> Vec<u8> {
    if volume_pct >= 100 {
        return bytes.to_vec();
    }
    let gain = (volume_pct as f32) / 100.0;
    let mut out = bytes.to_vec();
    for chunk in out.chunks_exact_mut(4) {
        let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let scaled = if volume_pct == 0 { 0.0 } else { s * gain };
        chunk.copy_from_slice(&scaled.to_le_bytes());
    }
    out
}

fn read_fixture_range(
    file: &Rc<RefCell<std::fs::File>>,
    file_len: u64,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, MediaError> {
    let end = offset
        .checked_add(len as u64)
        .ok_or(MediaError::InvalidRange)?;
    if end > file_len {
        return Err(MediaError::InvalidRange);
    }
    let mut f = file.borrow_mut();
    f.seek(SeekFrom::Start(offset))
        .map_err(|_| MediaError::Crashed)?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(|_| MediaError::Crashed)?;
    Ok(buf)
}

struct MediaPlaybackSlot {
    owner: SessionId,
    state: MediaStreamState,
    generation: MediaGeneration,
    nav_generation: NavGeneration,
    position_ms: u64,
    clock_ms: u64,
    paused: bool,
    volume_pct: u8,
    width: u32,
    height: u32,
    duration_ms: Option<u64>,
    audio_format: Option<AudioFormat>,
    audio_stream: Option<AudioStreamId>,
    plane_handles: Option<[GpuHandle; 3]>,
    preview_handles: Option<[GpuHandle; 3]>,
    fixture: Option<MediaFixturePump>,
    last_presented_pts_ms: Option<u64>,
    pending_video: VecDeque<DecodedVideoFrame>,
    pending_video_bytes: usize,
    pending_audio: VecDeque<Vec<u8>>,
    pending_audio_bytes: usize,
    frames_presented: u64,
    frames_dropped_late: u64,
    stale_outputs_rejected: u64,
    video_bytes_copied: u64,
    audio_bytes_copied: u64,
    guest_lease: Option<(MediaFrameLeaseId, MediaGeneration)>,
    last_leased_pts_ms: Option<u64>,
    next_guest_lease_id: u64,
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
struct MediaSourceGrant {
    owner: SessionId,
    nav_generation: NavGeneration,
    playback_id: u64,
    revoked: bool,
}

pub(super) struct MediaPlaybackState {
    next_id: u64,
    slots: BTreeMap<u64, MediaPlaybackSlot>,
    next_source_token: u64,
    sources: BTreeMap<u64, MediaSourceGrant>,
    next_open_token: u64,
    open_handles: BTreeMap<u64, (SessionId, u64)>,
    dirty_closes: Vec<MediaPlaybackSlot>,
    dirty_opens: Vec<(u64, SessionId, NavGeneration, wasos_protocol::FileHandle)>,
    dirty_seeks: Vec<u64>,
    dirty_pauses: Vec<(u64, bool)>,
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
            dirty_seeks: Vec::new(),
            dirty_pauses: Vec::new(),
        }
    }
}

pub(super) struct HostMediaAbiBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) playback: &'a mut MediaPlaybackState,
}

impl HostMediaAbiBridge<'_> {
    fn resolve_open(&self, session: SessionId, open_handle: u64) -> Result<u64, MediaError> {
        let (owner, pb_id) = self
            .playback
            .open_handles
            .get(&open_handle)
            .copied()
            .ok_or(MediaError::DecoderNotFound)?;
        if owner != session {
            return Err(MediaError::WrongOwner);
        }
        Ok(pb_id)
    }
}

impl MediaAbiBridge for HostMediaAbiBridge<'_> {
    fn open(&mut self, session: SessionId, source_handle: u64) -> Result<u64, MediaError> {
        let grant = self
            .playback
            .sources
            .get(&source_handle)
            .copied()
            .ok_or(MediaError::InvalidLease)?;
        if grant.revoked || grant.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if let Ok((_, cur_gen)) = &self.binding
            && grant.nav_generation.0 != 0
            && grant.nav_generation != *cur_gen
        {
            return Err(MediaError::StaleGeneration);
        }
        if !self.playback.slots.contains_key(&grant.playback_id) {
            return Err(MediaError::DecoderNotFound);
        }
        let open_id = self.playback.next_open_token;
        self.playback.next_open_token = self.playback.next_open_token.checked_add(1).unwrap_or(1);
        self.playback
            .open_handles
            .insert(open_id, (session, grant.playback_id));
        Ok(open_id)
    }

    fn open_file(
        &mut self,
        session: SessionId,
        file: wasos_protocol::FileHandle,
    ) -> Result<u64, MediaError> {
        let nav_gen = match &self.binding {
            Ok((_, g)) => *g,
            Err(BlockError::Unavailable) => NavGeneration(0),
            Err(_) => return Err(MediaError::StaleGeneration),
        };
        let pb_id = self.playback.next_id;
        self.playback.next_id = self.playback.next_id.checked_add(1).unwrap_or(1);
        let open_id = self.playback.next_open_token;
        self.playback.next_open_token = self.playback.next_open_token.checked_add(1).unwrap_or(1);
        self.playback.slots.insert(
            pb_id,
            MediaPlaybackSlot {
                owner: session,
                state: MediaStreamState::Opening,
                generation: MediaGeneration(1),
                nav_generation: nav_gen,
                position_ms: 0,
                clock_ms: 0,
                paused: false,
                volume_pct: 100,
                width: 0,
                height: 0,
                duration_ms: None,
                audio_format: None,
                audio_stream: None,
                plane_handles: None,
                preview_handles: None,
                fixture: None,
                last_presented_pts_ms: None,
                pending_video: VecDeque::new(),
                pending_video_bytes: 0,
                pending_audio: VecDeque::new(),
                pending_audio_bytes: 0,
                frames_presented: 0,
                frames_dropped_late: 0,
                stale_outputs_rejected: 0,
                video_bytes_copied: 0,
                audio_bytes_copied: 0,
                guest_lease: None,
                last_leased_pts_ms: None,
                next_guest_lease_id: 1,
            },
        );
        self.playback.open_handles.insert(open_id, (session, pb_id));
        self.playback
            .dirty_opens
            .push((pb_id, session, nav_gen, file));
        Ok(open_id)
    }

    fn info(&self, session: SessionId, handle: u64) -> Result<MediaAbiInfo, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Failed {
            return Err(MediaError::Unsupported);
        }
        let (sample_rate_hz, channels) = slot
            .audio_format
            .map_or((0, 0), |f| (f.sample_rate_hz, f.channels as u32));
        Ok(MediaAbiInfo {
            state: slot.state,
            has_video: slot.plane_handles.is_some(),
            has_audio: slot.audio_format.is_some(),
            eof: slot.state == MediaStreamState::Ended,
            width: slot.width,
            height: slot.height,
            sample_rate_hz,
            channels,
            position_ms: slot.clock_ms,
            duration_ms: slot.duration_ms,
            generation: slot.generation,
        })
    }

    fn set_paused(
        &mut self,
        session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.paused != paused {
            slot.position_ms = slot.clock_ms;
            self.playback.dirty_pauses.push((pb_id, paused));
        }
        slot.paused = paused;
        slot.state = if paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        Ok(())
    }

    fn set_volume(
        &mut self,
        session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        slot.volume_pct = volume_pct.min(100);
        Ok(())
    }

    fn seek(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        slot.generation = slot.generation.next();
        slot.position_ms = position_ms;
        slot.clock_ms = position_ms;
        slot.last_presented_pts_ms = None;
        slot.last_leased_pts_ms = None;
        slot.guest_lease = None;
        slot.pending_video.clear();
        slot.pending_video_bytes = 0;
        slot.pending_audio.clear();
        slot.pending_audio_bytes = 0;
        slot.state = if slot.paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        let next_gen = slot.generation;
        self.playback.dirty_seeks.push(pb_id);
        Ok(next_gen)
    }

    fn poll_frame(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Failed {
            return Err(MediaError::Unsupported);
        }
        if slot.state == MediaStreamState::Opening {
            return Ok(MediaAbiFrameMeta {
                lease_id: MediaFrameLeaseId(0),
                pts_ms: 0,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Pending,
            });
        }
        if slot.state == MediaStreamState::Ended {
            return Ok(MediaAbiFrameMeta {
                lease_id: MediaFrameLeaseId(0),
                pts_ms: slot.clock_ms,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Eof,
            });
        }
        if slot.guest_lease.is_none()
            && let Some(pts_ms) = slot.last_presented_pts_ms
            && slot.last_leased_pts_ms != Some(pts_ms)
        {
            let lease_id = MediaFrameLeaseId(slot.next_guest_lease_id);
            slot.next_guest_lease_id = slot.next_guest_lease_id.wrapping_add(1).max(1);
            slot.guest_lease = Some((lease_id, slot.generation));
            slot.last_leased_pts_ms = Some(pts_ms);
            return Ok(MediaAbiFrameMeta {
                lease_id,
                pts_ms,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Ready,
            });
        }
        Ok(MediaAbiFrameMeta {
            lease_id: MediaFrameLeaseId(0),
            pts_ms: slot.clock_ms,
            generation: slot.generation,
            kind: MediaTrackKind::Video,
            status: MediaPollStatus::Pending,
        })
    }

    fn release_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation {
            return Err(MediaError::StaleGeneration);
        }
        let Some((active_id, active_gen)) = slot.guest_lease else {
            return Err(MediaError::LeaseAlreadyReleased);
        };
        if active_gen != generation {
            return Err(MediaError::StaleGeneration);
        }
        if active_id != lease_id {
            return Err(MediaError::InvalidLease);
        }
        slot.guest_lease = None;
        Ok(())
    }

    fn close(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        self.playback.open_handles.remove(&handle);
        if let Some(removed) = self.playback.slots.remove(&pb_id) {
            self.playback.dirty_closes.push(removed);
        }
        Ok(())
    }
}

impl MediaPlaybackState {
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

    pub fn media_playback_open(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        width: u32,
        height: u32,
        audio_format: Option<AudioFormat>,
    ) -> Result<u64, MediaError> {
        if !self.has_media_backend() {
            return Err(MediaError::Unavailable);
        }
        if nav_gen.0 != 0 && self.nav.borrow().is_some() {
            self.nav_validate_generation(session, nav_gen)
                .map_err(|_| MediaError::StaleGeneration)?;
        }
        let has_video = width > 0 || height > 0;
        if !has_video && audio_format.is_none() {
            return Err(MediaError::InvalidConfig);
        }
        if has_video {
            MediaLimits::default().validate_frame_bytes(
                width,
                height,
                MediaPixelFormat::Yuv420p,
            )?;
        }

        let plane_handles = if has_video {
            let mut gpu = self.gpu.borrow_mut();
            let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
            let bridge = backend.as_bridge_mut();
            let y_desc = GpuTextureDesc {
                width,
                height,
                format: GpuTextureFormat::R8Unorm,
            };
            let uv_desc = GpuTextureDesc {
                width: width / 2,
                height: height / 2,
                format: GpuTextureFormat::R8Unorm,
            };
            let y = bridge
                .create_texture(session, y_desc)
                .map_err(|_| MediaError::QuotaExceeded)?;
            let u = match bridge.create_texture(session, uv_desc) {
                Ok(h) => h,
                Err(_) => {
                    let _ = bridge.destroy_handle(session, y);
                    return Err(MediaError::QuotaExceeded);
                }
            };
            let v = match bridge.create_texture(session, uv_desc) {
                Ok(h) => h,
                Err(_) => {
                    let _ = bridge.destroy_handle(session, y);
                    let _ = bridge.destroy_handle(session, u);
                    return Err(MediaError::QuotaExceeded);
                }
            };
            Some([y, u, v])
        } else {
            None
        };

        let audio_stream = if let Some(fmt) = audio_format {
            let mut audio = self.audio.borrow_mut();
            let Some((_, backend)) = audio.as_mut() else {
                drop(audio);
                if let Some(handles) = plane_handles {
                    self.destroy_plane_handles(session, handles);
                }
                return Err(MediaError::Unavailable);
            };
            match backend
                .as_bridge_mut()
                .open_stream(session, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
            {
                Ok(stream) => Some(stream),
                Err(_) => {
                    drop(audio);
                    if let Some(handles) = plane_handles {
                        self.destroy_plane_handles(session, handles);
                    }
                    return Err(MediaError::QuotaExceeded);
                }
            }
        } else {
            None
        };

        let mut pb = self.media_playback.borrow_mut();
        let id = pb.next_id;
        pb.next_id = pb.next_id.checked_add(1).unwrap_or(1);
        pb.slots.insert(
            id,
            MediaPlaybackSlot {
                owner: session,
                state: MediaStreamState::Ready,
                generation: MediaGeneration(1),
                nav_generation: nav_gen,
                position_ms: 0,
                clock_ms: 0,
                paused: false,
                volume_pct: 100,
                width,
                height,
                duration_ms: None,
                audio_format,
                audio_stream,
                plane_handles,
                preview_handles: None,
                fixture: None,
                last_presented_pts_ms: None,
                pending_video: VecDeque::new(),
                pending_video_bytes: 0,
                pending_audio: VecDeque::new(),
                pending_audio_bytes: 0,
                frames_presented: 0,
                frames_dropped_late: 0,
                stale_outputs_rejected: 0,
                video_bytes_copied: 0,
                audio_bytes_copied: 0,
                guest_lease: None,
                last_leased_pts_ms: None,
                next_guest_lease_id: 1,
            },
        );
        Ok(id)
    }

    pub fn media_playback_set_paused(
        &self,
        session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let changed = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            let changed = slot.paused != paused;
            if changed {
                slot.position_ms = slot.clock_ms;
            }
            slot.paused = paused;
            slot.state = if paused {
                MediaStreamState::Paused
            } else {
                MediaStreamState::Playing
            };
            changed
        };
        if changed {
            self.apply_playback_pause_audio(handle, paused);
        }
        Ok(())
    }

    fn apply_playback_pause_audio(&self, pb_id: u64, paused: bool) {
        let (owner, fmt, old_stream, position_ms, has_fixture) = {
            let pb = self.media_playback.borrow();
            let Some(slot) = pb.slots.get(&pb_id) else {
                return;
            };
            (
                slot.owner,
                slot.audio_format,
                slot.audio_stream,
                slot.position_ms,
                slot.fixture.is_some(),
            )
        };
        let Some(fmt) = fmt else {
            return;
        };
        let new_stream = if paused {
            if let Some(old) = old_stream
                && let Ok(mut audio) = self.audio.try_borrow_mut()
                && let Some((_, backend)) = audio.as_mut()
            {
                let _ = backend.as_bridge_mut().close_stream(owner, old);
            }
            None
        } else {
            let mut audio = self.audio.borrow_mut();
            if let Some((_, backend)) = audio.as_mut() {
                let bridge = backend.as_bridge_mut();
                if let Some(old) = old_stream {
                    let _ = bridge.close_stream(owner, old);
                }
                bridge
                    .open_stream(owner, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                    .ok()
            } else {
                None
            }
        };
        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
            slot.audio_stream = new_stream;
        }
        if !paused && has_fixture {
            let _ = self.reopen_fixture_for_seek(owner, pb_id, position_ms);
        }
    }

    pub fn media_playback_set_volume(
        &self,
        session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        slot.volume_pct = volume_pct.min(100);
        Ok(())
    }

    pub fn media_playback_seek(
        &self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let (audio_format, old_stream) = {
            let pb = self.media_playback.borrow();
            let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            (slot.audio_format, slot.audio_stream)
        };

        let new_stream = if let Some(fmt) = audio_format {
            let mut audio = self.audio.borrow_mut();
            if let Some((_, backend)) = audio.as_mut() {
                let bridge = backend.as_bridge_mut();
                if let Some(old) = old_stream {
                    let _ = bridge.close_stream(session, old);
                }
                Some(
                    bridge
                        .open_stream(session, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                        .map_err(|_| MediaError::QuotaExceeded)?,
                )
            } else {
                None
            }
        } else {
            None
        };

        let (new_gen, has_fixture) = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            slot.generation = slot.generation.next();
            slot.position_ms = position_ms;
            slot.clock_ms = position_ms;
            slot.audio_stream = new_stream;
            slot.last_presented_pts_ms = None;
            slot.pending_video.clear();
            slot.pending_video_bytes = 0;
            slot.pending_audio.clear();
            slot.pending_audio_bytes = 0;
            slot.state = if slot.paused {
                MediaStreamState::Paused
            } else {
                MediaStreamState::Playing
            };
            (slot.generation, slot.fixture.is_some())
        };
        if has_fixture {
            self.reopen_fixture_for_seek(session, handle, position_ms)?;
        }
        Ok(new_gen)
    }

    fn reopen_fixture_for_seek(
        &self,
        session: SessionId,
        pb_id: u64,
        position_ms: u64,
    ) -> Result<(), MediaError> {
        let (old_helper, file, file_len, has_video, has_audio, audio_format) = {
            let pb = self.media_playback.borrow();
            let slot = pb.slots.get(&pb_id).ok_or(MediaError::DecoderNotFound)?;
            let Some(fx) = slot.fixture.as_ref() else {
                return Ok(());
            };
            (
                fx.helper_handle,
                Rc::clone(&fx.file),
                fx.file_len,
                fx.has_video,
                fx.has_audio,
                slot.audio_format,
            )
        };
        let _ = self.media_close_helper_session(session, old_helper);

        let new_helper = self.media_open_helper_session(session)?;
        if has_video
            && let Err(err) =
                self.media_open_h264_video(session, new_helper, file_len, &mut |o, l| {
                    read_fixture_range(&file, file_len, o, l)
                })
        {
            let _ = self.media_close_helper_session(session, new_helper);
            return Err(err);
        }
        if has_audio {
            let fmt = audio_format.ok_or(MediaError::InvalidConfig)?;
            if let Err(err) = self.media_open_aac_audio(
                session,
                new_helper,
                file_len,
                fmt,
                MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
                &mut |o, l| read_fixture_range(&file, file_len, o, l),
            ) {
                let _ = self.media_close_helper_session(session, new_helper);
                return Err(err);
            }
        }

        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
            && let Some(fx) = slot.fixture.as_mut()
        {
            fx.helper_handle = new_helper;
            fx.video_eof = !has_video;
            fx.audio_eof = !has_audio;
            fx.ended_notified = false;
            fx.skip_video_until_ms = if has_video && position_ms > 0 {
                Some(position_ms)
            } else {
                None
            };
            fx.skip_audio_until_ms = if has_audio && position_ms > 0 {
                Some(position_ms)
            } else {
                None
            };
        } else {
            let _ = self.media_close_helper_session(session, new_helper);
        }
        Ok(())
    }

    pub fn media_playback_submit_video(
        &self,
        session: SessionId,
        handle: u64,
        generation: MediaGeneration,
        nav_gen: NavGeneration,
        frame: DecodedVideoFrame,
    ) -> Result<(), MediaError> {
        frame.meta.validate(&MediaLimits::default())?;
        if frame.meta.format != MediaPixelFormat::Yuv420p {
            return Err(MediaError::Unsupported);
        }
        if frame.data.len() != frame.meta.lease.capacity_bytes {
            return Err(MediaError::InvalidRange);
        }

        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation || nav_gen != slot.nav_generation {
            slot.stale_outputs_rejected = slot.stale_outputs_rejected.saturating_add(1);
            return Err(MediaError::StaleGeneration);
        }
        if slot.width != frame.meta.width || slot.height != frame.meta.height {
            return Err(MediaError::InvalidDimensions);
        }
        if slot.pending_video.len() >= MEDIA_PLAYBACK_MAX_PENDING_VIDEO {
            return Err(MediaError::BufferFull);
        }
        let next_bytes = slot
            .pending_video_bytes
            .checked_add(frame.data.len())
            .ok_or(MediaError::BufferFull)?;
        if next_bytes > MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES {
            return Err(MediaError::BufferFull);
        }
        slot.pending_video_bytes = next_bytes;
        let pts_ms = frame.meta.pts_ms;
        let insert_at = slot
            .pending_video
            .iter()
            .position(|existing| existing.meta.pts_ms > pts_ms)
            .unwrap_or(slot.pending_video.len());
        slot.pending_video.insert(insert_at, frame);
        Ok(())
    }

    pub fn media_playback_submit_audio(
        &self,
        session: SessionId,
        handle: u64,
        generation: MediaGeneration,
        nav_gen: NavGeneration,
        chunk: DecodedAudioFrame,
    ) -> Result<(), MediaError> {
        chunk.meta.validate(&MediaLimits::default())?;
        if chunk.data.len() != chunk.meta.byte_len {
            return Err(MediaError::InvalidPacket);
        }

        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation || nav_gen != slot.nav_generation {
            slot.stale_outputs_rejected = slot.stale_outputs_rejected.saturating_add(1);
            return Err(MediaError::StaleGeneration);
        }
        if slot.audio_format != Some(chunk.meta.format) {
            return Err(MediaError::InvalidConfig);
        }
        let next_bytes = slot
            .pending_audio_bytes
            .checked_add(chunk.data.len())
            .ok_or(MediaError::BufferFull)?;
        if next_bytes > MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES {
            return Err(MediaError::BufferFull);
        }
        slot.pending_audio_bytes = next_bytes;
        slot.pending_audio.push_back(chunk.data);
        Ok(())
    }

    pub fn media_playback_tick(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaPlaybackSnapshot, MediaError> {
        let (paused, nav_gen, position_ms, audio_stream, plane_handles) = {
            let pb = self.media_playback.borrow();
            let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            (
                slot.paused,
                slot.nav_generation,
                slot.position_ms,
                slot.audio_stream,
                slot.plane_handles,
            )
        };

        if nav_gen.0 != 0
            && self.nav.borrow().is_some()
            && self.nav_validate_generation(session, nav_gen).is_err()
        {
            let _ = self.media_playback_close(session, handle);
            return Err(MediaError::StaleGeneration);
        }

        if paused {
            return self.media_playback_info(session, handle);
        }

        // Volcar audio pendiente al anillo acotado y leer el reloj real de muestras PCM.
        let mut copied_audio = 0u64;
        let mut audio_clock = position_ms;
        if let Some(stream) = audio_stream {
            let (bpf, volume_pct, mut chunks) = {
                let mut pb = self.media_playback.borrow_mut();
                let slot = pb
                    .slots
                    .get_mut(&handle)
                    .ok_or(MediaError::DecoderNotFound)?;
                let bpf = slot.audio_format.map_or(1, |f| f.bytes_per_frame());
                let volume_pct = slot.volume_pct;
                let taken = std::mem::take(&mut slot.pending_audio);
                slot.pending_audio_bytes = 0;
                (bpf, volume_pct, taken)
            };
            let mut kept = VecDeque::new();
            let mut kept_bytes = 0usize;
            if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
                let bridge = backend.as_bridge_mut();
                while let Some(pcm) = chunks.pop_front() {
                    if !kept.is_empty() {
                        kept_bytes += pcm.len();
                        kept.push_back(pcm);
                        continue;
                    }
                    let out = if volume_pct < 100 {
                        scale_pcm_f32le(&pcm, volume_pct)
                    } else {
                        pcm.clone()
                    };
                    match bridge.write_pcm(session, stream, &out) {
                        Ok(written_frames) => {
                            let written_bytes = written_frames.saturating_mul(bpf).min(pcm.len());
                            copied_audio = copied_audio.saturating_add(written_bytes as u64);
                            if written_bytes < pcm.len() {
                                let rem = pcm[written_bytes..].to_vec();
                                kept_bytes += rem.len();
                                kept.push_back(rem);
                            }
                        }
                        Err(_) => {
                            kept_bytes += pcm.len();
                            kept.push_back(pcm);
                        }
                    }
                }
                if let Ok(ms) = bridge.clock_ms(session, stream) {
                    audio_clock = position_ms.saturating_add(ms);
                }
            } else {
                for pcm in chunks {
                    kept_bytes += pcm.len();
                    kept.push_back(pcm);
                }
            }
            let mut pb = self.media_playback.borrow_mut();
            if let Some(slot) = pb.slots.get_mut(&handle) {
                // Reinsertar los fragmentos que no cupieron respetando orden FIFO.
                for prev in slot.pending_audio.drain(..) {
                    kept_bytes += prev.len();
                    kept.push_back(prev);
                }
                slot.pending_audio = kept;
                slot.pending_audio_bytes = kept_bytes;
                slot.audio_bytes_copied = slot.audio_bytes_copied.saturating_add(copied_audio);
                slot.clock_ms = audio_clock;
                if slot.plane_handles.is_none()
                    && slot.state == MediaStreamState::Ready
                    && (copied_audio > 0 || audio_clock > position_ms)
                {
                    slot.state = MediaStreamState::Playing;
                }
            }
        }

        // Elegir el último frame cuyo `pts_ms` ya llegó según el reloj PCM.
        let (due_frame, dropped) = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            let mut due: Option<DecodedVideoFrame> = None;
            let mut dropped = 0u64;
            while let Some(front) = slot.pending_video.front() {
                if front.meta.pts_ms > slot.clock_ms {
                    break;
                }
                let next = slot.pending_video.pop_front().unwrap();
                slot.pending_video_bytes = slot.pending_video_bytes.saturating_sub(next.data.len());
                if due.is_some() {
                    dropped = dropped.saturating_add(1);
                }
                due = Some(next);
            }
            slot.frames_dropped_late = slot.frames_dropped_late.saturating_add(dropped);
            (due, dropped)
        };
        let _ = dropped;

        if let (Some(frame), Some(handles)) = (due_frame, plane_handles) {
            let copied = self.upload_yuv_planes(session, handles, &frame)?;
            let mut pb = self.media_playback.borrow_mut();
            if let Some(slot) = pb.slots.get_mut(&handle) {
                slot.last_presented_pts_ms = Some(frame.meta.pts_ms);
                slot.frames_presented = slot.frames_presented.saturating_add(1);
                slot.video_bytes_copied = slot.video_bytes_copied.saturating_add(copied as u64);
                slot.state = MediaStreamState::Playing;
            }
        }

        let preview = self
            .media_playback
            .borrow()
            .slots
            .get(&handle)
            .and_then(|s| s.last_presented_pts_ms.and(s.preview_handles));
        if let Some([_shader, vbuf, pipeline]) = preview {
            let _ = self.submit_media_preview(session, pipeline, vbuf);
        }

        self.media_playback_info(session, handle)
    }

    pub fn media_playback_info(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaPlaybackSnapshot, MediaError> {
        let pb = self.media_playback.borrow();
        let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        Ok(slot.snapshot())
    }

    pub fn media_playback_stats(&self) -> MediaPlaybackStats {
        self.media_playback.borrow().stats()
    }

    /// Concede al guest una referencia opaca a un playback ya autorizado por el host.
    pub fn media_grant_source(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        playback_id: u64,
    ) -> Result<u64, MediaError> {
        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get(&playback_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.nav_generation != nav_gen {
            return Err(MediaError::StaleGeneration);
        }
        let token = pb.next_source_token;
        pb.next_source_token = pb.next_source_token.checked_add(1).unwrap_or(1);
        pb.sources.insert(
            token,
            MediaSourceGrant {
                owner: session,
                nav_generation: nav_gen,
                playback_id,
                revoked: false,
            },
        );
        Ok(token)
    }

    pub fn media_revoke_source(&self, session: SessionId, source_handle: u64) -> bool {
        let playback_to_close = {
            let mut pb = self.media_playback.borrow_mut();
            let Some(grant) = pb.sources.get_mut(&source_handle) else {
                return false;
            };
            if grant.owner != session {
                return false;
            }
            grant.revoked = true;
            let pb_id = grant.playback_id;
            pb.open_handles
                .retain(|_, (owner, id)| !(*owner == session && *id == pb_id));
            pb.slots.remove(&pb_id)
        };
        if let Some(slot) = playback_to_close {
            self.release_playback_resources(slot);
        }
        true
    }

    pub fn media_has_active_gpu_playback(&self, session: SessionId) -> bool {
        self.media_playback.borrow().slots.values().any(|s| {
            s.owner == session && s.preview_handles.is_some() && s.last_presented_pts_ms.is_some()
        })
    }

    pub fn media_active_video_dimensions(&self, session: SessionId) -> Option<(u32, u32)> {
        self.media_playback.borrow().slots.values().find_map(|s| {
            (s.owner == session
                && s.preview_handles.is_some()
                && s.last_presented_pts_ms.is_some()
                && s.width > 0
                && s.height > 0)
                .then_some((s.width, s.height))
        })
    }

    /// Abre una muestra MP4 local de laboratorio en solo lectura para la sesión indicada,
    /// lanza el auxiliar nativo confinado, conecta los planos YUV `R8Unorm` con un pipeline
    /// del host y concede una referencia opaca al guest (`(playback_id, source_token)`).
    pub fn media_open_mp4_fixture(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        mp4_path: &Path,
        helper_path: &Path,
    ) -> Result<(u64, u64), MediaError> {
        if !self.has_media_backend() {
            return Err(MediaError::Unavailable);
        }
        if !mp4_path.is_file() || !helper_path.is_file() {
            return Err(MediaError::InvalidConfig);
        }
        let abs_helper = if helper_path.is_absolute() {
            helper_path.to_path_buf()
        } else {
            std::fs::canonicalize(helper_path).map_err(|_| MediaError::InvalidConfig)?
        };
        let file = std::fs::File::open(mp4_path).map_err(|_| MediaError::InvalidConfig)?;
        let file_len = file
            .metadata()
            .map_err(|_| MediaError::InvalidConfig)?
            .len();
        if file_len == 0 {
            return Err(MediaError::InvalidRange);
        }
        let shared_file = Rc::new(RefCell::new(file));

        self.configure_media_helper(
            abs_helper,
            MEDIA_FIXTURE_HELPER_TIMEOUT,
            MEDIA_FIXTURE_HELPER_MAX_PAYLOAD,
        )?;
        let helper_handle = self.media_open_helper_session(session)?;

        let probe =
            match self.media_probe_mp4_tracks(session, helper_handle, file_len, &mut |o, l| {
                read_fixture_range(&shared_file, file_len, o, l)
            }) {
                Ok(p) => p,
                Err(err) => {
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(err);
                }
            };

        let has_video = probe.tracks.iter().any(|t| {
            matches!(
                t.config,
                MediaTrackConfig::Video(v) if matches!(v.codec, MediaCodec::H264 | MediaCodec::Vp9)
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
            let _ = self.media_close_helper_session(session, helper_handle);
            return Err(MediaError::Unsupported);
        }

        let (width, height) = if has_video {
            match self.media_open_h264_video(session, helper_handle, file_len, &mut |o, l| {
                read_fixture_range(&shared_file, file_len, o, l)
            }) {
                Ok(v) => (v.width, v.height),
                Err(err) => {
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(err);
                }
            }
        } else {
            (0, 0)
        };

        let audio_fmt = if has_audio {
            let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32)
                .map_err(|_| MediaError::InvalidConfig)?;
            if let Err(err) = self.media_open_aac_audio(
                session,
                helper_handle,
                file_len,
                fmt,
                MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
                &mut |o, l| read_fixture_range(&shared_file, file_len, o, l),
            ) {
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(err);
            }
            Some(fmt)
        } else {
            None
        };

        let pb_id = match self.media_playback_open(session, nav_gen, width, height, audio_fmt) {
            Ok(id) => id,
            Err(err) => {
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(err);
            }
        };

        let preview_handles = if has_video {
            let plane_handles = self
                .media_playback
                .borrow()
                .slots
                .get(&pb_id)
                .and_then(|s| s.plane_handles);
            if let Some(planes) = plane_handles {
                match self.create_media_preview_pipeline(session, planes) {
                    Ok(handles) => Some(handles),
                    Err(err) => {
                        let _ = self.media_playback_close(session, pb_id);
                        let _ = self.media_close_helper_session(session, helper_handle);
                        return Err(err);
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        {
            let mut pb = self.media_playback.borrow_mut();
            if let Some(slot) = pb.slots.get_mut(&pb_id) {
                slot.duration_ms = probe.duration_ms;
                slot.preview_handles = preview_handles;
                slot.fixture = Some(MediaFixturePump {
                    helper_handle,
                    file: shared_file,
                    file_len,
                    has_video,
                    has_audio,
                    video_eof: !has_video,
                    audio_eof: !has_audio,
                    ended_notified: false,
                    skip_video_until_ms: None,
                    skip_audio_until_ms: None,
                });
            }
        }

        let source_token = match self.media_grant_source(session, nav_gen, pb_id) {
            Ok(tok) => tok,
            Err(err) => {
                let _ = self.media_playback_close(session, pb_id);
                return Err(err);
            }
        };
        Ok((pb_id, source_token))
    }

    pub(super) fn sync_session_media_playbacks(&self, session: SessionId) {
        let ids: Vec<u64> = self
            .media_playback
            .borrow()
            .slots
            .iter()
            .filter(|(_, s)| s.owner == session)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.pump_fixture_for_playback(session, id);
            let _ = self.media_playback_tick(session, id);
            self.update_fixture_eof_state(session, id);
        }
    }

    fn pump_fixture_for_playback(&self, session: SessionId, pb_id: u64) {
        let (
            paused,
            generation,
            nav_gen,
            helper_handle,
            file,
            file_len,
            has_video,
            has_audio,
            mut video_eof,
            mut audio_eof,
            mut skip_video_until_ms,
            mut skip_audio_until_ms,
            mut pending_v,
            mut pending_vb,
            mut pending_ab,
        ) = {
            let pb = self.media_playback.borrow();
            let Some(slot) = pb.slots.get(&pb_id) else {
                return;
            };
            let Some(fx) = slot.fixture.as_ref() else {
                return;
            };
            (
                slot.paused,
                slot.generation,
                slot.nav_generation,
                fx.helper_handle,
                Rc::clone(&fx.file),
                fx.file_len,
                fx.has_video,
                fx.has_audio,
                fx.video_eof,
                fx.audio_eof,
                fx.skip_video_until_ms,
                fx.skip_audio_until_ms,
                slot.pending_video.len(),
                slot.pending_video_bytes,
                slot.pending_audio_bytes,
            )
        };
        if paused {
            return;
        }

        if has_audio && !audio_eof {
            while pending_ab.saturating_add(16 * 1024) <= MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES {
                match self.media_next_audio_frame(session, helper_handle, &mut |o, l| {
                    read_fixture_range(&file, file_len, o, l)
                }) {
                    Ok(AudioFramePoll::Frame(mut chunk)) => {
                        let lease = chunk.meta.lease;
                        let _ = self.media_release_audio_frame(
                            session,
                            helper_handle,
                            lease.id,
                            lease.generation,
                        );
                        if let Some(target_ms) = skip_audio_until_ms {
                            if chunk.meta.pts_ms < target_ms {
                                continue;
                            }
                            skip_audio_until_ms = None;
                        }
                        chunk.meta.lease.generation = generation;
                        pending_ab = pending_ab.saturating_add(chunk.data.len());
                        if self
                            .media_playback_submit_audio(session, pb_id, generation, nav_gen, chunk)
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(AudioFramePoll::Eof) | Err(_) => {
                        audio_eof = true;
                        break;
                    }
                }
            }
        }

        if has_video && !video_eof {
            while pending_v < MEDIA_PLAYBACK_MAX_PENDING_VIDEO
                && pending_vb.saturating_add(2 * 1024 * 1024)
                    <= MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES
            {
                match self.media_next_video_frame(session, helper_handle, &mut |o, l| {
                    read_fixture_range(&file, file_len, o, l)
                }) {
                    Ok(VideoFramePoll::Frame(mut frame)) => {
                        let lease = frame.meta.lease;
                        let _ = self.media_release_video_frame(
                            session,
                            helper_handle,
                            lease.id,
                            lease.generation,
                        );
                        if let Some(target_ms) = skip_video_until_ms {
                            if frame.meta.pts_ms < target_ms {
                                continue;
                            }
                            skip_video_until_ms = None;
                        }
                        frame.meta.lease.generation = generation;
                        pending_v += 1;
                        pending_vb = pending_vb.saturating_add(frame.data.len());
                        if self
                            .media_playback_submit_video(session, pb_id, generation, nav_gen, frame)
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(VideoFramePoll::Eof) | Err(_) => {
                        video_eof = true;
                        break;
                    }
                }
            }
        }

        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
            && let Some(fx) = slot.fixture.as_mut()
        {
            fx.video_eof = video_eof;
            fx.audio_eof = audio_eof;
            fx.skip_video_until_ms = skip_video_until_ms;
            fx.skip_audio_until_ms = skip_audio_until_ms;
        }
    }

    fn update_fixture_eof_state(&self, _session: SessionId, pb_id: u64) {
        let mut pb = self.media_playback.borrow_mut();
        if let Some(slot) = pb.slots.get_mut(&pb_id)
            && let Some(fx) = slot.fixture.as_mut()
            && fx.video_eof
            && fx.audio_eof
            && slot.pending_video.is_empty()
            && slot.pending_audio.is_empty()
            && !fx.ended_notified
        {
            slot.state = MediaStreamState::Ended;
            fx.ended_notified = true;
        }
    }

    fn create_media_preview_pipeline(
        &self,
        session: SessionId,
        planes: [GpuHandle; 3],
    ) -> Result<[GpuHandle; 3], MediaError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        let bridge = backend.as_bridge_mut();
        let shader = bridge
            .create_shader(session, WGSL_MEDIA_YUV)
            .map_err(|_| MediaError::Crashed)?;
        let vbytes: Vec<u8> = MEDIA_QUAD_VERTS
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let vbuf = match bridge.create_buffer(session, GpuBufferUsage::Vertex, vbytes.len()) {
            Ok(h) => h,
            Err(_) => {
                let _ = bridge.destroy_handle(session, shader);
                return Err(MediaError::QuotaExceeded);
            }
        };
        if bridge.write_buffer(session, vbuf, 0, &vbytes).is_err() {
            let _ = bridge.destroy_handle(session, vbuf);
            let _ = bridge.destroy_handle(session, shader);
            return Err(MediaError::Crashed);
        }
        let desc = GpuPipelineDesc {
            shader,
            vertex_layout: GpuVertexLayout::Pos3Color3,
            depth_test: false,
            cull_back: false,
        };
        let pipeline = match bridge.create_texture_pipeline(session, desc, &planes) {
            Ok(h) => h,
            Err(_) => {
                let _ = bridge.destroy_handle(session, vbuf);
                let _ = bridge.destroy_handle(session, shader);
                return Err(MediaError::Crashed);
            }
        };
        Ok([shader, vbuf, pipeline])
    }

    fn submit_media_preview(
        &self,
        session: SessionId,
        pipeline: GpuHandle,
        vbuf: GpuHandle,
    ) -> Result<(), MediaError> {
        let mut cmds = [0u8; 23];
        cmds[0] = 2; // SetPipeline
        cmds[1..5].copy_from_slice(&pipeline.0.to_le_bytes());
        cmds[5] = 3; // SetVertexBuffer
        cmds[6..10].copy_from_slice(&0u32.to_le_bytes());
        cmds[10..14].copy_from_slice(&vbuf.0.to_le_bytes());
        cmds[14] = 6; // Draw
        cmds[15..19].copy_from_slice(&3u32.to_le_bytes());
        cmds[19..23].copy_from_slice(&0u32.to_le_bytes());
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        backend
            .as_bridge_mut()
            .submit_commands(session, &cmds)
            .map_err(|_| MediaError::Crashed)
    }

    fn resolve_media_helper_path() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("wasos-media-helper"));
            if let Some(p1) = dir.parent() {
                candidates.push(p1.join("wasos-media-helper"));
                if let Some(p2) = p1.parent() {
                    candidates.push(p2.join("wasos-media-helper"));
                }
            }
        }
        candidates.push(PathBuf::from("target/wasos-media-helper"));
        candidates.into_iter().find(|p| p.is_file())
    }

    fn open_picked_file_into_slot(
        &self,
        pb_id: u64,
        session: SessionId,
        nav_gen: NavGeneration,
        file_handle: wasos_protocol::FileHandle,
    ) -> Result<(), MediaError> {
        if !self.has_media_backend() {
            return Err(MediaError::Unavailable);
        }
        let (file, file_len) = self
            .open_fs_pinned_read_for_nav(session, nav_gen, file_handle)
            .map_err(|_| MediaError::WrongOwner)?;
        if file_len == 0 {
            return Err(MediaError::InvalidRange);
        }
        let shared_file = Rc::new(RefCell::new(file));

        if !self.media_stats()?.helper_configured {
            let helper_path = Self::resolve_media_helper_path().ok_or(MediaError::Unavailable)?;
            let abs_helper = if helper_path.is_absolute() {
                helper_path
            } else {
                std::fs::canonicalize(helper_path).map_err(|_| MediaError::InvalidConfig)?
            };
            self.configure_media_helper(
                abs_helper,
                MEDIA_FIXTURE_HELPER_TIMEOUT,
                MEDIA_FIXTURE_HELPER_MAX_PAYLOAD,
            )?;
        }

        let helper_handle = self.media_open_helper_session(session)?;

        let probe =
            match self.media_probe_mp4_tracks(session, helper_handle, file_len, &mut |o, l| {
                read_fixture_range(&shared_file, file_len, o, l)
            }) {
                Ok(p) => p,
                Err(err) => {
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(err);
                }
            };

        let has_video = probe.tracks.iter().any(|t| {
            matches!(
                t.config,
                MediaTrackConfig::Video(v) if matches!(v.codec, MediaCodec::H264 | MediaCodec::Vp9)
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
            let _ = self.media_close_helper_session(session, helper_handle);
            return Err(MediaError::Unsupported);
        }

        let (width, height) = if has_video {
            match self.media_open_h264_video(session, helper_handle, file_len, &mut |o, l| {
                read_fixture_range(&shared_file, file_len, o, l)
            }) {
                Ok(v) => (v.width, v.height),
                Err(err) => {
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(err);
                }
            }
        } else {
            (0, 0)
        };

        let audio_fmt = if has_audio {
            let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32)
                .map_err(|_| MediaError::InvalidConfig)?;
            if let Err(err) = self.media_open_aac_audio(
                session,
                helper_handle,
                file_len,
                fmt,
                MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
                &mut |o, l| read_fixture_range(&shared_file, file_len, o, l),
            ) {
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(err);
            }
            Some(fmt)
        } else {
            None
        };

        let plane_handles = if has_video && width > 0 && height > 0 {
            let mut gpu = self.gpu.borrow_mut();
            if let Some((_, backend)) = gpu.as_mut() {
                let bridge = backend.as_bridge_mut();
                let y_desc = GpuTextureDesc {
                    width,
                    height,
                    format: GpuTextureFormat::R8Unorm,
                };
                let uv_desc = GpuTextureDesc {
                    width: width / 2,
                    height: height / 2,
                    format: GpuTextureFormat::R8Unorm,
                };
                let y = match bridge.create_texture(session, y_desc) {
                    Ok(h) => h,
                    Err(_) => {
                        drop(gpu);
                        let _ = self.media_close_helper_session(session, helper_handle);
                        return Err(MediaError::QuotaExceeded);
                    }
                };
                let u = match bridge.create_texture(session, uv_desc) {
                    Ok(h) => h,
                    Err(_) => {
                        let _ = bridge.destroy_handle(session, y);
                        drop(gpu);
                        let _ = self.media_close_helper_session(session, helper_handle);
                        return Err(MediaError::QuotaExceeded);
                    }
                };
                let v = match bridge.create_texture(session, uv_desc) {
                    Ok(h) => h,
                    Err(_) => {
                        let _ = bridge.destroy_handle(session, y);
                        let _ = bridge.destroy_handle(session, u);
                        drop(gpu);
                        let _ = self.media_close_helper_session(session, helper_handle);
                        return Err(MediaError::QuotaExceeded);
                    }
                };
                Some([y, u, v])
            } else {
                None
            }
        } else {
            None
        };

        let preview_handles = if let Some(planes) = plane_handles {
            match self.create_media_preview_pipeline(session, planes) {
                Ok(handles) => Some(handles),
                Err(err) => {
                    self.destroy_plane_handles(session, planes);
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(err);
                }
            }
        } else {
            None
        };

        let audio_stream = if let Some(fmt) = audio_fmt {
            let mut audio = self.audio.borrow_mut();
            let Some((_, backend)) = audio.as_mut() else {
                drop(audio);
                if let Some(handles) = preview_handles {
                    self.destroy_plane_handles(session, handles);
                }
                if let Some(handles) = plane_handles {
                    self.destroy_plane_handles(session, handles);
                }
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(MediaError::Unavailable);
            };
            match backend
                .as_bridge_mut()
                .open_stream(session, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
            {
                Ok(stream) => Some(stream),
                Err(_) => {
                    drop(audio);
                    if let Some(handles) = preview_handles {
                        self.destroy_plane_handles(session, handles);
                    }
                    if let Some(handles) = plane_handles {
                        self.destroy_plane_handles(session, handles);
                    }
                    let _ = self.media_close_helper_session(session, helper_handle);
                    return Err(MediaError::QuotaExceeded);
                }
            }
        } else {
            None
        };

        let mut pb = self.media_playback.borrow_mut();
        let Some(slot) = pb.slots.get_mut(&pb_id) else {
            drop(pb);
            if let Some(stream) = audio_stream
                && let Ok(mut audio) = self.audio.try_borrow_mut()
                && let Some((_, backend)) = audio.as_mut()
            {
                let _ = backend.as_bridge_mut().close_stream(session, stream);
            }
            if let Some(handles) = preview_handles {
                self.destroy_plane_handles(session, handles);
            }
            if let Some(handles) = plane_handles {
                self.destroy_plane_handles(session, handles);
            }
            let _ = self.media_close_helper_session(session, helper_handle);
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session || slot.state != MediaStreamState::Opening {
            drop(pb);
            if let Some(stream) = audio_stream
                && let Ok(mut audio) = self.audio.try_borrow_mut()
                && let Some((_, backend)) = audio.as_mut()
            {
                let _ = backend.as_bridge_mut().close_stream(session, stream);
            }
            if let Some(handles) = preview_handles {
                self.destroy_plane_handles(session, handles);
            }
            if let Some(handles) = plane_handles {
                self.destroy_plane_handles(session, handles);
            }
            let _ = self.media_close_helper_session(session, helper_handle);
            return Err(MediaError::WrongOwner);
        }

        slot.width = width;
        slot.height = height;
        slot.duration_ms = probe.duration_ms;
        slot.audio_format = audio_fmt;
        slot.audio_stream = audio_stream;
        slot.plane_handles = plane_handles;
        slot.preview_handles = preview_handles;
        slot.state = if slot.paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        slot.fixture = Some(MediaFixturePump {
            helper_handle,
            file: shared_file,
            file_len,
            has_video,
            has_audio,
            video_eof: !has_video,
            audio_eof: !has_audio,
            ended_notified: false,
            skip_video_until_ms: None,
            skip_audio_until_ms: None,
        });
        Ok(())
    }

    pub(super) fn drain_media_abi_dirty(&self) {
        let (closes, opens, seeks, pauses) = {
            let mut pb = self.media_playback.borrow_mut();
            (
                std::mem::take(&mut pb.dirty_closes),
                std::mem::take(&mut pb.dirty_opens),
                std::mem::take(&mut pb.dirty_seeks),
                std::mem::take(&mut pb.dirty_pauses),
            )
        };
        for slot in closes {
            self.release_playback_resources(slot);
        }
        for (pb_id, session, nav_gen, file_handle) in opens {
            let still_opening = self
                .media_playback
                .borrow()
                .slots
                .get(&pb_id)
                .is_some_and(|s| s.owner == session && s.state == MediaStreamState::Opening);
            if !still_opening {
                continue;
            }
            if self
                .open_picked_file_into_slot(pb_id, session, nav_gen, file_handle)
                .is_err()
                && let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
                && slot.owner == session
            {
                slot.state = MediaStreamState::Failed;
            }
        }
        for (pb_id, paused) in pauses {
            self.apply_playback_pause_audio(pb_id, paused);
        }
        for pb_id in seeks {
            let (owner, fmt, old_stream, position_ms, has_fixture) = {
                let pb = self.media_playback.borrow();
                let Some(slot) = pb.slots.get(&pb_id) else {
                    continue;
                };
                (
                    slot.owner,
                    slot.audio_format,
                    slot.audio_stream,
                    slot.position_ms,
                    slot.fixture.is_some(),
                )
            };
            if let Some(fmt) = fmt {
                let new_stream = {
                    let mut audio = self.audio.borrow_mut();
                    if let Some((_, backend)) = audio.as_mut() {
                        let bridge = backend.as_bridge_mut();
                        if let Some(old) = old_stream {
                            let _ = bridge.close_stream(owner, old);
                        }
                        bridge
                            .open_stream(owner, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                            .ok()
                    } else {
                        None
                    }
                };
                if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
                    slot.audio_stream = new_stream;
                }
            }
            if has_fixture {
                let _ = self.reopen_fixture_for_seek(owner, pb_id, position_ms);
            }
        }
    }

    pub fn media_playback_close(&self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        let slot = {
            let mut pb = self.media_playback.borrow_mut();
            let Some(existing) = pb.slots.get(&handle) else {
                return Err(MediaError::DecoderNotFound);
            };
            if existing.owner != session {
                return Err(MediaError::WrongOwner);
            }
            pb.slots.remove(&handle).unwrap()
        };
        self.release_playback_resources(slot);
        Ok(())
    }

    pub(super) fn invalidate_media_generation(&self, session: SessionId, new_gen: NavGeneration) {
        let stale: Vec<MediaPlaybackSlot> = {
            let mut pb = self.media_playback.borrow_mut();
            pb.sources
                .retain(|_, g| !(g.owner == session && g.nav_generation != new_gen));
            let ids: Vec<u64> = pb
                .slots
                .iter()
                .filter(|(_, s)| s.owner == session && s.nav_generation != new_gen)
                .map(|(id, _)| *id)
                .collect();
            pb.open_handles
                .retain(|_, (owner, id)| !(*owner == session && ids.contains(id)));
            ids.into_iter()
                .filter_map(|id| pb.slots.remove(&id))
                .collect()
        };
        for slot in stale {
            self.release_playback_resources(slot);
        }
    }

    pub(super) fn detach_media_audio(&self) {
        if let Ok(mut pb) = self.media_playback.try_borrow_mut() {
            for slot in pb.slots.values_mut() {
                slot.audio_stream = None;
                slot.pending_audio.clear();
                slot.pending_audio_bytes = 0;
            }
        }
    }

    pub(super) fn detach_media_gpu(&self) {
        if let Ok(mut pb) = self.media_playback.try_borrow_mut() {
            for slot in pb.slots.values_mut() {
                slot.plane_handles = None;
                slot.preview_handles = None;
                slot.pending_video.clear();
                slot.pending_video_bytes = 0;
            }
        }
    }

    pub(super) fn close_media_playbacks_for_session(&self, session: SessionId) {
        let removed: Vec<MediaPlaybackSlot> = match self.media_playback.try_borrow_mut() {
            Ok(mut pb) => {
                pb.sources.retain(|_, g| g.owner != session);
                pb.open_handles.retain(|_, (owner, _)| *owner != session);
                let ids: Vec<u64> = pb
                    .slots
                    .iter()
                    .filter(|(_, s)| s.owner == session)
                    .map(|(id, _)| *id)
                    .collect();
                ids.into_iter()
                    .filter_map(|id| pb.slots.remove(&id))
                    .collect()
            }
            Err(_) => Vec::new(),
        };
        for slot in removed {
            self.release_playback_resources(slot);
        }
    }

    pub(super) fn clear_media_playbacks(&self) {
        let removed: Vec<MediaPlaybackSlot> = match self.media_playback.try_borrow_mut() {
            Ok(mut pb) => {
                pb.sources.clear();
                pb.open_handles.clear();
                pb.dirty_seeks.clear();
                pb.dirty_opens.clear();
                pb.dirty_pauses.clear();
                let mut all: Vec<MediaPlaybackSlot> = std::mem::take(&mut pb.dirty_closes);
                all.extend(std::mem::take(&mut pb.slots).into_values());
                all
            }
            Err(_) => Vec::new(),
        };
        for slot in removed {
            self.release_playback_resources(slot);
        }
    }

    fn upload_yuv_planes(
        &self,
        session: SessionId,
        handles: [GpuHandle; 3],
        frame: &DecodedVideoFrame,
    ) -> Result<usize, MediaError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        let bridge = backend.as_bridge_mut();
        let mut total_copied = 0usize;
        for (i, handle) in handles.into_iter().enumerate() {
            let layout = frame.meta.planes[i];
            if layout.stride_bytes == layout.row_bytes {
                let span = layout.byte_span().ok_or(MediaError::InvalidRange)?;
                let end = layout
                    .offset_bytes
                    .checked_add(span)
                    .ok_or(MediaError::InvalidRange)?;
                let slice = frame
                    .data
                    .get(layout.offset_bytes..end)
                    .ok_or(MediaError::InvalidRange)?;
                bridge
                    .write_texture(session, handle, layout.row_bytes as u32, slice)
                    .map_err(|_| MediaError::Crashed)?;
                total_copied = total_copied.saturating_add(slice.len());
            } else {
                let packed_len = layout
                    .row_bytes
                    .checked_mul(layout.rows as usize)
                    .ok_or(MediaError::InvalidRange)?;
                let mut packed = Vec::with_capacity(packed_len);
                for r in 0..layout.rows as usize {
                    let start = layout
                        .offset_bytes
                        .checked_add(
                            r.checked_mul(layout.stride_bytes)
                                .ok_or(MediaError::InvalidRange)?,
                        )
                        .ok_or(MediaError::InvalidRange)?;
                    let end = start
                        .checked_add(layout.row_bytes)
                        .ok_or(MediaError::InvalidRange)?;
                    let row = frame.data.get(start..end).ok_or(MediaError::InvalidRange)?;
                    packed.extend_from_slice(row);
                }
                bridge
                    .write_texture(session, handle, layout.row_bytes as u32, &packed)
                    .map_err(|_| MediaError::Crashed)?;
                total_copied = total_copied.saturating_add(packed.len());
            }
        }
        Ok(total_copied)
    }

    fn destroy_plane_handles(&self, session: SessionId, handles: [GpuHandle; 3]) {
        if let Ok(mut gpu) = self.gpu.try_borrow_mut()
            && let Some((_, backend)) = gpu.as_mut()
        {
            let bridge = backend.as_bridge_mut();
            for h in handles {
                let _ = bridge.destroy_handle(session, h);
            }
        }
    }

    fn release_playback_resources(&self, slot: MediaPlaybackSlot) {
        if let Some([shader, vbuf, pipeline]) = slot.preview_handles {
            self.destroy_plane_handles(slot.owner, [pipeline, vbuf, shader]);
        }
        if let Some(handles) = slot.plane_handles {
            self.destroy_plane_handles(slot.owner, handles);
        }
        if let Some(stream) = slot.audio_stream
            && let Ok(mut audio) = self.audio.try_borrow_mut()
            && let Some((_, backend)) = audio.as_mut()
        {
            let _ = backend.as_bridge_mut().close_stream(slot.owner, stream);
        }
        if let Some(fixture) = slot.fixture
            && let Ok(mut media) = self.media.try_borrow_mut()
            && let Some((_, backend)) = media.as_mut()
        {
            let _ = backend.close_helper_session(slot.owner, fixture.helper_handle);
        }
    }
}
