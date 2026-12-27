use crate::Host;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_audio(&self) -> Result<(), DuplicateProvider> {
        self.install_audio_backend(
            Box::new(AudioAdapter::new(wasos_audio::AudioService::default())),
            wasos_audio::AudioService::default(),
        )
    }

    pub fn install_audio_with_limits(
        &self,
        limits: wasos_protocol::AudioLimits,
    ) -> Result<(), wasos_protocol::AudioError> {
        let svc = wasos_audio::AudioService::with_limits(limits)?;
        let provider = wasos_audio::AudioService::with_limits(limits)?;
        self.install_audio_backend(Box::new(AudioAdapter::new(svc)), provider)
            .map_err(|_| wasos_protocol::AudioError::Unavailable)
    }

    pub fn install_audio_with_sink(
        &self,
        limits: wasos_protocol::AudioLimits,
        sink: Box<dyn wasos_audio::AudioOutputSink>,
    ) -> Result<(), wasos_protocol::AudioError> {
        let svc = wasos_audio::AudioService::with_sink(limits, sink)?;
        let provider = wasos_audio::AudioService::with_limits(limits)?;
        self.install_audio_backend(Box::new(AudioAdapter::new(svc)), provider)
            .map_err(|_| wasos_protocol::AudioError::Unavailable)
    }

    pub fn install_audio_system(&self) -> Result<(), DuplicateProvider> {
        let limits = wasos_protocol::AudioLimits::default();
        let svc = wasos_audio::AudioService::with_system_output(limits)
            .expect("AudioLimits::default debe ser válido");
        let provider = wasos_audio::AudioService::default();
        self.install_audio_backend(Box::new(AudioAdapter::new(svc)), provider)
    }
}

struct AudioAdapter {
    inner: Arc<Mutex<wasos_audio::AudioService>>,
    realtime: bool,
    pump: Option<AudioPump>,
}

struct AudioPump {
    stop: mpsc::SyncSender<()>,
    task: std::thread::JoinHandle<()>,
}

impl AudioAdapter {
    fn new(inner: wasos_audio::AudioService) -> Self {
        Self {
            inner: Arc::new(Mutex::new(inner)),
            realtime: false,
            pump: None,
        }
    }

    fn service(&self) -> MutexGuard<'_, wasos_audio::AudioService> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start_pump(&mut self) -> Result<(), wasos_protocol::AudioError> {
        if self.pump.is_some() || !self.realtime {
            return Ok(());
        }
        let service = self.inner.clone();
        let (stop, rx) = mpsc::sync_channel(1);
        let task = std::thread::Builder::new()
            .name("wasos-pcm".into())
            .spawn(move || {
                let mut last = Instant::now();
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_millis(5))
                {
                    let mut audio = service.lock().unwrap_or_else(|e| e.into_inner());
                    let now = Instant::now();
                    audio.drain_elapsed(now.duration_since(last));
                    last = now;
                }
            })
            .map_err(|_| wasos_protocol::AudioError::Unavailable)?;
        self.pump = Some(AudioPump { stop, task });
        Ok(())
    }

    fn stop_if_idle(&mut self) {
        if self.service().stats().active_streams == 0 {
            self.stop_pump();
        }
    }

    fn stop_pump(&mut self) {
        if let Some(pump) = self.pump.take() {
            let _ = pump.stop.send(());
            let _ = pump.task.join();
        }
    }
}

impl Drop for AudioAdapter {
    fn drop(&mut self) {
        self.stop_pump();
    }
}

impl wasos_protocol::AudioBridge for AudioAdapter {
    fn open_stream(
        &mut self,
        session: wasos_protocol::SessionId,
        format: wasos_protocol::AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<wasos_protocol::AudioStreamId, wasos_protocol::AudioError> {
        let stream = self
            .service()
            .open_stream(session, format, ring_buffer_bytes)?;
        if let Err(err) = self.start_pump() {
            let _ = self.service().close_stream(session, stream);
            return Err(err);
        }
        Ok(stream)
    }

    fn write_pcm(
        &mut self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, wasos_protocol::AudioError> {
        self.service().write_pcm(session, stream, pcm_bytes)
    }

    fn clock_ms(
        &self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
    ) -> Result<u64, wasos_protocol::AudioError> {
        self.service().clock_ms(session, stream)
    }

    fn close_stream(
        &mut self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
    ) -> Result<(), wasos_protocol::AudioError> {
        self.service().close_stream(session, stream)?;
        self.stop_if_idle();
        Ok(())
    }
}

impl crate::AudioBackend for AudioAdapter {
    fn as_bridge_mut(&mut self) -> &mut dyn wasos_protocol::AudioBridge {
        self
    }

    fn stream_pending(
        &self,
        owner: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
    ) -> bool {
        self.service()
            .stream_pending(owner, stream)
            .unwrap_or(false)
    }

    fn stats(&self) -> crate::AudioStats {
        self.service().stats()
    }

    fn drain_stream(
        &mut self,
        stream: wasos_protocol::AudioStreamId,
        max_frames: usize,
    ) -> Result<usize, wasos_protocol::AudioError> {
        self.service().drain_stream(stream, max_frames)
    }

    fn drain_all(
        &mut self,
        max_frames_per_stream: usize,
    ) -> Result<usize, wasos_protocol::AudioError> {
        if self.pump.is_some() {
            return Ok(0);
        }
        self.service().drain_all(max_frames_per_stream)
    }

    fn set_session_muted(&mut self, session: wasos_protocol::SessionId, muted: bool) {
        self.service().set_session_muted(session, muted);
    }

    fn is_session_muted(&self, session: wasos_protocol::SessionId) -> bool {
        self.service().is_session_muted(session)
    }

    fn set_global_muted(&mut self, muted: bool) {
        self.service().set_global_muted(muted);
    }

    fn is_global_muted(&self) -> bool {
        self.service().is_global_muted()
    }

    fn enable_system_output(&mut self) -> bool {
        let enabled = self.service().enable_system_output();
        self.realtime = enabled;
        if enabled && self.service().stats().active_streams > 0 && self.start_pump().is_err() {
            self.realtime = false;
            return false;
        }
        enabled
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.service().close_session(session);
        self.stop_if_idle();
    }

    fn clear_all(&mut self) {
        self.service().clear_all();
        self.stop_pump();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AudioBackend;
    use wasos_protocol::{AudioBridge, AudioFormat, AudioSampleFormat, SessionId};

    #[test]
    fn concurrent_audio_without_desktop() {
        let mut a = AudioAdapter::new(wasos_audio::AudioService::default());
        a.realtime = true;
        let owner = SessionId(1);
        assert!(a.pump.is_none());
        let fmt = AudioFormat::new(44_100, 2, AudioSampleFormat::PcmI16).unwrap();
        let stream = a.open_stream(owner, fmt, 16384).unwrap();
        a.write_pcm(owner, stream, &[0; 8192]).unwrap();
        assert_eq!(a.drain_all(4800).unwrap(), 0);
        let end = Instant::now() + Duration::from_secs(2);
        while a.clock_ms(owner, stream).unwrap() < 30 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        let other = SessionId(2);
        assert!(a.close_stream(other, stream).is_err());
        assert!(a.pump.is_some());
        a.close_session(owner);
        assert!(a.pump.is_none());
        assert!(a.clock_ms(owner, stream).is_err());
        assert_eq!(a.stats().buffered_bytes, 0);
    }
}
