//! Local IPC server inside the running Autark GUI app.
//!
//! The native MCP server (`autark mcp`, spawned by OpenCode) talks to this
//! server over `$PREFIX/tmp/autark-ipc.sock` to inspect and control the app:
//! switch tools, open files, manage terminal tabs/panes, send input, read the
//! terminal screen and reload configuration after headless changes.

use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use autark_core::ipc::{IpcRequest, IpcResponse, socket_path};
use autark_core::{AutarkPaths, Config, ThemeRegistry};
use futures::channel::mpsc::UnboundedSender;
use serde_json::{Value, json};

use crate::app::{AppMessage, AutarkApp, SplitDir, Tool};

pub struct IpcUiRequest {
    pub method: String,
    pub params: Value,
    pub reply: SyncSender<Result<Value, String>>,
}

/// Start the IPC listener thread.  Errors are logged, never fatal for the app.
pub fn serve(paths: AutarkPaths, tx: UnboundedSender<AppMessage>) {
    let sock = socket_path(&paths);
    if let Some(parent) = sock.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&sock);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        let listener = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(err) => {
                log::warn!("IPC socket {}: {err}", sock.display());
                return;
            }
        };
        let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));
        let spawn = std::thread::Builder::new()
            .name("autark-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let tx = tx.clone();
                    let _ = std::thread::Builder::new()
                        .name("autark-ipc-conn".into())
                        .spawn(move || handle_connection(stream, tx));
                }
            });
        if let Err(err) = spawn {
            log::warn!("не удалось запустить IPC-сервер: {err}");
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (paths, tx);
    }
}

#[cfg(unix)]
fn handle_connection(stream: std::os::unix::net::UnixStream, tx: UnboundedSender<AppMessage>) {
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut writer = stream;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<IpcRequest>(trimmed) {
            Ok(request) => {
                let (reply_tx, reply_rx) = sync_channel(1);
                let message = IpcUiRequest {
                    method: request.method,
                    params: request.params,
                    reply: reply_tx,
                };
                if tx.unbounded_send(AppMessage::Ipc(message)).is_err() {
                    IpcResponse::error("приложение Autark закрывается")
                } else {
                    match reply_rx.recv_timeout(Duration::from_secs(30)) {
                        Ok(Ok(value)) => IpcResponse::ok(value),
                        Ok(Err(err)) => IpcResponse::error(err),
                        Err(_) => IpcResponse::error("приложение не ответило на IPC-запрос"),
                    }
                }
            }
            Err(err) => IpcResponse::error(format!("некорректный IPC-запрос: {err}")),
        };
        let mut out = match serde_json::to_vec(&response) {
            Ok(bytes) => bytes,
            Err(_) => break,
        };
        out.push(b'\n');
        if writer.write_all(&out).is_err() || writer.flush().is_err() {
            break;
        }
    }
}

impl AutarkApp {
    pub(crate) fn handle_ipc_request(
        &mut self,
        request: IpcUiRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let result = self.handle_ipc(&request.method, request.params, cx);
        let _ = request.reply.send(result);
    }

