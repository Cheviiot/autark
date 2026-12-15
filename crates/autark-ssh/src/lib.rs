//! SSH connections, profiles, keys, tunnels and SFTP for Autark.
//!
//! Pure Rust via `russh` — no OpenSSL or system ssh binary is required.  The
//! same library powers the `autark ssh` CLI and the GUI SSH/Files tools.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use autark_core::config::write_atomic;
use autark_core::paths::AutarkPaths;
use russh::client::{self, AuthResult, Handle};
use russh::keys::ssh_key::{self, Algorithm, HashAlg, LineEnding};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::ChannelMsg;
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// ── Configuration ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct SshConfig {
    pub profiles: Vec<SshProfile>,
    pub tunnels: Vec<TunnelDef>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    Key,
    Password,
}

impl Default for AuthMethod {
    fn default() -> Self {
        Self::Key
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SshProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthMethod,
    /// Key file name under `~/.config/autark/ssh/keys/`.
    pub key: String,
}

impl Default for SshProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: AuthMethod::Key,
            key: "id_ed25519".into(),
        }
    }
}

impl SshProfile {
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{}@{}", self.user, self.host)
        } else {
            self.name.clone()
        }
    }
    pub fn target(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct TunnelDef {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

impl TunnelDef {
    pub fn label(&self) -> String {
        let name = if self.name.trim().is_empty() { "туннель" } else { self.name.as_str() };
        format!("{} · 127.0.0.1:{} → {}:{}", name, self.local_port, self.remote_host, self.remote_port)
    }
}

#[derive(Clone, Debug)]
pub struct SshPaths {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub keys_dir: PathBuf,
    pub known_hosts: PathBuf,
}

impl SshPaths {
    pub fn from_paths(paths: &AutarkPaths) -> Self {
        let config_dir = paths.config_dir();
        Self {
            config_file: config_dir.join("ssh.toml"),
            keys_dir: paths.ssh_dir().join("keys"),
            known_hosts: paths.ssh_dir().join("known_hosts"),
            config_dir,
        }
    }

    pub fn ensure(&self) -> io::Result<()> {
        fs::create_dir_all(&self.keys_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.keys_dir, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }
}

impl SshConfig {
    pub fn load(sp: &SshPaths) -> Self {
        fs::read_to_string(&sp.config_file)
            .ok()
            .and_then(|t| toml::from_str::<SshConfig>(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, sp: &SshPaths) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_atomic(&sp.config_file, text.as_bytes())
    }

    pub fn profile(&self, id_or_name: &str) -> Option<&SshProfile> {
        self.profiles
            .iter()
            .find(|p| p.id == id_or_name)
            .or_else(|| self.profiles.iter().find(|p| p.name == id_or_name))
            .or_else(|| self.profiles.iter().find(|p| p.host == id_or_name).filter(|_| true))
    }

    pub fn tunnel(&self, id_or_name: &str) -> Option<&TunnelDef> {
        self.tunnels
            .iter()
            .find(|t| t.id == id_or_name)
            .or_else(|| self.tunnels.iter().find(|t| t.name == id_or_name))
    }

    pub fn next_profile_id(&self) -> String {
        next_id("ssh", self.profiles.iter().map(|p| p.id.as_str()))
    }

    pub fn next_tunnel_id(&self) -> String {
        next_id("tun", self.tunnels.iter().map(|t| t.id.as_str()))
    }

    pub fn next_key_name(&self, sp: &SshPaths, prefix: &str) -> String {
        let existing: Vec<String> = list_keys(sp).into_iter().map(|k| k.name).collect();
        next_id(prefix, existing.iter().map(String::as_str))
    }
}

fn next_id<'a>(prefix: &str, existing: impl Iterator<Item = &'a str>) -> String {
    let existing: Vec<&str> = existing.collect();
    for n in 1..100_000 {
        let id = format!("{prefix}-{n}");
        if !existing.iter().any(|e| *e == id) {
            return id;
        }
    }
    format!("{prefix}-{}", std::process::id())
}

// ── Keys & known hosts ───────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInfo {
    pub name: String,
    pub public_key: String,
    pub fingerprint: String,
    pub has_private: bool,
}

pub fn list_keys(sp: &SshPaths) -> Vec<KeyInfo> {
    let Ok(entries) = fs::read_dir(&sp.keys_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".pub") || name.starts_with('.') {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(pk) = PrivateKey::from_openssh(text.trim()) else { continue };
        let public = pk.public_key();
        let openssh = public.to_openssh().unwrap_or_default();
        let fingerprint = public.fingerprint(HashAlg::Sha256).to_string();
        out.push(KeyInfo { name, public_key: openssh, fingerprint, has_private: true });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn generate_key(sp: &SshPaths, name: &str) -> Result<KeyInfo, SshError> {
    let name = sanitize_name(name)?;
    sp.ensure().map_err(SshError::Io)?;
    let mut rng = rand_core::UnwrapErr(getrandom::SysRng);
    let key = PrivateKey::random(&mut rng, Algorithm::Ed25519)
        .map_err(|e| SshError::Key(format!("не удалось создать ключ: {e}")))?;
    let pem = key
        .to_openssh(LineEnding::LF)
        .map_err(|e| SshError::Key(format!("не удалось закодировать ключ: {e}")))?;
    let private_path = sp.keys_dir.join(&name);
    write_atomic(&private_path, pem.as_bytes()).map_err(SshError::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&private_path, fs::Permissions::from_mode(0o600));
    }
    let public = key.public_key();
    let openssh = public
        .to_openssh()
        .map_err(|e| SshError::Key(format!("не удалось закодировать открытый ключ: {e}")))?;
    write_atomic(&sp.keys_dir.join(format!("{name}.pub")), format!("{openssh}\n").as_bytes())
        .map_err(SshError::Io)?;
    Ok(KeyInfo {
        name,
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        public_key: openssh,
        has_private: true,
    })
}

pub fn delete_key(sp: &SshPaths, name: &str) -> Result<(), SshError> {
    let name = sanitize_name(name)?;
    let _ = fs::remove_file(sp.keys_dir.join(&name));
    let _ = fs::remove_file(sp.keys_dir.join(format!("{name}.pub")));
    Ok(())
}

/// Import an existing OpenSSH private key file.
pub fn import_key(sp: &SshPaths, name: &str, source: &Path) -> Result<KeyInfo, SshError> {
    let name = sanitize_name(name)?;
    sp.ensure().map_err(SshError::Io)?;
    let text = fs::read_to_string(source).map_err(SshError::Io)?;
    let key = PrivateKey::from_openssh(text.trim())
        .map_err(|e| SshError::Key(format!("неверный закрытый ключ OpenSSH: {e}")))?;
    let pem = key
        .to_openssh(LineEnding::LF)
        .map_err(|e| SshError::Key(format!("не удалось закодировать ключ: {e}")))?;
    let dest = sp.keys_dir.join(&name);
    write_atomic(&dest, pem.as_bytes()).map_err(SshError::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o600));
    }
    let public = key.public_key();
    let openssh = public.to_openssh().unwrap_or_default();
    write_atomic(&sp.keys_dir.join(format!("{name}.pub")), format!("{openssh}\n").as_bytes())
        .map_err(SshError::Io)?;
    Ok(KeyInfo {
        name,
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        public_key: openssh,
        has_private: true,
    })
}

/// Ensure the default key `id_ed25519` exists and return its name.
pub fn ensure_default_key(sp: &SshPaths) -> Result<String, SshError> {
    if !sp.keys_dir.join("id_ed25519").exists() {
        generate_key(sp, "id_ed25519")?;
    }
    Ok("id_ed25519".into())
}

fn sanitize_name(name: &str) -> Result<String, SshError> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 64
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || name.starts_with('.')
    {
        return Err(SshError::Key(format!("неверное имя ключа {name:?}")));
    }
    Ok(name.to_string())
}

