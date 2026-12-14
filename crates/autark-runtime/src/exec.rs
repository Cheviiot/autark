//! Execution planning for Android targetSdk 29+ and host Linux.
//!
//! On Android 10+ SELinux denies `execve()` of files in app-private storage for
//! apps targeting SDK 29 or newer.  The bionic dynamic linker can still load
//! PIE executables as programs: `linker64 <absolute path> [args...]` maps the
//! ELF from app data without an `execute_no_trans` transition.  This module
//! computes that launch plan, including shebang resolution, and is shared by
//! the PTY spawner.  `autark-exec` implements the same rules for child
//! processes that call `execve()` themselves.

use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub const LINKER_PATH: &str = "/system/bin/linker64";
pub const HEADER_LEN: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    /// The file passed to `execve` (the system linker or the target itself).
    pub exec_path: PathBuf,
    /// Final argv (including argv[0]).
    pub argv: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecTarget {
    /// ELF executable, or an unknown file passed through to the kernel.
    Elf,
    /// Script with a `#!` interpreter.
    Script,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptHeader {
    pub interpreter: String,
    pub arg: Option<String>,
}

pub fn read_file_header(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; HEADER_LEN];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

pub fn is_elf(header: &[u8]) -> bool {
    header.len() >= 4 && &header[..4] == b"\x7fELF"
}

pub fn is_script(header: &[u8]) -> bool {
    header.len() >= 2 && &header[..2] == b"#!"
}

/// Inspect a file header without needing the target to be executable first.
pub fn inspect_header(header: &[u8]) -> ExecTarget {
    if is_script(header) {
        ExecTarget::Script
    } else {
        ExecTarget::Elf
    }
}

/// Parse a `#!` line.  Returns `None` for malformed/empty shebangs.
pub fn parse_shebang(header: &[u8]) -> Option<ScriptHeader> {
    if !is_script(header) {
        return None;
    }
    let line_end = header.iter().position(|&b| b == b'\n').unwrap_or(header.len());
    let line = &header[2..line_end];
    // Strip a trailing CR (CRLF scripts) and whitespace.
    let line = std::str::from_utf8(line).ok()?.trim_end_matches(['\r', ' ', '\t']);
    let line = line.trim_start_matches([' ', '\t']);
    if line.is_empty() {
        return None;
    }
    let mut split = line.splitn(2, |c: char| c == ' ' || c == '\t');
    let interpreter = split.next()?.trim();
    if interpreter.is_empty() {
        return None;
    }
    let arg = split
        .next()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    Some(ScriptHeader {
        interpreter: interpreter.to_string(),
        arg,
    })
}

/// Normalise a path lexically, removing `.` and resolving `..` where possible.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

/// Rewrite traditional `/bin`, `/usr/bin`, `/usr/lib`, `/etc` paths into the
/// Autark prefix so system-looking shebangs and environment paths find the
/// Autark userland.  System Android paths (`/system`, `/vendor`, ...) are left
/// untouched.
pub fn rewrite_prefix_path(path: &Path, prefix: &Path) -> PathBuf {
    let normalized = normalize_path(path);
    if normalized.starts_with(prefix) {
        return normalized;
    }
    let s = normalized.to_string_lossy();
    if s == "/bin" || s == "/usr/bin" || s == "/usr/local/bin" {
        return prefix.join("bin");
    }
    if s == "/usr/lib" || s == "/lib" {
        return prefix.join("lib");
    }
    if s == "/usr/share" {
        return prefix.join("share");
    }
    if s == "/etc" {
        return prefix.join("etc");
    }
    let mappings: [(&str, &str); 8] = [
        ("/usr/local/bin/", "bin"),
        ("/usr/bin/", "bin"),
        ("/bin/", "bin"),
        ("/usr/lib/", "lib"),
        ("/lib/", "lib"),
        ("/usr/share/", "share"),
        ("/etc/", "etc"),
        ("", ""),
    ];
    for (from, to) in mappings {
        if to.is_empty() {
            break;
        }
        if let Some(rest) = s.strip_prefix(from) {
            return prefix.join(to).join(rest);
        }
    }
    normalized
}

/// Resolve `program` using `PATH` from `env` if it has no slash.
pub fn resolve_program(program: &str, env: &std::collections::BTreeMap<String, String>) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(PathBuf::from(program));
    }
    let path = env.get("PATH")?;
    for dir in path.split(':').filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join(program);
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn under_app_data(path: &Path, prefix: &Path) -> bool {
    // app data paths are writable by the app and non-executable under SELinux.
    // Treat anything under the parent of the prefix (files/) as app data, plus
    // the prefix itself.
    if path.starts_with(prefix) {
        return true;
    }
    if let Some(files_dir) = prefix.parent() {
        // Only use this heuristic when prefix lives under /data.
        if prefix.starts_with("/data") && path.starts_with(files_dir) {
            return true;
        }
    }
    false
}

