//! Dependency resolution using resolvo (CDCL SAT solver).

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use resolvo::utils::{Pool, VersionSet};
use resolvo::{
    Candidates, ConditionalRequirement, Condition, ConditionId, Dependencies, DependencyProvider,
    HintDependenciesAvailable, Interner, KnownDependencies, NameId, Problem, SolvableId, Solver,
    SolverCache, StringId, VersionSetId, VersionSetUnionId,
};

use crate::db::InstalledDb;
use crate::index::PackageMeta;
use crate::version::{DepReq, ReqSet, SolvableData, VersionKey};

const NO_DEPS: &[DepReq] = &[];

struct ResolverProvider {
    pool: Pool<ReqSet>,
    packages: Vec<PackageMeta>,
    name_ids: HashMap<String, NameId>,
    candidates: HashMap<NameId, Vec<SolvableId>>,
}

impl ResolverProvider {
    fn new(available: Vec<PackageMeta>) -> Self {
        let pool: Pool<ReqSet> = Pool::new();
        let packages = available;
        let mut name_ids: HashMap<String, NameId> = HashMap::new();
        let mut candidates: HashMap<NameId, Vec<SolvableId>> = HashMap::new();
        for (idx, meta) in packages.iter().enumerate() {
            let name_id = *name_ids
                .entry(meta.name.clone())
                .or_insert_with(|| pool.intern_package_name(meta.name.clone()));
            let data = SolvableData {
                meta_idx: idx,
                raw_version: meta.version.clone(),
                display: format!("{}-{}-{}", meta.name, meta.version, meta.revision),
            };
            let solvable = pool.intern_solvable(name_id, data);
            candidates.entry(name_id).or_default().push(solvable);
        }
        Self { pool, packages, name_ids, candidates }
    }

    fn name_id(&self, name: &str) -> NameId {
        if let Some(id) = self.name_ids.get(name) {
            *id
        } else {
            // Unknown names still need an interned NameId; they simply have no
            // candidates, which lets resolvo report the missing dependency.
            self.pool.intern_package_name(name.to_string())
        }
    }

    fn intern_req(&self, name: &str, req: ReqSet) -> VersionSetId {
        let name_id = self.name_id(name);
        self.pool.intern_version_set(name_id, req)
    }

    fn meta_of(&self, solvable: SolvableId) -> &PackageMeta {
        let record = &self.pool.resolve_solvable(solvable).record;
        &self.packages[record.meta_idx]
    }
}

impl Interner for ResolverProvider {
    type NameId = NameId;
    type SolvableId = SolvableId;

    fn display_solvable(&self, solvable: SolvableId) -> impl fmt::Display + '_ {
        self.pool.resolve_solvable(solvable).record.display.clone()
    }

    fn display_merged_solvables<'a>(
        &'a self,
        solvables: &'a [SolvableId],
    ) -> impl fmt::Display + 'a {
        fmt::from_fn(move |f| {
            for (i, id) in solvables.iter().enumerate() {
                if i > 0 {
                    f.write_str(" | ")?;
                }
                write!(f, "{}", self.display_solvable(*id))?;
            }
            Ok(())
        })
    }

    fn display_name(&self, name: NameId) -> impl fmt::Display + '_ {
        self.pool.resolve_package_name(name).clone()
    }

    fn display_version_set(&self, version_set: VersionSetId) -> impl fmt::Display + '_ {
        self.pool.resolve_version_set(version_set).to_string()
    }

    fn display_string(&self, string_id: StringId) -> impl fmt::Display + '_ {
        self.pool.resolve_string(string_id).to_owned()
    }

    fn version_set_name(&self, version_set: VersionSetId) -> NameId {
        self.pool.resolve_version_set_package_name(version_set)
    }

    fn solvable_name(&self, solvable: SolvableId) -> NameId {
        self.pool.resolve_solvable(solvable).name
    }

    fn version_sets_in_union(
        &self,
        version_set_union: VersionSetUnionId,
    ) -> impl Iterator<Item = VersionSetId> {
        self.pool.resolve_version_set_union(version_set_union)
    }

    fn resolve_condition(&self, condition: ConditionId) -> Condition {
        self.pool.resolve_condition(condition).clone()
    }
}

