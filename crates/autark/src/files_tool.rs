//! Files tool: two-pane file manager with local storage, archives, SAF and SFTP.

use std::path::{Path, PathBuf};

use autark_core::{AutarkPaths, Config};
use autark_ssh::{SshConfig, SshPaths};
use futures::channel::mpsc::UnboundedSender;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative, rgba};

use crate::app::{
    AppMessage, AutarkApp, ConfirmAction, PromptAction, Tool, palette_for,
};
use crate::fsops;
use crate::platform;
use crate::ui::{
    CONTROL_LINE_HEIGHT, LINE_HEIGHT, Palette, alpha, c, empty_state, font, header_bar,
    header_title, icon_button, size, space, toolbar_button,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileLocation {
    Local(PathBuf),
    Sftp {
        profile_id: String,
        path: String,
    },
    Saf {
        root_uri: String,
        doc_uri: String,
        path: String,
        stack: Vec<(String, String)>,
    },
}

impl FileLocation {
    pub fn is_local(&self) -> bool {
        matches!(self, FileLocation::Local(_))
    }
    pub fn local_path(&self) -> Option<&Path> {
        match self {
            FileLocation::Local(p) => Some(p),
            _ => None,
        }
    }
    pub fn label(&self) -> String {
        match self {
            FileLocation::Local(p) => p.display().to_string(),
            FileLocation::Sftp { profile_id, path } => format!("sftp:{profile_id}:{path}"),
            FileLocation::Saf { path, .. } => format!("saf:{path}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ListEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub local: Option<PathBuf>,
    pub remote_doc: Option<String>,
}

impl ListEntry {
    pub fn from_local(entry: fsops::FileEntry) -> Self {
        Self {
            name: entry.name,
            is_dir: entry.is_dir,
            is_symlink: entry.is_symlink,
            size: entry.size,
            local: Some(entry.path),
            remote_doc: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FilePane {
    pub location: FileLocation,
    pub entries: Vec<ListEntry>,
    pub selected: Option<usize>,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u64,
}

impl FilePane {
    fn new(location: FileLocation) -> Self {
        Self {
            location,
            entries: Vec::new(),
            selected: None,
            loading: false,
            error: None,
            generation: 0,
        }
    }
    pub fn selected_entry(&self) -> Option<&ListEntry> {
        self.selected.and_then(|i| self.entries.get(i))
    }
}

pub struct FilesState {
    pub panes: [FilePane; 2],
    pub active: usize,
    pub loaded: bool,
    pub awaiting_saf: bool,
    pub sftp_cycle: usize,
}

#[derive(Debug)]
pub enum FilesMessage {
    PaneLoaded {
        pane: usize,
        generation: u64,
        location: FileLocation,
        entries: Vec<ListEntry>,
        error: Option<String>,
    },
    SftpOperationDone {
        pane: usize,
        generation: u64,
        location: FileLocation,
        message: Result<String, String>,
        /// Reload the pane whose location is stored in `location`.
        refresh: bool,
        /// Also reload the peer pane (for copy/move between local and SFTP).
        refresh_other: Option<usize>,
    },
    OperationDone(Result<String, String>),
}

impl FilesState {
    pub fn new(paths: &AutarkPaths, _config: &Config, _ssh: &SshConfig) -> Self {
        Self {
            panes: [
                FilePane::new(FileLocation::Local(paths.home.clone())),
                FilePane::new(FileLocation::Local(paths.prefix.clone())),
            ],
            active: 0,
            loaded: false,
            awaiting_saf: false,
            sftp_cycle: 0,
        }
    }

    pub fn ensure_loaded(
        &mut self,
        _cx: &mut Context<AutarkApp>,
        paths: &AutarkPaths,
        config: &Config,
        _sp: &SshPaths,
        _sc: &SshConfig,
        _tx: UnboundedSender<AppMessage>,
    ) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if !matches!(&self.panes[0].location, FileLocation::Local(p) if p.is_dir()) {
            self.panes[0].location = FileLocation::Local(paths.home.clone());
        }
        if !matches!(&self.panes[1].location, FileLocation::Local(p) if p.is_dir()) {
            self.panes[1].location = FileLocation::Local(paths.prefix.clone());
        }
        let show_hidden = config.files.show_hidden;
        for i in 0..2 {
            if let Some(path) = self.panes[i].location.local_path().map(|p| p.to_path_buf()) {
                self.load_local(i, path, show_hidden);
            }
        }
    }

    pub fn load_local(
        &mut self,
        pane: usize,
        path: PathBuf,
        show_hidden: bool,
    ) -> Option<(String, bool)> {
        let target = if path.is_dir() {
            path
        } else {
            path.parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        self.panes[pane].generation = self.panes[pane].generation.wrapping_add(1);
        self.panes[pane].selected = None;
        match fsops::list_local(&target, show_hidden) {
            Ok(entries) => {
                self.panes[pane].location = FileLocation::Local(target);
                self.panes[pane].entries = entries.into_iter().map(ListEntry::from_local).collect();
                self.panes[pane].error = None;
                self.panes[pane].loading = false;
                None
            }
            Err(err) => {
                let msg = format!("не удалось открыть {}: {err}", target.display());
                self.panes[pane].location = FileLocation::Local(target);
                self.panes[pane].entries.clear();
                self.panes[pane].error = Some(err.to_string());
                self.panes[pane].loading = false;
                Some((msg, true))
            }
        }
    }

    pub fn go_up_local(path: &Path) -> PathBuf {
        path.parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    pub fn refresh_pane_async(
        &mut self,
        pane: usize,
        paths: &AutarkPaths,
        config: &Config,
        ssh_paths: &SshPaths,
        ssh_config: &SshConfig,
        tx: UnboundedSender<AppMessage>,
    ) {
        let location = self.panes[pane].location.clone();
        match location {
            FileLocation::Local(path) => {
                if let Some(toast) = self.load_local(pane, path, config.files.show_hidden) {
                    let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::OperationDone(Err(
                        toast.0,
                    ))));
                }
            }
            FileLocation::Sftp { profile_id, path } => {
                self.load_sftp(
                    pane,
                    profile_id,
                    Some(path),
                    config.files.show_hidden,
                    ssh_paths,
                    ssh_config,
                    tx,
                );
            }
            FileLocation::Saf {
                root_uri,
                doc_uri,
                path,
                stack,
            } => {
                self.load_saf(pane, root_uri, doc_uri, path, stack, tx);
            }
        }
        let _ = paths;
    }

    pub fn load_sftp(
        &mut self,
        pane: usize,
        profile_id: String,
        path: Option<String>,
        show_hidden: bool,
        ssh_paths: &SshPaths,
        ssh_config: &SshConfig,
        tx: UnboundedSender<AppMessage>,
    ) {
        let Some(profile) = ssh_config
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::OperationDone(Err(
                format!("SSH-профиль {profile_id} не найден"),
            ))));
            return;
        };
        if profile.auth == autark_ssh::AuthMethod::Password {
            let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::OperationDone(Err(
                "SFTP с профилем по паролю недоступен; используйте профиль с ключом".into(),
            ))));
            return;
        }
        let generation = self.panes[pane].generation.wrapping_add(1);
        self.panes[pane].generation = generation;
        self.panes[pane].loading = true;
        self.panes[pane].error = None;
        self.panes[pane].selected = None;
        let sp = ssh_paths.clone();
        let target = path.unwrap_or_default();
        let profile_id_clone = profile.id.clone();
        let tx_inner = tx.clone();
        std::thread::spawn(move || {
            let result = autark_ssh::block_on(async {
                let conn = autark_ssh::connect_sftp(&sp, &profile, None)
                    .await
                    .map_err(|e| e.to_string())?;
                let home = conn.home().await.map_err(|e| e.to_string())?;
                let dir = if target.is_empty() { home } else { target };
                let list = conn.list(&dir).await.map_err(|e| e.to_string())?;
                Ok::<(String, Vec<autark_ssh::RemoteEntry>), String>((dir, list))
            });
            let message = match result {
                Ok((dir, list)) => {
                    let entries = list
                        .into_iter()
                        .filter(|e| show_hidden || !e.name.starts_with('.'))
                        .map(|e| ListEntry {
                            name: e.name,
                            is_dir: e.is_dir,
                            is_symlink: false,
                            size: e.size,
                            local: None,
                            remote_doc: None,
                        })
                        .collect();
                    FilesMessage::PaneLoaded {
                        pane,
                        generation,
                        location: FileLocation::Sftp {
                            profile_id: profile_id_clone,
                            path: dir,
                        },
                        entries,
                        error: None,
                    }
                }
                Err(err) => FilesMessage::PaneLoaded {
                    pane,
                    generation,
                    location: FileLocation::Sftp {
                        profile_id: profile_id_clone,
                        path: String::new(),
                    },
                    entries: Vec::new(),
                    error: Some(err),
                },
            };
            let _ = tx_inner.unbounded_send(AppMessage::Files(message));
        });
    }

    pub fn load_saf(
        &mut self,
        pane: usize,
        root_uri: String,
        doc_uri: String,
        path: String,
        stack: Vec<(String, String)>,
        tx: UnboundedSender<AppMessage>,
    ) {
        let generation = self.panes[pane].generation.wrapping_add(1);
        self.panes[pane].generation = generation;
        let result = platform::saf_list(&root_uri, &doc_uri);
        match result {
            Ok(entries) => {
                let list = entries
                    .into_iter()
                    .map(|e| ListEntry {
                        name: e.name,
                        is_dir: e.is_dir,
                        is_symlink: false,
                        size: e.size,
                        local: None,
                        remote_doc: Some(e.doc_uri),
                    })
                    .collect();
                let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::PaneLoaded {
                    pane,
                    generation,
                    location: FileLocation::Saf {
                        root_uri,
                        doc_uri,
                        path,
                        stack,
                    },
                    entries: list,
                    error: None,
                }));
            }
            Err(err) => {
                let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::PaneLoaded {
                    pane,
                    generation,
                    location: FileLocation::Saf {
                        root_uri,
                        doc_uri,
                        path,
                        stack,
                    },
                    entries: Vec::new(),
                    error: Some(err),
                }));
            }
        }
    }

    fn current_local_dir(&self, pane: usize) -> Option<PathBuf> {
        self.panes[pane]
            .location
            .local_path()
            .map(|p| p.to_path_buf())
    }

    pub fn do_new_dir(&mut self, pane: usize, name: &str) -> Result<(), String> {
        if name.contains('/') {
            return Err("имя не должно содержать '/'".into());
        }
        match self.panes[pane].location.clone() {
            FileLocation::Local(path) => {
                std::fs::create_dir_all(path.join(name))
                    .map_err(|e| format!("не удалось создать папку: {e}"))?;
                self.load_local(pane, path, true);
                Ok(())
            }
            FileLocation::Sftp { profile_id, path } => {
                let target = format!("{}/{}", path.trim_end_matches('/'), name);
                let _ = (profile_id, target);
                Err("создание папок SFTP выполняется асинхронно из панели «Файлы»".into())
            }
            FileLocation::Saf { doc_uri, .. } => {
                platform::saf_mkdir(&doc_uri, name)?;
                Ok(())
            }
        }
    }

    pub fn do_rename(&mut self, pane: usize, original: &Path, name: &str) -> Result<(), String> {
        if name.contains('/') {
            return Err("имя не должно содержать '/'".into());
        }
        let new_path = original.parent().unwrap_or(Path::new("/")).join(name);
        std::fs::rename(original, &new_path)
            .map_err(|e| format!("не удалось переименовать: {e}"))?;
        if let Some(dir) = self.current_local_dir(pane) {
            self.load_local(pane, dir, true);
        }
        Ok(())
    }

    pub fn do_archive(&mut self, pane: usize, source: &Path, name: &str) -> Result<(), String> {
        let dir = self
            .current_local_dir(pane)
            .ok_or("архивы доступны только в локальных панелях")?;
        let dest = dir.join(name);
        if dest.exists() {
            return Err(format!("{} уже существует", dest.display()));
        }
        fsops::create_archive(source, &dest).map_err(|e| format!("ошибка архивации: {e}"))?;
        self.load_local(pane, dir, true);
        Ok(())
    }

    pub fn handle_message(
        &mut self,
        msg: FilesMessage,
        config: &Config,
        paths: &AutarkPaths,
        ssh_paths: &SshPaths,
        ssh_config: &SshConfig,
        tx: UnboundedSender<AppMessage>,
    ) -> Option<(String, bool)> {
        match msg {
            FilesMessage::PaneLoaded {
                pane,
                generation,
                location,
                entries,
                error,
            } => {
                if self.panes[pane].generation != generation {
                    return None;
                }
                self.panes[pane].loading = false;
                self.panes[pane].entries = entries;
                self.panes[pane].error = error.clone();
                self.panes[pane].location = location;
                error.map(|e| (e, true))
            }
            FilesMessage::OperationDone(result) => match result {
                Ok(msg) => Some((msg, false)),
                Err(err) => Some((err, true)),
            },
            FilesMessage::SftpOperationDone {
                pane,
                generation,
                location,
                message,
                refresh,
                refresh_other,
            } => {
                let mut toast = None;
                match message {
                    Ok(msg) => toast = Some((msg, false)),
                    Err(err) => toast = Some((err, true)),
                }
                if refresh {
                    // Reload the pane using its updated location.
                    match location {
                        FileLocation::Sftp { profile_id, path } => {
                            self.load_sftp(
                                pane,
                                profile_id,
                                Some(path),
                                config.files.show_hidden,
                                ssh_paths,
                                ssh_config,
                                tx.clone(),
                            );
                        }
                        FileLocation::Local(path) => {
                            if let Some((msg, is_err)) =
                                self.load_local(pane, path, config.files.show_hidden)
                            {
                                toast = Some((msg, is_err));
                            }
                        }
                        FileLocation::Saf {
                            root_uri,
                            doc_uri,
                            path,
                            stack,
                        } => {
                            self.load_saf(pane, root_uri, doc_uri, path, stack, tx.clone());
                        }
                    }
                }
                if let Some(other) = refresh_other {
                    if other < self.panes.len() {
                        self.refresh_pane_async(
                            other,
                            paths,
                            config,
                            ssh_paths,
                            ssh_config,
                            tx,
                        );
                    }
                }
                let _ = generation;
                toast
            }
        }
    }

    pub fn sftp_mkdir_async(
        &mut self,
        pane: usize,
        profile_id: String,
        dir: String,
        name: &str,
        ssh_paths: &SshPaths,
        ssh_config: &SshConfig,
        tx: UnboundedSender<AppMessage>,
    ) {
        if name.contains('/') || name.is_empty() {
            let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::OperationDone(Err(
                "имя не должно содержать '/'".into(),
            ))));
            return;
        }
        let Some(profile) = ssh_config
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::OperationDone(Err(
                "SSH-профиль не найден".into(),
            ))));
            return;
        };
        let target = format!("{}/{}", dir.trim_end_matches('/'), name);
        let sp = ssh_paths.clone();
        let location = self.panes[pane].location.clone();
        let generation = self.panes[pane].generation;
        let tx_inner = tx.clone();
        std::thread::spawn(move || {
            let result = autark_ssh::block_on(async {
                let conn = autark_ssh::connect_sftp(&sp, &profile, None)
                    .await
                    .map_err(|e| e.to_string())?;
                conn.mkdir(&target).await.map_err(|e| e.to_string())
            });
            let msg = match result {
                Ok(()) => Ok(format!("создано {target}")),
                Err(e) => Err(format!("не удалось создать папку: {e}")),
            };
            let _ = tx_inner.unbounded_send(AppMessage::Files(FilesMessage::SftpOperationDone {
                pane,
                generation,
                location,
                message: msg,
                refresh: true,
                refresh_other: None,
            }));
        });
    }

    pub fn sftp_operation_error(&self, pane: usize) -> Option<String> {
        self.panes[pane].error.clone()
    }
}

