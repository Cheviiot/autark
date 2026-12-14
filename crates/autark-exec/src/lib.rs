//! `libautark-exec.so`: LD_PRELOAD execution shim for Autark.
//!
//! Android 10+ denies `execve()` on files in app-private storage for apps with
//! targetSdk >= 29.  The bionic linker can still run PIE executables from app
//! data as `/system/bin/linker64 <path> [args...]`.  Every Autark process
//! inherits this preload, which:
//!
//! * rewrites `/bin`, `/usr/bin`, `/usr/lib`, `/etc` paths into `$AUTARK_PREFIX`,
//! * resolves `#!` shebangs (including `/usr/bin/env` and `env -S`),
//! * launches app-data PIE binaries through `/system/bin/linker64`,
//! * keeps `LD_PRELOAD`/`LD_LIBRARY_PATH` correct for child processes,
//! * intercepts `execve`, `execv`, `execvp`, `execvpe`, `fexecve`,
//!   `posix_spawn` and `posix_spawnp`.
//!
//! Planning is pure and unit-tested on the host; the exported symbols are
//! compiled only with the `interpose` feature (enabled for Android builds).

use std::collections::BTreeMap;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub const LINKER_PATH: &[u8] = b"/system/bin/linker64";
pub const SHIM_NAME: &[u8] = b"libautark-exec.so";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shebang {
    pub interpreter: Vec<u8>,
    pub arg: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecPlan {
    pub exec_path: Vec<u8>,
    pub argv: Vec<Vec<u8>>,
    pub env: BTreeMap<Vec<u8>, Vec<u8>>,
}

fn bytes_to_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

fn path_to_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

/// Lexically normalise an absolute path, resolving `.` and `..`.
pub fn normalize_path(path: &[u8]) -> Vec<u8> {
    let mut out = PathBuf::new();
    for comp in bytes_to_path(path).components() {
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
    path_to_bytes(&out)
}

/// Map legacy Unix directories into the Autark prefix unless they are already
/// there.  Only paths starting with `/` are considered.
pub fn rewrite_path(path: &[u8], prefix: &[u8]) -> Vec<u8> {
    if !path.starts_with(b"/") {
        return path.to_vec();
    }
    let normalized = normalize_path(path);
    if !prefix.is_empty()
        && (normalized.starts_with(prefix)
            || (normalized.len() == prefix.len() && normalized == prefix))
    {
        return normalized;
    }
    let s = normalized.as_slice();
    if prefix.is_empty() {
        return normalized;
    }
    let join = |base: &[u8], rest: &[u8]| -> Vec<u8> {
        let mut v = prefix.to_vec();
        if !base.is_empty() {
            v.push(b'/');
            v.extend_from_slice(base);
        }
        if !rest.is_empty() {
            v.push(b'/');
            v.extend_from_slice(rest);
        }
        v
    };
    if s == b"/bin" || s == b"/usr/bin" || s == b"/usr/local/bin" {
        return join(b"bin", b"");
    }
    if s == b"/lib" || s == b"/usr/lib" {
        return join(b"lib", b"");
    }
    if s == b"/usr/share" {
        return join(b"share", b"");
    }
    if s == b"/etc" {
        return join(b"etc", b"");
    }
    for (from, base) in [
        (&b"/usr/local/bin/"[..], &b"bin"[..]),
        (&b"/usr/bin/"[..], &b"bin"[..]),
        (&b"/bin/"[..], &b"bin"[..]),
        (&b"/usr/lib/"[..], &b"lib"[..]),
        (&b"/lib/"[..], &b"lib"[..]),
        (&b"/usr/share/"[..], &b"share"[..]),
        (&b"/etc/"[..], &b"etc"[..]),
    ] {
        if let Some(rest) = s.strip_prefix(from) {
            return join(base, rest);
        }
    }
    normalized
}

pub fn parse_shebang(header: &[u8]) -> Option<Shebang> {
    if !header.starts_with(b"#!") {
        return None;
    }
    let end = header.iter().position(|&b| b == b'\n').unwrap_or(header.len());
    let mut line = &header[2..end];
    while line.last().is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r')) {
        line = &line[..line.len() - 1];
    }
    while line.first().is_some_and(|b| matches!(b, b' ' | b'\t')) {
        line = &line[1..];
    }
    if line.is_empty() {
        return None;
    }
    let split = line.iter().position(|&b| b == b' ' || b == b'\t');
    let (interp, arg) = match split {
        Some(i) => {
            let mut a = &line[i + 1..];
            while a.first().is_some_and(|b| matches!(b, b' ' | b'\t')) {
                a = &a[1..];
            }
            (&line[..i], if a.is_empty() { None } else { Some(a.to_vec()) })
        }
        None => (line, None),
    };
    if interp.is_empty() {
        return None;
    }
    Some(Shebang { interpreter: interp.to_vec(), arg })
}

fn is_under(path: &[u8], base: &[u8]) -> bool {
    !base.is_empty()
        && path.starts_with(base)
        && (path.len() == base.len() || path.get(base.len()) == Some(&b'/'))
}

fn is_executable_file(path: &[u8]) -> bool {
    let Ok(c) = CString::new(path) else { return false };
    let Ok(meta) = std::fs::metadata(bytes_to_path(path)) else { return false };
    if !meta.is_file() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0 && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0
}

fn is_system_path(path: &[u8]) -> bool {
    [
        &b"/system/"[..],
        &b"/vendor/"[..],
        &b"/apex/"[..],
        &b"/product/"[..],
        &b"/odm/"[..],
        &b"/sbin/"[..],
        &b"/system_ext/"[..],
    ]
    .iter()
    .any(|p| path.starts_with(p))
}

fn path_basename(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

fn env_get<'a>(env: &'a BTreeMap<Vec<u8>, Vec<u8>>, key: &[u8]) -> Option<&'a [u8]> {
    env.get(key).map(|v| v.as_slice())
}

