pub const MAX_UNTRUSTED_LABEL: usize = 128;
pub const DEFAULT_BACKGROUND_THROTTLE_MS: u64 = 1_000;
pub const MAX_BACKGROUND_THROTTLE_MS: u64 = 60_000;

/// Identificador monotónico de una pestaña asignado exclusivamente por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum ShellError {
    InvalidOrigin,
    InvalidGeometry,
    InvalidPolicy,
    TabLimitReached,
    TabNotFound,
    TabClosed,
    ChromeOverlap,
    Unavailable,
}

/// Política del host para pestañas en segundo plano (sin autoridad del guest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundTabPolicy {
    Pause,
    Throttle { interval_ms: u64 },
}

impl BackgroundTabPolicy {
    pub const fn validate(self) -> Result<(), ShellError> {
        match self {
            Self::Pause => Ok(()),
            Self::Throttle { interval_ms } => {
                if interval_ms == 0 || interval_ms > MAX_BACKGROUND_THROTTLE_MS {
                    Err(ShellError::InvalidPolicy)
                } else {
                    Ok(())
                }
            }
        }
    }
}

/// Planificador determinista de ejecución para pestañas activas y en segundo plano.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundTabScheduler {
    policy: BackgroundTabPolicy,
    last_step_ms: std::collections::BTreeMap<TabId, u64>,
    pinned_tabs: std::collections::BTreeSet<TabId>,
}

impl BackgroundTabScheduler {
    pub fn new(policy: BackgroundTabPolicy) -> Result<Self, ShellError> {
        policy.validate()?;
        Ok(Self {
            policy,
            last_step_ms: std::collections::BTreeMap::new(),
            pinned_tabs: std::collections::BTreeSet::new(),
        })
    }

    pub const fn policy(&self) -> BackgroundTabPolicy {
        self.policy
    }

    pub fn set_pinned(&mut self, tab: TabId, pinned: bool) {
        if pinned {
            self.pinned_tabs.insert(tab);
        } else {
            self.pinned_tabs.remove(&tab);
        }
    }

    pub fn toggle_pinned(&mut self, tab: TabId) -> bool {
        if self.pinned_tabs.remove(&tab) {
            false
        } else {
            self.pinned_tabs.insert(tab);
            true
        }
    }

    pub fn is_pinned(&self, tab: TabId) -> bool {
        self.pinned_tabs.contains(&tab)
    }

    pub fn has_pinned(&self) -> bool {
        !self.pinned_tabs.is_empty()
    }

    pub fn has_other_pinned(&self, active: TabId) -> bool {
        self.pinned_tabs.iter().any(|&id| id != active)
    }

    pub fn should_step(&mut self, tab: TabId, is_active: bool, now_ms: u64) -> bool {
        if is_active || self.pinned_tabs.contains(&tab) {
            self.last_step_ms.insert(tab, now_ms);
            return true;
        }
        match self.policy {
            BackgroundTabPolicy::Pause => false,
            BackgroundTabPolicy::Throttle { interval_ms } => match self.last_step_ms.get(&tab) {
                None => {
                    self.last_step_ms.insert(tab, now_ms);
                    true
                }
                Some(&last) => {
                    if now_ms < last || now_ms - last < interval_ms {
                        false
                    } else {
                        self.last_step_ms.insert(tab, now_ms);
                        true
                    }
                }
            },
        }
    }

    pub fn forget_tab(&mut self, tab: TabId) {
        self.last_step_ms.remove(&tab);
        self.pinned_tabs.remove(&tab);
    }

    pub fn clear(&mut self) {
        self.last_step_ms.clear();
        self.pinned_tabs.clear();
    }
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

    pub fn http_loopback(host: &str, port: Option<u16>) -> Result<Self, ShellError> {
        if port == Some(0) || !matches!(host, "localhost" | "127.0.0.1") {
            return Err(ShellError::InvalidOrigin);
        }
        let text = match port {
            None | Some(80) => format!("http://{host}"),
            Some(p) => format!("http://{host}:{p}"),
        };
        Ok(Self { text, local: true })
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

pub(crate) fn is_disallowed_format_or_control(c: char) -> bool {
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