// ── Rendering ────────────────────────────────────────────────────────────────

fn pane_header(app: &AutarkApp, pane_idx: usize, p: &Palette, count: usize) -> AnyElement {
    let pane = &app.files.panes[pane_idx];
    let active = app.files.active == pane_idx;
    let label = match &pane.location {
        FileLocation::Local(path) => {
            let s = path.display().to_string();
            let home = app.paths.home.display().to_string();
            let prefix = app.paths.prefix.display().to_string();
            if s == home {
                "~".into()
            } else if let Some(rest) = s.strip_prefix(&format!("{home}/")) {
                format!("~/{rest}")
            } else if s == prefix {
                "префикс".into()
            } else if let Some(rest) = s.strip_prefix(&format!("{prefix}/")) {
                format!("префикс/{rest}")
            } else {
                s
            }
        }
        FileLocation::Sftp { profile_id, path } => {
            let name = app
                .ssh_config
                .profiles
                .iter()
                .find(|x| &x.id == profile_id)
                .map(|x| x.display_name())
                .unwrap_or_else(|| profile_id.clone());
            format!("{} · {}", name, if path.is_empty() { "~" } else { path })
        }
        FileLocation::Saf { path, .. } => {
            format!("SAF · {}", if path.is_empty() { "/" } else { path })
        }
    };
    div()
        .w_full()
        .h(px(size::PANE_HEADER))
        .flex_shrink_0()
        .px(px(space::S10))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S8))
        .bg(if active {
            alpha(p.selection, 0.8)
        } else {
            c(p.surface)
        })
        .border_b_1()
        .border_color(c(p.border))
        .child(
            div()
                .flex_shrink_0()
                .w(px(12.0))
                .text_size(px(font::SECTION))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(if active { c(p.accent) } else { c(p.muted) })
                .child(if pane_idx == 0 { "Л" } else { "П" }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(font::LABEL))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .text_color(if active { c(p.fg) } else { c(p.muted) })
                .child(if pane.loading { format!("{label} …") } else { label }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(font::CAPTION))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .text_color(c(p.muted))
                .child(count.to_string()),
        )
        .into_any_element()
}

