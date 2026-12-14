//! Small persistent UI state (`~/.local/state/autark/state.json`).

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::write_atomic;
use crate::paths::AutarkPaths;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiState {
    /// Floating menu widget position, normalised to the free area (top-left).
    pub widget_x: f32,
    pub widget_y: f32,
    pub keyboard_visible: bool,
    pub keyboard_layout: Option<String>,
    pub workspace: usize,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            widget_x: 0.92,
            widget_y: 0.62,
            keyboard_visible: true,
            keyboard_layout: None,
            workspace: 0,
        }
    }
}

impl UiState {
    pub fn load(paths: &AutarkPaths) -> Self {
        Self::load_from(&paths.state_file()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let mut state: UiState = serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        state.normalize();
        Ok(state)
    }

    pub fn save(&self, paths: &AutarkPaths) -> io::Result<()> {
        self.save_to(&paths.state_file())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_atomic(path, &text)
    }

    pub fn normalize(&mut self) {
        if !self.widget_x.is_finite() {
            self.widget_x = 0.92;
        }
        if !self.widget_y.is_finite() {
            self.widget_y = 0.62;
        }
        self.widget_x = self.widget_x.clamp(0.0, 1.0);
        self.widget_y = self.widget_y.clamp(0.0, 1.0);
        if self.workspace > 7 {
            self.workspace = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_and_clamp() {
        let root = std::env::temp_dir().join(format!("autark-state-test-{}", std::process::id()));
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        let mut state = UiState::default();
        state.widget_x = 0.25;
        state.widget_y = 0.8;
        state.workspace = 2;
        state.save(&paths).unwrap();
        assert_eq!(UiState::load(&paths), state);
        let bad = UiState { widget_x: 4.0, widget_y: -1.0, workspace: 99, ..UiState::default() };
        let text = serde_json::to_string(&bad).unwrap();
        let parsed: UiState = serde_json::from_str(&text).unwrap();
        let mut parsed = parsed;
        parsed.normalize();
        assert_eq!(parsed.widget_x, 1.0);
        assert_eq!(parsed.widget_y, 0.0);
        assert_eq!(parsed.workspace, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