fn load_private_key(sp: &SshPaths, name: &str) -> Result<PrivateKey, SshError> {
    let name = sanitize_name(name)?;
    let path = sp.keys_dir.join(&name);
    let text = fs::read_to_string(&path).map_err(|e| SshError::Key(format!("не удалось прочитать ключ {name}: {e}")))?;
    PrivateKey::from_openssh(text.trim()).map_err(|e| SshError::Key(format!("неверный ключ {name}: {e}")))
}

/// Trust-on-first-use known_hosts file.
#[derive(Clone)]
struct KnownHosts {
    path: PathBuf,
    host_key: String,
    entries: Arc<Mutex<BTreeMap<String, String>>>,
}

impl KnownHosts {
    fn load(path: PathBuf, host: &str, port: u16) -> Self {
        let host_key = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
        let mut entries = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((h, k)) = line.split_once(' ') {
                    entries.insert(h.to_string(), k.to_string());
                }
            }
        }
        Self { path, host_key, entries: Arc::new(Mutex::new(entries)) }
    }

    fn verify(&self, key: &PublicKeyOrCertificate) -> bool {
        let public = key.public_key();
        let openssh = match public.to_openssh() {
            Ok(s) => s,
            Err(_) => return false,
        };
        // openssh is "ssh-ed25519 AAAA..." — keep everything after the type.
        let key_blob = openssh.split_once(' ').map(|(_, b)| b.to_string()).unwrap_or_else(|| openssh.clone());
        let mut entries = self.entries.lock().expect("known_hosts mutex");
        match entries.get(&self.host_key) {
            Some(existing) => existing == &key_blob,
            None => {
                entries.insert(self.host_key.clone(), key_blob.clone());
                if let Some(parent) = self.path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let mut text = String::new();
                for (h, k) in entries.iter() {
                    text.push_str(&format!("{h} {k}\n"));
                }
                let _ = write_atomic(&self.path, text.as_bytes());
                true
            }
        }
    }
}

