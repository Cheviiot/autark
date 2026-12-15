# Building Autark

## Host prerequisites

- Linux x86_64 with Python 3.11+ (uses `tomllib`), `git`, `make`, `gcc`,
  `autoconf`, `bison`, `flex`, `patch`, `zstd`, `tar`, `zip`, `curl`.
- Rust stable (edition 2024 support, 1.85+) with targets
  `aarch64-linux-android` and `x86_64-linux-android`:
  `rustup target add aarch64-linux-android x86_64-linux-android`.
- JDK 21 and Android SDK:
  - platform `android-36`
  - build-tools `36.1.0`
  - NDK `29.0.14206865`
  - optional: emulator + `system-images;android-36;default;x86_64`

Default toolchain locations expected by the scripts:

```
~/.local/share/toolchains/jdk-21
~/.local/share/toolchains/android-sdk
```

Override with `JAVA_HOME`, `ANDROID_HOME` / `ANDROID_SDK_ROOT`,
`ANDROID_NDK_HOME`, `GPUI_MOBILE_DIR`, `AUTARK_BUILD_DIR`.

Heavy builds run with `nice -n 19 ionice -c3` and `CARGO_BUILD_JOBS` limited.
All intermediate files stay under `$HOME/.cache/agent-work/` (override with
`AUTARK_BUILD_DIR` and `AUTARK_PKG_BUILD_DIR`).

## Steps

```sh
# 1. Pinned gpui-mobile checkout (Java adapters + Rust dependency)
python3 tools/fetch_deps.py

# 2. Host tests
cargo test --workspace --exclude autark

# 3. Packages (per architecture; repeat with --arch x86_64)
AUTARK_PACKAGE_BASE_URL=https://github.com/Cheviiot/autark/releases/download/packages-v1 \
  python3 tools/package_build.py --arch aarch64 \
  --packages ncurses,bash,coreutils,tar,gzip,less,nano,htop,jq,ripgrep,fd-find,bat,eza,zoxide,starship,autark

# 4. Native libraries for the APK (builds libautark.so and the exec shim)
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-apk

# 5. Bootstrap archive embedded in the APK
python3 tools/build_bootstrap.py --arch aarch64

# 6. APK (reuses compiled Rust if --skip-rust is passed)
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-rust
# -> dist/autark-release-arm64-v8a.apk
```

For local signing, `build_android.py` creates a local keystore under
`~/.cache/agent-work/build/autark/signing/local.keystore` automatically. For
real releases set:

```
AUTARK_KEYSTORE=/path/release.keystore
AUTARK_KEYSTORE_PASSWORD=…
AUTARK_KEY_ALIAS=autark
AUTARK_KEY_PASSWORD=…
```

## Emulator smoke test

```sh
emulator -avd autark_api36 -no-window -gpu lavapipe -no-snapshot &
adb wait-for-device
adb install -r dist/autark-release-x86_64.apk
adb shell am start -n io.github.cheviiot.autark/.AutarkActivity
```

Debug builds are much larger and may hit Vulkan debug-utils calls unsupported
by llvmpipe; use `--profile release` on emulators.

## Signed index

```sh
python3 tools/update_index.py --key-file /secure/index.key.b64 \
  --key-id autark-2026 --out index/stable.json
target/release/autark-pkg verify-index --input index/stable.json
```

## Tests

- `cargo test --workspace --exclude autark` runs unit tests for core, runtime,
  exec shim (host preload behavior), packages and SSH configuration/keys, plus
  `crates/autark-ssh/tests/live.rs` which spawns a throwaway local `sshd` when
  available and exercises exec, SFTP upload/download/list/rename/mkdir/remove,
  TOFU known_hosts and port forwarding.
- For the Android app crate, cross-check with:
  `cargo check --target aarch64-linux-android -p autark --lib` after exporting
  the NDK clang linker/CC environment as `tools/build_android.py` does.
