//! Enrutamiento acotado de eventos de entrada por foco de WasOS.

use std::collections::{BTreeMap, VecDeque};
use wasos_protocol::{
    ClipboardLimits, FocusTarget, GamepadEvent, GamepadSnapshot, InputError, InputEvent,
    InputLimits, Provider, SessionId, validate_clipboard_text,
};

pub const INPUT_PROVIDER_ID: u64 = 8;

/// Enrutador de eventos de teclado, puntero y texto ligado exclusivamente al foco activo.
pub struct InputRouter {
    limits: InputLimits,
    clipboard_limits: ClipboardLimits,
    clipboard: Option<String>,
    clipboard_dirty: bool,
    clipboard_gesture: Option<SessionId>,
    require_clipboard_gesture: bool,
    focus: FocusTarget,
    queues: BTreeMap<u64, VecDeque<InputEvent>>,
    total_queued: usize,
    gamepad_states: [GamepadSnapshot; 4],
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for InputRouter {
    fn id(&self) -> u64 {
        INPUT_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl InputRouter {
    pub fn new() -> Self {
        Self {
            limits: InputLimits::default(),
            clipboard_limits: ClipboardLimits::default(),
            clipboard: None,
            clipboard_dirty: false,
            clipboard_gesture: None,
            require_clipboard_gesture: false,
            focus: FocusTarget::None,
            queues: BTreeMap::new(),
            total_queued: 0,
            gamepad_states: [GamepadSnapshot::empty(); 4],
        }
    }

    pub fn with_limits(limits: InputLimits) -> Result<Self, InputError> {
        let validated = InputLimits::new(
            limits.max_queue_per_session,
            limits.max_total_queued,
            limits.max_text_chars,
        )?;
        Ok(Self {
            limits: validated,
            clipboard_limits: ClipboardLimits::default(),
            clipboard: None,
            clipboard_dirty: false,
            clipboard_gesture: None,
            require_clipboard_gesture: false,
            focus: FocusTarget::None,
            queues: BTreeMap::new(),
            total_queued: 0,
            gamepad_states: [GamepadSnapshot::empty(); 4],
        })
    }

    pub fn set_gamepad_states(&mut self, states: [GamepadSnapshot; 4]) {
        self.gamepad_states = states;
    }

    pub fn gamepad_states_for(&self, caller: SessionId) -> [GamepadSnapshot; 4] {
        if self.focus == FocusTarget::Session(caller) {
            self.gamepad_states
        } else {
            [GamepadSnapshot::empty(); 4]
        }
    }

    pub fn set_clipboard_limits(&mut self, limits: ClipboardLimits) -> Result<(), InputError> {
        self.clipboard_limits = ClipboardLimits::new(limits.max_bytes)?;
        if let Some(ref text) = self.clipboard
            && text.len() > self.clipboard_limits.max_bytes
        {
            self.clipboard = None;
        }
        Ok(())
    }

    pub fn set_require_clipboard_gesture(&mut self, required: bool) {
        self.require_clipboard_gesture = required;
        if !required {
            self.clipboard_gesture = None;
        }
    }

    pub fn arm_clipboard_gesture(&mut self, session: SessionId) {
        if self.focus == FocusTarget::Session(session) {
            self.clipboard_gesture = Some(session);
        }
    }

    pub fn clear_clipboard_gesture(&mut self) {
        self.clipboard_gesture = None;
    }

    pub fn consume_clipboard_gesture(&mut self, caller: SessionId) -> bool {
        if self.focus != FocusTarget::Session(caller) {
            self.clipboard_gesture = None;
            return false;
        }
        if self.clipboard_gesture == Some(caller) {
            self.clipboard_gesture = None;
            true
        } else {
            false
        }
    }

    pub fn read_clipboard_with_gesture(&mut self, caller: SessionId) -> Result<String, InputError> {
        match self.focus {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::Session(sid) if sid == caller => {}
            FocusTarget::None | FocusTarget::Session(_) => return Err(InputError::NotFocused),
        }
        if self.require_clipboard_gesture && !self.consume_clipboard_gesture(caller) {
            return Err(InputError::NotFocused);
        }
        Ok(self.clipboard.clone().unwrap_or_default())
    }

    pub fn take_clipboard_dirty(&mut self) -> Option<String> {
        if self.clipboard_dirty {
            self.clipboard_dirty = false;
            self.clipboard.clone()
        } else {
            None
        }
    }

    pub fn read_clipboard(&self, caller: SessionId) -> Result<String, InputError> {
        match self.focus {
            FocusTarget::HostDialog => Err(InputError::HostDialogActive),
            FocusTarget::Session(sid) if sid == caller => {
                if self.require_clipboard_gesture && self.clipboard_gesture != Some(caller) {
                    return Err(InputError::NotFocused);
                }
                Ok(self.clipboard.clone().unwrap_or_default())
            }
            FocusTarget::None | FocusTarget::Session(_) => Err(InputError::NotFocused),
        }
    }

    pub fn write_clipboard(&mut self, caller: SessionId, text: &str) -> Result<(), InputError> {
        match self.focus {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::Session(sid) if sid == caller => {}
            FocusTarget::None | FocusTarget::Session(_) => return Err(InputError::NotFocused),
        }
        if self.require_clipboard_gesture && !self.consume_clipboard_gesture(caller) {
            return Err(InputError::NotFocused);
        }
        validate_clipboard_text(text, self.clipboard_limits.max_bytes)?;
        self.clipboard = Some(text.to_owned());
        self.clipboard_dirty = true;
        Ok(())
    }

    pub fn host_set_clipboard(&mut self, text: &str) -> Result<(), InputError> {
        validate_clipboard_text(text, self.clipboard_limits.max_bytes)?;
        self.clipboard = Some(text.to_owned());
        Ok(())
    }

    pub fn host_clipboard_text(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    pub fn host_clear_clipboard(&mut self) {
        self.clipboard = None;
        self.clipboard_dirty = false;
        self.clipboard_gesture = None;
    }

    pub fn limits(&self) -> InputLimits {
        self.limits
    }

    pub fn focus(&self) -> FocusTarget {
        self.focus
    }

    pub fn total_queued(&self) -> usize {
        self.total_queued
    }

    pub fn queued_for(&self, session: SessionId) -> usize {
        self.queues.get(&session.0).map_or(0, VecDeque::len)
    }

    pub fn focus_session(&mut self, session: SessionId) -> Result<(), InputError> {
        match self.focus {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::Session(prev) if prev != session => {
                self.drop_session_queue(prev);
                self.clipboard_gesture = None;
            }
            FocusTarget::Session(_) | FocusTarget::None => {}
        }
        self.focus = FocusTarget::Session(session);
        Ok(())
    }

    pub fn clear_focus(&mut self) {
        if let FocusTarget::Session(prev) = self.focus {
            self.drop_session_queue(prev);
        }
        self.clipboard_gesture = None;
        self.focus = FocusTarget::None;
    }

    pub fn enter_host_dialog(&mut self) {
        self.queues.clear();
        self.total_queued = 0;
        self.clipboard_gesture = None;
        self.focus = FocusTarget::HostDialog;
    }

    pub fn leave_host_dialog(&mut self, next: Option<SessionId>) {
        if self.focus == FocusTarget::HostDialog {
            self.focus = next.map_or(FocusTarget::None, FocusTarget::Session);
        }
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.drop_session_queue(session);
        if self.clipboard_gesture == Some(session) {
            self.clipboard_gesture = None;
        }
        if self.focus == FocusTarget::Session(session) {
            self.focus = FocusTarget::None;
        }
    }

    pub fn clear_all(&mut self) {
        self.queues.clear();
        self.total_queued = 0;
        self.clipboard = None;
        self.clipboard_dirty = false;
        self.clipboard_gesture = None;
        self.focus = FocusTarget::None;
    }

    pub fn dispatch(&mut self, event: InputEvent) -> Result<SessionId, InputError> {
        let target = match self.focus {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::None => return Err(InputError::NoFocus),
            FocusTarget::Session(sid) => sid,
        };
        event.validate(self.limits.max_text_chars)?;
        match event {
            InputEvent::Gamepad(GamepadEvent::Button {
                pad,
                button,
                pressed,
            }) => {
                if (pad as usize) < 4 {
                    let st = &mut self.gamepad_states[pad as usize];
                    st.connected = true;
                    if button < 32 {
                        let mask = 1u32 << button;
                        if pressed {
                            st.buttons |= mask;
                        } else {
                            st.buttons &= !mask;
                        }
                    }
                }
            }
            InputEvent::Gamepad(GamepadEvent::Axis { pad, axis, value }) => {
                if (pad as usize) < 4 && (axis as usize) < 8 {
                    let st = &mut self.gamepad_states[pad as usize];
                    st.connected = true;
                    st.axes[axis as usize] = value;
                }
                // Coalescer eventos de eje en cola para no desbordar el límite de 64 por ruido.
                if let Some(queue) = self.queues.get_mut(&target.0) {
                    for existing in queue.iter_mut() {
                        if let InputEvent::Gamepad(GamepadEvent::Axis {
                            pad: p,
                            axis: a,
                            value: v,
                        }) = existing
                            && *p == pad
                            && *a == axis
                        {
                            *v = value;
                            return Ok(target);
                        }
                    }
                }
            }
            _ => {}
        }
        if self.total_queued >= self.limits.max_total_queued
            || self.queued_for(target) >= self.limits.max_queue_per_session
        {
            return Err(InputError::QueueFull);
        }
        self.queues.entry(target.0).or_default().push_back(event);
        self.total_queued += 1;
        Ok(target)
    }

    pub fn poll(&mut self, caller: SessionId) -> Result<Option<InputEvent>, InputError> {
        let focused = match self.focus {
            FocusTarget::HostDialog => return Err(InputError::HostDialogActive),
            FocusTarget::None => return Err(InputError::NotFocused),
            FocusTarget::Session(sid) => sid,
        };
        if focused != caller {
            return Err(InputError::NotFocused);
        }
        let Some(queue) = self.queues.get_mut(&caller.0) else {
            return Ok(None);
        };
        let event = queue.pop_front();
        if event.is_some() {
            self.total_queued = self.total_queued.saturating_sub(1);
        }
        if queue.is_empty() {
            self.queues.remove(&caller.0);
        }
        Ok(event)
    }

    fn drop_session_queue(&mut self, session: SessionId) {
        if let Some(removed) = self.queues.remove(&session.0) {
            self.total_queued = self.total_queued.saturating_sub(removed.len());
        }
    }
}
