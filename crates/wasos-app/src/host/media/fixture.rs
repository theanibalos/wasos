//! Demux/decodificación vía helper para fixtures MP4 y archivos locales.

use super::ops::MediaBoundRangeReader;
use super::source::{FileMediaReader, MediaRangeReader};
use super::streaming::RemoteStream;
use super::{
    AudioFramePoll, MEDIA_PLAYBACK_AUDIO_RING_BYTES, MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
    MEDIA_PLAYBACK_MAX_PENDING_VIDEO, MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES, OpenedStreamMeta,
    VideoFramePoll,
};
use crate::host::Host;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use wasos_protocol::{
    GpuTextureDesc, GpuTextureFormat, MediaError, MediaStreamState, NavGeneration, SessionId,
};

const MEDIA_FIXTURE_HELPER_MAX_PAYLOAD: usize = 2 * 1024 * 1024;
const MEDIA_FIXTURE_HELPER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(super) enum MediaByteSource {
    Local(FileMediaReader),
    Remote(Rc<RefCell<RemoteStream>>),
}

pub(super) struct PlaybackSourceState {
    pub(super) helper_handle: u64,
    pub(super) file: MediaByteSource,
    pub(super) file_len: u64,
    pub(super) has_video: bool,
    pub(super) has_audio: bool,
    pub(super) video_eof: bool,
    pub(super) audio_eof: bool,
    pub(super) ended_notified: bool,
    pub(super) skip_video_until_ms: Option<u64>,
    pub(super) skip_audio_until_ms: Option<u64>,
    pub(super) snap_clock_on_first_video: bool,
}

struct FixtureRangeReader<'a>(&'a MediaByteSource);

impl MediaBoundRangeReader for FixtureRangeReader<'_> {
    fn read_range(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        match self.0 {
            MediaByteSource::Local(reader) => reader.clone().read_range(offset, len),
            MediaByteSource::Remote(_) => Err(MediaError::InvalidState),
        }
    }
}

