mod wiring;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use wasos_kernel::{Kernel, Port};
use wasos_protocol::{
    AppRoute, BlockError, BufferError, BufferHandle, BufferRange, BufferRights, ByteRange,
    CacheError, ColorRgba, ContentHash, DnsResolver, DownloadResult, DrawCommand,
    DuplicateProvider, Executor, FileError, FileHandle, FileRights, FocusTarget, HistoryEntry,
    HttpsError, InputError, InputEvent, LeaseId, NavError, NavGeneration, NavMode, NetError,
    NetRequest, NetResponse, NetTransport, NetUrl, Provider, RangeTransport, Rect, SessionId,
    ShellError, StagingId, SurfaceError, SurfaceId, TabId, VerifiedOrigin, WorkerError,
};
pub use wiring::{boot, boot_with_worker, run_child};

type Outcome = Result<i32, WorkerError>;
type Launch = Box<dyn Fn() -> (Box<dyn Executor>, Box<dyn Provider>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeSnapshot {
    pub active_tab: Option<TabId>,
    pub origin: Option<VerifiedOrigin>,
    pub untrusted_title: String,
    pub bounds: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataPlaneStats {
    pub active_buffers: usize,
    pub active_leases: usize,
    pub total_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceStats {
    pub active_surfaces: usize,
    pub allocated_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStats {
    pub focus: FocusTarget,
    pub total_queued: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsStats {
    pub active_grants: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetStats {
    pub total_grants: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpsStats {
    pub trusted_cas: usize,
    pub total_ok: usize,
    pub total_rejected: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavStats {
    pub active_sessions: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: usize,
    pub total_bytes: usize,
    pub staged: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlocksStats {
    pub total_bytes: usize,
}

#[allow(dead_code)]
pub(crate) trait ShellBackend {
    fn open_tab(&mut self, session: SessionId, origin: VerifiedOrigin)
    -> Result<TabId, ShellError>;
    fn activate_tab(&mut self, id: TabId) -> Result<(), ShellError>;
    fn close_tab(&mut self, id: TabId) -> Option<SessionId>;
    fn close_all(&mut self) -> Vec<SessionId>;
    fn session_of(&self, id: TabId) -> Result<SessionId, ShellError>;
    fn active_id(&self) -> Option<TabId>;
    fn set_untrusted_title(&mut self, id: TabId, raw: &str) -> Result<(), ShellError>;
    fn request_surface(&self, id: TabId, requested: Rect) -> Result<Rect, ShellError>;
    fn indicator(&self) -> ChromeSnapshot;
}

#[allow(dead_code)]
pub(crate) trait DataBackend {
    fn allocate(
        &mut self,
        owner: SessionId,
        size: usize,
        rights: BufferRights,
    ) -> Result<BufferHandle, BufferError>;
    fn write(
        &mut self,
        caller: SessionId,
        handle: BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), BufferError>;
    fn read(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError>;
    fn seal(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError>;
    fn lease(
        &mut self,
        owner: SessionId,
        handle: BufferHandle,
        borrower: SessionId,
    ) -> Result<LeaseId, BufferError>;
    fn read_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError>;
    fn return_lease(&mut self, borrower: SessionId, lease: LeaseId) -> Result<(), BufferError>;
    fn free(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn stats(&self) -> DataPlaneStats;
    fn session_bytes(&self, owner: SessionId) -> usize;
}

#[allow(dead_code)]
pub(crate) trait SurfaceBackend {
    fn create(
        &mut self,
        owner: SessionId,
        width: u32,
        height: u32,
    ) -> Result<SurfaceId, SurfaceError>;
    fn is_initialized(&self, caller: SessionId, id: SurfaceId) -> Result<bool, SurfaceError>;
    fn frame_seq(&self, caller: SessionId, id: SurfaceId) -> Result<u64, SurfaceError>;
    fn present(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        commands: &[DrawCommand],
    ) -> Result<u64, SurfaceError>;
    fn resize(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), SurfaceError>;
    fn pixel(
        &self,
        caller: SessionId,
        id: SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<ColorRgba>, SurfaceError>;
    fn destroy(&mut self, caller: SessionId, id: SurfaceId) -> Result<(), SurfaceError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn stats(&self) -> SurfaceStats;
}

#[allow(dead_code)]
pub(crate) trait InputBackend {
    fn focus(&self) -> FocusTarget;
    fn total_queued(&self) -> usize;
    fn queued_for(&self, session: SessionId) -> usize;
    fn focus_session(&mut self, session: SessionId) -> Result<(), InputError>;
    fn clear_focus(&mut self);
    fn enter_host_dialog(&mut self);
    fn leave_host_dialog(&mut self, next: Option<SessionId>);
    fn dispatch(&mut self, event: InputEvent) -> Result<SessionId, InputError>;
    fn poll(&mut self, caller: SessionId) -> Result<Option<InputEvent>, InputError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(crate) trait FsBackend {
    fn grant_chosen(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError>;
    fn read(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError>;
    fn write(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn export(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn revoke(&mut self, handle: FileHandle) -> Result<(), FileError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn active_grants(&self) -> usize;
}

#[allow(dead_code)]
pub(crate) trait NetBackend {
    fn allow_destination(
        &mut self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError>;
    fn revoke_destination(&mut self, session: SessionId, host: &str, port: u16) -> bool;
    fn fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError>;
    fn grant_count(&self, session: SessionId) -> usize;
    fn total_grants(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(crate) trait HttpsBackend {
    fn add_trusted_ca_der(&mut self, der: Vec<u8>) -> Result<(), HttpsError>;
    fn download(
        &mut self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError>;
    fn stats(&self) -> HttpsStats;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(crate) trait NavBackend {
    fn host_navigate(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        route: AppRoute,
    ) -> Result<HistoryEntry, NavError>;
    fn app_route(
        &mut self,
        session: SessionId,
        caller_gen: NavGeneration,
        mode: NavMode,
        raw_route: &str,
    ) -> Result<HistoryEntry, NavError>;
    fn reload(&mut self, session: SessionId) -> Result<HistoryEntry, NavError>;
    fn back(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError>;
    fn forward(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError>;
    fn current(&self, session: SessionId) -> Option<HistoryEntry>;
    fn history_len(&self, session: SessionId) -> usize;
    fn validate_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) -> Result<(), NavError>;
    fn active_sessions(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(crate) trait CacheBackend {
    fn begin_stage(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_len: usize,
        expected_hash: ContentHash,
    ) -> Result<StagingId, CacheError>;
    fn write_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
        chunk: &[u8],
    ) -> Result<(), CacheError>;
    fn commit_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
    ) -> Result<ContentHash, CacheError>;
    fn put_verified(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError>;
    fn get(&self, caller_origin: &VerifiedOrigin, hash: ContentHash)
    -> Result<Vec<u8>, CacheError>;
    fn grant_cross_origin(
        &mut self,
        from_origin: &VerifiedOrigin,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<(), CacheError>;
    fn revoke_cross_origin(&mut self, to_origin: &VerifiedOrigin, hash: ContentHash) -> bool;
    fn corrupt_for_test(&mut self, origin: &VerifiedOrigin, hash: ContentHash) -> bool;
    fn stats(&self) -> CacheStats;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[allow(dead_code)]
pub(crate) trait BlocksBackend {
    fn read_block(
        &mut self,
        session: SessionId,
        url: &NetUrl,
        range: ByteRange,
        expected_hash: ContentHash,
        transport: &dyn RangeTransport,
    ) -> Result<Vec<u8>, BlockError>;
    fn session_bytes(&self, session: SessionId) -> usize;
    fn total_bytes(&self) -> usize;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

#[derive(Default)]
pub struct Host {
    kernel: RefCell<Kernel>,
    worker: RefCell<Option<(u64, Launch)>>,
    shell: RefCell<Option<(u64, Box<dyn ShellBackend>)>>,
    data_plane: RefCell<Option<(u64, Box<dyn DataBackend>)>>,
    surface: RefCell<Option<(u64, Box<dyn SurfaceBackend>)>>,
    input: RefCell<Option<(u64, Box<dyn InputBackend>)>>,
    fs: RefCell<Option<(u64, Box<dyn FsBackend>)>>,
    net: RefCell<Option<(u64, Box<dyn NetBackend>)>>,
    https: RefCell<Option<(u64, Box<dyn HttpsBackend>)>>,
    nav: RefCell<Option<(u64, Box<dyn NavBackend>)>>,
    cache: RefCell<Option<(u64, Box<dyn CacheBackend>)>>,
    blocks: RefCell<Option<(u64, Box<dyn BlocksBackend>)>>,
    sessions: RefCell<BTreeMap<u64, Active>>,
}

pub struct Session<'a> {
    host: &'a Host,
    id: SessionId,
}

struct Active {
    port: Port,
    control: Option<Box<dyn Provider>>,
    replies: Option<Receiver<Outcome>>,
}

pub struct Job {
    executor: Box<dyn Executor>,
    reply: SyncSender<Outcome>,
}

impl Host {
    pub fn provider_ids(&self) -> Vec<u64> {
        self.kernel.borrow().provider_ids().collect()
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.borrow().len()
    }

    #[allow(dead_code)]
    pub(crate) fn install_shell_backend(
        &self,
        backend: Box<dyn ShellBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.shell.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.shell.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_data_backend(
        &self,
        backend: Box<dyn DataBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.data_plane.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.data_plane.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_surface_backend(
        &self,
        backend: Box<dyn SurfaceBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.surface.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.surface.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_input_backend(
        &self,
        backend: Box<dyn InputBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.input.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.input.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_fs_backend(
        &self,
        backend: Box<dyn FsBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.fs.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.fs.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_net_backend(
        &self,
        backend: Box<dyn NetBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.net.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.net.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_https_backend(
        &self,
        backend: Box<dyn HttpsBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.https.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.https.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_nav_backend(
        &self,
        backend: Box<dyn NavBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.nav.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.nav.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_cache_backend(
        &self,
        backend: Box<dyn CacheBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.cache.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.cache.replace(Some((id, backend)));
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn install_blocks_backend(
        &self,
        backend: Box<dyn BlocksBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.blocks.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.blocks.replace(Some((id, backend)));
        Ok(())
    }

    pub fn open_session(&self) -> Option<Session<'_>> {
        let port = self.kernel.borrow_mut().open_session()?;
        let id = port.id();
        self.sessions.borrow_mut().insert(
            id.0,
            Active {
                port,
                control: None,
                replies: None,
            },
        );
        Some(Session { host: self, id })
    }

    pub fn open(&self) -> Result<(Session<'_>, Job), WorkerError> {
        let worker = self.worker.borrow();
        let (_, launch) = worker.as_ref().ok_or(WorkerError::Unavailable)?;
        let port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(WorkerError::Unavailable)?;
        let (executor, control) = launch();
        let (reply, replies) = mpsc::sync_channel(1);
        let id = port.id();
        self.sessions.borrow_mut().insert(
            id.0,
            Active {
                port,
                control: Some(control),
                replies: Some(replies),
            },
        );
        Ok((Session { host: self, id }, Job { executor, reply }))
    }

    pub fn open_tab(&self, origin: VerifiedOrigin) -> Result<TabId, ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let mut port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(ShellError::Unavailable)?;
        let id = port.id();
        match backend.open_tab(id, origin) {
            Ok(tab_id) => {
                self.sessions.borrow_mut().insert(
                    id.0,
                    Active {
                        port,
                        control: None,
                        replies: None,
                    },
                );
                drop(shell);
                self.sync_input_focus(Some(id));
                Ok(tab_id)
            }
            Err(err) => {
                self.kernel.borrow_mut().close_session(&mut port);
                Err(err)
            }
        }
    }

    pub fn open_tab_job(&self, origin: VerifiedOrigin) -> Result<(TabId, Job), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let worker = self.worker.borrow();
        let (_, launch) = worker.as_ref().ok_or(ShellError::Unavailable)?;
        let mut port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(ShellError::Unavailable)?;
        let (executor, mut control) = launch();
        let (reply, replies) = mpsc::sync_channel(1);
        let id = port.id();
        match backend.open_tab(id, origin) {
            Ok(tab_id) => {
                self.sessions.borrow_mut().insert(
                    id.0,
                    Active {
                        port,
                        control: Some(control),
                        replies: Some(replies),
                    },
                );
                drop(shell);
                self.sync_input_focus(Some(id));
                Ok((tab_id, Job { executor, reply }))
            }
            Err(err) => {
                self.kernel.borrow_mut().close_session(&mut port);
                control.stop();
                Err(err)
            }
        }
    }

    pub fn take_tab_result(&self, id: TabId) -> Result<Option<Outcome>, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        let sid = backend.session_of(id)?;
        let sessions = self.sessions.borrow();
        let Some(active) = sessions.get(&sid.0) else {
            return Ok(None);
        };
        Ok(active.replies.as_ref().and_then(|rx| rx.try_recv().ok()))
    }

    pub fn activate_tab(&self, id: TabId) -> Result<(), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        backend.activate_tab(id)?;
        let sid = backend.session_of(id)?;
        drop(shell);
        self.sync_input_focus(Some(sid));
        Ok(())
    }

    pub fn close_tab(&self, id: TabId) -> Result<bool, ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let Some(sid) = backend.close_tab(id) else {
            return Ok(false);
        };
        drop(shell);
        if let Some(active) = self.sessions.borrow_mut().remove(&sid.0) {
            self.close(active);
        }
        let next_sid = self
            .shell
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.active_id().and_then(|next| b.session_of(next).ok()));
        self.sync_input_focus(next_sid);
        Ok(true)
    }

    pub fn active_tab_id(&self) -> Result<Option<TabId>, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        Ok(backend.active_id())
    }

    pub fn chrome_indicator(&self) -> Result<ChromeSnapshot, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        Ok(backend.indicator())
    }

    pub fn set_tab_title(&self, id: TabId, raw: &str) -> Result<(), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        backend.set_untrusted_title(id, raw)
    }

    pub fn request_tab_surface(&self, id: TabId, requested: Rect) -> Result<Rect, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        backend.request_surface(id, requested)
    }

    pub fn tab_session(&self, id: TabId) -> Result<SessionId, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        backend.session_of(id)
    }

    pub fn data_plane_stats(&self) -> Result<DataPlaneStats, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn session_buffer_bytes(&self, owner: SessionId) -> Result<usize, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        Ok(backend.session_bytes(owner))
    }

    pub fn allocate_buffer(
        &self,
        owner: SessionId,
        size: usize,
        rights: BufferRights,
    ) -> Result<BufferHandle, BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(BufferError::WrongOwner);
        }
        backend.allocate(owner, size, rights)
    }

    pub fn write_buffer(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.write(caller, handle, offset, src)
    }

    pub fn read_buffer(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        backend.read(caller, handle, range)
    }

    pub fn seal_buffer(&self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.seal(caller, handle)
    }

    pub fn lease_buffer(
        &self,
        owner: SessionId,
        handle: BufferHandle,
        borrower: SessionId,
    ) -> Result<LeaseId, BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        let sessions = self.sessions.borrow();
        if !sessions.contains_key(&owner.0) || !sessions.contains_key(&borrower.0) {
            return Err(BufferError::WrongOwner);
        }
        backend.lease(owner, handle, borrower)
    }

    pub fn read_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        backend.read_lease(borrower, lease, range)
    }

    pub fn return_lease(&self, borrower: SessionId, lease: LeaseId) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.return_lease(borrower, lease)
    }

    pub fn free_buffer(&self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.free(caller, handle)
    }

    pub fn surface_stats(&self) -> Result<SurfaceStats, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn create_surface(
        &self,
        owner: SessionId,
        width: u32,
        height: u32,
    ) -> Result<SurfaceId, SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(SurfaceError::WrongOwner);
        }
        backend.create(owner, width, height)
    }

    pub fn create_tab_surface(&self, tab: TabId, bounds: Rect) -> Result<SurfaceId, SurfaceError> {
        if self.surface.borrow().is_none() {
            return Err(SurfaceError::Unavailable);
        }
        let sid = {
            let shell = self.shell.borrow();
            let (_, backend) = shell.as_ref().ok_or(SurfaceError::Unavailable)?;
            let map_err = |err: ShellError| match err {
                ShellError::ChromeOverlap => SurfaceError::ChromeOverlap,
                ShellError::InvalidGeometry => SurfaceError::InvalidDimensions,
                ShellError::TabNotFound | ShellError::TabClosed => SurfaceError::SurfaceNotFound,
                ShellError::Unavailable
                | ShellError::TabLimitReached
                | ShellError::InvalidOrigin => SurfaceError::Unavailable,
            };
            backend.request_surface(tab, bounds).map_err(map_err)?;
            backend.session_of(tab).map_err(map_err)?
        };
        self.create_surface(sid, bounds.width, bounds.height)
    }

    pub fn surface_initialized(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<bool, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.is_initialized(caller, id)
    }

    pub fn surface_frame_seq(&self, caller: SessionId, id: SurfaceId) -> Result<u64, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.frame_seq(caller, id)
    }

    pub fn present_surface(
        &self,
        caller: SessionId,
        id: SurfaceId,
        commands: &[DrawCommand],
    ) -> Result<u64, SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.present(caller, id, commands)
    }

    pub fn resize_surface(
        &self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.resize(caller, id, width, height)
    }

    pub fn surface_pixel(
        &self,
        caller: SessionId,
        id: SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<ColorRgba>, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.pixel(caller, id, x, y)
    }

    pub fn destroy_surface(&self, caller: SessionId, id: SurfaceId) -> Result<(), SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.destroy(caller, id)
    }

    fn sync_input_focus(&self, next: Option<SessionId>) {
        if let Some((_, backend)) = self.input.borrow_mut().as_mut()
            && backend.focus() != FocusTarget::HostDialog
        {
            match next {
                Some(sid) => {
                    let _ = backend.focus_session(sid);
                }
                None => backend.clear_focus(),
            }
        }
    }

    pub fn input_stats(&self) -> Result<InputStats, InputError> {
        let input = self.input.borrow();
        let (_, backend) = input.as_ref().ok_or(InputError::Unavailable)?;
        Ok(InputStats {
            focus: backend.focus(),
            total_queued: backend.total_queued(),
        })
    }

    pub fn input_queued_for(&self, session: SessionId) -> Result<usize, InputError> {
        let input = self.input.borrow();
        let (_, backend) = input.as_ref().ok_or(InputError::Unavailable)?;
        Ok(backend.queued_for(session))
    }

    pub fn focus_session(&self, session: SessionId) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(InputError::NotFocused);
        }
        backend.focus_session(session)
    }

    pub fn clear_input_focus(&self) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.clear_focus();
        Ok(())
    }

    pub fn enter_host_dialog(&self) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.enter_host_dialog();
        Ok(())
    }

    pub fn leave_host_dialog(&self) -> Result<(), InputError> {
        let next_sid = self
            .shell
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.active_id().and_then(|id| b.session_of(id).ok()));
        self.leave_host_dialog_to(next_sid)
    }

    pub fn leave_host_dialog_to(&self, next: Option<SessionId>) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.leave_host_dialog(next);
        Ok(())
    }

    pub fn dispatch_input(&self, event: InputEvent) -> Result<SessionId, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.dispatch(event)
    }

    pub fn poll_input(&self, caller: SessionId) -> Result<Option<InputEvent>, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.poll(caller)
    }

    pub fn poll_tab_input(&self, tab: TabId) -> Result<Option<InputEvent>, InputError> {
        if self.input.borrow().is_none() {
            return Err(InputError::Unavailable);
        }
        let sid = {
            let shell = self.shell.borrow();
            let (_, backend) = shell.as_ref().ok_or(InputError::Unavailable)?;
            backend.session_of(tab).map_err(|err| match err {
                ShellError::TabNotFound | ShellError::TabClosed => InputError::NotFocused,
                _ => InputError::Unavailable,
            })?
        };
        self.poll_input(sid)
    }

    pub fn fs_stats(&self) -> Result<FsStats, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        Ok(FsStats {
            active_grants: backend.active_grants(),
        })
    }

    pub fn grant_file(
        &self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        backend.grant_chosen(owner, root, rel_path, rights)
    }

    pub fn read_file(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        backend.read(caller, handle)
    }

    pub fn write_file(
        &self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.write(caller, handle, data)
    }

    pub fn export_file(
        &self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.export(caller, handle, data)
    }

    pub fn revoke_file(&self, handle: FileHandle) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.revoke(handle)
    }

    pub fn net_stats(&self) -> Result<NetStats, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        Ok(NetStats {
            total_grants: backend.total_grants(),
        })
    }

    pub fn net_grant_count(&self, session: SessionId) -> Result<usize, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        Ok(backend.grant_count(session))
    }

    pub fn allow_net_destination(
        &self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(NetError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(NetError::UnauthorizedDestination);
        }
        backend.allow_destination(session, host, port)
    }

    pub fn revoke_net_destination(
        &self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<bool, NetError> {
        let mut net = self.net.borrow_mut();
        let (_, backend) = net.as_mut().ok_or(NetError::Unavailable)?;
        Ok(backend.revoke_destination(session, host, port))
    }

    pub fn net_fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError> {
        let net = self.net.borrow();
        let (_, backend) = net.as_ref().ok_or(NetError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(NetError::UnauthorizedDestination);
        }
        backend.fetch(session, req, resolver, transport)
    }

    pub fn https_stats(&self) -> Result<HttpsStats, HttpsError> {
        let https = self.https.borrow();
        let (_, backend) = https.as_ref().ok_or(HttpsError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn add_https_trusted_ca(&self, der: Vec<u8>) -> Result<(), HttpsError> {
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        backend.add_trusted_ca_der(der)
    }

    pub fn https_download(
        &self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
    ) -> Result<DownloadResult, HttpsError> {
        let mut https = self.https.borrow_mut();
        let (_, backend) = https.as_mut().ok_or(HttpsError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(HttpsError::Unavailable);
        }
        backend.download(session, addr, url)
    }

    pub fn nav_stats(&self) -> Result<NavStats, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(NavStats {
            active_sessions: backend.active_sessions(),
        })
    }

    pub fn host_navigate(
        &self,
        session: SessionId,
        origin: VerifiedOrigin,
        route: AppRoute,
    ) -> Result<HistoryEntry, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(NavError::SessionNotFound);
        }
        backend.host_navigate(session, origin, route)
    }

    pub fn app_route(
        &self,
        session: SessionId,
        caller_gen: NavGeneration,
        mode: NavMode,
        raw_route: &str,
    ) -> Result<HistoryEntry, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        backend.app_route(session, caller_gen, mode, raw_route)
    }

    pub fn nav_reload(&self, session: SessionId) -> Result<HistoryEntry, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        backend.reload(session)
    }

    pub fn nav_back(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        backend.back(session)
    }

    pub fn nav_forward(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let mut nav = self.nav.borrow_mut();
        let (_, backend) = nav.as_mut().ok_or(NavError::Unavailable)?;
        backend.forward(session)
    }

    pub fn nav_current(&self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(backend.current(session))
    }

    pub fn nav_history_len(&self, session: SessionId) -> Result<usize, NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        Ok(backend.history_len(session))
    }

    pub fn nav_validate_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) -> Result<(), NavError> {
        let nav = self.nav.borrow();
        let (_, backend) = nav.as_ref().ok_or(NavError::Unavailable)?;
        backend.validate_generation(session, generation)
    }

    pub fn cache_stats(&self) -> Result<CacheStats, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn cache_begin_stage(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_len: usize,
        expected_hash: ContentHash,
    ) -> Result<StagingId, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(CacheError::NotFound);
        }
        backend.begin_stage(session, origin, expected_len, expected_hash)
    }

    pub fn cache_write_stage(
        &self,
        session: SessionId,
        id: StagingId,
        chunk: &[u8],
    ) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.write_stage(session, id, chunk)
    }

    pub fn cache_commit_stage(
        &self,
        session: SessionId,
        id: StagingId,
    ) -> Result<ContentHash, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.commit_stage(session, id)
    }

    pub fn cache_put_verified(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(CacheError::NotFound);
        }
        backend.put_verified(session, origin, expected_hash, data)
    }

    pub fn cache_get(
        &self,
        caller_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<Vec<u8>, CacheError> {
        let cache = self.cache.borrow();
        let (_, backend) = cache.as_ref().ok_or(CacheError::Unavailable)?;
        backend.get(caller_origin, hash)
    }

    pub fn cache_grant_cross_origin(
        &self,
        from_origin: &VerifiedOrigin,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<(), CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        backend.grant_cross_origin(from_origin, to_origin, hash)
    }

    pub fn cache_revoke_cross_origin(
        &self,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<bool, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        Ok(backend.revoke_cross_origin(to_origin, hash))
    }

    pub fn cache_corrupt_for_test(
        &self,
        origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<bool, CacheError> {
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache.as_mut().ok_or(CacheError::Unavailable)?;
        Ok(backend.corrupt_for_test(origin, hash))
    }

    pub fn blocks_stats(&self) -> Result<BlocksStats, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(BlocksStats {
            total_bytes: backend.total_bytes(),
        })
    }

    pub fn blocks_session_bytes(&self, session: SessionId) -> Result<usize, BlockError> {
        let blocks = self.blocks.borrow();
        let (_, backend) = blocks.as_ref().ok_or(BlockError::Unavailable)?;
        Ok(backend.session_bytes(session))
    }

    pub fn read_block(
        &self,
        session: SessionId,
        url: &NetUrl,
        range: ByteRange,
        expected_hash: ContentHash,
        transport: &dyn RangeTransport,
    ) -> Result<Vec<u8>, BlockError> {
        let mut blocks = self.blocks.borrow_mut();
        let (_, backend) = blocks.as_mut().ok_or(BlockError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        backend.read_block(session, url, range, expected_hash, transport)
    }

    fn close(&self, mut active: Active) {
        let sid = active.port.id();
        if let Some((_, backend)) = self.blocks.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.cache.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.nav.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.https.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.fs.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.input.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.surface.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.data_plane.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        self.kernel.borrow_mut().close_session(&mut active.port);
        drop(active.replies);
        if let Some(mut control) = active.control.take() {
            control.stop();
        }
    }

    pub fn remove_worker(&self) -> bool {
        let Some((id, _)) = self.worker.take() else {
            return false;
        };
        let sessions = self.sessions.take();
        let removed = self.kernel.borrow_mut().unregister(id);
        let mut kept = BTreeMap::new();
        for (sid, active) in sessions {
            if active.control.is_some() {
                self.close(active);
            } else {
                kept.insert(sid, active);
            }
        }
        self.sessions.replace(kept);
        removed
    }

    pub fn remove_shell(&self) -> bool {
        let Some((id, mut backend)) = self.shell.take() else {
            return false;
        };
        let session_ids = backend.close_all();
        let removed = self.kernel.borrow_mut().unregister(id);
        for sid in session_ids {
            if let Some(active) = self.sessions.borrow_mut().remove(&sid.0) {
                self.close(active);
            }
        }
        removed
    }

    pub fn remove_data_plane(&self) -> bool {
        let Some((id, mut backend)) = self.data_plane.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_surface(&self) -> bool {
        let Some((id, mut backend)) = self.surface.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_input(&self) -> bool {
        let Some((id, mut backend)) = self.input.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_fs(&self) -> bool {
        let Some((id, mut backend)) = self.fs.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_net(&self) -> bool {
        let Some((id, mut backend)) = self.net.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_https(&self) -> bool {
        let Some((id, mut backend)) = self.https.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_nav(&self) -> bool {
        let Some((id, mut backend)) = self.nav.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_cache(&self) -> bool {
        let Some((id, mut backend)) = self.cache.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    pub fn remove_blocks(&self) -> bool {
        let Some((id, mut backend)) = self.blocks.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }

    /// Exclusivo para fixtures de laboratorio elegidos por el host.
    pub fn execute(&self, bytes: &[u8]) -> Outcome {
        let (session, job) = self.open()?;
        job.run(bytes);
        session.take_result().ok_or(WorkerError::ExecutionFailed)?
    }
}

impl Job {
    /// Consume el único emisor. Una sesión cerrada descarta el resultado.
    pub fn run(self, bytes: &[u8]) -> bool {
        let result = self.executor.execute(bytes);
        self.reply.try_send(result).is_ok()
    }
}

impl Session<'_> {
    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn take_result(&self) -> Option<Outcome> {
        self.host
            .sessions
            .borrow()
            .get(&self.id.0)?
            .replies
            .as_ref()?
            .try_recv()
            .ok()
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let active = self.host.sessions.borrow_mut().remove(&self.id.0);
        if let Some(active) = active {
            self.host.close(active);
        }
    }
}
