//! Transactional installs, upgrades and removals with crash recovery.
//!
//! Before touching the prefix we stage every archive under
//! `$PREFIX/var/lib/autark/txn/stage`.  Files being replaced or removed are
//! moved to `txn/backup`; every newly written path is logged before the rename.
//! `active.json` marks a transaction in flight.  If the process dies, the next
//! mutating command (or `autark pkg repair`) restores the database and every
//! backed up file and removes newly written files that have no backup.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use autark_core::config::write_atomic;
use autark_core::paths::AutarkPaths;
use serde::{Deserialize, Serialize};

use crate::archive;
use crate::db::{InstalledDb, InstalledPackage};
use crate::index::PackageMeta;

pub const JOURNAL_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TxnPackage {
    pub name: String,
    pub version: String,
    pub revision: u32,
    /// `install`, `upgrade` or `remove`.
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TxnJournal {
    pub version: u32,
    pub id: String,
    pub kind: String,
    pub packages: Vec<TxnPackage>,
    pub will_write: Vec<String>,
    pub will_remove: Vec<String>,
    pub created_at: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum TxnError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] io::Error),
    #[error("ошибка архива: {0}")]
    Archive(#[from] archive::ArchiveError),
    #[error("ошибка транзакции: {0}")]
    Invalid(String),
}

#[derive(Clone, Debug)]
pub struct StagedPackage {
    pub meta: PackageMeta,
    /// Directory containing the extracted package tree (under txn/stage).
    pub stage_dir: PathBuf,
    /// Files/symlinks relative to the prefix.
    pub files: Vec<String>,
    /// Installed record to write into the database.
    pub record: InstalledPackage,
    /// Previously installed version for upgrades (to remove obsolete files).
    pub upgrade_from: Option<InstalledPackage>,
}

impl StagedPackage {
    pub fn installed_record(meta: &PackageMeta, files: &[String], installed_at: u64) -> InstalledPackage {
        InstalledPackage {
            name: meta.name.clone(),
            version: meta.version.clone(),
            revision: meta.revision,
            arch: meta.arch.clone(),
            description: meta.description.clone(),
            license: meta.license.clone(),
            deps: meta.deps.clone(),
            conflicts: meta.conflicts.clone(),
            files: files.to_vec(),
            installed_at,
        }
    }

