use crate::Host;
use wasos_kernel::Kernel;
use wasos_protocol::{DuplicateProvider, Executor, Provider};

pub fn boot() -> Result<Host, DuplicateProvider> {
    let host = base()?;
    #[cfg(feature = "worker-process")]
    host.install_process()?;
    #[cfg(all(feature = "worker-local", not(feature = "worker-process")))]
    host.install_local()?;
    #[cfg(feature = "shell")]
    host.install_shell()?;
    #[cfg(feature = "data-plane")]
    host.install_data_plane()?;
    #[cfg(feature = "surface")]
    host.install_surface()?;
    #[cfg(feature = "input")]
    host.install_input()?;
    #[cfg(feature = "fs")]
    host.install_fs()?;
    #[cfg(feature = "net")]
    host.install_net()?;
    #[cfg(feature = "https")]
    host.install_https()?;
    #[cfg(feature = "nav")]
    host.install_nav()?;
    #[cfg(feature = "cache")]
    host.install_cache()?;
    #[cfg(feature = "blocks")]
    host.install_blocks()?;
    Ok(host)
}

pub fn boot_with_worker<W: Executor + Provider + Clone + 'static>(
    create: impl Fn() -> W + 'static,
) -> Result<Host, DuplicateProvider> {
    let host = base()?;
    host.install_worker(create)?;
    Ok(host)
}

impl Host {
    #[cfg(feature = "worker-local")]
    pub fn install_local(&self) -> Result<(), DuplicateProvider> {
        self.install_worker(wasos_worker::LocalWorker::default)
    }

    #[cfg(feature = "worker-process")]
    pub fn install_process(&self) -> Result<(), DuplicateProvider> {
        let bin = child_binary();
        self.install_worker(move || {
            wasos_worker::ProcessWorker::new(wasos_worker::ChildRunner::new(
                bin.clone(),
                ["--worker-child"],
            ))
        })
    }

    #[cfg(feature = "shell")]
    pub fn install_shell(&self) -> Result<(), DuplicateProvider> {
        self.install_shell_backend(
            Box::new(ShellAdapter {
                inner: wasos_shell::Shell::default(),
            }),
            wasos_shell::Shell::default(),
        )
    }

    #[cfg(feature = "data-plane")]
    pub fn install_data_plane(&self) -> Result<(), DuplicateProvider> {
        self.install_data_backend(
            Box::new(DataAdapter {
                inner: wasos_data::DataPlane::default(),
            }),
            wasos_data::DataPlane::default(),
        )
    }

    #[cfg(feature = "data-plane")]
    pub fn install_data_plane_with_limits(
        &self,
        limits: wasos_protocol::DataPlaneLimits,
    ) -> Result<(), wasos_protocol::BufferError> {
        let plane = wasos_data::DataPlane::with_limits(limits)?;
        let provider = wasos_data::DataPlane::with_limits(limits)?;
        self.install_data_backend(Box::new(DataAdapter { inner: plane }), provider)
            .map_err(|_| wasos_protocol::BufferError::Unavailable)
    }

    #[cfg(feature = "surface")]
    pub fn install_surface(&self) -> Result<(), DuplicateProvider> {
        self.install_surface_backend(
            Box::new(SurfaceAdapter {
                inner: wasos_surface::SurfaceManager::default(),
            }),
            wasos_surface::SurfaceManager::default(),
        )
    }

    #[cfg(feature = "surface")]
    pub fn install_surface_with_limits(
        &self,
        limits: wasos_protocol::SurfaceLimits,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        let mgr = wasos_surface::SurfaceManager::with_limits(limits)?;
        let provider = wasos_surface::SurfaceManager::with_limits(limits)?;
        self.install_surface_backend(Box::new(SurfaceAdapter { inner: mgr }), provider)
            .map_err(|_| wasos_protocol::SurfaceError::Unavailable)
    }

