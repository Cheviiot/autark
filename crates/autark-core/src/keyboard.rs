//! Logical keys, modifier latching and xterm-compatible encoding.
//!
//! The same encoding is used by the built-in keyboard and physical keyboards,
//! so bindings behave identically no matter how a key was pressed.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NamedKey {
    Esc,
    Tab,
    Enter,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    F(u8),
}

impl NamedKey {
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let key = match lower.as_str() {
            "escape" | "esc" => Self::Esc,
            "tab" => Self::Tab,
            "enter" | "return" => Self::Enter,
            "backspace" => Self::Backspace,
            "delete" | "del" => Self::Delete,
            "insert" | "ins" => Self::Insert,
            "home" => Self::Home,
            "end" => Self::End,
            "pageup" | "page_up" | "pgup" => Self::PageUp,
            "pagedown" | "page_down" | "pgdn" => Self::PageDown,
            "up" | "arrowup" | "arrow_up" => Self::Up,
            "down" | "arrowdown" | "arrow_down" => Self::Down,
            "left" | "arrowleft" | "arrow_left" => Self::Left,
            "right" | "arrowright" | "arrow_right" => Self::Right,
            other => {
                let n = other.strip_prefix('f')?.parse::<u8>().ok()?;
                if (1..=12).contains(&n) {
                    return Some(Self::F(n));
                }
                return None;
            }
        };
        Some(key)
    }

    pub fn label(self) -> String {
        match self {
            Self::Esc => "esc".into(),
            Self::Tab => "tab".into(),
            Self::Enter => "enter".into(),
            Self::Backspace => "⌫".into(),
            Self::Delete => "удал.".into(),
            Self::Insert => "встав".into(),
            Self::Home => "начало".into(),
            Self::End => "конец".into(),
            Self::PageUp => "стр.↑".into(),
            Self::PageDown => "стр.↓".into(),
            Self::Up => "↑".into(),
            Self::Down => "↓".into(),
            Self::Left => "←".into(),
            Self::Right => "→".into(),
            Self::F(n) => format!("F{n}"),
        }
    }

    pub fn repeats(self) -> bool {
        matches!(
            self,
            Self::Backspace
                | Self::Delete
                | Self::Up
                | Self::Down
                | Self::Left
                | Self::Right
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyInput {
    Char(char),
    Named(NamedKey),
}

impl KeyInput {
    /// Convert a physical/GPUI key description into a logical key.
    pub fn from_parts(key: &str, key_char: Option<char>) -> Option<Self> {
        if let Some(named) = NamedKey::from_name(key) {
            return Some(Self::Named(named));
        }
        if let Some(c) = key_char {
            return Some(Self::Char(c));
        }
        let mut chars = key.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(Self::Char(c)),
            _ => None,
        }
    }

    pub fn repeats(self) -> bool {
        match self {
            Self::Char(_) => true,
            Self::Named(named) => named.repeats(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
}

impl Modifiers {
    pub fn is_empty(self) -> bool {
        !(self.shift || self.ctrl || self.alt || self.super_key)
    }

    /// xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl + 8*super.
    pub fn xterm_param(self) -> u8 {
        1 + self.shift as u8 + (self.alt as u8) * 2 + (self.ctrl as u8) * 4 + (self.super_key as u8) * 8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

/// One-shot / locked state of a modifier key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Latch {
    #[default]
    Off,
    Armed,
    Locked,
}

impl Latch {
    pub fn is_active(self) -> bool {
        !matches!(self, Latch::Off)
    }

    /// Tapping cycles Off -> Armed -> Locked -> Off.
    pub fn tap(&mut self) {
        *self = match self {
            Latch::Off => Latch::Armed,
            Latch::Armed => Latch::Locked,
            Latch::Locked => Latch::Off,
        };
    }

    /// Called after a non-modifier key was sent.
    pub fn consume(&mut self) {
        if *self == Latch::Armed {
            *self = Latch::Off;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModifierState {
    pub ctrl: Latch,
    pub alt: Latch,
    pub shift: Latch,
    pub super_key: Latch,
}

impl ModifierState {
    pub fn latch(&self, modifier: Modifier) -> Latch {
        match modifier {
            Modifier::Ctrl => self.ctrl,
            Modifier::Alt => self.alt,
            Modifier::Shift => self.shift,
            Modifier::Super => self.super_key,
        }
    }

    pub fn tap(&mut self, modifier: Modifier) {
        match modifier {
            Modifier::Ctrl => self.ctrl.tap(),
            Modifier::Alt => self.alt.tap(),
            Modifier::Shift => self.shift.tap(),
            Modifier::Super => self.super_key.tap(),
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn active(&self) -> Modifiers {
        Modifiers {
            shift: self.shift.is_active(),
            ctrl: self.ctrl.is_active(),
            alt: self.alt.is_active(),
            super_key: self.super_key.is_active(),
        }
    }

    /// Consume one-shot modifiers after a normal key press.
    pub fn consume(&mut self) {
        self.ctrl.consume();
        self.alt.consume();
        self.shift.consume();
        self.super_key.consume();
    }
}

fn ctrl_byte(c: char) -> Option<u8> {
    if !c.is_ascii() {
        return None;
    }
    let b = match c as u8 {
        b'a'..=b'z' => (c as u8) - b'a' + 1,
        b'A'..=b'Z' => (c as u8) - b'A' + 1,
        b'@' | b' ' => 0,
        b'[' => 0x1b,
        b'\\' => 0x1c,
        b']' => 0x1d,
        b'^' => 0x1e,
        b'_' => 0x1f,
        b'?' => 0x7f,
        _ => return None,
    };
    Some(b)
}

fn push_named(bytes: &mut Vec<u8>, named: NamedKey, mods: Modifiers, app_cursor: bool) {
    let alt_prefix = |bytes: &mut Vec<u8>| {
        if mods.alt {
            bytes.push(0x1b);
        }
    };
    match named {
        NamedKey::Esc => {
            if mods.alt {
                bytes.push(0x1b);
            }
            bytes.push(0x1b);
        }
        NamedKey::Tab => {
            if mods.shift {
                if mods.alt {
                    bytes.push(0x1b);
                }
                bytes.extend_from_slice(b"\x1b[Z");
            } else {
                alt_prefix(bytes);
                bytes.push(b'\t');
            }
        }
        NamedKey::Enter => {
            if mods.shift {
                // Omarchy's alacritty binding: Shift+Return as CSI-u.
                let param = mods.xterm_param();
                if mods.alt {
                    bytes.push(0x1b);
                }
                bytes.extend_from_slice(format!("\x1b[13;{param}u").as_bytes());
            } else {
                alt_prefix(bytes);
                bytes.push(b'\r');
            }
        }
        NamedKey::Backspace => {
            if mods.alt {
                bytes.push(0x1b);
            }
            if mods.ctrl {
                bytes.push(0x08);
            } else {
                bytes.push(0x7f);
            }
        }
        NamedKey::Delete
        | NamedKey::Insert
        | NamedKey::PageUp
        | NamedKey::PageDown
        | NamedKey::Home
        | NamedKey::End => {
            let (base, tilde) = match named {
                NamedKey::Insert => ("2", true),
                NamedKey::Delete => ("3", true),
                NamedKey::PageUp => ("5", true),
                NamedKey::PageDown => ("6", true),
                NamedKey::Home => ("H", false),
                NamedKey::End => ("F", false),
                _ => unreachable!(),
            };
            if mods.is_empty() {
                if tilde {
                    bytes.extend_from_slice(format!("\x1b[{base}~").as_bytes());
                } else if matches!(named, NamedKey::Home | NamedKey::End) {
                    // Home/End do not change with application cursor mode in xterm.
                    bytes.extend_from_slice(format!("\x1b[{base}").as_bytes());
                } else {
                    unreachable!()
                }
            } else {
                let param = mods.xterm_param();
                if tilde {
                    bytes.extend_from_slice(format!("\x1b[{base};{param}~").as_bytes());
                } else {
                    bytes.extend_from_slice(format!("\x1b[1;{param}{base}").as_bytes());
                }
            }
        }
        NamedKey::Up | NamedKey::Down | NamedKey::Left | NamedKey::Right => {
            let final_byte = match named {
                NamedKey::Up => 'A',
                NamedKey::Down => 'B',
                NamedKey::Right => 'C',
                NamedKey::Left => 'D',
                _ => unreachable!(),
            };
            if mods.is_empty() {
                if app_cursor {
                    bytes.extend_from_slice(format!("\x1bO{final_byte}").as_bytes());
                } else {
                    bytes.extend_from_slice(format!("\x1b[{final_byte}").as_bytes());
                }
            } else {
                let param = mods.xterm_param();
                bytes.extend_from_slice(format!("\x1b[1;{param}{final_byte}").as_bytes());
            }
        }
        NamedKey::F(n) => {
            let code = match n {
                1..=4 => {
                    let ch = (b'P' + (n - 1)) as char;
                    if mods.is_empty() {
                        format!("\x1bO{ch}")
                    } else {
                        format!("\x1b[1;{}{ch}", mods.xterm_param())
                    }
                }
                5 => format!("\x1b[15{}", modifier_tilde(mods)),
                6 => format!("\x1b[17{}", modifier_tilde(mods)),
                7 => format!("\x1b[18{}", modifier_tilde(mods)),
                8 => format!("\x1b[19{}", modifier_tilde(mods)),
                9 => format!("\x1b[20{}", modifier_tilde(mods)),
                10 => format!("\x1b[21{}", modifier_tilde(mods)),
                11 => format!("\x1b[23{}", modifier_tilde(mods)),
                12 => format!("\x1b[24{}", modifier_tilde(mods)),
                _ => return,
            };
            bytes.extend_from_slice(code.as_bytes());
        }
    }
}

fn modifier_tilde(mods: Modifiers) -> String {
    if mods.is_empty() {
        "~".into()
    } else {
        format!(";{}~", mods.xterm_param())
    }
}

/// Encode a logical key for a terminal using xterm/VT sequences.
pub fn encode_terminal_key(input: KeyInput, mods: Modifiers, app_cursor: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    match input {
        KeyInput::Char(c) => {
            if mods.ctrl {
                if let Some(byte) = ctrl_byte(c) {
                    if mods.alt {
                        out.push(0x1b);
                    }
                    out.push(byte);
                    return out;
                }
            }
            if mods.super_key {
                let cp = c as u32;
                out.extend_from_slice(
                    format!("\x1b[{cp};{}u", mods.xterm_param()).as_bytes(),
                );
                return out;
            }
            if mods.alt {
                out.push(0x1b);
            }
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        KeyInput::Named(named) => push_named(&mut out, named, mods, app_cursor),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, super_key: false };

    fn ch(c: char, mods: Modifiers) -> Vec<u8> {
        encode_terminal_key(KeyInput::Char(c), mods, false)
    }

    fn named(n: NamedKey, mods: Modifiers) -> Vec<u8> {
        encode_terminal_key(KeyInput::Named(n), mods, false)
    }

    #[test]
    fn plain_characters_and_unicode() {
        assert_eq!(ch('a', NONE), b"a");
        assert_eq!(ch('ж', NONE), "ж".as_bytes());
        assert_eq!(ch('a', Modifiers { shift: true, ..NONE }), b"a");
        assert_eq!(ch('a', Modifiers { alt: true, ..NONE }), b"\x1ba");
        assert_eq!(ch('[', Modifiers { super_key: true, ..NONE }), b"\x1b[91;9u");
    }

    #[test]
    fn ctrl_combinations() {
        let ctrl = Modifiers { ctrl: true, ..NONE };
        assert_eq!(ch('c', ctrl), [0x03]);
        assert_eq!(ch('C', ctrl), [0x03]);
        assert_eq!(ch(' ', ctrl), [0x00]);
        assert_eq!(ch('[', ctrl), [0x1b]);
        assert_eq!(ch('?', ctrl), [0x7f]);
        assert_eq!(ch('c', Modifiers { ctrl: true, alt: true, ..NONE }), b"\x1b\x03");
    }

    #[test]
    fn named_keys_and_modifiers() {
        assert_eq!(named(NamedKey::Esc, NONE), b"\x1b");
        assert_eq!(named(NamedKey::Tab, NONE), b"\t");
        assert_eq!(named(NamedKey::Tab, Modifiers { shift: true, ..NONE }), b"\x1b[Z");
        assert_eq!(named(NamedKey::Enter, NONE), b"\r");
        assert_eq!(named(NamedKey::Enter, Modifiers { shift: true, ..NONE }), b"\x1b[13;2u");
        assert_eq!(named(NamedKey::Backspace, NONE), b"\x7f");
        assert_eq!(named(NamedKey::Backspace, Modifiers { ctrl: true, ..NONE }), b"\x08");
        assert_eq!(named(NamedKey::Backspace, Modifiers { alt: true, ..NONE }), b"\x1b\x7f");
        assert_eq!(named(NamedKey::Delete, NONE), b"\x1b[3~");
        assert_eq!(named(NamedKey::Delete, Modifiers { ctrl: true, ..NONE }), b"\x1b[3;5~");
        assert_eq!(named(NamedKey::Home, NONE), b"\x1b[H");
        assert_eq!(named(NamedKey::End, Modifiers { ctrl: true, ..NONE }), b"\x1b[1;5F");
        assert_eq!(named(NamedKey::PageUp, NONE), b"\x1b[5~");
    }

    #[test]
    fn arrows_follow_application_cursor_mode() {
        let app = encode_terminal_key(KeyInput::Named(NamedKey::Up), NONE, true);
        assert_eq!(app, b"\x1bOA");
        let normal = encode_terminal_key(KeyInput::Named(NamedKey::Up), NONE, false);
        assert_eq!(normal, b"\x1b[A");
        let ctrl = encode_terminal_key(
            KeyInput::Named(NamedKey::Left),
            Modifiers { ctrl: true, ..NONE },
            true,
        );
        assert_eq!(ctrl, b"\x1b[1;5D");
        let shift_alt = encode_terminal_key(
            KeyInput::Named(NamedKey::Right),
            Modifiers { shift: true, alt: true, ..NONE },
            false,
        );
        assert_eq!(shift_alt, b"\x1b[1;4C");
    }

    #[test]
    fn function_keys() {
        assert_eq!(named(NamedKey::F(1), NONE), b"\x1bOP");
        assert_eq!(named(NamedKey::F(4), NONE), b"\x1bOS");
        assert_eq!(named(NamedKey::F(5), NONE), b"\x1b[15~");
        assert_eq!(named(NamedKey::F(12), NONE), b"\x1b[24~");
        assert_eq!(named(NamedKey::F(5), Modifiers { ctrl: true, ..NONE }), b"\x1b[15;5~");
        assert_eq!(named(NamedKey::F(2), Modifiers { shift: true, ..NONE }), b"\x1b[1;2Q");
    }

    #[test]
    fn modifier_latches_cycle_and_consume() {
        let mut state = ModifierState::default();
        assert_eq!(state.ctrl, Latch::Off);
        state.tap(Modifier::Ctrl);
        assert_eq!(state.ctrl, Latch::Armed);
        assert!(state.active().ctrl);
        state.consume();
        assert_eq!(state.ctrl, Latch::Off);
        state.tap(Modifier::Ctrl);
        state.tap(Modifier::Ctrl);
        assert_eq!(state.ctrl, Latch::Locked);
        state.consume();
        assert_eq!(state.ctrl, Latch::Locked);
        state.tap(Modifier::Shift);
        assert_eq!(state.active(), Modifiers { shift: true, ctrl: true, alt: false, super_key: false });
        state.clear();
        assert!(state.active().is_empty());
    }

    #[test]
    fn parses_physical_key_parts() {
        assert_eq!(KeyInput::from_parts("escape", None), Some(KeyInput::Named(NamedKey::Esc)));
        assert_eq!(KeyInput::from_parts("f12", None), Some(KeyInput::Named(NamedKey::F(12))));
        assert_eq!(KeyInput::from_parts("a", Some('a')), Some(KeyInput::Char('a')));
        assert_eq!(KeyInput::from_parts("unknown", Some('ж')), Some(KeyInput::Char('ж')));
        assert_eq!(KeyInput::from_parts("unknown", None), None);
    }
}
