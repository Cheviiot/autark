//! Core types shared by the Autark app, CLI and package tooling.
//!
//! This crate deliberately has no platform or UI dependencies: themes, config,
//! keyboard layouts and terminal key encoding are all testable on the host.

pub mod color;
pub mod config;
pub mod ipc;
pub mod keyboard;
pub mod layout;
pub mod opencode;
pub mod paths;
pub mod state;
pub mod theme;

mod builtin_themes;

pub use color::Color;
pub use config::Config;
pub use keyboard::{KeyInput, Modifier, Modifiers, NamedKey, encode_terminal_key};
pub use layout::{KeyAction, KeyDef, KeyStyle, Layer, LayoutDef, LayoutRegistry};
pub use paths::AutarkPaths;
pub use state::UiState;
pub use theme::{AppliedTheme, TerminalPalette, Theme, ThemeMode, ThemeRegistry, UiPalette};

/// Version of the Autark product, used by the app, CLI and package metadata.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const APP_ID: &str = "io.github.cheviiot.autark";
pub const CONFIG_DIR_NAME: &str = "autark";
pub const DEFAULT_THEME: &str = "autark-oled";
pub const DEFAULT_FONT: &str = "JetBrainsMono Nerd Font";
