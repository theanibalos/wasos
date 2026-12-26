use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_shell(&self) -> Result<(), DuplicateProvider> {
        self.install_shell_backend(
            Box::new(ShellAdapter {
                inner: wasos_shell::Shell::default(),
            }),
            wasos_shell::Shell::default(),
        )
    }
}

struct ShellAdapter {
    inner: wasos_shell::Shell,
}

impl crate::ShellBackend for ShellAdapter {
    fn open_tab(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
    ) -> Result<wasos_protocol::TabId, wasos_protocol::ShellError> {
        self.inner.open_tab(session, origin)
    }

    fn activate_tab(
        &mut self,
        id: wasos_protocol::TabId,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.activate_tab(id)
    }

    fn close_tab(&mut self, id: wasos_protocol::TabId) -> Option<wasos_protocol::SessionId> {
        self.inner.close_tab(id)
    }

    fn close_all(&mut self) -> Vec<wasos_protocol::SessionId> {
        self.inner.close_all()
    }

    fn session_of(
        &self,
        id: wasos_protocol::TabId,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::ShellError> {
        self.inner.tab(id).map(|tab| tab.session())
    }

    fn active_id(&self) -> Option<wasos_protocol::TabId> {
        self.inner.active_id()
    }

    fn set_untrusted_title(
        &mut self,
        id: wasos_protocol::TabId,
        raw: &str,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.set_untrusted_title(id, raw)
    }

    fn request_surface(
        &self,
        id: wasos_protocol::TabId,
        requested: wasos_protocol::Rect,
    ) -> Result<wasos_protocol::Rect, wasos_protocol::ShellError> {
        self.inner.request_surface(id, requested)
    }

    fn indicator(&self) -> crate::ChromeSnapshot {
        let ind = self.inner.indicator();
        crate::ChromeSnapshot {
            active_tab: ind.active_tab,
            origin: ind.origin,
            untrusted_title: ind.untrusted_title,
            bounds: ind.bounds,
        }
    }
}
