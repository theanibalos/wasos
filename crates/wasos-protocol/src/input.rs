use crate::kernel::SessionId;
use crate::shell::is_disallowed_format_or_control;

pub const MAX_INPUT_TEXT: usize = 64;
pub const MAX_WHEEL_DELTA: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    Move,
    Down,
    Up,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key {
        code: u32,
        action: KeyAction,
    },
    Pointer {
        x: u32,
        y: u32,
        action: PointerAction,
    },
    Text(String),
    Wheel {
        dy: i32,
    },
}

impl InputEvent {
    pub fn key(code: u32, action: KeyAction) -> Result<Self, InputError> {
        let ev = Self::Key { code, action };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub const fn pointer(x: u32, y: u32, action: PointerAction) -> Self {
        Self::Pointer { x, y, action }
    }

    pub fn text(raw: &str) -> Result<Self, InputError> {
        let ev = Self::Text(raw.to_owned());
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn wheel(dy: i32) -> Result<Self, InputError> {
        let ev = Self::Wheel { dy };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn validate(&self, max_text_chars: usize) -> Result<(), InputError> {
        match self {
            Self::Key { code, .. } => {
                if *code == 0 {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Pointer { .. } => {}
            Self::Text(text) => {
                let mut count = 0usize;
                for c in text.chars() {
                    if c.is_control() || is_disallowed_format_or_control(c) {
                        return Err(InputError::InvalidEvent);
                    }
                    count += 1;
                    if count > max_text_chars {
                        return Err(InputError::InvalidEvent);
                    }
                }
                if count == 0 {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Wheel { dy } => {
                if *dy == 0 || dy.saturating_abs() > MAX_WHEEL_DELTA {
                    return Err(InputError::InvalidEvent);
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusTarget {
    None,
    Session(SessionId),
    HostDialog,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InputError {
    InvalidLimits,
    InvalidEvent,
    NoFocus,
    NotFocused,
    HostDialogActive,
    QueueFull,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputLimits {
    pub max_queue_per_session: usize,
    pub max_total_queued: usize,
    pub max_text_chars: usize,
}

impl InputLimits {
    pub const fn new(
        max_queue_per_session: usize,
        max_total_queued: usize,
        max_text_chars: usize,
    ) -> Result<Self, InputError> {
        if max_queue_per_session == 0
            || max_total_queued < max_queue_per_session
            || max_text_chars == 0
            || max_text_chars > MAX_INPUT_TEXT
        {
            return Err(InputError::InvalidLimits);
        }
        Ok(Self {
            max_queue_per_session,
            max_total_queued,
            max_text_chars,
        })
    }
}

impl Default for InputLimits {
    fn default() -> Self {
        Self {
            max_queue_per_session: 64,
            max_total_queued: 256,
            max_text_chars: MAX_INPUT_TEXT,
        }
    }
}
