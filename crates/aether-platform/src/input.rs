//! Global hotkey vocabulary, parsed the same way on every platform.
//!
//! The binding is data; only the Windows listener turns it into `RegisterHotKey`.
//! That keeps the parsing (and its mistakes) testable on the Linux runner.

use std::fmt;

/// Virtual-key codes for the keys a launcher can bind.
const VK_SPACE: u32 = 0x20;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_BACK: u32 = 0x08;

/// A global shortcut: modifiers plus one virtual key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
}

/// Why a binding string was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    Empty,
    NoModifier,
    UnknownKey(String),
    Duplicate(&'static str),
    NoKey,
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HotkeyError::Empty => write!(f, "the hotkey is empty"),
            HotkeyError::NoModifier => write!(f, "a global hotkey needs at least one modifier"),
            HotkeyError::UnknownKey(key) => write!(f, "unknown key {key:?}"),
            HotkeyError::Duplicate(modifier) => write!(f, "{modifier} appears twice"),
            HotkeyError::NoKey => write!(f, "the hotkey has no key after its modifiers"),
        }
    }
}

impl Hotkey {
    /// The default summon binding from the brief.
    pub const ALT_SPACE: Hotkey = Hotkey {
        alt: true,
        ctrl: false,
        shift: false,
        win: false,
        vk: VK_SPACE,
    };

    pub const fn win32_modifiers(&self) -> u32 {
        let mut mods = 0x4000; // MOD_NOREPEAT
        if self.alt {
            mods |= 0x0001;
        }
        if self.ctrl {
            mods |= 0x0002;
        }
        if self.shift {
            mods |= 0x0004;
        }
        if self.win {
            mods |= 0x0008;
        }
        mods
    }

    /// Parses `Alt+Space`, `Ctrl+Shift+K`, `Win+Alt+P`, and so on.
    pub fn parse(binding: &str) -> Result<Hotkey, HotkeyError> {
        let trimmed = binding.trim();
        if trimmed.is_empty() {
            return Err(HotkeyError::Empty);
        }
        let mut hotkey = Hotkey {
            alt: false,
            ctrl: false,
            shift: false,
            win: false,
            vk: 0,
        };
        let mut parts = trimmed.split('+').map(str::trim).filter(|p| !p.is_empty());
        let mut saw_modifier = false;
        let mut last: Option<String> = None;
        for part in &mut parts {
            let lower = part.to_ascii_lowercase();
            let duplicate = match lower.as_str() {
                "alt" | "option" | "opt" => {
                    let seen = hotkey.alt;
                    hotkey.alt = true;
                    saw_modifier = true;
                    seen.then_some("Alt")
                }
                "ctrl" | "control" => {
                    let seen = hotkey.ctrl;
                    hotkey.ctrl = true;
                    saw_modifier = true;
                    seen.then_some("Ctrl")
                }
                "shift" => {
                    let seen = hotkey.shift;
                    hotkey.shift = true;
                    saw_modifier = true;
                    seen.then_some("Shift")
                }
                "win" | "super" | "meta" | "cmd" => {
                    let seen = hotkey.win;
                    hotkey.win = true;
                    saw_modifier = true;
                    seen.then_some("Win")
                }
                _ => {
                    if hotkey.vk != 0 {
                        return Err(HotkeyError::UnknownKey(part.to_string()));
                    }
                    hotkey.vk = virtual_key(part)
                        .ok_or_else(|| HotkeyError::UnknownKey(part.to_string()))?;
                    last = Some(part.to_string());
                    None
                }
            };
            if let Some(modifier) = duplicate {
                return Err(HotkeyError::Duplicate(modifier));
            }
        }
        if hotkey.vk == 0 {
            return Err(match last {
                Some(name) => HotkeyError::UnknownKey(name),
                None => HotkeyError::NoKey,
            });
        }
        if !saw_modifier {
            return Err(HotkeyError::NoModifier);
        }
        Ok(hotkey)
    }

