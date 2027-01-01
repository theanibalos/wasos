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

/// Máscara de modificadores en `InputEvent::Key.mods` y `AbiEvent.c` para `KeyDown`/`KeyUp`.
pub const KEY_MOD_SHIFT: u32 = 1 << 0;
pub const KEY_MOD_CTRL: u32 = 1 << 1;
pub const KEY_MOD_ALT: u32 = 1 << 2;
pub const KEY_MOD_ALL: u32 = KEY_MOD_SHIFT | KEY_MOD_CTRL | KEY_MOD_ALT;

/// Botones de ratón en `InputEvent::Pointer.button` y `AbiEvent.c` para `MouseDown`/`MouseUp`.
pub const MOUSE_BUTTON_LEFT: u8 = 0;
pub const MOUSE_BUTTON_MIDDLE: u8 = 1;
pub const MOUSE_BUTTON_RIGHT: u8 = 2;
pub const MOUSE_BUTTON_X1: u8 = 3;
pub const MOUSE_BUTTON_X2: u8 = 4;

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
        /// Scancode físico USB HID/SDL (0 si el evento no aporta scancode).
        scancode: u32,
        /// Máscara de modificadores `KEY_MOD_*` activa al emitir el evento.
        mods: u32,
    },
    Pointer {
        x: u32,
        y: u32,
        action: PointerAction,
        /// Botón de ratón `MOUSE_BUTTON_*` (0=izquierdo para compatibilidad con apps previas).
        button: u8,
    },
    PointerDelta {
        dx: i32,
        dy: i32,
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
        Self::key_with_meta(code, action, 0, 0)
    }

    pub fn key_with_meta(
        code: u32,
        action: KeyAction,
        scancode: u32,
        mods: u32,
    ) -> Result<Self, InputError> {
        let ev = Self::Key {
            code,
            action,
            scancode,
            mods,
        };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub const fn pointer(x: u32, y: u32, action: PointerAction) -> Self {
        Self::Pointer {
            x,
            y,
            action,
            button: MOUSE_BUTTON_LEFT,
        }
    }

    pub fn pointer_button(
        x: u32,
        y: u32,
        action: PointerAction,
        button: u8,
    ) -> Result<Self, InputError> {
        let ev = Self::Pointer {
            x,
            y,
            action,
            button,
        };
        ev.validate(MAX_INPUT_TEXT)?;
        Ok(ev)
    }

    pub const fn pointer_delta(dx: i32, dy: i32) -> Self {
        Self::PointerDelta { dx, dy }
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
            Self::Key { code, mods, .. } => {
                if *code == 0 || (*mods & !KEY_MOD_ALL) != 0 {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::Pointer { button, .. } => {
                if *button > MOUSE_BUTTON_X2 {
                    return Err(InputError::InvalidEvent);
                }
            }
            Self::PointerDelta { .. } => {}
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

pub const GAMEPAD_STATE_BYTES: usize = 24;
pub const GAMEPAD_TABLE_BYTES: usize = (MAX_GAMEPAD_INDEX as usize + 1) * GAMEPAD_STATE_BYTES;

/// Instantánea del estado de un mando por frame (`gamepad_state` en `wasos_v1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GamepadSnapshot {
    pub connected: bool,
    pub buttons: u32,
    pub axes: [i16; 8],
}

impl GamepadSnapshot {
    pub const fn empty() -> Self {
        Self {
            connected: false,
            buttons: 0,
            axes: [0; 8],
        }
    }

    pub const fn encode(self) -> [u8; GAMEPAD_STATE_BYTES] {
        let flags = (if self.connected { 1u32 } else { 0u32 }).to_le_bytes();
        let btns = self.buttons.to_le_bytes();
        let a0 = self.axes[0].to_le_bytes();
        let a1 = self.axes[1].to_le_bytes();
        let a2 = self.axes[2].to_le_bytes();
        let a3 = self.axes[3].to_le_bytes();
        let a4 = self.axes[4].to_le_bytes();
        let a5 = self.axes[5].to_le_bytes();
        let a6 = self.axes[6].to_le_bytes();
        let a7 = self.axes[7].to_le_bytes();
        [
            flags[0], flags[1], flags[2], flags[3], btns[0], btns[1], btns[2], btns[3], a0[0],
            a0[1], a1[0], a1[1], a2[0], a2[1], a3[0], a3[1], a4[0], a4[1], a5[0], a5[1], a6[0],
            a6[1], a7[0], a7[1],
        ]
    }

    pub fn decode(raw: &[u8; GAMEPAD_STATE_BYTES]) -> Result<Self, InputError> {
        let flags = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        if flags > 1 {
            return Err(InputError::InvalidEvent);
        }
        let buttons = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let mut axes = [0i16; 8];
        for (i, slot) in axes.iter_mut().enumerate() {
            let off = 8 + i * 2;
            let v = i16::from_le_bytes([raw[off], raw[off + 1]]);
            if !(-MAX_GAMEPAD_AXIS_MILLI..=MAX_GAMEPAD_AXIS_MILLI).contains(&(v as i32)) {
                return Err(InputError::InvalidEvent);
            }
            *slot = v;
        }
        Ok(Self {
            connected: flags == 1,
            buttons,
            axes,
        })
    }
}
