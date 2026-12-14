//! Autark's own process and PTY runtime.
//!
//! No shell wrapper or external helper is involved: PTYs are opened with the
//! Unix pty API, children are forked directly and connected with `setsid` +
//! `TIOCSCTTY`, and on Android they are started through `/system/bin/linker64`
//! when the executable lives in app-private storage (required for targetSdk 29+
//! W^X/SELinux policy).

pub mod env;
pub mod exec;
pub mod pty;

pub use env::{ShellEnv, build_shell_env};
pub use exec::{LaunchPlan, ExecTarget, plan_launch, read_file_header, inspect_header, rewrite_prefix_path};
pub use pty::{ChildExit, CommandSpec, SessionEvent, SessionHandle, spawn_channel, spawn_session};
