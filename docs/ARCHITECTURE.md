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

`crates/autark/src/app.rs` хранит состояние приложения: `AutarkApp` владеет конфигурацией, путями, реестром тем, рабочими столами, панелями, инструментами «Файлы»/SSH/«Пакеты», меню, модалками, полями ввода и фоновым каналом сообщений. `views.rs` собирает активный инструмент, экранную клавиатуру, меню, модальные окна и уведомления. Безопасные зоны платформы (`window.insets().safe_area`) учитываются для контента, клавиатуры, меню, модальных окон и уведомлений.

Меню открывается кнопкой `☰` в полосе вкладок терминала и в заголовках инструментов. Это полноэкранный модальный слой с затемнённым фоном: в портрете — одна колонка с подсказками, в альбомной ориентации — две равные колонки (действия и клавиатура слева, инструменты и рабочие пространства справа), а при высоте окна меньше 400 px включается компактный dense-режим. Все кнопки, вкладки, строки списков и карточки строятся как `Stateful<Div>` со стабильными `id`, поэтому используют штатные `on_click`, `hover` и `active`-состояния GPUI, а прокрутка не вызывает случайных нажатий.

Визуальный язык — компактная квадратная моноширинная система, рассчитанная на AMOLED: `ui.rs` задаёт токены `space`/`size`/`font`, палитру и компоненты (кнопки, шапки, поля, бейджи, пустые состояния), тема по умолчанию `autark-oled` использует чистый чёрный фон, почти чёрные поверхности, тонкие рамки 1 px и синий акцент. Остальные темы меняют только палитру. Весь видимый текст интерфейса и CLI — на русском языке. Точные размеры, высоты, отступы, состояния и адаптивные пороги описаны в [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md): базовый контрол 40 px, строки списков 40–44 px, шапки 48 px, шрифты 10–16 px с межстрочным интервалом 1.35/1.2. В альбомной ориентации меню и «Настройки» показывают две колонки, «Темы» — две колонки карточек, детали пакета — справа 360 px.

### Нативное Linux-превью

`crates/autark/src/preview.rs` собирается как отдельный бинарник `autark-preview` (только Linux, зависимость `gpui-pre-linux` с features `wayland`/`x11` подключена под `cfg(target_os = "linux")`). Бинарник переиспользует весь UI-крейт: `AutarkApp`, рендер, терминал и инструменты; Android-бинарник и JNI-мост остаются в `lib.rs` под `cfg(target_os = "android")`.

