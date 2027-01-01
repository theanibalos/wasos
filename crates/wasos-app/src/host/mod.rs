mod abi;
pub(crate) mod abi_cleanup;
mod audio;
mod blocks;
mod browser;
mod cache;
mod data;
mod diagnostics;
mod display;
mod fs;
mod gpu;
pub(crate) mod gpu_turn;
mod https;
mod input;
mod media;
mod nav;
mod net;
mod shell;
mod shutdown;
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
pub use blocks::{AsyncBlocksStats, BlocksStats, BoundBlockReader, ManifestResourceReader};
pub use browser::LoadedLocalApp;
pub use cache::CacheStats;
pub use data::DataPlaneStats;
pub use diagnostics::{ErrorClass, ProviderDiagnostic, ProviderHealth};
pub use display::DisplayStats;
pub use fs::FsStats;
pub use gpu::{GpuBudgetStats, GpuStats};
pub use https::HttpsStats;
#[allow(unused_imports)]
pub(crate) use https::{DownloadCancel, DownloadTask};
pub use input::InputStats;
pub use media::{
    AudioFramePoll, AudioQueueStats, AudioStreamInfo, DecodedAudioFrame, DecodedVideoFrame,
    FileMediaReader, MediaPlaybackSnapshot, MediaPlaybackStats, MediaRangeReader,
    MediaReaderCancel, MediaStats, MemoryMediaReader, Mp4ProbeResult, OpenedMediaTracks,
    OpenedStreamMeta, VideoFramePoll, VideoStreamInfo,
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
pub(crate) use https::{BoundRangeReadFn, HttpsBackend, RangeProbe};
#[allow(unused_imports)]
pub(crate) use input::InputBackend;
#[allow(unused_imports)]
pub(crate) use media::{MediaBackend, MediaImageJob, MediaStreamHandle};
#[allow(unused_imports)]
pub(crate) use nav::NavBackend;
#[allow(unused_imports)]
pub(crate) use net::{AuthorizedOriginResolver, NetBackend};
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
    ephemeral_storage: RefCell<storage::EphemeralStorage>,
    media: RefCell<Option<(u64, Box<dyn MediaBackend>)>>,
    media_playback: RefCell<media::MediaPlaybackState>,
    provider_health: RefCell<diagnostics::HealthRegistry>,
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

    pub fn shutdown(&self) {
        self.shutdown_uniform();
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
            eph.retain(|(session, _, _), _| *session != sid.0);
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
