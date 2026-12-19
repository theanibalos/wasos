use super::{Active, Host, Job, Outcome};
use std::sync::mpsc;
use wasos_protocol::{
    DuplicateProvider, Provider, Rect, SessionId, ShellError, TabId, VerifiedOrigin,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeSnapshot {
    pub active_tab: Option<TabId>,
    pub origin: Option<VerifiedOrigin>,
    pub untrusted_title: String,
    pub bounds: Rect,
}

#[allow(dead_code)]
pub(crate) trait ShellBackend {
    fn open_tab(&mut self, session: SessionId, origin: VerifiedOrigin)
    -> Result<TabId, ShellError>;
    fn activate_tab(&mut self, id: TabId) -> Result<(), ShellError>;
    fn close_tab(&mut self, id: TabId) -> Option<SessionId>;
    fn close_all(&mut self) -> Vec<SessionId>;
    fn session_of(&self, id: TabId) -> Result<SessionId, ShellError>;
    fn active_id(&self) -> Option<TabId>;
    fn set_untrusted_title(&mut self, id: TabId, raw: &str) -> Result<(), ShellError>;
    fn request_surface(&self, id: TabId, requested: Rect) -> Result<Rect, ShellError>;
    fn indicator(&self) -> ChromeSnapshot;
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_shell_backend(
        &self,
        backend: Box<dyn ShellBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.shell.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.shell.replace(Some((id, backend)));
        Ok(())
    }

    pub fn open_tab(&self, origin: VerifiedOrigin) -> Result<TabId, ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let mut port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(ShellError::Unavailable)?;
        let id = port.id();
        match backend.open_tab(id, origin) {
            Ok(tab_id) => {
                self.sessions.borrow_mut().insert(
                    id.0,
                    Active {
                        port,
                        control: None,
                        replies: None,
                    },
                );
                drop(shell);
                self.sync_input_focus(Some(id));
                Ok(tab_id)
            }
            Err(err) => {
                self.kernel.borrow_mut().close_session(&mut port);
                Err(err)
            }
        }
    }

    pub fn open_tab_job(&self, origin: VerifiedOrigin) -> Result<(TabId, Job), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let worker = self.worker.borrow();
        let (_, launch) = worker.as_ref().ok_or(ShellError::Unavailable)?;
        let mut port = self
            .kernel
            .borrow_mut()
            .open_session()
            .ok_or(ShellError::Unavailable)?;
        let (executor, mut control) = launch();
        let (reply, replies) = mpsc::sync_channel(1);
        let id = port.id();
        match backend.open_tab(id, origin) {
            Ok(tab_id) => {
                self.sessions.borrow_mut().insert(
                    id.0,
                    Active {
                        port,
                        control: Some(control),
                        replies: Some(replies),
                    },
                );
                drop(shell);
                self.sync_input_focus(Some(id));
                Ok((tab_id, Job { executor, reply }))
            }
            Err(err) => {
                self.kernel.borrow_mut().close_session(&mut port);
                control.stop();
                Err(err)
            }
        }
    }

    pub fn take_tab_result(&self, id: TabId) -> Result<Option<Outcome>, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        let sid = backend.session_of(id)?;
        let sessions = self.sessions.borrow();
        let Some(active) = sessions.get(&sid.0) else {
            return Ok(None);
        };
        Ok(active.replies.as_ref().and_then(|rx| rx.try_recv().ok()))
    }

    pub fn activate_tab(&self, id: TabId) -> Result<(), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        backend.activate_tab(id)?;
        let sid = backend.session_of(id)?;
        drop(shell);
        self.sync_input_focus(Some(sid));
        Ok(())
    }

    pub fn close_tab(&self, id: TabId) -> Result<bool, ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        let Some(sid) = backend.close_tab(id) else {
            return Ok(false);
        };
        drop(shell);
        if let Some(active) = self.sessions.borrow_mut().remove(&sid.0) {
            self.close(active);
        }
        let next_sid = self
            .shell
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.active_id().and_then(|next| b.session_of(next).ok()));
        self.sync_input_focus(next_sid);
        Ok(true)
    }

    pub fn active_tab_id(&self) -> Result<Option<TabId>, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        Ok(backend.active_id())
    }

    pub fn chrome_indicator(&self) -> Result<ChromeSnapshot, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        Ok(backend.indicator())
    }

    pub fn set_tab_title(&self, id: TabId, raw: &str) -> Result<(), ShellError> {
        let mut shell = self.shell.borrow_mut();
        let (_, backend) = shell.as_mut().ok_or(ShellError::Unavailable)?;
        backend.set_untrusted_title(id, raw)
    }

    pub fn request_tab_surface(&self, id: TabId, requested: Rect) -> Result<Rect, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        backend.request_surface(id, requested)
    }

    pub fn tab_session(&self, id: TabId) -> Result<SessionId, ShellError> {
        let shell = self.shell.borrow();
        let (_, backend) = shell.as_ref().ok_or(ShellError::Unavailable)?;
        backend.session_of(id)
    }

    pub fn remove_shell(&self) -> bool {
        let Some((id, mut backend)) = self.shell.take() else {
            return false;
        };
        let session_ids = backend.close_all();
        let removed = self.kernel.borrow_mut().unregister(id);
        for sid in session_ids {
            if let Some(active) = self.sessions.borrow_mut().remove(&sid.0) {
                self.close(active);
            }
        }
        removed
    }
}
