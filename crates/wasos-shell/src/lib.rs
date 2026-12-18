//! Shell y gestor de pestañas de WasOS.

mod chrome;
pub use chrome::{ChromeIndicator, DEFAULT_CHROME_HEIGHT, Layout, MIN_CHROME_HEIGHT, Shell};
use wasos_protocol::{SessionId, ShellError, TabId, VerifiedOrigin, sanitize_untrusted_label};

pub const DEFAULT_MAX_TABS: usize = 16;
pub const SHELL_PROVIDER_ID: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabState {
    Active,
    Background,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    id: TabId,
    session: SessionId,
    origin: VerifiedOrigin,
    untrusted_title: String,
}

impl Tab {
    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn session(&self) -> SessionId {
        self.session
    }

    pub fn origin(&self) -> &VerifiedOrigin {
        &self.origin
    }

    pub fn untrusted_title(&self) -> &str {
        &self.untrusted_title
    }
}

pub struct TabManager {
    max_tabs: usize,
    next_id: u64,
    tabs: Vec<Tab>,
    active: Option<TabId>,
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TabManager {
    pub fn new() -> Self {
        Self::with_limit(DEFAULT_MAX_TABS)
    }

    pub fn with_limit(max_tabs: usize) -> Self {
        Self {
            max_tabs,
            next_id: 1,
            tabs: Vec::new(),
            active: None,
        }
    }

    pub fn limit(&self) -> usize {
        self.max_tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        let id = self.active?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn open(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
    ) -> Result<TabId, ShellError> {
        if self.tabs.len() >= self.max_tabs {
            return Err(ShellError::TabLimitReached);
        }
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(ShellError::TabLimitReached)?;
        let id = TabId(self.next_id);
        self.next_id = next;
        self.tabs.push(Tab {
            id,
            session,
            origin,
            untrusted_title: String::new(),
        });
        self.active = Some(id);
        Ok(id)
    }

    pub fn set_untrusted_title(&mut self, id: TabId, raw: &str) -> Result<(), ShellError> {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.untrusted_title = sanitize_untrusted_label(raw);
            return Ok(());
        }
        if id.0 >= 1 && id.0 < self.next_id {
            Err(ShellError::TabClosed)
        } else {
            Err(ShellError::TabNotFound)
        }
    }

    pub fn get(&self, id: TabId) -> Result<&Tab, ShellError> {
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) {
            return Ok(tab);
        }
        if id.0 >= 1 && id.0 < self.next_id {
            Err(ShellError::TabClosed)
        } else {
            Err(ShellError::TabNotFound)
        }
    }

    pub fn state(&self, id: TabId) -> Option<TabState> {
        if self.tabs.iter().any(|tab| tab.id == id) {
            if self.active == Some(id) {
                Some(TabState::Active)
            } else {
                Some(TabState::Background)
            }
        } else if id.0 >= 1 && id.0 < self.next_id {
            Some(TabState::Closed)
        } else {
            None
        }
    }

    pub fn activate(&mut self, id: TabId) -> Result<(), ShellError> {
        let _ = self.get(id)?;
        self.active = Some(id);
        Ok(())
    }

    pub fn close(&mut self, id: TabId) -> Option<SessionId> {
        let pos = self.tabs.iter().position(|tab| tab.id == id)?;
        let tab = self.tabs.remove(pos);
        if self.active == Some(id) {
            self.active = self.tabs.last().map(|t| t.id);
        }
        Some(tab.session)
    }

    pub fn close_all(&mut self) -> Vec<SessionId> {
        self.active = None;
        self.tabs.drain(..).map(|tab| tab.session).collect()
    }
}
