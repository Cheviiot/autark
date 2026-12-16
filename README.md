# Autark

**Красивая. Нативная. Независимая.** Нативная Unix-среда на Rust для Android 16+, в духе [Omarchy](https://github.com/basecamp/omarchy): цельная, быстрая, удобная с клавиатуры и полностью под вашим контролем.

Autark превращает Android-устройство в автономную терминальную рабочую станцию — без root, proot, контейнеров, эмуляции, WebView, Compose и Material Design. Интерфейс рисуется нативно через [GPUI Mobile](https://github.com/itsbalamurali/gpui-mobile) поверх Vulkan/wgpu, ядро терминала — `alacritty_terminal`, а все инструменты (Файлы, SSH, Пакеты, Настройки, Темы) написаны на Rust в этом репозитории. Интерфейс полностью на русском языке, учитывает безопасные зоны экрана и плавно анимирован (с уважением системного `reduce motion`).

Для разработки интерфейса без эмулятора Android `crates/autark` собирается ещё и как нативный Linux-бинарник `autark-preview` (GPUI поверх Wayland/X11) — см. [docs/BUILDING.md](docs/BUILDING.md#нативная-разработка-ui-на-linux-без-эмулятора).

<p align="center">
  <img src="docs/screenshots/terminal.png" width="30%" alt="Терминал Autark со встроенной клавиатурой">
  <img src="docs/screenshots/files.png" width="30%" alt="Файловый менеджер с двумя панелями">
  <img src="docs/screenshots/packages.png" width="30%" alt="Менеджер пакетов">
</p>
<p align="center">
  <img src="docs/screenshots/settings.png" width="30%" alt="Настройки">
  <img src="docs/screenshots/themes.png" width="30%" alt="Темы">
  <img src="docs/screenshots/ssh.png" width="30%" alt="Ключи SSH">
</p>

## Возможности

- **Android 16 (API 36), ARM64 и x86_64**, выравнивание страниц 16 КБ, тема по умолчанию **Autark OLED** (чистый чёрный фон, квадратные элементы); ещё 24 темы из Omarchy мгновенно меняют палитру терминала, интерфейса и окружение оболочки.
- **Единая дизайн-система.** Токены отступов, высот, радиусов и типографики в `ui.rs`; кнопки 40 px, строки 40–44 px, шапки 48 px, модальные окна, меню и экраны собраны из общих компонентов с состояниями hover/pressed/selected/disabled. Полная спецификация размеров и раскладок — в [docs/DESIGN_SYSTEM.md](docs/DESIGN_SYSTEM.md).
- **Плавные анимации.** Короткие переходы экранов и клавиатуры, появление и закрытие меню, модальных окон и уведомлений, смена вкладок SSH и деталей пакетов, пульсация загрузки и бегущая полоса прогресса скачивания (токены и кривые — в `motion.rs`). При включённом системном `reduce motion` анимации не проигрываются: интерфейс сразу показывает конечное состояние.
- **Настоящий Unix без root.** Встроенный bootstrap распаковывает в приватный префикс приложения `bash`, `ncurses`, `uutils coreutils`, `busybox`, `tar`, `gzip`, `less`, `nano`, `htop`, `jq`, `ripgrep`, `fd`, `bat`, `eza`, `zoxide`, `starship` и CLI `autark`. Бинарники запускаются через `/system/bin/linker64` с небольшим `LD_PRELOAD`-шимом (`libautark-exec.so`), который обеспечивает работу `execve`/`posix_spawn`, shebang и `env -S` из данных приложения.
- **Большой каталог пакетов (500+ на каждой архитектуре).** Помимо базового набора доступны 238 пакетов-апплетов BusyBox (`sed`, `awk`, `find`, `vi`, `wget`, `nc`, `ping`, `diff`, `patch`, `xz`, `unzip` и др.) и сотни популярных консольных утилит из crates.io (`opencode`, `inferno`, `comrak`, `hyperfine`, `pastel`, `jql` и др.). Установка одной командой: `pkg install opencode` (ARM64) или `pkg install sed awk find`.
- **opencode.** Нативная ARM64-сборка AI-агента [opencode](https://github.com/bd-loser/opencode-bionic) (Bionic, без proot/glibc) доступна как пакет `opencode` для `aarch64`: `pkg install opencode`, запуск — `opencode` или `opencode serve`.
- **Нативный MCP-сервер для OpenCode.** `autark mcp` — встроенный в Autark MCP-сервер (JSON-RPC 2.0 поверх stdio, без внешних SDK). Приложение создаёт управляемый фрагмент `~/.config/autark/opencode.json` и передаёт его OpenCode через `OPENCODE_CONFIG`, поэтому `opencode`, запущенный из терминала Autark, сразу подключает сервер `autark` и его инструменты без правки пользовательской конфигурации: состояние среды и приложения, команды в окружении Autark, файлы, пакеты, настройки и темы, терминалы и инструменты GUI, SSH/SFTP. Ресурсы: `autark://status`, `autark://config`, `autark://themes`, `autark://packages/installed`, `autark://app/state`, `autark://opencode/config`.
- **Собственный PTY и процессы.** `posix_openpt` + `fork` + `setsid` + `TIOCSCTTY` в `autark-runtime`; сессии, разделения, вкладки, рабочие столы, прокрутка, выделение и копирование/вставка — на Rust.
- **Встроенная экранная клавиатура.** Английская и русская раскладки (TOML) с адаптивной геометрией: в портрете — 6 рядов с отдельным рядом стрелок и частых символов `- / _ |`, shift/backspace по краям буквенного ряда; в альбоме — компактные 5 рядов со стрелками в верхнем ряду и быстрыми символами в нижнем. Слой `?123` даёт все цифры и печатные ASCII-символы одним нажатием без Shift; слой `доп.` — F1–F12, навигацию, буфер обмена, `super`, системную клавиатуру и быстрые команды. Модификаторы различают одно нажатие (armed) и фиксацию (locked), есть автоповтор, вибрация, прозрачность, высота для портрета/альбома и кнопка `⌨` в полосе вкладок терминала для быстрого показа/скрытия.
- **Файлы.** Две независимые панели: локальное хранилище, деревья Android SAF и SFTP. Копирование/перенос между панелями, переименование/удаление/создание папок, архивы `.zip` и `.tar.zst`, показ скрытых файлов.
- **SSH и SFTP.** Чистый Rust (`russh`): ключи Ed25519, профили в `~/.config/autark/ssh.toml`, `known_hosts` с доверием при первой встрече, интерактивные сессии, локальные туннели, SFTP и CLI.
- **Подписанный менеджер пакетов.** CLI `autark`/`pkg` и GUI «Пакеты» используют общее ядро: индекс с подписью Ed25519 и встроенным открытым ключом, разрешение зависимостей `resolvo`, детерминированные `.tar.zst` с проверкой SHA-256, транзакции с журналом, резервными копиями и откатом `починить`, обновление и удаление.
- **Всё — файлы.** Конфигурация в `~/.config/autark/`, темы в TOML, рецепты пакетов в Git (`recipes/`), подписанный индекс `index/stable.json`, архивы пакетов — в GitHub Releases (`packages-v1`). Серверного API или VPS нет.

## Установка

Скачайте APK для своего устройства со страницы [Releases](https://github.com/Cheviiot/autark/releases):

- `autark-0.6.0-arm64-v8a.apk` — телефоны и планшеты (ARM64).
- `autark-0.6.0-x86_64.apk` — эмуляторы и устройства x86_64.

APK подписан и выровнен по страницам 16 КБ. При первом запуске Autark распаковывает встроенный bootstrap (несколько секунд), создаёт конфигурацию по умолчанию и открывает готовую оболочку.

Минимальная версия: **Android 16 (API 36)**. Требуется Vulkan (в эмуляторе работает `-gpu lavapipe`).

## Использование

- Кнопка **☰** в полосе вкладок терминала и в заголовках инструментов открывает единое меню: новая вкладка, разделить вправо/вниз, закрыть панель, инструменты, клавиатура и рабочие столы. В альбомной ориентации меню, «Настройки» и «Темы» раскладываются в две колонки; при низкой высоте меню уплотняется, на узких экранах подсказки скрываются, а панели инструментов и списки переносятся.
- **Терминал:** клавиши встроенной клавиатуры, `ctrl`/`alt`/`shift` (один тап — armed для одного нажатия, два — фиксация), `super` — в слое `доп.`; `⇧`/`⌫` обрамляют третий буквенный ряд, стрелки и `- / _ |` всегда под рукой (в портрете — отдельный ряд, в альбоме — верхний/нижний ряды), `?123` — все символы и цифры напрямую, `доп.` — F-клавиши, навигация, буфер, системная клавиатура и быстрые команды, `EN`/`RU` — раскладка, `⌨` в полосе вкладок — скрыть/показать клавиатуру.
- **Пакеты** — из GUI или оболочки:

  ```sh
  pkg refresh                 # загрузить и проверить подписанный индекс
  pkg search ripgrep
  pkg install nano            # разрешить зависимости и установить транзакционно
  pkg upgrade                 # обновить установленные пакеты
  pkg remove <имя>
  pkg repair                  # откатить прерванную транзакцию
  autark status               # сведения об окружении
  autark doctor               # проверка состояния среды
  ```

- **SSH:**

  ```sh
  autark ssh keys generate work
  autark ssh keys list
  autark ssh connect work             # интерактивная оболочка (профиль из ~/.config/autark/ssh.toml)
  autark ssh tunnel web               # локальный туннель
  autark sftp ls work /srv
  autark sftp put work ./file.bin /srv/file.bin
  ```

  GUI SSH создаёт ключи, редактирует профили, запускает туннели и подключает профиль во вкладке терминала; «Файлы» работают с SFTP.

- **MCP и OpenCode.** Установите `opencode` (`pkg install opencode`) и запустите его в терминале Autark — MCP-сервер `autark` подключится автоматически:

  ```sh
  autark mcp                    # запустить нативный MCP-сервер вручную (stdio)
  opencode mcp list             # проверить, что сервер autark подключён
  ```

  Фрагмент конфигурации OpenCode находится в `~/.config/autark/opencode.json` (переменная `OPENCODE_CONFIG`, задаётся оболочкой Autark). Сервер объединяет инструменты `autark_status`, `autark_doctor`, `autark_run_command`, `autark_files_*`, `autark_packages_*`, `autark_config_*`, `autark_themes_list`/`autark_theme_set`, `autark_open_tool`, `autark_terminal_*`, `autark_files_open`, `autark_ssh_*`, `autark_sftp_*`. Управление GUI идёт через локальный IPC-сокет в приватном префиксе (`$PREFIX/tmp/autark-ipc.sock`, режим 0600) и требует запущенного приложения Autark.

## Состав репозитория

| Путь | Назначение |
| --- | --- |
| `crates/autark-core` | Пути, конфигурация, состояние UI, темы TOML (встроенная коллекция), раскладки и модификаторы клавиатуры |
| `crates/autark-runtime` | PTY/процессы через `linker64`, окружение оболочки |
| `crates/autark-exec` | `LD_PRELOAD`-шим `libautark-exec.so` |
| `crates/autark-pkg` | Подписанный индекс, проверка Ed25519, `resolvo`, транзакции, архивы, HTTP(s)/file-клиент |
| `crates/autark-ssh` | SSH-профили/ключи/TOFU `known_hosts`, сессии, туннели, SFTP |
| `crates/autark-mcp` | Нативный MCP-сервер (`autark mcp`): инструменты, ресурсы, JSON-RPC 2.0 поверх stdio |
| `crates/autark-cli` | Команды `autark`, `pkg` и `autark mcp` |
| `crates/autark` | Приложение GPUI Mobile: терминал, клавиатура, меню, Файлы, SSH, Пакеты, Настройки, Темы, JNI-мост, bootstrap; нативный Linux-бинарник `autark-preview` для разработки интерфейса |
| `android/` | Минимальный Android-проект: манифест, ресурсы, Java-адаптеры (`AutarkActivity`, `AutarkStorage`) — без Gradle/AndroidX |
| `recipes/` | Рецепты 500+ пакетов: базовые (bash, ncurses, coreutils, busybox, tar, gzip, less, nano, htop, jq, ripgrep, fd-find, bat, eza, zoxide, starship, autark), `opencode`, 238 апплетов BusyBox и утилиты из crates.io |
| `themes/` | 24 темы из Omarchy + `autark-oled.toml` |
| `config/default/` | `config.toml`, `bashrc`, `starship.toml`, раскладки EN/RU |
| `index/` | Фрагменты `fragments/*.json` и подписанный `stable.json` |
| `tools/` | Python-инструменты сборки (APK, пакеты, bootstrap, подпись индекса, импорт тем, загрузка зависимостей, `crate_farm.py`/`farm_workspace.py` для массовой сборки утилит из crates.io, `publish_packages.py` для публикации архивов) и `run_ui.py` для нативного Linux-превью UI |
| `docs/` | Архитектура, дизайн-система (`DESIGN_SYSTEM.md`), формат пакетов и сборка |

## Сборка из исходников

Подробности в [docs/BUILDING.md](docs/BUILDING.md). Кратко:

```sh
python3 tools/fetch_deps.py                       # закреплённая копия gpui-mobile в external/
cargo test --workspace --exclude autark           # тесты хоста
cargo build -p autark --bin autark-preview         # нативное Linux-превью UI
python3 tools/run_ui.py --fresh --demo            # окно превью на текущем Wayland/X11
python3 tools/run_ui.py --headless --screenshot ui.png --size 412x915 --fresh --demo
python3 tools/package_build.py --arch aarch64 \
  --packages ncurses,bash,coreutils,busybox,tar,gzip,less,nano,htop,jq,ripgrep,fd-find,bat,eza,zoxide,starship,autark,opencode
python3 tools/package_build.py --arch any --packages sed,awk,find,vi,wget
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-apk
python3 tools/build_bootstrap.py --arch aarch64
python3 tools/build_android.py --profile release --abis arm64-v8a --skip-rust
```

GitHub Actions проверяет тесты хоста и кросс-сборку под `aarch64`/`x86_64`, а также умеет собирать пакеты, bootstrap и APK для релизов.

## Безопасность и доверие

- **Пакеты:** архивы проверяются по SHA-256 из подписанного индекса; подпись Ed25519 (`key_id = autark-2026`, открытый ключ `FE6/kvi5/P0uYPuRV4QwdEcB90vZBSqp30Xo3S153X4=`) проверяется при каждом обновлении и установке. Закрытый ключ хранится только в секретах GitHub Actions и офлайн у владельца.
- **SSH:** ключи не покидают `~/.config/autark/ssh/keys`; ключи узлов закрепляются при первом подключении, несовпадение отклоняется.
- **Архивы:** обход путей и выход по ссылкам запрещены при распаковке bootstrap и пакетов.
- **APK:** релизные сборки подписываются ключом проекта и проверяются `apksigner`; нативные библиотеки слинкованы с выравниванием 16 КБ (`max-page-size=16384`).

## Состояние и ограничения

- Нативное Linux-превью (`autark-preview`, `tools/run_ui.py`) проверено под изолированным Xvfb в портретных (412×915, 320×640) и альбомных (915×412, 640×360) размерах: меню и анимации его открытия/закрытия, экранная клавиатура 0.6.0 (EN/RU, полный и компактный режимы, слой символов и `доп.`, armed/locked модификаторы, ввод стрелками, скрытие/показ кнопкой `⌨`), «Файлы» (создание папки из модального окна с экранной клавиатурой), SSH (создание ключа, профиля и туннеля), «Пакеты» (загрузка подписанного индекса с GitHub, установка `bash` с зависимостью `ncurses`, удаление, обновление по локальному подписанному индексу, «обновить всё» и «восстановить»), «Настройки», «Темы» и переключение тем на лету; промежуточные кадры анимаций меню, экранов, модальных окон, toast, вкладок SSH, деталей пакета и полосы прогресса проверены по скриншотам. Превью использует отдельный профиль и host-оболочку, когда Android-префикс пуст; SAF, вибрация и буфер обмена на Linux — заглушки. Это инструмент разработки UI, а не Linux-сборка продукта.
- Проверено на реальном ARM64-устройстве (Android 16): bootstrap, терминал и оболочка, встроенная русская клавиатура, меню, «Файлы», «Пакеты», «Настройки», русский интерфейс и отступы под вырез камеры (сборка до добавления новых пакетов и MCP).
- Проверено на эмуляторе Android 16 (API 36) x86_64 с Vulkan llvmpipe: APK 0.5.0 установлен на чистый профиль приложения — bootstrap распаковал 17 базовых пакетов, открылись терминал, меню с `v0.5.0` и «Настройки» с учётом безопасных зон. В предыдущих сборках 0.4.x на эмуляторе также проверялись обновление существующего префикса с сохранением `installed.json` (резервная копия `installed.json.pre-bootstrap-v2`), работа `tar`/`gzip`/`jq`/`less`/`nano`/`htop`, SFTP к локальному OpenSSH, `autark mcp` (хендшейк MCP 2025-11-25, `tools/list`, `autark_status`, `autark_doctor`, `autark_run_command`, файлы, конфигурация/темы, пакеты) и локальный IPC с запущенным приложением. В 0.5.0 загрузка индекса и архивов повторяется до 6 раз при временных TLS/сетевых сбоях с паузами 0.5–3 с и таймаутами 12/45 с; прогресс скачивания показывается в логе пакетов; установка, удаление, обновление и восстановление пакетов проверены в нативном превью на том же `PkgManager` и UI-слое. В 0.6.0 переработана экранная клавиатура (полный 6-рядный и компактный 5-рядный режимы, прямые стрелки и `- / _ |`, все ASCII-символы без Shift, отличимые armed/locked модификаторы, кнопка `⌨` в полосе вкладок) — проверено в нативном превью 412×915, 320×640 и 640×360 для EN/RU.
- APK 0.6.0 для `arm64-v8a` и `x86_64` собраны с release-подписью (APK Signature Scheme v3) и выравниванием 16 КБ; запуск ARM64-сборки на реальном телефоне не проверялся — телефон недоступен.
- Автоматическая конфигурация OpenCode (`~/.config/autark/opencode.json`, формат `mcp.servers`, `protocol: legacy`, `codemode: false`) проверена на соответствие схеме OpenCode V2 и провайдеру MCP на эмуляторе; запуск самого бинарника `opencode` (только ARM64) на устройстве не проверялся.
- Статические (не PIE) бинарники Android не поддерживаются: пакеты собираются как PIE и запускаются через `linker64`.
- Пакет `opencode` доступен только для `aarch64` (upstream не собирает x86_64). Готовый бинарник opencode-bionic 2.5.1 слинкован с выравниванием сегментов 4 КБ; на устройствах с 16-КБ страницами памяти он может не запуститься (для пересборки нужен апстрим-пайплайн bun-termux).
- SFTP в «Файлах» работает с профилями по ключу; профили с паролем запрашивают пароль в терминале при интерактивном SSH.
- Непроверенное явно указано в примечаниях к релизу.

## Лицензия

Autark распространяется по лицензии [Apache License 2.0](LICENSE). Сторонние компоненты и атрибуция перечислены в [NOTICE](NOTICE). Темы Omarchy — MIT, Дэвид Хайнемайер Ханссон; JetBrains Mono Nerd Font — SIL Open Font License 1.1.
