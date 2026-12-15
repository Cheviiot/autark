//! MCP JSON-RPC 2.0 server over stdio.

use std::io::{self, BufRead, Write};

use autark_core::AutarkPaths;
use serde_json::{Value, json};

use crate::tools;

pub const INSTRUCTIONS: &str = "\
Autark MCP — нативные инструменты управления окружением Autark и запущенным приложением.\n\
- Начните с autark_status: он покажет версию, архитектуру, пути, тему, количество пакетов и живое состояние приложения.\n\
- Приложение: autark_open_tool переключает инструменты; autark_terminal_* создаёт вкладки/панели, отправляет ввод и читает экран терминала; autark_files_open открывает каталог в «Файлах».\n\
- Среда: autark_run_command выполняет команды в окружении Autark (поддерживаются linker64 и шим); autark_files_* работают с файлами в ~ и префиксе; autark_packages_* управляют пакетами через подписанный индекс.\n\
- Настройки: autark_config_get/update, autark_themes_list/theme_set. Тема и конфигурация сразу применяются к запущенному приложению.\n\
- SSH/SFTP: autark_ssh_profiles, autark_ssh_exec, autark_sftp_list/download/upload используют профили и ключи Autark.\n\
- Пути можно указывать как ~, ~/..., относительно домашнего каталога Autark или абсолютными. Разрушительные операции (удаление файлов/пакетов, закрытие терминала) выполняйте осознанно.";

const SUPPORTED_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const LATEST_VERSION: &str = "2025-11-25";

pub struct McpServer {
    paths: AutarkPaths,
}

struct RpcError {
    code: i32,
    message: String,
}

impl RpcError {
    fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: format!("Method not found: {method}"),
        }
    }
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }
}

impl McpServer {
    pub fn new(paths: AutarkPaths) -> Self {
        Self { paths }
    }

    /// Handle one input line.  Returns the JSON-RPC response line for
    /// requests, or `None` for notifications/invalid blank lines.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let request: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(err) => {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": {"code": -32700, "message": format!("Parse error: {err}")}
                    })
                    .to_string(),
                );
            }
        };
        let Some(object) = request.as_object() else {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32600, "message": "Invalid Request"}
                })
                .to_string(),
            );
        };
        let id = object.get("id").cloned();
        let method = object.get("method").and_then(Value::as_str);
        let Some(method) = method else {
            // Responses to server-initiated requests are not expected here.
            if id.is_some() {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": object.get("id").cloned().unwrap_or(Value::Null),
                        "error": {"code": -32600, "message": "Invalid Request: missing method"}
                    })
                    .to_string(),
                );
            }
            return None;
        };
        let params = object.get("params").cloned().unwrap_or(json!({}));
        // Notifications never receive a response.
        let Some(id) = id else {
            return None;
        };
        let response = match self.dispatch(method, params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": err.code, "message": err.message}
            }),
        };
        Some(response.to_string())
    }

    fn dispatch(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools::tool_defs_json()})),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| RpcError::invalid_params("tools/call: отсутствует name"))?;
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                let outcome = tools::call_tool(&self.paths, name, &arguments);
                Ok(json!({
                    "content": [{"type": "text", "text": outcome.text}],
                    "isError": outcome.is_error
                }))
            }
            "resources/list" => Ok(json!({"resources": tools::resource_defs()})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .ok_or_else(|| RpcError::invalid_params("resources/read: отсутствует uri"))?;
                match tools::read_resource(&self.paths, uri) {
                    Ok((mime, text)) => Ok(json!({
                        "contents": [{"uri": uri, "mimeType": mime, "text": text}]
                    })),
                    Err(err) => Err(RpcError::invalid_params(err)),
                }
            }
            "prompts/list" => Ok(json!({"prompts": []})),
            "logging/setLevel" => Ok(json!({})),
            other => Err(RpcError::method_not_found(other)),
        }
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(LATEST_VERSION);
        let negotiated = if SUPPORTED_VERSIONS.contains(&requested) {
            requested
        } else {
            LATEST_VERSION
        };
        json!({
            "protocolVersion": negotiated,
            "capabilities": {
                "tools": {"listChanged": false},
                "resources": {"subscribe": false, "listChanged": false},
                "prompts": {"listChanged": false}
            },
            "serverInfo": {
                "name": "autark",
                "title": "Autark",
                "version": autark_core::VERSION
            },
            "instructions": INSTRUCTIONS
        })
    }
}

