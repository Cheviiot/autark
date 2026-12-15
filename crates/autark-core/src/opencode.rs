//! Automatic OpenCode integration managed by Autark.
//!
//! Autark writes a small managed OpenCode configuration file inside its own
//! config directory and exposes it through `OPENCODE_CONFIG`.  OpenCode merges
//! this file with the user's global and project configuration, so the native
//! Autark MCP server is connected out of the box without editing or replacing
//! the user's own `~/.config/opencode/opencode.json`.

use std::io;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::config::write_atomic;
use crate::paths::AutarkPaths;

pub const CONFIG_FILE: &str = "opencode.json";
pub const MCP_SERVER_NAME: &str = "autark";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnsureConfig {
    pub path: PathBuf,
    pub created: bool,
    pub updated: bool,
}

/// Path of the Autark-managed OpenCode config fragment.
pub fn config_path(paths: &AutarkPaths) -> PathBuf {
    paths.config_dir().join(CONFIG_FILE)
}

/// Command used by OpenCode to start the native Autark MCP server.
pub fn mcp_command(paths: &AutarkPaths) -> Vec<String> {
    vec![
        paths
            .bin_dir()
            .join("autark")
            .to_string_lossy()
            .into_owned(),
        "mcp".to_string(),
    ]
}

/// Complete configuration fragment written for OpenCode.
pub fn config_value(paths: &AutarkPaths) -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "mcp": {
            "servers": {
                MCP_SERVER_NAME: {
                    "type": "local",
                    "command": mcp_command(paths),
                    // The server speaks the classic initialize handshake up to
                    // MCP 2025-11-25; skip the 2026-07-28 discovery probe.
                    "protocol": "legacy",
                    // Keep Autark tools on the native tool list.
                    "codemode": false,
                    "timeout": {
                        "startup": 15000,
                        "catalog": 15000,
                        "execution": 3600000
                    }
                }
            }
        }
    })
}

/// Create or refresh the managed fragment.  Returns whether it changed.
pub fn ensure_config(paths: &AutarkPaths) -> io::Result<EnsureConfig> {
    let path = config_path(paths);
    let existed = path.is_file();
    let text = serde_json::to_string_pretty(&config_value(paths))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        + "\n";
    let old = std::fs::read_to_string(&path).ok();
    if old.as_deref() == Some(text.as_str()) {
        return Ok(EnsureConfig {
            path,
            created: false,
            updated: false,
        });
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(EnsureConfig {
        path,
        created: !existed,
        updated: existed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_config_contains_autark_mcp_server() {
        let root =
            std::env::temp_dir().join(format!("autark-opencode-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        let first = ensure_config(&paths).unwrap();
        assert!(first.created);
        assert!(!first.updated);
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&first.path).unwrap()).unwrap();
        let server = &value["mcp"]["servers"]["autark"];
        assert_eq!(server["type"], "local");
        assert_eq!(server["protocol"], "legacy");
        assert_eq!(server["codemode"], false);
        assert_eq!(
            server["command"][0].as_str().unwrap(),
            paths.bin_dir().join("autark").to_string_lossy()
        );
        assert_eq!(server["command"][1], "mcp");
        let second = ensure_config(&paths).unwrap();
        assert!(!second.created);
        assert!(!second.updated);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
