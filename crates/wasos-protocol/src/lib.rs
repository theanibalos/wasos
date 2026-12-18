//! Trama de control v1: versión u8, tipo u8, longitud de carga u16 big-endian y carga.

pub const MAX_FRAME: usize = 4096;
const HEADER: usize = 4;
const VERSION: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    UnsupportedVersion,
    InvalidLength,
    TooLarge,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub kind: u8,
    pub payload: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, FrameError> {
        let [version, kind, hi, lo, payload @ ..] = bytes else {
            return Err(FrameError::InvalidLength);
        };
        if *version != VERSION {
            return Err(FrameError::UnsupportedVersion);
        }
        let len = u16::from_be_bytes([*hi, *lo]) as usize;
        if len > MAX_FRAME - HEADER || bytes.len() > MAX_FRAME {
            return Err(FrameError::TooLarge);
        }
        if len != payload.len() {
            return Err(FrameError::InvalidLength);
        }
        Ok(Self {
            kind: *kind,
            payload,
        })
    }

    pub fn encode<'b>(&self, out: &'b mut [u8; MAX_FRAME]) -> Result<&'b [u8], FrameError> {
        let len = self.payload.len();
        if len > MAX_FRAME - HEADER {
            return Err(FrameError::TooLarge);
        }
        let [hi, lo] = (len as u16).to_be_bytes();
        out[..HEADER].copy_from_slice(&[VERSION, self.kind, hi, lo]);
        out[HEADER..HEADER + len].copy_from_slice(self.payload);
        Ok(&out[..HEADER + len])
    }
}

/// Identificador público de una sesión. Por sí solo no concede autoridad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub provider: u64,
    pub operation: u16,
    pub resource: u64,
}

/// Referencia opaca recibida del guest. Solo la tabla del puerto le da validez.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Token(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    Unavailable,
    Denied,
    InvalidFrame(FrameError),
    Full,
}

/// Correlación asignada por el núcleo, independiente de la carga del guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId(pub u64);

pub trait Provider {
    fn id(&self) -> u64;
    fn stop(&mut self) {}
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateProvider(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum WorkerError {
    Unavailable,
    InvalidModule,
    Cancelled,
    OutOfFuel,
    ExecutionFailed,
}

/// Entrada local del host. Los bytes del módulo no viajan por el bus.
pub trait Executor: Send + Sync {
    fn execute(&self, bytes: &[u8]) -> Result<i32, WorkerError>;
}

/// Única trama v1 admitida en la tubería de respuesta de una ejecución.
#[derive(Debug, PartialEq, Eq)]
pub struct WorkerReply(pub Result<i32, WorkerError>);

impl WorkerReply {
    pub fn encode<'a>(&self, out: &'a mut [u8; MAX_FRAME]) -> &'a [u8] {
        use WorkerError::*;
        let value;
        let (kind, payload): (u8, &[u8]) = match self.0 {
            Ok(n) => {
                value = n.to_be_bytes();
                (0, &value)
            }
            Err(Unavailable) => (1, &[]),
            Err(InvalidModule) => (2, &[]),
            Err(Cancelled) => (3, &[]),
            Err(OutOfFuel) => (4, &[]),
            Err(ExecutionFailed) => (5, &[]),
        };
        Frame { kind, payload }
            .encode(out)
            .expect("respuesta de hasta 8 bytes")
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        use WorkerError::*;
        let frame = Frame::decode(bytes).ok()?;
        Some(Self(match (frame.kind, frame.payload) {
            (0, data) => Ok(i32::from_be_bytes(data.try_into().ok()?)),
            (1, []) => Err(Unavailable),
            (2, []) => Err(InvalidModule),
            (3, []) => Err(Cancelled),
            (4, []) => Err(OutOfFuel),
            (5, []) => Err(ExecutionFailed),
            _ => return None,
        }))
    }
}

pub const MAX_UNTRUSTED_LABEL: usize = 128;

/// Identificador monotónico de una pestaña asignado exclusivamente por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum ShellError {
    InvalidOrigin,
    InvalidGeometry,
    TabLimitReached,
    TabNotFound,
    TabClosed,
    ChromeOverlap,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        if x.checked_add(width).is_none() || y.checked_add(height).is_none() {
            return None;
        }
        Some(Self {
            x,
            y,
            width,
            height,
        })
    }

    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub const fn contains(self, inner: Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right() <= self.right()
            && inner.bottom() <= self.bottom()
    }
}