#[derive(Clone)]
struct ClientHandler {
    known_hosts: KnownHosts,
    rejected: Arc<Mutex<Option<String>>>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let ok = self.known_hosts.verify(server_public_key);
        if !ok {
            let fp = server_public_key
                .public_key()
                .fingerprint(HashAlg::Sha256)
                .to_string();
            *self.rejected.lock().expect("mutex") = Some(format!(
                "ключ узла {} не совпадает (получен {fp}); удалите запись из known_hosts, чтобы принять новый ключ",
                self.known_hosts.host_key
            ));
        }
        Ok(ok)
    }
}

// ── Errors ───────────────────────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] io::Error),
    #[error("ошибка SSH: {0}")]
    Ssh(String),
    #[error("ошибка ключа: {0}")]
    Key(String),
    #[error("профиль {0:?} не найден")]
    ProfileNotFound(String),
    #[error("туннель {0:?} не найден")]
    TunnelNotFound(String),
    #[error("не удалось войти на {0}")]
    AuthFailed(String),
    #[error("требуется пароль")]
    PasswordRequired,
    #[error("ошибка SFTP: {0}")]
    Sftp(String),
}

// ── Connection, exec, shell ──────────────────────────────────────────────────

pub struct SshConnection {
    pub profile: SshProfile,
    handle: Handle<ClientHandler>,
}

fn client_config() -> Arc<client::Config> {
    Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 4,
        inactivity_timeout: Some(Duration::from_secs(600)),
        nodelay: true,
        ..Default::default()
    })
}

