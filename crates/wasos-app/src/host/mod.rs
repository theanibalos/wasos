mod abi;
mod audio;
mod blocks;
mod browser;
mod cache;
mod data;
mod display;
mod fs;
mod gpu;
mod https;
mod input;
mod media;
mod nav;
mod net;
mod shell;
mod storage;
mod surface;
mod worker;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::Receiver;
use wasos_kernel::{Kernel, Port};
use wasos_protocol::{
    AbiEvent, AbiEventKind, Executor, NavGeneration, Provider, SessionId, VerifiedOrigin,
    WorkerError,
};

pub use abi::AbiStats;
pub use audio::AudioStats;
pub use blocks::{AsyncBlocksStats, BlocksStats};
pub use browser::LoadedLocalApp;
pub use cache::CacheStats;
pub use data::DataPlaneStats;
pub use display::DisplayStats;
pub use fs::FsStats;
pub use gpu::{GpuBudgetStats, GpuStats};
pub use https::HttpsStats;
#[allow(unused_imports)]
pub(crate) use https::{DownloadCancel, DownloadTask};
pub use input::InputStats;
pub use media::{
    AudioFramePoll, AudioQueueStats, AudioStreamInfo, DecodedAudioFrame, DecodedVideoFrame,
    MediaPlaybackSnapshot, MediaPlaybackStats, MediaStats, Mp4ProbeResult, VideoFramePoll,
    VideoStreamInfo,
};
pub use nav::NavStats;
pub use net::NetStats;
pub use shell::ChromeSnapshot;
pub use storage::StorageStats;
pub use surface::SurfaceStats;
pub use worker::Job;

#[allow(unused_imports)]
pub(crate) use abi::AbiBackend;
#[allow(unused_imports)]
pub(crate) use audio::AudioBackend;
#[allow(unused_imports)]
pub(crate) use blocks::BlocksBackend;
#[allow(unused_imports)]
pub(crate) use cache::CacheBackend;
#[allow(unused_imports)]
pub(crate) use data::DataBackend;
#[allow(unused_imports)]
pub(crate) use display::DisplayBackend;
#[allow(unused_imports)]
pub(crate) use fs::FsBackend;
#[allow(unused_imports)]
pub(crate) use gpu::GpuBackend;
#[allow(unused_imports)]
pub(crate) use https::HttpsBackend;
#[allow(unused_imports)]
pub(crate) use input::InputBackend;
#[allow(unused_imports)]
pub(crate) use media::MediaBackend;
#[allow(unused_imports)]
pub(crate) use nav::NavBackend;
#[allow(unused_imports)]
pub(crate) use net::NetBackend;
#[allow(unused_imports)]
pub(crate) use shell::ShellBackend;
#[allow(unused_imports)]
pub(crate) use storage::StorageBackend;
#[allow(unused_imports)]
pub(crate) use surface::SurfaceBackend;