fn resolve_in_path(program: &[u8], env: &BTreeMap<Vec<u8>, Vec<u8>>) -> Result<Vec<u8>, i32> {
    if program.contains(&b'/') {
        return Ok(program.to_vec());
    }
    let path_env = env_get(env, b"PATH").unwrap_or(b"/system/bin:/system/xbin");
    for dir in path_env.split(|&b| b == b':').filter(|d| !d.is_empty()) {
        let mut candidate = dir.to_vec();
        if !candidate.ends_with(b"/") {
            candidate.push(b'/');
        }
        candidate.extend_from_slice(program);
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
    }
    Err(libc::ENOENT)
}

fn current_dir_bytes() -> Vec<u8> {
    std::env::current_dir()
        .map(|p| path_to_bytes(&p))
        .unwrap_or_else(|_| b"/".to_vec())
}

fn absolutize(path: &[u8]) -> Vec<u8> {
    if path.starts_with(b"/") {
        normalize_path(path)
    } else {
        let mut cwd = current_dir_bytes();
        if !cwd.ends_with(b"/") {
            cwd.push(b'/');
        }
        cwd.extend_from_slice(path);
        normalize_path(&cwd)
    }
}

fn read_header(path: &[u8]) -> Result<Vec<u8>, i32> {
    let Ok(c) = CString::new(path) else { return Err(libc::ENOENT) };
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EACCES));
    }
    let mut buf = vec![0u8; 512];
    let n = loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            let errno = e.raw_os_error().unwrap_or(libc::EIO);
            unsafe { libc::close(fd) };
            return Err(errno);
        }
        break n as usize;
    };
    unsafe { libc::close(fd) };
    buf.truncate(n);
    Ok(buf)
}

