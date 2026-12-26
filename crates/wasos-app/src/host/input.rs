use super::{Host, TurnActivation};
use std::cell::RefCell;
use wasos_protocol::{
    ClipboardBridge, ClipboardLimits, DuplicateProvider, FocusTarget, InputError, InputEvent,
    Provider, SessionId, ShellError, TabId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStats {
    pub focus: FocusTarget,
    pub total_queued: usize,
}

#[allow(dead_code)]
pub(crate) trait InputBackend {
    fn focus(&self) -> FocusTarget;
    fn total_queued(&self) -> usize;
    fn queued_for(&self, session: SessionId) -> usize;
    fn focus_session(&mut self, session: SessionId) -> Result<(), InputError>;
    fn clear_focus(&mut self);
    fn enter_host_dialog(&mut self);
    fn leave_host_dialog(&mut self, next: Option<SessionId>);
    fn dispatch(&mut self, event: InputEvent) -> Result<SessionId, InputError>;
    fn poll(&mut self, caller: SessionId) -> Result<Option<InputEvent>, InputError>;
    fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]);
    fn gamepad_states_for(&self, caller: SessionId) -> [wasos_protocol::GamepadSnapshot; 4];
    fn set_clipboard_limits(&mut self, limits: ClipboardLimits) -> Result<(), InputError>;
    fn read_clipboard(&self, caller: SessionId) -> Result<String, InputError>;
    fn write_clipboard(&mut self, caller: SessionId, text: &str) -> Result<(), InputError>;
    fn set_require_clipboard_gesture(&mut self, required: bool);
    fn arm_clipboard_gesture(&mut self, session: SessionId);
    fn clear_clipboard_gesture(&mut self);
    fn consume_clipboard_gesture(&mut self, caller: SessionId) -> bool;
    fn read_clipboard_with_gesture(&mut self, caller: SessionId) -> Result<String, InputError>;
    fn take_clipboard_dirty(&mut self) -> Option<String>;
    fn host_set_clipboard(&mut self, text: &str) -> Result<(), InputError>;
    fn host_clipboard_text(&self) -> Option<&str>;
    fn host_clear_clipboard(&mut self);
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

pub(super) struct HostClipboardBridge<'a> {
    pub(super) input: &'a mut dyn InputBackend,
    pub(super) activation: &'a RefCell<TurnActivation>,
}