    pub fn from_meta(
        meta: &PackageMeta,
        stage_dir: PathBuf,
        files: Vec<String>,
        upgrade_from: Option<InstalledPackage>,
        installed_at: u64,
    ) -> Self {
        let record = Self::installed_record(meta, &files, installed_at);
        Self { meta: meta.clone(), stage_dir, files, record, upgrade_from }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn journal_path(paths: &AutarkPaths) -> PathBuf {
    paths.txn_dir().join("active.json")
}

fn log_path(paths: &AutarkPaths) -> PathBuf {
    paths.txn_dir().join("progress.log")
}

fn backup_dir(paths: &AutarkPaths) -> PathBuf {
    paths.txn_dir().join("backup")
}

fn db_backup_path(paths: &AutarkPaths) -> PathBuf {
    paths.txn_dir().join("installed.json.bak")
}

pub fn active_transaction(paths: &AutarkPaths) -> Option<TxnJournal> {
    let bytes = fs::read(journal_path(paths)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Recover an interrupted transaction.  Returns `true` if an active journal
/// was rolled back.  Safe to call at any time.
pub fn recover(paths: &AutarkPaths) -> Result<bool, TxnError> {
    let txn_dir = paths.txn_dir();
    if !txn_dir.exists() {
        return Ok(false);
    }
    let active = journal_path(paths);
    if !active.exists() {
        // Staging leftovers from a crash before the journal was written.
        let _ = fs::remove_dir_all(&txn_dir);
        return Ok(false);
    }

    let backup_root = backup_dir(paths);
    let mut backed_up: BTreeSet<String> = BTreeSet::new();

    if backup_root.exists() {
        let mut rels = Vec::new();
        collect_entries(&backup_root, &backup_root, &mut rels)?;
        // Restore deepest paths first; sort is fine because we recreate parents.
        rels.sort();
        for rel in rels {
            let src = backup_root.join(&rel);
            let dst = paths.prefix.join(&rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&dst).is_ok() {
                let _ = remove_any(&dst);
            }
            move_path(&src, &dst)?;
            backed_up.insert(rel);
        }
    }

    // Remove files that were newly written (logged) and had no previous copy.
    if let Ok(log) = fs::read_to_string(log_path(paths)) {
        for line in log.lines() {
            if let Some(rel) = line.strip_prefix("W ") {
                if !backed_up.contains(rel) {
                    let target = paths.prefix.join(rel);
                    if fs::symlink_metadata(&target).is_ok() {
                        let _ = remove_any(&target);
                    }
                }
            }
        }
    }

    // Restore the installed database.
    let db_path = paths.installed_db();
    if db_backup_path(paths).exists() {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = fs::read(db_backup_path(paths))?;
        write_atomic(&db_path, &bytes)?;
    } else if db_path.exists() {
        let _ = fs::remove_file(&db_path);
    }

    let _ = fs::remove_file(&active);
    let _ = fs::remove_dir_all(&txn_dir);
    Ok(true)
}

fn collect_entries(root: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            collect_entries(root, &path, out)?;
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn remove_any(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Rename `src` to `dst`; fall back to copy+remove across filesystems.
fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc_exdev()) => {
            copy_symlink_or_file(src, dst)?;
            fs::remove_file(src)
        }
        Err(e) => Err(e),
    }
}

fn libc_exdev() -> i32 {
    // EXDEV is 18 on Linux and Android.
    18
}

fn copy_symlink_or_file(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_symlink() {
        let target = fs::read_link(src)?;
        unix_fs::symlink(target, dst)
    } else {
        fs::copy(src, dst)?;
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    }
}

fn move_to_backup(paths: &AutarkPaths, rel: &str) -> io::Result<bool> {
    let target = paths.prefix.join(rel);
    if fs::symlink_metadata(&target).is_err() {
        return Ok(false);
    }
    let backup = backup_dir(paths).join(rel);
    if let Some(parent) = backup.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::symlink_metadata(&backup).is_ok() {
        // Already backed up earlier in this transaction.
        let _ = remove_any(&backup)?;
    }
    move_path(&target, &backup)?;
    Ok(true)
}

fn append_progress(paths: &AutarkPaths, rel: &str) -> io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(log_path(paths))?;
    writeln!(f, "W {rel}")?;
    f.sync_data()?;
    Ok(())
}

fn validate_rel_path(rel: &str) -> Result<(), TxnError> {
    if rel.is_empty() || rel.contains('\n') || rel.starts_with('/') || rel.split('/').any(|c| c == ".." || c == "." || c.is_empty()) {
        return Err(TxnError::Invalid(format!("небезопасный путь пакета {rel:?}")));
    }
    Ok(())
}

struct TxnGuard<'a> {
    paths: &'a AutarkPaths,
    committed: bool,
}

impl Drop for TxnGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = rollback_inline(self.paths);
        }
    }
}

fn rollback_inline(paths: &AutarkPaths) -> Result<(), TxnError> {
    // Reuse the same code path as crash recovery while active.json still exists.
    let result = recover(paths);
    result.map(|_| ())
}

struct TxnSetup {
    journal: TxnJournal,
}

