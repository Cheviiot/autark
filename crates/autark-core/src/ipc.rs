//! Local IPC between the Autark GUI app and the native MCP/CLI tools.
//!
//! The GUI app listens on a Unix domain socket inside the private prefix
//! (`$PREFIX/tmp/autark-ipc.sock`).  Messages are newline-delimited JSON
//! objects using the same transport style as MCP stdio, but with a tiny
//! request/response envelope:
//!
//! ```json
//! {"method":"state","params":{}}
//! {"ok":true,"result":{...}}
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::AutarkPaths;

pub const SOCKET_FILE: &str = "autark-ipc.sock";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IpcRequest {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl IpcResponse {
    pub fn ok(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(message.into()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("приложение Autark не запущено или IPC недоступен: {0}")]
    NotRunning(String),
    #[error("ошибка IPC: {0}")]
    Protocol(String),
    #[error("ошибка ввода-вывода IPC: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Remote(String),
}

pub fn socket_path(paths: &AutarkPaths) -> PathBuf {
    paths.tmp_dir().join(SOCKET_FILE)
}

#[cfg(unix)]
pub fn call_app(
    paths: &AutarkPaths,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, IpcError> {
    use std::os::unix::net::UnixStream;

    let path = socket_path(paths);
    let mut stream = UnixStream::connect(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            IpcError::NotRunning(err.to_string())
        }
        _ => IpcError::Io(err),
    })?;
    stream.set_write_timeout(Some(timeout))?;
    stream.set_read_timeout(Some(timeout))?;
    let request = IpcRequest {
        method: method.to_string(),
        params,
    };
    let mut line =
        serde_json::to_vec(&request).map_err(|err| IpcError::Protocol(err.to_string()))?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    let read = reader.read_line(&mut reply)?;
    if read == 0 {
        return Err(IpcError::Protocol("пустой ответ IPC".into()));
    }
    let response: IpcResponse = serde_json::from_str(reply.trim())
        .map_err(|err| IpcError::Protocol(format!("некорректный ответ IPC: {err}")))?;
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        Err(IpcError::Remote(
            response
                .error
                .unwrap_or_else(|| "неизвестная ошибка приложения".into()),
        ))
    }
}

#[cfg(not(unix))]
pub fn call_app(
    _paths: &AutarkPaths,
    _method: &str,
    _params: Value,
    _timeout: Duration,
) -> Result<Value, IpcError> {
    Err(IpcError::NotRunning(
        "IPC поддерживается только на Unix".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    #[test]
    fn client_roundtrip_and_error() {
        let root = std::env::temp_dir().join(format!("autark-ipc-test-{}", std::process::id()));
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        std::fs::create_dir_all(paths.tmp_dir()).unwrap();
        let sock = socket_path(&paths);
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let req: IpcRequest = serde_json::from_str(line.trim()).unwrap();
                let response = if req.method == "state" {
                    IpcResponse::ok(json!({"ok": true, "echo": req.params}))
                } else {
                    IpcResponse::error("нет такого метода")
                };
                let mut out = serde_json::to_vec(&response).unwrap();
                out.push(b'\n');
                stream.write_all(&out).unwrap();
                let _ = idx;
            }
        });
        let result = call_app(&paths, "state", json!({"a": 1}), Duration::from_secs(2)).unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["echo"]["a"], 1);
        let err = call_app(&paths, "nope", json!({}), Duration::from_secs(2)).unwrap_err();
        assert!(matches!(err, IpcError::Remote(_)));
        server.join().unwrap();
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_dir_all(&root);

        let missing = AutarkPaths::new(
            std::env::temp_dir().join(format!("autark-ipc-missing-{}", std::process::id())),
            std::env::temp_dir(),
        );
        let err = call_app(&missing, "state", json!({}), Duration::from_millis(200)).unwrap_err();
        assert!(matches!(err, IpcError::NotRunning(_) | IpcError::Io(_)));
    }
}
