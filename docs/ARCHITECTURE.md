# Архитектура Autark

Autark — единое рабочее пространство Rust, из которого собираются Android-приложение, пакет CLI для окружения и переиспользуемые библиотеки runtime, пакетного менеджера и SSH.

## Модель запуска

Android запрещает прямой запуск файлов из приватного каталога приложения (W^X). Поэтому Autark запускает каждый нативный бинарник через

```
/system/bin/linker64 /data/user/0/io.github.cheviiot.autark/files/usr/bin/<программа> [аргументы...]
```

с `LD_PRELOAD=$PREFIX/lib/libautark-exec.so` и `LD_LIBRARY_PATH=$PREFIX/lib`. Шим перехватывает `execve`, `execv`, `execvp`, `execvpe`, `fexecve`, `posix_spawn`/`posix_spawnp`, разбирает shebang (`#!/usr/bin/env bash` и т. п.) и переписывает запуск через `linker64`, сохраняя `LD_PRELOAD` и `LD_LIBRARY_PATH` для дочерних процессов. После запуска `AT_EXECFN` и `/proc/self/exe` указывают на `linker64`, поэтому утилиты, определяющие себя по имени исполняемого файла, должны использовать fallback на `argv[0]` (см. `recipes/coreutils/01-android-linker64-execfn.patch`).

`autark-runtime` открывает PTY (`posix_openpt`/`grantpt`/`unlockpt`), делает `fork`, создаёт сессию и управляющий терминал (`setsid`, `TIOCSCTTY`), выставляет окружение и размер окна и наблюдает за процессом. Интерфейс получает вывод и события завершения через каналы.

## Терминальный движок

`crates/autark/src/terminal.rs` оборачивает `alacritty_terminal::term::Term` с VTE-процессором и прокси событий. Каждая панель владеет движком терминала; вкладки и разделения представлены деревом `PaneNode` внутри `Workspace`. `terminal_view.rs` рисует ячейки через GPUI text shaping, поддерживает прокрутку, выделение и заголовки OSC; `keyboard_view.rs` рисует встроенную клавиатуру и кодирует клавиши в байты терминала через `autark-core::keyboard` (модификаторы, режим application cursor и т. д.).

## Интерфейс

`crates/autark/src/app.rs` хранит состояние приложения: `AutarkApp` владеет конфигурацией, путями, реестром тем, рабочими столами, панелями, инструментами «Файлы»/SSH/«Пакеты», меню, модалками, полями ввода и фоновым каналом сообщений. `views.rs` собирает активный инструмент, экранную клавиатуру, виджет Λ, меню, модальные окна и уведомления. Безопасные зоны платформы (`window.insets().safe_area`) учитываются для контента, клавиатуры, виджета и меню.

Визуальный язык — компактная квадратная моноширинная система, рассчитанная на AMOLED: `ui.rs` задаёт общие компоненты, тема по умолчанию `autark-oled` использует чистый чёрный фон, почти чёрные поверхности, тонкие рамки и синий акцент. Остальные темы меняют только палитру. Весь видимый текст интерфейса и CLI — на русском языке.

Инструменты:

- **Файлы** (`files_tool.rs`, `fsops.rs`): две панели; `FileLocation` — локальный путь, SFTP или дерево документов Android SAF. Вызовы SAF идут через `AutarkStorage.java` по JNI (`platform.rs`). Архивы `.zip` и детерминированные `.tar.zst`; распаковка отклоняет обход путей и абсолютные пути.
- **SSH** (`ssh_tool.rs` + `autark-ssh`): профили и туннели в `~/.config/autark/ssh.toml`; ключи Ed25519 OpenSSH в `~/.config/autark/ssh/keys`; `known_hosts` работает по принципу доверия при первой встрече и отклоняет подмену ключа узла.
- **Пакеты** (`packages_tool.rs` + `autark-pkg`): GUI и CLI вызывают один `PkgManager`. См. [PACKAGING.md](PACKAGING.md).
- **Настройки/Темы** (`settings_tool.rs`, `themes_tool.rs`): редактируют конфигурацию и переключают тему на лету; применение темы записывает `~/.config/autark/theme.toml` и `theme.env`, чтобы shell-инструменты (starship, bat, eza и др.) следовали палитре интерфейса.

## Android-обёртка

Android-часть намеренно минимальна:

- `AndroidManifest.xml` объявляет одну `AutarkActivity` (полный экран, без фиксированной ориентации, API 36) и разрешения интернета/вибрации.
- `AutarkActivity.java` наследует `GpuiInputActivity` из закреплённой версии gpui-mobile, скрывает системные панели и предоставляет небольшие JNI-хелперы (каталоги, версия SDK, буфер обмена, выбор дерева SAF).
- `AutarkStorage.java` реализует список/импорт/экспорт/создание/переименование/удаление SAF только средствами `DocumentsContract`.
- Gradle, AndroidX, Kotlin, Compose, Material и WebView не используются. `tools/build_android.py` напрямую вызывает `aapt2`, `javac`, `d8`, `zip`, `zipalign -P 16 4` и `apksigner`.

## Первый запуск

`bootstrap.rs` проверяет `$PREFIX/.autark-bootstrap-v1`. Если маркера нет, он читает `assets/bootstrap-<arch>.tar.zst` из APK (собирается `tools/build_bootstrap.py` из базовых пакетов), безопасно распаковывает его через `autark-pkg` и создаёт файлы по умолчанию в `~/.config/autark` и `$HOME`, а также начальную базу установленных пакетов `var/lib/autark/installed.json`. Шрифты загружаются из `$PREFIX/share/fonts` в Cosmic Text при старте.
