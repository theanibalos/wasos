use crate::font::{char_advance, measure_text};

pub(crate) fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(idx, _)| idx)
}

pub(crate) fn clip_text_with_ellipsis(text: &str, size_px: f32, max_w: f32) -> String {
    if max_w <= 6.0 || text.is_empty() {
        return String::new();
    }
    if measure_text(text, size_px) <= max_w {
        return text.to_owned();
    }
    let ell = "…";
    let ell_w = measure_text(ell, size_px);
    if ell_w >= max_w {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0.0_f32;
    for ch in text.chars() {
        let cw = char_advance(ch, size_px);
        if used + cw + ell_w > max_w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push_str(ell);
    out
}

pub(crate) fn wrap_text(text: &str, size_px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    if max_lines == 0 || max_w <= 12.0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut current = String::new();
        for word in para.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if measure_text(&candidate, size_px) <= max_w {
                current = candidate;
            } else {
                if !current.is_empty() {
                    lines.push(current);
                    if lines.len() >= max_lines {
                        return lines;
                    }
                }
                if measure_text(word, size_px) <= max_w {
                    current = word.to_owned();
                } else {
                    current = clip_text_with_ellipsis(word, size_px, max_w);
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
            if lines.len() >= max_lines {
                return lines;
            }
        }
    }
    lines
}

/// Divide una URL en `(prefijo_atenuado, host_efectivo, sufijo_atenuado)` evitando spoofing
/// con `userinfo@host`: todo antes del último `@` en la autoridad queda atenuado.
pub fn split_url_for_display(raw: &str) -> (&str, &str, &str) {
    if let Some(scheme_pos) = raw.find("://") {
        let auth_start = scheme_pos + 3;
        let rest = &raw[auth_start..];
        let auth_end_rel = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let auth = &rest[..auth_end_rel];
        let (host_start, host_end) = if let Some(at_rel) = auth.rfind('@') {
            (auth_start + at_rel + 1, auth_start + auth_end_rel)
        } else {
            (auth_start, auth_start + auth_end_rel)
        };
        return (
            &raw[..host_start],
            &raw[host_start..host_end],
            &raw[host_end..],
        );
    }
    if let Some(stripped) = raw.strip_prefix("local:") {
        return (&raw[..6], stripped, "");
    }
    if let Some(slash) = raw.rfind('/') {
        return (&raw[..=slash], &raw[slash + 1..], "");
    }
    ("", raw, "")
}

/// Limpia caracteres de control y bidi de títulos no confiables antes de dibujarlos en pestañas.
pub fn sanitize_tab_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        {
            continue;
        }
        out.push(ch);
        if out.len() >= 96 {
            break;
        }
    }
    out
}
