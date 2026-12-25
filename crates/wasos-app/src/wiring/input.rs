use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_input(&self) -> Result<(), DuplicateProvider> {
        self.install_input_backend(
            Box::new(InputAdapter {
                inner: wasos_input::InputRouter::default(),
            }),
            wasos_input::InputRouter::default(),
        )
    }

    pub fn install_input_with_limits(
        &self,
        limits: wasos_protocol::InputLimits,
    ) -> Result<(), wasos_protocol::InputError> {
        let router = wasos_input::InputRouter::with_limits(limits)?;
        let provider = wasos_input::InputRouter::with_limits(limits)?;
        self.install_input_backend(Box::new(InputAdapter { inner: router }), provider)
            .map_err(|_| wasos_protocol::InputError::Unavailable)
    }
}

struct InputAdapter {
    inner: wasos_input::InputRouter,
}

impl crate::InputBackend for InputAdapter {
    fn focus(&self) -> wasos_protocol::FocusTarget {
        self.inner.focus()
    }

    fn total_queued(&self) -> usize {
        self.inner.total_queued()
    }

    fn queued_for(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.queued_for(session)
    }

    fn focus_session(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.focus_session(session)
    }

    fn clear_focus(&mut self) {
        self.inner.clear_focus();
    }

    fn enter_host_dialog(&mut self) {
        self.inner.enter_host_dialog();
    }

    fn leave_host_dialog(&mut self, next: Option<wasos_protocol::SessionId>) {
        self.inner.leave_host_dialog(next);
    }

    fn dispatch(
        &mut self,
        event: wasos_protocol::InputEvent,
    ) -> Result<wasos_protocol::SessionId, wasos_protocol::InputError> {
        self.inner.dispatch(event)
    }

    fn poll(
        &mut self,
        caller: wasos_protocol::SessionId,
    ) -> Result<Option<wasos_protocol::InputEvent>, wasos_protocol::InputError> {
        self.inner.poll(caller)
    }

    fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        self.inner.set_gamepad_states(states);
    }

    fn gamepad_states_for(
        &self,
        caller: wasos_protocol::SessionId,
    ) -> [wasos_protocol::GamepadSnapshot; 4] {
        self.inner.gamepad_states_for(caller)
    }

    fn set_clipboard_limits(
        &mut self,
        limits: wasos_protocol::ClipboardLimits,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.set_clipboard_limits(limits)
    }

    fn read_clipboard(
        &self,
        caller: wasos_protocol::SessionId,
    ) -> Result<String, wasos_protocol::InputError> {
        self.inner.read_clipboard(caller)
    }

    fn write_clipboard(
        &mut self,
        caller: wasos_protocol::SessionId,
        text: &str,
    ) -> Result<(), wasos_protocol::InputError> {
        self.inner.write_clipboard(caller, text)
    }

    fn set_require_clipboard_gesture(&mut self, required: bool) {
        self.inner.set_require_clipboard_gesture(required);
    }

    fn arm_clipboard_gesture(&mut self, session: wasos_protocol::SessionId) {
        self.inner.arm_clipboard_gesture(session);
    }

    fn clear_clipboard_gesture(&mut self) {
        self.inner.clear_clipboard_gesture();
    }

    fn consume_clipboard_gesture(&mut self, caller: wasos_protocol::SessionId) -> bool {
        self.inner.consume_clipboard_gesture(caller)
    }

    fn read_clipboard_with_gesture(
        &mut self,
        caller: wasos_protocol::SessionId,
    ) -> Result<String, wasos_protocol::InputError> {
        self.inner.read_clipboard_with_gesture(caller)
    }

    fn take_clipboard_dirty(&mut self) -> Option<String> {
        self.inner.take_clipboard_dirty()
    }

    fn host_set_clipboard(&mut self, text: &str) -> Result<(), wasos_protocol::InputError> {
        self.inner.host_set_clipboard(text)
    }

    fn host_clipboard_text(&self) -> Option<&str> {
        self.inner.host_clipboard_text()
    }

    fn host_clear_clipboard(&mut self) {
        self.inner.host_clear_clipboard();
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
