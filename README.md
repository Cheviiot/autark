# Autark

**Beautiful. Native. Independent.** A native Rust Unix environment for Android 16+, built in the spirit of [Omarchy](https://github.com/basecamp/omarchy): opinionated, fast, keyboard-friendly and entirely under your control.

Autark turns an Android device into a self-contained terminal workstation — without root, proot, containers, emulation, WebView, Compose or Material Design. The UI is rendered natively with [GPUI Mobile](https://github.com/itsbalamurali/gpui-mobile) over Vulkan/wgpu, the terminal emulator core is `alacritty_terminal`, and every supporting tool (Files, SSH, Packages, Settings, Themes) is written in Rust in this repository.

<p align="center">
  <img src="docs/screenshots/terminal.png" width="30%" alt="Autark terminal with built-in keyboard">
  <img src="docs/screenshots/files.png" width="30%" alt="Two-pane Files tool">
  <img src="docs/screenshots/packages.png" width="30%" alt="Packages tool">
</p>
<p align="center">
  <img src="docs/screenshots/settings.png" width="30%" alt="Settings tool">
  <img src="docs/screenshots/themes.png" width="30%" alt="Themes tool">
  <img src="docs/screenshots/ssh.png" width="30%" alt="SSH keys tool">
</p>

## Highlights

- **Android 16 (API 36), ARM64 and x86_64**, 16 KB page alignment, true-black **Autark OLED** theme by default; 24 Omarchy-derived themes switch the terminal palette, GUI palette and shell environment together.
- **Real Unix userland, no root.** A first-run bootstrap embedded in the APK extracts `bash`, `ncurses`, `uutils coreutils`, `ripgrep`, `fd`, `bat`, `eza`, `zoxide`, `starship` and the `autark` CLI into the app's private prefix. Binaries are launched through Android's `/system/bin/linker64` with a small `LD_PRELOAD` shim (`libautark-exec.so`) that makes `execve`/`posix_spawn`, shebangs and `env -S` work from app data.
- **Own PTY and process engine.** `posix_openpt` + `fork` + `setsid` + `TIOCSCTTY` in `autark-runtime`; sessions, splits, tabs, workspaces, scrollback, selection and copy/paste are handled in Rust.
- **Built-in on-screen keyboard.** English and Russian layouts (TOML-configurable), symbols layer, Fn layer with F1–F12, arrows, navigation, clipboard and quick commands; one-shot and locked modifiers, key repeat, haptics, opacity and portrait/landscape height; optional system keyboard fallback.
- **Files.** Two independent panes with local storage, Android Storage Access Framework (SAF) trees, and SFTP. Copy/move between panes, rename/delete/new folder, `.zip` and `.tar.zst` archive creation and extraction, hidden-file toggle.
- **SSH & SFTP.** Pure-Rust `russh`: Ed25519 key management, profiles in `~/.config/autark/ssh.toml`, trust-on-first-use `known_hosts`, interactive sessions, local port-forwarding tunnels, SFTP browsing/transfer, plus a matching CLI.
- **Signed package manager.** `autark` / `pkg` CLI and a native Packages GUI share one engine: Ed25519-signed index verified with a built-in public key, `resolvo` SAT dependency resolution, deterministic `.tar.zst` archives with SHA-256 checks, transactional installs with journal, backup and `repair` rollback, content-addressed updates and removal.
- **Everything is files.** Configuration lives in `~/.config/autark/`, themes are TOML, packages are recipes in Git (`recipes/`), the signed index is `index/stable.json`, and package archives are published as GitHub Releases (`packages-v1`). There is no server API or VPS.

## Install

Download the APK for your device from the [Releases](https://github.com/Cheviiot/autark/releases) page:

- `autark-<version>-arm64-v8a.apk` — phones and tablets (ARM64).
- `autark-<version>-x86_64.apk` — x86_64 emulators and devices.

The APK is signed and 16 KB page aligned. On first launch Autark extracts its embedded bootstrap userland (a few seconds), writes default configs and opens a ready shell.

Minimum Android version: **Android 16 (API 36)**. Requirements: Vulkan-capable GPU/driver (SwiftShader/llvmpipe works in emulators with `-gpu lavapipe`).

## Using Autark

- The floating **Λ** handle is draggable. Tap it to open the unified menu: new tab, split right/down, close pane, tools, keyboard controls and workspaces. Inside tool pages the same menu is in the header as **Λ menu**.
- **Terminal:** tap keys on the built-in keyboard, use `ctrl`/`alt`/`super` (tap once to latch, twice to lock), `fn` for F-keys/navigation/clipboard/quick commands, `?123` for symbols, `EN`/`RU` to switch layout.
- **Package management** works from both the GUI and the shell:

  ```sh
  pkg refresh                 # fetch and verify the signed index
  pkg search ripgrep
  pkg install ripgrep         # resolves dependencies and installs transactionally
  pkg upgrade                 # upgrade installed packages
  pkg remove <name>
  pkg repair                  # roll back an interrupted transaction
  autark status               # environment overview
  autark doctor               # health checks
  ```

- **SSH:**

  ```sh
  autark ssh keys generate work
  autark ssh keys list
  autark ssh connect work             # interactive shell (profile from ~/.config/autark/ssh.toml)
  autark ssh tunnel web               # local port-forward tunnel
  autark sftp ls work /srv
  autark sftp put work ./file.bin /srv/file.bin
  ```

  The SSH GUI creates keys, edits profiles, starts/stops tunnels and connects a profile into a terminal tab; the Files tool browses remote directories over SFTP.

## Repository layout

| Path | Purpose |
| --- | --- |
| `crates/autark-core` | Paths, config, UI state, TOML themes (built-in collection), keyboard layouts, modifier logic |
| `crates/autark-runtime` | PTY/process spawning through `linker64`, shell environment |
| `crates/autark-exec` | `libautark-exec.so` `LD_PRELOAD` exec shim |
| `crates/autark-pkg` | Signed index, ED25519 verification, `resolvo` resolution, transactions, archive format, HTTP(s)/file client |
| `crates/autark-ssh` | SSH profiles/keys/TOFU known_hosts, exec/interactive sessions, tunnels, SFTP |
| `crates/autark-cli` | `autark` and `pkg` command-line tools |
| `crates/autark` | GPUI Mobile application: terminal view, built-in keyboard, menu, Files, SSH, Packages, Settings, Themes, JNI bridge, bootstrap |
| `android/` | Minimal Android project: manifest, resources, Java adapters (`AutarkActivity`, `AutarkStorage`) — no Gradle/AndroidX |
| `recipes/` | Package recipes (TOML + optional `build.sh`/`post.sh`) for the bootstrap and repository packages |
| `themes/` | 24 Omarchy-derived TOML themes + `autark-oled.toml` |
| `config/default/` | Default `config.toml`, `bashrc`, `starship.toml`, EN/RU layouts |
| `index/` | `fragments/*.json` package metadata and signed `stable.json` |
| `tools/` | Python build tooling (APK, packages, bootstrap, index signing, theme import, dependency fetch) |
| `docs/` | Architecture, packaging and build documentation |

## Build from source

See [docs/BUILDING.md](docs/BUILDING.md) for toolchains and exact commands. In short:

```sh
python3 tools/fetch_deps.py                       # pinned gpui-mobile checkout into external/
cargo test --workspace --exclude autark           # host tests
python3 tools/package_build.py --arch aarch64 --packages ncurses,bash,coreutils,ripgrep,fd-find,bat,eza,zoxide,starship,autark
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-apk
python3 tools/build_bootstrap.py --arch aarch64
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-rust
```

GitHub Actions workflows build the packages, bootstrap archives and release APKs, publish them to Releases and verify the signed index. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/PACKAGING.md](docs/PACKAGING.md) for details.

## Security and trust

- **App packages:** archives are SHA-256 verified against the signed index; Ed25519 signature (`key_id = autark-2026`, public key `FE6/kvi5/P0uYPuRV4QwdEcB90vZBSqp30Xo3S153X4=`) is checked on every refresh and install. The private signing key lives only in GitHub Actions secrets and the maintainer's offline storage.
- **SSH:** keys never leave `~/.config/autark/ssh/keys`; host keys are pinned on first use and mismatches are rejected.
- **Archives:** path traversal and symlink escapes are rejected during bootstrap and package extraction.
- **APK:** release builds are signed with the project's release key and verified with `apksigner`; native libraries are linked with 16 KB page alignment (`max-page-size=16384`).

## Status and limitations

- Tested on Android 16 (API 36) x86_64 emulator with Vulkan llvmpipe: bootstrap, shell, coreutils, built-in keyboard, menu, Files, Packages, Settings and Themes.
- ARM64 packages, bootstrap and APK are built and signature/alignment-verified; on-device ARM64 testing was not possible while the maintainer's phone was offline.
- Static (non-PIE) binaries are not supported on Android; packages must be built as PIE executables/shared libraries and launched through `linker64`.
- SFTP in the Files tool supports key-based SSH profiles; password profiles prompt in the terminal for interactive SSH.
- Unverified areas are called out explicitly in release notes.

## License

Autark is licensed under the [Apache License 2.0](LICENSE). Third-party components and attributions are listed in [NOTICE](NOTICE). Omarchy themes are MIT-licensed by David Heinemeier Hansson; JetBrains Mono Nerd Font is licensed under the SIL Open Font License 1.1.
