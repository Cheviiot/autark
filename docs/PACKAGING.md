# Формат пакетов, репозиторий и подписи

## Архивы

Каждый пакет — детерминированный `.tar.zst`, собираемый `tools/package_build.py` по рецепту из `recipes/<name>/`. Пути относительны префикса устройства `/data/user/0/io.github.cheviiot.autark/files/usr`. Метаданные записываются в `index/fragments/<name>-<arch>.json`:

```json
{
  "name": "bash",
  "version": "5.2.37",
  "revision": 1,
  "description": "Командная оболочка GNU Bash",
  "license": "GPL-3.0-or-later",
  "arch": "aarch64",
  "deps": ["ncurses>=6.5"],
  "size": 1344700,
  "download_size": 518637,
  "sha256": "…",
  "url": "https://github.com/Cheviiot/autark/releases/download/packages-v1/bash-5.2.37-1-aarch64.tar.zst"
}
```

Рецепты — TOML-файлы с источниками (URL + SHA-256), зависимостями, архитектурами, типом сборки (`script`, `cargo`, `workspace-cargo`), патчами и пост-скриптом. `package_build.py` скачивает и проверяет источники в кэш agent-work, кросс-компилирует NDK clang, раскладывает файлы во временное дерево, копирует `license_files` в `share/doc/<name>/` и создаёт архив. Общий sysroot `sysroot-<arch>` обновляется из уже собранных фрагментов.

В репозитории более 500 пакетов. Базовый набор входит в bootstrap-архив (17 пакетов): `ncurses`, `bash`, `coreutils`, `busybox`, `tar`, `gzip`, `less`, `nano`, `htop`, `jq`, `ripgrep`, `fd-find`, `bat`, `eza`, `zoxide`, `starship`, `autark`. Дополнительно доступны:

- `opencode` 2.5.1 — нативная ARM64-сборка AI-агента из `bd-loser/opencode-bionic` (только `aarch64`; бинарник self-contained, упакован из `.deb` апстрима).
- 238 пакетов-апплетов BusyBox (`sed`, `awk`, `find`, `vi`, `wget`, `nc`, `ping`, `diff`, `patch`, `xz`, `unzip` и др.) с архитектурой `any`: каждый содержит символическую ссылку `bin/<applet> -> busybox` и зависит от `busybox>=1.37.0`.
- Более 250 консольных утилит из crates.io, отобранных `tools/crate_farm.py` (популярные binary-крейты разных категорий); лицензии и исходники указаны в рецептах и фрагментах. Массовая сборка выполняется через Cargo-workspace (`tools/farm_workspace.py`) с общим target-кэшем для каждой архитектуры.

Типы сборки в `tools/package_build.py`: `script`, `cargo`, `workspace-cargo` и `busybox-applet`. Для архитектуры `any` архив не привязан к ABI и используется на обеих платформах.

URL индекса: `https://raw.githubusercontent.com/Cheviiot/autark/main/index/stable.json`.

## Подпись индекса

`index/stable.json` — конверт с подписью Ed25519:

```json
{
  "schema": 1,
  "key_id": "autark-2026",
  "payload": { "repository": "autark", "channel": "stable", "packages": [ … ] },
  "signature": "base64…"
}
```

Открытый ключ (встроен в `autark-pkg`):

```
key_id    autark-2026
public    FE6/kvi5/P0uYPuRV4QwdEcB90vZBSqp30Xo3S153X4=
```

Генерация:

```sh
python3 tools/update_index.py \
  --key-file /secure/path/index.key.b64 \
  --key-id autark-2026 \
  --out index/stable.json
```

Проверка: `autark-pkg verify-index --input index/stable.json`. Приватный ключ — 32-байтовое зерно Ed25519 в base64 или 64 hex-символа; передаётся CI через секрет `AUTARK_INDEX_KEY` и никогда не коммитится.

## Поведение клиента

`PkgManager` (`crates/autark-pkg`):

1. Загружает индекс (https/http/file), проверяет подпись и `key_id`, кэширует для работы офлайн.
2. Разрешает запросы (`имя`, `имя@версия`, ограничения версий) через `resolvo`, учитывая конфликты, `provides` и обратные зависимости при удалении.
3. Скачивает архивы с прогрессом (до 20 обновлений на архив), проверяет SHA-256, безопасно распаковывает, при необходимости запускает пост-скрипты и атомарно применяет файлы через журнал и резервные копии в `var/lib/autark/txn`. Транспортные сбои и временные HTTP-статусы (408/425/429/5xx) повторяются до 6 раз с паузами 0,5–3 с и таймаутами соединения/чтения 12/45 с; ответы 4xx не повторяются, частичный файл удаляется перед повтором.
4. Обновляет `var/lib/autark/installed.json`. При прерывании `pkg repair` / кнопка «починить» восстанавливает резервные копии или завершает транзакцию.

## Сборка пакетов

```sh
# одна архитектура
python3 tools/package_build.py --arch aarch64 \
  --packages ncurses,bash,coreutils,busybox,tar,gzip,less,nano,htop,jq,ripgrep,fd-find,bat,eza,zoxide,starship,autark,opencode

# архитектурно-независимые апплеты BusyBox
python3 tools/package_build.py --arch any --packages sed,awk,find,vi,wget

# массовая сборка утилит из crates.io
python3 tools/crate_farm.py --prepare-only --pool 120 --min-downloads 100
python3 tools/farm_workspace.py --names-file names.txt --arches aarch64,x86_64 --chunk 24 --jobs 5 --out farm.jsonl

# публикация всех архивов из индекса в GitHub Release
python3 tools/publish_packages.py --release packages-v1

# URL для релиза
AUTARK_PACKAGE_BASE_URL=https://github.com/Cheviiot/autark/releases/download/packages-v1 \
  python3 tools/package_build.py --arch aarch64 --packages …
```

Bootstrap-архивы собираются из базового набора:

```sh
python3 tools/build_bootstrap.py --arch aarch64
```

Создаётся `android/app/src/main/assets/bootstrap-aarch64.tar.zst` с базовыми пакетами, шрифтами, `lib/libautark-exec.so` и начальной базой установленных пакетов.