    pub(crate) fn handle_ipc(
        &mut self,
        method: &str,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) -> Result<Value, String> {
        match method {
            "state" => Ok(self.ipc_state()),
            "open_tool" => {
                let id = params
                    .get("tool")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "не указан параметр tool".to_string())?;
                let tool =
                    Tool::from_id(id).ok_or_else(|| format!("неизвестный инструмент {id:?}"))?;
                self.open_tool(tool, cx);
                Ok(self.ipc_state())
            }
            "reload_config" => {
                let old_theme = self.theme.slug.clone();
                if let Ok(cfg) = Config::load(&self.paths) {
                    self.config = cfg;
                }
                let (registry, _) = ThemeRegistry::load(&self.paths.themes_dir());
                self.themes = registry;
                let theme = self.themes.resolve(&self.config.general.theme).clone();
                match theme.apply_to_environment(&self.paths) {
                    Ok(applied) => self.theme_env = applied.env,
                    Err(err) => log::warn!("theme env write failed: {err}"),
                }
                self.theme = theme;
                self.pkg_manager.index_url = self.config.packages.index_url.clone();
                if self.theme.slug != old_theme {
                    let name = self.theme.name.clone();
                    self.show_toast(format!("Тема: {name}"), false, cx);
                }
                cx.notify();
                Ok(json!({
                    "theme": {"slug": self.theme.slug, "name": self.theme.name},
                    "config": self.config,
                    "state": self.ipc_state(),
                }))
            }
            "files_open" => {
                let raw = params
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "не указан параметр path".to_string())?;
                let pane = params.get("pane").and_then(Value::as_u64).unwrap_or(0) as usize;
                if pane > 1 {
                    return Err("pane должен быть 0 или 1".into());
                }
                let mut path = PathBuf::from(raw);
                if raw == "~" || raw.starts_with("~/") {
                    let rest = raw.trim_start_matches('~').trim_start_matches('/');
                    path = self.paths.home.join(rest);
                } else if path.is_relative() {
                    path = self.paths.home.join(path);
                }
                let meta = std::fs::metadata(&path)
                    .map_err(|err| format!("не удалось открыть {}: {err}", path.display()))?;
                let (dir, wanted_file) = if meta.is_dir() {
                    (path.clone(), None)
                } else {
                    (
                        path.parent()
                            .map(PathBuf::from)
                            .unwrap_or_else(|| self.paths.home.clone()),
                        path.file_name().map(|n| n.to_string_lossy().into_owned()),
                    )
                };
                self.open_tool(Tool::Files, cx);
                if let Some((msg, _)) =
                    self.files
                        .load_local(pane, dir.clone(), self.config.files.show_hidden)
                {
                    return Err(msg);
                }
                if let Some(name) = wanted_file {
                    let pane_state = &mut self.files.panes[pane];
                    pane_state.selected = pane_state.entries.iter().position(|e| e.name == name);
                }
                cx.notify();
                Ok(json!({
                    "pane": pane,
                    "path": dir,
                    "selected": self.files.panes[pane].selected_entry().map(|e| e.name.clone()),
                    "state": self.ipc_state(),
                }))
            }
            "terminal_new_tab" => {
                if !self.new_tab(cx) {
                    return Err(
                        "не удалось создать вкладку терминала; проверьте установку оболочки".into(),
                    );
                }
                cx.notify();
                Ok(self.ipc_state())
            }
            "terminal_split" => {
                let dir = match params
                    .get("direction")
                    .and_then(Value::as_str)
                    .unwrap_or("right")
                {
                    "right" | "row" | "horizontal" => SplitDir::Row,
                    "down" | "column" | "vertical" => SplitDir::Column,
                    other => return Err(format!("неизвестное направление {other:?}")),
                };
                if !self.split_active(dir, cx) {
                    return Err(
                        "не удалось разделить терминал; проверьте установку оболочки".into(),
                    );
                }
                cx.notify();
                Ok(self.ipc_state())
            }
            "terminal_close" => {
                let target = params
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("pane");
                match target {
                    "pane" => self.close_active_pane(cx),
                    "tab" => self.close_active_tab(cx),
                    other => return Err(format!("неизвестная цель закрытия {other:?}")),
                }
                cx.notify();
                Ok(self.ipc_state())
            }
            "terminal_send" => {
                let pane = self.resolve_pane(params.get("pane"))?;
                let engine = self
                    .panes
                    .get(&pane)
                    .cloned()
                    .ok_or_else(|| format!("терминал {pane} не найден"))?;
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "не указан параметр text".to_string())?;
                let submit = params
                    .get("submit")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                engine.paste(text);
                if submit && !text.ends_with('\n') && !text.ends_with('\r') {
                    engine.write(b"\r");
                }
                self.activate_pane(pane, cx);
                cx.notify();
                Ok(json!({
                    "pane": pane,
                    "pid": engine.pid(),
                    "submitted": submit,
                }))
            }
            "terminal_read" => {
                let pane = self.resolve_pane(params.get("pane"))?;
                let engine = self
                    .panes
                    .get(&pane)
                    .cloned()
                    .ok_or_else(|| format!("терминал {pane} не найден"))?;
                let lines = params
                    .get("lines")
                    .and_then(Value::as_u64)
                    .unwrap_or(60)
                    .clamp(1, 500) as usize;
                let scrollback = params
                    .get("include_scrollback")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let (cols, rows) = engine.dimensions();
                let exit = engine.exit_status().map(|e| {
                    json!({
                        "code": e.code,
                        "signal": e.signal,
                        "success": e.success,
                        "description": e.describe(),
                    })
                });
                Ok(json!({
                    "pane": pane,
                    "pid": engine.pid(),
                    "title": engine.title(),
                    "exited": engine.is_exited(),
                    "exit": exit,
                    "cols": cols,
                    "rows": rows,
                    "text": engine.screen_text(lines, scrollback),
                }))
            }
            "packages_refresh" => {
                self.packages
                    .refresh_installed(cx, &self.paths, self.bg_sender());
                cx.notify();
                Ok(json!({"ok": true}))
            }
            other => Err(format!("неизвестный IPC-метод {other:?}")),
        }
    }

    fn resolve_pane(&self, value: Option<&Value>) -> Result<usize, String> {
        if let Some(id) = value.and_then(Value::as_u64) {
            let id = id as usize;
            if self.panes.contains_key(&id) {
                return Ok(id);
            }
            return Err(format!("терминал {id} не найден"));
        }
        self.active_pane_id()
            .ok_or_else(|| "активный терминал отсутствует".to_string())
    }

    /// JSON snapshot of the live application state exposed over MCP/IPC.
    pub fn ipc_state(&self) -> Value {
        let mut workspaces = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut tabs = Vec::new();
            for tab in &ws.tabs {
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                let panes: Vec<Value> = leaves
                    .iter()
                    .map(|id| {
                        let Some(engine) = self.panes.get(id) else {
                            return json!({"id": id, "missing": true});
                        };
                        let (cols, rows) = engine.dimensions();
                        json!({
                            "id": id,
                            "pid": engine.pid(),
                            "title": engine.title(),
                            "exited": engine.is_exited(),
                            "exit": engine.exit_status().map(|e| json!({
                                "code": e.code,
                                "signal": e.signal,
                                "success": e.success,
                                "description": e.describe(),
                            })),
                            "cols": cols,
                            "rows": rows,
                        })
                    })
                    .collect();
                tabs.push(json!({
                    "id": tab.id,
                    "title": tab.title,
                    "active_pane": tab.active_pane,
                    "panes": panes,
                }));
            }
            workspaces.push(json!({
                "index": wi,
                "active": wi == self.active_workspace,
                "active_tab": ws.active_tab,
                "tabs": tabs,
            }));
        }
        let files_panes: Vec<Value> = self
            .files
            .panes
            .iter()
            .enumerate()
            .map(|(i, pane)| {
                json!({
                    "index": i,
                    "location": pane.location.label(),
                    "entries": pane.entries.len(),
                    "selected": pane.selected_entry().map(|e| e.name.clone()),
                    "error": pane.error,
                })
            })
            .collect();
        json!({
            "running": true,
            "version": autark_core::VERSION,
            "tool": self.tool.id(),
            "tool_label": self.tool.label(),
            "active_workspace": self.active_workspace,
            "active_pane": self.active_pane_id(),
            "workspace": {
                "active_tab": self.workspace().active_tab,
                "tabs": self.ipc_workspace_tabs(),
            },
            "workspaces": workspaces,
            "theme": {"slug": self.theme.slug, "name": self.theme.name},
            "keyboard_visible": self.keyboard.visible,
            "files": {
                "active": self.files.active,
                "panes": files_panes,
            },
            "packages": {
                "busy": self.packages.busy,
                "catalog_size": self.packages.catalog.len(),
                "installed": self.packages.installed.packages.len(),
            },
            "modal": self.modal.is_some(),
            "toast": self.toast.as_ref().map(|t| json!({"message": t.message, "error": t.is_error})),
        })
    }

    fn ipc_workspace_tabs(&self) -> Vec<Value> {
        self.workspace()
            .tabs
            .iter()
            .map(|tab| {
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                json!({"id": tab.id, "title": tab.title, "active_pane": tab.active_pane, "panes": leaves})
            })
            .collect()
    }
}