    #[cfg(feature = "input")]
    pub fn install_input(&self) -> Result<(), DuplicateProvider> {
        self.install_input_backend(
            Box::new(InputAdapter {
                inner: wasos_input::InputRouter::default(),
            }),
            wasos_input::InputRouter::default(),
        )
    }

    #[cfg(feature = "input")]
    pub fn install_input_with_limits(
        &self,
        limits: wasos_protocol::InputLimits,
    ) -> Result<(), wasos_protocol::InputError> {
        let router = wasos_input::InputRouter::with_limits(limits)?;
        let provider = wasos_input::InputRouter::with_limits(limits)?;
        self.install_input_backend(Box::new(InputAdapter { inner: router }), provider)
            .map_err(|_| wasos_protocol::InputError::Unavailable)
    }

    #[cfg(feature = "fs")]
    pub fn install_fs(&self) -> Result<(), DuplicateProvider> {
        self.install_fs_backend(
            Box::new(FsAdapter {
                inner: wasos_fs::FileService::default(),
            }),
            wasos_fs::FileService::default(),
        )
    }

    #[cfg(feature = "fs")]
    pub fn install_fs_with_limits(
        &self,
        limits: wasos_protocol::FileLimits,
    ) -> Result<(), wasos_protocol::FileError> {
        let svc = wasos_fs::FileService::with_limits(limits)?;
        let provider = wasos_fs::FileService::with_limits(limits)?;
        self.install_fs_backend(Box::new(FsAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::FileError::Unavailable)
    }

    #[cfg(feature = "net")]
    pub fn install_net(&self) -> Result<(), DuplicateProvider> {
        self.install_net_backend(
            Box::new(NetAdapter {
                inner: wasos_net::NetService::default(),
            }),
            wasos_net::NetService::default(),
        )
    }

    #[cfg(feature = "net")]
    pub fn install_net_with_limits(
        &self,
        limits: wasos_protocol::NetLimits,
    ) -> Result<(), wasos_protocol::NetError> {
        let svc = wasos_net::NetService::with_limits(limits)?;
        let provider = wasos_net::NetService::with_limits(limits)?;
        self.install_net_backend(Box::new(NetAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::NetError::Unavailable)
    }

    #[cfg(feature = "https")]
    pub fn install_https(&self) -> Result<(), DuplicateProvider> {
        self.install_https_backend(
            Box::new(HttpsAdapter {
                inner: wasos_https::HttpsService::default(),
            }),
            wasos_https::HttpsService::default(),
        )
    }

    #[cfg(feature = "https")]
    pub fn install_https_with_limits(
        &self,
        limits: wasos_protocol::HttpsLimits,
    ) -> Result<(), wasos_protocol::HttpsError> {
        let svc = wasos_https::HttpsService::with_limits(limits)?;
        let provider = wasos_https::HttpsService::with_limits(limits)?;
        self.install_https_backend(Box::new(HttpsAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::HttpsError::Unavailable)
    }

    #[cfg(feature = "nav")]
    pub fn install_nav(&self) -> Result<(), DuplicateProvider> {
        self.install_nav_backend(
            Box::new(NavAdapter {
                inner: wasos_nav::NavManager::default(),
            }),
            wasos_nav::NavManager::default(),
        )
    }

    #[cfg(feature = "nav")]
    pub fn install_nav_with_limits(
        &self,
        limits: wasos_protocol::NavLimits,
    ) -> Result<(), wasos_protocol::NavError> {
        let svc = wasos_nav::NavManager::with_limits(limits)?;
        let provider = wasos_nav::NavManager::with_limits(limits)?;
        self.install_nav_backend(Box::new(NavAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::NavError::Unavailable)
    }

    #[cfg(feature = "cache")]
    pub fn install_cache(&self) -> Result<(), DuplicateProvider> {
        self.install_cache_backend(
            Box::new(CacheAdapter {
                inner: wasos_cache::ContentCache::default(),
            }),
            wasos_cache::ContentCache::default(),
        )
    }

    #[cfg(feature = "cache")]
    pub fn install_cache_with_limits(
        &self,
        limits: wasos_protocol::CacheLimits,
    ) -> Result<(), wasos_protocol::CacheError> {
        let svc = wasos_cache::ContentCache::with_limits(limits)?;
        let provider = wasos_cache::ContentCache::with_limits(limits)?;
        self.install_cache_backend(Box::new(CacheAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::CacheError::Unavailable)
    }

    #[cfg(feature = "blocks")]
    pub fn install_blocks(&self) -> Result<(), DuplicateProvider> {
        self.install_blocks_backend(
            Box::new(BlocksAdapter {
                inner: wasos_blocks::BlockReader::default(),
            }),
            wasos_blocks::BlockReader::default(),
        )
    }

    #[cfg(feature = "blocks")]
    pub fn install_blocks_with_limits(
        &self,
        limits: wasos_protocol::BlockLimits,
    ) -> Result<(), wasos_protocol::BlockError> {
        let svc = wasos_blocks::BlockReader::with_limits(limits)?;
        let provider = wasos_blocks::BlockReader::with_limits(limits)?;
        self.install_blocks_backend(Box::new(BlocksAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::BlockError::Unavailable)
    }

    pub fn install_worker<W: Executor + Provider + Clone + 'static>(
        &self,
        create: impl Fn() -> W + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.worker.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let provider = create();
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.worker.replace(Some((
            id,
            Box::new(move || {
                let worker = create();
                (Box::new(worker.clone()), Box::new(worker))
            }),
        )));
        Ok(())
    }
}

fn base() -> Result<Host, DuplicateProvider> {
    let mut host = Host::default();
    register(host.kernel.get_mut())?;
    Ok(host)
}

fn register(_kernel: &mut Kernel) -> Result<(), DuplicateProvider> {
    #[cfg(feature = "alpha")]
    _kernel.register(wasos_alpha::Stub)?;
    #[cfg(feature = "beta")]
    _kernel.register(wasos_beta::Stub)?;
    Ok(())
}

#[cfg(feature = "worker-process")]
fn child_binary() -> std::path::PathBuf {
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

pub fn run_child() -> std::process::ExitCode {
    #[cfg(any(feature = "worker-local", feature = "worker-process"))]
    return wasos_worker::run_child_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

#[cfg(feature = "shell")]
struct ShellAdapter {
    inner: wasos_shell::Shell,
}

#[cfg(feature = "shell")]
impl crate::ShellBackend for ShellAdapter {
    fn open_tab(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
    ) -> Result<wasos_protocol::TabId, wasos_protocol::ShellError> {
        self.inner.open_tab(session, origin)
    }

    fn activate_tab(
        &mut self,
        id: wasos_protocol::TabId,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.activate_tab(id)
    }

    fn close_tab(&mut self, id: wasos_protocol::TabId) -> Option<wasos_protocol::SessionId> {
        self.inner.close_tab(id)
    }

    fn close_all(&mut self) -> Vec<wasos_protocol::SessionId> {
        self.inner.close_all()
    }

    fn session_of(
        &self,
        id: wasos_protocol::TabId,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::ShellError> {
        self.inner.tab(id).map(|tab| tab.session())
    }

    fn active_id(&self) -> Option<wasos_protocol::TabId> {
        self.inner.active_id()
    }

    fn set_untrusted_title(
        &mut self,
        id: wasos_protocol::TabId,
        raw: &str,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.set_untrusted_title(id, raw)
    }

    fn request_surface(
        &self,
        id: wasos_protocol::TabId,
        requested: wasos_protocol::Rect,
    ) -> Result<wasos_protocol::Rect, wasos_protocol::ShellError> {
        self.inner.request_surface(id, requested)
    }

    fn indicator(&self) -> crate::ChromeSnapshot {
        let ind = self.inner.indicator();
        crate::ChromeSnapshot {
            active_tab: ind.active_tab,
            origin: ind.origin,
            untrusted_title: ind.untrusted_title,
            bounds: ind.bounds,
        }
    }
}

#[cfg(feature = "data-plane")]
struct DataAdapter {
    inner: wasos_data::DataPlane,
}

#[cfg(feature = "data-plane")]
impl crate::DataBackend for DataAdapter {
    fn allocate(
        &mut self,
        owner: wasos_protocol::SessionId,
        size: usize,
        rights: wasos_protocol::BufferRights,
    ) -> Result<wasos_protocol::BufferHandle, wasos_protocol::BufferError> {
        self.inner.allocate(owner, size, rights)
    }

    fn write(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.write(caller, handle, offset, src)
    }

    fn read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .read(caller, handle, range)
            .map(|slice| slice.to_vec())
    }

    fn seal(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.seal(caller, handle)
    }

    fn lease(
        &mut self,
        owner: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        borrower: wasos_protocol::SessionId,
    ) -> Result<wasos_protocol::LeaseId, wasos_protocol::BufferError> {
        self.inner.lease(owner, handle, borrower)
    }

    fn read_lease(
        &self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .read_lease(borrower, lease, range)
            .map(|slice| slice.to_vec())
    }

    fn return_lease(
        &mut self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.return_lease(borrower, lease)
    }

    fn free(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.free(caller, handle)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }

    fn stats(&self) -> crate::DataPlaneStats {
        crate::DataPlaneStats {
            active_buffers: self.inner.active_buffers(),
            active_leases: self.inner.active_leases(),
            total_bytes: self.inner.total_bytes(),
        }
    }

    fn session_bytes(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_bytes(owner)
    }
}

#[cfg(feature = "surface")]
struct SurfaceAdapter {
    inner: wasos_surface::SurfaceManager,
}

#[cfg(feature = "surface")]
impl crate::SurfaceBackend for SurfaceAdapter {
    fn create(
        &mut self,
        owner: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<wasos_protocol::SurfaceId, wasos_protocol::SurfaceError> {
        self.inner.create(owner, width, height)
    }

    fn is_initialized(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<bool, wasos_protocol::SurfaceError> {
        Ok(self.inner.state(caller, id)? == wasos_surface::SurfaceState::Ready)
    }

    fn frame_seq(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<u64, wasos_protocol::SurfaceError> {
        self.inner.frame_seq(caller, id)
    }

    fn present(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        commands: &[wasos_protocol::DrawCommand],
    ) -> Result<u64, wasos_protocol::SurfaceError> {
        self.inner.present(caller, id, commands)
    }

    fn resize(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        self.inner.resize(caller, id, width, height)
    }

    fn pixel(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<wasos_protocol::ColorRgba>, wasos_protocol::SurfaceError> {
        self.inner.pixel(caller, id, x, y)
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        self.inner.destroy(caller, id)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }

    fn stats(&self) -> crate::SurfaceStats {
        crate::SurfaceStats {
            active_surfaces: self.inner.active_surfaces(),
            allocated_bytes: self.inner.allocated_bytes(),
        }
    }
}

#[cfg(feature = "input")]
struct InputAdapter {
    inner: wasos_input::InputRouter,
}

#[cfg(feature = "input")]
impl crate::InputBackend for InputAdapter {
    fn focus(&self) -> wasos_protocol::FocusTarget {
        self.inner.focus()
    }

    fn total_queued(&self) -> usize {
        self.inner.total_queued()
    }

    fn queued_for(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.queued_for(session)
    }

    fn focus_session(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.focus_session(session)
    }

    fn clear_focus(&mut self) {
        self.inner.clear_focus();
    }

    fn enter_host_dialog(&mut self) {
        self.inner.enter_host_dialog();
    }

    fn leave_host_dialog(&mut self, next: Option<wasos_protocol::SessionId>) {
        self.inner.leave_host_dialog(next);
    }

    fn dispatch(
        &mut self,
        event: wasos_protocol::InputEvent,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::InputError> {
        self.inner.dispatch(event)
    }

    fn poll(
        &mut self,
        caller: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::InputEvent>, wasos_protocol::InputError> {
        self.inner.poll(caller)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(feature = "fs")]
struct FsAdapter {
    inner: wasos_fs::FileService,
}

#[cfg(feature = "fs")]
impl crate::FsBackend for FsAdapter {
    fn grant_chosen(
        &mut self,
        owner: wasos_protocol::SessionId,
        root: &std::path::Path,
        rel_path: &str,
        rights: wasos_protocol::FileRights,
    ) -> Result<wasos_protocol::FileHandle, wasos_protocol::FileError> {
        self.inner.grant_chosen(owner, root, rel_path, rights)
    }

    fn read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
    ) -> Result<Vec<u8>, wasos_protocol::FileError> {
        self.inner.read(caller, handle)
    }

    fn write(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
        data: &[u8],
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.write(caller, handle, data)
    }

    fn export(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
        data: &[u8],
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.export(caller, handle, data)
    }

    fn revoke(
        &mut self,
        handle: wasos_protocol::FileHandle,
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.revoke(handle)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }

    fn active_grants(&self) -> usize {
        self.inner.active_grants()
    }
}

#[cfg(feature = "net")]
struct NetAdapter {
    inner: wasos_net::NetService,
}

#[cfg(feature = "net")]
impl crate::NetBackend for NetAdapter {
    fn allow_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), wasos_protocol::NetError> {
        self.inner.allow_destination(session, host, port)
    }

    fn revoke_destination(
        &mut self,
        session: wasos_protocol::SessionId,
        host: &str,
        port: u16,
    ) -> bool {
        self.inner.revoke_destination(session, host, port)
    }

    fn fetch(
        &self,
        session: wasos_protocol::SessionId,
        req: &wasos_protocol::NetRequest,
        resolver: &dyn wasos_protocol::DnsResolver,
        transport: &dyn wasos_protocol::NetTransport,
    ) -> Result<wasos_protocol::NetResponse, wasos_protocol::NetError> {
        self.inner.fetch(session, req, resolver, transport)
    }

    fn grant_count(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.grant_count(session)
    }

    fn total_grants(&self) -> usize {
        self.inner.total_grants()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(feature = "https")]
struct HttpsAdapter {
    inner: wasos_https::HttpsService,
}

#[cfg(feature = "https")]
impl crate::HttpsBackend for HttpsAdapter {
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), wasos_protocol::HttpsError> {
        self.inner.add_trusted_ca_der(der)
    }

    fn download(
        &mut self,
        session: wasos_protocol::SessionId,
        addr: std::net::SocketAddr,
        url: &wasos_protocol::NetUrl,
    ) -> Result<wasos_protocol::DownloadResult, wasos_protocol::HttpsError> {
        self.inner.download(session, addr, url)
    }

    fn stats(&self) -> crate::HttpsStats {
        crate::HttpsStats {
            trusted_cas: self.inner.trusted_ca_count(),
            total_ok: self.inner.total_ok(),
            total_rejected: self.inner.total_rejected(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(feature = "nav")]
struct NavAdapter {
    inner: wasos_nav::NavManager,
}

#[cfg(feature = "nav")]
impl crate::NavBackend for NavAdapter {
    fn host_navigate(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
        route: wasos_protocol::AppRoute,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner.host_navigate(session, origin, route)
    }

    fn app_route(
        &mut self,
        session: wasos_protocol::SessionId,
        caller_gen: wasos_protocol::NavGeneration,
        mode: wasos_protocol::NavMode,
        raw_route: &str,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner.app_route(session, caller_gen, mode, raw_route)
    }

    fn reload(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<wasos_protocol::HistoryEntry, wasos_protocol::NavError> {
        self.inner.reload(session)
    }

    fn back(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::HistoryEntry>, wasos_protocol::NavError> {
        self.inner.back(session)
    }

    fn forward(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::HistoryEntry>, wasos_protocol::NavError> {
        self.inner.forward(session)
    }

    fn current(&self, session: wasos_protocol::SessionId) -> Option<wasos_protocol::HistoryEntry> {
        self.inner.current(session).cloned()
    }

    fn history_len(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.history_len(session)
    }

    fn validate_generation(
        &self,
        session: wasos_protocol::SessionId,
        generation: wasos_protocol::NavGeneration,
    ) -> Result<(), wasos_protocol::NavError> {
        self.inner.validate_generation(session, generation)
    }

    fn active_sessions(&self) -> usize {
        self.inner.active_sessions()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(feature = "cache")]
struct CacheAdapter {
    inner: wasos_cache::ContentCache,
}

#[cfg(feature = "cache")]
impl crate::CacheBackend for CacheAdapter {
    fn begin_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        expected_len: usize,
        expected_hash: wasos_protocol::ContentHash,
    ) -> Result<wasos_protocol::StagingId, wasos_protocol::CacheError> {
        self.inner
            .begin_stage(session, origin, expected_len, expected_hash)
    }

    fn write_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        id: wasos_protocol::StagingId,
        chunk: &[u8],
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner.write_stage(session, id, chunk)
    }

    fn commit_stage(
        &mut self,
        session: wasos_protocol::SessionId,
        id: wasos_protocol::StagingId,
    ) -> Result<wasos_protocol::ContentHash, wasos_protocol::CacheError> {
        self.inner.commit_stage(session, id)
    }

    fn put_verified(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: &wasos_protocol::VerifiedOrigin,
        expected_hash: wasos_protocol::ContentHash,
        data: Vec<u8>,
    ) -> Result<wasos_protocol::ContentHash, wasos_protocol::CacheError> {
        self.inner
            .put_verified(session, origin, expected_hash, data)
    }

    fn get(
        &self,
        caller_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> Result<Vec<u8>, wasos_protocol::CacheError> {
        self.inner.get(caller_origin, hash)
    }

    fn grant_cross_origin(
        &mut self,
        from_origin: &wasos_protocol::VerifiedOrigin,
        to_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> Result<(), wasos_protocol::CacheError> {
        self.inner.grant_cross_origin(from_origin, to_origin, hash)
    }

    fn revoke_cross_origin(
        &mut self,
        to_origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> bool {
        self.inner.revoke_cross_origin(to_origin, hash)
    }

    fn corrupt_for_test(
        &mut self,
        origin: &wasos_protocol::VerifiedOrigin,
        hash: wasos_protocol::ContentHash,
    ) -> bool {
        self.inner.corrupt_for_test(origin, hash)
    }

    fn stats(&self) -> crate::CacheStats {
        crate::CacheStats {
            entries: self.inner.entry_count(),
            total_bytes: self.inner.total_bytes(),
            staged: self.inner.staged_count(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(feature = "blocks")]
struct BlocksAdapter {
    inner: wasos_blocks::BlockReader,
}

#[cfg(feature = "blocks")]
impl crate::BlocksBackend for BlocksAdapter {
    fn read_block(
        &mut self,
        session: wasos_protocol::SessionId,
        url: &wasos_protocol::NetUrl,
        range: wasos_protocol::ByteRange,
        expected_hash: wasos_protocol::ContentHash,
        transport: &dyn wasos_protocol::RangeTransport,
    ) -> Result<Vec<u8>, wasos_protocol::BlockError> {
        self.inner
            .read_block(session, url, range, expected_hash, transport)
    }

    fn session_bytes(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_bytes(session)
    }

    fn total_bytes(&self) -> usize {
        self.inner.total_bytes()
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
