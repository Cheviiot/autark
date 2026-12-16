//! Package manager core shared by the `autark` CLI and the GUI Packages tool.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use autark_core::config::{DEFAULT_INDEX_URL, write_atomic};
use autark_core::paths::AutarkPaths;

use crate::archive::{self, ArchiveError};
use crate::db::{InstalledDb, InstalledPackage};
use crate::index::{IndexError, IndexFile, IndexPayload, PackageMeta, TrustStore};
use crate::resolve::{self, ResolveError, build_candidates, order_install};
use crate::txn::{self, StagedPackage, TxnError};
use crate::version::{DepReq, ReqSet, VersionKey};

const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PkgError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    #[error("ошибка индекса: {0}")]
    Index(#[from] IndexError),
    #[error("ошибка зависимостей: {0}")]
    Resolve(#[from] ResolveError),
    #[error("сетевая ошибка: {0}")]
    Network(String),
    #[error("ошибка архива: {0}")]
    Archive(#[from] ArchiveError),
    #[error("ошибка транзакции: {0}")]
    Txn(#[from] TxnError),
    #[error("неизвестный пакет {0:?}")]
    UnknownPackage(String),
    #[error("пакет {0:?} не установлен")]
    NotInstalled(String),
    #[error("нельзя удалить {package}: от него зависят {dependents}")]
    Dependents { package: String, dependents: String },
    #[error("неверное описание пакета {0:?}")]
    InvalidSpec(String),
    #[error("{0}")]
    Message(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Message(String),
    IndexFetched { packages: usize },
    Resolving,
    Downloading { package: String, done: u64, total: u64 },
    Verifying { package: String },
    Extracting { package: String },
    Applying { package: String },
    Done(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Install,
    Upgrade,
}

#[derive(Clone, Debug)]
pub struct PlanAction {
    pub kind: ActionKind,
    pub package: PackageMeta,
    pub old: Option<InstalledPackage>,
}

#[derive(Clone, Debug, Default)]
pub struct InstallPlan {
    pub actions: Vec<PlanAction>,
    pub download_bytes: u64,
}

impl InstallPlan {
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct InstallReport {
    pub installed: Vec<String>,
    pub upgraded: Vec<String>,
    pub bytes_downloaded: u64,
}

#[derive(Clone, Debug)]
pub struct PkgManager {
    pub paths: AutarkPaths,
    pub arch: String,
    pub index_url: String,
    pub trust: TrustStore,
    pub offline: bool,
}

impl PkgManager {
    pub fn new(paths: AutarkPaths, arch: &str) -> Self {
        let index_url = autark_core::Config::load(&paths)
            .map(|c| c.packages.index_url)
            .unwrap_or_else(|_| DEFAULT_INDEX_URL.to_string());
        Self {
            paths,
            arch: arch.to_string(),
            index_url,
            trust: TrustStore::default(),
            offline: false,
        }
    }

    pub fn with_index(paths: AutarkPaths, arch: &str, index_url: impl Into<String>) -> Self {
        Self {
            paths,
            arch: arch.to_string(),
            index_url: index_url.into(),
            trust: TrustStore::default(),
            offline: false,
        }
    }

    pub fn with_trust(mut self, trust: TrustStore) -> Self {
        self.trust = trust;
        self
    }

    pub fn offline(mut self, offline: bool) -> Self {
        self.offline = offline;
        self
    }

    fn index_cache(&self) -> PathBuf {
        self.paths.packages_cache().join("index.json")
    }

    /// Fetch and verify the index from the network, updating the cache.
    pub fn refresh_index(&self) -> Result<IndexPayload, PkgError> {
        if self.offline {
            return Err(PkgError::Network("offline mode".into()));
        }
        let bytes = fetch_url(&self.index_url, MAX_INDEX_BYTES as u64)?;
        let file = IndexFile::parse_and_verify(&bytes, &self.trust)?;
        write_atomic(&self.index_cache(), &bytes)?;
        Ok(file.payload)
    }

    /// Load the verified cached index without network access.
    pub fn cached_index(&self) -> Result<IndexPayload, PkgError> {
        let bytes = fs::read(self.index_cache()).map_err(|e| {
            PkgError::Message(format!("нет кэша индекса пакетов ({}): {e}", self.index_cache().display()))
        })?;
        let file = IndexFile::parse_and_verify(&bytes, &self.trust)?;
        Ok(file.payload)
    }

    /// Load the index: refresh when online; if the network fails, fall back to
    /// the verified cache (if allowed).
    pub fn load_index(&self, allow_cache_fallback: bool) -> Result<IndexPayload, PkgError> {
        if self.offline {
            return self.cached_index();
        }
        match self.refresh_index() {
            Ok(payload) => Ok(payload),
            Err(err) => {
                if allow_cache_fallback {
                    if let Ok(cached) = self.cached_index() {
                        return Ok(cached);
                    }
                }
                Err(err)
            }
        }
    }

    pub fn installed(&self) -> Result<InstalledDb, PkgError> {
        InstalledDb::load(&self.paths.installed_db()).map_err(PkgError::Io)
    }

    /// Roll back an interrupted transaction if one is present.
    pub fn recover(&self) -> Result<bool, PkgError> {
        txn::recover(&self.paths).map_err(PkgError::Txn)
    }

    /// Parse `name`, `name@version` or a requirement such as `name>=1.0`.
    pub fn parse_spec(spec: &str) -> Result<(String, ReqSet, bool), PkgError> {
        let spec = spec.trim();
        if spec.is_empty() {
            return Err(PkgError::InvalidSpec(spec.into()));
        }
        if let Some((name, ver)) = spec.split_once('@') {
            let name = name.trim();
            let ver = ver.trim().trim_start_matches('=');
            let req = DepReq {
                name: name.to_string(),
                op: crate::version::DepOp::Exact,
                version: Some(ver.to_string()),
            };
            return Ok((name.to_string(), ReqSet::single(req), true));
        }
        if spec.contains(['>', '<', '=', '^', '~']) {
            let dep = DepReq::parse(spec).map_err(|_| PkgError::InvalidSpec(spec.into()))?;
            let explicit = dep.op != crate::version::DepOp::Any;
            return Ok((dep.name.clone(), ReqSet::single(dep), explicit));
        }
        if !spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
        {
            return Err(PkgError::InvalidSpec(spec.into()));
        }
        Ok((spec.to_string(), ReqSet::any(), false))
    }

    fn names_in_closure(
        &self,
        index: &IndexPayload,
        installed: &InstalledDb,
        roots: &[String],
    ) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut queue: VecDeque<String> = roots.iter().cloned().collect();
        while let Some(name) = queue.pop_front() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(meta) = index.find(&name, &self.arch) {
                for dep in &meta.deps {
                    queue.push_back(dep.name.clone());
                }
            }
            if let Some(inst) = installed.get(&name) {
                for dep in &inst.deps {
                    queue.push_back(dep.name.clone());
                }
            }
        }
        seen
    }

    /// Build a plan for installing/upgrading packages.
    ///
    /// * `specs` — package specs (`foo`, `foo@1.2`, `foo>=1.2`).
    /// * `upgrade_all` — upgrade every installed package.
    /// * `upgrade_only` — require specs to already be installed (used by
    ///   `autark upgrade foo`).
    pub fn plan_install(
        &self,
        index: &IndexPayload,
        specs: &[String],
        upgrade_all: bool,
        upgrade_only: bool,
    ) -> Result<InstallPlan, PkgError> {
        self.recover()?;
        let installed = self.installed()?;
        let candidates = build_candidates(&index.packages, &installed, &self.arch);

        let mut parsed: Vec<(String, ReqSet, bool)> = Vec::new();
        for s in specs {
            let (name, req, explicit) = Self::parse_spec(s)?;
            if index.find(&name, &self.arch).is_none() && !installed.is_installed(&name) {
                return Err(PkgError::UnknownPackage(name));
            }
            if upgrade_only && !installed.is_installed(&name) {
                return Err(PkgError::NotInstalled(name));
            }
            parsed.push((name, req, explicit));
        }

        // Determine which packages may change and their requirements.
        // Requested targets and the dependency closure that may need to move
        // together are unpinned; everything else stays at its installed version.
        let mut targets: BTreeMap<String, ReqSet> = BTreeMap::new();
        if upgrade_all {
            for name in installed.packages.keys() {
                targets.insert(name.clone(), ReqSet::any());
            }
        } else {
            for (name, req, explicit) in &parsed {
                if upgrade_only || *explicit || !installed.is_installed(name) {
                    targets.insert(name.clone(), req.clone());
                } else {
                    // `install foo` when foo is already installed keeps it pinned.
                    let installed_version = installed.get(name).map(|p| p.version.clone()).unwrap_or_default();
                    targets.insert(name.clone(), ReqSet::exact(name, &installed_version));
                }
            }
        }

        let mut unpin: BTreeSet<String> = BTreeSet::new();
        if upgrade_all {
            unpin.extend(installed.packages.keys().cloned());
        } else {
            let roots: Vec<String> = parsed
                .iter()
                .filter(|(name, _, explicit)| upgrade_only || *explicit || !installed.is_installed(name))
                .map(|(name, _, _)| name.clone())
                .collect();
            unpin.extend(self.names_in_closure(index, &installed, &roots));
            // Keep plain installs of already-installed packages pinned.
            for (name, _, explicit) in &parsed {
                if !upgrade_only && !*explicit && installed.is_installed(name) {
                    unpin.remove(name);
                }
            }
        }

        let mut requirements: Vec<(String, ReqSet)> = Vec::new();
        for (name, pkg) in &installed.packages {
            if let Some(req) = targets.get(name) {
                requirements.push((name.clone(), req.clone()));
            } else if unpin.contains(name) {
                requirements.push((name.clone(), ReqSet::any()));
            } else {
                requirements.push((name.clone(), ReqSet::exact(name, &pkg.version)));
            }
        }
        for (name, req) in &targets {
            if !installed.is_installed(name) {
                requirements.push((name.clone(), req.clone()));
            }
        }

        let selected = resolve::resolve_requirements(candidates, requirements)?;
        let mut actions: Vec<PlanAction> = Vec::new();
        for meta in &selected {
            match installed.get(&meta.name) {
                None => actions.push(PlanAction { kind: ActionKind::Install, package: meta.clone(), old: None }),
                Some(old) => {
                    if old.version != meta.version || old.revision != meta.revision {
                        // Never silently downgrade during upgrade_all; the solver
                        // includes installed candidates and picks the highest, so
                        // this only occurs for explicit version requests.
                        actions.push(PlanAction { kind: ActionKind::Upgrade, package: meta.clone(), old: Some(old.clone()) });
                    }
                }
            }
        }
        let ordered_metas = order_install(&selected);
        let mut ordered = Vec::new();
        for meta in ordered_metas {
            if let Some(pos) = actions.iter().position(|a| a.package.name == meta.name && a.package.version == meta.version && a.package.revision == meta.revision) {
                ordered.push(actions.remove(pos));
            }
        }
        let download_bytes = ordered.iter().map(|a| a.package.download_size).sum();
        Ok(InstallPlan { actions: ordered, download_bytes })
    }

    fn archive_cache_path(&self, meta: &PackageMeta) -> PathBuf {
        self.paths.packages_cache().join(format!(
            "{}-{}-{}-{}.tar.zst",
            meta.name, meta.version, meta.revision, meta.arch
        ))
    }

    fn fetch_archive(&self, meta: &PackageMeta, progress: &mut dyn FnMut(Progress)) -> Result<(PathBuf, u64), PkgError> {
        let dest = self.archive_cache_path(meta);
        if dest.exists() {
            if let Ok(actual) = archive::sha256_file(&dest) {
                if actual.eq_ignore_ascii_case(&meta.sha256) {
                    progress(Progress::Downloading {
                        package: meta.name.clone(),
                        done: meta.download_size,
                        total: meta.download_size,
                    });
                    return Ok((dest, 0));
                }
            }
            let _ = fs::remove_file(&dest);
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        progress(Progress::Downloading {
            package: meta.name.clone(),
            done: 0,
            total: meta.download_size,
        });
        let tmp = dest.with_extension(format!("part.{}", std::process::id()));
        let total = if let Some(path) = meta.url.strip_prefix("file://") {
            let src = Path::new(path);
            let meta_len = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
            if meta_len > MAX_ARCHIVE_BYTES {
                return Err(PkgError::Message(format!("{}: архив слишком большой", meta.name)));
            }
            fs::copy(src, &tmp)?;
            meta_len
        } else if meta.url.starts_with("https://") {
            download_to_file(&meta.url, &tmp, meta.download_size, &meta.name, progress)?
        } else {
            return Err(PkgError::Message(format!("неподдерживаемый URL пакета {}", meta.url)));
        };
        progress(Progress::Verifying { package: meta.name.clone() });
        let actual = archive::sha256_file(&tmp)?;
        if !actual.eq_ignore_ascii_case(&meta.sha256) {
            let _ = fs::remove_file(&tmp);
            return Err(PkgError::Archive(ArchiveError::ChecksumMismatch {
                expected: meta.sha256.clone(),
                actual,
            }));
        }
        fs::rename(&tmp, &dest)?;
        Ok((dest, total))
    }

    /// Download, verify, stage and transactionally apply an install plan.
    pub fn execute_install(
        &self,
        plan: &InstallPlan,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallReport, PkgError> {
        if plan.actions.is_empty() {
            progress(Progress::Done("всё уже актуально".into()));
            return Ok(InstallReport::default());
        }
        self.recover()?;
        self.paths.ensure_base_dirs()?;
        let installed = self.installed()?;
        let txn_dir = self.paths.txn_dir();
        // Fresh staging root.
        let _ = fs::remove_dir_all(&txn_dir);
        fs::create_dir_all(&txn_dir)?;

        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut staged: Vec<StagedPackage> = Vec::new();
        let mut report = InstallReport::default();
        let result: Result<(), PkgError> = (|| {
            for (idx, action) in plan.actions.iter().enumerate() {
                let meta = &action.package;
                progress(Progress::Message(format!(
                    "{} {} ({}/{})",
                    match action.kind { ActionKind::Install => "установка", ActionKind::Upgrade => "обновление" },
                    meta.full_name(),
                    idx + 1,
                    plan.actions.len()
                )));
                let (archive_path, downloaded) = match self.fetch_archive(meta, progress) {
                    Ok(v) => v,
                    Err(e) => return Err(e),
                };
                report.bytes_downloaded += downloaded;
                progress(Progress::Extracting { package: meta.name.clone() });
                let stage_dir = txn_dir.join("stage").join(format!("{}-{}", meta.name, idx));
                let _ = fs::remove_dir_all(&stage_dir);
                let extracted = archive::extract_file(&archive_path, &stage_dir)?;
                let old = installed.get(&meta.name).cloned();
                staged.push(StagedPackage::from_meta(meta, stage_dir, extracted.files.clone(), old, now));
                progress(Progress::Applying { package: meta.name.clone() });
            }

            // Build the new database.
            let mut new_db = installed.clone();
            for pkg in &staged {
                new_db.packages.insert(pkg.meta.name.clone(), pkg.record.clone());
            }
            // apply_install recovers first, which would delete our staging!  The
            // journal is not active yet; instead remove the staging marker by
            // calling the low-level apply directly (it begins with recover, so
            // make sure there is no stale journal before staging, which we did).
            txn::apply_install(&self.paths, &staged, &new_db)?;
            for pkg in &staged {
                match pkg.upgrade_from {
                    Some(_) => report.upgraded.push(pkg.meta.name.clone()),
                    None => report.installed.push(pkg.meta.name.clone()),
                }
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                let summary = if report.installed.is_empty() && report.upgraded.is_empty() {
                    "нечего делать".to_string()
                } else {
                    format!(
                        "установлено пакетов: {}, обновлено: {}",
                        report.installed.len(),
                        report.upgraded.len()
                    )
                };
                progress(Progress::Done(summary));
                Ok(report)
            }
            Err(err) => {
                // No active journal yet (or rollback already happened inside
                // txn); clean up staged archives.
                if txn::active_transaction(&self.paths).is_none() {
                    let _ = fs::remove_dir_all(&txn_dir);
                }
                Err(err)
            }
        }
    }

    /// Plan an explicit install or upgrade.  Used by both CLI and GUI.
    pub fn install(
        &self,
        specs: &[String],
        upgrade: bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallReport, PkgError> {
        let index = self.load_index(true)?;
        progress(Progress::IndexFetched { packages: index.packages.len() });
        progress(Progress::Resolving);
        let plan = self.plan_install(&index, specs, upgrade && specs.is_empty(), upgrade)?;
        self.execute_install(&plan, progress)
    }

    pub fn upgrade_all(
        &self,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<InstallReport, PkgError> {
        self.install(&[], true, progress)
    }

    /// Plan removal in dependency-safe order (dependents before dependencies).
    pub fn plan_remove(&self, names: &[String], force: bool) -> Result<Vec<InstalledPackage>, PkgError> {
        self.recover()?;
        let installed = self.installed()?;
        let mut removal: BTreeSet<String> = BTreeSet::new();
        for name in names {
            if !installed.is_installed(name) {
                return Err(PkgError::NotInstalled(name.clone()));
            }
            removal.insert(name.clone());
        }
        if !force {
            for name in &removal {
                let blockers: Vec<String> = installed
                    .reverse_dependencies(name)
                    .into_iter()
                    .filter(|p| !removal.contains(&p.name))
                    .map(|p| p.name.clone())
                    .collect();
                if !blockers.is_empty() {
                    return Err(PkgError::Dependents {
                        package: name.clone(),
                        dependents: blockers.join(", "),
                    });
                }
            }
        }
        // Order: dependents first.  A package is emitted after every package
        // in the removal set that depends on it.
        let mut ordered: Vec<InstalledPackage> = Vec::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        fn visit(
            name: &str,
            installed: &InstalledDb,
            removal: &BTreeSet<String>,
            visited: &mut BTreeSet<String>,
            ordered: &mut Vec<InstalledPackage>,
        ) {
            if !visited.insert(name.to_string()) {
                return;
            }
            let mut dependents: Vec<String> = installed
                .reverse_dependencies(name)
                .into_iter()
                .filter(|p| removal.contains(&p.name))
                .map(|p| p.name.clone())
                .collect();
            dependents.sort();
            for dep in dependents {
                visit(&dep, installed, removal, visited, ordered);
            }
            if let Some(pkg) = installed.get(name) {
                ordered.push(pkg.clone());
            }
        }
        for name in &removal {
            visit(name, &installed, &removal, &mut visited, &mut ordered);
        }
        Ok(ordered)
    }

    pub fn execute_remove(
        &self,
        removed: &[InstalledPackage],
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), PkgError> {
        if removed.is_empty() {
            return Ok(());
        }
        self.recover()?;
        let installed = self.installed()?;
        let mut new_db = installed.clone();
        for pkg in removed {
            if !new_db.packages.contains_key(&pkg.name) {
                return Err(PkgError::NotInstalled(pkg.name.clone()));
            }
            progress(Progress::Applying { package: pkg.name.clone() });
            new_db.packages.remove(&pkg.name);
        }
        txn::apply_remove(&self.paths, removed, &new_db)?;
        progress(Progress::Done(format!("удалено пакетов: {}", removed.len())));
        Ok(())
    }

    pub fn remove(
        &self,
        names: &[String],
        force: bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<String>, PkgError> {
        let removed = self.plan_remove(names, force)?;
        let names: Vec<String> = removed.iter().map(|p| p.name.clone()).collect();
        self.execute_remove(&removed, progress)?;
        Ok(names)
    }

    /// Check which installed packages have newer versions in the index.
    pub fn upgradable(
        &self,
        index: &IndexPayload,
    ) -> Result<Vec<(InstalledPackage, PackageMeta)>, PkgError> {
        let installed = self.installed()?;
        let mut out = Vec::new();
        for pkg in installed.packages.values() {
            if let Some(meta) = index.find(&pkg.name, &self.arch) {
                let newer = VersionKey::parse(&meta.version) > VersionKey::parse(&pkg.version)
                    || (VersionKey::parse(&meta.version) == VersionKey::parse(&pkg.version)
                        && meta.revision > pkg.revision);
                if newer {
                    out.push((pkg.clone(), meta.clone()));
                }
            }
        }
        Ok(out)
    }

    /// Search the index by name or description.
    pub fn search<'a>(&self, index: &'a IndexPayload, query: &str) -> Vec<&'a PackageMeta> {
        let q = query.trim().to_ascii_lowercase();
        let mut hits: Vec<&PackageMeta> = index
            .for_arch(&self.arch)
            .into_iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.description.to_ascii_lowercase().contains(&q)
            })
            .collect();
        hits.sort_by(|a, b| a.name.cmp(&b.name));
        hits
    }
}

const NETWORK_RETRIES: usize = 6;

fn network_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(12))
        .timeout_read(std::time::Duration::from_secs(45))
        .user_agent(concat!("autark/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn network_retry_delay(attempt: usize) {
    let millis = (500u64 << attempt.min(3)).min(3_000);
    std::thread::sleep(std::time::Duration::from_millis(millis));
}

/// Retry transport failures and transient HTTP statuses; a clean 4xx answer
/// (for example 404 for a removed asset) will not change on the next attempt.
fn is_retryable_network_error(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Status(code, _) => {
            *code == 408 || *code == 425 || *code == 429 || *code >= 500
        }
        ureq::Error::Transport(_) => true,
    }
}

/// Read a URL (`https://` via ureq, `file://` from disk) with a size cap.
/// Transient TLS/connection failures are retried because mobile networks and
/// GitHub's release-asset CDN occasionally reset long downloads.
pub fn fetch_url(url: &str, max_bytes: u64) -> Result<Vec<u8>, PkgError> {
    if let Some(path) = url.strip_prefix("file://") {
        let meta = fs::metadata(path).map_err(|e| PkgError::Network(format!("{path}: {e}")))?;
        if meta.len() > max_bytes {
            return Err(PkgError::Network(format!("{path}: превышен лимит размера")));
        }
        return fs::read(path).map_err(PkgError::Io);
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(PkgError::Network(format!("неподдерживаемый URL {url}")));
    }
    let mut last: Option<PkgError> = None;
    for attempt in 0..NETWORK_RETRIES {
        let response = match network_agent().get(url).call() {
            Ok(response) => response,
            Err(err) => {
                let retryable = is_retryable_network_error(&err);
                last = Some(PkgError::Network(format!("{url}: {err}")));
                if retryable && attempt + 1 < NETWORK_RETRIES {
                    network_retry_delay(attempt);
                    continue;
                }
                break;
            }
        };
        let mut reader = response.into_reader().take(max_bytes + 1);
        let mut bytes = Vec::new();
        match reader.read_to_end(&mut bytes) {
            Ok(_) => {
                if bytes.len() as u64 > max_bytes {
                    return Err(PkgError::Network(format!("{url}: превышен лимит размера")));
                }
                return Ok(bytes);
            }
            Err(err) => {
                last = Some(PkgError::Network(format!("{url}: {err}")));
                if attempt + 1 < NETWORK_RETRIES {
                    network_retry_delay(attempt);
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| PkgError::Network(format!("{url}: не удалось загрузить"))))
}

fn download_to_file(
    url: &str,
    dest: &Path,
    expected_total: u64,
    package: &str,
    progress: &mut dyn FnMut(Progress),
) -> Result<u64, PkgError> {
    let mut last: Option<PkgError> = None;
    for attempt in 0..NETWORK_RETRIES {
        match download_to_file_once(url, dest, expected_total, package, progress) {
            Ok(done) => return Ok(done),
            Err((err, retryable)) => {
                let _ = fs::remove_file(dest);
                last = Some(err);
                if retryable && attempt + 1 < NETWORK_RETRIES {
                    progress(Progress::Message(format!(
                        "повтор загрузки {package} (попытка {})",
                        attempt + 2
                    )));
                    network_retry_delay(attempt);
                } else {
                    break;
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| PkgError::Network(format!("{url}: не удалось скачать архив"))))
}

fn download_to_file_once(
    url: &str,
    dest: &Path,
    expected_total: u64,
    package: &str,
    progress: &mut dyn FnMut(Progress),
) -> Result<u64, (PkgError, bool)> {
    let agent = network_agent();
    let response = agent.get(url).call().map_err(|e| {
        let retryable = is_retryable_network_error(&e);
        (PkgError::Network(format!("{url}: {e}")), retryable)
    })?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(expected_total);
    if total > MAX_ARCHIVE_BYTES {
        return Err((
            PkgError::Message(format!("{package}: архив слишком большой ({total} байт)")),
            false,
        ));
    }
    let mut reader = response.into_reader();
    let mut file = fs::File::create(dest).map_err(|e| (PkgError::Io(e), false))?;
    let mut buf = vec![0u8; 32 * 1024];
    let mut done: u64 = 0;
    let mut last_report: u64 = 0;
    let step = (total / 20).max(64 * 1024);
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            (
                PkgError::Network(format!("{url}: {e}")),
                true,
            )
        })?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > MAX_ARCHIVE_BYTES {
            let _ = fs::remove_file(dest);
            return Err((
                PkgError::Message(format!("{package}: архив превышает лимит размера")),
                false,
            ));
        }
        file.write_all(&buf[..n]).map_err(|e| (PkgError::Io(e), false))?;
        if done - last_report >= step || done == total {
            last_report = done;
            progress(Progress::Downloading {
                package: package.to_string(),
                done,
                total: total.max(done),
            });
        }
    }
    file.sync_all().map_err(|e| (PkgError::Io(e), false))?;
    progress(Progress::Downloading {
        package: package.to_string(),
        done,
        total: total.max(done),
    });
    Ok(done)
}

/// Format bytes for display.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::IndexFile;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use ed25519_dalek::SigningKey;
    use rand_core::OsRng;

    struct TestRepo {
        root: PathBuf,
        paths: AutarkPaths,
        manager: PkgManager,
        key: SigningKey,
        packages: Vec<PackageMeta>,
    }

    fn make_pkg(name: &str, version: &str, deps: &[&str], files: &[(&str, &str)], release_dir: &Path) -> PackageMeta {
        let src = release_dir.join(format!("src-{name}-{version}"));
        let _ = fs::remove_dir_all(&src);
        fs::create_dir_all(&src).unwrap();
        for (rel, content) in files {
            let p = src.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, content).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let archive_path = release_dir.join(format!("{name}-{version}-1-aarch64.tar.zst"));
        let packed = archive::pack_dir(&src, &archive_path).unwrap();
        fs::remove_dir_all(&src).unwrap();
        PackageMeta {
            name: name.into(),
            version: version.into(),
            revision: 1,
            description: format!("{name} test package"),
            license: "MIT".into(),
            homepage: None,
            recipe: None,
            arch: "aarch64".into(),
            deps: deps.iter().map(|d| DepReq::parse(d).unwrap()).collect(),
            conflicts: vec![],
            provides: vec![],
            size: packed.size,
            download_size: packed.download_size,
            sha256: packed.sha256,
            url: format!("file://{}", archive_path.display()),
        }
    }

    impl TestRepo {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("autark-pkg-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let paths = AutarkPaths::new(root.join("files/usr"), root.join("files/home"));
            paths.ensure_base_dirs().unwrap();
            let key = SigningKey::generate(&mut OsRng);
            let mut trust = TrustStore::empty();
            trust.add_public_key("test-key", &B64.encode(key.verifying_key().to_bytes())).unwrap();
            let mgr = PkgManager::with_index(paths.clone(), "aarch64", format!("file://{}", root.join("index.json").display()))
                .with_trust(trust);
            Self { root, paths, manager: mgr, key, packages: Vec::new() }
        }

        fn release_dir(&self) -> PathBuf {
            let d = self.root.join("releases");
            fs::create_dir_all(&d).unwrap();
            d
        }

        fn set_packages(&mut self, packages: Vec<PackageMeta>) {
            self.packages = packages;
            self.write_index();
        }

        fn write_index(&self) {
            let payload = IndexPayload::new("autark-test", "stable", "2026-12-15T00:00:00Z", self.packages.clone());
            let file = IndexFile::sign(payload, "test-key", &self.key).unwrap();
            fs::write(self.root.join("index.json"), file.to_json_pretty().unwrap()).unwrap();
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn end_to_end_install_upgrade_remove_with_fallback() {
        let mut repo = TestRepo::new("e2e");
        let rel = repo.release_dir();
        let shell = make_pkg("shell", "1.0", &["libc>=1.0"], &[("bin/sh", "#!fake\nv1\n")], &rel);
        let libc = make_pkg("libc", "1.0", &[], &[("lib/libc.so", "lib1")], &rel);
        repo.set_packages(vec![shell.clone(), libc.clone()]);

        let (index, events) = {
            let mut events = Vec::new();
            let mut cb = |p: Progress| events.push(p);
            let index = repo.manager.refresh_index().unwrap();
            let plan = repo.manager.plan_install(&index, &["shell".to_string()], false, false).unwrap();
            assert_eq!(plan.actions.len(), 2);
            // Dependencies are installed before dependents.
            assert_eq!(plan.actions[0].package.name, "libc");
            assert_eq!(plan.actions[1].package.name, "shell");
            let report = repo.manager.execute_install(&plan, &mut cb).unwrap();
            assert_eq!(report.installed, vec!["libc", "shell"]);
            (index, events)
        };
        let _ = index;
        assert!(events.iter().any(|e| matches!(e, Progress::Downloading { .. })));
        assert!(events.iter().any(|e| matches!(e, Progress::Applying { package } if package == "shell")));
        assert_eq!(fs::read_to_string(repo.paths.prefix.join("bin/sh")).unwrap(), "#!fake\nv1\n");
        assert_eq!(fs::read_to_string(repo.paths.prefix.join("lib/libc.so")).unwrap(), "lib1");
        let db = repo.manager.installed().unwrap();
        assert!(db.is_installed("shell") && db.is_installed("libc"));

        // Installing again is a no-op.
        let index = repo.manager.cached_index().unwrap();
        let plan = repo.manager.plan_install(&index, &["shell".to_string()], false, false).unwrap();
        assert!(plan.is_empty(), "plan should be empty, got {:?}", plan.actions);

        // Publish upgrades: shell 2.0 needs libc>=2.0.
        let libc2 = make_pkg("libc", "2.0", &[], &[("lib/libc.so", "lib2")], &rel);
        let shell2 = make_pkg("shell", "2.0", &["libc>=2.0"], &[("bin/sh", "#!fake\nv2\n")], &rel);
        repo.set_packages(vec![shell2.clone(), libc2.clone(), shell.clone(), libc.clone()]);
        repo.manager.refresh_index().unwrap();
        let index = repo.manager.cached_index().unwrap();
        // Upgrading just shell must also upgrade its dependency libc (closure unpinned).
        let plan = repo.manager.plan_install(&index, &["shell".to_string()], false, true).unwrap();
        let names: Vec<_> = plan.actions.iter().map(|a| a.package.name.clone()).collect();
        assert_eq!(names, vec!["libc", "shell"]);
        assert!(plan.actions.iter().all(|a| a.kind == ActionKind::Upgrade));
        let mut cb = |_| {};
        repo.manager.execute_install(&plan, &mut cb).unwrap();
        assert_eq!(fs::read_to_string(repo.paths.prefix.join("bin/sh")).unwrap(), "#!fake\nv2\n");

        // Reverse-dependency protection on remove.
        let err = repo.manager.plan_remove(&["libc".to_string()], false).unwrap_err();
        assert!(matches!(err, PkgError::Dependents { package, dependents } if package == "libc" && dependents.contains("shell")));
        // Removing both orders dependents first.
        let removed = repo.manager.plan_remove(&["libc".to_string(), "shell".to_string()], false).unwrap();
        assert_eq!(removed.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["shell", "libc"]);
        repo.manager.execute_remove(&removed, &mut cb).unwrap();
        assert!(!repo.paths.prefix.join("bin/sh").exists());
        assert!(!repo.paths.prefix.join("lib/libc.so").exists());
        assert!(repo.manager.installed().unwrap().packages.is_empty());
    }

    #[test]
    fn rejects_tampered_archive_and_keeps_previous_state() {
        let mut repo = TestRepo::new("tamper");
        let rel = repo.release_dir();
        let good = make_pkg("tool", "1.0", &[], &[("bin/tool", "good")], &rel);
        repo.set_packages(vec![good.clone()]);
        let index = repo.manager.refresh_index().unwrap();
        let mut cb = |_| {};
        let plan = repo.manager.plan_install(&index, &["tool".to_string()], false, false).unwrap();
        repo.manager.execute_install(&plan, &mut cb).unwrap();

        let mut bad = make_pkg("tool", "2.0", &[], &[("bin/tool", "bad")], &rel);
        bad.sha256 = "f".repeat(64);
        repo.set_packages(vec![bad, good.clone()]);
        let index = repo.manager.refresh_index().unwrap();
        let plan = repo.manager.plan_install(&index, &["tool@2.0".to_string()], false, false).unwrap();
        let err = repo.manager.execute_install(&plan, &mut cb).unwrap_err();
        assert!(matches!(err, PkgError::Archive(ArchiveError::ChecksumMismatch { .. })));
        assert_eq!(fs::read_to_string(repo.paths.prefix.join("bin/tool")).unwrap(), "good");
        assert_eq!(repo.manager.installed().unwrap().get("tool").unwrap().version, "1.0");
        assert!(repo.manager.installed().unwrap().get("tool").is_some());
    }

    #[test]
    fn untrusted_index_is_rejected_and_cache_fallback_works() {
        let mut repo = TestRepo::new("trust");
        let rel = repo.release_dir();
        let pkg = make_pkg("x", "1.0", &[], &[("bin/x", "x")], &rel);
        repo.set_packages(vec![pkg]);
        repo.manager.refresh_index().unwrap();
        // Default trust store does not know the test key.
        let paths = repo.paths.clone();
        let bad_mgr = PkgManager::with_index(
            paths,
            "aarch64",
            format!("file://{}", repo.root.join("index.json").display()),
        );
        let err = bad_mgr.refresh_index().unwrap_err();
        assert!(matches!(err, PkgError::Index(IndexError::UnknownKey(_))));
        // Cache fallback: break the index URL, online load falls back to verified cache.
        let mgr = PkgManager::with_index(repo.paths.clone(), "aarch64", "file:///nonexistent/index.json")
            .with_trust(repo.manager.trust.clone());
        let payload = mgr.load_index(true).unwrap();
        assert_eq!(payload.packages.len(), 1);
        assert!(mgr.load_index(false).is_err());
    }

    #[test]
    fn parse_specs() {
        assert_eq!(PkgManager::parse_spec("bash").unwrap().0, "bash");
        let (name, req, explicit) = PkgManager::parse_spec("bash@5.2.37").unwrap();
        assert_eq!(name, "bash");
        assert!(explicit);
        assert!(req.matches("5.2.37"));
        let (name, req, explicit) = PkgManager::parse_spec("bash>=5.0").unwrap();
        assert_eq!(name, "bash");
        assert!(explicit && req.matches("5.2.0"));
        assert!(PkgManager::parse_spec("").is_err());
        assert!(PkgManager::parse_spec("bad name").is_err());
    }

    #[test]
    fn retries_transient_http_connection_reset() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            // First connection is closed before sending any HTTP response.
            let (mut first, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = first.read(&mut req);
            drop(first);
            // Second connection gets the real answer.
            let (mut second, _) = listener.accept().unwrap();
            let _ = second.read(&mut req);
            let body = b"index-bytes";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            second.write_all(response.as_bytes()).unwrap();
            second.write_all(body).unwrap();
        });
        let url = format!("http://{addr}/index.json");
        let bytes = fetch_url(&url, 1024).unwrap();
        assert_eq!(bytes, b"index-bytes");
        server.join().unwrap();
    }

    #[test]
    fn human_bytes_formats() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(2048), "2.0 KiB");
        assert_eq!(human_bytes(5 * 1024 * 1024), "5.0 MiB");
    }

    // Keep unused helper warning-free in tests.
}
