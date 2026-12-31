use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_shell(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_shell::Shell::default());
        self.install_shell_backend(Box::new(ShellAdapter { inner }), provider)
    }
}

struct ShellAdapter {
    inner: Rc<RefCell<wasos_shell::Shell>>,
}

impl crate::ShellBackend for ShellAdapter {
    fn open_tab(
        &mut self,
        session: wasos_protocol::SessionId,
        origin: wasos_protocol::VerifiedOrigin,
    ) -> Result<wasos_protocol::TabId, wasos_protocol::ShellError> {
        self.inner.borrow_mut().open_tab(session, origin)
    }

    fn activate_tab(
        &mut self,
        id: wasos_protocol::TabId,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.borrow_mut().activate_tab(id)
    }

    fn close_tab(&mut self, id: wasos_protocol::TabId) -> Option<wasos_protocol::SessionId> {
        self.inner.borrow_mut().close_tab(id)
    }

    fn close_all(&mut self) -> Vec<wasos_protocol::SessionId> {
        self.inner.borrow_mut().close_all()
    }

    fn session_of(
        &self,
        id: wasos_protocol::TabId,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::ShellError> {
        self.inner.borrow().tab(id).map(|tab| tab.session())
    }

    fn active_id(&self) -> Option<wasos_protocol::TabId> {
        self.inner.borrow().active_id()
    }

    fn set_untrusted_title(
        &mut self,
        id: wasos_protocol::TabId,
        raw: &str,
    ) -> Result<(), wasos_protocol::ShellError> {
        self.inner.borrow_mut().set_untrusted_title(id, raw)
    }

    fn request_surface(
        &self,
        id: wasos_protocol::TabId,
        requested: wasos_protocol::Rect,
    ) -> Result<wasos_protocol::Rect, wasos_protocol::ShellError> {
        self.inner.borrow().request_surface(id, requested)
    }

    fn indicator(&self) -> crate::ChromeSnapshot {
        let ind = self.inner.borrow().indicator();
        crate::ChromeSnapshot {
            active_tab: ind.active_tab,
            origin: ind.origin,
            untrusted_title: ind.untrusted_title,
            bounds: ind.bounds,
        }
    }
}
