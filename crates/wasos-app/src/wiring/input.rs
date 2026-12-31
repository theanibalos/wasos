use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_input(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_input::InputRouter::default());
        self.install_input_backend(
            Box::new(InputAdapter {
                inner,
                host_clipboard: None,
            }),
            provider,
        )
    }

    pub fn install_input_with_limits(
        &self,
        limits: wasos_protocol::InputLimits,
    ) -> Result<(), wasos_protocol::InputError> {
        let (inner, provider) = SharedProvider::new(wasos_input::InputRouter::with_limits(limits)?);
        self.install_input_backend(
            Box::new(InputAdapter {
                inner,
                host_clipboard: None,
            }),
            provider,
        )
        .map_err(|_| wasos_protocol::InputError::Unavailable)
    }
}

struct InputAdapter {
    inner: Rc<RefCell<wasos_input::InputRouter>>,
    host_clipboard: Option<String>,
}

impl crate::InputBackend for InputAdapter {
    fn focus(&self) -> wasos_protocol::FocusTarget {
        self.inner.borrow().focus()
    }

    fn total_queued(&self) -> usize {
        self.inner.borrow().total_queued()
    }

    fn queued_for(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.borrow().queued_for(session)
    }

    fn focus_session(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.borrow_mut().focus_session(session)
    }

    fn clear_focus(&mut self) {
        self.inner.borrow_mut().clear_focus();
    }

    fn enter_host_dialog(&mut self) {
        self.inner.borrow_mut().enter_host_dialog();
    }

    fn leave_host_dialog(&mut self, next: Option<wasos_protocol::SessionId>) {
        self.inner.borrow_mut().leave_host_dialog(next);
    }

    fn dispatch(
        &mut self,
        event: wasos_protocol::InputEvent,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::InputError> {
        self.inner.borrow_mut().dispatch(event)
    }

    fn poll(
        &mut self,
        caller: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::InputEvent>, wasos_protocol::InputError> {
        self.inner.borrow_mut().poll(caller)
    }

    fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        self.inner.borrow_mut().set_gamepad_states(states);
    }

    fn gamepad_states_for(
        &self,
        caller: wasos_protocol::SessionId,
    ) -> [wasos_protocol::GamepadSnapshot; 4] {
        self.inner.borrow().gamepad_states_for(caller)
    }

    fn set_clipboard_limits(
        &mut self,
        limits: wasos_protocol::ClipboardLimits,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.borrow_mut().set_clipboard_limits(limits)
    }

    fn read_clipboard(
        &self,
        caller: wasos_protocol::SessionId,
    ) -> Result<String, wasos_protocol::InputError> {
        self.inner.borrow().read_clipboard(caller)
    }

    fn write_clipboard(
        &mut self,
        caller: wasos_protocol::SessionId,
        text: &str,
    ) -> Result<(), wasos_protocol::InputError> {
        let mut inner = self.inner.borrow_mut();
        inner.write_clipboard(caller, text)?;
        self.host_clipboard = inner.host_clipboard_text().map(str::to_owned);
        Ok(())
    }

    fn set_require_clipboard_gesture(&mut self, required: bool) {
        self.inner
            .borrow_mut()
            .set_require_clipboard_gesture(required);
    }

    fn arm_clipboard_gesture(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().arm_clipboard_gesture(session);
    }

    fn clear_clipboard_gesture(&mut self) {
        self.inner.borrow_mut().clear_clipboard_gesture();
    }

    fn consume_clipboard_gesture(&mut self, caller: wasos_protocol::SessionId) -> bool {
        self.inner.borrow_mut().consume_clipboard_gesture(caller)
    }

    fn read_clipboard_with_gesture(
        &mut self,
        caller: wasos_protocol::SessionId,
    ) -> Result<String, wasos_protocol::InputError> {
        self.inner.borrow_mut().read_clipboard_with_gesture(caller)
    }

    fn take_clipboard_dirty(&mut self) -> Option<String> {
        self.inner.borrow_mut().take_clipboard_dirty()
    }

    fn host_set_clipboard(&mut self, text: &str) -> Result<(), wasos_protocol::InputError> {
        let mut inner = self.inner.borrow_mut();
        inner.host_set_clipboard(text)?;
        self.host_clipboard = inner.host_clipboard_text().map(str::to_owned);
        Ok(())
    }

    fn host_clipboard_text(&self) -> Option<&str> {
        self.host_clipboard.as_deref()
    }

    fn host_clear_clipboard(&mut self) {
        self.inner.borrow_mut().host_clear_clipboard();
        self.host_clipboard = None;
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        let mut inner = self.inner.borrow_mut();
        inner.close_session(session);
        self.host_clipboard = inner.host_clipboard_text().map(str::to_owned);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
        self.host_clipboard = None;
    }
}