/// Build the launch plan.
///
/// * `linker_exec` selects the Android linker64 workaround.
/// * `prefix` is used for shebang path rewriting when `rewrite_shebang` is set
///   (typically whenever the executable lives in app data).
pub fn plan_launch(
    program: &Path,
    args: &[String],
    env: &std::collections::BTreeMap<String, String>,
    prefix: &Path,
    linker_exec: bool,
) -> std::io::Result<LaunchPlan> {
    let program = normalize_path(program);
    let metadata = std::fs::metadata(&program)?;
    if metadata.is_dir() {
        return Err(std::io::Error::from_raw_os_error(libc::EACCES));
    }
    // Check execute permission up front for a useful error.
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(std::io::Error::from_raw_os_error(libc::EACCES));
        }
    }

    let original_argv0 = args
        .first()
        .cloned()
        .unwrap_or_else(|| program.to_string_lossy().into_owned());
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();

    let is_app_data = under_app_data(&program, prefix);
    let need_shebang = linker_exec && is_app_data;
    let header = if need_shebang {
        read_file_header(&program)?
    } else {
        Vec::new()
    };

    let mut target = program.clone();
    let mut final_args: Vec<String> = vec![original_argv0];
    final_args.extend(rest.iter().cloned());

    if need_shebang && is_script(&header) {
        let Some(shebang) = parse_shebang(&header) else {
            return Err(std::io::Error::from_raw_os_error(libc::ENOEXEC));
        };
        let mut interp = rewrite_prefix_path(Path::new(&shebang.interpreter), prefix);
        // `#!/usr/bin/env foo`: run env from the Autark prefix; it resolves foo
        // through PATH (and child execs are intercepted).
        if shebang.interpreter == "/usr/bin/env" || shebang.interpreter == "/bin/env" {
            interp = prefix.join("bin/env");
        }
        // The kernel passes the interpreter's literal shebang path as argv[0].
        let mut script_args: Vec<String> = vec![shebang.interpreter.clone()];
        if let Some(arg) = &shebang.arg {
            script_args.push(arg.clone());
        }
        script_args.push(program.to_string_lossy().into_owned());
        script_args.extend(rest.iter().cloned());
        target = interp;
        final_args = script_args;
    }

    let target_is_app_data = under_app_data(&target, prefix);
    let use_linker = linker_exec && target_is_app_data;
    if !use_linker {
        return Ok(LaunchPlan { exec_path: target, argv: final_args });
    }

    // linker64 <program> args...; the loaded program observes argv[0] as the
    // absolute program path, which is what bionic does in this mode.
    let target_str = target.to_string_lossy().into_owned();
    let mut argv = vec![LINKER_PATH.to_string(), target_str];
    if final_args.len() > 1 {
        argv.extend(final_args.into_iter().skip(1));
    }
    // If the target is a script we must pass the interpreter's argv[0] as
    // the program name?  bionic sets argv[0] to the loaded ELF path; scripts
    // already include the script path in argv[1..], so the interpreter sees
    // bash <script> <args>, which is correct.
    let _ = env;
    Ok(LaunchPlan { exec_path: PathBuf::from(LINKER_PATH), argv })
}