impl DependencyProvider for ResolverProvider {
    async fn filter_candidates(
        &self,
        candidates: &[SolvableId],
        version_set: VersionSetId,
        inverse: bool,
    ) -> Vec<SolvableId> {
        let req = self.pool.resolve_version_set(version_set);
        candidates
            .iter()
            .copied()
            .filter(|&id| {
                let record = &self.pool.resolve_solvable(id).record;
                let matched = req.matches(&record.raw_version);
                if inverse { !matched } else { matched }
            })
            .collect()
    }

    async fn get_candidates(&self, name: NameId) -> Option<Candidates<SolvableId>> {
        let list = self.candidates.get(&name)?;
        Some(Candidates {
            candidates: list.clone(),
            favored: None,
            locked: None,
            hint_dependencies_available: HintDependenciesAvailable::All,
            excluded: Vec::new(),
            allow_multiple: false,
        })
    }

    async fn sort_candidates(&self, _solver: &SolverCache<Self>, solvables: &mut [SolvableId]) {
        solvables.sort_by(|&a, &b| {
            let pa = self.meta_of(a);
            let pb = self.meta_of(b);
            let va = VersionKey::parse(&pa.version);
            let vb = VersionKey::parse(&pb.version);
            vb.cmp(&va)
                .then_with(|| pb.revision.cmp(&pa.revision))
                .then_with(|| pa.version.cmp(&pb.version))
        });
    }

    async fn get_dependencies(&self, solvable: SolvableId) -> Dependencies {
        let meta = self.meta_of(solvable);
        let deps = if meta.deps.is_empty() {
            NO_DEPS
        } else {
            meta.deps.as_slice()
        };
        let requirements = deps
            .iter()
            .map(|dep| {
                let vs = self.intern_req(&dep.name, ReqSet::single(dep.clone()));
                ConditionalRequirement {
                    condition: None,
                    requirement: resolvo::Requirement::Single(vs),
                }
            })
            .collect();
        let constrains = meta
            .conflicts
            .iter()
            .map(|c| self.intern_req(&c.name, ReqSet::single(c.clone()).complement()))
            .collect();
        Dependencies::Known(KnownDependencies { requirements, constrains })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error("неизвестный пакет {0:?}")]
    UnknownPackage(String),
    #[error("не удалось разрешить зависимости:\n{0}")]
    Unsolvable(String),
}

/// Candidate packages for the solver: all index packages for the target
/// architecture plus every installed package (so pinned installed versions are
/// available even if the repository has moved on).
pub fn build_candidates(available: &[PackageMeta], installed: &InstalledDb, arch: &str) -> Vec<PackageMeta> {
    let mut out: Vec<PackageMeta> = available
        .iter()
        .filter(|p| p.matches_arch(arch))
        .cloned()
        .collect();
    let has_exact = |out: &[PackageMeta], name: &str, version: &str, revision: u32| {
        out.iter()
            .any(|p| p.name == name && p.version == version && p.revision == revision)
    };
    for pkg in installed.packages.values() {
        if !has_exact(&out, &pkg.name, &pkg.version, pkg.revision) {
            let arch_ok = pkg.arch == "any" || pkg.arch.is_empty() || pkg.arch == arch;
            if !arch_ok {
                continue;
            }
            out.push(PackageMeta {
                name: pkg.name.clone(),
                version: pkg.version.clone(),
                revision: pkg.revision,
                description: pkg.description.clone(),
                license: pkg.license.clone(),
                homepage: None,
                recipe: None,
                arch: if pkg.arch.is_empty() { arch.to_string() } else { pkg.arch.clone() },
                deps: pkg.deps.clone(),
                conflicts: pkg.conflicts.clone(),
                provides: vec![],
                size: 0,
                download_size: 0,
                sha256: "0".repeat(64),
                url: "file:///installed".into(),
            });
        }
    }
    out
}