`bootstrap::prepare_native` создаёт каталоги и dotfiles по умолчанию без распаковки APK-bootstrap. `terminal::resolve_shell_program` на Linux ищет оболочку в `$PREFIX/bin`, затем в host `PATH`; на Android используется только префикс. Профиль превью изолирован (`AUTARK_PREVIEW_PROFILE` или `~/.cache/agent-work/scratch/autark/ui-profile`): `<profile>/prefix` и `<profile>/home`. `tools/run_ui.py` запускает окно на текущем рабочем столе или под отдельным Xvfb со скриншотом и убирает за собой процесс/дисплей. На Linux SAF, вибрация и буфер обмена — заглушки; системная клавиатура/IME не проверяются. Подробности запуска и ограничения — в [BUILDING.md](BUILDING.md#нативная-разработка-ui-на-linux-без-эмулятора).

Инструменты:

- **Файлы** (`files_tool.rs`, `fsops.rs`): две панели; `FileLocation` — локальный путь, SFTP или дерево документов Android SAF. Вызовы SAF идут через `AutarkStorage.java` по JNI (`platform.rs`). Архивы `.zip` и детерминированные `.tar.zst`; распаковка отклоняет обход путей и абсолютные пути.
- **SSH** (`ssh_tool.rs` + `autark-ssh`): профили и туннели в `~/.config/autark/ssh.toml`; ключи Ed25519 OpenSSH в `~/.config/autark/ssh/keys`; `known_hosts` работает по принципу доверия при первой встрече и отклоняет подмену ключа узла.
- **Пакеты** (`packages_tool.rs` + `autark-pkg`): GUI и CLI вызывают один `PkgManager`. См. [PACKAGING.md](PACKAGING.md).
- **Настройки/Темы** (`settings_tool.rs`, `themes_tool.rs`): редактируют конфигурацию и переключают тему на лету; применение темы записывает `~/.config/autark/theme.toml` и `theme.env`, чтобы shell-инструменты (starship, bat, eza и др.) следовали палитре интерфейса.

## MCP и локальный IPC

Нативный MCP-сервер встроен в CLI: `autark mcp` (`crates/autark-mcp`) читает JSON-RPC 2.0 из stdin и пишет ответы в stdout. Сервер реализует классический MCP-хендшейк (`initialize`, `notifications/initialized`, `tools/list`, `tools/call`, `resources/list`, `resources/read`, `prompts/list`) и работает без внешних MCP-библиотек. Инструменты охватывают среду и пакеты (`autark_status`, `autark_doctor`, `autark_run_command`, `autark_packages_*`), конфигурацию и темы, файлы в `~`/префиксе, SSH/SFTP, а также управление запущенным GUI-приложением.

Интеграция с OpenCode включается автоматически. При запуске приложение создаёт управляемый фрагмент `~/.config/autark/opencode.json` с локальным MCP-сервером `autark` (`protocol: legacy`, прямой список инструментов) и не трогает пользовательские `~/.config/opencode/opencode.json(c)`. `autark-runtime::build_shell_env` выставляет `OPENCODE_CONFIG` на этот фрагмент, поэтому OpenCode, запущенный из любого терминала Autark, объединяет его со своей конфигурацией и подключает сервер сразу.

Живым приложением управляет локальный Unix-сокет `$PREFIX/tmp/autark-ipc.sock` (права 0600, приватный каталог приложения). GUI-поток слушает его в отдельном потоке (`crates/autark/src/ipc.rs`), а запросы передаёт в UI через существующий канал `AppMessage::Ipc`, поэтому состояние меняется в UI-потоке GPUI. IPC-методы: `state`, `open_tool`, `reload_config`, `files_open`, `packages_refresh`, `terminal_new_tab`, `terminal_split`, `terminal_close`, `terminal_send`, `terminal_read`. MCP-клиент (`autark_core::ipc::call_app`) подключается к сокету на каждый вызов; если приложение не запущено, GUI-инструменты возвращают понятную ошибку, а остальные инструменты работают headless.

## Android-обёртка

Android-часть намеренно минимальна:

- `AndroidManifest.xml` объявляет одну `AutarkActivity` (полный экран, без фиксированной ориентации, API 36) и разрешения интернета/вибрации.
- `AutarkActivity.java` наследует `GpuiInputActivity` из закреплённой версии gpui-mobile, скрывает системные панели и предоставляет небольшие JNI-хелперы (каталоги, версия SDK, буфер обмена, выбор дерева SAF).
- `AutarkStorage.java` реализует список/импорт/экспорт/создание/переименование/удаление SAF только средствами `DocumentsContract`.
- Gradle, AndroidX, Kotlin, Compose, Material и WebView не используются. `tools/build_android.py` напрямую вызывает `aapt2`, `javac`, `d8`, `zip`, `zipalign -P 16 4` и `apksigner`.

## Первый запуск

`bootstrap.rs` проверяет `$PREFIX/.autark-bootstrap-v3`. При обновлении APK bootstrap версии 3 синхронизирует базовый userland: новые базовые пакеты извлекаются из встроенного архива, старая база установленных пакетов сохраняется в `installed.json.pre-bootstrap-v2`, а пользовательские пакеты поверх базы переносятся в новую `installed.json` без потери записей. Если базовая версия уже актуальна, обновляются только `bin/autark`, `bin/pkg` и `lib/libautark-exec.so`. Если маркера нет, он читает `assets/bootstrap-<arch>.tar.zst` из APK (собирается `tools/build_bootstrap.py` из базовых пакетов), безопасно распаковывает его через `autark-pkg` и создаёт файлы по умолчанию в `~/.config/autark` и `$HOME`, а также начальную базу установленных пакетов `var/lib/autark/installed.json`. Шрифты загружаются из `$PREFIX/share/fonts` в Cosmic Text при старте.
