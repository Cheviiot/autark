//! Small single-line text editing model used by GUI tools, prompts and search.

use autark_core::{KeyInput, Modifiers, NamedKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    /// Cursor position as a byte offset at a char boundary.
    pub cursor: usize,
    pub secure: bool,
}

impl TextField {
    pub fn new(text: impl Into<String>, secure: bool) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            secure,
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
    }

    pub fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        if s.is_empty() {
            return;
        }
        if !self.text.is_char_boundary(self.cursor) {
            self.cursor = self.text.len();
        }
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = self
            .text
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| i < self.cursor)
            .last()
            .unwrap_or(0);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            let next = self.cursor + ch.len_utf8();
            self.text.replace_range(self.cursor..next, "");
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.cursor = self
            .text
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| i < self.cursor)
            .last()
            .unwrap_or(0);
    }

    pub fn move_right(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    /// Apply a logical key press.  Returns true if the key was consumed.
    pub fn handle_key(&mut self, input: KeyInput, mods: Modifiers) -> bool {
        if mods.ctrl {
            match input {
                KeyInput::Char('a') => {
                    self.home();
                    return true;
                }
                KeyInput::Char('e') => {
                    self.end();
                    return true;
                }
                KeyInput::Char('u') => {
                    self.cursor = 0;
                    self.text.drain(..self.cursor.min(self.text.len()));
                    return true;
                }
                KeyInput::Char('k') => {
                    let end = self.cursor.min(self.text.len());
                    self.text.truncate(end);
                    return true;
                }
                KeyInput::Char('w') => {
                    let before = &self.text[..self.cursor.min(self.text.len())];
                    let trimmed = before.trim_end();
                    let cut = trimmed
                        .rfind(char::is_whitespace)
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    self.text.replace_range(cut..self.cursor, "");
                    self.cursor = cut;
                    return true;
                }
                _ => {}
            }
        }
        match input {
            KeyInput::Char(c) => {
                self.insert(&c.to_string());
                true
            }
            KeyInput::Named(NamedKey::Backspace) => {
                self.backspace();
                true
            }
            KeyInput::Named(NamedKey::Delete) => {
                self.delete();
                true
            }
            KeyInput::Named(NamedKey::Left) => {
                self.move_left();
                true
            }
            KeyInput::Named(NamedKey::Right) => {
                self.move_right();
                true
            }
            KeyInput::Named(NamedKey::Home) => {
                self.home();
                true
            }
            KeyInput::Named(NamedKey::End) => {
                self.end();
                true
            }
            _ => false,
        }
    }

    pub fn display_text(&self) -> String {
        if self.secure {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
        super_key: false,
    };

    #[test]
    fn edits_ascii_and_unicode_by_char_boundary() {
        let mut f = TextField::new("", false);
        f.insert("привет");
        f.backspace();
        assert_eq!(f.text, "приве");
        f.insert("т мир");
        f.home();
        f.move_right();
        f.delete();
        assert_eq!(f.text, "пивет мир");
        f.end();
        f.insert("!");
        assert_eq!(f.text, "пивет мир!");
        f.backspace();
        assert_eq!(f.text, "пивет мир");
    }

    #[test]
    fn ctrl_shortcuts_and_secure_display() {
        let mut f = TextField::new("hello world", true);
        assert_eq!(f.display_text(), "•••••••••••");
        assert!(f.handle_key(KeyInput::Char('w'), Modifiers { ctrl: true, ..NONE }));
        assert_eq!(f.text, "hello ");
        f.handle_key(KeyInput::Named(NamedKey::Home), NONE);
        f.insert("say ");
        assert_eq!(f.text, "say hello ");
        f.handle_key(KeyInput::Named(NamedKey::End), NONE);
        f.handle_key(KeyInput::Named(NamedKey::Backspace), NONE);
        assert_eq!(f.text, "say hello");
    }
}