/// Origen verificado construido solo mediante validadores del host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedOrigin {
    text: String,
    local: bool,
}

impl VerifiedOrigin {
    pub fn https(host: &str, port: Option<u16>) -> Result<Self, ShellError> {
        if host.is_empty() || host.len() > 253 {
            return Err(ShellError::InvalidOrigin);
        }
        if port == Some(0) {
            return Err(ShellError::InvalidOrigin);
        }
        for label in host.split('.') {
            let bytes = label.as_bytes();
            if bytes.is_empty()
                || bytes.len() > 63
                || bytes[0] == b'-'
                || bytes[bytes.len() - 1] == b'-'
                || !bytes
                    .iter()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            {
                return Err(ShellError::InvalidOrigin);
            }
        }
        let text = match port {
            None | Some(443) => format!("https://{host}"),
            Some(p) => format!("https://{host}:{p}"),
        };
        Ok(Self { text, local: false })
    }

    pub fn local(label: &str) -> Result<Self, ShellError> {
        let bytes = label.as_bytes();
        if bytes.is_empty()
            || bytes.len() > 64
            || bytes[0] == b'.'
            || label.contains("..")
            || !bytes
                .iter()
                .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_'))
        {
            return Err(ShellError::InvalidOrigin);
        }
        Ok(Self {
            text: format!("local:{label}"),
            local: true,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn is_local(&self) -> bool {
        self.local
    }
}

fn is_disallowed_format_or_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
}

pub fn sanitize_untrusted_label(raw: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut pending_space = false;

    for c in raw.chars() {
        if c.is_whitespace() {
            if count > 0 {
                pending_space = true;
            }
            continue;
        }
        if is_disallowed_format_or_control(c) {
            continue;
        }
        if pending_space {
            if count + 1 >= MAX_UNTRUSTED_LABEL {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= MAX_UNTRUSTED_LABEL {
            break;
        }
        out.push(c);
        count += 1;
    }

    out
}

/// Referencia opaca fuera del bus ligada a una generación para evitar reutilización.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BufferHandle {
    pub id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeaseId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferRights {
    Read,
    Write,
    ReadWrite,
}

impl BufferRights {
    pub const fn can_read(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub const fn can_write(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BufferError {
    InvalidLimits,
    InvalidSize,
    QuotaExceeded,
    OutOfBounds,
    WrongOwner,
    ReadOnly,
    NotSealed,
    Sealed,
    ActiveLeases,
    StaleHandle,
    InvalidLease,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRange {
    pub offset: usize,
    pub len: usize,
}

impl BufferRange {
    pub const fn checked(offset: usize, len: usize, capacity: usize) -> Result<Self, BufferError> {
        let Some(end) = offset.checked_add(len) else {
            return Err(BufferError::OutOfBounds);
        };
        if end > capacity {
            return Err(BufferError::OutOfBounds);
        }
        Ok(Self { offset, len })
    }

    pub const fn end(self) -> Option<usize> {
        self.offset.checked_add(self.len)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataPlaneLimits {
    pub max_buffers: usize,
    pub max_buffer_bytes: usize,
    pub max_session_bytes: usize,
    pub max_total_bytes: usize,
}

impl DataPlaneLimits {
    pub const fn new(
        max_buffers: usize,
        max_buffer_bytes: usize,
        max_session_bytes: usize,
        max_total_bytes: usize,
    ) -> Result<Self, BufferError> {
        if max_buffers == 0
            || max_buffer_bytes == 0
            || max_session_bytes < max_buffer_bytes
            || max_total_bytes < max_session_bytes
        {
            return Err(BufferError::InvalidLimits);
        }
        Ok(Self {
            max_buffers,
            max_buffer_bytes,
            max_session_bytes,
            max_total_bytes,
        })
    }
}

impl Default for DataPlaneLimits {
    fn default() -> Self {
        Self {
            max_buffers: 64,
            max_buffer_bytes: 1024 * 1024,
            max_session_bytes: 4 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Identificador opaco de superficie asignado por el host/gestor gráfico.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorRgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn to_bytes(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawCommand {
    Clear(ColorRgba),
    FillRect { rect: Rect, color: ColorRgba },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SurfaceError {
    InvalidLimits,
    InvalidDimensions,
    BudgetExceeded,
    TooManyCommands,
    InvalidCommand,
    WrongOwner,
    SurfaceNotFound,
    ChromeOverlap,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceLimits {
    pub max_surfaces: usize,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels_per_surface: usize,
    pub max_total_bytes: usize,
    pub max_commands_per_frame: usize,
}

impl SurfaceLimits {
    pub const fn new(
        max_surfaces: usize,
        max_width: u32,
        max_height: u32,
        max_pixels_per_surface: usize,
        max_total_bytes: usize,
        max_commands_per_frame: usize,
    ) -> Result<Self, SurfaceError> {
        if max_surfaces == 0
            || max_width == 0
            || max_height == 0
            || max_pixels_per_surface == 0
            || max_commands_per_frame == 0
        {
            return Err(SurfaceError::InvalidLimits);
        }
        let Some(min_bytes) = max_pixels_per_surface.checked_mul(4) else {
            return Err(SurfaceError::InvalidLimits);
        };
        if max_total_bytes < min_bytes {
            return Err(SurfaceError::InvalidLimits);
        }
        Ok(Self {
            max_surfaces,
            max_width,
            max_height,
            max_pixels_per_surface,
            max_total_bytes,
            max_commands_per_frame,
        })
    }

    pub fn validate_dimensions(&self, width: u32, height: u32) -> Result<usize, SurfaceError> {
        if width == 0 || height == 0 {
            return Err(SurfaceError::InvalidDimensions);
        }
        if width > self.max_width || height > self.max_height {
            return Err(SurfaceError::BudgetExceeded);
        }
        let Ok(w) = usize::try_from(width) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        let Ok(h) = usize::try_from(height) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        let Some(pixels) = w.checked_mul(h) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        if pixels > self.max_pixels_per_surface {
            return Err(SurfaceError::BudgetExceeded);
        }
        let Some(bytes) = pixels.checked_mul(4) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        if bytes > self.max_total_bytes {
            return Err(SurfaceError::BudgetExceeded);
        }
        Ok(bytes)
    }
}

impl Default for SurfaceLimits {
    fn default() -> Self {
        Self {
            max_surfaces: 16,
            max_width: 4096,
            max_height: 4096,
            max_pixels_per_surface: 2048 * 2048,
            max_total_bytes: 64 * 1024 * 1024,
            max_commands_per_frame: 256,
        }
    }
}

pub const MAX_INPUT_TEXT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    Move,
    Down,
    Up,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key {
        code: u32,
        action: KeyAction,
    },
    Pointer {
        x: u32,
        y: u32,
        action: PointerAction,
    },
    Text(String),
}

impl InputEvent {
    pub fn key(code: u32, action: KeyAction) -> Result<Self, InputError> {
        let ev = Self::Key { code, action };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub const fn pointer(x: u32, y: u32, action: PointerAction) -> Self {
        Self::Pointer { x, y, action }
    }

    pub fn text(raw: &str) -> Result<Self, InputError> {
        let ev = Self::Text(raw.to_owned());
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn validate(&self, max_text_chars: usize) -> Result<(), InputError> {
        match self {
            Self::Key { code, .. } => {
                if *code == 0 {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Pointer { .. } => {}
            Self::Text(text) => {
                let mut count = 0usize;
                for c in text.chars() {
                    if c.is_control() || is_disallowed_format_or_control(c) {
                        return Err(InputError::InvalidEvent);
                    }
                    count += 1;
                    if count > max_text_chars {
                        return Err(InputError::InvalidEvent);
                    }
                }
                if count == 0 {
                    return Err(InputError::InvalidEvent);
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusTarget {
    None,
    Session(SessionId),
    HostDialog,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InputError {
    InvalidLimits,
    InvalidEvent,
    NoFocus,
    NotFocused,
    HostDialogActive,
    QueueFull,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputLimits {
    pub max_queue_per_session: usize,
    pub max_total_queued: usize,
    pub max_text_chars: usize,
}

impl InputLimits {
    pub const fn new(
        max_queue_per_session: usize,
        max_total_queued: usize,
        max_text_chars: usize,
    ) -> Result<Self, InputError> {
        if max_queue_per_session == 0
            || max_total_queued < max_queue_per_session
            || max_text_chars == 0
            || max_text_chars > MAX_INPUT_TEXT
        {
            return Err(InputError::InvalidLimits);
        }
        Ok(Self {
            max_queue_per_session,
            max_total_queued,
            max_text_chars,
        })
    }
}

impl Default for InputLimits {
    fn default() -> Self {
        Self {
            max_queue_per_session: 64,
            max_total_queued: 256,
            max_text_chars: MAX_INPUT_TEXT,
        }
    }
}

/// Referencia opaca a un archivo regular concedido por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHandle {
    pub id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRights {
    Read,
    Write,
    Export,
}

impl FileRights {
    pub const fn can_read(self) -> bool {
        matches!(self, Self::Read)
    }

    pub const fn can_write(self) -> bool {
        matches!(self, Self::Write)
    }

    pub const fn can_export(self) -> bool {
        matches!(self, Self::Export)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileError {
    InvalidLimits,
    EscapeDenied,
    PermissionDenied,
    WrongOwner,
    SizeExceeded,
    Revoked,
    NotFound,
    IoError,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileLimits {
    pub max_grants: usize,
    pub max_read_bytes: usize,
    pub max_write_bytes: usize,
}

impl FileLimits {
    pub const fn new(
        max_grants: usize,
        max_read_bytes: usize,
        max_write_bytes: usize,
    ) -> Result<Self, FileError> {
        if max_grants == 0 || max_read_bytes == 0 || max_write_bytes == 0 {
            return Err(FileError::InvalidLimits);
        }
        Ok(Self {
            max_grants,
            max_read_bytes,
            max_write_bytes,
        })
    }
}

impl Default for FileLimits {
    fn default() -> Self {
        Self {
            max_grants: 32,
            max_read_bytes: 1024 * 1024,
            max_write_bytes: 1024 * 1024,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum NetError {
    InvalidLimits,
    InvalidUrl,
    UnsupportedScheme,
    UnauthorizedDestination,
    BlockedDestination,
    TooManyRedirects,
    ResponseTooLarge,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

impl NetUrl {
    pub fn parse_https(raw: &str) -> Result<Self, NetError> {
        if raw.is_empty()
            || raw
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || is_disallowed_format_or_control(c))
        {
            return Err(NetError::InvalidUrl);
        }
        let Some((scheme, rest)) = raw.split_once("://") else {
            return Err(NetError::InvalidUrl);
        };
        if !scheme.eq_ignore_ascii_case("https") {
            return Err(NetError::UnsupportedScheme);
        }
        let (authority, raw_tail) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        let without_fragment = raw_tail.split('#').next().unwrap_or("");
        if without_fragment.contains('\\') {
            return Err(NetError::InvalidUrl);
        }
        let path_and_query = if without_fragment.is_empty() {
            "/".to_owned()
        } else if without_fragment.starts_with('/') {
            without_fragment.to_owned()
        } else {
            format!("/{without_fragment}")
        };

        if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
            return Err(NetError::InvalidUrl);
        }

        let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
            let Some((ip_str, port_part)) = after_bracket.split_once(']') else {
                return Err(NetError::InvalidUrl);
            };
            let ip: std::net::Ipv6Addr = ip_str.parse().map_err(|_| NetError::InvalidUrl)?;
            let port = parse_optional_port(port_part)?;
            (ip.to_string(), port)
        } else {
            let (host_raw, port) = match authority.split_once(':') {
                Some((h, p)) => (h, parse_optional_port_digits(p)?),
                None => (authority, 443),
            };
            if host_raw.is_empty() || host_raw.len() > 253 {
                return Err(NetError::InvalidUrl);
            }
            let normalized = if let Ok(v4) = host_raw.parse::<std::net::Ipv4Addr>() {
                v4.to_string()
            } else {
                let lower = host_raw.to_ascii_lowercase();
                for label in lower.split('.') {
                    let bytes = label.as_bytes();
                    if bytes.is_empty()
                        || bytes.len() > 63
                        || bytes[0] == b'-'
                        || bytes[bytes.len() - 1] == b'-'
                        || !bytes
                            .iter()
                            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
                    {
                        return Err(NetError::InvalidUrl);
                    }
                }
                lower
            };
            (normalized, port)
        };

        Ok(Self {
            host,
            port,
            path_and_query,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn path_and_query(&self) -> &str {
        &self.path_and_query
    }

    pub fn origin_key(&self) -> (String, u16) {
        (self.host.clone(), self.port)
    }
}

fn parse_optional_port(rest: &str) -> Result<u16, NetError> {
    if rest.is_empty() {
        return Ok(443);
    }
    let Some(digits) = rest.strip_prefix(':') else {
        return Err(NetError::InvalidUrl);
    };
    parse_optional_port_digits(digits)
}

fn parse_optional_port_digits(digits: &str) -> Result<u16, NetError> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(NetError::InvalidUrl);
    }
    let port: u16 = digits.parse().map_err(|_| NetError::InvalidUrl)?;
    if port == 0 {
        return Err(NetError::InvalidUrl);
    }
    Ok(port)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetMethod {
    Get,
    Head,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    HostNavigation,
    AppFetch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRequest {
    pub url: NetUrl,
    pub method: NetMethod,
    pub kind: RequestKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetResponse {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetLimits {
    pub max_response_bytes: usize,
    pub max_redirects: usize,
    pub max_grants_per_session: usize,
}

impl NetLimits {
    pub const fn new(
        max_response_bytes: usize,
        max_redirects: usize,
        max_grants_per_session: usize,
    ) -> Result<Self, NetError> {
        if max_response_bytes == 0 || max_grants_per_session == 0 {
            return Err(NetError::InvalidLimits);
        }
        Ok(Self {
            max_response_bytes,
            max_redirects,
            max_grants_per_session,
        })
    }
}

impl Default for NetLimits {
    fn default() -> Self {
        Self {
            max_response_bytes: 2 * 1024 * 1024,
            max_redirects: 5,
            max_grants_per_session: 16,
        }
    }
}

pub trait DnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<std::net::IpAddr>, NetError>;
}

pub trait NetTransport {
    fn send(
        &self,
        resolved: std::net::SocketAddr,
        req: &NetRequest,
    ) -> Result<NetResponse, NetError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpsError {
    InvalidLimits,
    InvalidCertificate,
    TooLarge,
    IncompleteDownload,
    HttpStatus(u16),
    InvalidResponse,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpsLimits {
    pub max_download_bytes: usize,
    pub max_header_bytes: usize,
    pub timeout_ms: u64,
}

impl HttpsLimits {
    pub const fn new(
        max_download_bytes: usize,
        max_header_bytes: usize,
        timeout_ms: u64,
    ) -> Result<Self, HttpsError> {
        if max_download_bytes == 0 || max_header_bytes == 0 || timeout_ms == 0 {
            return Err(HttpsError::InvalidLimits);
        }
        Ok(Self {
            max_download_bytes,
            max_header_bytes,
            timeout_ms,
        })
    }
}

impl Default for HttpsLimits {
    fn default() -> Self {
        Self {
            max_download_bytes: 1024 * 1024,
            max_header_bytes: 16 * 1024,
            timeout_ms: 5_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadResult {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

pub const MAX_ROUTE_LEN: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    Push,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NavGeneration(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavError {
    InvalidRoute,
    OriginSpoofAttempt,
    HistoryLimitReached,
    StaleGeneration,
    SessionNotFound,
    InvalidLimits,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRoute {
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl AppRoute {
    pub fn parse(raw: &str) -> Result<Self, NavError> {
        if raw.is_empty()
            || raw.len() > MAX_ROUTE_LEN
            || raw.chars().any(|c| {
                c.is_control()
                    || c.is_whitespace()
                    || is_disallowed_format_or_control(c)
                    || c == '\\'
            })
        {
            return Err(NavError::InvalidRoute);
        }
        if raw.contains("://") || raw.starts_with("//") {
            return Err(NavError::OriginSpoofAttempt);
        }

        let (before_frag, fragment) = match raw.split_once('#') {
            Some((head, frag)) => (head, Some(frag.to_owned())),
            None => (raw, None),
        };
        let (path, query) = match before_frag.split_once('?') {
            Some((p, q)) => (p, Some(q.to_owned())),
            None => (before_frag, None),
        };

        if !path.starts_with('/') {
            return if path.contains(':') {
                Err(NavError::OriginSpoofAttempt)
            } else {
                Err(NavError::InvalidRoute)
            };
        }
        if path.contains('@') || path.contains(':') {
            return Err(NavError::OriginSpoofAttempt);
        }
        if path.contains("//") {
            return Err(NavError::InvalidRoute);
        }
        let lower_path = path.to_ascii_lowercase();
        if lower_path.contains("%2e") || lower_path.contains("%2f") || lower_path.contains("%5c") {
            return Err(NavError::InvalidRoute);
        }
        for seg in path.split('/').skip(1) {
            if seg == "." || seg == ".." {
                return Err(NavError::InvalidRoute);
            }
        }

        Ok(Self {
            path: path.to_owned(),
            query,
            fragment,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    pub fn as_relative_url(&self) -> String {
        let mut out = self.path.clone();
        if let Some(q) = &self.query {
            out.push('?');
            out.push_str(q);
        }
        if let Some(f) = &self.fragment {
            out.push('#');
            out.push_str(f);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub origin: VerifiedOrigin,
    pub route: AppRoute,
    pub generation: NavGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavLimits {
    pub max_history_per_session: usize,
    pub max_sessions: usize,
}

impl NavLimits {
    pub const fn new(
        max_history_per_session: usize,
        max_sessions: usize,
    ) -> Result<Self, NavError> {
        if max_history_per_session == 0 || max_sessions == 0 {
            return Err(NavError::InvalidLimits);
        }
        Ok(Self {
            max_history_per_session,
            max_sessions,
        })
    }
}

impl Default for NavLimits {
    fn default() -> Self {
        Self {
            max_history_per_session: 64,
            max_sessions: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }
}

/// SHA-256 determinista (FIPS 180-4) sin dependencias externas.
pub fn sha256(data: &[u8]) -> ContentHash {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut digest = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    ContentHash(digest)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StagingId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheError {
    InvalidLimits,
    QuotaExceeded,
    IntegrityMismatch,
    PartialWrite,
    CrossOriginDenied,
    NotFound,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
}

impl CacheLimits {
    pub const fn new(
        max_entries: usize,
        max_entry_bytes: usize,
        max_total_bytes: usize,
    ) -> Result<Self, CacheError> {
        if max_entries == 0
            || max_entry_bytes == 0
            || max_total_bytes == 0
            || max_entry_bytes > max_total_bytes
        {
            return Err(CacheError::InvalidLimits);
        }
        Ok(Self {
            max_entries,
            max_entry_bytes,
            max_total_bytes,
        })
    }
}

impl Default for CacheLimits {
    fn default() -> Self {
        Self {
            max_entries: 64,
            max_entry_bytes: 2 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockError {
    InvalidLimits,
    InvalidRange,
    InvalidContentRange,
    SizeMismatch,
    HashMismatch,
    QuotaExceeded,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub fn new(start: u64, end: u64) -> Result<Self, BlockError> {
        let Some(diff) = end.checked_sub(start) else {
            return Err(BlockError::InvalidRange);
        };
        if diff.checked_add(1).is_none() {
            return Err(BlockError::InvalidRange);
        }
        Ok(Self { start, end })
    }

    pub fn len(self) -> u64 {
        (self.end - self.start) + 1
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn to_header_value(self) -> String {
        format!("bytes={}-{}", self.start, self.end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

impl ContentRange {
    pub fn parse(raw: &str) -> Result<Self, BlockError> {
        let Some(rest) = raw.strip_prefix("bytes ") else {
            return Err(BlockError::InvalidContentRange);
        };
        let Some((bounds, total_str)) = rest.split_once('/') else {
            return Err(BlockError::InvalidContentRange);
        };
        let Some((start_str, end_str)) = bounds.split_once('-') else {
            return Err(BlockError::InvalidContentRange);
        };
        let start = parse_ascii_u64(start_str).ok_or(BlockError::InvalidContentRange)?;
        let end = parse_ascii_u64(end_str).ok_or(BlockError::InvalidContentRange)?;
        let total = parse_ascii_u64(total_str).ok_or(BlockError::InvalidContentRange)?;
        if total == 0 || start > end || end >= total {
            return Err(BlockError::InvalidContentRange);
        }
        if (end - start).checked_add(1).is_none() {
            return Err(BlockError::InvalidContentRange);
        }
        Ok(Self { start, end, total })
    }

    pub fn len(self) -> u64 {
        (self.end - self.start) + 1
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn matches(self, requested: ByteRange) -> bool {
        self.start == requested.start && self.end == requested.end
    }
}

fn parse_ascii_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLimits {
    pub max_block_bytes: usize,
    pub max_bytes_per_session: usize,
    pub max_total_bytes: usize,
}

impl BlockLimits {
    pub const fn new(
        max_block_bytes: usize,
        max_bytes_per_session: usize,
        max_total_bytes: usize,
    ) -> Result<Self, BlockError> {
        if max_block_bytes == 0
            || max_bytes_per_session == 0
            || max_total_bytes == 0
            || max_block_bytes > max_bytes_per_session
            || max_bytes_per_session > max_total_bytes
        {
            return Err(BlockError::InvalidLimits);
        }
        Ok(Self {
            max_block_bytes,
            max_bytes_per_session,
            max_total_bytes,
        })
    }
}

impl Default for BlockLimits {
    fn default() -> Self {
        Self {
            max_block_bytes: 256 * 1024,
            max_bytes_per_session: 4 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeResponse {
    pub status: u16,
    pub content_range: String,
    pub body: Vec<u8>,
}

pub trait RangeTransport {
    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError>;
}