    /// Canonical spelling, e.g. `Alt+Space`.
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(key_name(self.vk));
        parts.join("+")
    }
}

impl Default for Hotkey {
    fn default() -> Self {
        Hotkey::ALT_SPACE
    }
}

fn virtual_key(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(c as u32);
        }
        if c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    match upper.as_str() {
        "SPACE" => Some(VK_SPACE),
        "TAB" => Some(VK_TAB),
        "ENTER" | "RETURN" => Some(VK_RETURN),
        "ESC" | "ESCAPE" => Some(VK_ESCAPE),
        "BACKSPACE" => Some(VK_BACK),
        "`" | "GRAVE" => Some(0xC0),
        "-" | "MINUS" => Some(0xBD),
        "=" | "EQUALS" => Some(0xBB),
        _ => {
            // F1..F24 sit in a contiguous block.
            if let Some(rest) = upper.strip_prefix('F') {
                if let Ok(n) = rest.parse::<u32>() {
                    if (1..=24).contains(&n) {
                        return Some(0x6F + n);
                    }
                }
            }
            None
        }
    }
}

fn key_name(vk: u32) -> String {
    match vk {
        VK_SPACE => "Space".into(),
        VK_TAB => "Tab".into(),
        VK_RETURN => "Enter".into(),
        VK_ESCAPE => "Esc".into(),
        VK_BACK => "Backspace".into(),
        0xC0 => "`".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        vk if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) => {
            char::from_u32(vk).map(String::from).unwrap_or_default()
        }
        other => format!("VK{other:#04X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_space_is_the_default_and_parses() {
        let hotkey = Hotkey::parse("Alt+Space").unwrap();
        assert_eq!(hotkey, Hotkey::ALT_SPACE);
        assert_eq!(hotkey.vk, 0x20);
        assert_eq!(hotkey.win32_modifiers() & 0x0001, 0x0001);
        assert_eq!(hotkey.win32_modifiers() & 0x4000, 0x4000, "MOD_NOREPEAT");
    }

    #[test]
    fn modifiers_are_case_insensitive_and_ordered_freely() {
        let hotkey = Hotkey::parse("shift + ctrl + k").unwrap();
        assert!(hotkey.ctrl && hotkey.shift);
        assert_eq!(hotkey.vk, 'K' as u32);
        assert_eq!(hotkey.label(), "Ctrl+Shift+K");
    }

    #[test]
    fn function_keys_and_named_keys_parse() {
        assert_eq!(Hotkey::parse("Ctrl+F12").unwrap().vk, 0x6F + 12);
        assert_eq!(Hotkey::parse("Win+Alt+Tab").unwrap().vk, 0x09);
        assert_eq!(Hotkey::parse("Ctrl+`").unwrap().label(), "Ctrl+`");
    }

    #[test]
    fn a_bare_key_is_rejected() {
        assert_eq!(Hotkey::parse("Space"), Err(HotkeyError::NoModifier));
    }

    #[test]
    fn garbage_is_rejected_with_a_reason() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyError::Empty));
        assert!(matches!(
            Hotkey::parse("Ctrl+Banana"),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert!(matches!(
            Hotkey::parse("Ctrl+A+B"),
            Err(HotkeyError::UnknownKey(_))
        ));
        assert_eq!(Hotkey::parse("Ctrl+Alt"), Err(HotkeyError::NoKey));
        assert_eq!(
            Hotkey::parse("Alt+Alt+Space"),
            Err(HotkeyError::Duplicate("Alt"))
        );
    }

    #[test]
    fn label_round_trips_through_parse() {
        for binding in ["Alt+Space", "Ctrl+Shift+K", "Alt+Win+P", "Ctrl+F5"] {
            let hotkey = Hotkey::parse(binding).unwrap();
            assert_eq!(hotkey.label(), binding);
            assert_eq!(Hotkey::parse(&hotkey.label()).unwrap(), hotkey);
        }
    }
}
