# Autark architecture

Autark is a single Rust workspace that produces the Android application, the
userland CLI package and the reusable runtime/package/SSH libraries.

## Runtime model

Android forbids executing files from an app's private data directory directly
(W^X). Autark therefore launches every native binary as

```
/system/bin/linker64 /data/user/0/io.github.cheviiot.autark/files/usr/bin/<prog> [args...]
```

with `LD_PRELOAD=$PREFIX/lib/libautark-exec.so` and `LD_LIBRARY_PATH=$PREFIX/lib`.
The exec shim intercepts `execve`, `execv`, `execvp`, `execvpe`, `fexecve`,
`posix_spawn`/`posix_spawnp`, resolves shebangs (`#!/usr/bin/env bash` etc.)
and rewrites the target through `linker64`, preserving `LD_PRELOAD` and
`LD_LIBRARY_PATH` for children. Because `AT_EXECFN` and `/proc/self/exe` point
at `linker64` after launch, utilities that inspect their own executable name
must fall back to `argv[0]` (see `recipes/coreutils/01-android-linker64-execfn.patch`).

`autark-runtime` opens a PTY (`posix_openpt`/`grantpt`/`unlockpt`), forks,
creates a session and controlling terminal (`setsid`, `TIOCSCTTY`), sets the
environment and window size and supervises the child. The UI receives output
and child exit events through channels.

## Terminal engine

`crates/autark/src/terminal.rs` wraps `alacritty_terminal::term::Term` with a
VTE processor and an event proxy. Every pane owns a terminal engine; tabs and
splits are represented by `PaneNode` trees inside `Workspace` structures.
`terminal_view.rs` renders cells with GPUI text shaping, supports scrollback
with wheel/touch gestures, selection and OSC title updates; `keyboard_view.rs`
renders the built-in keyboard and encodes keys into terminal byte sequences
using `autark-core::keyboard` (modifiers, application cursor mode, etc.).

## UI

`crates/autark/src/app.rs` holds application state: `AutarkApp` owns config,
paths, theme registry, workspaces, panes, the Files/SSH/Packages tools, menu,
modals, input fields and background message channel. `views.rs` composes the
active tool, on-screen keyboard, floating Λ widget, menu, modal dialogs and
toasts.

The visual language is a compact, square, monospace design system tuned for
AMOLED displays: `ui.rs` defines shared components, the default `autark-oled`
theme uses pure black backgrounds with near-black surfaces, crisp 2 px corners
and a single blue accent. Other themes only change palette values.

Tools:

- **Files** (`files_tool.rs`, `fsops.rs`): two panes; `FileLocation` is local,
  SFTP or Android SAF document tree. SAF calls go through `AutarkStorage.java`
  via JNI (`platform.rs`). Archives are `.zip` or deterministic `.tar.zst`;
  extraction rejects traversal and absolute paths.
- **SSH** (`ssh_tool.rs` + `autark-ssh`): profiles and tunnels are stored in
  `~/.config/autark/ssh.toml`; keys are Ed25519 OpenSSH files under
  `~/.config/autark/ssh/keys`; `known_hosts` uses trust-on-first-use and rejects
  changed host keys.
- **Packages** (`packages_tool.rs` + `autark-pkg`): GUI and CLI call the same
  `PkgManager`. See [PACKAGING.md](PACKAGING.md).
- **Settings/Themes** (`settings_tool.rs`, `themes_tool.rs`): edit config and
  switch themes live; applying a theme writes `~/.config/autark/theme.toml` and
  `theme.env` so shell tools (starship, bat, eza, etc.) follow the GUI palette.

## Android shell

The Android side is deliberately small:

- `AndroidManifest.xml` declares a single `AutarkActivity` (fullscreen,
  orientation-unspecified, API 36) plus internet/vibrate permissions.
- `AutarkActivity.java` extends `GpuiInputActivity` (from pinned gpui-mobile),
  hides system bars and exposes tiny JNI helpers (directories, SDK version,
  clipboard fallback, SAF tree picker).
- `AutarkStorage.java` implements SAF listing/import/export/mkdir/rename/delete
  with framework `DocumentsContract` only.
- No Gradle, AndroidX, Kotlin, Compose, Material or WebView are used.
  `tools/build_android.py` invokes `aapt2`, `javac`, `d8`, `zip`, `zipalign -P 16 4`
  and `apksigner` directly.

## First-run bootstrap

`bootstrap.rs` checks `$PREFIX/.autark-bootstrap-v1`. If absent it reads
`assets/bootstrap-<arch>.tar.zst` from the APK (built by
`tools/build_bootstrap.py` from the locally built base packages), extracts it
into `$PREFIX` with `autark-pkg`'s safe extractor, and writes defaults into
`~/.config/autark` and `$HOME`. Fonts are loaded from `$PREFIX/share/fonts`
into Cosmic Text at startup.