fn read_fixture_range(
    source: &MediaByteSource,
    _file_len: u64,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, MediaError> {
    FixtureRangeReader(source).read_range(offset, len)
}

impl Host {
    pub(super) fn reopen_fixture_for_seek(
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
                fx.file.clone(),
                fx.file_len,
                fx.has_video,
                fx.has_audio,
                slot.audio_format,
            )
        };
        let remote = if let MediaByteSource::Remote(ref stream) = file {
            stream.borrow_mut().seek(position_ms);
            true
        } else {
            false
        };
        if remote
            || self
                .media_seek_streams(session, old_helper, position_ms, &mut |o, l| {
                    read_fixture_range(&file, file_len, o, l)
                })
                .is_ok()
        {
            if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
                && let Some(fx) = slot.fixture.as_mut()
            {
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
                fx.snap_clock_on_first_video = has_video && (!has_audio || position_ms > 0);
            }
            return Ok(());
        }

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
        if position_ms > 0
            && let Err(err) =
                self.media_seek_streams(session, new_helper, position_ms, &mut |o, l| {
                    read_fixture_range(&file, file_len, o, l)
                })
        {
            let _ = self.media_close_helper_session(session, new_helper);
            return Err(err);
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
            fx.snap_clock_on_first_video = has_video && (!has_audio || position_ms > 0);
        } else {
            let _ = self.media_close_helper_session(session, new_helper);
        }
        Ok(())
    }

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
        let shared_file = MediaByteSource::Local(FileMediaReader::from_file(file, file_len));

        self.configure_media_helper(
            abs_helper,
            MEDIA_FIXTURE_HELPER_TIMEOUT,
            MEDIA_FIXTURE_HELPER_MAX_PAYLOAD,
        )?;
        let helper_handle = self.media_open_helper_session(session)?;

        let opened = match self.media_open_supported_mp4_tracks(
            session,
            helper_handle,
            file_len,
            MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
            &mut |o, l| read_fixture_range(&shared_file, file_len, o, l),
        ) {
            Ok(o) => o,
            Err(err) => {
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(err);
            }
        };
        let has_video = opened.has_video;
        let has_audio = opened.audio_format.is_some();
        let (width, height) = (opened.width, opened.height);
        let audio_fmt = opened.audio_format;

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
                slot.duration_ms = opened.duration_ms;
                slot.preview_handles = preview_handles;
                slot.fixture = Some(PlaybackSourceState {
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
                    snap_clock_on_first_video: has_video && !has_audio,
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

    pub(in crate::host) fn sync_session_media_playbacks(&self, session: SessionId, dt_ms: u32) {
        let ids: Vec<_> = self
            .media_playback
            .borrow()
            .slots
            .iter()
            .filter(|(_, s)| s.owner == session)
            .map(|(id, slot)| (*id, slot.hls.is_some()))
            .collect();
        for (id, playlist) in ids {
            if playlist && self.advance_playlist(id, session) {
                continue;
            }
            let opening = self
                .media_playback
                .borrow()
                .slots
                .get(&id)
                .filter(|s| s.state == MediaStreamState::Opening)
                .and_then(|s| s.remote.clone());
            if let Some(stream) = opening {
                let ready = stream.borrow().ready();
                let result = match ready {
                    Ok(None) => continue,
                    Ok(Some(meta)) => {
                        self.attach_source(id, session, MediaByteSource::Remote(stream), 0, meta)
                    }
                    Err(e) => Err(e),
                };
                if result.is_err() {
                    if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&id) {
                        slot.state = MediaStreamState::Failed;
                        slot.remote = None;
                    }
                    continue;
                }
            }
            // Sin pista de audio no existe reloj PCM. Usar solo el tiempo de
            // la pestaña activa y conservar el primer PTS al iniciar o buscar.
            if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&id)
                && !slot.paused
                && slot.last_presented_pts_ms.is_some()
                && slot
                    .fixture
                    .as_ref()
                    .is_some_and(|fx| fx.has_video && !fx.has_audio && !fx.ended_notified)
            {
                slot.clock_ms = slot.clock_ms.saturating_add(u64::from(dt_ms));
            }
            self.pump_fixture_for_playback(session, id);
            let _ = self.media_playback_tick(session, id);
            self.update_fixture_eof_state(session, id);
            if playlist
                && self
                    .media_playback
                    .borrow()
                    .slots
                    .get(&id)
                    .is_some_and(|s| s.hls.is_some() && s.state == MediaStreamState::Ended)
            {
                self.advance_playlist(id, session);
            }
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
            mut snap_clock_on_first_video,
            slot_position_ms,
            mut pending_v,
            mut pending_vb,
            mut pending_ab,
            width,
            height,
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
                fx.file.clone(),
                fx.file_len,
                fx.has_video,
                fx.has_audio,
                fx.video_eof,
                fx.audio_eof,
                fx.skip_video_until_ms,
                fx.skip_audio_until_ms,
                fx.snap_clock_on_first_video,
                slot.position_ms,
                slot.pending_video.len(),
                slot.pending_video_bytes,
                slot.pending_audio_bytes,
                slot.width,
                slot.height,
            )
        };
        if paused {
            return;
        }

        let concurrent = matches!(file, MediaByteSource::Remote(_))
            || self.media_playback.borrow().async_media_open;
        let (mut video_ready, audio_ready) = if let MediaByteSource::Remote(ref stream) = file {
            let size = width as usize * height as usize * 3 / 2;
            let video = if has_video && !video_eof {
                MEDIA_PLAYBACK_MAX_PENDING_VIDEO
                    .saturating_sub(pending_v)
                    .min(
                        MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES
                            .saturating_sub(pending_vb)
                            .checked_div(size)
                            .unwrap_or(0),
                    )
            } else {
                0
            };
            let audio = if has_audio && !audio_eof {
                MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES.saturating_sub(pending_ab)
            } else {
                0
            };
            match stream.borrow_mut().poll(video, audio) {
                Ok(batch) => batch,
                Err(_) => {
                    if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
                        slot.state = MediaStreamState::Failed;
                        slot.paused = true;
                        slot.remote = None;
                        slot.fixture = None;
                    }
                    return;
                }
            }
        } else if concurrent {
            if video_eof && audio_eof {
                return;
            }
            let MediaByteSource::Local(ref local_reader) = file else {
                return;
            };
            let mut backend = self.media.borrow_mut();
            let Some((_, backend)) = backend.as_mut() else {
                return;
            };
            match backend.poll_frames(
                session,
                helper_handle,
                if video_eof {
                    0
                } else {
                    MEDIA_PLAYBACK_MAX_PENDING_VIDEO.saturating_sub(pending_v)
                },
                MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES.saturating_sub(pending_vb),
                if audio_eof {
                    0
                } else {
                    MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES.saturating_sub(pending_ab)
                },
                &mut || Ok(Box::new(local_reader.clone()) as Box<dyn MediaRangeReader>),
            ) {
                Ok(batch) => batch,
                Err(_) => {
                    let _ = backend.close_helper_session(session, helper_handle);
                    if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
                        slot.state = MediaStreamState::Failed;
                        slot.paused = true;
                    }
                    return;
                }
            }
        } else {
            (None, Vec::new())
        };
        let mut audio_ready = audio_ready.into_iter();
        // Vídeo primero: tras un seek a keyframe rápido, el primer frame fija el reloj
        // real del keyframe y alinea skip_audio_until_ms antes de bombear audio.
        if has_video && !video_eof {
            let est_frame_bytes = (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(3)
                .checked_div(2)
                .unwrap_or(0)
                .max(1);
            let max_v_per_tick = if snap_clock_on_first_video { 1 } else { 2 };
            let mut steps_v = 0usize;
            while steps_v < max_v_per_tick
                && pending_v < MEDIA_PLAYBACK_MAX_PENDING_VIDEO
                && pending_vb.saturating_add(est_frame_bytes)
                    <= MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES
            {
                steps_v += 1;
                let result = if concurrent {
                    let Some(item) = video_ready.take() else {
                        break;
                    };
                    Ok(item)
                } else {
                    self.media_next_video_frame(session, helper_handle, &mut |o, l| {
                        read_fixture_range(&file, file_len, o, l)
                    })
                };
                match result {
                    Ok(VideoFramePoll::Frame(mut frame)) => {
                        if !concurrent {
                            let lease = frame.meta.lease;
                            let _ = self.media_release_video_frame(
                                session,
                                helper_handle,
                                lease.id,
                                lease.generation,
                            );
                        }
                        if let Some(target_ms) = skip_video_until_ms {
                            if frame.meta.pts_ms < target_ms {
                                continue;
                            }
                            skip_video_until_ms = None;
                        }
                        if snap_clock_on_first_video {
                            snap_clock_on_first_video = false;
                            if frame.meta.pts_ms > slot_position_ms {
                                if let Some(slot) =
                                    self.media_playback.borrow_mut().slots.get_mut(&pb_id)
                                {
                                    slot.position_ms = frame.meta.pts_ms;
                                    slot.clock_ms = frame.meta.pts_ms;
                                    slot.pending_audio.clear();
                                    slot.pending_audio_bytes = 0;
                                }
                                pending_ab = 0;
                                skip_audio_until_ms = Some(frame.meta.pts_ms);
                            }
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

        if has_audio && !audio_eof {
            const MAX_AUDIO_STEPS_PER_TICK: usize = 16;
            let mut steps_a = 0usize;
            while steps_a < MAX_AUDIO_STEPS_PER_TICK
                && pending_ab.saturating_add(16 * 1024) <= MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES
            {
                steps_a += 1;
                let result = if concurrent {
                    let Some(item) = audio_ready.next() else {
                        break;
                    };
                    Ok(item)
                } else {
                    self.media_next_audio_frame(session, helper_handle, &mut |o, l| {
                        read_fixture_range(&file, file_len, o, l)
                    })
                };
                match result {
                    Ok(AudioFramePoll::Frame(mut chunk)) => {
                        if !concurrent {
                            let lease = chunk.meta.lease;
                            let _ = self.media_release_audio_frame(
                                session,
                                helper_handle,
                                lease.id,
                                lease.generation,
                            );
                        }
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

        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
            && let Some(fx) = slot.fixture.as_mut()
        {
            fx.video_eof = video_eof;
            fx.audio_eof = audio_eof;
            fx.skip_video_until_ms = skip_video_until_ms;
            fx.skip_audio_until_ms = skip_audio_until_ms;
            fx.snap_clock_on_first_video = snap_clock_on_first_video;
        }
    }

    fn update_fixture_eof_state(&self, session: SessionId, pb_id: u64) {
        let mut pb = self.media_playback.borrow_mut();
        if let Some(slot) = pb.slots.get_mut(&pb_id)
            && let Some(fx) = slot.fixture.as_mut()
            && fx.video_eof
            && fx.audio_eof
            && slot.pending_video.is_empty()
            && slot.pending_audio.is_empty()
            && !fx.ended_notified
            && !slot.paused
            && !slot.audio_stream.is_some_and(|stream| {
                self.audio
                    .borrow()
                    .as_ref()
                    .is_some_and(|(_, audio)| audio.stream_pending(session, stream))
            })
        {
            slot.state = MediaStreamState::Ended;
            fx.ended_notified = true;
        }
    }

    /// Resuelve la ruta de `wasos-media-helper` exigiendo una ruta absoluta explícita
    /// o el binario hermano inmediato de un `current_exe()` absoluto, sin fallback al `cwd`.
    pub fn resolve_media_helper_path_with(
        explicit: Option<&std::path::Path>,
        current_exe: Option<&std::path::Path>,
    ) -> Option<PathBuf> {
        if let Some(path) = explicit {
            return (path.is_absolute() && path.is_file()).then(|| path.to_path_buf());
        }
        let exe = current_exe?;
        if !exe.is_absolute() {
            return None;
        }
        let sibling = exe.parent()?.join("wasos-media-helper");
        (sibling.is_absolute() && sibling.is_file()).then_some(sibling)
    }

    fn resolve_media_helper_path() -> Option<PathBuf> {
        Self::resolve_media_helper_path_with(None, std::env::current_exe().ok().as_deref())
    }

    pub(super) fn open_picked_file_into_slot(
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
        let shared_source = MediaByteSource::Local(FileMediaReader::from_file(file, file_len));
        self.open_source_into_slot(pb_id, session, shared_source, file_len)
    }

    fn open_source_into_slot(
        &self,
        pb_id: u64,
        session: SessionId,
        shared_file: MediaByteSource,
        file_len: u64,
    ) -> Result<(), MediaError> {
        if !self.media_stats()?.helper_configured {
            let helper_path = Self::resolve_media_helper_path().ok_or(MediaError::Unavailable)?;
            if !helper_path.is_absolute() {
                return Err(MediaError::InvalidConfig);
            }
            self.configure_media_helper(
                helper_path,
                MEDIA_FIXTURE_HELPER_TIMEOUT,
                MEDIA_FIXTURE_HELPER_MAX_PAYLOAD,
            )?;
        }

        let helper_handle = self.media_open_helper_session(session)?;

        let opened = match self.media_open_supported_mp4_tracks(
            session,
            helper_handle,
            file_len,
            MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
            &mut |o, l| read_fixture_range(&shared_file, file_len, o, l),
        ) {
            Ok(o) => o,
            Err(err) => {
                let _ = self.media_close_helper_session(session, helper_handle);
                return Err(err);
            }
        };

        self.attach_source(
            pb_id,
            session,
            shared_file,
            helper_handle,
            OpenedStreamMeta {
                width: opened.width,
                height: opened.height,
                len: file_len,
                duration_ms: opened.duration_ms,
                audio_format: opened.audio_format,
            },
        )
    }

    fn attach_source(
        &self,
        pb_id: u64,
        session: SessionId,
        shared_file: MediaByteSource,
        helper_handle: u64,
        meta: OpenedStreamMeta,
    ) -> Result<(), MediaError> {
        let OpenedStreamMeta {
            width,
            height,
            len: file_len,
            duration_ms,
            audio_format: audio_fmt,
        } = meta;
        let has_video = width > 0;
        let has_audio = audio_fmt.is_some();
        let close = || {
            if helper_handle != 0 {
                let _ = self.media_close_helper_session(session, helper_handle);
            }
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
                        close();
                        return Err(MediaError::QuotaExceeded);
                    }
                };
                let u = match bridge.create_texture(session, uv_desc) {
                    Ok(h) => h,
                    Err(_) => {
                        let _ = bridge.destroy_handle(session, y);
                        drop(gpu);
                        close();
                        return Err(MediaError::QuotaExceeded);
                    }
                };
                let v = match bridge.create_texture(session, uv_desc) {
                    Ok(h) => h,
                    Err(_) => {
                        let _ = bridge.destroy_handle(session, y);
                        let _ = bridge.destroy_handle(session, u);
                        drop(gpu);
                        close();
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
                    close();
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
                close();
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
                    close();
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
            close();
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
            close();
            return Err(MediaError::WrongOwner);
        }

        slot.width = width;
        slot.height = height;
        slot.duration_ms = duration_ms;
        slot.audio_format = audio_fmt;
        slot.audio_stream = audio_stream;
        slot.plane_handles = plane_handles;
        slot.preview_handles = preview_handles;
        slot.state = if slot.paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        slot.fixture = Some(PlaybackSourceState {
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
            snap_clock_on_first_video: has_video && !has_audio,
        });
        Ok(())
    }
}
