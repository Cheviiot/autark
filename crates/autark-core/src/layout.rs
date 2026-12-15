//! Built-in and user-configurable keyboard layouts.
//!
//! A layout is a small TOML file with a name and rows of key tokens.  Tokens
//! are single characters (`q`), explicit unshifted/shifted pairs (`1!`, `-_`),
//! or named keys (`shift`, `lang`, `f7`).  The keyboard UI wraps the layout
//! rows with its toolbar, symbols layer and Fn layer.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::keyboard::{Modifier, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    Alpha,
    Symbols,
    Fn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyStyle {
    Normal,
    /// Modifier keys highlight when armed/locked.
    Modifier,
    /// Accent key such as Enter or the active layer switch.
    Accent,
    /// Muted key such as space or hide.
    Muted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Char { normal: char, shifted: char },
    Named(NamedKey),
    Modifier(Modifier),
    Layer(Layer),
    ToggleLanguage,
    SystemKeyboard,
    HideKeyboard,
    QuickCommand(usize),
    Copy,
    Paste,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyDef {
    pub action: KeyAction,
    /// Relative horizontal width in a flex row.
    pub width: f32,
    pub style: KeyStyle,
    pub repeat: bool,
}

impl KeyDef {
    pub fn new(action: KeyAction) -> Self {
        let width = match &action {
            KeyAction::Char { normal: ' ', .. } => 4.0,
            KeyAction::Layer(Layer::Alpha | Layer::Symbols) => 1.25,
            KeyAction::Modifier(Modifier::Shift) => 1.35,
            KeyAction::Named(NamedKey::Backspace) => 1.25,
            KeyAction::Named(NamedKey::Enter) => 1.5,
            KeyAction::QuickCommand(_) => 2.0,
            _ => 1.0,
        };
        let style = match &action {
            KeyAction::Modifier(_) => KeyStyle::Modifier,
            KeyAction::Named(NamedKey::Enter) => KeyStyle::Accent,
            KeyAction::Named(NamedKey::Backspace | NamedKey::Tab) => KeyStyle::Muted,
            KeyAction::SystemKeyboard | KeyAction::HideKeyboard | KeyAction::Copy | KeyAction::Paste => KeyStyle::Muted,
            KeyAction::Char { normal: ' ', .. } => KeyStyle::Normal,
            _ => KeyStyle::Normal,
        };
        let repeat = match &action {
            KeyAction::Char { .. } => true,
            KeyAction::Named(n) => n.repeats(),
            _ => false,
        };
        Self { action, width, style, repeat }
    }

    pub fn with_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Parse one layout token.  Returns an error string for invalid tokens.
    pub fn from_token(token: &str) -> Result<Self, String> {
        let lower = token.to_ascii_lowercase();
        let named = match lower.as_str() {
            "esc" | "escape" => Some(KeyAction::Named(NamedKey::Esc)),
            "tab" => Some(KeyAction::Named(NamedKey::Tab)),
            "enter" | "return" => Some(KeyAction::Named(NamedKey::Enter)),
            "bksp" | "backspace" => Some(KeyAction::Named(NamedKey::Backspace)),
            "del" | "delete" => Some(KeyAction::Named(NamedKey::Delete)),
            "ins" | "insert" => Some(KeyAction::Named(NamedKey::Insert)),
            "home" => Some(KeyAction::Named(NamedKey::Home)),
            "end" => Some(KeyAction::Named(NamedKey::End)),
            "pgup" | "pageup" => Some(KeyAction::Named(NamedKey::PageUp)),
            "pgdn" | "pagedown" => Some(KeyAction::Named(NamedKey::PageDown)),
            "up" => Some(KeyAction::Named(NamedKey::Up)),
            "down" => Some(KeyAction::Named(NamedKey::Down)),
            "left" => Some(KeyAction::Named(NamedKey::Left)),
            "right" => Some(KeyAction::Named(NamedKey::Right)),
            "ctrl" | "control" => Some(KeyAction::Modifier(Modifier::Ctrl)),
            "alt" => Some(KeyAction::Modifier(Modifier::Alt)),
            "shift" => Some(KeyAction::Modifier(Modifier::Shift)),
            "super" | "meta" => Some(KeyAction::Modifier(Modifier::Super)),
            "fn" => Some(KeyAction::Layer(Layer::Fn)),
            "sym" | "symbols" => Some(KeyAction::Layer(Layer::Symbols)),
            "abc" | "alpha" => Some(KeyAction::Layer(Layer::Alpha)),
            "lang" | "language" => Some(KeyAction::ToggleLanguage),
            "sys" | "system" => Some(KeyAction::SystemKeyboard),
            "hide" => Some(KeyAction::HideKeyboard),
            "copy" => Some(KeyAction::Copy),
            "paste" => Some(KeyAction::Paste),
            "space" => Some(KeyAction::Char { normal: ' ', shifted: ' ' }),
            _ => None,
        };
        if let Some(action) = named {
            return Ok(Self::new(action));
        }
        if lower.len() >= 2 && lower.len() <= 3 && lower.starts_with('f') {
            if let Ok(n) = lower[1..].parse::<u8>() {
                if (1..=12).contains(&n) {
                    return Ok(Self::new(KeyAction::Named(NamedKey::F(n))));
                }
            }
        }
        let chars: Vec<char> = token.chars().collect();
        match chars.as_slice() {
            [c] => Ok(Self::new(KeyAction::Char { normal: *c, shifted: shifted_char(*c) })),
            [a, b] => Ok(Self::new(KeyAction::Char { normal: *a, shifted: *b })),
            _ => Err(format!("неизвестный токен клавиши {token:?}")),
        }
    }
}

/// Shifted variant of a character for single-character layout tokens.
pub fn shifted_char(c: char) -> char {
    if c.is_alphabetic() {
        return c.to_uppercase().next().unwrap_or(c);
    }
    match c {
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        other => other,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LayoutDef {
    pub name: String,
    pub title: String,
    pub rows: Vec<Vec<String>>,
}

impl LayoutDef {
    pub fn from_toml(text: &str) -> Result<Self, String> {
        let layout: LayoutDef = toml::from_str(text).map_err(|e| e.to_string())?;
        layout.validate()?;
        Ok(layout)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.title.trim().is_empty() {
            return Err("имя и заголовок раскладки не должны быть пустыми".into());
        }
        if self.rows.is_empty() || self.rows.len() > 4 {
            return Err(format!("раскладка {} должна содержать от 1 до 4 рядов", self.name));
        }
        for row in &self.rows {
            if row.is_empty() || row.len() > 14 {
                return Err(format!("раскладка {} содержит пустой или слишком длинный ряд", self.name));
            }
            for token in row {
                KeyDef::from_token(token).map_err(|e| format!("раскладка {}: {e}", self.name))?;
            }
        }
        Ok(())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// Convert each token to a key definition with uniform weight.
    pub fn key_rows(&self) -> Result<Vec<Vec<KeyDef>>, String> {
        self.rows
            .iter()
            .map(|row| row.iter().map(|t| KeyDef::from_token(t)).collect())
            .collect()
    }
}

const BUILTIN_LAYOUTS: &[(&str, &str)] = &[
    ("en", include_str!("../../../config/default/layouts/en.toml")),
    ("ru", include_str!("../../../config/default/layouts/ru.toml")),
];

#[derive(Clone, Debug, Default)]
pub struct LayoutRegistry {
    layouts: BTreeMap<String, LayoutDef>,
}

impl LayoutRegistry {
    pub fn builtin() -> Self {
        let mut layouts = BTreeMap::new();
        for (name, text) in BUILTIN_LAYOUTS {
            let layout = LayoutDef::from_toml(text)
                .unwrap_or_else(|e| panic!("встроенная раскладка {name} некорректна: {e}"));
            layouts.insert(layout.name.clone(), layout);
        }
        Self { layouts }
    }

    pub fn load(dir: &Path) -> (Self, Vec<String>) {
        let mut reg = Self::builtin();
        let mut errors = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return (reg, errors);
        };
        let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| LayoutDef::from_toml(&t))
            {
                Ok(layout) => {
                    reg.layouts.insert(layout.name.clone(), layout);
                }
                Err(err) => errors.push(format!("{}: {err}", path.display())),
            }
        }
        (reg, errors)
    }

    pub fn get(&self, name: &str) -> Option<&LayoutDef> {
        self.layouts.get(name)
    }

    pub fn resolve(&self, name: &str) -> &LayoutDef {
        self.layouts
            .get(name)
            .or_else(|| self.layouts.get("en"))
            .or_else(|| self.layouts.values().next())
            .expect("нужна хотя бы одна встроенная раскладка")
    }

    pub fn list(&self) -> Vec<&LayoutDef> {
        self.layouts.values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_layouts_parse() {
        let reg = LayoutRegistry::builtin();
        let en = reg.resolve("en");
        assert_eq!(en.title, "EN");
        let rows = en.key_rows().unwrap();
        assert_eq!(rows[0][0].action, KeyAction::Char { normal: 'q', shifted: 'Q' });
        let ru = reg.resolve("ru");
        assert_eq!(ru.key_rows().unwrap()[0][0].action, KeyAction::Char { normal: 'й', shifted: 'Й' });
    }

    #[test]
    fn parses_explicit_pairs_and_named_keys() {
        let k = KeyDef::from_token("1!").unwrap();
        assert_eq!(k.action, KeyAction::Char { normal: '1', shifted: '!' });
        let k = KeyDef::from_token("-_").unwrap();
        assert_eq!(k.action, KeyAction::Char { normal: '-', shifted: '_' });
        assert_eq!(KeyDef::from_token("f7").unwrap().action, KeyAction::Named(NamedKey::F(7)));
        assert_eq!(KeyDef::from_token("ctrl").unwrap().action, KeyAction::Modifier(Modifier::Ctrl));
        assert_eq!(KeyDef::from_token("lang").unwrap().action, KeyAction::ToggleLanguage);
        assert!(KeyDef::from_token("nonsense").is_err());
        assert!(KeyDef::from_token("").is_err());
    }

    #[test]
    fn shifted_chars_cover_programming_symbols() {
        assert_eq!(shifted_char('a'), 'A');
        assert_eq!(shifted_char('5'), '%');
        assert_eq!(shifted_char('/'), '?');
        assert_eq!(shifted_char('`'), '~');
        assert_eq!(shifted_char('я'), 'Я');
    }

    #[test]
    fn custom_layout_loads_and_overrides() {
        let dir = std::env::temp_dir().join(format!("autark-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("colemak.toml"),
            "name = \"colemak\"\ntitle = \"COLEMAK\"\nrows = [[\"q\",\"w\",\"f\",\"p\",\"g\",\"j\",\"l\",\"u\",\"y\",\";\"]]\n",
        )
        .unwrap();
        std::fs::write(dir.join("bad.toml"), "name = \"bad\"\ntitle = \"X\"\nrows = [[\"\n" as &str).unwrap();
        let (reg, errors) = LayoutRegistry::load(&dir);
        assert_eq!(errors.len(), 1);
        assert_eq!(reg.resolve("colemak").title, "COLEMAK");
        assert_eq!(reg.resolve("missing").name, "en");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
