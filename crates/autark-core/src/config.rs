//! User configuration in `~/.config/autark/config.toml`.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths::AutarkPaths;
use crate::{DEFAULT_FONT, DEFAULT_THEME};

pub const DEFAULT_INDEX_URL: &str =
    "https://raw.githubusercontent.com/Cheviiot/autark/main/index/stable.json";

/// Write a file atomically by writing a sibling temporary file and renaming.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("autark");
    let tmp = path.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub terminal: TerminalConfig,
    pub keyboard: KeyboardConfig,
    pub files: FilesConfig,
    pub packages: PackagesConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            terminal: TerminalConfig::default(),
            keyboard: KeyboardConfig::default(),
            files: FilesConfig::default(),
            packages: PackagesConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralConfig {
    /// Theme slug, e.g. `tokyo-night`.
    pub theme: String,
    /// Shell executable looked up under the Autark prefix.
    pub shell: String,
    pub font_family: String,
    pub font_size: f32,
    /// Extra terminfo/term value.
    pub term: String,
    /// First-run setup and close confirmation.
    pub confirm_close: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.into(),
            shell: "bash".into(),
            font_family: DEFAULT_FONT.into(),
            font_size: 12.5,
            term: "xterm-256color".into(),
            confirm_close: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TerminalConfig {
    /// Inner padding in density-independent pixels.
    pub padding: f32,
    pub scrollback: usize,
    pub cursor_blink: bool,
    pub copy_on_select: bool,
    /// Show a subtle top strip with tabs when more than one tab exists.
    pub show_tab_strip: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            padding: 8.0,
            scrollback: 10_000,
            cursor_blink: true,
            copy_on_select: false,
            show_tab_strip: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeyboardSize {
    Compact,
    Normal,
    Tall,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyboardConfig {
    pub enabled: bool,
    /// Keyboard panel height in dp in portrait orientation.
    pub height: f32,
    /// Keyboard panel height in dp in landscape orientation.
    pub landscape_height: f32,
    /// 0.35..=1.0 background opacity of the keyboard panel.
    pub opacity: f32,
    pub haptics: bool,
    pub haptic_ms: u64,
    /// Delay before a held key starts repeating.
    pub repeat_delay_ms: u64,
    pub repeat_interval_ms: u64,
    /// Preferred layout name; the language key cycles through `languages`.
    pub layout: String,
    pub languages: Vec<String>,
    /// Switch to the system IME from the built-in keyboard.
    pub allow_system_keyboard: bool,
    /// Commands shown in the Fn layer.  In the terminal they are typed and
    /// submitted with Enter; in a text field they are inserted.
    pub quick_commands: Vec<String>,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 260.0,
            landscape_height: 196.0,
            opacity: 1.0,
            haptics: true,
            haptic_ms: 10,
            repeat_delay_ms: 380,
            repeat_interval_ms: 45,
            layout: "en".into(),
            languages: vec!["en".into(), "ru".into()],
            allow_system_keyboard: true,
            quick_commands: vec![
                "clear".into(),
                "ls -la".into(),
                "pkg upgrade".into(),
            ],
        }
    }
}

impl KeyboardConfig {
    pub fn height_for(&self, landscape: bool) -> f32 {
        if landscape {
            self.landscape_height
        } else {
            self.height
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FilesConfig {
    pub show_hidden: bool,
    pub confirm_delete: bool,
    pub sftp_keepalive_secs: u64,
}

impl Default for FilesConfig {
    fn default() -> Self {
        Self {
            show_hidden: false,
            confirm_delete: true,
            sftp_keepalive_secs: 30,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PackagesConfig {
    pub index_url: String,
    pub auto_refresh_index: bool,
    pub check_updates: bool,
}

impl Default for PackagesConfig {
    fn default() -> Self {
        Self {
            index_url: DEFAULT_INDEX_URL.into(),
            auto_refresh_index: true,
            check_updates: true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("не удалось прочитать {path}: {source}")]
    Read { path: String, source: io::Error },
    #[error("не удалось разобрать {path}: {source}")]
    Parse { path: String, source: toml::de::Error },
    #[error("не удалось записать {path}: {source}")]
    Write { path: String, source: io::Error },
}

impl Config {
    pub fn load(paths: &AutarkPaths) -> Result<Self, ConfigError> {
        Self::load_from(&paths.config_file())
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.display().to_string(),
                    source,
                });
            }
        };
        let mut cfg: Config = toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.display().to_string(),
            source,
        })?;
        cfg.normalize();
        Ok(cfg)
    }

    pub fn save(&self, paths: &AutarkPaths) -> Result<(), ConfigError> {
        self.save_to(&paths.config_file())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(self).map_err(|e| ConfigError::Write {
            path: path.display().to_string(),
            source: io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
        })?;
        write_atomic(path, text.as_bytes()).map_err(|source| ConfigError::Write {
            path: path.display().to_string(),
            source,
        })
    }

    pub fn normalize(&mut self) {
        let g = &mut self.general;
        if g.theme.trim().is_empty() {
            g.theme = DEFAULT_THEME.into();
        }
        if g.shell.trim().is_empty() {
            g.shell = "bash".into();
        }
        if g.font_family.trim().is_empty() {
            g.font_family = DEFAULT_FONT.into();
        }
        g.font_size = if g.font_size.is_finite() {
            g.font_size.clamp(8.0, 28.0)
        } else {
            12.5
        };
        if g.term.trim().is_empty() {
            g.term = "xterm-256color".into();
        }

        let t = &mut self.terminal;
        t.padding = if t.padding.is_finite() { t.padding.clamp(0.0, 32.0) } else { 8.0 };
        t.scrollback = t.scrollback.clamp(100, 200_000);

        let k = &mut self.keyboard;
        k.height = if k.height.is_finite() { k.height.clamp(140.0, 480.0) } else { 260.0 };
        k.landscape_height = if k.landscape_height.is_finite() {
            k.landscape_height.clamp(120.0, 380.0)
        } else {
            196.0
        };
        k.opacity = if k.opacity.is_finite() {
            k.opacity.clamp(0.35, 1.0)
        } else {
            1.0
        };
        k.repeat_delay_ms = k.repeat_delay_ms.clamp(150, 2000);
        k.repeat_interval_ms = k.repeat_interval_ms.clamp(15, 500);
        k.haptic_ms = k.haptic_ms.clamp(1, 100);
        if k.languages.is_empty() {
            k.languages = vec!["en".into(), "ru".into()];
        }
        if !k.languages.contains(&k.layout) && !k.languages.is_empty() {
            k.layout = k.languages[0].clone();
        }
        if k.quick_commands.len() > 8 {
            k.quick_commands.truncate(8);
        }

        let p = &mut self.packages;
        if p.index_url.trim().is_empty() {
            p.index_url = DEFAULT_INDEX_URL.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_roundtrip() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn loads_partial_and_clamps() {
        let text = r#"
[general]
theme = "nord"
font_size = 99.0

[keyboard]
height = 5.0
opacity = 2.0
languages = []

[terminal]
scrollback = 1
"#;
        let mut cfg: Config = toml::from_str(text).unwrap();
        cfg.normalize();
        assert_eq!(cfg.general.theme, "nord");
        assert_eq!(cfg.general.font_size, 28.0);
        assert_eq!(cfg.general.shell, "bash");
        assert_eq!(cfg.keyboard.height, 140.0);
        assert_eq!(cfg.keyboard.opacity, 1.0);
        assert_eq!(cfg.keyboard.languages, vec!["en", "ru"]);
        assert_eq!(cfg.terminal.scrollback, 100);
    }

    #[test]
    fn missing_file_yields_defaults() {
        let root = std::env::temp_dir().join(format!("autark-cfg-test-{}", std::process::id()));
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        let cfg = Config::load(&paths).unwrap();
        assert_eq!(cfg, Config::default());
        cfg.save(&paths).unwrap();
        assert_eq!(Config::load(&paths).unwrap(), cfg);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