/// Resolve requirements with resolvo.  Requirements are `(package name, req)`.
/// Returns the selected package candidates.
pub fn resolve_requirements(
    candidates: Vec<PackageMeta>,
    requirements: Vec<(String, ReqSet)>,
) -> Result<Vec<PackageMeta>, ResolveError> {
    let provider = ResolverProvider::new(candidates);
    for (name, _) in &requirements {
        let name_id = provider.name_id(name);
        if !provider.candidates.contains_key(&name_id) {
            return Err(ResolveError::UnknownPackage(name.clone()));
        }
    }
    let mut cond_reqs: Vec<ConditionalRequirement> = Vec::with_capacity(requirements.len());
    for (name, req) in &requirements {
        let vs = provider.intern_req(name, req.clone());
        cond_reqs.push(ConditionalRequirement { condition: None, requirement: resolvo::Requirement::Single(vs) });
    }
    let problem = Problem::new().requirements(cond_reqs);
    let mut solver = Solver::new(provider);
    match solver.solve(problem) {
        Ok(solution) => {
            let mut out = Vec::with_capacity(solution.len());
            for id in solution {
                out.push(solver.provider().meta_of(id).clone());
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(out)
        }
        Err(resolvo::UnsolvableOrCancelled::Unsolvable(conflict)) => {
            Err(ResolveError::Unsolvable(conflict.display_user_friendly(&solver).to_string()))
        }
        Err(_) => Err(ResolveError::Unsolvable("разрешение отменено".into())),
    }
}

/// Order packages so that dependencies appear before their dependents.
pub fn order_install(selected: &[PackageMeta]) -> Vec<PackageMeta> {
    let by_name: HashMap<&str, &PackageMeta> = selected.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut sorted: Vec<&PackageMeta> = selected.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut visited: HashMap<&str, u8> = HashMap::new();
    let mut out: Vec<PackageMeta> = Vec::new();
    fn visit<'a>(
        pkg: &'a PackageMeta,
        by_name: &HashMap<&str, &'a PackageMeta>,
        visited: &mut HashMap<&'a str, u8>,
        out: &mut Vec<PackageMeta>,
    ) {
        match visited.get(pkg.name.as_str()).copied().unwrap_or(0) {
            2 => return,
            1 => return, // dependency cycle: break it deterministically
            _ => {}
        }
        visited.insert(pkg.name.as_str(), 1);
        let mut deps: Vec<&str> = pkg.deps.iter().map(|d| d.name.as_str()).collect();
        deps.sort();
        deps.dedup();
        for dep in deps {
            if let Some(dep_pkg) = by_name.get(dep) {
                visit(dep_pkg, by_name, visited, out);
            }
        }
        visited.insert(pkg.name.as_str(), 2);
        out.push((*pkg).clone());
    }
    for pkg in sorted {
        visit(pkg, &by_name, &mut visited, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::DepReq;

    fn meta(name: &str, version: &str, deps: &[&str], conflicts: &[&str]) -> PackageMeta {
        PackageMeta {
            name: name.into(),
            version: version.into(),
            revision: 1,
            description: name.into(),
            license: "MIT".into(),
            homepage: None,
            recipe: None,
            arch: "aarch64".into(),
            deps: deps.iter().map(|d| DepReq::parse(d).unwrap()).collect(),
            conflicts: conflicts.iter().map(|d| DepReq::parse(d).unwrap()).collect(),
            provides: vec![],
            size: 1,
            download_size: 1,
            sha256: "a".repeat(64),
            url: "https://example.invalid/x".into(),
        }
    }

    #[test]
    fn resolves_transitive_dependencies_highest_versions() {
        let candidates = vec![
            meta("app", "1.0", &["lib>=2.0", "bash"], &[]),
            meta("lib", "1.0", &[], &[]),
            meta("lib", "2.1", &[], &[]),
            meta("bash", "5.2", &["lib>=1.0"], &[]),
        ];
        let selected = resolve_requirements(
            candidates,
            vec![("app".into(), ReqSet::any())],
        )
        .unwrap();
        let names: Vec<_> = selected.iter().map(|p| format!("{} {}", p.name, p.version)).collect();
        assert_eq!(names, vec!["app 1.0", "bash 5.2", "lib 2.1"]);
        let ordered = order_install(&selected);
        let ordered_names: Vec<_> = ordered.iter().map(|p| p.name.as_str()).collect();
        assert!(ordered_names.iter().position(|n| *n == "lib").unwrap() < ordered_names.iter().position(|n| *n == "bash").unwrap());
        assert!(ordered_names.iter().position(|n| *n == "bash").unwrap() < ordered_names.iter().position(|n| *n == "app").unwrap());
    }

    #[test]
    fn reports_conflicts_and_unknown_packages() {
        let candidates = vec![
            meta("app", "1.0", &["lib>=2.0"], &[]),
            meta("lib", "1.5", &[], &[]),
        ];
        let err = resolve_requirements(candidates.clone(), vec![("app".into(), ReqSet::any())]).unwrap_err();
        match err {
            ResolveError::Unsolvable(msg) => assert!(msg.contains("lib"), "msg={msg}"),
            other => panic!("unexpected {other:?}"),
        }
        let err = resolve_requirements(candidates, vec![("nope".into(), ReqSet::any())]).unwrap_err();
        assert!(matches!(err, ResolveError::UnknownPackage(n) if n == "nope"));
    }

    #[test]
    fn honours_pins_conflicts_and_upgrades() {
        let candidates = vec![
            meta("app", "1.0", &["lib>=1.0"], &[]),
            meta("app", "2.0", &["lib>=2.0"], &[]),
            meta("lib", "1.5", &[], &[]),
            meta("lib", "2.0", &[], &["legacy"]),
            meta("legacy", "1.0", &[], &[]),
        ];
        // Pin lib=1.5 so app 2.0 cannot be selected.
        let selected = resolve_requirements(
            candidates.clone(),
            vec![
                ("app".into(), ReqSet::any()),
                ("lib".into(), ReqSet::exact("lib", "1.5")),
            ],
        )
        .unwrap();
        let app = selected.iter().find(|p| p.name == "app").unwrap();
        assert_eq!(app.version, "1.0");
        // Conflict: lib 2.0 conflicts with legacy; solver should downgrade lib if legacy is required.
        let selected = resolve_requirements(
            candidates.clone(),
            vec![
                ("app".into(), ReqSet::any()),
                ("legacy".into(), ReqSet::any()),
            ],
        )
        .unwrap();
        assert_eq!(selected.iter().find(|p| p.name == "app").unwrap().version, "1.0");
        assert_eq!(selected.iter().find(|p| p.name == "lib").unwrap().version, "1.5");
        // Upgrade both: app 2.0 + lib 2.0, no legacy.
        let selected = resolve_requirements(
            candidates,
            vec![("app".into(), ReqSet::any()), ("lib".into(), ReqSet::any())],
        )
        .unwrap();
        assert_eq!(selected.iter().find(|p| p.name == "app").unwrap().version, "2.0");
        assert_eq!(selected.iter().find(|p| p.name == "lib").unwrap().version, "2.0");
    }

    #[test]
    fn installed_candidates_are_available_for_pins() {
        let mut installed = InstalledDb::default();
        installed.packages.insert(
            "tool".into(),
            crate::db::InstalledPackage {
                name: "tool".into(),
                version: "1.0".into(),
                revision: 1,
                arch: "aarch64".into(),
                description: String::new(),
                license: String::new(),
                deps: vec![],
                conflicts: vec![],
                files: vec![],
                installed_at: 0,
            },
        );
        let cands = build_candidates(&[meta("tool", "2.0", &[], &[])], &installed, "aarch64");
        let selected = resolve_requirements(
            cands,
            vec![("tool".into(), ReqSet::exact("tool", "1.0"))],
        )
        .unwrap();
        assert_eq!(selected[0].version, "1.0");
    }
}
