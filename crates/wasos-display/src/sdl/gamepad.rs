use super::SdlWindow;
use super::ffi::{
    SDL_GetGamepadAxis, SDL_GetGamepadButton, SDL_GetGamepads, SDL_OpenGamepad, SDL_free,
    SdlGamepadRaw,
};
use std::ffi::{c_int, c_void};

pub(super) fn open_existing_gamepads() -> [Option<(u32, *mut SdlGamepadRaw)>; 4] {
    let mut gamepads = [None; 4];
    let mut count: c_int = 0;
    // SAFETY: SDL asigna el array de IDs y se libera con `SDL_free` si no es nulo.
    let ids = unsafe { SDL_GetGamepads(&mut count) };
    if ids.is_null() {
        return gamepads;
    }
    let n = count.max(0) as usize;
    let mut slot = 0usize;
    for i in 0..n {
        if slot >= gamepads.len() {
            break;
        }
        // SAFETY: `ids` contiene `count` elementos válidos devueltos por `SDL_GetGamepads`.
        let id = unsafe { *ids.add(i) };
        let ptr = unsafe { SDL_OpenGamepad(id) };
        if !ptr.is_null() {
            gamepads[slot] = Some((id, ptr));
            slot += 1;
        }
    }
    // SAFETY: `ids` proviene de `SDL_GetGamepads` y no es nulo.
    unsafe { SDL_free(ids as *mut c_void) };
    gamepads
}

impl SdlWindow {
    pub fn connected_gamepads(&self) -> usize {
        self.gamepads.iter().filter(|g| g.is_some()).count()
    }

    pub fn gamepad_states(&self) -> [wasos_protocol::GamepadSnapshot; 4] {
        let mut out = [wasos_protocol::GamepadSnapshot::empty(); 4];
        for (slot, entry) in self.gamepads.iter().enumerate() {
            let Some((_, ptr)) = *entry else {
                continue;
            };
            let mut buttons = 0u32;
            for b in 0..26u8 {
                // SAFETY: `ptr` es un `SDL_Gamepad*` válido propiedad de `SdlWindow`.
                if unsafe { SDL_GetGamepadButton(ptr, c_int::from(b)) } {
                    buttons |= 1u32 << b;
                }
            }
            let mut axes = [0i16; 8];
            for (a, dst) in axes.iter_mut().take(6).enumerate() {
                // SAFETY: `ptr` es un `SDL_Gamepad*` válido propiedad de `SdlWindow`.
                let raw = unsafe { SDL_GetGamepadAxis(ptr, a as c_int) };
                *dst = crate::layout::normalize_gamepad_axis(raw);
            }
            out[slot] = wasos_protocol::GamepadSnapshot {
                connected: true,
                buttons,
                axes,
            };
        }
        out
    }
}
