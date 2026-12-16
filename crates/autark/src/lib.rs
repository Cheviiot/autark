//! Autark — Beautiful. Native. Independent.
//!
//! A native Rust Unix environment for Android: fullscreen terminal powered by
//! alacritty_terminal and Autark's own PTY/process runtime, a built-in GPUI
//! keyboard, and native Files, SSH, Packages, Settings and Themes tools.

pub mod app;
pub mod bootstrap;
pub mod files_tool;
pub mod fsops;
pub mod input;
pub mod ipc;
pub mod keyboard_view;
pub mod menu_view;
pub mod motion;
pub mod packages_tool;
pub mod platform;
pub mod settings_tool;
pub mod ssh_tool;
pub mod terminal;
pub mod terminal_view;
pub mod themes_tool;
pub mod ui;
pub mod views;

use autark_core::{APP_ID, AutarkPaths};

pub use app::AutarkApp;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    use gpui::{AppContext, Application, PlatformTextSystem};

    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("Autark"),
    );
    gpui_mobile::android::jni::install_panic_hook();
    log::info!("Autark {} starting (android_main)", autark_core::VERSION);

    let _platform = gpui_mobile::android::jni::init_platform(&app);
    let Some(shared) = gpui_mobile::android::jni::shared_platform() else {
        log::error!("android_main: platform unavailable");
        return;
    };

    let files_dir = app
        .internal_data_path()
        .unwrap_or_else(|| std::path::PathBuf::from(format!("/data/user/0/{APP_ID}/files")));
    let paths = AutarkPaths::new(files_dir.join("usr"), files_dir.join("home"));
    let arch = bootstrap::arch_name();
    let asset_manager = app.asset_manager();
    let boot = match bootstrap::ensure_environment(&paths, arch, |name| {
        bootstrap::read_android_asset(&asset_manager, name)
    }) {
        Ok(info) => {
            log::info!(
                "bootstrap ok: arch={} extracted={} defaults={}",
                info.arch,
                info.extracted_bootstrap,
                info.created_defaults.len()
            );
            for w in &info.warnings {
                log::warn!("bootstrap: {w}");
            }
            info
        }
        Err(err) => {
            log::error!("bootstrap failed: {err}");
            bootstrap::BootInfo {
                arch: arch.to_string(),
                extracted_bootstrap: false,
                created_defaults: Vec::new(),
                warnings: vec![err],
            }
        }
    };

    // Register the bundled JetBrainsMono Nerd Font with the GPUI text system.
    if let Some(platform) = gpui_mobile::android::jni::platform() {
        let text_system = platform.text_system();
        let mut fonts: Vec<std::borrow::Cow<'static, [u8]>> = Vec::new();
        for path in bootstrap::font_files(&paths) {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    log::info!("loading font {} ({} bytes)", path.display(), bytes.len());
                    fonts.push(std::borrow::Cow::Owned(bytes));
                }
                Err(err) => log::warn!("cannot read font {}: {err}", path.display()),
            }
        }
        if !fonts.is_empty() {
            if let Err(err) = text_system.add_fonts(fonts) {
                log::warn!("font registration failed: {err:#}");
            }
        }
    }

    Application::with_platform(shared.into_rc()).run(move |cx| {
        let paths_for_window = paths.clone();
        let boot_for_window = boot.clone();
        let opened = cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
            cx.new(|cx| {
                AutarkApp::new(
                    paths_for_window.clone(),
                    boot_for_window.clone(),
                    window,
                    cx,
                )
            })
        });
        match opened {
            Ok(_) => log::info!("main window opened"),
            Err(err) => log::error!("open_window failed: {err:#}"),
        }
        cx.activate(true);
    });
    log::info!("android_main: event loop exited");
}
