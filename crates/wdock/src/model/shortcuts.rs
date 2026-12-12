//! Parses shortcut text such as `"Win+Alt+O"` into `RegisterHotKey`
//! modifiers and a virtual-key code. Pure, so it is unit tested.

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub modifiers: u32,
    pub vk: u32,
}

/// `Ok(None)` for an empty string (the shortcut is off). Needs at least one
/// modifier, and Ctrl+Alt+Shift+Q stays wdock's emergency exit.
pub fn parse(text: &str) -> Result<Option<Shortcut>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let mut modifiers = 0;
    let mut vk = None;
    for part in text.split('+').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        let modifier = match lower.as_str() {
            "win" | "windows" | "super" | "meta" => MOD_WIN,
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            _ => 0,
        };
        if modifier != 0 {
            modifiers |= modifier;
            continue;
        }
        if vk.is_some() {
            return Err(format!("\"{text}\" has more than one key"));
        }
        vk = Some(key(&lower).ok_or_else(|| format!("unknown key \"{part}\" in \"{text}\""))?);
    }
    let vk = vk.ok_or_else(|| format!("\"{text}\" has no key"))?;
    if modifiers == 0 {
        return Err(format!("\"{text}\" needs Win, Ctrl or Alt"));
    }
    if modifiers == MOD_SHIFT {
        return Err(format!("\"{text}\" needs Win, Ctrl or Alt besides Shift"));
    }
    if modifiers == MOD_CONTROL | MOD_ALT | MOD_SHIFT && vk == u32::from(b'Q') {
        return Err("Ctrl+Alt+Shift+Q is wdock's emergency exit".into());
    }
    Ok(Some(Shortcut { modifiers, vk }))
}

/// The text `parse` reads back for a pressed combination, or `None` for a key
/// a shortcut cannot use (a lone modifier, an unnamed key).
pub fn format(modifiers: u32, vk: u32) -> Option<String> {
    let name = match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk)?.to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => {
            const NAMED: [(u32, &str); 22] = [
                (0x20, "Space"), (0x09, "Tab"), (0x0D, "Enter"), (0x1B, "Esc"), (0x08, "Backspace"),
                (0x2E, "Delete"), (0x2D, "Insert"), (0x24, "Home"), (0x23, "End"), (0x21, "PageUp"),
                (0x22, "PageDown"), (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"),
                (0xC0, "`"), (0xBD, "-"), (0xBB, "="), (0xBC, ","), (0xBE, "."), (0xBF, "/"), (0xBA, ";"),
            ];
            NAMED.iter().find(|(code, _)| *code == vk)?.1.to_owned()
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    for (bit, label) in [(MOD_WIN, "Win"), (MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")] {
        if modifiers & bit != 0 {
            parts.push(label);
        }
    }
    parts.push(&name);
    Some(parts.join("+"))
}

fn key(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if let [b] = bytes
        && b.is_ascii_alphanumeric()
    {
        return Some(u32::from(b.to_ascii_uppercase()));
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&n).then_some(0x70 + n - 1);
    }
    Some(match name {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "`" | "backtick" | "grave" => 0xC0,
        "-" | "minus" => 0xBD,
        "=" | "equals" => 0xBB,
        "," | "comma" => 0xBC,
        "." | "period" => 0xBE,
        "/" | "slash" => 0xBF,
        ";" | "semicolon" => 0xBA,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_round_trips_through_parse() {
        for text in ["Win+Alt+O", "Ctrl+Shift+F5", "Win+Alt+Space", "Ctrl+Alt+`"] {
            let shortcut = parse(text).unwrap().unwrap();
            assert_eq!(format(shortcut.modifiers, shortcut.vk).as_deref(), Some(text));
        }
        assert_eq!(format(MOD_ALT, 0x12), None);
    }

    #[test]
    fn parses_common_shortcuts() {
        assert_eq!(parse("Win+Alt+O"), Ok(Some(Shortcut { modifiers: MOD_WIN | MOD_ALT, vk: u32::from(b'O') })));
        assert_eq!(parse(" ctrl + shift + f5 "), Ok(Some(Shortcut { modifiers: MOD_CONTROL | MOD_SHIFT, vk: 0x74 })));
        assert_eq!(parse("Win+Alt+Space"), Ok(Some(Shortcut { modifiers: MOD_WIN | MOD_ALT, vk: 0x20 })));
        assert_eq!(parse("Alt+1"), Ok(Some(Shortcut { modifiers: MOD_ALT, vk: u32::from(b'1') })));
        assert_eq!(parse(""), Ok(None));
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert!(parse("O").is_err());
        assert!(parse("Shift+O").is_err());
        assert!(parse("Win+Alt").is_err());
        assert!(parse("Win+O+P").is_err());
        assert!(parse("Win+Hyper").is_err());
        assert!(parse("Win+F25").is_err());
        assert!(parse("Ctrl+Alt+Shift+Q").is_err());
    }
}
