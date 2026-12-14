//! Autark package manager core.
//!
//! The same library powers the `autark` CLI and the GUI Packages tool:
//! signed GitHub-hosted index, resolvo dependency resolution, verified
//! `.tar.zst` packages and crash-safe transactions.

pub mod archive;
pub mod client;
pub mod db;
pub mod index;
pub mod resolve;
pub mod txn;
pub mod version;

pub use client::{
    ActionKind, InstallPlan, InstallReport, PkgError, PkgManager, PlanAction, Progress,
    human_bytes,
};
pub use db::{InstalledDb, InstalledPackage};
pub use index::{
    BUILTIN_KEY_ID, BUILTIN_PUBLIC_KEY, IndexError, IndexFile, IndexPayload, PackageMeta,
    TrustStore,
};
pub use resolve::{ResolveError, order_install, resolve_requirements};
pub use version::{DepOp, DepReq, ReqSet, VersionKey};
