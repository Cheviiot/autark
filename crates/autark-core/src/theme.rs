//! Unified theme system.
//!
//! Themes are plain TOML files in both the embedded Omarchy-derived collection
//! and `~/.config/autark/themes/`.  A user file with the same slug overrides a
//! built-in theme.  Applying a theme updates the GUI model, the terminal
//! palette and the environment exported to shell programs.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::builtin_themes::BUILTIN_THEMES;
use crate::color::Color;
use crate::paths::AutarkPaths;
use crate::{DEFAULT_THEME, VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiPalette {
    pub background: Color,
    pub surface: Color,
    pub overlay: Color,
    pub border: Color,
    pub foreground: Color,
    pub muted: Color,
    pub accent: Color,
    pub selection: Color,
    pub red: Color,
    pub orange: Color,
    pub yellow: Color,
    pub green: Color,
    pub cyan: Color,
    pub blue: Color,
    pub magenta: Color,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalPalette {
    pub background: Color,
    pub foreground: Color,
    pub cursor: Color,
    pub selection_background: Color,
    pub selection_foreground: Color,
    pub black: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub magenta: Color,
    pub cyan: Color,
    pub white: Color,
    pub bright_black: Color,
    pub bright_red: Color,
    pub bright_green: Color,
    pub bright_yellow: Color,
    pub bright_blue: Color,
    pub bright_magenta: Color,
    pub bright_cyan: Color,
    pub bright_white: Color,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub slug: String,
    pub mode: ThemeMode,
    pub ui: UiPalette,
    pub terminal: TerminalPalette,
}

#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("некорректный TOML: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("некорректная тема: {0}")]
    Invalid(String),
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] io::Error),
}

impl Theme {
    pub fn from_toml(text: &str) -> Result<Self, ThemeError> {
        let theme: Theme = toml::from_str(text)?;
        theme.validate()?;
        Ok(theme)
    }

    pub fn validate(&self) -> Result<(), ThemeError> {
        if self.slug.trim().is_empty() || self.name.trim().is_empty() {
            return Err(ThemeError::Invalid("имя и slug не должны быть пустыми".into()));
        }
        if !self
            .slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(ThemeError::Invalid(format!(
                "slug {:?} может содержать только a-z, 0-9 и '-'",
                self.slug
            )));
        }
        if self.ui.foreground.contrast(self.ui.background) < 4.5 {
            return Err(ThemeError::Invalid(format!(
                "недостаточный контраст текста {} на фоне {}",
                self.ui.foreground, self.ui.background
            )));
        }
        if self.terminal.foreground.contrast(self.terminal.background) < 4.5 {
            return Err(ThemeError::Invalid(
                "недостаточный контраст текста терминала на фоне терминала".into(),
            ));
        }
        Ok(())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn is_dark(&self) -> bool {
        self.mode == ThemeMode::Dark
    }

    pub fn terminal_ansi(&self) -> [Color; 16] {
        let t = &self.terminal;
        [
            t.black,
            t.red,
            t.green,
            t.yellow,
            t.blue,
            t.magenta,
            t.cyan,
            t.white,
            t.bright_black,
            t.bright_red,
            t.bright_green,
            t.bright_yellow,
            t.bright_blue,
            t.bright_magenta,
            t.bright_cyan,
            t.bright_white,
        ]
    }

    /// Environment exported to programs launched in a new session.  Existing
    /// shells pick it up after re-sourcing `~/.config/autark/theme.env`.
    pub fn env_vars(&self) -> BTreeMap<String, String> {
        let ui = &self.ui;
        let mut env = BTreeMap::new();
        env.insert("AUTARK_THEME".into(), self.slug.clone());
        env.insert("AUTARK_THEME_MODE".into(), match self.mode {
            ThemeMode::Dark => "dark".into(),
            ThemeMode::Light => "light".into(),
        });
        for (key, value) in [
            ("BACKGROUND", ui.background),
            ("SURFACE", ui.surface),
            ("OVERLAY", ui.overlay),
            ("BORDER", ui.border),
            ("FOREGROUND", ui.foreground),
            ("MUTED", ui.muted),
            ("ACCENT", ui.accent),
            ("SELECTION", ui.selection),
            ("RED", ui.red),
            ("ORANGE", ui.orange),
            ("YELLOW", ui.yellow),
            ("GREEN", ui.green),
            ("CYAN", ui.cyan),
            ("BLUE", ui.blue),
            ("MAGENTA", ui.magenta),
        ] {
            env.insert(format!("AUTARK_COLOR_{key}"), value.to_hex());
        }
        env.insert("AUTARK_STARSHIP_CONFIG".into(), "~/.config/autark/starship.toml".into());
        env
    }

    /// Write the active theme files and return the environment to inject in
    /// newly spawned processes.
    pub fn apply_to_environment(&self, paths: &AutarkPaths) -> io::Result<AppliedTheme> {
        let config = paths.config_dir();
        std::fs::create_dir_all(&config)?;
        let theme_file = config.join("theme.toml");
        crate::config::write_atomic(&theme_file, self.to_toml().as_bytes())?;

        let env = self.env_vars();
        let mut env_file = String::from("# Создано Autark. Выполните source, чтобы обновить текущую оболочку.\n");
        for (k, v) in &env {
            env_file.push_str(&format!("export {k}='{}'\n", v.replace('\'', "'\\''")));
        }
        let env_path = config.join("theme.env");
        crate::config::write_atomic(&env_path, env_file.as_bytes())?;

        let starship_path = config.join("starship.toml");
        // Starship uses ANSI colour names, so it follows the terminal palette.
        if !starship_path.exists() {
            crate::config::write_atomic(&starship_path, DEFAULT_STARSHIP.as_bytes())?;
        }

        let mut files = vec![theme_file, env_path];
        if starship_path.exists() {
            files.push(starship_path);
        }
        Ok(AppliedTheme { theme: self.clone(), env, files })
    }
}

