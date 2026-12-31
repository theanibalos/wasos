use super::ArcSharedProvider;
use crate::{
    AudioFramePoll, AudioQueueStats, AudioStreamInfo, DecodedAudioFrame, DecodedVideoFrame, Host,
    MediaBackend, MediaImageJob, MediaRangeReader, MediaStats, MediaStreamHandle, Mp4ProbeResult,
    OpenedMediaTracks, OpenedStreamMeta, VideoFramePoll, VideoStreamInfo,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use wasos_protocol::{
    AudioFormat, DuplicateProvider, MediaError, MediaFrameLeaseId, MediaGeneration, MediaLimits,
    SessionId,
};

impl Host {
    pub fn install_media(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = ArcSharedProvider::new(wasos_media::MediaService::default());
        self.install_media_backend(
            Box::new(MediaAdapter {
                inner,
                helper_path: None,
            }),
            provider,
        )
    }

    pub fn install_media_with_limits(&self, limits: MediaLimits) -> Result<(), DuplicateProvider> {
        let (inner, provider) =
            ArcSharedProvider::new(wasos_media::MediaService::with_limits(limits));
        self.install_media_backend(
            Box::new(MediaAdapter {
                inner,
                helper_path: None,
            }),
            provider,
        )
    }
}

struct MediaAdapter {
    inner: Arc<Mutex<wasos_media::MediaService>>,
    helper_path: Option<PathBuf>,
}

impl MediaAdapter {
    fn service(&self) -> MutexGuard<'_, wasos_media::MediaService> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct MediaImageJobAdapter(wasos_media::ImageDecodeJob);

impl MediaImageJob for MediaImageJobAdapter {
    fn try_poll(&mut self) -> Option<Result<(u32, u32, Vec<u8>), MediaError>> {
        self.0.try_poll()
    }
}

struct MediaStreamAdapter(wasos_media::MediaStreamPump);

fn convert_frame_batch(
    batch: wasos_media::FrameBatch,
) -> (Option<VideoFramePoll>, Vec<AudioFramePoll>) {
    let video = batch.video.map(|v| match v {
        wasos_media::VideoFramePoll::Frame(f) => VideoFramePoll::Frame(DecodedVideoFrame {
            meta: f.meta,
            data: f.data,
        }),
        wasos_media::VideoFramePoll::Eof => VideoFramePoll::Eof,
    });
    let audio = batch
        .audio
        .into_iter()
        .map(|a| match a {
            wasos_media::AudioFramePoll::Frame(f) => AudioFramePoll::Frame(DecodedAudioFrame {
                meta: f.meta,
                data: f.data,
            }),
            wasos_media::AudioFramePoll::Eof => AudioFramePoll::Eof,
        })
        .collect();
    (video, audio)
}

impl MediaStreamHandle for MediaStreamAdapter {
    fn try_ready(&self) -> Result<Option<OpenedStreamMeta>, MediaError> {
        Ok(self.0.try_ready()?.map(|meta| OpenedStreamMeta {
            width: meta.width,
            height: meta.height,
            duration_ms: meta.duration_ms,
            audio_format: meta.audio_format,
            len: meta.len,
        }))
    }

    fn request_seek(&mut self, position_ms: u64) {
        self.0.request_seek(position_ms);
    }

    fn poll(
        &mut self,
        video_slots: usize,
        audio_bytes: usize,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError> {
        Ok(convert_frame_batch(self.0.poll(video_slots, audio_bytes)?))
    }

    fn cancel(&self) {
        self.0.cancel();
    }
}

impl MediaBackend for MediaAdapter {
    fn helper_path(&self) -> Option<&std::path::Path> {
        self.helper_path.as_deref()
    }
    fn worker_for(&self, owner: SessionId) -> Result<Box<dyn MediaBackend + Send>, MediaError> {
        let inner = self.service().worker_for(owner)?;
        Ok(Box::new(Self {
            inner: Arc::new(Mutex::new(inner)),
            helper_path: self.helper_path.clone(),
        }))
    }
    fn spawn_stream_pump(
        &self,
        session: SessionId,
        helper_path_fallback: Option<PathBuf>,
        max_audio_queued_bytes: usize,
        cancel: Arc<std::sync::atomic::AtomicBool>,
        open_reader: Box<
            dyn FnOnce() -> Result<(Box<dyn MediaRangeReader>, u64), MediaError> + Send,
        >,
    ) -> Result<Box<dyn MediaStreamHandle>, MediaError> {
        let pump = self.service().spawn_stream_pump(
            session,
            helper_path_fallback,
            max_audio_queued_bytes,
            cancel,
            move || {
                let (mut reader, len) = open_reader()?;
                Ok((
                    move |offset: u64, len: usize| reader.read_range(offset, len),
                    len,
                ))
            },
        )?;
        Ok(Box::new(MediaStreamAdapter(pump)))
    }
    fn spawn_image_decode(
        &self,
        session: SessionId,
        path: &std::path::Path,
        encoded: Arc<[u8]>,
        w: u32,
        h: u32,
    ) -> Result<Box<dyn MediaImageJob>, MediaError> {
        let job = self
            .service()
            .spawn_image_decode(session, path, encoded, w, h)?;
        Ok(Box::new(MediaImageJobAdapter(job)))
    }
    fn scale_pcm_f32le(&mut self, bytes: &mut [u8], volume_pct: u8) {
        wasos_media::pcm::scale_pcm_f32le_in_place(bytes, volume_pct);
    }
    fn decode_image(
        &self,
        path: &std::path::Path,
        bytes: &[u8],
        w: u32,
        h: u32,
    ) -> Result<(u32, u32, Vec<u8>), MediaError> {
        wasos_media::decode_image_with_helper(
            path,
            bytes,
            w,
            h,
            4 * 1024 * 1024,
            Duration::from_secs(2),
        )
    }
    fn poll_frames(
        &mut self,
        session: SessionId,
        handle: u64,
        video_slots: usize,
        video_bytes: usize,
        audio_bytes: usize,
        make_reader: &mut dyn FnMut() -> Result<Box<dyn MediaRangeReader>, MediaError>,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError> {
        let batch = self.service().poll_frames(
            session,
            handle,
            video_slots,
            video_bytes,
            audio_bytes,
            || {
                let mut reader = make_reader()?;
                Ok(move |offset: u64, len: usize| reader.read_range(offset, len))
            },
        )?;
        let video = batch.video.map(|v| match v {
            wasos_media::VideoFramePoll::Frame(f) => VideoFramePoll::Frame(DecodedVideoFrame {
                meta: f.meta,
                data: f.data,
            }),
            wasos_media::VideoFramePoll::Eof => VideoFramePoll::Eof,
        });
        let audio = batch
            .audio
            .into_iter()
            .map(|a| match a {
                wasos_media::AudioFramePoll::Frame(f) => AudioFramePoll::Frame(DecodedAudioFrame {
                    meta: f.meta,
                    data: f.data,
                }),
                wasos_media::AudioFramePoll::Eof => AudioFramePoll::Eof,
            })
            .collect();
        Ok((video, audio))
    }

    fn stats(&self) -> MediaStats {
        let s = self.service().stats();
        MediaStats {
            helper_configured: s.helper_configured,
            active_sessions: s.active_sessions,
            active_helpers: s.active_helpers,
            total_requests: s.total_requests,
            timeouts: s.timeouts,
            protocol_errors: s.protocol_errors,
        }
    }

    fn configure_helper(
        &mut self,
        path: PathBuf,
        io_timeout: Duration,
        max_payload_bytes: usize,
    ) -> Result<(), MediaError> {
        let configured = {
            let mut service = self.service();
            service.configure_helper(path.clone(), io_timeout, max_payload_bytes)?;
            service.configured_helper_path().map(PathBuf::from)
        };
        self.helper_path = configured;
        Ok(())
    }

    fn open_helper_session(&mut self, session: SessionId) -> Result<u64, MediaError> {
        self.service().open_helper_session(session)
    }

    fn exchange_range(
        &mut self,
        session: SessionId,
        handle: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), MediaError> {
        self.service().exchange_range(session, handle, offset, data)
    }

    fn check_source_format(&self, raw_url: &str) -> Result<(), MediaError> {
        wasos_media::reject_unsupported_source_url(raw_url)
    }

    fn open_supported_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        max_audio_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<OpenedMediaTracks, MediaError> {
        let opened = self.service().open_supported_mp4_tracks(
            session,
            handle,
            source_size,
            max_audio_queued_bytes,
            read_range,
        )?;
        Ok(OpenedMediaTracks {
            duration_ms: opened.duration_ms,
            width: opened.width,
            height: opened.height,
            has_video: opened.has_video,
            audio_format: opened.audio_format,
        })
    }

    fn probe_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<Mp4ProbeResult, MediaError> {
        let res = self
            .service()
            .probe_mp4_tracks(session, handle, source_size, read_range)?;
        Ok(Mp4ProbeResult {
            duration_ms: res.duration_ms,
            tracks: res.tracks,
        })
    }

    fn open_h264_video(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoStreamInfo, MediaError> {
        let info = self
            .service()
            .open_h264_video(session, handle, source_size, read_range)?;
        Ok(VideoStreamInfo {
            track_id: info.track_id,
            width: info.width,
            height: info.height,
            time_base: info.time_base,
            frame_bytes: info.frame_bytes,
        })
    }

    fn next_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<VideoFramePoll, MediaError> {
        match self
            .service()
            .next_video_frame(session, handle, read_range)?
        {
            wasos_media::VideoFramePoll::Frame(frame) => {
                Ok(VideoFramePoll::Frame(DecodedVideoFrame {
                    meta: frame.meta,
                    data: frame.data,
                }))
            }
            wasos_media::VideoFramePoll::Eof => Ok(VideoFramePoll::Eof),
        }
    }

    fn release_video_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        self.service()
            .release_video_frame(session, handle, lease_id, generation)
    }

    fn open_aac_audio(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        target_format: AudioFormat,
        max_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioStreamInfo, MediaError> {
        let info = self.service().open_aac_audio(
            session,
            handle,
            source_size,
            target_format,
            max_queued_bytes,
            read_range,
        )?;
        Ok(AudioStreamInfo {
            track_id: info.track_id,
            format: info.format,
            time_base: info.time_base,
            max_chunk_bytes: info.max_chunk_bytes,
        })
    }

    fn next_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioFramePoll, MediaError> {
        match self
            .service()
            .next_audio_frame(session, handle, read_range)?
        {
            wasos_media::AudioFramePoll::Frame(frame) => {
                Ok(AudioFramePoll::Frame(DecodedAudioFrame {
                    meta: frame.meta,
                    data: frame.data,
                }))
            }
            wasos_media::AudioFramePoll::Eof => Ok(AudioFramePoll::Eof),
        }
    }

    fn release_audio_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        self.service()
            .release_audio_frame(session, handle, lease_id, generation)
    }

    fn pump_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<bool, MediaError> {
        self.service().pump_audio_queue(session, handle, read_range)
    }

    fn pop_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<DecodedAudioFrame>, MediaError> {
        Ok(self
            .service()
            .pop_audio_queue(session, handle)?
            .map(|frame| DecodedAudioFrame {
                meta: frame.meta,
                data: frame.data,
            }))
    }

    fn audio_queue_stats(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<AudioQueueStats, MediaError> {
        let s = self.service().audio_queue_stats(session, handle)?;
        Ok(AudioQueueStats {
            queued_chunks: s.queued_chunks,
            queued_bytes: s.queued_bytes,
            max_queued_bytes: s.max_queued_bytes,
            peak_in_flight_bytes: s.peak_in_flight_bytes,
            active_lease: s.active_lease,
            helper_requests: s.helper_requests,
        })
    }

    fn seek_streams(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<(), MediaError> {
        self.service()
            .seek_streams(session, handle, position_ms, read_range)
    }

    fn close_helper_session(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        self.service().close_helper_session(session, handle)
    }

    fn close_session(&mut self, session: SessionId) {
        self.service().close_session(session);
    }

    fn clear_all(&mut self) {
        self.helper_path = None;
        self.service().clear_all();
    }
}

pub(super) fn check_media_helper_binary(path: &std::path::Path) -> Result<u16, String> {
    wasos_media::check_media_helper_protocol(
        path,
        std::time::Duration::from_secs(5),
        wasos_media::MEDIA_DEFAULT_HELPER_MAX_PAYLOAD_BYTES,
    )
    .map_err(|e| format!("wasos-media-helper incompatible o ausente: {e:?}"))
}
