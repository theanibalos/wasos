use crate::blocks::{BlockError, ByteRange, ReadPoll, ReadRequestId, ResourceId};
use crate::input::{GamepadEvent, ImeEvent, InputEvent, KeyAction, PointerAction};
use crate::kernel::SessionId;
use crate::nav::{AppRoute, NavMode};
use crate::net::NetUrl;
use crate::shell::{VerifiedOrigin, is_disallowed_format_or_control};

pub const ABI_MODULE: &str = "wasos_v0";
/// Export opcional () -> () que solo se inspecciona, nunca se ejecuta.
pub const ABI_ON_DEMAND: &str = "wasos_on_demand";
pub const ABI_EVENT_BYTES: usize = 16;
pub const ABI_RESOURCE_INFO_BYTES: usize = 16;
pub const ABI_MAX_LOG_BYTES: usize = 256;
pub const ABI_MAX_NAV_BYTES: usize = 512;
const ABI_MAX_SURFACE_BYTES: usize = 64 * 1024 * 1024;
pub const ABI_MIN_MEMORY_BYTES: usize = 65536;
pub const ABI_MAX_MEMORY_BYTES: usize = 256 * 1024 * 1024;
pub const ABI_DEFAULT_MODULE_BYTES: usize = 1024 * 1024;
pub const ABI_MAX_MODULE_BYTES: usize = 16 * 1024 * 1024;
pub const ABI_MAX_FUEL_PER_INIT: u64 = 1_000_000_000;
pub const ABI_MAX_FUEL_PER_FRAME: u64 = 1_000_000_000;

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
            _ => return Err(AbiError::InvalidEvent),
        };
        let a = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let b = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let c = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        Ok(Self { kind, a, b, c })
    }

    pub fn from_input_event(event: &InputEvent) -> Vec<Self> {
        match event {
            InputEvent::Key { code, action } => vec![Self {
                kind: match action {
                    KeyAction::Down => AbiEventKind::KeyDown,
                    KeyAction::Up => AbiEventKind::KeyUp,
                },
                a: *code,
                b: 0,
                c: 0,
            }],
            InputEvent::Pointer { x, y, action } => vec![Self {
                kind: match action {
                    PointerAction::Move => AbiEventKind::MouseMove,
                    PointerAction::Down => AbiEventKind::MouseDown,
                    PointerAction::Up => AbiEventKind::MouseUp,
                },
                a: *x,
                b: *y,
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
    InvalidSurfaceDimensions,
    InvalidLog,
    InvalidNavTarget,
    UserActivationRequired,
    InstanceLimitExceeded,
    InstanceNotFound,
    WrongOwner,
    ExecutionFailed,
    Unavailable,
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
    pub max_surface_width: u32,
    pub max_surface_height: u32,
    pub max_log_bytes: usize,
    pub max_logs_per_frame: usize,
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
            max_surface_width,
            max_surface_height,
            max_log_bytes,
            max_logs_per_frame,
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
            || self.max_surface_width == 0
            || self.max_surface_height == 0
            || self.max_log_bytes == 0
            || self.max_log_bytes > ABI_MAX_LOG_BYTES
            || self.max_logs_per_frame == 0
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
            max_instances: 8,
            max_memory_bytes: ABI_MAX_MEMORY_BYTES,
            max_module_bytes: ABI_MAX_MODULE_BYTES,
            max_fuel_per_init: 100_000_000,
            max_fuel_per_frame: 200_000_000,
            max_surface_width: 1920,
            max_surface_height: 1080,
            max_log_bytes: 256,
            max_logs_per_frame: 16,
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
            max_instances: 8,
            max_memory_bytes: 8 * 1024 * 1024,
            max_module_bytes: ABI_DEFAULT_MODULE_BYTES,
            max_fuel_per_init: 2_000_000,
            max_fuel_per_frame: 20_000_000,
            max_surface_width: 1920,
            max_surface_height: 1080,
            max_log_bytes: 256,
            max_logs_per_frame: 16,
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
    /// El módulo declara que puede esperar entrada y solo importa superficie, entrada o navegación.
    /// El host decide si hay trabajo pendiente antes de esperar.
    pub on_demand: bool,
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