/// Run the stdio MCP server until stdin closes.
pub fn run_stdio(paths: AutarkPaths) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut server = McpServer::new(paths);
    let debug = std::env::var_os("AUTARK_MCP_DEBUG").is_some();
    for line in stdin.lock().lines() {
        let line = line?;
        if debug {
            eprintln!("autark-mcp <- {line}");
        }
        if let Some(response) = server.handle_line(&line) {
            if debug {
                eprintln!("autark-mcp -> {response}");
            }
            writeln!(out, "{response}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> (AutarkPaths, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("autark-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        paths.ensure_base_dirs().unwrap();
        (paths, root)
    }

    fn rpc(server: &mut McpServer, id: u64, method: &str, params: Value) -> Value {
        let line =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        let response = server.handle_line(&line).expect("response");
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn handshake_lists_tools_and_resources() {
        let (paths, root) = temp_paths("handshake");
        let mut server = McpServer::new(paths);
        let init = rpc(
            &mut server,
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"}
            }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(init["result"]["serverInfo"]["name"], "autark");
        assert!(
            init["result"]["instructions"]
                .as_str()
                .unwrap()
                .contains("autark_status")
        );
        assert!(
            server
                .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        let list = rpc(&mut server, 2, "tools/list", json!({}));
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"autark_status"));
        assert!(names.contains(&"autark_run_command"));
        assert!(names.contains(&"autark_terminal_read"));
        assert!(names.contains(&"autark_packages_install"));
        let resources = rpc(&mut server, 3, "resources/list", json!({}));
        assert!(
            resources["result"]["resources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["uri"] == "autark://status")
        );
        let unknown = rpc(&mut server, 4, "server/discover", json!({}));
        assert_eq!(unknown["error"]["code"], -32601);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tools_call_status_config_and_files() {
        let (paths, root) = temp_paths("tools");
        let mut server = McpServer::new(paths.clone());
        let status = rpc(
            &mut server,
            1,
            "tools/call",
            json!({"name": "autark_status", "arguments": {}}),
        );
        assert_eq!(status["result"]["isError"], false);
        let text = status["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["version"], autark_core::VERSION);
        assert_eq!(parsed["app"]["running"], false);

        let write = rpc(
            &mut server,
            2,
            "tools/call",
            json!({"name": "autark_files_write", "arguments": {"path": "hello.txt", "content": "привет"}}),
        );
        assert_eq!(write["result"]["isError"], false, "{}", write);
        let read = rpc(
            &mut server,
            3,
            "tools/call",
            json!({"name": "autark_files_read", "arguments": {"path": "hello.txt"}}),
        );
        let value: Value =
            serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(value["content"], "привет");
        let update = rpc(
            &mut server,
            4,
            "tools/call",
            json!({"name": "autark_config_update", "arguments": {"patch": {"general": {"font_size": 14.0}}}}),
        );
        assert_eq!(update["result"]["isError"], false, "{}", update);
        let cfg = Config::load(&paths).unwrap();
        assert_eq!(cfg.general.font_size, 14.0);

        let unknown = rpc(
            &mut server,
            5,
            "tools/call",
            json!({"name": "nope", "arguments": {}}),
        );
        assert_eq!(unknown["result"]["isError"], true);

        let resource = rpc(
            &mut server,
            6,
            "resources/read",
            json!({"uri": "autark://config"}),
        );
        let content = resource["result"]["contents"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(content).unwrap();
        assert_eq!(parsed["config"]["general"]["font_size"], 14.0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn terminal_tools_report_not_running_without_app() {
        let (paths, root) = temp_paths("noapp");
        let mut server = McpServer::new(paths);
        let read = rpc(
            &mut server,
            1,
            "tools/call",
            json!({"name": "autark_terminal_read", "arguments": {}}),
        );
        assert_eq!(read["result"]["isError"], true);
        let text = read["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("не запущено"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn host_command_runner_captures_output_and_exit_code() {
        let root = std::env::temp_dir().join(format!("autark-mcp-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        let paths = AutarkPaths::new("/", root.join("home"));
        let outcome = tools::call_tool(
            &paths,
            "autark_run_command",
            &json!({"command": "printf hi; printf err >&2; exit 3"}),
        );
        assert!(!outcome.is_error, "{}", outcome.text);
        let value: Value = serde_json::from_str(&outcome.text).unwrap();
        assert_eq!(value["exit_code"], 3);
        assert_eq!(value["stdout"], "hi");
        assert_eq!(value["stderr"], "err");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ipc_app_action_calls_mock_socket() {
        use autark_core::ipc::{SOCKET_FILE, socket_path};
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        let (paths, root) = temp_paths("ipc");
        let sock = socket_path(&paths);
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let req: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(req["method"], "state");
            let resp = json!({"ok": true, "result": {"running": true, "tool": "terminal"}});
            let mut out = resp.to_string();
            out.push('\n');
            stream.write_all(out.as_bytes()).unwrap();
        });
        let mut server_mcp = McpServer::new(paths);
        let response = rpc(
            &mut server_mcp,
            1,
            "tools/call",
            json!({"name": "autark_status", "arguments": {}}),
        );
        let value: Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(value["app"]["running"], true);
        server.join().unwrap();
        assert!(sock.ends_with(SOCKET_FILE) || sock.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    use autark_core::Config;
}