pub async fn connect_profile(
    sp: &SshPaths,
    profile: &SshProfile,
    password: Option<&str>,
) -> Result<SshConnection, SshError> {
    if profile.host.trim().is_empty() {
        return Err(SshError::Ssh("адрес хоста в профиле пуст".into()));
    }
    sp.ensure()?;
    let known_hosts = KnownHosts::load(sp.known_hosts.clone(), &profile.host, profile.port);
    let rejected = Arc::new(Mutex::new(None));
    let handler = ClientHandler { known_hosts, rejected: Arc::clone(&rejected) };
    let mut handle = client::connect(
        client_config(),
        (profile.host.as_str(), profile.port),
        handler,
    )
    .await
    .map_err(|e| {
        if let Some(reason) = rejected.lock().expect("mutex").clone() {
            SshError::Ssh(reason)
        } else {
            SshError::Ssh(format!("не удалось подключиться к {}: {e}", profile.target()))
        }
    })?;

    let auth_result: AuthResult = match profile.auth {
        AuthMethod::Key => {
            let key_name = if profile.key.trim().is_empty() { "id_ed25519" } else { profile.key.as_str() };
            let key = load_private_key(sp, key_name)?;
            let hash_alg = handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
            handle
                .authenticate_publickey(profile.user.clone(), key)
                .await
                .map_err(|e| SshError::Ssh(format!("ошибка входа: {e}")))?
        }
        AuthMethod::Password => {
            let Some(password) = password else {
                return Err(SshError::PasswordRequired);
            };
            handle
                .authenticate_password(profile.user.clone(), password.to_string())
                .await
                .map_err(|e| SshError::Ssh(format!("ошибка входа: {e}")))?
        }
    };
    if !auth_result.success() {
        return Err(SshError::AuthFailed(profile.target()));
    }
    Ok(SshConnection { profile: profile.clone(), handle })
}

pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: Option<u32>,
}

impl SshConnection {
    pub async fn exec(&self, command: &str) -> Result<ExecOutput, SshError> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| SshError::Ssh(format!("не удалось открыть канал: {e}")))?;
        channel
            .exec(true, command.as_bytes().to_vec())
            .await
            .map_err(|e| SshError::Ssh(format!("ошибка выполнения: {e}")))?;
        let mut channel = channel;
        let mut out = ExecOutput { stdout: Vec::new(), stderr: Vec::new(), exit_code: None };
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => out.stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => out.exit_code = Some(exit_status),
                ChannelMsg::Close | ChannelMsg::Eof => {}
                _ => {}
            }
        }
        Ok(out)
    }

    pub async fn disconnect(&self) {
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
    }
}

fn terminal_size() -> (u32, u32) {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(0, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
            (ws.ws_col as u32, ws.ws_row as u32)
        } else {
            (80, 24)
        }
    }
}

struct RawTty {
    saved: Option<libc::termios>,
}

impl RawTty {
    fn enable() -> Self {
        unsafe {
            if libc::isatty(0) != 1 {
                return Self { saved: None };
            }
            let mut term: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut term) != 0 {
                return Self { saved: None };
            }
            let saved = term;
            libc::cfmakeraw(&mut term);
            let _ = libc::tcsetattr(0, libc::TCSANOW, &term);
            Self { saved: Some(saved) }
        }
    }
}

impl Drop for RawTty {
    fn drop(&mut self) {
        if let Some(saved) = self.saved {
            unsafe {
                let _ = libc::tcsetattr(0, libc::TCSANOW, &saved);
            }
        }
    }
}

fn write_fd(fd: i32, mut data: &[u8]) {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
        if n <= 0 {
            break;
        }
        data = &data[n as usize..];
    }
}

