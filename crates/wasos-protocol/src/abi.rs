use crate::blocks::{BlockError, ByteRange, ReadPoll, ReadRequestId, ResourceId};
use crate::input::{GamepadEvent, ImeEvent, InputEvent, KeyAction, PointerAction};
use crate::kernel::SessionId;
use crate::nav::{AppRoute, NavMode};
use crate::net::NetUrl;
use crate::shell::{TabId, VerifiedOrigin, is_disallowed_format_or_control};

pub const ABI_MODULE: &str = "wasos_v1";
pub const WASI_LITE_MODULE: &str = "wasi_snapshot_preview1";
pub const ABI_DEFAULT_WASI_LITE: bool = false;
pub const ABI_MAX_RANDOM_BYTES: usize = 64 * 1024;
pub const WASI_LITE_MAX_RANDOM_BYTES: usize = ABI_MAX_RANDOM_BYTES;
pub const WASI_LITE_MAX_IOVS: usize = 16;
pub const WASI_ERRNO_SUCCESS: u16 = 0;
pub const WASI_ERRNO_BADF: u16 = 8;
pub const WASI_ERRNO_FAULT: u16 = 21;
pub const WASI_ERRNO_INVAL: u16 = 28;
pub const WASI_ERRNO_IO: u16 = 29;
pub const WASI_ERRNO_NOSYS: u16 = 52;
pub const WASI_CLOCK_REALTIME: u32 = 0;
pub const WASI_CLOCK_MONOTONIC: u32 = 1;
pub const WASI_STDOUT_FD: u32 = 1;
pub const WASI_STDERR_FD: u32 = 2;
/// Export opcional () -> () que solo se inspecciona, nunca se ejecuta.
pub const ABI_ON_DEMAND: &str = "wasos_on_demand";
pub const ABI_EVENT_BYTES: usize = 16;
pub const ABI_RESOURCE_INFO_BYTES: usize = 16;
pub const ABI_MAX_LOG_BYTES: usize = 256;
pub const ABI_MAX_NAV_BYTES: usize = 512;
const ABI_MAX_SURFACE_BYTES: usize = 64 * 1024 * 1024;
pub const ABI_MIN_MEMORY_BYTES: usize = 65536;
pub const ABI_DEFAULT_MAX_INSTANCES: usize = 32;
pub const ABI_DEFAULT_MEMORY_BYTES: usize = 64 * 1024 * 1024;
pub const ABI_HEAVY_MEMORY_BYTES: usize = 256 * 1024 * 1024;
pub const ABI_MAX_MEMORY_BYTES: usize = 1024 * 1024 * 1024;
pub const ABI_DEFAULT_MODULE_BYTES: usize = 8 * 1024 * 1024;
pub const ABI_MAX_MODULE_BYTES: usize = 32 * 1024 * 1024;
pub const ABI_DEFAULT_GLOBAL_RAM_BUDGET_BYTES: usize = 512 * 1024 * 1024;
pub const ABI_DEFAULT_GLOBAL_VRAM_BUDGET_BYTES: usize = 256 * 1024 * 1024;
pub const ABI_MAX_AOT_ARTIFACT_BYTES: usize = 128 * 1024 * 1024;
pub const ABI_DEFAULT_AOT_CACHE_MAX_ENTRIES: usize = 64;
pub const ABI_DEFAULT_AOT_CACHE_MAX_ENTRY_BYTES: usize = ABI_MAX_AOT_ARTIFACT_BYTES;
pub const ABI_DEFAULT_AOT_CACHE_MAX_TOTAL_BYTES: usize = 512 * 1024 * 1024;
pub const ABI_MAX_FUEL_PER_INIT: u64 = 1_000_000_000;
pub const ABI_MAX_FUEL_PER_FRAME: u64 = 1_000_000_000;
pub const ABI_DEFAULT_INIT_MS: u32 = 1_000;
pub const ABI_DEFAULT_FRAME_MS: u32 = 250;
pub const ABI_MAX_INIT_MS: u32 = 10_000;
pub const ABI_MAX_FRAME_MS: u32 = 5_000;
pub const ABI_DEFAULT_GUEST_THREADS: u32 = 0;
pub const ABI_HEAVY_GUEST_THREADS: u32 = 4;
pub const ABI_MAX_GUEST_THREADS: u32 = 8;
pub const ABI_THREAD_ENTRY_EXPORT: &str = "wasos_thread_entry";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AbiInstanceId(pub u64);

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbiEventKind {
    KeyDown = 1,
    KeyUp = 2,
    MouseMove = 3,
    MouseDown = 4,
    MouseUp = 5,
    Text = 6,
    Wheel = 7,
    Resize = 8,
    ImePreedit = 9,
    ImeCancel = 10,
    GamepadButton = 11,
    GamepadAxis = 12,
    MouseDelta = 13,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiEvent {
    pub kind: AbiEventKind,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

impl AbiEvent {
    pub const fn encode(self) -> [u8; ABI_EVENT_BYTES] {
        let k = (self.kind as u32).to_le_bytes();
        let a = self.a.to_le_bytes();
        let b = self.b.to_le_bytes();
        let c = self.c.to_le_bytes();
        [
            k[0], k[1], k[2], k[3], a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1],
            c[2], c[3],
        ]
    }

    pub const fn decode(bytes: &[u8; ABI_EVENT_BYTES]) -> Result<Self, AbiError> {
        let kind_raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let kind = match kind_raw {
            1 => AbiEventKind::KeyDown,
            2 => AbiEventKind::KeyUp,
            3 => AbiEventKind::MouseMove,
            4 => AbiEventKind::MouseDown,
            5 => AbiEventKind::MouseUp,
            6 => AbiEventKind::Text,
            7 => AbiEventKind::Wheel,
            8 => AbiEventKind::Resize,
            9 => AbiEventKind::ImePreedit,
            10 => AbiEventKind::ImeCancel,
            11 => AbiEventKind::GamepadButton,
            12 => AbiEventKind::GamepadAxis,
            13 => AbiEventKind::MouseDelta,
            _ => return Err(AbiError::InvalidEvent),
        };
        let a = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let b = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let c = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        Ok(Self { kind, a, b, c })
    }

    pub fn from_input_event(event: &InputEvent) -> Vec<Self> {
        match event {
            InputEvent::Key {
                code,
                action,
                scancode,
                mods,
            } => vec![Self {
                kind: match action {
                    KeyAction::Down => AbiEventKind::KeyDown,
                    KeyAction::Up => AbiEventKind::KeyUp,
                },
                a: *code,
                b: *scancode,
                c: *mods,
            }],
            InputEvent::Pointer {
                x,
                y,
                action,
                button,
            } => vec![Self {
                kind: match action {
                    PointerAction::Move => AbiEventKind::MouseMove,
                    PointerAction::Down => AbiEventKind::MouseDown,
                    PointerAction::Up => AbiEventKind::MouseUp,
                },
                a: *x,
                b: *y,
                c: match action {
                    PointerAction::Move => 0,
                    PointerAction::Down | PointerAction::Up => *button as u32,
                },
            }],
            InputEvent::PointerDelta { dx, dy } => vec![Self {
                kind: AbiEventKind::MouseDelta,
                a: *dx as u32,
                b: *dy as u32,
                c: 0,
            }],
            InputEvent::Text(text) => text
                .chars()
                .map(|ch| Self {
                    kind: AbiEventKind::Text,
                    a: 0,
                    b: 0,
                    c: ch as u32,
                })
                .collect(),
            InputEvent::Ime(ImeEvent::Preedit { text, cursor_bytes }) => {
                if text.is_empty() {
                    vec![Self {
                        kind: AbiEventKind::ImePreedit,
                        a: 0,
                        b: 0,
                        c: 0,
                    }]
                } else {
                    let cursor = *cursor_bytes as u32;
                    text.chars()
                        .enumerate()
                        .map(|(idx, ch)| Self {
                            kind: AbiEventKind::ImePreedit,
                            a: cursor,
                            b: idx as u32,
                            c: ch as u32,
                        })
                        .collect()
                }
            }
            InputEvent::Ime(ImeEvent::Commit(text)) => text
                .chars()
                .map(|ch| Self {
                    kind: AbiEventKind::Text,
                    a: 0,
                    b: 0,
                    c: ch as u32,
                })
                .collect(),
            InputEvent::Ime(ImeEvent::Cancel) => vec![Self {
                kind: AbiEventKind::ImeCancel,
                a: 0,
                b: 0,
                c: 0,
            }],
            InputEvent::Wheel { dy } => vec![Self {
                kind: AbiEventKind::Wheel,
                a: *dy as u32,
                b: 0,
                c: 0,
            }],
            InputEvent::Gamepad(GamepadEvent::Button {
                pad,
                button,
                pressed,
            }) => vec![Self {
                kind: AbiEventKind::GamepadButton,
                a: *pad as u32,
                b: *button as u32,
                c: u32::from(*pressed),
            }],
            InputEvent::Gamepad(GamepadEvent::Axis { pad, axis, value }) => vec![Self {
                kind: AbiEventKind::GamepadAxis,
                a: *pad as u32,
                b: *axis as u32,
                c: (*value as i32) as u32,
            }],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbiError {
    InvalidLimits,
    InvalidEvent,
    InvalidModule,
    ForbiddenImport,
    MissingExport,
    MemoryOutOfBounds,
    OutOfFuel,
    Timeout,
    InvalidSurfaceDimensions,
    InvalidLog,
    InvalidNavTarget,
    UserActivationRequired,
    InstanceLimitExceeded,
    InstanceNotFound,
    WrongOwner,
    ExecutionFailed,
    Exited(i32),
    Unavailable,
}

impl AbiError {
    /// Diagnóstico legible en español del límite o fallo ABI alcanzado.
    pub fn diagnostic_es(&self, limits: &AbiLimits) -> String {
        let mem_mib = limits.max_memory_bytes / (1024 * 1024);
        let mod_mib = limits.max_module_bytes / (1024 * 1024);
        match self {
            AbiError::InvalidModule => {
                format!("modulo invalido o supera cuota .wasm ({mod_mib} MiB)")
            }
            AbiError::MemoryOutOfBounds => {
                format!("acceso fuera de memoria lineal (cuota {mem_mib} MiB)")
            }
            AbiError::OutOfFuel => {
                format!("limite de fuel excedido (frame {} ms)", limits.max_frame_ms)
            }
            AbiError::Timeout => format!(
                "tiempo excedido (init {} ms / frame {} ms)",
                limits.max_init_ms, limits.max_frame_ms
            ),
            AbiError::InstanceLimitExceeded => {
                format!(
                    "cuota global de pestanas/memoria alcanzada (max {} instancias)",
                    limits.max_instances
                )
            }
            AbiError::ExecutionFailed => {
                format!("fallo de ejecucion o cuota RAM ({mem_mib} MiB)")
            }
            AbiError::Exited(code) => format!("la aplicacion solicito salir (codigo {code})"),
            AbiError::InvalidSurfaceDimensions => format!(
                "superficie invalida (max {}x{})",
                limits.max_surface_width, limits.max_surface_height
            ),
            other => format!("{other:?}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbiNavRequest {
    SameOrigin { route: AppRoute, mode: NavMode },
    CrossOrigin { url: NetUrl },
}

impl AbiNavRequest {
    pub fn parse(raw: &str, mode: NavMode) -> Result<Self, AbiError> {
        if raw.is_empty()
            || raw.len() > ABI_MAX_NAV_BYTES
            || raw
                .chars()
                .any(|c| c.is_control() || is_disallowed_format_or_control(c))
        {
            return Err(AbiError::InvalidNavTarget);
        }
        if raw.starts_with('/') {
            let route = AppRoute::parse(raw).map_err(|_| AbiError::InvalidNavTarget)?;
            return Ok(Self::SameOrigin { route, mode });
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            let url = NetUrl::parse_https_or_loopback_http(raw)
                .map_err(|_| AbiError::InvalidNavTarget)?;
            let _ =
                AppRoute::parse(url.path_and_query()).map_err(|_| AbiError::InvalidNavTarget)?;
            return Ok(Self::CrossOrigin { url });
        }
        Err(AbiError::InvalidNavTarget)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavDecision {
    LoadSameOrigin {
        target_url: String,
        mode: NavMode,
    },
    RequireHostConfirmation {
        target_url: String,
        target_origin: VerifiedOrigin,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiLimits {
    pub max_instances: usize,
    pub max_memory_bytes: usize,
    pub max_module_bytes: usize,
    pub max_fuel_per_init: u64,
    pub max_fuel_per_frame: u64,
    pub max_init_ms: u32,
    pub max_frame_ms: u32,
    pub max_surface_width: u32,
    pub max_surface_height: u32,
    pub max_log_bytes: usize,
    pub max_logs_per_frame: usize,
    pub max_guest_threads: u32,
    pub wasi_lite: bool,
}

impl AbiLimits {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        max_instances: usize,
        max_memory_bytes: usize,
        max_fuel_per_init: u64,
        max_fuel_per_frame: u64,
        max_surface_width: u32,
        max_surface_height: u32,
        max_log_bytes: usize,
        max_logs_per_frame: usize,
    ) -> Result<Self, AbiError> {
        Self {
            max_instances,
            max_memory_bytes,
            max_module_bytes: ABI_DEFAULT_MODULE_BYTES,
            max_fuel_per_init,
            max_fuel_per_frame,
            max_init_ms: ABI_DEFAULT_INIT_MS,
            max_frame_ms: ABI_DEFAULT_FRAME_MS,
            max_surface_width,
            max_surface_height,
            max_log_bytes,
            max_logs_per_frame,
            max_guest_threads: ABI_DEFAULT_GUEST_THREADS,
            wasi_lite: ABI_DEFAULT_WASI_LITE,
        }
        .validate()
    }

    pub const fn with_max_module_bytes(
        mut self,
        max_module_bytes: usize,
    ) -> Result<Self, AbiError> {
        self.max_module_bytes = max_module_bytes;
        self.validate()
    }

    pub const fn with_max_memory_bytes(
        mut self,
        max_memory_bytes: usize,
    ) -> Result<Self, AbiError> {
        self.max_memory_bytes = max_memory_bytes;
        self.validate()
    }

    pub const fn with_timeouts(
        mut self,
        max_init_ms: u32,
        max_frame_ms: u32,
    ) -> Result<Self, AbiError> {
        self.max_init_ms = max_init_ms;
        self.max_frame_ms = max_frame_ms;
        self.validate()
    }

    pub const fn with_max_guest_threads(
        mut self,
        max_guest_threads: u32,
    ) -> Result<Self, AbiError> {
        self.max_guest_threads = max_guest_threads;
        self.validate()
    }

    pub const fn wasm_threads_enabled(&self) -> bool {
        self.max_guest_threads > 0
    }

    pub const fn with_wasi_lite(mut self, enabled: bool) -> Self {
        self.wasi_lite = enabled;
        self
    }

    pub const fn wasi_lite_enabled(&self) -> bool {
        self.wasi_lite
    }

    pub const fn validate(&self) -> Result<Self, AbiError> {
        if self.max_instances == 0
            || self.max_memory_bytes < ABI_MIN_MEMORY_BYTES
            || self.max_memory_bytes > ABI_MAX_MEMORY_BYTES
            || self.max_module_bytes < 8
            || self.max_module_bytes > ABI_MAX_MODULE_BYTES
            || self.max_fuel_per_init == 0
            || self.max_fuel_per_init > ABI_MAX_FUEL_PER_INIT
            || self.max_fuel_per_frame == 0
            || self.max_fuel_per_frame > ABI_MAX_FUEL_PER_FRAME
            || self.max_init_ms == 0
            || self.max_init_ms > ABI_MAX_INIT_MS
            || self.max_frame_ms == 0
            || self.max_frame_ms > ABI_MAX_FRAME_MS
            || self.max_surface_width == 0
            || self.max_surface_height == 0
            || self.max_log_bytes == 0
            || self.max_log_bytes > ABI_MAX_LOG_BYTES
            || self.max_logs_per_frame == 0
            || self.max_guest_threads > ABI_MAX_GUEST_THREADS
        {
            return Err(AbiError::InvalidLimits);
        }
        let Some(pixels) =
            (self.max_surface_width as usize).checked_mul(self.max_surface_height as usize)
        else {
            return Err(AbiError::InvalidLimits);
        };
        let Some(bytes) = pixels.checked_mul(4) else {
            return Err(AbiError::InvalidLimits);
        };
        if bytes > ABI_MAX_SURFACE_BYTES {
            return Err(AbiError::InvalidLimits);
        }
        Ok(*self)
    }

    /// Perfil ampliado para apps pesadas (CAD 3D, emuladores), solo asignable por el host.
    pub const fn heavy_app_profile() -> Self {
        Self {
            max_instances: ABI_DEFAULT_MAX_INSTANCES,
            max_memory_bytes: ABI_HEAVY_MEMORY_BYTES,
            max_module_bytes: ABI_MAX_MODULE_BYTES,
            max_fuel_per_init: 100_000_000,
            max_fuel_per_frame: 200_000_000,
            max_init_ms: 5_000,
            max_frame_ms: 1_000,
            max_surface_width: 1920,
            max_surface_height: 1080,
            max_log_bytes: 256,
            max_logs_per_frame: 16,
            max_guest_threads: ABI_HEAVY_GUEST_THREADS,
            wasi_lite: ABI_DEFAULT_WASI_LITE,
        }
    }

    pub const fn validate_surface_bytes(&self, width: u32, height: u32) -> Result<usize, AbiError> {
        if width == 0
            || height == 0
            || width > self.max_surface_width
            || height > self.max_surface_height
        {
            return Err(AbiError::InvalidSurfaceDimensions);
        }
        let Some(pixels) = (width as usize).checked_mul(height as usize) else {
            return Err(AbiError::InvalidSurfaceDimensions);
        };
        let Some(bytes) = pixels.checked_mul(4) else {
            return Err(AbiError::InvalidSurfaceDimensions);
        };
        if bytes > ABI_MAX_SURFACE_BYTES {
            return Err(AbiError::InvalidSurfaceDimensions);
        }
        Ok(bytes)
    }
}

impl Default for AbiLimits {
    fn default() -> Self {
        Self {
            max_instances: ABI_DEFAULT_MAX_INSTANCES,
            max_memory_bytes: ABI_DEFAULT_MEMORY_BYTES,
            max_module_bytes: ABI_DEFAULT_MODULE_BYTES,
            max_fuel_per_init: 2_000_000,
            max_fuel_per_frame: 20_000_000,
            max_init_ms: ABI_DEFAULT_INIT_MS,
            max_frame_ms: ABI_DEFAULT_FRAME_MS,
            max_surface_width: 1920,
            max_surface_height: 1080,
            max_log_bytes: 256,
            max_logs_per_frame: 16,
            max_guest_threads: ABI_DEFAULT_GUEST_THREADS,
            wasi_lite: ABI_DEFAULT_WASI_LITE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TabMemoryEntry {
    tab: TabId,
    ram_bytes: usize,
    vram_bytes: usize,
    last_active_seq: u64,
}

/// Presupuesto global multi-pestaña de RAM/VRAM para decidir suspensiones LRU
/// sin tocar nunca la pestaña activa ni las fijadas en `[FONDO]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiTabMemoryBudget {
    max_ram_bytes: usize,
    max_vram_bytes: usize,
    next_seq: u64,
    entries: Vec<TabMemoryEntry>,
}

impl Default for MultiTabMemoryBudget {
    fn default() -> Self {
        Self {
            max_ram_bytes: ABI_DEFAULT_GLOBAL_RAM_BUDGET_BYTES,
            max_vram_bytes: ABI_DEFAULT_GLOBAL_VRAM_BUDGET_BYTES,
            next_seq: 1,
            entries: Vec::new(),
        }
    }
}

impl MultiTabMemoryBudget {
    pub const fn new(max_ram_bytes: usize, max_vram_bytes: usize) -> Result<Self, AbiError> {
        if max_ram_bytes == 0 || max_vram_bytes == 0 {
            return Err(AbiError::InvalidLimits);
        }
        Ok(Self {
            max_ram_bytes,
            max_vram_bytes,
            next_seq: 1,
            entries: Vec::new(),
        })
    }

    pub const fn max_ram_bytes(&self) -> usize {
        self.max_ram_bytes
    }

    pub const fn max_vram_bytes(&self) -> usize {
        self.max_vram_bytes
    }

    pub fn total_ram_bytes(&self) -> usize {
        self.entries
            .iter()
            .fold(0usize, |acc, e| acc.saturating_add(e.ram_bytes))
    }

    pub fn total_vram_bytes(&self) -> usize {
        self.entries
            .iter()
            .fold(0usize, |acc, e| acc.saturating_add(e.vram_bytes))
    }

    pub fn touch(&mut self, tab: TabId) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        if let Some(entry) = self.entries.iter_mut().find(|e| e.tab == tab) {
            entry.last_active_seq = seq;
        }
    }

    pub fn record(&mut self, tab: TabId, ram_bytes: usize, vram_bytes: usize) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        if let Some(entry) = self.entries.iter_mut().find(|e| e.tab == tab) {
            entry.ram_bytes = ram_bytes;
            entry.vram_bytes = vram_bytes;
            entry.last_active_seq = seq;
        } else {
            self.entries.push(TabMemoryEntry {
                tab,
                ram_bytes,
                vram_bytes,
                last_active_seq: seq,
            });
        }
    }

    pub fn remove(&mut self, tab: TabId) {
        self.entries.retain(|e| e.tab != tab);
    }

    /// Calcula las pestañas inactivas más antiguas (no activas ni `[FONDO]`) a suspender
    /// para acomodar `(incoming_ram, incoming_vram)` dentro del presupuesto global.
    pub fn plan_evictions(
        &self,
        active_tab: Option<TabId>,
        is_pinned: impl Fn(TabId) -> bool,
        incoming_ram: usize,
        incoming_vram: usize,
    ) -> Result<Vec<TabId>, AbiError> {
        let mut ram = self.total_ram_bytes();
        let mut vram = self.total_vram_bytes();
        if ram.saturating_add(incoming_ram) <= self.max_ram_bytes
            && vram.saturating_add(incoming_vram) <= self.max_vram_bytes
        {
            return Ok(Vec::new());
        }
        let mut candidates: Vec<TabMemoryEntry> = self
            .entries
            .iter()
            .copied()
            .filter(|e| Some(e.tab) != active_tab && !is_pinned(e.tab))
            .collect();
        candidates.sort_by_key(|e| (e.last_active_seq, e.tab.0));

        let mut victims = Vec::new();
        for cand in candidates {
            if ram.saturating_add(incoming_ram) <= self.max_ram_bytes
                && vram.saturating_add(incoming_vram) <= self.max_vram_bytes
            {
                break;
            }
            ram = ram.saturating_sub(cand.ram_bytes);
            vram = vram.saturating_sub(cand.vram_bytes);
            victims.push(cand.tab);
        }

        if ram.saturating_add(incoming_ram) <= self.max_ram_bytes
            && vram.saturating_add(incoming_vram) <= self.max_vram_bytes
        {
            Ok(victims)
        } else {
            Err(AbiError::InstanceLimitExceeded)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbiFrameReport {
    pub presented: Option<(u32, u32, Vec<u8>)>,
    pub events_consumed: usize,
    pub logs: Vec<String>,
    pub nav_request: Option<AbiNavRequest>,
    pub gpu_submitted: bool,
    pub pointer_capture: Option<bool>,
    /// El módulo declara que puede esperar entrada y solo importa superficie, entrada o navegación.
    /// El host decide si hay trabajo pendiente antes de esperar.
    pub on_demand: bool,
    /// Tamaño actual de la memoria lineal WASM de la instancia (solo para el host / UI).
    pub memory_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiResourceInfo {
    pub id: ResourceId,
    pub size: u64,
}

impl AbiResourceInfo {
    pub const fn encode(self) -> [u8; ABI_RESOURCE_INFO_BYTES] {
        let id = self.id.0.to_le_bytes();
        let size = self.size.to_le_bytes();
        [
            id[0], id[1], id[2], id[3], id[4], id[5], id[6], id[7], size[0], size[1], size[2],
            size[3], size[4], size[5], size[6], size[7],
        ]
    }

    pub const fn decode(bytes: &[u8; ABI_RESOURCE_INFO_BYTES]) -> Result<Self, AbiError> {
        let id = u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        let size = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        if id == 0 || size == 0 {
            return Err(AbiError::InvalidEvent);
        }
        Ok(Self {
            id: ResourceId(id),
            size,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AotCacheLimits {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
}

impl AotCacheLimits {
    pub const fn new(
        max_entries: usize,
        max_entry_bytes: usize,
        max_total_bytes: usize,
    ) -> Result<Self, crate::CacheError> {
        if max_entries == 0
            || max_entry_bytes == 0
            || max_total_bytes == 0
            || max_entry_bytes > max_total_bytes
            || max_entry_bytes > ABI_MAX_AOT_ARTIFACT_BYTES
        {
            return Err(crate::CacheError::InvalidLimits);
        }
        Ok(Self {
            max_entries,
            max_entry_bytes,
            max_total_bytes,
        })
    }
}

impl Default for AotCacheLimits {
    fn default() -> Self {
        Self {
            max_entries: ABI_DEFAULT_AOT_CACHE_MAX_ENTRIES,
            max_entry_bytes: ABI_DEFAULT_AOT_CACHE_MAX_ENTRY_BYTES,
            max_total_bytes: ABI_DEFAULT_AOT_CACHE_MAX_TOTAL_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AotCacheStats {
    pub entries: usize,
    pub total_bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub rejections: u64,
}

pub trait ResourceBridge {
    fn resource_info(
        &self,
        session: SessionId,
        index: usize,
    ) -> Result<Option<AbiResourceInfo>, BlockError>;
    fn start_read(
        &mut self,
        session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError>;
    fn poll_read(
        &mut self,
        session: SessionId,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError>;
    fn cancel_read(
        &mut self,
        session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError>;
}
