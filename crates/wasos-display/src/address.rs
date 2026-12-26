//! Editor puro de la barra de direcciones con selección, arrastre y navegación por palabra.

use crate::font::{hit_test_text_char, measure_text};
use crate::layout::{ADDRESS_MAX_BYTES, sanitize_address_paste};

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(idx, _)| idx)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddressEditor {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub scroll_x: f32,
}

impl AddressEditor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn set_text_and_select_all(&mut self, text: impl Into<String>) {
        let raw = text.into();
        let clean = sanitize_address_paste(&raw, ADDRESS_MAX_BYTES).unwrap_or_default();
        self.text = clean;
        let len = self.char_len();
        self.anchor = if len > 0 { Some(0) } else { None };
        self.cursor = len;
        self.scroll_x = 0.0;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
        self.scroll_x = 0.0;
    }

    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let len = self.char_len();
        let a = self.anchor?.min(len);
        let c = self.cursor.min(len);
        if a == c {
            None
        } else {
            Some((a.min(c), a.max(c)))
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selected_range()?;
        let sb = char_to_byte(&self.text, start);
        let eb = char_to_byte(&self.text, end);
        self.text.get(sb..eb)
    }

    pub fn copy_text(&self) -> Option<&str> {
        if let Some(sel) = self.selected_text() {
            Some(sel)
        } else if !self.text.is_empty() {
            Some(&self.text)
        } else {
            None
        }
    }

    pub fn cut_text(&mut self) -> Option<String> {
        if let Some(sel) = self.selected_text().map(str::to_owned) {
            self.delete_selection();
            Some(sel)
        } else if !self.text.is_empty() {
            let all = std::mem::take(&mut self.text);
            self.cursor = 0;
            self.anchor = None;
            self.scroll_x = 0.0;
            Some(all)
        } else {
            None
        }
    }

    pub fn select_all(&mut self) {
        let len = self.char_len();
        if len == 0 {
            self.anchor = None;
            self.cursor = 0;
        } else {
            self.anchor = Some(0);
            self.cursor = len;
        }
    }

    pub fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selected_range() else {
            self.anchor = None;
            return false;
        };
        let sb = char_to_byte(&self.text, start);
        let eb = char_to_byte(&self.text, end);
        self.text.replace_range(sb..eb, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    pub fn insert_text(&mut self, raw: &str) {
        let Some(clean) = sanitize_address_paste(raw, ADDRESS_MAX_BYTES) else {
            return;
        };
        if self.selected_range().is_some() {
            self.delete_selection();
        }
        let rem = ADDRESS_MAX_BYTES.saturating_sub(self.text.len());
        let Some(fit) = sanitize_address_paste(&clean, rem) else {
            return;
        };
        let byte_idx = char_to_byte(&self.text, self.cursor.min(self.char_len()));
        self.text.insert_str(byte_idx, &fit);
        self.cursor = self.cursor.min(self.char_len()) + fit.chars().count();
        self.anchor = None;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cur = self.cursor.min(self.char_len());
        if cur == 0 {
            return;
        }
        let start = char_to_byte(&self.text, cur - 1);
        let end = char_to_byte(&self.text, cur);
        self.text.replace_range(start..end, "");
        self.cursor = cur - 1;
        self.anchor = None;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let len = self.char_len();
        let cur = self.cursor.min(len);
        if cur >= len {
            return;
        }
        let start = char_to_byte(&self.text, cur);
        let end = char_to_byte(&self.text, cur + 1);
        self.text.replace_range(start..end, "");
        self.cursor = cur;
        self.anchor = None;
    }

    fn apply_move(&mut self, next_cursor: usize, select: bool) {
        let len = self.char_len();
        let clamped = next_cursor.min(len);
        if select {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor.min(len));
            }
            self.cursor = clamped;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = clamped;
            self.anchor = None;
        }
    }

    pub fn move_left(&mut self, select: bool) {
        if !select && let Some((start, _)) = self.selected_range() {
            self.cursor = start;
            self.anchor = None;
            return;
        }
        self.apply_move(self.cursor.saturating_sub(1), select);
    }

    pub fn move_right(&mut self, select: bool) {
        if !select && let Some((_, end)) = self.selected_range() {
            self.cursor = end;
            self.anchor = None;
            return;
        }
        self.apply_move(self.cursor.saturating_add(1), select);
    }

    pub fn move_home(&mut self, select: bool) {
        self.apply_move(0, select);
    }

    pub fn move_end(&mut self, select: bool) {
        let len = self.char_len();
        self.apply_move(len, select);
    }

    pub fn move_word_left(&mut self, select: bool) {
        let chars: Vec<char> = self.text.chars().collect();
        let mut idx = self.cursor.min(chars.len());
        while idx > 0 && !is_word_char(chars[idx - 1]) {
            idx -= 1;
        }
        while idx > 0 && is_word_char(chars[idx - 1]) {
            idx -= 1;
        }
        self.apply_move(idx, select);
    }

    pub fn move_word_right(&mut self, select: bool) {
        let chars: Vec<char> = self.text.chars().collect();
        let mut idx = self.cursor.min(chars.len());
        while idx < chars.len() && is_word_char(chars[idx]) {
            idx += 1;
        }
        while idx < chars.len() && !is_word_char(chars[idx]) {
            idx += 1;
        }
        self.apply_move(idx, select);
    }

    fn word_bounds_at(&self, idx: usize) -> (usize, usize) {
        let chars: Vec<char> = self.text.chars().collect();
        if chars.is_empty() {
            return (0, 0);
        }
        let pos = idx.min(chars.len().saturating_sub(1));
        let target_word = is_word_char(chars[pos]);
        let mut start = pos;
        while start > 0 && is_word_char(chars[start - 1]) == target_word {
            start -= 1;
        }
        let mut end = pos + 1;
        while end < chars.len() && is_word_char(chars[end]) == target_word {
            end += 1;
        }
        (start, end)
    }

    /// Maneja clic en la barra. `rel_x` es la coordenada X relativa al origen del texto.
    pub fn mouse_down(&mut self, rel_x: f32, clicks: u8, size_px: f32) {
        let text_x = (rel_x + self.scroll_x).max(0.0);
        let idx = hit_test_text_char(&self.text, size_px, text_x);
        if clicks >= 3 {
            self.select_all();
        } else if clicks == 2 {
            let (start, end) = self.word_bounds_at(idx);
            self.anchor = (start != end).then_some(start);
            self.cursor = end;
        } else {
            self.cursor = idx;
            self.anchor = Some(idx);
        }
    }

    /// Actualiza la selección durante un arrastre del ratón.
    pub fn mouse_drag(&mut self, rel_x: f32, size_px: f32) {
        let text_x = (rel_x + self.scroll_x).max(0.0);
        let idx = hit_test_text_char(&self.text, size_px, text_x);
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor.min(self.char_len()));
        }
        self.cursor = idx;
    }

    /// Finaliza un arrastre, limpiando el ancla si no hay selección efectiva.
    pub fn mouse_up(&mut self) {
        if self.anchor == Some(self.cursor) {
            self.anchor = None;
        }
    }

    /// Ajusta `scroll_x` para que el cursor siempre sea visible dentro de `visible_w`.
    pub fn ensure_cursor_visible(&mut self, visible_w: f32, size_px: f32) {
        if visible_w <= 8.0 {
            self.scroll_x = 0.0;
            return;
        }
        let cursor_b = char_to_byte(&self.text, self.cursor.min(self.char_len()));
        let cursor_x = measure_text(&self.text[..cursor_b], size_px);
        let total_w = measure_text(&self.text, size_px);
        let pad = 12.0_f32.min(visible_w * 0.2);

        if cursor_x < self.scroll_x + pad {
            self.scroll_x = (cursor_x - pad).max(0.0);
        } else if cursor_x > self.scroll_x + visible_w - pad {
            self.scroll_x = (cursor_x - visible_w + pad).max(0.0);
        }
        let max_scroll = (total_w - visible_w + pad).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
    }
}