/// Interactive remote shell attached to the local terminal (used by `autark ssh connect`).
pub async fn interactive_shell(
    sp: &SshPaths,
    profile: &SshProfile,
    password: Option<&str>,
) -> Result<i32, SshError> {
    let conn = connect_profile(sp, profile, password).await?;
    let channel = conn
        .handle
        .channel_open_session()
        .await
        .map_err(|e| SshError::Ssh(format!("не удалось открыть канал: {e}")))?;
    let (cols, rows) = terminal_size();
    channel
        .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
        .await
        .map_err(|e| SshError::Ssh(format!("не удалось запросить PTY: {e}")))?;
    channel
        .request_shell(true)
        .await
        .map_err(|e| SshError::Ssh(format!("не удалось запустить оболочку: {e}")))?;

    let _tty = RawTty::enable();
    let (mut read_half, write_half) = channel.split();
    let write_half = Arc::new(write_half);
    let write_stdin = Arc::clone(&write_half);
    let stdin_task = tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let mut buf = [0u8; 4096];
        loop {
            match stdin.read(&mut buf).await {
                Ok(0) => {
                    let _ = write_stdin.eof().await;
                    break;
                }
                Ok(n) => {
                    if write_stdin.data_bytes(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut exit_code: i32 = 0;
    let mut last_size = (cols, rows);
    loop {
        tokio::select! {
            msg = read_half.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => write_fd(1, &data),
                    Some(ChannelMsg::ExtendedData { data, .. }) => write_fd(2, &data),
                    Some(ChannelMsg::ExitStatus { exit_status }) => exit_code = exit_status as i32,
                    Some(ChannelMsg::Close) | Some(ChannelMsg::Eof) | None => break,
                    _ => {}
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                let size = terminal_size();
                if size != last_size {
                    last_size = size;
                    let _ = write_half.window_change(size.0, size.1, 0, 0).await;
                }
            }
        }
    }
    stdin_task.abort();
    conn.disconnect().await;
    Ok(exit_code)
}

// ── Tunnels ──────────────────────────────────────────────────────────────────

/// Run a local-to-remote TCP tunnel until `stop` becomes true.  `on_status` receives
/// human-readable status lines (listening, errors, stopped).
pub async fn run_tunnel<F>(
    sp: &SshPaths,
    profile: &SshProfile,
    tunnel: &TunnelDef,
    password: Option<&str>,
    mut stop: tokio::sync::watch::Receiver<bool>,
    mut on_status: F,
) -> Result<(), SshError>
where
    F: FnMut(String) + Send,
{
    on_status(format!("подключение к {}…", profile.target()));
    let conn = connect_profile(sp, profile, password).await?;
    let handle = Arc::new(conn.handle);
    let addr: SocketAddr = ([127, 0, 0, 1], tunnel.local_port).into();
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| SshError::Ssh(format!("не удалось занять 127.0.0.1:{}: {e}", tunnel.local_port)))?;
    on_status(format!(
        "слушаю 127.0.0.1:{} → {}:{}",
        tunnel.local_port, tunnel.remote_host, tunnel.remote_port
    ));
    loop {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((mut stream, peer)) => {
                        let handle = Arc::clone(&handle);
                        let remote_host = tunnel.remote_host.clone();
                        let remote_port = tunnel.remote_port as u32;
                        let local_port = tunnel.local_port as u32;
                        tokio::spawn(async move {
                            match handle.channel_open_direct_tcpip(remote_host, remote_port, "127.0.0.1", local_port).await {
                                Ok(channel) => {
                                    let mut remote = channel.into_stream();
                                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut remote).await;
                                }
                                Err(e) => log_tunnel_error(&format!("{peer}: не удалось открыть канал: {e}")),
                            }
                        });
                    }
                    Err(e) => {
                        on_status(format!("ошибка приёма: {e}"));
                        break;
                    }
                }
            }
        }
    }
    on_status("остановлен".into());
    let _ = handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
    Ok(())
}

fn log_tunnel_error(message: &str) {
    eprintln!("туннель autark: {message}");
}

// ── SFTP ─────────────────────────────────────────────────────────────────────

