use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_abi(&self) -> Result<(), DuplicateProvider> {
        self.install_abi_backend(
            Box::new(AbiAdapter {
                inner: wasos_worker::AbiManager::default(),
            }),
            wasos_worker::AbiManager::default(),
        )
    }

    pub fn install_abi_with_limits(
        &self,
        limits: wasos_protocol::AbiLimits,
    ) -> Result<(), wasos_protocol::AbiError> {
        let mgr = wasos_worker::AbiManager::with_limits(limits)?;
        let provider = wasos_worker::AbiManager::with_limits(limits)?;
        self.install_abi_backend(Box::new(AbiAdapter { inner: mgr }), provider)
            .map_err(|_| wasos_protocol::AbiError::Unavailable)
    }
}

struct AbiAdapter {
    inner: wasos_worker::AbiManager,
}

impl crate::AbiBackend for AbiAdapter {
    fn spawn(
        &mut self,
        owner: wasos_protocol::SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
    ) -> Result<wasos_protocol::AbiInstanceId, wasos_protocol::AbiError> {
        self.inner.spawn_with_ws_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws,
        )
    }

    fn step_frame(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<wasos_protocol::AbiEvent>,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
    ) -> Result<wasos_protocol::AbiFrameReport, wasos_protocol::AbiError> {
        self.inner.step_frame_with_ws_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws,
        )
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
    ) -> Result<(), wasos_protocol::AbiError> {
        self.inner
            .destroy_with_ws_bridge(caller, id, gpu, resources, audio, fetch, ws)
    }

    fn active_instances(&self) -> usize {
        self.inner.active_instances()
    }

    fn session_instances(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_instances(owner)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
