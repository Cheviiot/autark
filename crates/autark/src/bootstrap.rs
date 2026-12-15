//! First-run environment bootstrap.
//!
//! The APK ships a prebuilt `bootstrap-<arch>.tar.zst` asset containing the
//! Autark userland (shell, coreutils, Rust utilities, the `autark` CLI, the
//! `libautark-exec.so` shim and fonts).  On first launch it is extracted into
//! the app's private prefix and default dotfiles are written to `~/.config/autark`.

use std::fs;
use std::io;
use std::path::Path;

use autark_core::config::write_atomic;
use autark_core::paths::AutarkPaths;

/// Increment when the bootstrap archive layout or default dotfiles change.
pub const BOOTSTRAP_VERSION: u32 = 2;

pub const DEFAULT_CONFIG: &str = include_str!("../../../config/default/config.toml");
pub const DEFAULT_BASHRC: &str = include_str!("../../../config/default/bashrc");
pub const DEFAULT_BASH_PROFILE: &str = include_str!("../../../config/default/bash_profile");
pub const DEFAULT_STARSHIP: &str = include_str!("../../../config/default/starship.toml");
pub const DEFAULT_LAYOUT_EN: &str = include_str!("../../../config/default/layouts/en.toml");
pub const DEFAULT_LAYOUT_RU: &str = include_str!("../../../config/default/layouts/ru.toml");

#[derive(Clone, Debug)]
pub struct BootInfo {
    pub arch: String,
    pub extracted_bootstrap: bool,
    pub created_defaults: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        other => other,
    }
}

pub fn bootstrap_asset_name(arch: &str) -> String {
    format!("bootstrap-{arch}.tar.zst")
}

fn marker_path(paths: &AutarkPaths) -> std::path::PathBuf {
    paths.prefix.join(format!(".autark-bootstrap-v{BOOTSTRAP_VERSION}"))
}

/// Ensure directories, userland and default configs exist.
///
/// `read_asset` returns the bytes of an APK asset by name.  On a host test this
/// can be a closure over a directory.
pub fn ensure_environment<F>(
    paths: &AutarkPaths,
    arch: &str,
    read_asset: F,
) -> Result<BootInfo, String>
where
    F: Fn(&str) -> Option<Vec<u8>>,
{
    paths.ensure_base_dirs().map_err(|e| format!("не удалось создать каталоги Autark: {e}"))?;
    let marker = marker_path(paths);
    let mut extracted_bootstrap = false;
    let mut warnings = Vec::new();

    if !marker.exists() {
        let asset_name = bootstrap_asset_name(arch);
        let bytes = read_asset(&asset_name).ok_or_else(|| {
            format!(
                "bootstrap asset {asset_name} is missing from the APK; \
                 build it with tools/build_bootstrap.py"
            )
        })?;
        autark_pkg::archive::extract_bytes(&bytes, &paths.prefix)
            .map_err(|e| format!("не удалось распаковать {asset_name}: {e}"))?;
        let note = format!(
            "bootstrap v{BOOTSTRAP_VERSION} extracted for {arch} at {}\n",
            autark_core::VERSION
        );
        write_atomic(&marker, note.as_bytes()).map_err(|e| format!("не удалось записать маркер bootstrap: {e}"))?;
        extracted_bootstrap = true;
    }

    // Ensure the package manager CLI links exist even if an older bootstrap
    // archive is in use.
    for (link, target) in [("pkg", "autark")] {
        let link_path = paths.bin_dir().join(link);
        if !link_path.exists() {
            let target_path = paths.bin_dir().join(target);
            if target_path.exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(target, &link_path);
                let _ = target_path;
            }
        }
    }
    let _ = fs::create_dir_all(paths.bin_dir());

    let mut created_defaults = Vec::new();
    let defaults: [(&Path, &str); 7] = [
        (Path::new(".bashrc"), DEFAULT_BASHRC),
        (Path::new(".bash_profile"), DEFAULT_BASH_PROFILE),
        (Path::new(".config/autark/config.toml"), DEFAULT_CONFIG),
        (Path::new(".config/autark/starship.toml"), DEFAULT_STARSHIP),
        (Path::new(".config/autark/layouts/en.toml"), DEFAULT_LAYOUT_EN),
        (Path::new(".config/autark/layouts/ru.toml"), DEFAULT_LAYOUT_RU),
        (Path::new(".hushlogin"), ""),
    ];
    for (rel, content) in defaults {
        let target = paths.home.join(rel);
        if !target.exists() {
            write_default(&target, content).map_err(|e| format!("не удалось записать {}: {e}", target.display()))?;
            created_defaults.push(rel.display().to_string());
        }
    }

    // Always refresh the Autark-managed OpenCode config fragment so OpenCode
    // launched from Autark terminals gets the native MCP server immediately.
    match autark_core::opencode::ensure_config(paths) {
        Ok(status) if status.created => {
            created_defaults.push(".config/autark/opencode.json".to_string());
        }
        Ok(_) => {}
        Err(err) => warnings.push(format!("не удалось записать конфигурацию OpenCode: {err}")),
    }

    if !paths.bin_dir().join(&autark_core::Config::load(paths).map(|c| c.general.shell).unwrap_or_else(|_| "bash".into())).exists() {
        warnings.push(format!(
            "выбранная оболочка отсутствует в {}; установите базовые пакеты",
            paths.bin_dir().display()
        ));
    }

    Ok(BootInfo { arch: arch.to_string(), extracted_bootstrap, created_defaults, warnings })
}