pub struct SftpConnection {
    session: SftpSession,
    _conn: SshConnection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

pub async fn connect_sftp(
    sp: &SshPaths,
    profile: &SshProfile,
    password: Option<&str>,
) -> Result<SftpConnection, SshError> {
    let conn = connect_profile(sp, profile, password).await?;
    let channel = conn
        .handle
        .channel_open_session()
        .await
        .map_err(|e| SshError::Sftp(format!("не удалось открыть канал: {e}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| SshError::Sftp(format!("ошибка подсистемы SFTP: {e}")))?;
    let stream = channel.into_stream();
    let session = SftpSession::new(stream)
        .await
        .map_err(|e| SshError::Sftp(format!("ошибка запуска SFTP: {e}")))?;
    session.set_timeout(20);
    Ok(SftpConnection { session, _conn: conn })
}

impl SftpConnection {
    pub async fn home(&self) -> Result<String, SshError> {
        let home = self
            .session
            .canonicalize(".")
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(home.to_string())
    }

    pub async fn list(&self, path: &str) -> Result<Vec<RemoteEntry>, SshError> {
        let read_dir = self
            .session
            .read_dir(path.to_string())
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let mut entries = Vec::new();
        for entry in read_dir {
            let name = entry.file_name();
            let meta = entry.metadata();
            let is_dir = meta.file_type().is_dir();
            entries.push(RemoteEntry {
                name: name.clone(),
                path: join_remote(path, &name),
                is_dir,
                size: meta.len(),
            });
        }
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(entries)
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), SshError> {
        self.session.create_dir(path.to_string()).await.map_err(|e| SshError::Sftp(e.to_string()))
    }

    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<(), SshError> {
        if is_dir {
            self.session.remove_dir(path.to_string()).await.map_err(|e| SshError::Sftp(e.to_string()))
        } else {
            self.session.remove_file(path.to_string()).await.map_err(|e| SshError::Sftp(e.to_string()))
        }
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError> {
        self.session
            .rename(from.to_string(), to.to_string())
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))
    }

    pub async fn download(&self, remote: &str, local: &Path) -> Result<u64, SshError> {
        let mut file = self.session.open(remote.to_string()).await.map_err(|e| SshError::Sftp(e.to_string()))?;
        let mut out = tokio::fs::File::create(local).await?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = file.read(&mut buf).await.map_err(|e| SshError::Sftp(e.to_string()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).await?;
            total += n as u64;
        }
        out.shutdown().await?;
        Ok(total)
    }

    pub async fn upload(&self, local: &Path, remote: &str) -> Result<u64, SshError> {
        let mut input = tokio::fs::File::open(local).await?;
        let mut file = self.session.create(remote.to_string()).await.map_err(|e| SshError::Sftp(e.to_string()))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).await.map_err(|e| SshError::Sftp(e.to_string()))?;
            total += n as u64;
        }
        file.close().await.map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(total)
    }
}

fn join_remote(base: &str, name: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

pub fn parent_remote(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".into();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => trimmed[..i].to_string(),
        None => ".".into(),
    }
}

// ── Blocking convenience helpers for CLI/tests ───────────────────────────────

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(future)
}

/// Resolve a profile and optional password for non-interactive CLI use.
pub fn resolve_profile<'a>(config: &'a SshConfig, query: &str) -> Result<&'a SshProfile, SshError> {
    config
        .profile(query)
        .ok_or_else(|| SshError::ProfileNotFound(query.to_string()))
}