fn action_button(
    id: &'static str,
    label: &str,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
    action: fn(&mut AutarkApp, &mut Context<AutarkApp>),
) -> AnyElement {
    toolbar_button(id, p, false)
        .child(label.to_string())
        .on_click(cx.listener(move |app, _ev, _window, cx| action(app, cx)))
        .into_any_element()
}

impl AutarkApp {
    fn files_other(&self) -> usize {
        1 - self.files.active
    }

    fn files_up(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let location = self.files.panes[pane].location.clone();
        let tx = self.bg_sender();
        match location {
            FileLocation::Local(path) => {
                let up = FilesState::go_up_local(&path);
                self.files
                    .load_local(pane, up, self.config.files.show_hidden);
            }
            FileLocation::Sftp { profile_id, path } => {
                let parent = autark_ssh::parent_remote(&path);
                self.files.load_sftp(
                    pane,
                    profile_id,
                    Some(parent),
                    self.config.files.show_hidden,
                    &self.ssh_paths,
                    &self.ssh_config,
                    tx,
                );
            }
            FileLocation::Saf {
                root_uri,
                doc_uri,
                path,
                mut stack,
            } => {
                if let Some((prev_uri, prev_path)) = stack.pop() {
                    self.files
                        .load_saf(pane, root_uri, prev_uri, prev_path, stack, tx);
                } else {
                    let _ = (doc_uri, path);
                }
            }
        }
        cx.notify();
    }

