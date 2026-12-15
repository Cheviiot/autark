//! Construction of the environment passed to Autark processes.

use std::collections::BTreeMap;
use std::path::Path;

use autark_core::AutarkPaths;

pub type ShellEnv = BTreeMap<String, String>;

/// Build the environment for a shell or terminal command.
///
/// `theme_env` is normally the map returned by applying the active theme.
pub fn build_shell_env(
    paths: &AutarkPaths,
    theme_env: &BTreeMap<String, String>,
    android: bool,
) -> ShellEnv {
    let mut env = ShellEnv::new();
    let prefix = paths.prefix.to_string_lossy().into_owned();
    let home = paths.home.to_string_lossy().into_owned();
    let bin = paths.bin_dir().to_string_lossy().into_owned();
    let lib = paths.lib_dir().to_string_lossy().into_owned();

    env.insert("HOME".into(), home.clone());
    env.insert("PREFIX".into(), prefix.clone());
    env.insert("AUTARK_PREFIX".into(), prefix.clone());
    env.insert("PATH".into(), bin.clone());
    env.insert("SHELL".into(), paths.bin_dir().join("bash").to_string_lossy().into_owned());
    env.insert("TMPDIR".into(), paths.tmp_dir().to_string_lossy().into_owned());
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("LANG".into(), "C.UTF-8".into());
    env.insert("LC_ALL".into(), "C.UTF-8".into());
    env.insert("USER".into(), "autark".into());
    env.insert("LOGNAME".into(), "autark".into());
    env.insert("XDG_CONFIG_HOME".into(), format!("{home}/.config"));
    env.insert("XDG_DATA_HOME".into(), format!("{home}/.local/share"));
    env.insert("XDG_STATE_HOME".into(), format!("{home}/.local/state"));
    env.insert("XDG_CACHE_HOME".into(), format!("{home}/.cache"));
    env.insert("AUTARK_VERSION".into(), autark_core::VERSION.into());
    env.insert(
        "STARSHIP_CONFIG".into(),
        format!("{home}/.config/autark/starship.toml"),
    );
    // Connect the native Autark MCP server in OpenCode automatically.
    let opencode_config = autark_core::opencode::config_path(paths);
    if opencode_config.is_file() {
        env.insert(
            "OPENCODE_CONFIG".into(),
            opencode_config.to_string_lossy().into_owned(),
        );
    }

    if android {
        env.insert("ANDROID_ROOT".into(), "/system".into());
        env.insert("ANDROID_DATA".into(), "/data".into());
        env.insert("AUTARK_LINKER_EXEC".into(), "1".into());
        let shim = paths.lib_dir().join("libautark-exec.so");
        if shim.exists() {
            env.insert("LD_PRELOAD".into(), shim.to_string_lossy().into_owned());
        }
        env.insert("LD_LIBRARY_PATH".into(), lib);
    }

    // Theme variables only fill in what the caller did not override.
    for (k, v) in theme_env {
        env.insert(k.clone(), v.clone());
    }
    env
}

/// Merge environment overrides into a base environment.
pub fn merge_env(base: &ShellEnv, overrides: &BTreeMap<String, String>) -> ShellEnv {
    let mut env = base.clone();
    for (k, v) in overrides {
        env.insert(k.clone(), v.clone());
    }
    env
}

/// Read inherited environment variables into a BTreeMap (used by CLI).
pub fn current_env() -> ShellEnv {
    std::env::vars().collect()
}

/// Add a directory to PATH if it is not already present.
pub fn ensure_path_contains(env: &mut ShellEnv, dir: &Path) {
    let dir = dir.to_string_lossy();
    let current = env.get("PATH").cloned().unwrap_or_default();
    let mut parts: Vec<&str> = current.split(':').filter(|s| !s.is_empty()).collect();
    if !parts.iter().any(|p| *p == dir) {
        parts.insert(0, &dir);
    }
    env.insert("PATH".into(), parts.join(":"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_env_contains_autark_paths() {
        let paths = AutarkPaths::new("/app/usr", "/app/home");
        let mut theme = BTreeMap::new();
        theme.insert("AUTARK_THEME".into(), "nord".into());
        let env = build_shell_env(&paths, &theme, false);
        assert_eq!(env["PREFIX"], "/app/usr");
        assert_eq!(env["AUTARK_PREFIX"], "/app/usr");
        assert_eq!(env["PATH"], "/app/usr/bin");
        assert_eq!(env["HOME"], "/app/home");
        assert_eq!(env["AUTARK_THEME"], "nord");
        assert!(!env.contains_key("LD_PRELOAD"));
        assert!(!env.contains_key("OPENCODE_CONFIG"));
    }

    #[test]
    fn shell_env_exports_managed_opencode_config_when_present() {
        let root = std::env::temp_dir().join(format!("autark-env-oc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        std::fs::create_dir_all(paths.config_dir()).unwrap();
        std::fs::write(paths.config_dir().join("opencode.json"), b"{}").unwrap();
        let env = build_shell_env(&paths, &BTreeMap::new(), false);
        assert_eq!(
            env["OPENCODE_CONFIG"],
            paths.config_dir().join("opencode.json").to_string_lossy()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn android_env_enables_linker_exec_and_preload_when_present() {
        let root = std::env::temp_dir().join(format!("autark-env-test-{}", std::process::id()));
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        std::fs::create_dir_all(paths.lib_dir()).unwrap();
        std::fs::write(paths.lib_dir().join("libautark-exec.so"), b"x").unwrap();
        let env = build_shell_env(&paths, &BTreeMap::new(), true);
        assert_eq!(env["AUTARK_LINKER_EXEC"], "1");
        assert!(env["LD_PRELOAD"].ends_with("/usr/lib/libautark-exec.so"));
        assert_eq!(env["LD_LIBRARY_PATH"], paths.lib_dir().to_string_lossy());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
