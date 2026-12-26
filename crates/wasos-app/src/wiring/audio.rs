use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_audio(&self) -> Result<(), DuplicateProvider> {
        self.install_audio_backend(
            Box::new(AudioAdapter {
                inner: wasos_audio::AudioService::default(),
            }),
            wasos_audio::AudioService::default(),
        )
    }

    pub fn install_audio_with_limits(
        &self,
        limits: wasos_protocol::AudioLimits,
    ) -> Result<(), wasos_protocol::AudioError> {
        let svc = wasos_audio::AudioService::with_limits(limits)?;
        let provider = wasos_audio::AudioService::with_limits(limits)?;
        self.install_audio_backend(Box::new(AudioAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::AudioError::Unavailable)
    }

    pub fn install_audio_with_sink(
        &self,
        limits: wasos_protocol::AudioLimits,
        sink: Box<dyn wasos_audio::AudioOutputSink>,
    ) -> Result<(), wasos_protocol::AudioError> {
        let svc = wasos_audio::AudioService::with_sink(limits, sink)?;
        let provider = wasos_audio::AudioService::with_limits(limits)?;
        self.install_audio_backend(Box::new(AudioAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::AudioError::Unavailable)
    }

    pub fn install_audio_system(&self) -> Result<(), DuplicateProvider> {
        let limits = wasos_protocol::AudioLimits::default();
        let svc = wasos_audio::AudioService::with_system_output(limits)
            .expect("AudioLimits::default debe ser válido");
        let provider = wasos_audio::AudioService::default();
        self.install_audio_backend(Box::new(AudioAdapter { inner: svc }), provider)
    }
}

struct AudioAdapter {
    inner: wasos_audio::AudioService,
}

impl wasos_protocol::AudioBridge for AudioAdapter {
    fn open_stream(
        &mut self,
        session: wasos_protocol::SessionId,
        format: wasos_protocol::AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<wasos_protocol::AudioStreamId, wasos_protocol::AudioError> {
        self.inner.open_stream(session, format, ring_buffer_bytes)
    }

    fn write_pcm(
        &mut self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, wasos_protocol::AudioError> {
        self.inner.write_pcm(session, stream, pcm_bytes)
    }

    fn clock_ms(
        &self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
    ) -> Result<u64, wasos_protocol::AudioError> {
        self.inner.clock_ms(session, stream)
    }

    fn close_stream(
        &mut self,
        session: wasos_protocol::SessionId,
        stream: wasos_protocol::AudioStreamId,
    ) -> Result<(), wasos_protocol::AudioError> {
        self.inner.close_stream(session, stream)
    }
}

impl crate::AudioBackend for AudioAdapter {
    fn as_bridge_mut(&mut self) -> &mut dyn wasos_protocol::AudioBridge {
        &mut self.inner
    }

    fn stats(&self) -> crate::AudioStats {
        self.inner.stats()
    }

    fn drain_stream(
        &mut self,
        stream: wasos_protocol::AudioStreamId,
        max_frames: usize,
    ) -> Result<usize, wasos_protocol::AudioError> {
        self.inner.drain_stream(stream, max_frames)
    }

    fn drain_all(
        &mut self,
        max_frames_per_stream: usize,
    ) -> Result<usize, wasos_protocol::AudioError> {
        self.inner.drain_all(max_frames_per_stream)
    }

    fn set_session_muted(&mut self, session: wasos_protocol::SessionId, muted: bool) {
        self.inner.set_session_muted(session, muted);
    }

    fn is_session_muted(&self, session: wasos_protocol::SessionId) -> bool {
        self.inner.is_session_muted(session)
    }

    fn set_global_muted(&mut self, muted: bool) {
        self.inner.set_global_muted(muted);
    }

    fn is_global_muted(&self) -> bool {
        self.inner.is_global_muted()
    }

    fn enable_system_output(&mut self) -> bool {
        self.inner.enable_system_output()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
