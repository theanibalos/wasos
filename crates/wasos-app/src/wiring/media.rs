use crate::{
    AudioFramePoll, AudioQueueStats, AudioStreamInfo, DecodedAudioFrame, DecodedVideoFrame, Host,
    MediaBackend, MediaStats, Mp4ProbeResult, VideoFramePoll, VideoStreamInfo,
};
use std::path::PathBuf;
use std::time::Duration;
use wasos_protocol::{
    AudioFormat, DuplicateProvider, MediaError, MediaFrameLeaseId, MediaGeneration, MediaLimits,
    SessionId,
};

impl Host {
    pub fn install_media(&self) -> Result<(), DuplicateProvider> {
        self.install_media_backend(
            Box::new(MediaAdapter {
                inner: wasos_media::MediaService::default(),
            }),
            wasos_media::MediaService::default(),
        )
    }

    pub fn install_media_with_limits(&self, limits: MediaLimits) -> Result<(), DuplicateProvider> {
        self.install_media_backend(
            Box::new(MediaAdapter {
                inner: wasos_media::MediaService::with_limits(limits),
            }),
            wasos_media::MediaService::with_limits(limits),
        )
    }
}

struct MediaAdapter {
    inner: wasos_media::MediaService,
}

impl MediaBackend for MediaAdapter {
    fn poll_frames(
        &mut self,
        session: SessionId,
        handle: u64,
        video_slots: usize,
        video_bytes: usize,
        audio_bytes: usize,
        file: &std::fs::File,
        file_len: u64,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError> {
        #[cfg(not(unix))]
        use std::io::{Read, Seek, SeekFrom};
        let batch = self.inner.poll_frames(
            session,
            handle,
            video_slots,
            video_bytes,
            audio_bytes,
            || {
                #[cfg_attr(unix, allow(unused_mut))]
                let mut source = file.try_clone().map_err(|_| MediaError::Unavailable)?;
                Ok(move |offset: u64, len: usize| {
                    if offset
                        .checked_add(len as u64)
                        .is_none_or(|end| end > file_len)
                    {
                        return Err(MediaError::InvalidRange);
                    }
                    let mut data = vec![0; len];
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::FileExt;
                        let mut read = 0usize;
                        while read < len {
                            let n = source
                                .read_at(&mut data[read..], offset + read as u64)
                                .map_err(|_| MediaError::Crashed)?;
                            if n == 0 {
                                return Err(MediaError::Crashed);
                            }
                            read += n;
                        }
                    }
                    #[cfg(not(unix))]
                    {
                        source
                            .seek(SeekFrom::Start(offset))
                            .map_err(|_| MediaError::Crashed)?;
                        source
                            .read_exact(&mut data)
                            .map_err(|_| MediaError::Crashed)?;
                    }
                    Ok(data)
                })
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
        let s = self.inner.stats();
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
        self.inner
            .configure_helper(path, io_timeout, max_payload_bytes)
    }

    fn open_helper_session(&mut self, session: SessionId) -> Result<u64, MediaError> {
        self.inner.open_helper_session(session)
    }

    fn exchange_range(
        &mut self,
        session: SessionId,
        handle: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), MediaError> {
        self.inner.exchange_range(session, handle, offset, data)
    }

    fn probe_mp4_tracks(
        &mut self,
        session: SessionId,
        handle: u64,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<Mp4ProbeResult, MediaError> {
        let res = self
            .inner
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
            .inner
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
        match self.inner.next_video_frame(session, handle, read_range)? {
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
        self.inner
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
        let info = self.inner.open_aac_audio(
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
        match self.inner.next_audio_frame(session, handle, read_range)? {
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
        self.inner
            .release_audio_frame(session, handle, lease_id, generation)
    }

    fn pump_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<bool, MediaError> {
        self.inner.pump_audio_queue(session, handle, read_range)
    }

    fn pop_audio_queue(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<DecodedAudioFrame>, MediaError> {
        Ok(self
            .inner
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
        let s = self.inner.audio_queue_stats(session, handle)?;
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
        self.inner
            .seek_streams(session, handle, position_ms, read_range)
    }

    fn close_helper_session(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        self.inner.close_helper_session(session, handle)
    }

    fn close_session(&mut self, session: SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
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
