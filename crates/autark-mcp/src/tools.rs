//! MCP tools and resources for Autark.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use autark_core::config::write_atomic;
use autark_core::ipc::{self, IpcError};
use autark_core::{AutarkPaths, Config, ThemeRegistry};
use autark_pkg::{InstalledDb, PkgManager, Progress, VersionKey};
use autark_runtime::{build_shell_env, plan_launch};
use autark_ssh::{AuthMethod, SshConfig, SshPaths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

pub struct ToolOutcome {
    pub text: String,
    pub is_error: bool,
}

impl ToolOutcome {
    pub fn json(value: Value) -> Self {
        Self {
            text: serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
            is_error: false,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            text: message.into(),
            is_error: true,
        }
    }
}

pub struct ToolDef {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

impl ToolDef {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": self.input_schema,
            "annotations": {
                "title": self.title,
                "readOnlyHint": self.read_only,
                "destructiveHint": self.destructive,
                "idempotentHint": self.idempotent,
                "openWorldHint": self.open_world,
            }
        })
    }
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

fn str_prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn bool_prop(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}

fn uint_prop(desc: &str) -> Value {
    json!({"type": "integer", "minimum": 1, "description": desc})
}

pub fn tool_defs() -> Vec<ToolDef> {
    use std::iter::once;
    let mut tools = Vec::new();
    tools.push(ToolDef {
        name: "autark_status",
        title: "Статус Autark",
        description: "Сведения о среде Autark (версия, архитектура, префикс, дом, тема, установленные пакеты) и о запущенном приложении: активный инструмент, рабочие столы, вкладки и терминалы. Используйте первым для знакомства с окружением.",
        input_schema: obj(json!({}), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_doctor",
        title: "Диагностика Autark",
        description: "Проверка окружения Autark: каталоги, конфигурация, оболочка, шим exec, темы, база пакетов, транзакции и IPC приложения.",
        input_schema: obj(json!({}), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_config_get",
        title: "Получить конфигурацию",
        description: "Прочитать ~/.config/autark/config.toml в виде JSON (настройки интерфейса, терминала, клавиатуры, файлов и пакетов).",
        input_schema: obj(json!({}), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_config_update",
        title: "Изменить конфигурацию",
        description: "Обновить настройки Autark, передав частичный JSON-объект в формате config.toml (например {\"general\":{\"font_size\":13.0},\"terminal\":{\"scrollback\":20000}}). Объекты объединяются рекурсивно; конфигурация нормализуется и сохраняется, запущенное приложение перезагружается.",
        input_schema: obj(json!({
            "patch": {"type": "object", "description": "Частичный JSON конфигурации Autark"}
        }), &["patch"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_themes_list",
        title: "Список тем",
        description: "Показать встроенные и пользовательские темы Autark.",
        input_schema: obj(json!({}), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_theme_set",
        title: "Установить тему",
        description: "Переключить тему Autark по slug, записать theme.env и применить тему в запущенном приложении.",
        input_schema: obj(json!({"slug": str_prop("Slug темы, например tokyo-night или autark-oled")}), &["slug"]),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_packages_list",
        title: "Список пакетов",
        description: "Показать пакеты: установленные (mode=installed), доступные в индексе (mode=available) или доступные обновления (mode=upgradable). Поддерживает фильтр query и limit.",
        input_schema: obj(json!({
            "mode": {"type": "string", "enum": ["installed", "available", "upgradable"], "description": "Что показать (по умолчанию installed)"},
            "query": str_prop("Подстрока имени или описания"),
            "limit": uint_prop("Максимум записей (по умолчанию 200, до 1000)")
        }), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_package_show",
        title: "Сведения о пакете",
        description: "Показать метаданные пакета из подписанного индекса и статус установки.",
        input_schema: obj(json!({"name": str_prop("Имя пакета")}), &["name"]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_packages_refresh",
        title: "Обновить индекс пакетов",
        description: "Загрузить и проверить подписанный индекс Autark.",
        input_schema: obj(json!({}), &[]),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_packages_install",
        title: "Установить пакеты",
        description: "Разрешить зависимости и транзакционно установить пакеты по спецификациям name, name@version или name>=version.",
        input_schema: obj(json!({
            "packages": {"type": "array", "items": {"type": "string"}, "description": "Спецификации пакетов"}
        }), &["packages"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_packages_upgrade",
        title: "Обновить пакеты",
        description: "Обновить все установленные пакеты или только перечисленные.",
        input_schema: obj(json!({
            "packages": {"type": "array", "items": {"type": "string"}, "description": "Необязательный список имён; пусто — обновить всё"}
        }), &[]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_packages_remove",
        title: "Удалить пакеты",
        description: "Удалить пакеты транзакционно. Обычно отказывает, если от пакета зависят другие; force=true удаляет принудительно.",
        input_schema: obj(json!({
            "packages": {"type": "array", "items": {"type": "string"}},
            "force": bool_prop("Игнорировать зависимые пакеты")
        }), &["packages"]),
        read_only: false,
        destructive: true,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_run_command",
        title: "Выполнить команду",
        description: "Выполнить shell-команду в окружении Autark (через настроенную оболочку, PATH префикса, linker64/шим на Android) и вернуть stdout, stderr и код выхода.",
        input_schema: obj(json!({
            "command": str_prop("Команда для оболочки"),
            "cwd": str_prop("Рабочий каталог (~, относительный от дома или абсолютный)"),
            "timeout_secs": uint_prop("Таймаут в секундах (по умолчанию 60, до 300)"),
            "max_bytes": uint_prop("Максимум байт stdout и stderr (по умолчанию 262144)")
        }), &["command"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_files_list",
        title: "Список файлов",
        description: "Показать содержимое каталога в домашнем каталоге Autark или по абсолютному пути. Относительные пути считаются от ~.",
        input_schema: obj(json!({
            "path": str_prop("Каталог (по умолчанию ~)"),
            "show_hidden": bool_prop("Показывать скрытые файлы")
        }), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_read",
        title: "Прочитать файл",
        description: "Прочитать текстовый файл из каталогов Autark (или вернуть base64 для бинарного). Размер ограничен max_bytes.",
        input_schema: obj(json!({
            "path": str_prop("Путь к файлу"),
            "max_bytes": uint_prop("Максимум байт (по умолчанию 262144, до 4194304)")
        }), &["path"]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_write",
        title: "Записать файл",
        description: "Записать текстовый файл (атомарно, создавая родительские каталоги) или дописать в конец при append=true.",
        input_schema: obj(json!({
            "path": str_prop("Путь к файлу"),
            "content": str_prop("Содержимое"),
            "append": bool_prop("Дописать в конец вместо перезаписи")
        }), &["path", "content"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_mkdir",
        title: "Создать каталог",
        description: "Создать каталог и недостающих родителей.",
        input_schema: obj(json!({"path": str_prop("Путь каталога")}), &["path"]),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_copy",
        title: "Копировать файл или каталог",
        description: "Рекурсивно скопировать файл или каталог.",
        input_schema: obj(
            json!({
                "from": str_prop("Исходный путь"),
                "to": str_prop("Целевой путь"),
                "overwrite": bool_prop("Перезаписать существующую цель")
            }),
            &["from", "to"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_move",
        title: "Переместить файл или каталог",
        description: "Переименовать или переместить файл/каталог (с копированием между файловыми системами).",
        input_schema: obj(json!({
            "from": str_prop("Исходный путь"),
            "to": str_prop("Целевой путь"),
            "overwrite": bool_prop("Перезаписать существующую цель")
        }), &["from", "to"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_remove",
        title: "Удалить файл или каталог",
        description: "Удалить файл, ссылку или каталог. Для непустого каталога нужен recursive=true. Корень, домашний каталог и префикс удалить нельзя.",
        input_schema: obj(json!({
            "path": str_prop("Путь"),
            "recursive": bool_prop("Удалить каталог со всем содержимым")
        }), &["path"]),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_files_open",
        title: "Открыть файл в приложении",
        description: "Переключить приложение Autark на инструмент «Файлы» и открыть каталог или файл в левой/правой панели.",
        input_schema: obj(json!({
            "path": str_prop("Каталог или файл"),
            "pane": {"type": "integer", "enum": [0, 1], "description": "Панель: 0 левая, 1 правая"}
        }), &["path"]),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_open_tool",
        title: "Открыть инструмент Autark",
        description: "Переключить запущенное приложение Autark на инструмент: terminal, files, ssh, packages, settings или themes.",
        input_schema: obj(json!({
            "tool": {"type": "string", "enum": ["terminal", "files", "ssh", "packages", "settings", "themes"]}
        }), &["tool"]),
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_terminal_new_tab",
        title: "Новая вкладка терминала",
        description: "Открыть новую вкладку терминала с оболочкой Autark в запущенном приложении.",
        input_schema: obj(json!({}), &[]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_terminal_split",
        title: "Разделить терминал",
        description: "Разделить активную панель терминала в запущенном приложении: direction=right (вправо) или down (вниз).",
        input_schema: obj(json!({
            "direction": {"type": "string", "enum": ["right", "down"], "description": "Направление разделения"}
        }), &["direction"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_terminal_close",
        title: "Закрыть терминал",
        description: "Закрыть активную панель (target=pane, по умолчанию) или активную вкладку (target=tab).",
        input_schema: obj(json!({
            "target": {"type": "string", "enum": ["pane", "tab"], "description": "Что закрыть"}
        }), &[]),
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_terminal_send",
        title: "Ввод в терминал",
        description: "Отправить текст в панель терминала запущенного приложения. По умолчанию после текста отправляется Enter (submit=true).",
        input_schema: obj(json!({
            "text": str_prop("Текст для отправки"),
            "pane": uint_prop("ID панели (по умолчанию активная)"),
            "submit": bool_prop("Отправить Enter после текста (по умолчанию true)")
        }), &["text"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_terminal_read",
        title: "Прочитать экран терминала",
        description: "Вернуть текст последних строк экрана/прокрутки панели терминала запущенного приложения, PID, заголовок и статус выхода.",
        input_schema: obj(json!({
            "pane": uint_prop("ID панели (по умолчанию активная)"),
            "lines": uint_prop("Сколько последних строк вернуть (по умолчанию 60, до 500)"),
            "include_scrollback": bool_prop("Учитывать историю прокрутки (по умолчанию true)")
        }), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_ssh_profiles",
        title: "SSH-профили",
        description: "Показать настроенные SSH-профили, туннели и ключи Autark.",
        input_schema: obj(json!({}), &[]),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    });
    tools.push(ToolDef {
        name: "autark_ssh_exec",
        title: "Команда по SSH",
        description: "Выполнить команду на удалённом узле через SSH-профиль Autark (профили с ключом; парольные требуют терминал).",
        input_schema: obj(json!({
            "profile": str_prop("ID, имя или хост профиля"),
            "command": str_prop("Команда на удалённом узле")
        }), &["profile", "command"]),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_sftp_list",
        title: "Список SFTP",
        description: "Показать удалённый каталог через SFTP-профиль Autark.",
        input_schema: obj(
            json!({
                "profile": str_prop("ID, имя или хост профиля"),
                "path": str_prop("Удалённый путь (по умолчанию домашний)")
            }),
            &["profile"],
        ),
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_sftp_download",
        title: "Скачать по SFTP",
        description: "Скачать файл с удалённого узла в локальный каталог Autark.",
        input_schema: obj(
            json!({
                "profile": str_prop("ID, имя или хост профиля"),
                "remote": str_prop("Удалённый файл"),
                "local": str_prop("Локальный путь (по умолчанию имя файла в ~)")
            }),
            &["profile", "remote"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    tools.push(ToolDef {
        name: "autark_sftp_upload",
        title: "Загрузить по SFTP",
        description: "Загрузить локальный файл на удалённый узел через SFTP-профиль Autark.",
        input_schema: obj(
            json!({
                "profile": str_prop("ID, имя или хост профиля"),
                "local": str_prop("Локальный файл"),
                "remote": str_prop("Удалённый путь")
            }),
            &["profile", "local", "remote"],
        ),
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: true,
    });
    let _ = once(());
    tools
}

pub fn tool_defs_json() -> Value {
    Value::Array(tool_defs().iter().map(ToolDef::to_json).collect())
}

pub fn resource_defs() -> Value {
    json!([
        {"uri": "autark://status", "name": "Статус Autark", "description": "Среда Autark и состояние запущенного приложения", "mimeType": "application/json"},
        {"uri": "autark://config", "name": "Конфигурация Autark", "description": "Текущий config.toml в JSON", "mimeType": "application/json"},
        {"uri": "autark://themes", "name": "Темы Autark", "description": "Встроенные и пользовательские темы", "mimeType": "application/json"},
        {"uri": "autark://packages/installed", "name": "Установленные пакеты", "description": "База установленных пакетов", "mimeType": "application/json"},
        {"uri": "autark://app/state", "name": "Состояние приложения", "description": "Активный инструмент, рабочие столы, вкладки и терминалы", "mimeType": "application/json"},
        {"uri": "autark://opencode/config", "name": "Конфигурация OpenCode", "description": "Управляемый Autark фрагмент конфигурации OpenCode с MCP-сервером", "mimeType": "application/json"}
    ])
}

pub fn read_resource(paths: &AutarkPaths, uri: &str) -> Result<(String, String), String> {
    let value = match uri {
        "autark://status" => status_json(paths)?,
        "autark://config" => {
            let cfg = Config::load(paths).map_err(|e| e.to_string())?;
            json!({"path": paths.config_file(), "config": cfg})
        }
        "autark://themes" => themes_json(paths)?,
        "autark://packages/installed" => {
            let db = InstalledDb::load(&paths.installed_db()).map_err(|e| e.to_string())?;
            json!({"path": paths.installed_db(), "packages": db.packages})
        }
        "autark://app/state" => app_state_json(paths),
        "autark://opencode/config" => {
            let path = autark_core::opencode::config_path(paths);
            let content = fs::read_to_string(&path).ok();
            json!({
                "path": path,
                "configured": content.is_some(),
                "content": content,
                "mcp_command": autark_core::opencode::mcp_command(paths),
            })
        }
        other => return Err(format!("неизвестный ресурс {other:?}")),
    };
    Ok((
        "application/json".into(),
        serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?,
    ))
}

// ── Helpers ──────────────────────────────────────────────────────────────────

pub fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        other => other,
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("не указан строковый параметр {key}"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn opt_u64(args: &Value, key: &str, default: u64) -> u64 {
    args.get(key).and_then(Value::as_u64).unwrap_or(default)
}

fn str_list(args: &Value, key: &str, required: bool) -> Result<Vec<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) if !required => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| format!("параметр {key} должен быть массивом строк"))?;
                if !s.trim().is_empty() {
                    out.push(s.to_string());
                }
            }
            Ok(out)
        }
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(vec![s.clone()]),
        Some(_) | None => Err(format!("не указан параметр {key}")),
    }
}

pub fn resolve_path(paths: &AutarkPaths, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("пустой путь".into());
    }
    if raw.contains('\0') {
        return Err("путь содержит NUL".into());
    }
    if raw == "~" {
        return Ok(paths.home.clone());
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return Ok(paths.home.join(rest));
    }
    if raw.starts_with('~') {
        return Err("поддерживается только ~ и ~/путь".into());
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(paths.home.join(path))
    }
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn app_state_json(paths: &AutarkPaths) -> Value {
    match ipc::call_app(paths, "state", json!({}), Duration::from_millis(900)) {
        Ok(state) => state,
        Err(IpcError::NotRunning(reason)) => json!({"running": false, "reason": reason}),
        Err(err) => json!({"running": false, "error": err.to_string()}),
    }
}

fn notify_app(paths: &AutarkPaths, method: &str, params: Value) -> bool {
    matches!(
        ipc::call_app(paths, method, params, Duration::from_secs(8)),
        Ok(_)
    )
}

fn status_json(paths: &AutarkPaths) -> Result<Value, String> {
    let config = Config::load(paths).unwrap_or_default();
    let (themes, _) = ThemeRegistry::load(&paths.themes_dir());
    let theme = themes.resolve(&config.general.theme);
    let installed = InstalledDb::load(&paths.installed_db())
        .map(|db| db.packages.len())
        .unwrap_or(0);
    let opencode_path = autark_core::opencode::config_path(paths);
    Ok(json!({
        "version": autark_core::VERSION,
        "arch": arch_name(),
        "prefix": paths.prefix,
        "home": paths.home,
        "shell": config.general.shell,
        "theme": {"slug": theme.slug, "name": theme.name},
        "installed_packages": installed,
        "app": app_state_json(paths),
        "opencode": {
            "config_path": opencode_path,
            "configured": opencode_path.is_file(),
            "mcp_command": autark_core::opencode::mcp_command(paths),
        }
    }))
}

// ── Tool dispatch ─────────────────────────────────────────────────────────────

pub fn call_tool(paths: &AutarkPaths, name: &str, args: &Value) -> ToolOutcome {
    let args = if args.is_null() { &json!({}) } else { args };
    let result = match name {
        "autark_status" => status_json(paths).map(ToolOutcome::json),
        "autark_doctor" => doctor_json(paths).map(ToolOutcome::json),
        "autark_config_get" => config_get_json(paths).map(ToolOutcome::json),
        "autark_config_update" => config_update(paths, args).map(ToolOutcome::json),
        "autark_themes_list" => themes_json(paths).map(ToolOutcome::json),
        "autark_theme_set" => theme_set(paths, args).map(ToolOutcome::json),
        "autark_packages_list" => packages_list(paths, args).map(ToolOutcome::json),
        "autark_package_show" => package_show(paths, args).map(ToolOutcome::json),
        "autark_packages_refresh" => packages_refresh(paths).map(ToolOutcome::json),
        "autark_packages_install" => packages_install(paths, args).map(ToolOutcome::json),
        "autark_packages_upgrade" => packages_upgrade(paths, args).map(ToolOutcome::json),
        "autark_packages_remove" => packages_remove(paths, args).map(ToolOutcome::json),
        "autark_run_command" => run_command(paths, args).map(ToolOutcome::json),
        "autark_files_list" => files_list(paths, args).map(ToolOutcome::json),
        "autark_files_read" => files_read(paths, args).map(ToolOutcome::json),
        "autark_files_write" => files_write(paths, args).map(ToolOutcome::json),
        "autark_files_mkdir" => files_mkdir(paths, args).map(ToolOutcome::json),
        "autark_files_copy" => files_copy(paths, args, false).map(ToolOutcome::json),
        "autark_files_move" => files_copy(paths, args, true).map(ToolOutcome::json),
        "autark_files_remove" => files_remove(paths, args).map(ToolOutcome::json),
        "autark_files_open" => files_open(paths, args).map(ToolOutcome::json),
        "autark_open_tool" => app_action(paths, "open_tool", args.clone()).map(ToolOutcome::json),
        "autark_terminal_new_tab" => {
            app_action(paths, "terminal_new_tab", json!({})).map(ToolOutcome::json)
        }
        "autark_terminal_split" => {
            app_action(paths, "terminal_split", args.clone()).map(ToolOutcome::json)
        }
        "autark_terminal_close" => {
            app_action(paths, "terminal_close", args.clone()).map(ToolOutcome::json)
        }
        "autark_terminal_send" => {
            app_action(paths, "terminal_send", args.clone()).map(ToolOutcome::json)
        }
        "autark_terminal_read" => {
            app_action(paths, "terminal_read", args.clone()).map(ToolOutcome::json)
        }
        "autark_ssh_profiles" => ssh_profiles(paths).map(ToolOutcome::json),
        "autark_ssh_exec" => ssh_exec(paths, args).map(ToolOutcome::json),
        "autark_sftp_list" => sftp_list(paths, args).map(ToolOutcome::json),
        "autark_sftp_download" => sftp_download(paths, args).map(ToolOutcome::json),
        "autark_sftp_upload" => sftp_upload(paths, args).map(ToolOutcome::json),
        other => Err(format!("неизвестный инструмент {other:?}")),
    };
    match result {
        Ok(outcome) => outcome,
        Err(err) => ToolOutcome::error(err),
    }
}

fn app_action(paths: &AutarkPaths, method: &str, params: Value) -> Result<Value, String> {
    ipc::call_app(paths, method, params, Duration::from_secs(20)).map_err(|err| match err {
        IpcError::NotRunning(_) => {
            "приложение Autark не запущено (нет IPC-сокета); откройте Autark и повторите"
                .to_string()
        }
        other => other.to_string(),
    })
}

// ── Doctor ───────────────────────────────────────────────────────────────────

fn doctor_json(paths: &AutarkPaths) -> Result<Value, String> {
    let mut checks = Vec::new();
    let mut check = |name: &str, ok: bool, detail: String| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    };
    check(
        "префикс",
        paths.prefix.is_dir(),
        display_path(&paths.prefix),
    );
    check("дом", paths.home.is_dir(), display_path(&paths.home));
    let shim = paths.lib_dir().join("libautark-exec.so");
    check("шим exec", shim.is_file(), display_path(&shim));
    let cfg = Config::load(paths);
    check(
        "конфигурация",
        cfg.is_ok(),
        match &cfg {
            Ok(c) => format!("тема={} оболочка={}", c.general.theme, c.general.shell),
            Err(err) => err.to_string(),
        },
    );
    let cfg = cfg.unwrap_or_default();
    let shell = paths.bin_dir().join(&cfg.general.shell);
    check("оболочка", shell.is_file(), display_path(&shell));
    let cli = paths.bin_dir().join("autark");
    check("autark CLI", cli.is_file(), display_path(&cli));
    let (registry, errors) = ThemeRegistry::load(&paths.themes_dir());
    check(
        "темы",
        errors.is_empty(),
        format!(
            "доступно {}; ошибок пользователя {}",
            registry.len(),
            errors.len()
        ),
    );
    let db = InstalledDb::load(&paths.installed_db());
    check(
        "база пакетов",
        db.is_ok(),
        match db {
            Ok(d) => format!("установлено {}", d.packages.len()),
            Err(err) => err.to_string(),
        },
    );
    let active = autark_pkg::txn::active_transaction(paths).is_some();
    check(
        "транзакции",
        !active,
        if active {
            "есть прерванная транзакция — выполните `autark pkg repair`".into()
        } else {
            "чисто".into()
        },
    );
    let probe = paths.home.join(".autark-write-test");
    let writable = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    check("запись в дом", writable, display_path(&paths.home));
    let opencode = autark_core::opencode::config_path(paths);
    check(
        "OpenCode MCP-конфигурация",
        opencode.is_file(),
        display_path(&opencode),
    );
    let app_running = matches!(
        ipc::call_app(paths, "state", json!({}), Duration::from_millis(300)),
        Ok(_)
    );
    let all_ok = checks.iter().all(|c| c["ok"].as_bool().unwrap_or(false));
    Ok(json!({
        "ok": all_ok,
        "checks": checks,
        "app_running": app_running,
    }))
}

// ── Config & themes ──────────────────────────────────────────────────────────

fn config_get_json(paths: &AutarkPaths) -> Result<Value, String> {
    let cfg = Config::load(paths).map_err(|e| e.to_string())?;
    Ok(json!({"path": paths.config_file(), "config": cfg}))
}

fn deep_merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match base_map.get_mut(key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        deep_merge(existing, value);
                    }
                    _ => {
                        base_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, patch) => *base = patch.clone(),
    }
}

fn config_update(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let patch = args
        .get("patch")
        .ok_or_else(|| "не указан объект patch".to_string())?;
    if !patch.is_object() {
        return Err("patch должен быть JSON-объектом".into());
    }
    let old = Config::load(paths).map_err(|e| e.to_string())?;
    let mut value = serde_json::to_value(&old).map_err(|e| e.to_string())?;
    deep_merge(&mut value, patch);
    let mut cfg: Config =
        serde_json::from_value(value).map_err(|e| format!("некорректная конфигурация: {e}"))?;
    cfg.normalize();
    cfg.save(paths).map_err(|e| e.to_string())?;
    let theme_changed = old.general.theme != cfg.general.theme;
    if theme_changed {
        let (registry, _) = ThemeRegistry::load(&paths.themes_dir());
        let theme = registry.resolve(&cfg.general.theme);
        theme
            .apply_to_environment(paths)
            .map_err(|e| e.to_string())?;
    }
    let app_reloaded = notify_app(paths, "reload_config", json!({}));
    Ok(json!({
        "path": paths.config_file(),
        "config": cfg,
        "theme_changed": theme_changed,
        "app_reloaded": app_reloaded,
    }))
}

fn themes_json(paths: &AutarkPaths) -> Result<Value, String> {
    let cfg = Config::load(paths).unwrap_or_default();
    let (registry, errors) = ThemeRegistry::load(&paths.themes_dir());
    let themes: Vec<Value> = registry
        .list()
        .into_iter()
        .map(|theme| {
            json!({
                "slug": theme.slug,
                "name": theme.name,
                "mode": theme.mode,
                "dark": theme.is_dark(),
                "active": theme.slug == cfg.general.theme,
            })
        })
        .collect();
    Ok(json!({"active": cfg.general.theme, "themes": themes, "errors": errors}))
}

fn theme_set(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let slug = arg_str(args, "slug")?;
    let (registry, _) = ThemeRegistry::load(&paths.themes_dir());
    let Some(theme) = registry.get(slug) else {
        return Err(format!(
            "неизвестная тема {slug:?}; выполните autark_themes_list"
        ));
    };
    let mut cfg = Config::load(paths).map_err(|e| e.to_string())?;
    cfg.general.theme = theme.slug.clone();
    cfg.save(paths).map_err(|e| e.to_string())?;
    theme
        .apply_to_environment(paths)
        .map_err(|e| e.to_string())?;
    let app_reloaded = notify_app(paths, "reload_config", json!({}));
    Ok(json!({
        "theme": {"slug": theme.slug, "name": theme.name, "mode": theme.mode},
        "app_reloaded": app_reloaded,
    }))
}

// ── Packages ─────────────────────────────────────────────────────────────────

fn manager(paths: &AutarkPaths) -> PkgManager {
    PkgManager::new(paths.clone(), arch_name())
}

fn package_meta_json(
    meta: &autark_pkg::PackageMeta,
    installed: Option<&autark_pkg::InstalledPackage>,
) -> Value {
    json!({
        "name": meta.name,
        "version": meta.version,
        "revision": meta.revision,
        "description": meta.description,
        "license": meta.license,
        "homepage": meta.homepage,
        "arch": meta.arch,
        "size": meta.size,
        "download_size": meta.download_size,
        "deps": meta.deps.iter().map(|d| d.to_string()).collect::<Vec<_>>(),
        "installed": installed.map(|p| format!("{}-{}", p.version, p.revision)),
    })
}

fn packages_list(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let mode = opt_str(args, "mode").unwrap_or("installed");
    let query = opt_str(args, "query")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let limit = opt_u64(args, "limit", 200).clamp(1, 1000) as usize;
    let mgr = manager(paths);
    let matches = |name: &str, description: &str| {
        query.is_empty()
            || name.to_ascii_lowercase().contains(&query)
            || description.to_ascii_lowercase().contains(&query)
    };
    match mode {
        "installed" => {
            let db = mgr.installed().map_err(|e| e.to_string())?;
            let mut packages: Vec<_> = db
                .packages
                .values()
                .filter(|p| matches(&p.name, &p.description))
                .collect();
            packages.sort_by(|a, b| a.name.cmp(&b.name));
            let total = packages.len();
            let out: Vec<Value> = packages
                .into_iter()
                .take(limit)
                .map(|p| {
                    json!({
                        "name": p.name,
                        "version": p.version,
                        "revision": p.revision,
                        "description": p.description,
                        "license": p.license,
                        "arch": p.arch,
                        "files": p.files.len(),
                    })
                })
                .collect();
            Ok(json!({"mode": mode, "total": total, "packages": out}))
        }
        "available" => {
            let index = mgr.load_index(true).map_err(|e| e.to_string())?;
            let installed = mgr.installed().map_err(|e| e.to_string())?;
            use std::collections::BTreeMap;
            let mut latest: BTreeMap<String, &autark_pkg::PackageMeta> = BTreeMap::new();
            for pkg in index.for_arch(&mgr.arch) {
                let replace = match latest.get(&pkg.name) {
                    Some(cur) => {
                        VersionKey::parse(&pkg.version) > VersionKey::parse(&cur.version)
                            || (VersionKey::parse(&pkg.version) == VersionKey::parse(&cur.version)
                                && pkg.revision > cur.revision)
                    }
                    None => true,
                };
                if replace {
                    latest.insert(pkg.name.clone(), pkg);
                }
            }
            let mut rows: Vec<_> = latest
                .into_values()
                .filter(|p| matches(&p.name, &p.description))
                .collect();
            rows.sort_by(|a, b| a.name.cmp(&b.name));
            let total = rows.len();
            let out: Vec<Value> = rows
                .into_iter()
                .take(limit)
                .map(|p| package_meta_json(p, installed.get(&p.name)))
                .collect();
            Ok(json!({"mode": mode, "total": total, "packages": out}))
        }
        "upgradable" => {
            let index = mgr.load_index(true).map_err(|e| e.to_string())?;
            let ups = mgr.upgradable(&index).map_err(|e| e.to_string())?;
            let mut rows: Vec<_> = ups
                .into_iter()
                .filter(|(old, new)| matches(&new.name, &new.description) || matches(&old.name, ""))
                .collect();
            rows.sort_by(|a, b| a.1.name.cmp(&b.1.name));
            let total = rows.len();
            let out: Vec<Value> = rows
                .into_iter()
                .take(limit)
                .map(|(old, new)| {
                    let mut v = package_meta_json(&new, Some(&old));
                    v["installed_version"] = json!(old.version);
                    v
                })
                .collect();
            Ok(json!({"mode": mode, "total": total, "packages": out}))
        }
        other => Err(format!(
            "неизвестный режим {other:?}; используйте installed, available или upgradable"
        )),
    }
}

fn package_show(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let name = arg_str(args, "name")?;
    let mgr = manager(paths);
    let index = mgr.load_index(true).map_err(|e| e.to_string())?;
    let Some(meta) = index.find(name, &mgr.arch) else {
        return Err(format!(
            "пакет {name:?} не найден в индексе для архитектуры {}",
            mgr.arch
        ));
    };
    let installed = mgr.installed().map_err(|e| e.to_string())?;
    let inst = installed.get(name);
    let mut value = package_meta_json(meta, inst);
    value["status"] = json!(match inst {
        Some(p) if p.version == meta.version && p.revision == meta.revision => "установлен",
        Some(_) => "доступно обновление",
        None => "не установлен",
    });
    Ok(value)
}

fn packages_refresh(paths: &AutarkPaths) -> Result<Value, String> {
    let mgr = manager(paths);
    let index = mgr.refresh_index().map_err(|e| e.to_string())?;
    Ok(json!({
        "packages": index.packages.len(),
        "repository": index.repository,
        "channel": index.channel,
        "generated_at": index.generated_at,
        "architectures": index.architectures,
    }))
}

fn progress_line(progress: Progress) -> Option<String> {
    match progress {
        Progress::Message(m) => Some(m),
        Progress::IndexFetched { packages } => Some(format!("индекс: пакетов {packages}")),
        Progress::Resolving => Some("разрешение зависимостей…".into()),
        Progress::Downloading {
            package,
            done,
            total,
        } => {
            if total > 0 && done >= total {
                Some(format!(
                    "скачано {package} ({})",
                    autark_pkg::human_bytes(done)
                ))
            } else if done == 0 {
                Some(format!("скачивание {package}…"))
            } else {
                None
            }
        }
        Progress::Verifying { package } => Some(format!("проверка {package}…")),
        Progress::Extracting { package } => Some(format!("распаковка {package}…")),
        Progress::Applying { package } => Some(format!("применение {package}…")),
        Progress::Done(msg) => Some(msg),
    }
}

fn packages_install(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let specs = str_list(args, "packages", true)?;
    if specs.is_empty() {
        return Err("список packages пуст".into());
    }
    let mgr = manager(paths);
    let index = mgr.load_index(true).map_err(|e| e.to_string())?;
    let plan = mgr
        .plan_install(&index, &specs, false, false)
        .map_err(|e| e.to_string())?;
    let planned: Vec<Value> = plan
        .actions
        .iter()
        .map(|a| {
            json!({
                "action": match a.kind { autark_pkg::ActionKind::Install => "install", autark_pkg::ActionKind::Upgrade => "upgrade" },
                "package": a.package.name,
                "version": a.package.version,
                "revision": a.package.revision,
                "download_size": a.package.download_size,
            })
        })
        .collect();
    if plan.is_empty() {
        return Ok(
            json!({"planned": planned, "installed": [], "upgraded": [], "message": "всё уже установлено и актуально"}),
        );
    }
    let mut log = Vec::new();
    let mut progress = |p: Progress| {
        if let Some(line) = progress_line(p) {
            if log.len() < 120 {
                log.push(line);
            }
        }
    };
    let report = mgr
        .execute_install(&plan, &mut progress)
        .map_err(|e| e.to_string())?;
    let app_refreshed = notify_app(paths, "packages_refresh", json!({}));
    Ok(json!({
        "planned": planned,
        "installed": report.installed,
        "upgraded": report.upgraded,
        "bytes_downloaded": report.bytes_downloaded,
        "progress": log,
        "app_refreshed": app_refreshed,
    }))
}

fn packages_upgrade(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let specs = str_list(args, "packages", false)?;
    let mgr = manager(paths);
    let index = mgr.load_index(true).map_err(|e| e.to_string())?;
    let plan = if specs.is_empty() {
        mgr.plan_install(&index, &[], true, false)
            .map_err(|e| e.to_string())?
    } else {
        mgr.plan_install(&index, &specs, false, true)
            .map_err(|e| e.to_string())?
    };
    let planned: Vec<Value> = plan
        .actions
        .iter()
        .map(|a| {
            json!({
                "action": match a.kind { autark_pkg::ActionKind::Install => "install", autark_pkg::ActionKind::Upgrade => "upgrade" },
                "package": a.package.name,
                "version": a.package.version,
                "revision": a.package.revision,
            })
        })
        .collect();
    if plan.is_empty() {
        return Ok(
            json!({"planned": planned, "installed": [], "upgraded": [], "message": "все пакеты актуальны"}),
        );
    }
    let mut log = Vec::new();
    let mut progress = |p: Progress| {
        if let Some(line) = progress_line(p) {
            if log.len() < 120 {
                log.push(line);
            }
        }
    };
    let report = mgr
        .execute_install(&plan, &mut progress)
        .map_err(|e| e.to_string())?;
    let app_refreshed = notify_app(paths, "packages_refresh", json!({}));
    Ok(json!({
        "planned": planned,
        "installed": report.installed,
        "upgraded": report.upgraded,
        "bytes_downloaded": report.bytes_downloaded,
        "progress": log,
        "app_refreshed": app_refreshed,
    }))
}

fn packages_remove(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let names = str_list(args, "packages", true)?;
    if names.is_empty() {
        return Err("список packages пуст".into());
    }
    let force = opt_bool(args, "force", false);
    let mgr = manager(paths);
    let mut log = Vec::new();
    let mut progress = |p: Progress| {
        if let Some(line) = progress_line(p) {
            if log.len() < 120 {
                log.push(line);
            }
        }
    };
    let removed = mgr
        .remove(&names, force, &mut progress)
        .map_err(|e| e.to_string())?;
    let app_refreshed = notify_app(paths, "packages_refresh", json!({}));
    Ok(json!({
        "removed": removed,
        "progress": log,
        "app_refreshed": app_refreshed,
    }))
}

// ── Command runner ───────────────────────────────────────────────────────────

fn run_command(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let command = arg_str(args, "command")?.to_string();
    let timeout = Duration::from_secs(opt_u64(args, "timeout_secs", 60).clamp(1, 300));
    let max_bytes = opt_u64(args, "max_bytes", 262_144).clamp(1024, 4 * 1024 * 1024) as usize;
    let config = Config::load(paths).unwrap_or_default();
    let (themes, _) = ThemeRegistry::load(&paths.themes_dir());
    let theme = themes.resolve(&config.general.theme);
    let env = build_shell_env(paths, &theme.env_vars(), cfg!(target_os = "android"));
    let cwd = match opt_str(args, "cwd") {
        Some(raw) => {
            let p = resolve_path(paths, raw)?;
            if !p.is_dir() {
                return Err(format!("рабочий каталог не найден: {}", p.display()));
            }
            p
        }
        None => {
            if paths.home.is_dir() {
                paths.home.clone()
            } else {
                PathBuf::from("/")
            }
        }
    };
    let shell_name = if config.general.shell.trim().is_empty() {
        "bash"
    } else {
        config.general.shell.trim()
    };
    let program = paths.bin_dir().join(shell_name);
    if !program.is_file() {
        return Err(format!(
            "оболочка {} не установлена; установите базовые пакеты",
            program.display()
        ));
    }
    let launch_args = vec![shell_name.to_string(), "-c".to_string(), command];
    let plan = plan_launch(
        &program,
        &launch_args,
        &env,
        &paths.prefix,
        cfg!(target_os = "android"),
    )
    .map_err(|e| format!("не удалось подготовить запуск: {e}"))?;
    run_plan(plan.exec_path, plan.argv, env, cwd, timeout, max_bytes)
}

fn cap_reader<R: Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out.len() < limit {
                        let take = (limit - out.len()).min(n);
                        out.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (out, truncated)
    })
}

fn run_plan(
    exec_path: PathBuf,
    argv: Vec<String>,
    env: std::collections::BTreeMap<String, String>,
    cwd: PathBuf,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Value, String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(&exec_path);
    if !argv.is_empty() {
        cmd.arg0(&argv[0]);
        if argv.len() > 1 {
            cmd.args(&argv[1..]);
        }
    }
    cmd.current_dir(&cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &env {
        cmd.env(key, value);
    }
    unsafe {
        cmd.pre_exec(|| {
            // Separate process group so a timeout kills the whole shell tree.
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("не удалось запустить команду: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "нет stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "нет stderr".to_string())?;
    let out_handle = cap_reader(stdout, max_bytes);
    let err_handle = cap_reader(stderr, max_bytes);

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (stdout, out_truncated) = out_handle.join().unwrap_or_default();
    let (stderr, err_truncated) = err_handle.join().unwrap_or_default();
    let exit_code = status.and_then(|s| s.code());
    let success = status.map(|s| s.success()).unwrap_or(false) && !timed_out;
    Ok(json!({
        "exit_code": exit_code,
        "success": success,
        "timed_out": timed_out,
        "duration_ms": started.elapsed().as_millis() as u64,
        "cwd": cwd,
        "stdout": String::from_utf8_lossy(&stdout),
        "stderr": String::from_utf8_lossy(&stderr),
        "stdout_truncated": out_truncated,
        "stderr_truncated": err_truncated,
    }))
}

// ── Files ────────────────────────────────────────────────────────────────────

fn files_list(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let raw = opt_str(args, "path").unwrap_or("~");
    let dir = resolve_path(paths, raw)?;
    let show_hidden = opt_bool(args, "show_hidden", false);
    let meta = fs::metadata(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} не является каталогом", dir.display()));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let link_meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_symlink = link_meta.file_type().is_symlink();
        let meta = if is_symlink {
            fs::metadata(&path).unwrap_or(link_meta)
        } else {
            link_meta
        };
        let kind = if meta.is_dir() {
            "dir"
        } else if meta.is_file() {
            "file"
        } else {
            "other"
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        entries.push(json!({
            "name": name,
            "path": path,
            "kind": kind,
            "symlink": is_symlink,
            "size": if meta.is_dir() { 0 } else { meta.len() },
            "modified": modified,
        }));
    }
    entries.sort_by(|a, b| {
        let ad = a["kind"] == "dir";
        let bd = b["kind"] == "dir";
        bd.cmp(&ad).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
        })
    });
    Ok(json!({"path": dir, "entries": entries}))
}

fn files_read(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let path = resolve_path(paths, arg_str(args, "path")?)?;
    let max_bytes = opt_u64(args, "max_bytes", 262_144).clamp(1, 4 * 1024 * 1024) as usize;
    let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} является каталогом", path.display()));
    }
    let mut buf = Vec::new();
    File::open(&path)
        .and_then(|f| f.take((max_bytes as u64) + 1).read_to_end(&mut buf))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    let (encoding, content) = match String::from_utf8(buf.clone()) {
        Ok(text) => ("utf-8", text),
        Err(_) => ("base64", B64.encode(&buf)),
    };
    Ok(json!({
        "path": path,
        "size": meta.len(),
        "bytes_read": buf.len(),
        "truncated": truncated,
        "encoding": encoding,
        "content": content,
    }))
}

fn files_write(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let path = resolve_path(paths, arg_str(args, "path")?)?;
    let content = arg_str(args, "content")?;
    let append = opt_bool(args, "append", false);
    if let Ok(meta) = fs::metadata(&path) {
        if meta.is_dir() {
            return Err(format!("{} является каталогом", path.display()));
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if append {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))?;
    } else {
        write_atomic(&path, content.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    Ok(json!({
        "path": path,
        "bytes_written": content.len(),
        "size": size,
        "append": append,
    }))
}

fn files_mkdir(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let path = resolve_path(paths, arg_str(args, "path")?)?;
    fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({"path": path, "created": true}))
}

fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        if dst.exists() || fs::symlink_metadata(dst).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "цель уже существует",
            ));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, dst)?;
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    }
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn files_copy(paths: &AutarkPaths, args: &Value, is_move: bool) -> Result<Value, String> {
    let from = resolve_path(paths, arg_str(args, "from")?)?;
    let to = resolve_path(paths, arg_str(args, "to")?)?;
    let overwrite = opt_bool(args, "overwrite", false);
    if from == to {
        return Ok(json!({"from": from, "to": to, "unchanged": true}));
    }
    if from.is_dir() && to.starts_with(&from) {
        return Err("нельзя копировать или перемещать каталог внутрь себя".into());
    }
    fs::symlink_metadata(&from).map_err(|e| format!("{}: {e}", from.display()))?;
    let target_exists = fs::symlink_metadata(&to).is_ok();
    if target_exists {
        if !overwrite {
            return Err(format!(
                "цель уже существует: {} (укажите overwrite=true)",
                to.display()
            ));
        }
        remove_any(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if is_move {
        match fs::rename(&from, &to) {
            Ok(()) => {}
            Err(_) => {
                copy_recursive(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
                remove_any(&from).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        }
    } else {
        copy_recursive(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(json!({
        "from": from,
        "to": to,
        "action": if is_move { "move" } else { "copy" },
        "overwritten": target_exists,
    }))
}

fn files_remove(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let path = resolve_path(paths, arg_str(args, "path")?)?;
    let recursive = opt_bool(args, "recursive", false);
    if path == Path::new("/") || path == paths.home || path == paths.prefix {
        return Err("нельзя удалить корень, домашний каталог или префикс Autark".into());
    }
    let meta = fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        if recursive {
            fs::remove_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            fs::remove_dir(&path)
                .map_err(|e| format!("{}: {e} (используйте recursive=true)", path.display()))?;
        }
    } else {
        fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(json!({"path": path, "removed": true}))
}

fn files_open(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let raw = arg_str(args, "path")?;
    let path = resolve_path(paths, raw)?;
    let pane = opt_u64(args, "pane", 0).min(1);
    app_action(paths, "files_open", json!({"path": path, "pane": pane}))
}

// ── SSH / SFTP ───────────────────────────────────────────────────────────────

fn ssh_context(paths: &AutarkPaths) -> (SshPaths, SshConfig) {
    let sp = SshPaths::from_paths(paths);
    let cfg = SshConfig::load(&sp);
    (sp, cfg)
}

fn ssh_profiles(paths: &AutarkPaths) -> Result<Value, String> {
    let (sp, cfg) = ssh_context(paths);
    let profiles: Vec<Value> = cfg
        .profiles
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.display_name(),
                "host": p.host,
                "port": p.port,
                "user": p.user,
                "auth": match p.auth { AuthMethod::Key => "key", AuthMethod::Password => "password" },
                "key": p.key,
            })
        })
        .collect();
    let tunnels: Vec<Value> = cfg
        .tunnels
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "name": t.name,
                "profile_id": t.profile_id,
                "local_port": t.local_port,
                "remote_host": t.remote_host,
                "remote_port": t.remote_port,
            })
        })
        .collect();
    let keys: Vec<Value> = autark_ssh::list_keys(&sp)
        .into_iter()
        .map(|k| json!({"name": k.name, "fingerprint": k.fingerprint, "public_key": k.public_key}))
        .collect();
    Ok(json!({"profiles": profiles, "tunnels": tunnels, "keys": keys}))
}

fn ssh_profile_for<'a>(
    cfg: &'a SshConfig,
    query: &str,
) -> Result<&'a autark_ssh::SshProfile, String> {
    let profile = autark_ssh::resolve_profile(cfg, query).map_err(|e| e.to_string())?;
    if profile.auth == AuthMethod::Password {
        return Err("профиль использует пароль; MCP не может запросить пароль — используйте `autark ssh connect` в терминале".into());
    }
    Ok(profile)
}

fn ssh_exec(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let query = arg_str(args, "profile")?;
    let command = arg_str(args, "command")?;
    let (sp, cfg) = ssh_context(paths);
    let profile = ssh_profile_for(&cfg, query)?;
    let result = autark_ssh::block_on(async {
        let conn = autark_ssh::connect_profile(&sp, profile, None)
            .await
            .map_err(|e| e.to_string())?;
        let out = conn.exec(command).await.map_err(|e| e.to_string())?;
        conn.disconnect().await;
        Ok::<_, String>(out)
    })?;
    Ok(json!({
        "profile": profile.id,
        "exit_code": result.exit_code,
        "stdout": String::from_utf8_lossy(&result.stdout),
        "stderr": String::from_utf8_lossy(&result.stderr),
    }))
}

fn sftp_list(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let query = arg_str(args, "profile")?;
    let path_arg = opt_str(args, "path").map(str::to_string);
    let (sp, cfg) = ssh_context(paths);
    let profile = ssh_profile_for(&cfg, query)?;
    let result = autark_ssh::block_on(async {
        let conn = autark_ssh::connect_sftp(&sp, profile, None)
            .await
            .map_err(|e| e.to_string())?;
        let path = match path_arg {
            Some(p) => p,
            None => conn.home().await.map_err(|e| e.to_string())?,
        };
        let entries = conn.list(&path).await.map_err(|e| e.to_string())?;
        Ok::<_, String>((path, entries))
    })?;
    let entries: Vec<Value> = result
        .1
        .into_iter()
        .map(|e| json!({"name": e.name, "path": e.path, "is_dir": e.is_dir, "size": e.size}))
        .collect();
    Ok(json!({"profile": profile.id, "path": result.0, "entries": entries}))
}

fn sftp_download(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let query = arg_str(args, "profile")?;
    let remote = arg_str(args, "remote")?.to_string();
    let local = match opt_str(args, "local") {
        Some(raw) => resolve_path(paths, raw)?,
        None => {
            let name = Path::new(remote.trim_end_matches('/'))
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "download".into());
            paths.home.join(name)
        }
    };
    if let Some(parent) = local.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let (sp, cfg) = ssh_context(paths);
    let profile = ssh_profile_for(&cfg, query)?;
    let bytes = autark_ssh::block_on(async {
        let conn = autark_ssh::connect_sftp(&sp, profile, None)
            .await
            .map_err(|e| e.to_string())?;
        conn.download(&remote, &local)
            .await
            .map_err(|e| e.to_string())
    })?;
    Ok(json!({"profile": profile.id, "remote": remote, "local": local, "bytes": bytes}))
}

fn sftp_upload(paths: &AutarkPaths, args: &Value) -> Result<Value, String> {
    let query = arg_str(args, "profile")?;
    let local = resolve_path(paths, arg_str(args, "local")?)?;
    let remote = arg_str(args, "remote")?.to_string();
    if !local.is_file() {
        return Err(format!("локальный файл не найден: {}", local.display()));
    }
    let (sp, cfg) = ssh_context(paths);
    let profile = ssh_profile_for(&cfg, query)?;
    let bytes = autark_ssh::block_on(async {
        let conn = autark_ssh::connect_sftp(&sp, profile, None)
            .await
            .map_err(|e| e.to_string())?;
        conn.upload(&local, &remote)
            .await
            .map_err(|e| e.to_string())
    })?;
    Ok(json!({"profile": profile.id, "local": local, "remote": remote, "bytes": bytes}))
}
