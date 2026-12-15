//! Installed package database (`$PREFIX/var/lib/autark/installed.json`).

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use autark_core::config::write_atomic;
use serde::{Deserialize, Serialize};

use crate::version::DepReq;

pub const DB_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub revision: u32,
    pub arch: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub deps: Vec<DepReq>,
    #[serde(default)]
    pub conflicts: Vec<DepReq>,
    /// Files relative to the Autark prefix.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub installed_at: u64,
}

impl InstalledPackage {
    pub fn display_version(&self) -> String {
        format!("{}-{}", self.version, self.revision)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledDb {
    pub schema: u32,
    #[serde(default)]
    pub packages: BTreeMap<String, InstalledPackage>,
}

impl Default for InstalledDb {
    fn default() -> Self {
        Self { schema: DB_SCHEMA, packages: BTreeMap::new() }
    }
}

impl InstalledDb {
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let db: InstalledDb = serde_json::from_slice(&bytes)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                if db.schema != DB_SCHEMA {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("неподдерживаемая версия базы установленных: {}", db.schema),
                    ));
                }
                Ok(db)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_atomic(path, &bytes)
    }

    pub fn get(&self, name: &str) -> Option<&InstalledPackage> {
        self.packages.get(name)
    }

    pub fn is_installed(&self, name: &str) -> bool {
        self.packages.contains_key(name)
    }

    /// Installed packages that depend on `name`.
    pub fn reverse_dependencies(&self, name: &str) -> Vec<&InstalledPackage> {
        self.packages
            .values()
            .filter(|p| p.name != name && p.deps.iter().any(|d| d.name == name))
            .collect()
    }

    /// Installed packages that would break if `name` were removed.
    pub fn dependents_of(&self, name: &str) -> Vec<String> {
        self.reverse_dependencies(name)
            .into_iter()
            .map(|p| p.name.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_roundtrip_and_reverse_deps() {
        let dir = std::env::temp_dir().join(format!("autark-db-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("installed.json");
        let mut db = InstalledDb::default();
        db.packages.insert(
            "bash".into(),
            InstalledPackage {
                name: "bash".into(),
                version: "5.2.37".into(),
                revision: 1,
                arch: "aarch64".into(),
                description: "shell".into(),
                license: "GPL-3.0".into(),
                deps: vec![DepReq::parse("readline>=8").unwrap()],
                conflicts: vec![],
                files: vec!["bin/bash".into()],
                installed_at: 42,
            },
        );
        db.packages.insert(
            "readline".into(),
            InstalledPackage {
                name: "readline".into(),
                version: "8.2".into(),
                revision: 1,
                arch: "aarch64".into(),
                description: String::new(),
                license: String::new(),
                deps: vec![],
                conflicts: vec![],
                files: vec!["lib/libreadline.so".into()],
                installed_at: 41,
            },
        );
        db.save(&path).unwrap();
        let loaded = InstalledDb::load(&path).unwrap();
        assert_eq!(loaded, db);
        assert_eq!(loaded.dependents_of("readline"), vec!["bash"]);
        assert!(loaded.dependents_of("bash").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