pub(super) type Outcome = Result<i32, WorkerError>;
pub(super) type Launch = Box<dyn Fn() -> (Box<dyn Executor>, Box<dyn Provider>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InstanceNavBinding {
    pub(super) origin: VerifiedOrigin,
    pub(super) generation: NavGeneration,
}

#[derive(Default)]
pub(super) struct NavInstanceState {
    pub(super) provisional_sessions: BTreeSet<u64>,
    pub(super) bindings: BTreeMap<(u64, u64), InstanceNavBinding>,
}

impl NavInstanceState {
    pub(super) fn invalidate_nav(&mut self) {
        for binding in self.bindings.values_mut() {
            binding.generation = NavGeneration(0);
        }
    }

    pub(super) fn close_session(&mut self, session: SessionId) {
        self.provisional_sessions.remove(&session.0);
        self.bindings.retain(|(sid, _), _| *sid != session.0);
    }

    pub(super) fn clear_all(&mut self) {
        self.provisional_sessions.clear();
        self.bindings.clear();
    }
}

/// Activación de usuario (ratón o teclado) controlada por el padre, consumible una vez
/// por frame y sesión y compartida entre navegación, selector de archivos y portapapeles.
#[derive(Default)]
pub(crate) struct TurnActivation {
    armed_session: Option<SessionId>,
}

impl TurnActivation {
    pub(crate) fn arm(&mut self, session: SessionId, focused: bool, events: &[AbiEvent]) {
        let has_gesture = events
            .iter()
            .any(|ev| matches!(ev.kind, AbiEventKind::MouseDown | AbiEventKind::KeyDown));
        self.armed_session = (focused && has_gesture).then_some(session);
    }

    pub(crate) fn consume(&mut self, session: SessionId) -> bool {
        if self.armed_session == Some(session) {
            self.armed_session = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn clear(&mut self) {
        self.armed_session = None;
    }
}

#[derive(Default)]
pub struct Host {
    pub(crate) kernel: RefCell<Kernel>,
    pub(crate) worker: RefCell<Option<(u64, Launch)>>,
    shell: RefCell<Option<(u64, Box<dyn ShellBackend>)>>,
    data_plane: RefCell<Option<(u64, Box<dyn DataBackend>)>>,
    surface: RefCell<Option<(u64, Box<dyn SurfaceBackend>)>>,
    input: RefCell<Option<(u64, Box<dyn InputBackend>)>>,
    turn_activation: RefCell<TurnActivation>,
    fs: RefCell<Option<(u64, Box<dyn FsBackend>)>>,
    fs_picker: RefCell<fs::FsPickerState>,
    nav_instances: RefCell<NavInstanceState>,
    net: RefCell<Option<(u64, Box<dyn NetBackend>)>>,
    egress_modes: RefCell<BTreeMap<u64, wasos_protocol::EgressMode>>,
    pending_local_port_requests: RefCell<BTreeMap<u64, u16>>,
    https: RefCell<Option<(u64, Box<dyn HttpsBackend>)>>,
    nav: RefCell<Option<(u64, Box<dyn NavBackend>)>>,
    cache: RefCell<Option<(u64, Box<dyn CacheBackend>)>>,
    blocks: RefCell<Option<(u64, Box<dyn BlocksBackend>)>>,
    abi: RefCell<Option<(u64, Box<dyn AbiBackend>)>>,
    session_abi_limits: RefCell<BTreeMap<u64, wasos_protocol::AbiLimits>>,
    display: RefCell<Option<(u64, Box<dyn DisplayBackend>)>>,
    gpu: RefCell<Option<(u64, Box<dyn GpuBackend>)>>,
    audio: RefCell<Option<(u64, Box<dyn AudioBackend>)>>,
    storage: RefCell<Option<(u64, Box<dyn StorageBackend>)>>,
    ephemeral_storage: RefCell<BTreeMap<u64, BTreeMap<String, Vec<u8>>>>,
    media: RefCell<Option<(u64, Box<dyn MediaBackend>)>>,
    media_playback: RefCell<media::MediaPlaybackState>,
    sessions: RefCell<BTreeMap<u64, Active>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct Session<'a> {
    host: &'a Host,
    id: SessionId,
}

pub(super) struct Active {
    pub(super) port: Port,
    pub(super) control: Option<Box<dyn Provider>>,
    pub(super) replies: Option<Receiver<Outcome>>,
}

impl Host {
    pub fn provider_ids(&self) -> Vec<u64> {
        self.kernel.borrow().provider_ids().collect()
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.borrow().len()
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

    /// Cierra de forma idempotente todas las pestañas, sesiones, tareas en vuelo y proveedores.
    /// Usa `try_borrow_mut` para seguir siendo seguro durante `Drop`/unwind.
    pub fn shutdown(&self) {
        if let Ok(mut shell) = self.shell.try_borrow_mut()
            && let Some((_, backend)) = shell.as_mut()
        {
            let _ = backend.close_all();
        }
        let active_sessions: Vec<Active> = match self.sessions.try_borrow_mut() {
            Ok(mut sessions) => {
                let keys: Vec<u64> = sessions.keys().copied().collect();
                keys.into_iter()
                    .filter_map(|k| sessions.remove(&k))
                    .collect()
            }
            Err(_) => Vec::new(),
        };
        for active in active_sessions {
            self.close(active);
        }
        if let Ok(mut blocks) = self.blocks.try_borrow_mut()
            && let Some((_, backend)) = blocks.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut abi) = self.abi.try_borrow_mut()
            && let Some((_, backend)) = abi.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut limits) = self.session_abi_limits.try_borrow_mut() {
            limits.clear();
        }
        if let Ok(mut audio) = self.audio.try_borrow_mut()
            && let Some((_, backend)) = audio.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut storage) = self.storage.try_borrow_mut()
            && let Some((_, backend)) = storage.as_mut()
        {
            backend.clear_runtime();
        }
        if let Ok(mut eph) = self.ephemeral_storage.try_borrow_mut() {
            eph.clear();
        }
        self.clear_media_playbacks();
        if let Ok(mut media) = self.media.try_borrow_mut()
            && let Some((_, backend)) = media.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut gpu) = self.gpu.try_borrow_mut()
            && let Some((_, backend)) = gpu.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut surface) = self.surface.try_borrow_mut()
            && let Some((_, backend)) = surface.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut input) = self.input.try_borrow_mut()
            && let Some((_, backend)) = input.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut activation) = self.turn_activation.try_borrow_mut() {
            activation.clear();
        }
        if let Ok(mut nav_instances) = self.nav_instances.try_borrow_mut() {
            nav_instances.clear_all();
        }
        if let Ok(mut fs_picker) = self.fs_picker.try_borrow_mut() {
            fs_picker.clear_all();
        }
        if let Ok(mut fs) = self.fs.try_borrow_mut()
            && let Some((_, backend)) = fs.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut egress) = self.egress_modes.try_borrow_mut() {
            egress.clear();
        }
        if let Ok(mut pending_ports) = self.pending_local_port_requests.try_borrow_mut() {
            pending_ports.clear();
        }
        if let Ok(mut net) = self.net.try_borrow_mut()
            && let Some((_, backend)) = net.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut https) = self.https.try_borrow_mut()
            && let Some((_, backend)) = https.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut nav) = self.nav.try_borrow_mut()
            && let Some((_, backend)) = nav.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut cache) = self.cache.try_borrow_mut()
            && let Some((_, backend)) = cache.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut data_plane) = self.data_plane.try_borrow_mut()
            && let Some((_, backend)) = data_plane.as_mut()
        {
            backend.clear_all();
        }
    }

    pub(super) fn close(&self, mut active: Active) {
        let sid = active.port.id();
        if let Some((_, backend)) = self.abi.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Ok(mut limits) = self.session_abi_limits.try_borrow_mut() {
            limits.remove(&sid.0);
        }
        self.close_media_playbacks_for_session(sid);
        if let Some((_, backend)) = self.media.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.close_session(sid);
            backend.clear_session_limits(sid);
        }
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
        if let Ok(mut egress) = self.egress_modes.try_borrow_mut() {
            egress.remove(&sid.0);
        }
        if let Ok(mut pending_ports) = self.pending_local_port_requests.try_borrow_mut() {
            pending_ports.remove(&sid.0);
        }
        if let Some((_, backend)) = self.net.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Ok(mut nav_instances) = self.nav_instances.try_borrow_mut() {
            nav_instances.close_session(sid);
        }
        if let Ok(mut fs_picker) = self.fs_picker.try_borrow_mut() {
            fs_picker.close_session(sid);
        }
        if let Some((_, backend)) = self.fs.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Some((_, backend)) = self.input.borrow_mut().as_mut() {
            backend.close_session(sid);
        }
        if let Ok(mut activation) = self.turn_activation.try_borrow_mut() {
            activation.clear();
        }
        if let Ok(mut eph) = self.ephemeral_storage.try_borrow_mut() {
            eph.remove(&sid.0);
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
