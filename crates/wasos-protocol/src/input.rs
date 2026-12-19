use crate::kernel::SessionId;
use crate::shell::is_disallowed_format_or_control;

pub const MAX_INPUT_TEXT: usize = 64;
pub const MAX_IME_BYTES: usize = 256;
pub const MAX_CLIPBOARD_BYTES: usize = 64 * 1024;
pub const MAX_WHEEL_DELTA: i32 = 120;
pub const MAX_GAMEPAD_INDEX: u32 = 3;
pub const MAX_GAMEPAD_BUTTON: u32 = 31;
pub const MAX_GAMEPAD_AXIS: u32 = 7;
pub const MAX_GAMEPAD_AXIS_MILLI: i32 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadEvent {
    Button { pad: u8, button: u8, pressed: bool },
    Axis { pad: u8, axis: u8, value: i16 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Preedit { text: String, cursor_bytes: usize },
    Commit(String),
    Cancel,
}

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
    Ime(ImeEvent),
    Wheel {
        dy: i32,
    },
    Gamepad(GamepadEvent),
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

    pub fn ime_preedit(text: &str, cursor_bytes: usize) -> Result<Self, InputError> {
        let ev = Self::Ime(ImeEvent::Preedit {
            text: text.to_owned(),
            cursor_bytes,
        });
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn ime_commit(text: &str) -> Result<Self, InputError> {
        let ev = Self::Ime(ImeEvent::Commit(text.to_owned()));
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub const fn ime_cancel() -> Self {
        Self::Ime(ImeEvent::Cancel)
    }

    pub fn wheel(dy: i32) -> Result<Self, InputError> {
        let ev = Self::Wheel { dy };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn gamepad_button(pad: u8, button: u8, pressed: bool) -> Result<Self, InputError> {
        let ev = Self::Gamepad(GamepadEvent::Button {
            pad,
            button,
            pressed,
        });
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub fn gamepad_axis(pad: u8, axis: u8, value: i16) -> Result<Self, InputError> {
        let ev = Self::Gamepad(GamepadEvent::Axis { pad, axis, value });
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
            Self::Ime(ImeEvent::Preedit { text, cursor_bytes }) => {
                if text.len() > MAX_IME_BYTES
                    || *cursor_bytes > text.len()
                    || !text.is_char_boundary(*cursor_bytes)
                {
                    return Err(InputError::InvalidEvent);
                }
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
            }
            Self::Ime(ImeEvent::Commit(text)) => {
                if text.len() > MAX_IME_BYTES {
                    return Err(InputError::InvalidEvent);
                }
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
            Self::Ime(ImeEvent::Cancel) => {}
            Self::Wheel { dy } => {
                if *dy == 0 || dy.saturating_abs() > MAX_WHEEL_DELTA {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Gamepad(GamepadEvent::Button { pad, button, .. }) => {
                if (*pad as u32) > MAX_GAMEPAD_INDEX || (*button as u32) > MAX_GAMEPAD_BUTTON {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Gamepad(GamepadEvent::Axis { pad, axis, value }) => {
                if (*pad as u32) > MAX_GAMEPAD_INDEX
                    || (*axis as u32) > MAX_GAMEPAD_AXIS
                    || (*value as i32).saturating_abs() > MAX_GAMEPAD_AXIS_MILLI
                {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardLimits {
    pub max_bytes: usize,
}

impl ClipboardLimits {
    pub const fn new(max_bytes: usize) -> Result<Self, InputError> {
        if max_bytes == 0 || max_bytes > MAX_CLIPBOARD_BYTES {
            return Err(InputError::InvalidLimits);
        }
        Ok(Self { max_bytes })
    }
}

impl Default for ClipboardLimits {
    fn default() -> Self {
        Self {
            max_bytes: MAX_CLIPBOARD_BYTES,
        }
    }
}

/// Valida texto UTF-8 para portapapeles permitiendo `\n` y `\t` y bloqueando controles/bidi/ZWSP.
pub fn validate_clipboard_text(raw: &str, max_bytes: usize) -> Result<(), InputError> {
    if raw.len() > max_bytes {
        return Err(InputError::InvalidEvent);
    }
    for c in raw.chars() {
        if !matches!(c, '\n' | '\t') && is_disallowed_format_or_control(c) {
            return Err(InputError::InvalidEvent);
        }
    }
    Ok(())
}

/// Puente acotado para lectura/escritura de portapapeles desde el ABI bajo foco y gesto explícito.
pub trait ClipboardBridge {
    fn read_text(&self, session: SessionId) -> Result<String, InputError>;
    fn write_text(&mut self, session: SessionId, text: &str) -> Result<(), InputError>;
}
