use crate::abi::{AbiError, AbiInstanceId};
use crate::cache::{CacheError, ContentHash};
use crate::https::HttpsError;
use crate::input::InputEvent;
use crate::nav::NavError;
use crate::net::{EgressMode, NetUrl};
use crate::shell::VerifiedOrigin;

pub const DISPLAY_CHROME_HEIGHT: u32 = 48;
const DISPLAY_MAX_WINDOW_DIM: u32 = 4096;
const DISPLAY_MAX_SCALE: u32 = 8;
const DISPLAY_MAX_FB_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayError {
    InvalidConfig,
    InitFailed,
    WindowFailed,
    RenderFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayConfig {
    pub width: u32,
    pub height: u32,
    pub chrome_height: u32,
    pub scale: u32,
}

impl DisplayConfig {
    pub const fn new(
        width: u32,
        height: u32,
        chrome_height: u32,
        scale: u32,
    ) -> Result<Self, DisplayError> {
        if width == 0
            || height == 0
            || scale == 0
            || scale > DISPLAY_MAX_SCALE
            || chrome_height < DISPLAY_CHROME_HEIGHT
        {
            return Err(DisplayError::InvalidConfig);
        }
        let Some(win_w) = width.checked_mul(scale) else {
            return Err(DisplayError::InvalidConfig);
        };
        let Some(scaled_h) = height.checked_mul(scale) else {
            return Err(DisplayError::InvalidConfig);
        };
        let Some(win_h) = scaled_h.checked_add(chrome_height) else {
            return Err(DisplayError::InvalidConfig);
        };
        if win_w > DISPLAY_MAX_WINDOW_DIM || win_h > DISPLAY_MAX_WINDOW_DIM {
            return Err(DisplayError::InvalidConfig);
        }
        let Some(pixels) = (width as usize).checked_mul(height as usize) else {
            return Err(DisplayError::InvalidConfig);
        };
        let Some(bytes) = pixels.checked_mul(4) else {
            return Err(DisplayError::InvalidConfig);
        };
        if bytes > DISPLAY_MAX_FB_BYTES {
            return Err(DisplayError::InvalidConfig);
        }
        Ok(Self {
            width,
            height,
            chrome_height,
            scale,
        })
    }

    pub const fn window_width(self) -> u32 {
        self.width * self.scale
    }

    pub const fn window_height(self) -> u32 {
        self.height * self.scale + self.chrome_height
    }

    pub const fn framebuffer_bytes(self) -> usize {
        (self.width as usize) * (self.height as usize) * 4
    }
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            width: 160,
            height: 100,
            chrome_height: DISPLAY_CHROME_HEIGHT,
            scale: 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayEvent {
    Quit,
    SwitchTab(usize),
    NewTab,
    DuplicateTab,
    CloseTab(usize),
    CloseActiveTab,
    ToggleHostDialog,
    ToggleAirgap,
    SetEgressMode(EgressMode),
    ToggleBackgroundPin,
    ToggleWasiLite,
    ToggleComputeGpu,
    PurgeAotCache,
    PurgeOriginCache,
    OpenNetworkMenu,
    SelectNetworkRow(usize),
    OpenGpuMenu,
    SelectGpuRow(usize),
    ToggleSecurityPopover,
    CloseSecurityPopover,
    ToastAction,
    ModalFocusNext,
    ModalFocusPrev,
    NavBack,
    NavForward,
    NavReload,
    FocusAddressBar,
    AddressText(String),
    AddressBackspace,
    AddressCursorLeft,
    AddressCursorRight,
    AddressDelete,
    AddressHome,
    AddressEnd,
    AddressSelectAll,
    AddressCursorLeftSelect,
    AddressCursorRightSelect,
    AddressHomeSelect,
    AddressEndSelect,
    AddressWordLeft { select: bool },
    AddressWordRight { select: bool },
    AddressMouseDown { x: u32, clicks: u8 },
    AddressMouseDrag { x: u32 },
    AddressMouseUp,
    AddressCopy,
    AddressCut,
    AddressPaste,
    AddressSubmit,
    AddressCancel,
    SwitchTabNext,
    SwitchTabPrev,
    DismissAlert,
    ErrorCardRetry,
    ErrorCardAllowNetwork,
    HostConfirm,
    HostDeny,
    WindowResized { width: u32, height: u32 },
    ImePreedit { text: String, cursor_bytes: usize },
    ImeCommit(String),
    ImeCancel,
    GamepadConnected(u8),
    GamepadDisconnected(u8),
    FileDropped(String),
    Input(InputEvent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeTabBarItem {
    pub label: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeBarState {
    pub address_text: String,
    pub address_editing: bool,
    pub address_cursor: usize,
    pub host_dialog: bool,
    pub egress_mode: EgressMode,
    pub background_pinned: bool,
    pub badge: String,
    pub alert: Option<String>,
    pub confirm_prompt: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadSource {
    Downloaded,
    CacheHit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    InvalidUrl,
    Https(HttpsError),
    Nav(NavError),
    Cache(CacheError),
    Abi(AbiError),
    DnsFailed,
    ForbiddenDestination,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedWasmApp {
    pub origin: VerifiedOrigin,
    pub url: NetUrl,
    pub hash: ContentHash,
    pub source: LoadSource,
    pub instance: AbiInstanceId,
    pub bytes_len: usize,
}