/// Convert strings to NUL-terminated CStrings for `execve`.
pub fn to_cstrings(items: &[String]) -> std::io::Result<Vec<CString>> {
    items
        .iter()
        .map(|s| {
            CString::new(s.as_bytes()).map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "string contains NUL")
            })
        })
        .collect()
}

pub fn path_cstring(path: &Path) -> std::io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn parses_shebang_variants() {
        let h = b"#!/usr/bin/env bash\necho hi\n";
        let s = parse_shebang(h).unwrap();
        assert_eq!(s.interpreter, "/usr/bin/env");
        assert_eq!(s.arg.as_deref(), Some("bash"));
        let s = parse_shebang(b"#! /bin/sh -e \r\n").unwrap();
        assert_eq!(s.interpreter, "/bin/sh");
        assert_eq!(s.arg.as_deref(), Some("-e"));
        assert!(parse_shebang(b"#!\n").is_none());
        assert!(parse_shebang(b"plain").is_none());
    }

    #[test]
    fn rewrites_prefix_paths_only_for_unix_dirs() {
        let prefix = Path::new("/data/data/io.github.cheviiot.autark/files/usr");
        assert_eq!(rewrite_prefix_path(Path::new("/bin/sh"), prefix), prefix.join("bin/sh"));
        assert_eq!(rewrite_prefix_path(Path::new("/usr/bin/env"), prefix), prefix.join("bin/env"));
        assert_eq!(rewrite_prefix_path(Path::new("/usr/lib/libc.so"), prefix), prefix.join("lib/libc.so"));
        assert_eq!(rewrite_prefix_path(Path::new("/etc/profile"), prefix), prefix.join("etc/profile"));
        assert_eq!(
            rewrite_prefix_path(Path::new("/system/bin/sh"), prefix),
            Path::new("/system/bin/sh")
        );
        assert_eq!(
            rewrite_prefix_path(Path::new("/data/data/x/usr/bin/bash"), prefix),
            Path::new("/data/data/x/usr/bin/bash")
        );
        assert_eq!(
            rewrite_prefix_path(Path::new("/data/data/io.github.cheviiot.autark/files/usr/bin/bash"), prefix),
            prefix.join("bin/bash")
        );
    }

    #[test]
    fn planner_uses_linker_for_app_data_pie_and_scripts() {
        let root = std::env::temp_dir().join(format!("autark-plan-test-{}", std::process::id()));
        let prefix = root.join("files/usr");
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let elf = bin.join("tool");
        std::fs::write(&elf, b"\x7fELFrest").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = BTreeMap::new();
        let args = vec!["tool".to_string(), "--flag".into()];
        let plan = plan_launch(&elf, &args, &env, &prefix, true).unwrap();
        assert_eq!(plan.exec_path, Path::new(LINKER_PATH));
        assert_eq!(
            plan.argv,
            vec![LINKER_PATH.to_string(), elf.to_string_lossy().into_owned(), "--flag".into()]
        );

        let script = bin.join("script");
        std::fs::write(&script, b"#!/usr/bin/env bash\necho ok\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plan = plan_launch(&script, &["script".into(), "a".into()], &env, &prefix, true).unwrap();
        assert_eq!(plan.exec_path, Path::new(LINKER_PATH));
        assert_eq!(
            plan.argv,
            vec![
                LINKER_PATH.to_string(),
                prefix.join("bin/env").to_string_lossy().into_owned(),
                "bash".to_string(),
                script.to_string_lossy().into_owned(),
                "a".to_string(),
            ]
        );

        // Without linker mode the path is passed through directly.
        let plan = plan_launch(&elf, &args, &env, &prefix, false).unwrap();
        assert_eq!(plan.exec_path, elf);

        // Hiding the exec bit produces EACCES rather than a confusing linker error.
        std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = plan_launch(&elf, &args, &env, &prefix, true).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EACCES));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
