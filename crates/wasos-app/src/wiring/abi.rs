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

    pub fn install_abi_process(&self) -> Result<(), DuplicateProvider> {
        let bin = abi_child_binary();
        let mgr = wasos_worker::ProcessAbiManager::new(bin.clone(), ["--abi-child"]);
        let provider = wasos_worker::ProcessAbiManager::new(bin, ["--abi-child"]);
        self.install_abi_backend(Box::new(ProcessAbiAdapter { inner: mgr }), provider)
    }

    pub fn install_abi_process_with_limits(
        &self,
        limits: wasos_protocol::AbiLimits,
    ) -> Result<(), wasos_protocol::AbiError> {
        let bin = abi_child_binary();
        let mgr =
            wasos_worker::ProcessAbiManager::with_limits(bin.clone(), ["--abi-child"], limits)?;
        let provider = wasos_worker::ProcessAbiManager::with_limits(bin, ["--abi-child"], limits)?;
        self.install_abi_backend(Box::new(ProcessAbiAdapter { inner: mgr }), provider)
            .map_err(|_| wasos_protocol::AbiError::Unavailable)
    }
}

fn abi_child_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("ejecutable actual");
    if let Some(parent) = exe.parent()
        && parent.file_name().is_some_and(|name| name == "deps")
        && let Some(profile_dir) = parent.parent()
    {
        let candidate = profile_dir.join(format!("wasos-app{}", std::env::consts::EXE_SUFFIX));
        if candidate.is_file() {
            return candidate;
        }
    }
    exe
}

pub(super) fn run_abi_child_stdio() -> std::process::ExitCode {
    wasos_worker::run_abi_child_stdio()
}

struct ProcessAbiAdapter {
    inner: wasos_worker::ProcessAbiManager,
}

impl crate::AbiBackend for ProcessAbiAdapter {
    fn spawn(
        &mut self,
        owner: wasos_protocol::SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        _gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        _resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        _audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        _fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        _ws: Option<&mut dyn wasos_protocol::WsBridge>,
        _fs: Option<&mut dyn wasos_protocol::FsBridge>,
        _clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        _media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        _storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<wasos_protocol::AbiInstanceId, wasos_protocol::AbiError> {
        self.inner.spawn(owner, bytes, width, height)
    }

    fn step_frame(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<wasos_protocol::AbiEvent>,
        _gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        _resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        _audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        _fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        _ws: Option<&mut dyn wasos_protocol::WsBridge>,
        _fs: Option<&mut dyn wasos_protocol::FsBridge>,
        _clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        _media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        _storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<wasos_protocol::AbiFrameReport, wasos_protocol::AbiError> {
        self.inner.step_frame(caller, id, dt_ms, now_ms, events)
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        _gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        _resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        _audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        _fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        _ws: Option<&mut dyn wasos_protocol::WsBridge>,
        _fs: Option<&mut dyn wasos_protocol::FsBridge>,
        _media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
    ) -> Result<(), wasos_protocol::AbiError> {
        self.inner.destroy(caller, id)
    }

    fn limits(&self) -> wasos_protocol::AbiLimits {
        self.inner.limits()
    }

    fn active_instances(&self) -> usize {
        self.inner.active_instances()
    }

    fn session_instances(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_instances(owner)
    }

    fn child_pid(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
    ) -> Option<u32> {
        self.inner.child_pid(caller, id)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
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
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<wasos_protocol::AbiInstanceId, wasos_protocol::AbiError> {
        self.inner.spawn_with_storage_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws, fs, clipboard, media,
            storage,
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
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<wasos_protocol::AbiFrameReport, wasos_protocol::AbiError> {
        self.inner.step_frame_with_storage_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard,
            media, storage,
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
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
    ) -> Result<(), wasos_protocol::AbiError> {
        self.inner
            .destroy_with_media_bridge(caller, id, gpu, resources, audio, fetch, ws, fs, media)
    }

    fn limits(&self) -> wasos_protocol::AbiLimits {
        self.inner.limits()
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
