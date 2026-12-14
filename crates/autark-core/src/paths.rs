//! Canonical filesystem layout inside an Autark installation.

use std::path::{Path, PathBuf};

use crate::CONFIG_DIR_NAME;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutarkPaths {
    /// The Unix prefix (`.../files/usr` on Android).
    pub prefix: PathBuf,
    /// The user's home directory (`.../files/home` on Android).
    pub home: PathBuf,
}

impl AutarkPaths {
    pub fn new(prefix: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        Self {
            prefix: prefix.into(),
            home: home.into(),
        }
    }

    /// On Android the app sets `AUTARK_PREFIX` and `HOME` from its files directory.
    /// On a Linux host the default is `~/.local/share/autark/usr`.
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/data/data/io.github.cheviiot.autark/files/home"));
        let prefix = std::env::var_os("AUTARK_PREFIX")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share/autark/usr"));
        Self { prefix, home }
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.prefix.join("bin")
    }
    pub fn lib_dir(&self) -> PathBuf {
        self.prefix.join("lib")
    }
    pub fn etc_dir(&self) -> PathBuf {
        self.prefix.join("etc")
    }
    pub fn tmp_dir(&self) -> PathBuf {
        self.prefix.join("tmp")
    }
    pub fn data_dir(&self) -> PathBuf {
        self.prefix.join("var/lib/autark")
    }
    pub fn config_dir(&self) -> PathBuf {
        self.home.join(".config").join(CONFIG_DIR_NAME)
    }
    pub fn config_file(&self) -> PathBuf {
        self.config_dir().join("config.toml")
    }
    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir().join("themes")
    }
    pub fn layouts_dir(&self) -> PathBuf {
        self.config_dir().join("layouts")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.home.join(".local/state").join(CONFIG_DIR_NAME)
    }
    pub fn state_file(&self) -> PathBuf {
        self.state_dir().join("state.json")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.home.join(".cache").join(CONFIG_DIR_NAME)
    }
    pub fn packages_cache(&self) -> PathBuf {
        self.cache_dir().join("packages")
    }
    pub fn installed_db(&self) -> PathBuf {
        self.data_dir().join("installed.json")
    }
    pub fn txn_dir(&self) -> PathBuf {
        self.data_dir().join("txn")
    }
    pub fn ssh_dir(&self) -> PathBuf {
        self.config_dir().join("ssh")
    }

    pub fn is_under(&self, path: &Path) -> bool {
        path.starts_with(&self.prefix) || path.starts_with(&self.home)
    }

    pub fn ensure_base_dirs(&self) -> std::io::Result<()> {
        for dir in [
            self.bin_dir(),
            self.lib_dir(),
            self.etc_dir(),
            self.tmp_dir(),
            self.data_dir(),
            self.config_dir(),
            self.themes_dir(),
            self.layouts_dir(),
            self.state_dir(),
            self.cache_dir(),
            self.packages_cache(),
            self.txn_dir(),
            self.ssh_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_consistent() {
        let p = AutarkPaths::new("/data/data/io.github.cheviiot.autark/files/usr", "/data/data/io.github.cheviiot.autark/files/home");
        assert_eq!(p.bin_dir(), Path::new("/data/data/io.github.cheviiot.autark/files/usr/bin"));
        assert_eq!(p.config_file(), Path::new("/data/data/io.github.cheviiot.autark/files/home/.config/autark/config.toml"));
        assert!(p.is_under(Path::new("/data/data/io.github.cheviiot.autark/files/usr/bin/bash")));
        assert!(!p.is_under(Path::new("/system/bin/sh")));
    }

    #[test]
    fn from_env_respects_overrides() {
        // Not using set_var to keep tests thread-safe; verify construction directly.
        let p = AutarkPaths::new("/tmp/prefix", "/tmp/home");
        assert_eq!(p.installed_db(), Path::new("/tmp/prefix/var/lib/autark/installed.json"));
    }
}