/// Prompt for a password on the controlling terminal with echo disabled.
pub fn prompt_password(prompt: &str) -> Result<String, SshError> {
    let Ok(mut tty) = fs::OpenOptions::new().read(true).write(true).open("/dev/tty") else {
        return Err(SshError::PasswordRequired);
    };
    let _ = tty.write_all(prompt.as_bytes());
    let _ = tty.flush();
    let saved = unsafe {
        let mut term: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(tty.as_raw_fd(), &mut term) == 0 {
            let old = term;
            term.c_lflag &= !libc::ECHO;
            let _ = libc::tcsetattr(tty.as_raw_fd(), libc::TCSANOW, &term);
            Some(old)
        } else {
            None
        }
    };
    let mut line = String::new();
    let mut reader = io::BufReader::new(&tty);
    let _ = reader.read_line(&mut line);
    if let Some(old) = saved {
        unsafe {
            let _ = libc::tcsetattr(tty.as_raw_fd(), libc::TCSANOW, &old);
        }
    }
    let _ = tty.write_all(b"\n");
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(unix)]
use std::os::fd::AsRawFd;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> (SshPaths, PathBuf) {
        let root = std::env::temp_dir().join(format!("autark-ssh-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        paths.ensure_base_dirs().unwrap();
        let sp = SshPaths::from_paths(&paths);
        (sp, root)
    }

    #[test]
    fn config_and_ids_roundtrip() {
        let (sp, root) = temp_paths("config");
        let mut cfg = SshConfig::default();
        let mut p = SshProfile { id: cfg.next_profile_id(), name: "Phone".into(), host: "192.168.0.70".into(), port: 8022, user: "u0_a301".into(), ..Default::default() };
        cfg.profiles.push(p.clone());
        let t = TunnelDef { id: cfg.next_tunnel_id(), name: "web".into(), profile_id: p.id.clone(), local_port: 8080, remote_host: "127.0.0.1".into(), remote_port: 4097 };
        cfg.tunnels.push(t.clone());
        cfg.save(&sp).unwrap();
        let loaded = SshConfig::load(&sp);
        assert_eq!(loaded, cfg);
        assert_eq!(loaded.profile("Phone"), Some(&p));
        assert_eq!(loaded.profile(&p.id), Some(&p));
        assert_eq!(loaded.tunnel("web"), Some(&t));
        p.name = "Other".into();
        assert_ne!(loaded.profile(&p.id), Some(&p));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn generates_lists_and_deletes_ed25519_keys() {
        let (sp, root) = temp_paths("keys");
        let info = generate_key(&sp, "work").unwrap();
        assert!(info.public_key.starts_with("ssh-ed25519 "));
        assert!(info.fingerprint.starts_with("SHA256:"));
        let keys = list_keys(&sp);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].name, "work");
        // Generated key is a valid OpenSSH private key.
        let loaded = load_private_key(&sp, "work").unwrap();
        assert_eq!(loaded.public_key().to_openssh().unwrap(), info.public_key);
        assert!(generate_key(&sp, "../bad").is_err());
        // Default key creation is idempotent.
        let first = ensure_default_key(&sp).unwrap();
        let second = ensure_default_key(&sp).unwrap();
        assert_eq!(first, second);
        delete_key(&sp, "work").unwrap();
        assert_eq!(list_keys(&sp).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn known_hosts_tofu_and_mismatch() {
        let (sp, root) = temp_paths("kh");
        let info = generate_key(&sp, "hostkey").unwrap();
        let public = ssh_key::PublicKey::from_openssh(&info.public_key).unwrap();
        let kh = KnownHosts::load(sp.known_hosts.clone(), "example.org", 2222);
        let pk = PublicKeyOrCertificate::from(public.clone());
        assert!(kh.verify(&pk));
        assert!(sp.known_hosts.exists());
        let text = fs::read_to_string(&sp.known_hosts).unwrap();
        assert!(text.starts_with("[example.org]:2222 "));
        // A fresh KnownHosts instance accepts the same key and rejects another.
        let kh2 = KnownHosts::load(sp.known_hosts.clone(), "example.org", 2222);
        assert!(kh2.verify(&pk));
        let other = generate_key(&sp, "otherhost").unwrap();
        let other_pub = ssh_key::PublicKey::from_openssh(&other.public_key).unwrap();
        assert!(!kh2.verify(&PublicKeyOrCertificate::from(other_pub)));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn remote_path_helpers() {
        assert_eq!(join_remote("/home", "file"), "/home/file");
        assert_eq!(join_remote("/", "etc"), "/etc");
        assert_eq!(parent_remote("/home/user/file"), "/home/user");
        assert_eq!(parent_remote("/file"), "/");
        assert_eq!(parent_remote("file"), ".");
    }
}