fn begin(paths: &AutarkPaths, kind: &str, packages: Vec<TxnPackage>, will_write: Vec<String>, will_remove: Vec<String>) -> Result<TxnSetup, TxnError> {
    if journal_path(paths).exists() {
        return Err(TxnError::Invalid("другая транзакция уже активна; выполните repair".into()));
    }
    let txn_dir = paths.txn_dir();
    fs::create_dir_all(&txn_dir)?;
    let installed_db = paths.installed_db();
    let backup_db = if installed_db.exists() {
        fs::read(&installed_db)?
    } else {
        serde_json::to_vec(&InstalledDb::default()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
    };
    write_atomic(&db_backup_path(paths), &backup_db)?;
    File::create(log_path(paths))?.sync_all()?;
    let journal = TxnJournal {
        version: JOURNAL_VERSION,
        id: format!("{}-{}", now_unix(), std::process::id()),
        kind: kind.to_string(),
        packages,
        will_write,
        will_remove,
        created_at: now_unix(),
    };
    let bytes = serde_json::to_vec_pretty(&journal)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(&journal_path(paths), &bytes)?;
    Ok(TxnSetup { journal })
}

/// Commit an install/upgrade transaction.  The staged packages must already be
/// extracted under `paths.txn_dir()/stage/<package>-<id>/`.  `new_db` is the
/// complete post-transaction database.
pub fn apply_install(
    paths: &AutarkPaths,
    staged: &[StagedPackage],
    new_db: &InstalledDb,
) -> Result<TxnJournal, TxnError> {
    if staged.is_empty() {
        return Err(TxnError::Invalid("пустая транзакция".into()));
    }
    // Collect the complete write set and reject duplicate paths across packages.
    let mut seen = BTreeSet::new();
    let mut will_write = Vec::new();
    let mut will_remove = Vec::new();
    let mut txn_packages = Vec::new();
    for pkg in staged {
        for rel in &pkg.files {
            validate_rel_path(rel)?;
            if !seen.insert(rel.clone()) {
                return Err(TxnError::Invalid(format!(
                    "пакеты {} и другой пакет владеют одним файлом {rel}",
                    pkg.meta.name
                )));
            }
            will_write.push(rel.clone());
        }
        if let Some(old) = &pkg.upgrade_from {
            for rel in &old.files {
                validate_rel_path(rel)?;
                if !pkg.files.contains(rel) {
                    will_remove.push(rel.clone());
                }
            }
            txn_packages.push(TxnPackage {
                name: pkg.meta.name.clone(),
                version: pkg.meta.version.clone(),
                revision: pkg.meta.revision,
                action: "upgrade".into(),
            });
        } else {
            txn_packages.push(TxnPackage {
                name: pkg.meta.name.clone(),
                version: pkg.meta.version.clone(),
                revision: pkg.meta.revision,
                action: "install".into(),
            });
        }
    }
    will_remove.sort();
    will_remove.dedup();

    // Verify staged files exist before creating the journal.
    for pkg in staged {
        for rel in &pkg.files {
            let src = pkg.stage_dir.join(rel);
            fs::symlink_metadata(&src).map_err(|e| {
                TxnError::Invalid(format!("отсутствует подготовленный файл {}: {e}", src.display()))
            })?;
        }
    }

    let setup = begin(
        paths,
        "install",
        txn_packages,
        will_write.clone(),
        will_remove.clone(),
    )?;
    let mut guard = TxnGuard { paths, committed: false };

    // Remove obsolete files from upgraded packages first (backed up so rollback restores them).
    for rel in &will_remove {
        move_to_backup(paths, rel)?;
    }

    // Write new files.
    for pkg in staged {
        for rel in &pkg.files {
            let src = pkg.stage_dir.join(rel);
            let dst = paths.prefix.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            // Back up any existing file/symlink at the target path.
            let had_existing = fs::symlink_metadata(&dst).is_ok();
            if had_existing {
                // Avoid backing up a path twice (e.g. old package file also in new files).
                let backup = backup_dir(paths).join(rel);
                if fs::symlink_metadata(&backup).is_err() {
                    move_to_backup(paths, rel)?;
                } else {
                    remove_any(&dst)?;
                }
            }
            append_progress(paths, rel)?;
            move_path(&src, &dst)?;
        }
    }

    // Persist the new database and commit.
    let db_bytes = serde_json::to_vec_pretty(new_db)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(&paths.installed_db(), &db_bytes)?;
    fs::remove_file(journal_path(paths))?;
    let _ = fs::remove_dir_all(paths.txn_dir());
    guard.committed = true;
    Ok(setup.journal)
}

/// Commit a removal transaction.  Files are moved into the backup directory;
/// the transaction commits by writing `new_db` and removing the backup.
pub fn apply_remove(
    paths: &AutarkPaths,
    removed: &[InstalledPackage],
    new_db: &InstalledDb,
) -> Result<TxnJournal, TxnError> {
    if removed.is_empty() {
        return Err(TxnError::Invalid("пустая транзакция удаления".into()));
    }
    let mut will_remove = Vec::new();
    let mut txn_packages = Vec::new();
    for pkg in removed {
        for rel in &pkg.files {
            validate_rel_path(rel)?;
            will_remove.push(rel.clone());
        }
        txn_packages.push(TxnPackage {
            name: pkg.name.clone(),
            version: pkg.version.clone(),
            revision: pkg.revision,
            action: "remove".into(),
        });
    }
    will_remove.sort();
    will_remove.dedup();
    let setup = begin(paths, "remove", txn_packages, Vec::new(), will_remove.clone())?;
    let mut guard = TxnGuard { paths, committed: false };

    for rel in &will_remove {
        move_to_backup(paths, rel)?;
    }
    // Prune now-empty directories inside the prefix (deepest first).
    prune_empty_parents(paths, &will_remove);

    let db_bytes = serde_json::to_vec_pretty(new_db)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(&paths.installed_db(), &db_bytes)?;
    fs::remove_file(journal_path(paths))?;
    let _ = fs::remove_dir_all(paths.txn_dir());
    guard.committed = true;
    Ok(setup.journal)
}

fn prune_empty_parents(paths: &AutarkPaths, rels: &[String]) {
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for rel in rels {
        if let Some(parent) = Path::new(rel).parent() {
            let mut cur = parent.to_path_buf();
            loop {
                if cur.as_os_str().is_empty() {
                    break;
                }
                dirs.insert(cur.clone());
                match cur.parent() {
                    Some(p) if !p.as_os_str().is_empty() => cur = p.to_path_buf(),
                    _ => break,
                }
            }
        }
    }
    // Deepest paths first.
    let mut dirs: Vec<PathBuf> = dirs.into_iter().collect();
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for dir in dirs {
        let full = paths.prefix.join(&dir);
        if let Ok(mut rd) = fs::read_dir(&full) {
            if rd.next().is_none() {
                let _ = fs::remove_dir(&full);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::DepReq;

    fn test_paths(root: &Path) -> AutarkPaths {
        AutarkPaths::new(root.join("usr"), root.join("home"))
    }

    fn meta(name: &str) -> PackageMeta {
        PackageMeta {
            name: name.into(),
            version: "1.0".into(),
            revision: 1,
            description: name.into(),
            license: "MIT".into(),
            homepage: None,
            recipe: None,
            arch: "aarch64".into(),
            deps: Vec::<DepReq>::new(),
            conflicts: vec![],
            provides: vec![],
            size: 0,
            download_size: 0,
            sha256: "a".repeat(64),
            url: "https://example.invalid/x".into(),
        }
    }

    fn stage_pkg(paths: &AutarkPaths, name: &str, files: &[(&str, &str)], upgrade_from: Option<InstalledPackage>) -> StagedPackage {
        let stage_dir = paths.txn_dir().join("stage").join(name);
        let _ = fs::remove_dir_all(&stage_dir);
        fs::create_dir_all(&stage_dir).unwrap();
        let mut rels = Vec::new();
        for (rel, content) in files {
            let p = stage_dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, content).unwrap();
            rels.push(rel.to_string());
        }
        StagedPackage::from_meta(&meta(name), stage_dir, rels, upgrade_from, 100)
    }

    #[test]
    fn install_upgrade_and_remove_are_transactional() {
        let root = std::env::temp_dir().join(format!("autark-txn-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = test_paths(&root);
        paths.ensure_base_dirs().unwrap();
        let mut db = InstalledDb::default();

        // Install foo with two files.
        let staged = vec![stage_pkg(&paths, "foo", &[("bin/foo", "v1"), ("share/foo/old.txt", "old")], None)];
        db.packages.insert("foo".into(), staged[0].record.clone());
        apply_install(&paths, &staged, &db).unwrap();
        assert_eq!(fs::read_to_string(paths.prefix.join("bin/foo")).unwrap(), "v1");
        assert_eq!(InstalledDb::load(&paths.installed_db()).unwrap(), db);
        assert!(!paths.txn_dir().exists());

        // Upgrade foo: replaces bin/foo, drops share/foo/old.txt, adds new file.
        let old = db.packages.get("foo").cloned().unwrap();
        let staged = vec![stage_pkg(&paths, "foo", &[("bin/foo", "v2"), ("share/foo/new.txt", "new")], Some(old.clone()))];
        let new_record = staged[0].record.clone();
        let mut db2 = db.clone();
        db2.packages.insert("foo".into(), new_record);
        apply_install(&paths, &staged, &db2).unwrap();
        assert_eq!(fs::read_to_string(paths.prefix.join("bin/foo")).unwrap(), "v2");
        assert!(!paths.prefix.join("share/foo/old.txt").exists());
        assert_eq!(fs::read_to_string(paths.prefix.join("share/foo/new.txt")).unwrap(), "new");
        db = db2;

        // Remove foo.
        let installed = db.packages.remove("foo").unwrap();
        apply_remove(&paths, &[installed], &db).unwrap();
        assert!(!paths.prefix.join("bin/foo").exists());
        assert!(!paths.prefix.join("share/foo/new.txt").exists());
        assert!(InstalledDb::load(&paths.installed_db()).unwrap().packages.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_install_is_rolled_back_on_recover() {
        let root = std::env::temp_dir().join(format!("autark-txn-recover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = test_paths(&root);
        paths.ensure_base_dirs().unwrap();
        // Initial state: foo v1 installed.
        let mut db = InstalledDb::default();
        let staged = vec![stage_pkg(&paths, "foo", &[("bin/foo", "v1"), ("bin/keep", "keep")], None)];
        db.packages.insert("foo".into(), staged[0].record.clone());
        apply_install(&paths, &staged, &db).unwrap();

        // Simulate a crash halfway through installing bar and upgrading foo.
        let _ = fs::create_dir_all(paths.txn_dir().join("backup/bin")).unwrap();
        let _ = fs::create_dir_all(paths.txn_dir().join("stage/bar/bin")).unwrap();
        fs::copy(paths.installed_db(), db_backup_path(&paths)).unwrap();
        // New file bin/bar written, foo's bin/foo replaced with v2, backup holds v1.
        fs::rename(paths.prefix.join("bin/foo"), backup_dir(&paths).join("bin/foo")).unwrap();
        fs::write(paths.prefix.join("bin/foo"), "v2-broken").unwrap();
        fs::write(paths.prefix.join("bin/bar"), "half").unwrap();
        let journal = TxnJournal {
            version: 1,
            id: "test".into(),
            kind: "install".into(),
            packages: vec![],
            will_write: vec!["bin/foo".into(), "bin/bar".into()],
            will_remove: vec![],
            created_at: 0,
        };
        write_atomic(&journal_path(&paths), &serde_json::to_vec(&journal).unwrap()).unwrap();
        fs::write(log_path(&paths), "W bin/foo\nW bin/bar\n").unwrap();
        // Also simulate db having been persisted partially.
        fs::write(paths.installed_db(), b"{}").unwrap();

        assert!(recover(&paths).unwrap());
        assert_eq!(fs::read_to_string(paths.prefix.join("bin/foo")).unwrap(), "v1");
        assert!(!paths.prefix.join("bin/bar").exists());
        assert_eq!(InstalledDb::load(&paths.installed_db()).unwrap(), db);
        assert!(!paths.txn_dir().exists());
        // A second recover is a no-op.
        assert!(!recover(&paths).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(validate_rel_path("../x").is_err());
        assert!(validate_rel_path("/etc/passwd").is_err());
        assert!(validate_rel_path("a//b").is_err());
        assert!(validate_rel_path("bin/foo\nbar").is_err());
        assert!(validate_rel_path("bin/foo").is_ok());
    }
}
