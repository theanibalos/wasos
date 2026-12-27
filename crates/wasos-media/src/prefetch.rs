//! Una petición y una respuesta por auxiliar. No se adelanta ninguna lectura sin crédito.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
};
use std::thread::JoinHandle;

#[derive(Default)]
pub struct FrameBatch {
    pub video: Option<VideoFramePoll>,
    pub audio: Vec<AudioFramePoll>,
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