    fn files_go_local(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        let pane = self.files.active;
        if let Some((msg, is_err)) =
            self.files
                .load_local(pane, target, self.config.files.show_hidden)
        {
            self.show_toast(msg, is_err, cx);
        }
        cx.notify();
    }

    fn files_refresh(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let tx = self.bg_sender();
        self.files.refresh_pane_async(
            pane,
            &self.paths,
            &self.config,
            &self.ssh_paths,
            &self.ssh_config,
            tx,
        );
        cx.notify();
    }

    fn files_toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.config.files.show_hidden = !self.config.files.show_hidden;
        self.save_config();
        for i in 0..2 {
            if let Some(path) = self.files.panes[i]
                .location
                .local_path()
                .map(|p| p.to_path_buf())
            {
                self.files
                    .load_local(i, path, self.config.files.show_hidden);
            }
        }
        cx.notify();
    }

    fn files_new_dir(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let location = self.files.panes[pane].location.clone();
        match location {
            FileLocation::Local(_) => {
                self.open_prompt(
                    "Новая папка",
                    "Имя новой папки в этой панели",
                    "",
                    PromptAction::FilesNewDir { pane },
                    cx,
                );
            }
            FileLocation::Sftp { profile_id, path } => {
                self.open_prompt(
                    "Новая папка (SFTP)",
                    "Имя удалённой папки",
                    "",
                    PromptAction::FilesSftpMkdir {
                        pane,
                        profile_id,
                        path,
                    },
                    cx,
                );
            }
            FileLocation::Saf { .. } => {
                self.open_prompt(
                    "Новая папка (SAF)",
                    "Имя новой папки в дереве документов",
                    "",
                    PromptAction::FilesNewDir { pane },
                    cx,
                );
            }
        }
    }

    fn files_rename(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let location = self.files.panes[pane].location.clone();
        let Some(entry) = self.files.panes[pane].selected_entry().cloned() else {
            self.show_toast("сначала выберите элемент", false, cx);
            return;
        };
        match location {
            FileLocation::Local(_) => {
                if let Some(original) = entry.local {
                    let initial = original
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string();
                    self.open_prompt(
                        "Переименовать",
                        "Новое имя выбранного элемента",
                        initial,
                        PromptAction::FilesRename { pane, original },
                        cx,
                    );
                }
            }
            _ => {
                self.show_toast(
                    "переименование пока доступно только в локальных панелях",
                    false,
                    cx,
                );
            }
        }
    }

    fn files_delete(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let location = self.files.panes[pane].location.clone();
        let Some(entry) = self.files.panes[pane].selected_entry().cloned() else {
            self.show_toast("сначала выберите элемент", false, cx);
            return;
        };
        match location {
            FileLocation::Local(_) => {
                let Some(path) = entry.local else { return };
                if self.config.files.confirm_delete {
                    self.open_confirm(
                        "Удалить элемент?",
                        format!("{} будет удалён безвозвратно.", path.display()),
                        "Удалить",
                        ConfirmAction::FilesDelete { pane, path },
                        cx,
                    );
                } else {
                    match fsops::remove_any(&path) {
                        Ok(()) => self.files_refresh(cx),
                        Err(e) => self.show_toast(format!("ошибка удаления: {e}"), true, cx),
                    }
                }
            }
            FileLocation::Sftp { profile_id, path } => {
                let tx = self.bg_sender();
                let Some(profile) = self
                    .ssh_config
                    .profiles
                    .iter()
                    .find(|p| p.id == profile_id)
                    .cloned()
                else {
                    return;
                };
                let remote = format!("{}/{}", path.trim_end_matches('/'), entry.name);
                let is_dir = entry.is_dir;
                let sp = self.ssh_paths.clone();
                let location = FileLocation::Sftp { profile_id, path };
                let generation = self.files.panes[pane].generation;
                let err_tx = tx.clone();
                std::thread::spawn(move || {
                    let result = autark_ssh::block_on(async {
                        let conn = autark_ssh::connect_sftp(&sp, &profile, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        conn.remove(&remote, is_dir)
                            .await
                            .map_err(|e| e.to_string())
                    });
                    let msg = match result {
                        Ok(()) => Ok(format!("удалено {remote}")),
                        Err(e) => Err(format!("ошибка удаления: {e}")),
                    };
                    let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::SftpOperationDone {
                        pane,
                        generation,
                        location,
                        message: msg,
                        refresh: true,
                        refresh_other: None,
                    }));
                    let _ = &err_tx;
                });
            }
            FileLocation::Saf { .. } => {
                if let Some(uri) = entry.remote_doc {
                    match platform::saf_delete(&uri) {
                        Ok(()) => self.files_refresh(cx),
                        Err(e) => self.show_toast(e, true, cx),
                    }
                }
            }
        }
        cx.notify();
    }

    fn files_archive(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        if self.files.panes[pane].location.local_path().is_none() {
            self.show_toast("архивы создаются в локальных панелях", false, cx);
            return;
        }
        let Some(entry) = self.files.panes[pane].selected_entry().cloned() else {
            self.show_toast("выберите элемент для архивации", false, cx);
            return;
        };
        let Some(source) = entry.local else { return };
        let default_name = format!("{}.tar.zst", entry.name);
        self.open_prompt(
            "Создать архив",
            "Имя файла (.tar.zst или .zip)",
            default_name,
            PromptAction::FilesArchive { pane, source },
            cx,
        );
    }

    fn files_extract(&mut self, cx: &mut Context<Self>) {
        let pane = self.files.active;
        let Some(dir) = self.files.panes[pane]
            .location
            .local_path()
            .map(|p| p.to_path_buf())
        else {
            self.show_toast("распаковка доступна в локальных панелях", false, cx);
            return;
        };
        let Some(entry) = self.files.panes[pane].selected_entry().cloned() else {
            self.show_toast("выберите архив .zip или .tar.zst", false, cx);
            return;
        };
        let Some(path) = entry.local else { return };
        let name = entry.name.clone();
        if !(name.ends_with(".zip") || name.ends_with(".tar.zst") || name.ends_with(".tzst")) {
            self.show_toast("поддерживаются архивы .zip и .tar.zst", false, cx);
            return;
        }
        let stem = name
            .trim_end_matches(".tar.zst")
            .trim_end_matches(".tzst")
            .trim_end_matches(".zip");
        let dest = fsops::unique_destination(&dir, stem);
        match fsops::extract_archive(&path, &dest) {
            Ok(()) => {
                let msg = format!(
                    "распаковано в {}",
                    dest.file_name().and_then(|n| n.to_str()).unwrap_or("папка")
                );
                self.files
                    .load_local(pane, dir, self.config.files.show_hidden);
                self.show_toast(msg, false, cx);
            }
            Err(e) => self.show_toast(format!("ошибка распаковки: {e}"), true, cx),
        }
        cx.notify();
    }

    fn files_copy_move(&mut self, move_it: bool, cx: &mut Context<Self>) {
        let src_pane = self.files.active;
        let dst_pane = 1 - src_pane;
        let Some(entry) = self.files.panes[src_pane].selected_entry().cloned() else {
            self.show_toast("сначала выберите элемент", false, cx);
            return;
        };
        let src_loc = self.files.panes[src_pane].location.clone();
        let dst_loc = self.files.panes[dst_pane].location.clone();
        let tx = self.bg_sender();
        match (src_loc, dst_loc) {
            (FileLocation::Local(_), FileLocation::Local(dst_dir)) => {
                let Some(src_path) = entry.local else { return };
                let dest = fsops::unique_destination(&dst_dir, &entry.name);
                let result: Result<(), String> = if move_it {
                    fsops::copy_recursive(&src_path, &dest)
                        .map_err(|e| format!("ошибка копирования: {e}"))
                        .and_then(|_| {
                            fsops::remove_any(&src_path).map_err(|e| {
                                format!(
                                    "скопировано в {}, но не удалось удалить исходный элемент: {e}",
                                    dest.display()
                                )
                            })
                        })
                } else {
                    fsops::copy_recursive(&src_path, &dest)
                        .map_err(|e| format!("ошибка копирования: {e}"))
                };
                match result {
                    Ok(()) => {
                        let verb = if move_it {
                            "перенесено"
                        } else {
                            "скопировано"
                        };
                        let msg = format!("{verb} {} → {}", entry.name, dest.display());
                        for i in [src_pane, dst_pane] {
                            if let Some(dir) = self.files.panes[i]
                                .location
                                .local_path()
                                .map(|p| p.to_path_buf())
                            {
                                self.files.load_local(i, dir, self.config.files.show_hidden);
                            }
                        }
                        self.show_toast(msg, false, cx);
                    }
                    Err(e) => {
                        for i in [src_pane, dst_pane] {
                            if let Some(dir) = self.files.panes[i]
                                .location
                                .local_path()
                                .map(|p| p.to_path_buf())
                            {
                                self.files.load_local(i, dir, self.config.files.show_hidden);
                            }
                        }
                        self.show_toast(format!("ошибка передачи: {e}"), true, cx);
                    }
                }
            }
            (
                FileLocation::Local(_),
                FileLocation::Sftp {
                    profile_id,
                    path: remote_dir,
                },
            ) => {
                let Some(local) = entry.local else {
                    self.show_toast("Сначала создайте архив папки, затем скачайте его.", false, cx);
                    return;
                };
                let Some(profile) = self
                    .ssh_config
                    .profiles
                    .iter()
                    .find(|p| p.id == profile_id)
                    .cloned()
                else {
                    return;
                };
                let remote = format!("{}/{}", remote_dir.trim_end_matches('/'), entry.name);
                let sp = self.ssh_paths.clone();
                let generation = self.files.panes[dst_pane].generation;
                let location = self.files.panes[dst_pane].location.clone();
                let local_clone = local.clone();
                let name = entry.name.clone();
                std::thread::spawn(move || {
                    let result = autark_ssh::block_on(async {
                        let conn = autark_ssh::connect_sftp(&sp, &profile, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        conn.upload(&local_clone, &remote)
                            .await
                            .map_err(|e| e.to_string())
                    });
                    let msg = match result {
                        Ok(_) => {
                            if move_it {
                                let _ = fsops::remove_any(&local_clone);
                            }
                            Ok(format!("загружено {name} → {remote}"))
                        }
                        Err(e) => Err(format!("ошибка загрузки: {e}")),
                    };
                    let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::SftpOperationDone {
                        pane: dst_pane,
                        generation,
                        location,
                        message: msg,
                        refresh: true,
                        refresh_other: if move_it { Some(src_pane) } else { None },
                    }));
                });
            }
            (
                FileLocation::Sftp {
                    profile_id,
                    path: remote_dir,
                },
                FileLocation::Local(dst_dir),
            ) => {
                if entry.is_dir {
                    self.show_toast("скачивайте отдельные файлы; папки — архивом", false, cx);
                    return;
                }
                let Some(profile) = self
                    .ssh_config
                    .profiles
                    .iter()
                    .find(|p| p.id == profile_id)
                    .cloned()
                else {
                    return;
                };
                let remote = format!("{}/{}", remote_dir.trim_end_matches('/'), entry.name);
                let dest = fsops::unique_destination(&dst_dir, &entry.name);
                let sp = self.ssh_paths.clone();
                let src_location = self.files.panes[src_pane].location.clone();
                let generation = self.files.panes[src_pane].generation;
                let name = entry.name.clone();
                std::thread::spawn(move || {
                    let result = autark_ssh::block_on(async {
                        let conn = autark_ssh::connect_sftp(&sp, &profile, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        conn.download(&remote, &dest)
                            .await
                            .map_err(|e| e.to_string())?;
                        if move_it {
                            conn.remove(&remote, false)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        Ok::<(), String>(())
                    });
                    let msg = match result {
                        Ok(_) => Ok(format!("скачано {name} → {}", dest.display())),
                        Err(e) => Err(format!("ошибка скачивания: {e}")),
                    };
                    let _ = tx.unbounded_send(AppMessage::Files(FilesMessage::SftpOperationDone {
                        pane: src_pane,
                        generation,
                        location: src_location,
                        message: msg,
                        refresh: move_it,
                        refresh_other: Some(dst_pane),
                    }));
                });
            }
            (FileLocation::Saf { .. }, FileLocation::Local(dst_dir)) => {
                if entry.is_dir {
                    self.show_toast("папки SAF пока нельзя импортировать рекурсивно", false, cx);
                    return;
                }
                let Some(uri) = entry.remote_doc else { return };
                let dest = fsops::unique_destination(&dst_dir, &entry.name);
                match platform::saf_import(&uri, &dest) {
                    Ok(()) => {
                        if let Some(dir) = self.files.panes[dst_pane]
                            .location
                            .local_path()
                            .map(|p| p.to_path_buf())
                        {
                            self.files
                                .load_local(dst_pane, dir, self.config.files.show_hidden);
                        }
                        self.show_toast(
                            format!("импортировано {} → {}", entry.name, dest.display()),
                            false,
                            cx,
                        );
                    }
                    Err(e) => self.show_toast(format!("ошибка импорта SAF: {e}"), true, cx),
                }
            }
            _ => self.show_toast(
                "выберите локальный источник и назначение (локально или SFTP)",
                false,
                cx,
            ),
        }
        cx.notify();
    }

    fn files_start_sftp(&mut self, cx: &mut Context<Self>) {
        if self.ssh_config.profiles.is_empty() {
            self.show_toast(
                "сначала добавьте SSH-профиль с ключом (инструмент SSH)",
                false,
                cx,
            );
            return;
        }
        let profiles = self.ssh_config.profiles.clone();
        let index = self.files.sftp_cycle % profiles.len();
        self.files.sftp_cycle = self.files.sftp_cycle.wrapping_add(1);
        let profile_id = profiles[index].id.clone();
        let pane = self.files.active;
        let tx = self.bg_sender();
        let sp = self.ssh_paths.clone();
        let sc = self.ssh_config.clone();
        self.files.load_sftp(
            pane,
            profile_id,
            None,
            self.config.files.show_hidden,
            &sp,
            &sc,
            tx,
        );
        cx.notify();
    }

    fn files_start_saf(&mut self, cx: &mut Context<Self>) {
        if !platform::IS_ANDROID {
            self.show_toast("SAF доступен только на Android", false, cx);
            return;
        }
        if let Err(e) = platform::saf_pick_tree() {
            self.show_toast(e, true, cx);
            return;
        }
        self.files.awaiting_saf = true;
        cx.spawn(async move |this, cx| {
            for _ in 0..240 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let done = this
                    .update(cx, |app, cx| {
                        let picked = platform::saf_take_picked_tree();
                        match picked {
                            Some(uri) => {
                                app.files.awaiting_saf = false;
                                let pane = app.files.active;
                                let tx = app.bg_sender();
                                app.files.load_saf(
                                    pane,
                                    uri.clone(),
                                    uri,
                                    "/".into(),
                                    Vec::new(),
                                    tx,
                                );
                                cx.notify();
                                true
                            }
                            None => {
                                if !app.files.awaiting_saf {
                                    true
                                } else {
                                    false
                                }
                            }
                        }
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        });
        cx.notify();
    }
}

fn select_entry(app: &mut AutarkApp, pane: usize, idx: usize, cx: &mut Context<AutarkApp>) {
    app.files.active = pane;
    let was_selected = app.files.panes[pane].selected == Some(idx);
    app.files.panes[pane].selected = Some(idx);
    let Some(entry) = app.files.panes[pane].entries.get(idx).cloned() else {
        return;
    };
    if entry.is_dir && was_selected {
        open_entry(app, pane, entry, cx);
    } else {
        cx.notify();
    }
}

fn open_entry(app: &mut AutarkApp, pane: usize, entry: ListEntry, cx: &mut Context<AutarkApp>) {
    let location = app.files.panes[pane].location.clone();
    let tx = app.bg_sender();
    match location {
        FileLocation::Local(dir) => {
            if let Some(path) = entry.local {
                if let Some((msg, is_err)) =
                    app.files
                        .load_local(pane, path, app.config.files.show_hidden)
                {
                    app.show_toast(msg, is_err, cx);
                }
            }
            let _ = dir;
        }
        FileLocation::Sftp { profile_id, path } => {
            let next = format!("{}/{}", path.trim_end_matches('/'), entry.name);
            let sp = app.ssh_paths.clone();
            let sc = app.ssh_config.clone();
            app.files.load_sftp(
                pane,
                profile_id,
                Some(next),
                app.config.files.show_hidden,
                &sp,
                &sc,
                tx,
            );
        }
        FileLocation::Saf {
            root_uri,
            doc_uri,
            path,
            mut stack,
        } => {
            let next_path = format!("{}/{}", path.trim_end_matches('/'), entry.name);
            stack.push((doc_uri, path));
            if let Some(child) = entry.remote_doc {
                app.files
                    .load_saf(pane, root_uri, child, next_path, stack, tx);
            }
        }
    }
    cx.notify();
}

fn render_pane(
    app: &mut AutarkApp,
    pane_idx: usize,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let pane = &app.files.panes[pane_idx];
    let entries = pane.entries.clone();
    let selected = pane.selected;
    let error = pane.error.clone();
    let loading = pane.loading;
    let total = entries.len();

    let mut list = div()
        .id(("files-list", pane_idx))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py(px(space::S4));
    if let Some(err) = error {
        list = list.child(
            div()
                .px(px(space::S12))
                .py(px(space::S10))
                .text_size(px(font::CAPTION))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.red))
                .child(err),
        );
    }
    if loading {
        list = list.child(
            div()
                .px(px(space::S12))
                .py(px(space::S10))
                .text_size(px(font::CAPTION))
                .text_color(c(p.muted))
                .child("загрузка…"),
        );
    }
    if !loading && total == 0 && pane.error.is_none() {
        list = list.child(empty_state(
            "Папка пустая",
            "Здесь пока нет файлов",
            p,
        ));
    }
    for (idx, entry) in entries.iter().enumerate() {
        let is_sel = selected == Some(idx);
        let icon = if entry.is_dir {
            "d"
        } else if entry.is_symlink {
            "l"
        } else {
            "-"
        };
        let size = if entry.is_dir {
            String::new()
        } else {
            fsops::human_size(entry.size)
        };
        let mut row = div()
            .id(("file-row", pane_idx * 100_000 + idx))
            .w_full()
            .flex_shrink_0()
            .h(px(size::FILE_ROW))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(space::S8))
            .px(px(space::S10))
            .cursor_pointer()
            .text_size(px(font::BODY))
            .line_height(relative(CONTROL_LINE_HEIGHT))
            .child(
                div()
                    .w(px(2.0))
                    .h(px(18.0))
                    .flex_shrink_0()
                    .rounded(px(1.0))
                    .bg(if is_sel {
                        c(p.accent)
                    } else {
                        alpha(p.accent, 0.0)
                    }),
            )
            .child(
                div()
                    .w(px(12.0))
                    .flex_shrink_0()
                    .text_size(px(font::SECTION))
                    .line_height(relative(CONTROL_LINE_HEIGHT))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if entry.is_dir { c(p.accent) } else { c(p.muted) })
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(c(p.fg))
                    .child(format!(
                        "{}{}",
                        entry.name,
                        if entry.is_dir { "/" } else { "" }
                    )),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(font::CAPTION))
                    .line_height(relative(CONTROL_LINE_HEIGHT))
                    .text_color(c(p.muted))
                    .child(size),
            )
            .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, _window, cx| {
                if ev.click_count() >= 2 {
                    app.files.active = pane_idx;
                    let entry = app.files.panes[pane_idx].entries.get(idx).cloned();
                    if let Some(entry) = entry {
                        app.files.panes[pane_idx].selected = Some(idx);
                        if entry.is_dir {
                            open_entry(app, pane_idx, entry, cx);
                        } else {
                            cx.notify();
                        }
                    }
                } else {
                    select_entry(app, pane_idx, idx, cx);
                }
            }));
        if is_sel {
            row = row
                .bg(alpha(p.selection, 0.9))
                .hover(|s| s.bg(c(p.selection)))
                .active(|s| s.bg(c(p.selection)));
        } else {
            row = row
                .bg(rgba(0x00000000))
                .hover(|s| s.bg(alpha(p.overlay, 0.75)))
                .active(|s| s.bg(c(p.selection)));
        }
        list = list.child(row);
    }

    let active = app.files.active == pane_idx;
    div()
        .id(("files-pane", pane_idx))
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .border_1()
        .border_color(if active {
            alpha(p.accent, 0.65)
        } else {
            c(p.border)
        })
        .rounded(px(size::RADIUS))
        .overflow_hidden()
        .child(pane_header(app, pane_idx, p, total))
        .child(list)
        .on_click(cx.listener(move |app, _ev, _window, cx| {
            if app.files.active != pane_idx {
                app.files.active = pane_idx;
                cx.notify();
            }
        }))
        .into_any_element()
}

