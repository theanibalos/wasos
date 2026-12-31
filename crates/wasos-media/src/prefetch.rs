//! Una petición y una respuesta por auxiliar. No se adelanta ninguna lectura sin crédito.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenedStreamMeta {
    pub width: u32,
    pub height: u32,
    pub duration_ms: Option<u64>,
    pub audio_format: Option<AudioFormat>,
    pub len: u64,
}

#[derive(Default)]
pub struct FrameBatch {
    pub video: Option<VideoFramePoll>,
    pub audio: Vec<AudioFramePoll>,
}

struct StreamCredit {
    seek: Option<u64>,
    video: bool,
    audio: usize,
}

/// Bomba de reproducción en segundo plano con un solo lote en vuelo por fuente.
pub struct MediaStreamPump {
    cancel: Arc<AtomicBool>,
    ready: Receiver<Result<OpenedStreamMeta, MediaError>>,
    request: Option<SyncSender<StreamCredit>>,
    replies: Receiver<Result<FrameBatch, MediaError>>,
    busy: bool,
    pending_seek: Option<u64>,
}

impl Drop for MediaStreamPump {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.request.take();
    }
}

impl MediaStreamPump {
    pub fn try_ready(&self) -> Result<Option<OpenedStreamMeta>, MediaError> {
        match self.ready.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(MediaError::Crashed),
        }
    }

    pub fn request_seek(&mut self, position_ms: u64) {
        self.pending_seek = Some(position_ms);
    }

    pub fn poll(
        &mut self,
        video_slots: usize,
        audio_bytes: usize,
    ) -> Result<FrameBatch, MediaError> {
        let mut batch = FrameBatch::default();
        if self.busy {
            match self.replies.try_recv() {
                Ok(reply) => {
                    self.busy = false;
                    let reply = reply?;
                    if self.pending_seek.is_none() {
                        batch = reply;
                    }
                }
                Err(TryRecvError::Empty) => return Ok(batch),
                Err(TryRecvError::Disconnected) => return Err(MediaError::Crashed),
            }
        }
        let video = video_slots > usize::from(batch.video.is_some())
            && !matches!(batch.video, Some(VideoFramePoll::Eof));
        let audio = if matches!(batch.audio.last(), Some(AudioFramePoll::Eof)) {
            0
        } else {
            (audio_bytes / (16 * 1024))
                .saturating_sub(batch.audio.len())
                .min(4)
        };
        if video || audio > 0 || self.pending_seek.is_some() {
            let Some(request) = self.request.as_ref() else {
                return Err(MediaError::Crashed);
            };
            request
                .try_send(StreamCredit {
                    seek: self.pending_seek.take(),
                    video,
                    audio,
                })
                .map_err(|_| MediaError::Crashed)?;
            self.busy = true;
        }
        Ok(batch)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Credit {
    video: bool,
    audio: usize,
}

pub(super) struct Worker {
    pub owner: SessionId,
    child: Arc<Mutex<std::process::Child>>,
    requests: Option<SyncSender<Credit>>,
    results: Receiver<Result<FrameBatch, MediaError>>,
    task: Option<JoinHandle<MediaService>>,
    busy: bool,
    revoked: Arc<AtomicBool>,
    video_size: usize,
    audio_size: usize,
}

impl Worker {
    fn finish(&mut self, cancel: bool) -> Result<MediaService, MediaError> {
        self.requests.take();
        // Una búsqueda no debe esperar los plazos acumulados de un lote atascado.
        // Si hay que interrumpirlo, el host reabre el auxiliar con la misma fuente.
        let interrupted = !cancel
            && self.busy
            && self
                .results
                .recv_timeout(Duration::from_millis(50))
                .is_err();
        if cancel || interrupted {
            self.revoked.store(true, Ordering::Release);
            let _ = self.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
        self.task
            .take()
            .ok_or(MediaError::InvalidState)?
            .join()
            .map_err(|_| MediaError::Crashed)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.task.is_some() {
            let _ = self.finish(true);
        }
    }
}

impl MediaService {
    /// Reserva una cuota de decodificador antes de crear el hilo `wasos-stream` y ejecuta
    /// la apertura y decodificación por crédito con un solo lote en vuelo.
    pub fn spawn_stream_pump<O, R>(
        &self,
        session: SessionId,
        helper_path_fallback: Option<PathBuf>,
        max_audio_queued_bytes: usize,
        cancel: Arc<AtomicBool>,
        open_reader: O,
    ) -> Result<MediaStreamPump, MediaError>
    where
        O: FnOnce() -> Result<(R, u64), MediaError> + Send + 'static,
        R: FnMut(u64, usize) -> Result<Vec<u8>, MediaError> + Send + 'static,
    {
        let mut worker = self.worker_for(session)?;
        let stopped = cancel.clone();
        let (opened, ready) = sync_channel(1);
        let (request, credits) = sync_channel::<StreamCredit>(1);
        let (send, replies) = sync_channel(1);
        std::thread::Builder::new()
            .name("wasos-stream".into())
            .spawn(move || {
                let open_result = (|| -> Result<(u64, R, OpenedStreamMeta), MediaError> {
                    let (mut read, len) = open_reader()?;
                    if stopped.load(Ordering::Acquire) {
                        return Err(MediaError::InvalidState);
                    }
                    if !worker.stats().helper_configured {
                        let path = helper_path_fallback.ok_or(MediaError::Unavailable)?;
                        worker.configure_helper(path, Duration::from_secs(10), 2 * 1024 * 1024)?;
                    }
                    let handle = worker.open_helper_session(session)?;
                    let opened_tracks = match worker.open_supported_mp4_tracks(
                        session,
                        handle,
                        len,
                        max_audio_queued_bytes,
                        &mut read,
                    ) {
                        Ok(o) => o,
                        Err(err) => {
                            let _ = worker.close_helper_session(session, handle);
                            return Err(err);
                        }
                    };
                    let meta = OpenedStreamMeta {
                        width: opened_tracks.width,
                        height: opened_tracks.height,
                        duration_ms: opened_tracks.duration_ms,
                        audio_format: opened_tracks.audio_format,
                        len,
                    };
                    Ok((handle, read, meta))
                })();
                let (handle, mut read, meta) = match open_result {
                    Ok(ok) => ok,
                    Err(err) => {
                        let _ = opened.send(Err(err));
                        return;
                    }
                };
                if stopped.load(Ordering::Acquire) || opened.send(Ok(meta)).is_err() {
                    let _ = worker.close_helper_session(session, handle);
                    return;
                }
                while let Ok(credit) = credits.recv() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    let result = (|| -> Result<FrameBatch, MediaError> {
                        if let Some(ms) = credit.seek {
                            worker.seek_streams(session, handle, ms, &mut read)?;
                        }
                        let mut batch = FrameBatch::default();
                        for _ in 0..credit.audio {
                            if stopped.load(Ordering::Acquire) {
                                return Err(MediaError::InvalidState);
                            }
                            let chunk = worker.next_audio_frame(session, handle, &mut read)?;
                            if let AudioFramePoll::Frame(f) = &chunk {
                                let l = f.meta.lease;
                                worker.release_audio_frame(session, handle, l.id, l.generation)?;
                            }
                            let eof = matches!(chunk, AudioFramePoll::Eof);
                            batch.audio.push(chunk);
                            if eof {
                                break;
                            }
                        }
                        if credit.video {
                            if stopped.load(Ordering::Acquire) {
                                return Err(MediaError::InvalidState);
                            }
                            let frame = worker.next_video_frame(session, handle, &mut read)?;
                            if let VideoFramePoll::Frame(f) = &frame {
                                let l = f.meta.lease;
                                worker.release_video_frame(session, handle, l.id, l.generation)?;
                            }
                            batch.video = Some(frame);
                        }
                        Ok(batch)
                    })();
                    let failed = result.is_err();
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if send.send(result).is_err() || failed {
                        break;
                    }
                }
                let _ = worker.close_helper_session(session, handle);
            })
            .map_err(|_| MediaError::Unavailable)?;
        Ok(MediaStreamPump {
            cancel,
            ready,
            request: Some(request),
            replies,
            busy: false,
            pending_seek: None,
        })
    }

    fn start_prefetch(
        &mut self,
        session: SessionId,
        handle: u64,
        mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, MediaError> + Send + 'static,
    ) -> Result<(), MediaError> {
        let slot = self
            .helpers
            .get(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot
            .video
            .as_ref()
            .is_some_and(|v| v.active_lease.is_some())
            || slot
                .audio
                .as_ref()
                .is_some_and(|a| a.active_lease.is_some() || !a.queue.is_empty())
        {
            return Err(MediaError::BufferFull);
        }
        let video_size = slot.video.as_ref().map_or(0, |v| v.info.frame_bytes);
        let audio_size = slot.audio.as_ref().map_or(0, |a| {
            a.info
                .max_chunk_bytes
                .max(MEDIA_AUDIO_DEFAULT_MAX_CHUNK_BYTES)
        });
        let child = slot.process.child.clone().ok_or(MediaError::Crashed)?;
        let mut service = Self::with_limits(self.limits);
        service
            .helpers
            .insert(handle, self.helpers.remove(&handle).unwrap());
        let (tx, rx) = sync_channel::<Credit>(1);
        let (send, results) = sync_channel(1);
        let revoked = Arc::new(AtomicBool::new(false));
        let stopped = revoked.clone();
        let mut read = move |offset, len| {
            if stopped.load(Ordering::Acquire) {
                return Err(MediaError::InvalidState);
            }
            let data = read(offset, len)?;
            if stopped.load(Ordering::Acquire) {
                return Err(MediaError::InvalidState);
            }
            Ok(data)
        };
        let task = std::thread::Builder::new()
            .name("wasos-av".into())
            .spawn(move || {
                while let Ok(credit) = rx.recv() {
                    let result = (|| {
                        let mut batch = FrameBatch::default();
                        for _ in 0..credit.audio {
                            let frame = service.next_audio_frame(session, handle, &mut read)?;
                            if let AudioFramePoll::Frame(f) = &frame {
                                let l = f.meta.lease;
                                service.release_audio_frame(session, handle, l.id, l.generation)?;
                            }
                            let eof = matches!(frame, AudioFramePoll::Eof);
                            batch.audio.push(frame);
                            if eof {
                                break;
                            }
                        }
                        if credit.video {
                            let frame = service.next_video_frame(session, handle, &mut read)?;
                            if let VideoFramePoll::Frame(f) = &frame {
                                let l = f.meta.lease;
                                service.release_video_frame(session, handle, l.id, l.generation)?;
                            }
                            batch.video = Some(frame);
                        }
                        Ok(batch)
                    })();
                    let failed = result.is_err();
                    if send.send(result).is_err() || failed {
                        break;
                    }
                }
                service
            })
            .map_err(|_| MediaError::Unavailable)?;
        self.workers.insert(
            handle,
            Worker {
                owner: session,
                child,
                requests: Some(tx),
                results,
                task: Some(task),
                busy: false,
                revoked,
                video_size,
                audio_size,
            },
        );
        Ok(())
    }

    /// Solo se crea el lector al transferir el auxiliar. El host conserva la autoridad sobre la fuente.
    pub fn poll_frames<R: FnMut(u64, usize) -> Result<Vec<u8>, MediaError> + Send + 'static>(
        &mut self,
        session: SessionId,
        handle: u64,
        video_slots: usize,
        video_bytes: usize,
        audio_bytes: usize,
        reader: impl FnOnce() -> Result<R, MediaError>,
    ) -> Result<FrameBatch, MediaError> {
        if !self.workers.contains_key(&handle) {
            if self
                .helpers
                .get(&handle)
                .ok_or(MediaError::DecoderNotFound)?
                .owner
                != session
            {
                return Err(MediaError::WrongOwner);
            }
            self.start_prefetch(session, handle, reader()?)?;
        }
        let w = self.workers.get_mut(&handle).unwrap();
        if w.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let mut batch = FrameBatch::default();
        if w.busy {
            match w.results.try_recv() {
                Ok(r) => {
                    w.busy = false;
                    batch = r?;
                }
                Err(TryRecvError::Empty) => return Ok(batch),
                Err(TryRecvError::Disconnected) => return Err(MediaError::Crashed),
            }
        }
        // Descontar la respuesta que el llamador aún no ha incorporado a sus colas.
        let video = w.video_size > 0
            && video_slots > usize::from(batch.video.is_some())
            && video_bytes
                >= w.video_size
                    .saturating_mul(1 + usize::from(batch.video.is_some()))
            && !matches!(batch.video, Some(VideoFramePoll::Eof));
        let audio = if batch
            .audio
            .last()
            .is_some_and(|a| matches!(a, AudioFramePoll::Eof))
        {
            0
        } else {
            audio_bytes
                .checked_div(w.audio_size)
                .unwrap_or(0)
                .saturating_sub(batch.audio.len())
                .min(4)
        };
        if video || audio > 0 {
            w.requests
                .as_ref()
                .unwrap()
                .try_send(Credit { video, audio })
                .map_err(|_| MediaError::Crashed)?;
            w.busy = true;
        }
        Ok(batch)
    }

    pub(super) fn finish_prefetch(
        &mut self,
        session: SessionId,
        handle: u64,
        cancel: bool,
    ) -> Result<(), MediaError> {
        let Some(w) = self.workers.get(&handle) else {
            return Ok(());
        };
        if w.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let mut worker = self.workers.remove(&handle).unwrap();
        let mut service = worker.finish(cancel)?;
        self.total_requests = self.total_requests.saturating_add(service.total_requests);
        self.timeouts = self.timeouts.saturating_add(service.timeouts);
        self.protocol_errors = self.protocol_errors.saturating_add(service.protocol_errors);
        if !cancel {
            self.helpers.insert(
                handle,
                service.helpers.remove(&handle).ok_or(MediaError::Crashed)?,
            );
        }
        Ok(())
    }
}