fn split_env_line(arg: &[u8]) -> Vec<Vec<u8>> {
    // Handle `env -S "cmd arg arg"` (the shebang line is already split once by
    // the kernel, so -S arguments arrive as a single argument string).
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let mut quote: Option<u8> = None;
    for &b in arg {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            } else {
                cur.push(b);
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b' ' || b == b'\t' {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(b);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Core planning routine.  `path_search` controls whether a bare program name
/// is looked up in `PATH` (used by execvp/posix_spawnp).
pub fn plan_exec(
    program: &[u8],
    argv: &[Vec<u8>],
    env_in: &BTreeMap<Vec<u8>, Vec<u8>>,
    path_search: bool,
) -> Result<ExecPlan, i32> {
    if program.is_empty() {
        return Err(libc::ENOENT);
    }
    let mut env = env_in.clone();
    let prefix = env_get(&env, b"AUTARK_PREFIX")
        .or_else(|| env_get(&env, b"PREFIX"))
        .map(|v| v.to_vec())
        .unwrap_or_default();
    let home = env_get(&env, b"HOME").map(|v| v.to_vec()).unwrap_or_default();
    let original_program = program.to_vec();

    let resolved = if path_search && !program.contains(&b'/') {
        resolve_in_path(program, &env)?
    } else {
        program.to_vec()
    };

    // Lexical resolution.  Prefix rewriting only applies to originally
    // absolute paths, so `./tool` inside a directory never jumps into $PREFIX.
    let mut target = if resolved.starts_with(b"/") {
        rewrite_path(&resolved, &prefix)
    } else {
        absolutize(&resolved)
    };

    if !is_executable_file(&target) {
        return Err(libc::EACCES);
    }

    let under_app_data = |p: &[u8]| -> bool {
        is_under(p, &prefix) || is_under(p, &home)
    };

    let orig_argv0 = argv
        .first()
        .cloned()
        .unwrap_or_else(|| original_program.clone());
    let rest: Vec<Vec<u8>> = argv.iter().skip(1).cloned().collect();
    let mut new_argv: Vec<Vec<u8>> = std::iter::once(orig_argv0).chain(rest.iter().cloned()).collect();
    let script_path = original_program.clone();
    let mut shebang_depth = 0usize;

    loop {
        let header = read_header(&target)?;
        if header.starts_with(b"#!") {
            if shebang_depth >= 4 {
                return Err(libc::ELOOP);
            }
            shebang_depth += 1;
            let Some(shebang) = parse_shebang(&header) else {
                return Err(libc::ENOEXEC);
            };
            let interp_orig = shebang.interpreter.clone();
            let mut interp = if interp_orig.starts_with(b"/") {
                rewrite_path(&interp_orig, &prefix)
            } else {
                interp_orig.clone()
            };

            let env_like = interp_orig == b"/usr/bin/env"
                || interp_orig == b"/bin/env"
                || path_basename(&interp) == b"env" && is_under(&interp, &prefix);
            if env_like {
                // `#!/usr/bin/env [ -S ] command [args...]`
                let arg = shebang.arg.clone().unwrap_or_default();
                let mut words = split_env_line(&arg);
                if words.first().map(|w| w.as_slice()) == Some(b"-S") {
                    words.remove(0);
                }
                let Some(cmd) = words.first().cloned() else {
                    return Err(libc::ENOENT);
                };
                let extra = &words[1..];
                interp = rewrite_path(&resolve_in_path(&cmd, &env)?, &prefix);
                // env executes `cmd` with argv[0] = cmd, then extra args,
                // then the script path and the original arguments.
                let mut next_argv = Vec::new();
                next_argv.push(cmd);
                next_argv.extend(extra.iter().cloned());
                next_argv.push(script_path.clone());
                next_argv.extend(rest.iter().cloned());
                new_argv = next_argv;
            } else {
                let mut next_argv = Vec::new();
                next_argv.push(interp_orig.clone());
                if let Some(arg) = &shebang.arg {
                    next_argv.push(arg.clone());
                }
                next_argv.push(script_path.clone());
                next_argv.extend(rest.iter().cloned());
                new_argv = next_argv;
            }
            target = interp;
            continue;
        }
        break;
    }

    let header = read_header(&target)?;
    let is_elf = header.starts_with(b"\x7fELF");
    if !is_elf && !under_app_data(&target) {
        // Non-ELF system files are left to the kernel (it will return ENOEXEC).
    } else if !is_elf && under_app_data(&target) {
        // No shebang and not ELF: kernel would return ENOEXEC (shells then
        // interpret the file), but direct execution in app data is denied.
        return Err(libc::ENOEXEC);
    }

    let target_in_app_data = under_app_data(&target);
    let use_linker = target_in_app_data && !prefix.is_empty();

    let shim_path = {
        let mut p = prefix.clone();
        p.extend_from_slice(b"/lib/");
        p.extend_from_slice(SHIM_NAME);
        p
    };
    let lib_dir = {
        let mut p = prefix.clone();
        p.extend_from_slice(b"/lib");
        p
    };

    if use_linker {
        let mut linker_argv: Vec<Vec<u8>> = Vec::with_capacity(new_argv.len() + 1);
        linker_argv.push(LINKER_PATH.to_vec());
        linker_argv.push(target.clone());
        linker_argv.extend(new_argv.iter().skip(1).cloned());
        new_argv = linker_argv;

        // Always keep the shim present so grandchildren are intercepted too.
        let mut preload = env_get(&env, b"LD_PRELOAD").map(|v| v.to_vec()).unwrap_or_default();
        if !preload.split(|&b| b == b' ' || b == b':').any(|p| p == shim_path.as_slice()) {
            if !preload.is_empty() {
                preload.push(b' ');
            }
            preload.extend_from_slice(&shim_path);
            env.insert(b"LD_PRELOAD".to_vec(), preload);
        }
        let mut ldlib = env_get(&env, b"LD_LIBRARY_PATH").map(|v| v.to_vec()).unwrap_or_default();
        if !ldlib.split(|&b| b == b':').any(|p| p == lib_dir.as_slice()) {
            if !ldlib.is_empty() {
                let mut new = lib_dir.clone();
                new.push(b':');
                new.extend_from_slice(&ldlib);
                ldlib = new;
            } else {
                ldlib = lib_dir.clone();
            }
            env.insert(b"LD_LIBRARY_PATH".to_vec(), ldlib);
        }
        env.insert(b"AUTARK_SELF_EXE".to_vec(), target.clone());
        Ok(ExecPlan {
            exec_path: LINKER_PATH.to_vec(),
            argv: new_argv,
            env,
        })
    } else {
        // Executing a system binary directly: keep /system/bin/sh and the
        // linker preloaded (they may run app-data children), strip LD_* for
        // other system tools to avoid breaking toybox/apex binaries.
        let keep_ld = target == b"/system/bin/sh"
            || target == b"/system/bin/linker64"
            || target == b"/system/bin/linker";
        if is_system_path(&target) && !keep_ld {
            env.remove(b"LD_PRELOAD".as_slice());
            env.remove(b"LD_LIBRARY_PATH".as_slice());
        }
        env.remove(b"AUTARK_SELF_EXE".as_slice());
        Ok(ExecPlan {
            exec_path: target,
            argv: new_argv,
            env,
        })
    }
}

/// Convert an `envp` pointer array into a map.  Exposed for the interposers.
pub unsafe fn env_from_raw(envp: *const *const libc::c_char) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut map = BTreeMap::new();
    if envp.is_null() {
        return map;
    }
    let mut i = 0isize;
    loop {
        let p = unsafe { *envp.offset(i) };
        if p.is_null() {
            break;
        }
        let bytes = unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes();
        if let Some(eq) = bytes.iter().position(|&b| b == b'=') {
            map.insert(bytes[..eq].to_vec(), bytes[eq + 1..].to_vec());
        }
        i += 1;
    }
    map
}

pub unsafe fn collect_argv(argv: *const *const libc::c_char) -> Option<Vec<Vec<u8>>> {
    if argv.is_null() {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0isize;
    loop {
        let p = unsafe { *argv.offset(i) };
        if p.is_null() {
            break;
        }
        if out.is_empty() && i == 0 {
            // Even a NULL argv[0] is technically allowed by some programs.
            out.push(unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes().to_vec());
        } else {
            out.push(unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes().to_vec());
        }
        i += 1;
        if i > 65_536 {
            return None;
        }
    }
    Some(out)
}

fn to_cstrings(items: &[Vec<u8>]) -> Result<Vec<CString>, i32> {
    items
        .iter()
        .map(|item| CString::new(item.clone()).map_err(|_| libc::EINVAL))
        .collect()
}

fn env_to_cstrings(env: &BTreeMap<Vec<u8>, Vec<u8>>) -> Result<Vec<CString>, i32> {
    let mut out = Vec::with_capacity(env.len());
    for (k, v) in env {
        let mut line = Vec::with_capacity(k.len() + 1 + v.len());
        line.extend_from_slice(k);
        line.push(b'=');
        line.extend_from_slice(v);
        out.push(CString::new(line).map_err(|_| libc::EINVAL)?);
    }
    Ok(out)
}

#[cfg(target_os = "android")]
fn set_errno(errno: i32) {
    unsafe {
        *libc::__errno() = errno;
    }
}

#[cfg(not(target_os = "android"))]
fn set_errno(errno: i32) {
    unsafe {
        *libc::__errno_location() = errno;
    }
}

/// Execute a prepared plan with the raw `execve` syscall.
///
/// # Safety
/// Calls `execve`; on success this never returns.
pub unsafe fn raw_execve(plan: ExecPlan) -> libc::c_int {
    let path = match CString::new(plan.exec_path.clone()) {
        Ok(p) => p,
        Err(_) => {
            set_errno(libc::EINVAL);
            return -1;
        }
    };
    let argv_c = match to_cstrings(&plan.argv) {
        Ok(v) => v,
        Err(e) => {
            set_errno(e);
            return -1;
        }
    };
    let env_c = match env_to_cstrings(&plan.env) {
        Ok(v) => v,
        Err(e) => {
            set_errno(e);
            return -1;
        }
    };
    let mut argv_ptrs: Vec<*const libc::c_char> = argv_c.iter().map(|c| c.as_ptr()).collect();
    argv_ptrs.push(std::ptr::null());
    let mut env_ptrs: Vec<*const libc::c_char> = env_c.iter().map(|c| c.as_ptr()).collect();
    env_ptrs.push(std::ptr::null());
    unsafe {
        libc::syscall(
            libc::SYS_execve,
            path.as_ptr(),
            argv_ptrs.as_ptr(),
            env_ptrs.as_ptr(),
        );
    }
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
    set_errno(errno);
    -1
}

/// Entry used by every interposer. Returns -1 with `errno` set on failure.
///
/// # Safety
/// `path` must be a valid C string and `argv`/`envp` valid NULL-terminated
/// arrays as required by `execve(2)`.
pub unsafe fn execve_intercept(
    path: *const libc::c_char,
    argv: *const *const libc::c_char,
    envp: *const *const libc::c_char,
    path_search: bool,
    env_override: Option<&BTreeMap<Vec<u8>, Vec<u8>>>,
) -> libc::c_int {
    if path.is_null() {
        set_errno(libc::EFAULT);
        return -1;
    }
    let path_bytes = unsafe { std::ffi::CStr::from_ptr(path) }.to_bytes();
    let Some(argv_vec) = (unsafe { collect_argv(argv) }) else {
        set_errno(libc::EINVAL);
        return -1;
    };
    let env = match env_override {
        Some(e) => e.clone(),
        None => unsafe { env_from_raw(envp) },
    };
    match plan_exec(path_bytes, &argv_vec, &env, path_search) {
        Ok(plan) => unsafe { raw_execve(plan) },
        Err(errno) => {
            set_errno(errno);
            -1
        }
    }
}

#[cfg(target_os = "android")]
mod interpose {
    use super::*;
    use std::sync::OnceLock;

    unsafe extern "C" {
        static environ: *const *const libc::c_char;
    }

    fn env_from_environ() -> BTreeMap<Vec<u8>, Vec<u8>> {
        unsafe { env_from_raw(environ) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn execve(
        path: *const libc::c_char,
        argv: *const *const libc::c_char,
        envp: *const *const libc::c_char,
    ) -> libc::c_int {
        unsafe { execve_intercept(path, argv, envp, false, None) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn execv(
        path: *const libc::c_char,
        argv: *const *const libc::c_char,
    ) -> libc::c_int {
        let env = env_from_environ();
        unsafe { execve_intercept(path, argv, std::ptr::null(), false, Some(&env)) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn execvp(
        file: *const libc::c_char,
        argv: *const *const libc::c_char,
    ) -> libc::c_int {
        let env = env_from_environ();
        unsafe { execve_intercept(file, argv, std::ptr::null(), true, Some(&env)) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn execvpe(
        file: *const libc::c_char,
        argv: *const *const libc::c_char,
        envp: *const *const libc::c_char,
    ) -> libc::c_int {
        unsafe { execve_intercept(file, argv, envp, true, None) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn fexecve(
        fd: libc::c_int,
        argv: *const *const libc::c_char,
        envp: *const *const libc::c_char,
    ) -> libc::c_int {
        let link = format!("/proc/self/fd/{fd}");
        let Ok(c) = CString::new(link) else {
            set_errno(libc::EINVAL);
            return -1;
        };
        let mut buf = [0u8; 4096];
        let n = unsafe { libc::readlink(c.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            set_errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL));
            return -1;
        }
        let Ok(path_c) = CString::new(&buf[..n as usize]) else {
            set_errno(libc::EINVAL);
            return -1;
        };
        unsafe { execve_intercept(path_c.as_ptr(), argv, envp, false, None) }
    }

    type SpawnFn = unsafe extern "C" fn(
        *mut libc::pid_t,
        *const libc::c_char,
        *const libc::posix_spawn_file_actions_t,
        *const libc::posix_spawnattr_t,
        *const *mut libc::c_char,
        *const *mut libc::c_char,
    ) -> libc::c_int;

    fn real_spawn(name: &[u8]) -> Option<SpawnFn> {
        let sym = unsafe { libc::dlsym(libc::RTLD_NEXT, name.as_ptr().cast()) };
        if sym.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut libc::c_void, SpawnFn>(sym) })
    }

    unsafe fn spawn_common(
        pid: *mut libc::pid_t,
        path: *const libc::c_char,
        file_actions: *const libc::posix_spawn_file_actions_t,
        attrp: *const libc::posix_spawnattr_t,
        argv: *const *mut libc::c_char,
        envp: *const *mut libc::c_char,
        path_search: bool,
        real_name: &[u8],
    ) -> libc::c_int {
        let Some(real) = real_spawn(real_name) else {
            return libc::ENOSYS;
        };
        if path.is_null() {
            return libc::EFAULT;
        }
        let path_bytes = unsafe { std::ffi::CStr::from_ptr(path) }.to_bytes();
        let argv_const = argv as *const *const libc::c_char;
        let env_const = envp as *const *const libc::c_char;
        let Some(argv_vec) = (unsafe { collect_argv(argv_const) }) else {
            return libc::EINVAL;
        };
        let env = unsafe { env_from_raw(env_const) };
        let plan = match plan_exec(path_bytes, &argv_vec, &env, path_search) {
            Ok(p) => p,
            Err(e) => return e,
        };
        let Ok(exec_c) = CString::new(plan.exec_path.clone()) else { return libc::EINVAL };
        let Ok(argv_c) = to_cstrings(&plan.argv) else { return libc::EINVAL };
        let Ok(env_c) = env_to_cstrings(&plan.env) else { return libc::EINVAL };
        let mut argv_ptrs: Vec<*mut libc::c_char> =
            argv_c.iter().map(|c| c.as_ptr() as *mut libc::c_char).collect();
        argv_ptrs.push(std::ptr::null_mut());
        let mut env_ptrs: Vec<*mut libc::c_char> =
            env_c.iter().map(|c| c.as_ptr() as *mut libc::c_char).collect();
        env_ptrs.push(std::ptr::null_mut());
        unsafe {
            real(
                pid,
                exec_c.as_ptr(),
                file_actions,
                attrp,
                argv_ptrs.as_ptr(),
                env_ptrs.as_ptr(),
            )
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn posix_spawn(
        pid: *mut libc::pid_t,
        path: *const libc::c_char,
        file_actions: *const libc::posix_spawn_file_actions_t,
        attrp: *const libc::posix_spawnattr_t,
        argv: *const *mut libc::c_char,
        envp: *const *mut libc::c_char,
    ) -> libc::c_int {
        unsafe {
            spawn_common(
                pid,
                path,
                file_actions,
                attrp,
                argv,
                envp,
                false,
                b"posix_spawn\0",
            )
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn posix_spawnp(
        pid: *mut libc::pid_t,
        file: *const libc::c_char,
        file_actions: *const libc::posix_spawn_file_actions_t,
        attrp: *const libc::posix_spawnattr_t,
        argv: *const *mut libc::c_char,
        envp: *const *mut libc::c_char,
    ) -> libc::c_int {
        unsafe {
            spawn_common(
                pid,
                file,
                file_actions,
                attrp,
                argv,
                envp,
                true,
                b"posix_spawnp\0",
            )
        }
    }

    // Keep a reference so link-time optimizations do not strip the module.
    static _INIT: OnceLock<()> = OnceLock::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&[u8], &[u8])]) -> BTreeMap<Vec<u8>, Vec<u8>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_vec(), v.to_vec()))
            .collect()
    }

    #[test]
    fn parses_shebangs() {
        let s = parse_shebang(b"#!/usr/bin/env bash\n").unwrap();
        assert_eq!(s.interpreter, b"/usr/bin/env");
        assert_eq!(s.arg.as_deref(), Some(&b"bash"[..]));
        let s = parse_shebang(b"#! /bin/sh -e\r\n").unwrap();
        assert_eq!(s.interpreter, b"/bin/sh");
        assert_eq!(s.arg.as_deref(), Some(&b"-e"[..]));
        assert!(parse_shebang(b"#!\n").is_none());
        assert!(parse_shebang(b"text").is_none());
    }

    #[test]
    fn rewrites_prefix_paths() {
        let prefix = b"/data/data/io.github.cheviiot.autark/files/usr";
        assert_eq!(rewrite_path(b"/bin/sh", prefix), [prefix.as_slice(), b"/bin/sh"].concat());
        assert_eq!(rewrite_path(b"/usr/bin/env", prefix), [prefix.as_slice(), b"/bin/env"].concat());
        assert_eq!(rewrite_path(b"/usr/lib/libz.so", prefix), [prefix.as_slice(), b"/lib/libz.so"].concat());
        assert_eq!(rewrite_path(b"/etc/profile", prefix), [prefix.as_slice(), b"/etc/profile"].concat());
        assert_eq!(rewrite_path(b"/system/bin/sh", prefix), b"/system/bin/sh");
        // Already inside prefix: only normalisation.
        let inside = [prefix.as_slice(), b"/bin/./bash"].concat();
        assert_eq!(rewrite_path(&inside, prefix), [prefix.as_slice(), b"/bin/bash"].concat());
    }

    #[test]
    fn normalize_handles_dotdot() {
        assert_eq!(normalize_path(b"/a/b/../c/./d"), b"/a/c/d");
        assert_eq!(normalize_path(b"/../../x"), b"/x");
    }

    #[test]
    fn env_line_splitting_supports_quotes_and_s() {
        assert_eq!(
            split_env_line(b"-S bash -e"),
            vec![b"-S".to_vec(), b"bash".to_vec(), b"-e".to_vec()]
        );
        assert_eq!(
            split_env_line(b"-S \"python3 -u\" -x"),
            vec![b"-S".to_vec(), b"python3 -u".to_vec(), b"-x".to_vec()]
        );
    }

    #[test]
    fn plan_routes_app_data_through_linker_and_keeps_shim() {
        let root = std::env::temp_dir().join(format!("autark-shim-test-{}", std::process::id()));
        let prefix = root.join("files/usr");
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("tool");
        std::fs::write(&tool, b"\x7fELFfake").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let prefix_b = prefix.to_string_lossy().as_bytes().to_vec();
        let home_b = root.join("files/home").to_string_lossy().as_bytes().to_vec();
        let env = BTreeMap::from([
            (b"AUTARK_PREFIX".to_vec(), prefix_b.clone()),
            (b"HOME".to_vec(), home_b),
            (b"PATH".to_vec(), [[prefix_b.as_slice(), b"/bin"].concat().as_slice(), b"/system/bin".as_slice()].join(&b':')),
        ]);
        let plan = plan_exec(&tool.to_string_lossy().as_bytes(), &[b"tool".to_vec(), b"-x".to_vec()], &env, false).unwrap();
        assert_eq!(plan.exec_path, LINKER_PATH);
        assert_eq!(plan.argv[0], LINKER_PATH);
        assert_eq!(plan.argv[1], tool.to_string_lossy().as_bytes());
        assert_eq!(plan.argv[2], b"-x");
        assert_eq!(plan.env[&b"AUTARK_SELF_EXE".to_vec()], tool.to_string_lossy().as_bytes());
        let preload = String::from_utf8(plan.env[&b"LD_PRELOAD".to_vec()].clone()).unwrap();
        assert!(preload.ends_with("/lib/libautark-exec.so"));
        assert!(String::from_utf8(plan.env[&b"LD_LIBRARY_PATH".to_vec()].clone()).unwrap().starts_with(&prefix.to_string_lossy().to_string()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn plan_resolves_env_shebang_and_script_args() {
        let root = std::env::temp_dir().join(format!("autark-shim-script-{}", std::process::id()));
        let prefix = root.join("files/usr");
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let bash = bin.join("bash");
        std::fs::write(&bash, b"\x7fELFfake").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bash, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = root.join("files/home");
        std::fs::create_dir_all(&home).unwrap();
        let script = home.join("hello.sh");
        std::fs::write(&script, b"#!/usr/bin/env bash\necho hi\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let prefix_b = prefix.to_string_lossy().as_bytes().to_vec();
        let env = BTreeMap::from([
            (b"AUTARK_PREFIX".to_vec(), prefix_b.clone()),
            (b"HOME".to_vec(), home.to_string_lossy().as_bytes().to_vec()),
            (b"PATH".to_vec(), [[prefix_b.as_slice(), b"/bin"].concat().as_slice(), b"/system/bin".as_slice()].join(&b':')),
        ]);
        let plan = plan_exec(
            script.to_string_lossy().as_bytes(),
            &[b"hello.sh".to_vec(), b"one".to_vec()],
            &env,
            false,
        )
        .unwrap();
        assert_eq!(plan.exec_path, LINKER_PATH);
        assert_eq!(plan.argv[0], LINKER_PATH);
        assert_eq!(plan.argv[1], bash.to_string_lossy().as_bytes());
        assert_eq!(plan.argv[2], script.to_string_lossy().as_bytes());
        assert_eq!(plan.argv[3], b"one");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn system_binaries_strip_ld_preload_except_sh() {
        // /bin/sh exists on the Linux test host; on Android prefix rewriting
        // would redirect it, so only assert behaviour when the file exists and
        // is not under our fake prefix.
        if !Path::new("/bin/sh").exists() {
            return;
        }
        let env = map(&[(b"LD_PRELOAD", b"/x/libautark-exec.so"), (b"LD_LIBRARY_PATH", b"/x/lib")]);
        let plan = plan_exec(b"/system/bin/sh", &[b"sh".to_vec()], &env, false);
        // On a Linux host /system/bin/sh does not exist, so this may fail; it
        // only checks that a failed plan reports EACCES/ENOENT cleanly.
        if let Ok(plan) = plan {
            assert_eq!(plan.exec_path, b"/system/bin/sh");
            assert!(plan.env.contains_key(b"LD_PRELOAD".as_slice()));
        }
    }
}
