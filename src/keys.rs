//! Customisable shortcut parsing/matching (egui accelerator strings such as
//! `ctrl+shift+k`, `ctrl+enter`, `alt+1`).

use eframe::egui::{self, Key, Modifiers};

/// Parse a shortcut string like `ctrl+shift+k` into egui modifiers + key.
pub fn parse_shortcut(spec: &str) -> Result<(Modifiers, Key), String> {
    let s = spec.trim();
    if s.is_empty() {
        return Err("Shortcut is empty".into());
    }
    let parts: Vec<&str> = s.split('+').map(|p| p.trim()).collect();
    let Some(key_part) = parts.last().copied() else {
        return Err(format!("Invalid shortcut \"{spec}\""));
    };
    if key_part.is_empty() {
        return Err(format!("Shortcut \"{spec}\" has no key"));
    }
    let mut mods = Modifiers::NONE;
    for part in &parts[..parts.len() - 1] {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" | "meta" | "super" => {
                mods.command = true;
            }
            "shift" => mods.shift = true,
            "alt" | "option" | "opt" => mods.alt = true,
            other => return Err(format!("Unknown modifier \"{other}\" in \"{spec}\"")),
        }
    }
    let key =
        parse_key(key_part).ok_or_else(|| format!("Unknown key \"{key_part}\" in \"{spec}\""))?;
    Ok((mods, key))
}

fn parse_key(name: &str) -> Option<Key> {
    let n = name.trim();
    // Single letter / digit: normalise to egui's name table ("A", "1").
    if n.chars().count() == 1 {
        let ch = n.chars().next()?;
        if ch.is_ascii_alphabetic() || ch.is_ascii_digit() {
            return Key::from_name(&ch.to_ascii_uppercase().to_string());
        }
    }
    let lower = n.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "space" => "Space",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "up" | "arrowup" => "ArrowUp",
        "down" | "arrowdown" => "ArrowDown",
        "left" | "arrowleft" => "ArrowLeft",
        "right" | "arrowright" => "ArrowRight",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "comma" | "," => "Comma",
        "slash" | "/" => "Slash",
        "period" | "." => "Period",
        "minus" | "-" => "Minus",
        "equals" | "=" => "Equals",
        "plus" | "+" => "Plus",
        "backtick" | "`" => "Backtick",
        "semicolon" | ";" => "Semicolon",
        "questionmark" | "?" => "Questionmark",
        other => other,
    };
    Key::from_name(canonical).or_else(|| {
        if lower == "return" {
            Some(Key::Enter)
        } else {
            None
        }
    })
}

/// Consume the given shortcut from egui input (returns true once per press).
pub fn consume_shortcut(ctx: &egui::Context, spec: &str) -> bool {
    let Ok((mods, key)) = parse_shortcut(spec) else {
        return false;
    };
    if mods == Modifiers::NONE {
        return ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    }
    ctx.input_mut(|i| i.consume_key(mods, key))
}

/// Human-friendly label for a shortcut (`ctrl+shift+k` → `Ctrl+Shift+K`).
pub fn pretty_shortcut(spec: &str) -> String {
    spec.split('+')
        .map(|p| {
            let p = p.trim();
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => "Ctrl".to_string(),
                "cmd" | "command" | "meta" | "super" => "Cmd".to_string(),
                "shift" => "Shift".to_string(),
                "alt" | "option" | "opt" => "Alt".to_string(),
                "enter" | "return" => "Enter".to_string(),
                "esc" | "escape" => "Esc".to_string(),
                other if other.len() == 1 => p.to_ascii_uppercase(),
                other => {
                    let mut c = other.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        None => String::new(),
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Number of modifiers in a shortcut spec (used to match specific combos first).
pub fn modifier_count(spec: &str) -> usize {
    spec.matches('+').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_and_aliases() {
        let (m, k) = parse_shortcut("ctrl+enter").unwrap();
        assert!(m.command && !m.shift && !m.alt);
        assert_eq!(k, Key::Enter);

        let (m, k) = parse_shortcut("Ctrl+Shift+F").unwrap();
        assert!(m.command && m.shift);
        assert_eq!(k, Key::F);

        let (m, k) = parse_shortcut("ctrl+,").unwrap();
        assert!(m.command);
        assert_eq!(k, Key::Comma);

        let (m, k) = parse_shortcut("ctrl+s").unwrap();
        assert!(m.command);
        assert_eq!(k, Key::S);

        let (m, k) = parse_shortcut("alt+shift+1").unwrap();
        assert!(m.alt && m.shift && !m.command);
        assert_eq!(k, Key::from_name("1").unwrap());

        let (m, k) = parse_shortcut("cmd+k").unwrap();
        assert!(m.command);
        assert_eq!(k, Key::K);

        let (m, k) = parse_shortcut("return").unwrap();
        assert_eq!(m, Modifiers::NONE);
        assert_eq!(k, Key::Enter);
    }

    #[test]
    fn rejects_bad_specs_and_formats_labels() {
        assert!(parse_shortcut("").is_err());
        assert!(parse_shortcut("ctrl+").is_err());
        assert!(parse_shortcut("hyper+k")
            .unwrap_err()
            .contains("Unknown modifier"));
        assert!(parse_shortcut("ctrl+notakey")
            .unwrap_err()
            .contains("Unknown key"));
        assert_eq!(pretty_shortcut("ctrl+shift+k"), "Ctrl+Shift+K");
        assert_eq!(pretty_shortcut("ctrl+enter"), "Ctrl+Enter");
        assert_eq!(pretty_shortcut("alt+,"), "Alt+,");
        assert_eq!(modifier_count("ctrl+shift+k"), 2);
        assert_eq!(modifier_count("enter"), 0);
    }
}
