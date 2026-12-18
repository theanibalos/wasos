use crate::{SHELL_PROVIDER_ID, Tab, TabManager, TabState};
use wasos_protocol::{Provider, Rect, SessionId, ShellError, TabId, VerifiedOrigin};

pub const DEFAULT_CHROME_HEIGHT: u32 = 48;
pub const MIN_CHROME_HEIGHT: u32 = 24;
const MIN_CONTENT_HEIGHT: u32 = 1;

/// Partición geométrica inmutable en banda reservada del host y área de contenido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    window: Rect,
    chrome: Rect,
    content: Rect,
}

impl Layout {
    pub fn new(width: u32, height: u32, chrome_height: u32) -> Result<Self, ShellError> {
        if chrome_height < MIN_CHROME_HEIGHT {
            return Err(ShellError::InvalidGeometry);
        }
        let window = Rect::new(0, 0, width, height).ok_or(ShellError::InvalidGeometry)?;
        let content_height = height
            .checked_sub(chrome_height)
            .filter(|&h| h >= MIN_CONTENT_HEIGHT)
            .ok_or(ShellError::InvalidGeometry)?;
        let chrome = Rect::new(0, 0, width, chrome_height).ok_or(ShellError::InvalidGeometry)?;
        let content = Rect::new(0, chrome_height, width, content_height)
            .ok_or(ShellError::InvalidGeometry)?;
        Ok(Self {
            window,
            chrome,
            content,
        })
    }

    pub fn window(&self) -> Rect {
        self.window
    }

    pub fn chrome(&self) -> Rect {
        self.chrome
    }

    pub fn content(&self) -> Rect {
        self.content
    }

    pub fn validate_guest_surface(&self, requested: Rect) -> Result<Rect, ShellError> {
        if self.chrome.intersects(requested) {
            return Err(ShellError::ChromeOverlap);
        }
        if !self.content.contains(requested) {
            return Err(ShellError::InvalidGeometry);
        }
        Ok(requested)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeIndicator {
    pub active_tab: Option<TabId>,
    pub origin: Option<VerifiedOrigin>,
    pub untrusted_title: String,
    pub bounds: Rect,
}

pub struct Shell {
    tabs: TabManager,
    layout: Layout,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new(Layout::new(800, 600, DEFAULT_CHROME_HEIGHT).expect("layout por defecto"))
    }
}

impl Provider for Shell {
    fn id(&self) -> u64 {
        SHELL_PROVIDER_ID
    }

    fn stop(&mut self) {
        let _ = self.close_all();
    }
}

impl Shell {
    pub fn new(layout: Layout) -> Self {
        Self {
            tabs: TabManager::new(),
            layout,
        }
    }

    pub fn with_limit(layout: Layout, max_tabs: usize) -> Self {
        Self {
            tabs: TabManager::with_limit(max_tabs),
            layout,
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        chrome_height: u32,
    ) -> Result<Layout, ShellError> {
        let next = Layout::new(width, height, chrome_height)?;
        self.layout = next;
        Ok(next)
    }

    pub fn open_tab(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
    ) -> Result<TabId, ShellError> {
        self.tabs.open(session, origin)
    }

    pub fn activate_tab(&mut self, id: TabId) -> Result<(), ShellError> {
        self.tabs.activate(id)
    }

    pub fn close_tab(&mut self, id: TabId) -> Option<SessionId> {
        self.tabs.close(id)
    }

    pub fn close_all(&mut self) -> Vec<SessionId> {
        self.tabs.close_all()
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.active()
    }

    pub fn tab(&self, id: TabId) -> Result<&Tab, ShellError> {
        self.tabs.get(id)
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.tabs.active_id()
    }

    pub fn tab_state(&self, id: TabId) -> Option<TabState> {
        self.tabs.state(id)
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn set_untrusted_title(&mut self, id: TabId, raw: &str) -> Result<(), ShellError> {
        self.tabs.set_untrusted_title(id, raw)
    }

    pub fn request_surface(&self, id: TabId, requested: Rect) -> Result<Rect, ShellError> {
        let _ = self.tabs.get(id)?;
        let validated = self.layout.validate_guest_surface(requested)?;
        if self.tabs.active_id() != Some(id) {
            return Err(ShellError::InvalidGeometry);
        }
        Ok(validated)
    }

    pub fn indicator(&self) -> ChromeIndicator {
        match self.tabs.active() {
            Some(tab) => ChromeIndicator {
                active_tab: Some(tab.id()),
                origin: Some(tab.origin().clone()),
                untrusted_title: tab.untrusted_title().to_owned(),
                bounds: self.layout.chrome(),
            },
            None => ChromeIndicator {
                active_tab: None,
                origin: None,
                untrusted_title: String::new(),
                bounds: self.layout.chrome(),
            },
        }
    }
}