impl ClipboardBridge for HostClipboardBridge<'_> {
    fn read_text(&self, session: SessionId) -> Result<String, InputError> {
        match self.input.focus() {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::Session(sid) if sid == session => {}
            FocusTarget::None | FocusTarget::Session(_) => return Err(InputError::NotFocused),
        }
        if !self.activation.borrow_mut().consume(session) {
            return Err(InputError::NotFocused);
        }
        self.input.read_clipboard(session)
    }

    fn write_text(&mut self, session: SessionId, text: &str) -> Result<(), InputError> {
        match self.input.focus() {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::Session(sid) if sid == session => {}
            FocusTarget::None | FocusTarget::Session(_) => return Err(InputError::NotFocused),
        }
        if !self.activation.borrow_mut().consume(session) {
            return Err(InputError::NotFocused);
        }
        self.input.write_clipboard(session, text)
    }
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_input_backend(
        &self,
        backend: Box<dyn InputBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.input.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.input.replace(Some((id, backend)));
        Ok(())
    }

    pub(super) fn session_has_activation_focus(&self, session: SessionId) -> bool {
        match self.input.borrow().as_ref() {
            Some((_, backend)) => backend.focus() == FocusTarget::Session(session),
            None => true,
        }
    }

    pub(super) fn sync_input_focus(&self, next: Option<SessionId>) {
        self.turn_activation.borrow_mut().clear();
        if let Some((_, backend)) = self.input.borrow_mut().as_mut()
            && backend.focus() != FocusTarget::HostDialog
        {
            match next {
                Some(sid) => {
                    let _ = backend.focus_session(sid);
                }
                None => backend.clear_focus(),
            }
        }
    }

    pub fn input_stats(&self) -> Result<InputStats, InputError> {
        let input = self.input.borrow();
        let (_, backend) = input.as_ref().ok_or(InputError::Unavailable)?;
        Ok(InputStats {
            focus: backend.focus(),
            total_queued: backend.total_queued(),
        })
    }

    pub fn input_queued_for(&self, session: SessionId) -> Result<usize, InputError> {
        let input = self.input.borrow();
        let (_, backend) = input.as_ref().ok_or(InputError::Unavailable)?;
        Ok(backend.queued_for(session))
    }

    pub fn focus_session(&self, session: SessionId) -> Result<(), InputError> {
        self.turn_activation.borrow_mut().clear();
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(InputError::NotFocused);
        }
        backend.focus_session(session)
    }

    pub fn clear_input_focus(&self) -> Result<(), InputError> {
        self.turn_activation.borrow_mut().clear();
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.clear_focus();
        Ok(())
    }

    pub fn enter_host_dialog(&self) -> Result<(), InputError> {
        self.turn_activation.borrow_mut().clear();
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.enter_host_dialog();
        Ok(())
    }

    pub fn leave_host_dialog(&self) -> Result<(), InputError> {
        let next_sid = self
            .shell
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.active_id().and_then(|id| b.session_of(id).ok()));
        self.leave_host_dialog_to(next_sid)
    }

    pub fn leave_host_dialog_to(&self, next: Option<SessionId>) -> Result<(), InputError> {
        self.turn_activation.borrow_mut().clear();
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.leave_host_dialog(next);
        Ok(())
    }

    pub fn dispatch_input(&self, event: InputEvent) -> Result<SessionId, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.dispatch(event)
    }

    pub fn poll_input(&self, caller: SessionId) -> Result<Option<InputEvent>, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.poll(caller)
    }

    pub fn set_gamepad_states(&self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        if let Some((_, backend)) = self.input.borrow_mut().as_mut() {
            backend.set_gamepad_states(states);
        }
    }

    pub fn gamepad_states_for(&self, caller: SessionId) -> [wasos_protocol::GamepadSnapshot; 4] {
        self.input.borrow().as_ref().map_or(
            [wasos_protocol::GamepadSnapshot::empty(); 4],
            |(_, backend)| backend.gamepad_states_for(caller),
        )
    }

    pub fn poll_tab_input(&self, tab: TabId) -> Result<Option<InputEvent>, InputError> {
        if self.input.borrow().is_none() {
            return Err(InputError::Unavailable);
        }
        let sid = {
            let shell = self.shell.borrow();
            let (_, backend) = shell.as_ref().ok_or(InputError::Unavailable)?;
            backend.session_of(tab).map_err(|err| match err {
                ShellError::TabNotFound | ShellError::TabClosed => InputError::NotFocused,
                _ => InputError::Unavailable,
            })?
        };
        self.poll_input(sid)
    }

    pub fn set_clipboard_limits(&self, limits: ClipboardLimits) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.set_clipboard_limits(limits)
    }

    pub fn set_require_clipboard_gesture(&self, required: bool) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.set_require_clipboard_gesture(required);
        Ok(())
    }

    pub fn arm_clipboard_gesture(&self, session: SessionId) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.arm_clipboard_gesture(session);
        Ok(())
    }

    pub fn clear_clipboard_gesture(&self) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.clear_clipboard_gesture();
        Ok(())
    }

    pub fn consume_clipboard_gesture(&self, caller: SessionId) -> Result<bool, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        Ok(backend.consume_clipboard_gesture(caller))
    }

    pub fn read_clipboard_with_gesture(&self, caller: SessionId) -> Result<String, InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.read_clipboard_with_gesture(caller)
    }

    pub fn write_clipboard_for_session(
        &self,
        caller: SessionId,
        text: &str,
    ) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.write_clipboard(caller, text)
    }

    pub fn take_clipboard_dirty(&self) -> Option<String> {
        let mut input = self.input.borrow_mut();
        input.as_mut()?.1.take_clipboard_dirty()
    }

    pub fn host_set_clipboard(&self, text: &str) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.host_set_clipboard(text)
    }

    pub fn host_clipboard_text(&self) -> Result<Option<String>, InputError> {
        let input = self.input.borrow();
        let (_, backend) = input.as_ref().ok_or(InputError::Unavailable)?;
        Ok(backend.host_clipboard_text().map(str::to_owned))
    }

    pub fn host_clear_clipboard(&self) -> Result<(), InputError> {
        let mut input = self.input.borrow_mut();
        let (_, backend) = input.as_mut().ok_or(InputError::Unavailable)?;
        backend.host_clear_clipboard();
        Ok(())
    }

    pub fn remove_input(&self) -> bool {
        self.turn_activation.borrow_mut().clear();
        let Some((id, mut backend)) = self.input.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
