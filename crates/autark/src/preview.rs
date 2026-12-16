//! Native Linux preview runner for the Autark GPUI interface.
//!
//! Build and run this binary on a Linux desktop with Wayland or X11 to work on
//! the UI without the Android emulator:
//!
//! ```sh
//! cargo run -p autark --bin autark-preview
//! ```
//!
//! By default the preview uses an isolated profile under
//! `~/.cache/agent-work/scratch/autark/ui-profile` (never the host's real
//! dotfiles). Set `AUTARK_PREVIEW_PROFILE=/path/to/profile` to select or keep a
//! profile; its userland prefix is `<profile>/prefix` and its home is
//! `<profile>/home`. `AUTARK_PREFIX` together with `HOME` is also honoured for
//! scripted runs.
//!
//! `AUTARK_UI_WIDTH` / `AUTARK_UI_HEIGHT` choose the initial window size
//! (defaults: 412×915), and `AUTARK_UI_TITLE` overrides the window title.
//! For isolated headless runs and screenshots see `tools/run_ui.py`.

use std::borrow::Cow;
use std::path::PathBuf;

use autark_core::AutarkPaths;
use gpui::{
    AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};

fn main() {
    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(not(target_os = "linux"))]
    eprintln!("autark-preview is only available on Linux");
}

fn preview_paths() -> AutarkPaths {
    if let Some(profile) = std::env::var_os("AUTARK_PREVIEW_PROFILE") {
        let profile = PathBuf::from(profile);
        return AutarkPaths::new(profile.join("prefix"), profile.join("home"));
    }
    if let Some(prefix) = std::env::var_os("AUTARK_PREFIX") {
        let home = std::env::var_os("AUTARK_PREVIEW_HOME")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        return AutarkPaths::new(prefix, home);
    }
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let profile = base.join(".cache/agent-work/scratch/autark/ui-profile");
    AutarkPaths::new(profile.join("prefix"), profile.join("home"))
}

fn load_fonts(paths: &AutarkPaths) -> Vec<Cow<'static, [u8]>> {
    let mut dirs = vec![paths.prefix.join("share/fonts")];
    let repo_assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    dirs.push(repo_assets);
    let mut fonts = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("ttf"))
            .collect();
        files.sort();
        for path in files {
            match std::fs::read(&path) {
                Ok(bytes) => fonts.push(Cow::Owned(bytes)),
                Err(err) => {
                    eprintln!("autark-preview: cannot read font {}: {err}", path.display())
                }
            }
        }
        if !fonts.is_empty() {
            break;
        }
    }
    fonts
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    pub fn run() {
        let paths = preview_paths();
        if let Err(err) = std::fs::create_dir_all(&paths.home) {
            eprintln!(
                "autark-preview: cannot create home {}: {err}",
                paths.home.display()
            );
            std::process::exit(1);
        }
        let boot = match autark::bootstrap::prepare_native(&paths) {
            Ok(info) => info,
            Err(err) => {
                eprintln!("autark-preview: {err}");
                std::process::exit(1);
            }
        };
        eprintln!(
            "autark-preview: profile {} · prefix {}",
            paths.home.display(),
            paths.prefix.display()
        );

        let width = std::env::var("AUTARK_UI_WIDTH")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(412.0)
            .clamp(200.0, 1600.0);
        let height = std::env::var("AUTARK_UI_HEIGHT")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(915.0)
            .clamp(240.0, 1600.0);
        let title = std::env::var("AUTARK_UI_TITLE").unwrap_or_else(|_| "Autark".to_string());

        let fonts = load_fonts(&paths);
        let platform = gpui_linux::current_platform(false);
        Application::with_platform(platform).run(move |cx| {
            if !fonts.is_empty() {
                if let Err(err) = cx.text_system().add_fonts(fonts.into()) {
                    eprintln!("autark-preview: font registration failed: {err:#}");
                }
            }
            let bounds = Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(width), px(height)),
            };
            let paths_for_window = paths.clone();
            let boot_for_window = boot.clone();
            let title_for_window = title.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(title_for_window.into()),
                        ..Default::default()
                    }),
                    app_id: Some("io.github.cheviiot.autark".to_string()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        autark::AutarkApp::new(paths_for_window, boot_for_window, window, cx)
                    })
                },
            );
            match opened {
                Ok(_) => eprintln!("autark-preview: window opened ({title})"),
                Err(err) => eprintln!("autark-preview: open_window failed: {err:#}"),
            }
            cx.activate(true);
        });
    }
}