const DEFAULT_STARSHIP: &str = r#"add_newline = true
command_timeout = 200
format = "[$directory$git_branch$git_status]($style)$character"

[character]
error_symbol = "[✗](bold cyan)"
success_symbol = "[❯](bold cyan)"

[directory]
truncation_length = 2
truncation_symbol = "…/"
repo_root_style = "bold cyan"
repo_root_format = "[$repo_root]($repo_root_style)[$path]($style)[$read_only]($read_only_style) "
style = "bold cyan"

[git_branch]
format = "[$branch]($style) "
style = "italic cyan"

[git_status]
format = '[$all_status]($style)'
style = "cyan"
ahead = "⇡${count} "
diverged = "⇕⇡${ahead_count}⇣${behind_count} "
behind = "⇣${count} "
conflicted = " "
up_to_date = ""
untracked = "? "
modified = " "
deleted = " "
renamed = " "
staged = ""

[cmd_duration]
format = "[$duration]($style) "
style = "bold yellow"
min_time = 500

[status]
disabled = false
style = "bold red"
format = "[$status]($style) "
"#;

#[derive(Clone, Debug)]
pub struct AppliedTheme {
    pub theme: Theme,
    pub env: BTreeMap<String, String>,
    pub files: Vec<std::path::PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, Theme>,
}

impl ThemeRegistry {
    /// Built-in themes only.  Infallible because they are validated by tests.
    pub fn builtin() -> Self {
        let mut themes = BTreeMap::new();
        for (slug, text) in BUILTIN_THEMES {
            match Theme::from_toml(text) {
                Ok(theme) => {
                    debug_assert_eq!(&theme.slug, slug);
                    themes.insert(theme.slug.clone(), theme);
                }
                Err(err) => panic!("встроенная тема {slug} некорректна: {err}"),
            }
        }
        Self { themes }
    }

    /// Built-ins plus user themes from `dir`.  Invalid files are reported, not fatal.
    pub fn load(dir: &Path) -> (Self, Vec<String>) {
        let mut registry = Self::builtin();
        let mut errors = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return (registry, errors);
        };
        let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            match std::fs::read_to_string(&path)
                .map_err(ThemeError::from)
                .and_then(|text| Theme::from_toml(&text))
            {
                Ok(theme) => {
                    registry.themes.insert(theme.slug.clone(), theme);
                }
                Err(err) => errors.push(format!("{}: {err}", path.display())),
            }
        }
        (registry, errors)
    }

    pub fn insert(&mut self, theme: Theme) {
        self.themes.insert(theme.slug.clone(), theme);
    }

    pub fn get(&self, slug: &str) -> Option<&Theme> {
        self.themes.get(slug)
    }

    pub fn resolve(&self, slug: &str) -> &Theme {
        self.themes
            .get(slug)
            .or_else(|| self.themes.get(DEFAULT_THEME))
            .or_else(|| self.themes.values().next())
            .expect("нужна хотя бы одна встроенная тема")
    }

    pub fn list(&self) -> Vec<&Theme> {
        self.themes.values().collect()
    }

    pub fn len(&self) -> usize {
        self.themes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }
}

impl fmt::Display for Theme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.slug)
    }
}

/// Informational theme metadata included in generated configs.
pub fn generator_note() -> String {
    format!("Создано Autark {VERSION}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_load_and_validate() {
        let reg = ThemeRegistry::builtin();
        assert!(reg.len() >= 24);
        let default = reg.resolve(DEFAULT_THEME);
        assert_eq!(default.slug, DEFAULT_THEME);
        assert!(default.is_dark());
        // Every built-in theme must be parseable and readable in its terminal.
        for theme in reg.list() {
            theme.validate().unwrap_or_else(|e| panic!("{}: {e}", theme.slug));
            assert_eq!(theme.terminal_ansi().len(), 16);
            let vars = theme.env_vars();
            assert_eq!(vars["AUTARK_THEME"], theme.slug);
        }
    }

    #[test]
    fn registry_roundtrip_and_override() {
        let dir = std::env::temp_dir().join(format!("autark-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let custom = Theme {
            name: "My Theme".into(),
            slug: "my-theme".into(),
            mode: ThemeMode::Dark,
            ..ThemeRegistry::builtin().resolve(DEFAULT_THEME).clone()
        };
        std::fs::write(dir.join("my-theme.toml"), custom.to_toml()).unwrap();
        std::fs::write(dir.join("broken.toml"), "name = \"broken\"").unwrap();
        let (reg, errors) = ThemeRegistry::load(&dir);
        assert_eq!(errors.len(), 1);
        assert_eq!(reg.resolve("my-theme").name, "My Theme");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apply_writes_theme_environment() {
        let root = std::env::temp_dir().join(format!("autark-apply-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        let theme = ThemeRegistry::builtin().resolve(DEFAULT_THEME).clone();
        let applied = theme.apply_to_environment(&paths).unwrap();
        assert!(paths.config_dir().join("theme.toml").exists());
        let env = std::fs::read_to_string(paths.config_dir().join("theme.env")).unwrap();
        assert!(env.contains(&format!("export AUTARK_THEME='{DEFAULT_THEME}'")));
        assert!(applied.env.contains_key("AUTARK_COLOR_ACCENT"));
        let reparsed = Theme::from_toml(&std::fs::read_to_string(paths.config_dir().join("theme.toml")).unwrap()).unwrap();
        assert_eq!(reparsed, theme);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