pub fn render_files(
    app: &mut AutarkApp,
    window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let viewport_w = window.viewport_size().width.as_f32();
    let wide = viewport_w >= 480.0;
    let narrow = viewport_w < 360.0;

    let header = header_bar(&p)
        .child(
            icon_button("files-back", &p, false)
                .child("←")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(header_title("Файлы", &p))
        .child(div().flex_1())
        .child(crate::menu_view::menu_button("files-menu", &p, cx));

    let nav_actions: Vec<AnyElement> = vec![
        action_button("files-nav-up", "вверх", &p, cx, |a, cx| a.files_up(cx)),
        action_button("files-nav-home", "~", &p, cx, |a, cx| {
            a.files_go_local(a.paths.home.clone(), cx)
        }),
        action_button("files-nav-prefix", "префикс", &p, cx, |a, cx| {
            a.files_go_local(a.paths.prefix.clone(), cx)
        }),
        action_button("files-nav-root", "/", &p, cx, |a, cx| {
            a.files_go_local(PathBuf::from("/"), cx)
        }),
        action_button("files-nav-saf", "SAF", &p, cx, |a, cx| a.files_start_saf(cx)),
        action_button("files-nav-sftp", "SFTP", &p, cx, |a, cx| a.files_start_sftp(cx)),
        toolbar_button("files-toggle-hidden", &p, app.config.files.show_hidden)
            .child(if wide { "скрытые файлы" } else { "скрытые" })
            .on_click(cx.listener(|app, _ev, _window, cx| app.files_toggle_hidden(cx)))
            .into_any_element(),
        action_button("files-refresh", "обновить", &p, cx, |a, cx| a.files_refresh(cx)),
    ];
    let op_actions: Vec<AnyElement> = vec![
        action_button(
            "files-op-mkdir",
            if narrow { "+ папка" } else { "создать папку" },
            &p,
            cx,
            |a, cx| a.files_new_dir(cx),
        ),
        action_button(
            "files-op-rename",
            if narrow { "переим." } else { "переименовать" },
            &p,
            cx,
            |a, cx| a.files_rename(cx),
        ),
        action_button("files-op-delete", "удалить", &p, cx, |a, cx| a.files_delete(cx)),
        action_button(
            "files-op-archive",
            if narrow { "архив" } else { "архивировать" },
            &p,
            cx,
            |a, cx| a.files_archive(cx),
        ),
        action_button(
            "files-op-extract",
            if narrow { "распак." } else { "распаковать" },
            &p,
            cx,
            |a, cx| a.files_extract(cx),
        ),
        action_button(
            "files-op-copy",
            if narrow { "копия →" } else { "копировать →" },
            &p,
            cx,
            |a, cx| a.files_copy_move(false, cx),
        ),
        action_button(
            "files-op-move",
            if narrow { "перенос →" } else { "переместить →" },
            &p,
            cx,
            |a, cx| a.files_copy_move(true, cx),
        ),
    ];

    let toolbar = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2))
        .px(px(space::S8))
        .py(px(space::S6))
        .bg(c(p.bg))
        .border_b_1()
        .border_color(alpha(p.border, 0.65))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2))
                .children(nav_actions),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2))
                .children(op_actions),
        );

    let panes = div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .gap(px(space::S8))
        .p(px(space::S8))
        .child(render_pane(app, 0, &p, cx))
        .child(render_pane(app, 1, &p, cx));

    let hint = div()
        .w_full()
        .h(px(size::FOOTER))
        .flex_shrink_0()
        .px(px(space::S12))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(space::S8))
        .bg(c(p.surface))
        .border_t_1()
        .border_color(c(p.border))
        .text_size(px(font::CAPTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(c(p.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child("двойное касание — открыть · → другая панель"),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(if app.files.active == 0 {
                    "активна: левая"
                } else {
                    "активна: правая"
                }),
        );

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .text_color(c(p.fg))
        .child(header)
        .child(toolbar)
        .child(panes)
        .child(hint)
        .into_any_element()
}
