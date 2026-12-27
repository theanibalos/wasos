use super::Host;
pub use wasos_protocol::AudioStats;
use wasos_protocol::{
    AudioBridge, AudioError, AudioStreamId, DuplicateProvider, Provider, SessionId,
};

#[allow(dead_code)]
pub(crate) trait AudioBackend: AudioBridge {
    fn as_bridge_mut(&mut self) -> &mut dyn AudioBridge;
    fn stats(&self) -> AudioStats;
    fn stream_pending(&self, owner: SessionId, stream: AudioStreamId) -> bool;
    fn drain_stream(
        &mut self,
        stream: AudioStreamId,
        max_frames: usize,
    ) -> Result<usize, AudioError>;
    fn drain_all(&mut self, max_frames_per_stream: usize) -> Result<usize, AudioError>;
    fn set_session_muted(&mut self, session: SessionId, muted: bool);
    fn is_session_muted(&self, session: SessionId) -> bool;
    fn set_global_muted(&mut self, muted: bool);
    fn is_global_muted(&self) -> bool;
    fn enable_system_output(&mut self) -> bool;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_audio_backend(
        &self,
        backend: Box<dyn AudioBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.audio.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.audio.replace(Some((id, backend)));
        Ok(())
    }

    pub fn has_audio_backend(&self) -> bool {
        self.audio.borrow().is_some()
    }

    pub fn audio_stats(&self) -> Result<AudioStats, AudioError> {
        let audio = self.audio.borrow();
        let (_, backend) = audio.as_ref().ok_or(AudioError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn audio_drain_stream(
        &self,
        stream: AudioStreamId,
        max_frames: usize,
    ) -> Result<usize, AudioError> {
        let mut audio = self.audio.borrow_mut();
        let (_, backend) = audio.as_mut().ok_or(AudioError::Unavailable)?;
        backend.drain_stream(stream, max_frames)
    }

    pub fn audio_drain_all(&self, max_frames_per_stream: usize) -> Result<usize, AudioError> {
        let mut audio = self.audio.borrow_mut();
        let (_, backend) = audio.as_mut().ok_or(AudioError::Unavailable)?;
        backend.drain_all(max_frames_per_stream)
    }

    pub fn set_audio_session_muted(&self, session: SessionId, muted: bool) {
        if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
            backend.set_session_muted(session, muted);
        }
    }

    pub fn toggle_audio_session_muted(&self, session: SessionId) -> bool {
        if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
            let next = !backend.is_session_muted(session);
            backend.set_session_muted(session, next);
            return next;
        }
        false
    }

    pub fn is_audio_session_muted(&self, session: SessionId) -> bool {
        self.audio
            .borrow()
            .as_ref()
            .is_some_and(|(_, backend)| backend.is_session_muted(session))
    }

    pub fn set_audio_global_muted(&self, muted: bool) {
        if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
            backend.set_global_muted(muted);
        }
    }

    pub fn toggle_audio_global_muted(&self) -> bool {
        if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
            let next = !backend.is_global_muted();
            backend.set_global_muted(next);
            return next;
        }
        false
    }

    pub fn is_audio_global_muted(&self) -> bool {
        self.audio
            .borrow()
            .as_ref()
            .is_some_and(|(_, backend)| backend.is_global_muted())
    }

    pub fn enable_audio_system_output(&self) -> bool {
        self.audio
            .borrow_mut()
            .as_mut()
            .is_some_and(|(_, backend)| backend.enable_system_output())
    }

    pub fn remove_audio(&self) -> bool {
        let Some((id, mut backend)) = self.audio.take() else {
            return false;
        };
        self.detach_media_audio();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