fn write_default(path: &Path, content: &str) -> io::Result<()> {
    write_atomic(path, content.as_bytes())
}

/// Load the bundled font files from `$PREFIX/share/fonts` for the GPUI text system.
pub fn font_files(paths: &AutarkPaths) -> Vec<std::path::PathBuf> {
    let dir = paths.prefix.join("share/fonts");
    let Ok(entries) = fs::read_dir(&dir) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("ttf"))
        .collect();
    files.sort();
    files
}

/// Read a file from an APK asset manager on Android (unavailable on host).
#[cfg(target_os = "android")]
pub fn read_android_asset(am: &ndk::asset::AssetManager, name: &str) -> Option<Vec<u8>> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut asset = am.open(&cname)?;
    let buf = asset.buffer().ok()?;
    Some(buf.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_bootstrap_archive(dir: &Path, files: &[(&str, &[u8])]) -> Vec<u8> {
        let src = dir.join("src");
        let _ = fs::remove_dir_all(&src);
        fs::create_dir_all(&src).unwrap();
        for (rel, content) in files {
            let p = src.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            let mut f = fs::File::create(&p).unwrap();
            f.write_all(content).unwrap();
        }
        let out = dir.join("bootstrap.tar.zst");
        let packed = autark_pkg::archive::pack_dir(&src, &out).unwrap();
        let _ = packed;
        let bytes = fs::read(&out).unwrap();
        fs::remove_dir_all(&src).unwrap();
        bytes
    }

    #[test]
    fn extracts_bootstrap_and_writes_defaults_once() {
        let root = std::env::temp_dir().join(format!("autark-boot-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        let asset = make_bootstrap_archive(&root, &[("bin/bash", b"fake"), ("share/doc/x", b"doc")]);
        let read = |name: &str| {
            if name == "bootstrap-aarch64.tar.zst" { Some(asset.clone()) } else { None }
        };
        let info = ensure_environment(&paths, "aarch64", read).unwrap();
        assert!(info.extracted_bootstrap);
        assert!(paths.bin_dir().join("bash").exists());
        assert!(paths.home.join(".bashrc").exists());
        assert!(paths.config_file().exists());
        assert!(paths.layouts_dir().join("en.toml").exists());
        let info2 = ensure_environment(&paths, "aarch64", |_| None).unwrap();
        assert!(!info2.extracted_bootstrap);
        assert!(info2.created_defaults.is_empty());
        // Missing asset on a fresh install is an error, not a silent fallback.
        let paths2 = AutarkPaths::new(root.join("usr2"), root.join("home2"));
        let err = ensure_environment(&paths2, "aarch64", |_| None).unwrap_err();
        assert!(err.contains("bootstrap-aarch64.tar.zst"));
        fs::remove_dir_all(&root).unwrap();
    }
}
