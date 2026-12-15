# Сборка Autark

## Требования к хосту

- Linux x86_64 с Python 3.11+ (используется `tomllib`), `git`, `make`, `gcc`, `autoconf`, `bison`, `flex`, `patch`, `zstd`, `tar`, `zip`, `curl`.
- Rust stable (edition 2024, 1.85+) с целями `aarch64-linux-android` и `x86_64-linux-android`:
  `rustup target add aarch64-linux-android x86_64-linux-android`.
- JDK 21 и Android SDK:
  - platform `android-36`
  - build-tools `36.1.0`
  - NDK `29.0.14206865`
  - опционально: эмулятор и `system-images;android-36;default;x86_64`

Пути тулчейнов по умолчанию:

```
~/.local/share/toolchains/jdk-21
~/.local/share/toolchains/android-sdk
```

Переопределяются переменными `JAVA_HOME`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`,
`ANDROID_NDK_HOME`, `GPUI_MOBILE_DIR`, `AUTARK_BUILD_DIR`.

Тяжёлые сборки запускаются с `nice -n 19 ionice -c3` и ограниченным `CARGO_BUILD_JOBS`. Промежуточные файлы остаются в `$HOME/.cache/agent-work/` (переопределяется `AUTARK_BUILD_DIR` и `AUTARK_PKG_BUILD_DIR`).

## Шаги

```sh
# 1. Закреплённая версия gpui-mobile (Java-адаптеры и Rust-зависимость)
python3 tools/fetch_deps.py

# 2. Тесты хоста
cargo test --workspace --exclude autark

# 3. Пакеты (для каждой архитектуры; повторить с --arch x86_64)
AUTARK_PACKAGE_BASE_URL=https://github.com/Cheviiot/autark/releases/download/packages-v1 \
  python3 tools/package_build.py --arch aarch64 \
  --packages ncurses,bash,coreutils,busybox,tar,gzip,less,nano,htop,jq,ripgrep,fd-find,bat,eza,zoxide,starship,autark,opencode

# 4. Нативные библиотеки для APK (libautark.so и шим exec)
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-apk

# 5. Bootstrap-архив, встраиваемый в APK
python3 tools/build_bootstrap.py --arch aarch64

# 6. APK (переиспользует собранный Rust при --skip-rust)
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-rust
# -> dist/autark-release-arm64-v8a.apk
```

Для локальной подписи `build_android.py` сам создаёт keystore в `~/.cache/agent-work/build/autark/signing/local.keystore`. Для релизов задайте:

```
AUTARK_KEYSTORE=/path/release.keystore
AUTARK_KEYSTORE_PASSWORD=…
AUTARK_KEY_ALIAS=autark
AUTARK_KEY_PASSWORD=…
```

## Проверка на эмуляторе

```sh
emulator -avd autark_api36 -no-window -gpu lavapipe -no-snapshot &
adb wait-for-device
adb install -r dist/autark-release-x86_64.apk
adb shell am start -n io.github.cheviiot.autark/.AutarkActivity
```

Debug-сборки значительно больше и могут упираться в вызовы Vulkan debug utils, не поддерживаемые llvmpipe; на эмуляторе используйте `--profile release`.

## Подписанный индекс

```sh
python3 tools/update_index.py --key-file /secure/index.key.b64 \
  --key-id autark-2026 --out index/stable.json
target/release/autark-pkg verify-index --input index/stable.json
```

## Тесты

- `cargo test --workspace --exclude autark` запускает модульные тесты core, runtime, exec-шима, пакетного менеджера, MCP-сервера (хендшейк, инструменты, ресурсы, запуск команд и IPC через mock-сокет) и SSH, а также `crates/autark-ssh/tests/live.rs`, который поднимает временный локальный `sshd` (если доступен) и проверяет exec, SFTP (загрузка/скачивание/список/переименование/удаление), TOFU `known_hosts` и проброс порта.
- Ручная проверка `autark mcp`: подайте на stdin строки JSON-RPC (`initialize`, `tools/list`, `tools/call` с `autark_status` или `autark_run_command`) и проверьте JSON-ответы в stdout; отладочный лог включается `AUTARK_MCP_DEBUG=1` (пишется в stderr).
- Для Android-крейта приложения — кросс-проверка:
  `cargo check --target aarch64-linux-android -p autark --lib` с переменными NDK clang, как в `tools/build_android.py`.
- `python3 tools/crate_farm.py` автоматически отбирает популярные binary-крейты из crates.io и генерирует рецепты; `tools/farm_workspace.py` собирает их Cargo-workspace’ами с общим target-кэшем; `tools/publish_packages.py` загружает архивы из `index/stable.json` в `packages-v1`, сверяя SHA-256 с digest’ами GitHub.
- Визуально проверяйте экраны на реальном устройстве или эмуляторе в портретной и альбомной ориентациях: безопасные зоны, вырез камеры, русские подписи и отсутствие обрезки кнопок.
