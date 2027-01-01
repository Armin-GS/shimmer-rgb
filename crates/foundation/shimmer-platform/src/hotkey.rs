//! Global hotkeys as text and as Windows needs them.

/// The modifier flags and virtual-key code of a hotkey written as modifiers (Ctrl, Alt, Shift, Win)
/// and one key joined by "+". None for anything else, and for a key without Ctrl, Alt or Win unless
/// it is F1 to F24.
pub fn hotkey(text: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for part in text.split('+').map(str::trim) {
        match part {
            "Alt" => mods |= 1,
            "Ctrl" => mods |= 2,
            "Shift" => mods |= 4,
            "Win" => mods |= 8,
            k if key.is_none() => key = Some(vk(k)?),
            _ => return None,
        }
    }
    let key = key?;
    let function = (0x70..=0x87).contains(&key);
    (mods & 0b1011 != 0 || function).then_some((mods, key))
}

fn vk(key: &str) -> Option<u32> {
    let named = [
        ("Up", 0x26),
        ("Down", 0x28),
        ("Left", 0x25),
        ("Right", 0x27),
        ("Home", 0x24),
        ("End", 0x23),
        ("PageUp", 0x21),
        ("PageDown", 0x22),
        ("Insert", 0x2D),
        ("Delete", 0x2E),
        ("Space", 0x20),
        ("Pause", 0x13),
    ];
    if let Some(&(_, code)) = named.iter().find(|(n, _)| *n == key) {
        return Some(code);
    }
    if let Some(n) = key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(0x6F + n);
    }
    match key.as_bytes() {
        [c @ (b'A'..=b'Z' | b'0'..=b'9')] => Some(u32::from(*c)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::hotkey;

    #[test]
    fn hotkeys_parse_and_plain_typing_is_refused() {
        assert_eq!(hotkey("Ctrl+Alt+L"), Some((3, 0x4C)));
        assert_eq!(hotkey("Win+Shift+F12"), Some((12, 0x7B)));
        assert_eq!(
            hotkey("F9"),
            Some((0, 0x78)),
            "a function key alone is allowed"
        );
        assert_eq!(hotkey("Ctrl+PageUp"), Some((2, 0x21)));
        assert_eq!(hotkey("Shift+A"), None, "Shift alone would take typing");
        assert_eq!(hotkey("L"), None);
        assert_eq!(hotkey("Ctrl+Alt"), None, "no key");
        assert_eq!(hotkey("Ctrl+A+B"), None, "two keys");
        assert_eq!(hotkey("Ctrl+F25"), None);
        assert_eq!(hotkey(""), None);
    }
}
