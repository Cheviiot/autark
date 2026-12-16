//! Application state: workspaces, terminal panes, tools, keyboard and themes.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use autark_core::{
    AutarkPaths, Config, KeyAction, KeyDef, KeyInput, Layer, LayoutRegistry, Modifier, Modifiers,
    NamedKey, Theme, ThemeRegistry, UiState,
};
use autark_pkg::PkgManager;
use autark_ssh::{SshConfig, SshPaths};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::StreamExt;
use gpui::{App, AppContext, Context, FocusHandle, Focusable, KeyDownEvent, Task, Window};

use crate::bootstrap::BootInfo;
use crate::files_tool::{FilesMessage, FilesState};
use crate::input::TextField;
use crate::keyboard_view::KeyboardState;
use crate::packages_tool::{PackagesMessage, PackagesState};
use crate::platform;
use crate::ssh_tool::{SshMessage, SshUi};
use crate::terminal::{TerminalEngine, spawn_default_shell};
use crate::ui::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Terminal,
    Files,
    Ssh,
    Packages,
    Settings,
    Themes,
}

impl Tool {
    pub fn id(&self) -> &'static str {
        match self {
            Tool::Terminal => "terminal",
            Tool::Files => "files",
            Tool::Ssh => "ssh",
            Tool::Packages => "packages",
            Tool::Settings => "settings",
            Tool::Themes => "themes",
        }
    }
    pub fn from_id(id: &str) -> Option<Tool> {
        match id {
            "terminal" => Some(Tool::Terminal),
            "files" => Some(Tool::Files),
            "ssh" => Some(Tool::Ssh),
            "packages" => Some(Tool::Packages),
            "settings" => Some(Tool::Settings),
            "themes" => Some(Tool::Themes),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Tool::Terminal => "Терминал",
            Tool::Files => "Файлы",
            Tool::Ssh => "SSH",
            Tool::Packages => "Пакеты",
            Tool::Settings => "Настройки",
            Tool::Themes => "Темы",
        }
    }
    pub fn icon(&self) -> &'static str {
        match self {
            Tool::Terminal => ">_",
            Tool::Files => "ФЛ",
            Tool::Ssh => "SSH",
            Tool::Packages => "ПКГ",
            Tool::Settings => "нст",
            Tool::Themes => "темы",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDir {
    Row,
    Column,
}

#[derive(Clone, Debug)]
pub enum PaneNode {
    Leaf(usize),
    Split { dir: SplitDir, children: Vec<PaneNode> },
}

impl PaneNode {
    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            PaneNode::Leaf(id) => out.push(*id),
            PaneNode::Split { children, .. } => {
                for c in children {
                    c.leaves(out);
                }
            }
        }
    }

    pub fn contains(&self, id: usize) -> bool {
        match self {
            PaneNode::Leaf(p) => *p == id,
            PaneNode::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    fn split_leaf(&mut self, target: usize, new_id: usize, dir: SplitDir) -> bool {
        match self {
            PaneNode::Leaf(id) if *id == target => {
                let old = PaneNode::Leaf(*id);
                *self = PaneNode::Split { dir, children: vec![old, PaneNode::Leaf(new_id)] };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { children, .. } => {
                children.iter_mut().any(|c| c.split_leaf(target, new_id, dir))
            }
        }
    }

    fn remove_leaf(&mut self, target: usize) -> bool {
        match self {
            PaneNode::Leaf(id) => *id == target,
            PaneNode::Split { children, .. } => {
                let before = children.len();
                children.retain(|c| !matches!(c, PaneNode::Leaf(id) if *id == target) && !c.is_empty_after_remove(target));
                if children.len() != before || children.iter().any(|c| c.removed(target)) {
                    // handled below
                }
                // Recursive removal for nested splits.
                for c in children.iter_mut() {
                    if let PaneNode::Split { .. } = c {
                        c.remove_leaf_recursive(target);
                    }
                }
                false
            }
        }
    }

    fn removed(&self, _target: usize) -> bool {
        false
    }

    fn is_empty_after_remove(&self, _target: usize) -> bool {
        false
    }

    fn remove_leaf_recursive(&mut self, target: usize) -> bool {
        match self {
            PaneNode::Leaf(id) => *id == target,
            PaneNode::Split { children, .. } => {
                let mut removed = false;
                children.retain_mut(|c| {
                    let gone = c.remove_leaf_recursive(target);
                    if gone {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                if children.len() == 1 {
                    if let Some(only) = children.pop() {
                        *self = only;
                    }
                }
                removed
            }
        }
    }

    pub fn remove_pane(&mut self, target: usize) {
        let _ = self.remove_leaf_recursive(target);
    }
}

#[derive(Clone, Debug)]
pub struct TerminalTab {
    pub id: usize,
    pub root: PaneNode,
    pub active_pane: usize,
    pub title: String,
}

#[derive(Clone, Debug, Default)]
pub struct Workspace {
    pub tabs: Vec<TerminalTab>,
    pub active_tab: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputTarget {
    ModalPrompt,
    SshField(crate::ssh_tool::ProfileField),
    SshKeyName,
    PackagesSearch,
    SettingsIndexUrl,
    SettingsShell,
}

#[derive(Clone, Debug)]
pub struct ActiveInput {
    pub target: InputTarget,
    pub field: TextField,
}

#[derive(Clone, Debug)]
pub enum PromptAction {
    FilesNewDir { pane: usize },
    FilesRename { pane: usize, original: std::path::PathBuf },
    FilesArchive { pane: usize, source: std::path::PathBuf },
    FilesSftpMkdir { pane: usize, profile_id: String, path: String },
    SshNewKey,
    SshKeyImport,
    SshNewTunnel,
    SshTunnelName,
    SshTunnelLocalPort,
    SshTunnelRemoteHost,
    SshTunnelRemotePort,
}

#[derive(Clone, Debug)]
pub struct PromptModal {
    pub title: String,
    pub hint: String,
    pub action: PromptAction,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ConfirmAction {
    FilesDelete { pane: usize, path: std::path::PathBuf },
    SshDeleteProfile(String),
    SshDeleteTunnel(String),
    SshDeleteKey(String),
    ResetConfig,
    ResetState,
    ForgetKnownHost(String),
}

#[derive(Clone, Debug)]
pub struct ConfirmModal {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub action: ConfirmAction,
}

#[derive(Clone, Debug)]
pub enum Modal {
    Prompt(PromptModal),
    Confirm(ConfirmModal),
}

#[derive(Clone, Debug)]
pub struct SelectionDrag {
    pub pane_id: usize,
    pub start_row: usize,
    pub start_col: usize,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub token: u64,
    pub closing: bool,
}

pub enum AppMessage {
    Files(FilesMessage),
    Packages(PackagesMessage),
    Ssh(SshMessage),
    ImeText(String),
    Ipc(crate::ipc::IpcUiRequest),
}

pub struct AutarkApp {
    pub paths: AutarkPaths,
    pub config: Config,
    pub themes: ThemeRegistry,
    pub theme: Theme,
    pub theme_env: BTreeMap<String, String>,
    pub ui_state: UiState,
    pub layouts: LayoutRegistry,
    pub ssh_paths: SshPaths,
    pub ssh_config: SshConfig,
    pub pkg_manager: PkgManager,
    pub boot_info: BootInfo,
    pub boot_error: Option<String>,

    pub tool: Tool,
    pub menu_open: bool,
    pub menu_closing: bool,
    pub menu_close_token: u64,
    pub menu_close_task: Option<Task<()>>,
    pub workspaces: Vec<Workspace>,
    pub active_workspace: usize,
    pub panes: HashMap<usize, TerminalEngine>,
    pub pane_tasks: HashMap<usize, Task<()>>,
    pub next_pane_id: usize,
    pub next_tab_id: usize,

    pub keyboard: KeyboardState,
    pub input: Option<ActiveInput>,
    pub modal: Option<Modal>,
    pub selection_drag: Option<SelectionDrag>,
    pub toast: Option<Toast>,
    pub toast_token: u64,
    pub toast_task: Option<Task<()>>,
    pub last_landscape: Option<bool>,
    pub repeat_task: Option<Task<()>>,

    pub files: FilesState,
    pub ssh: SshUi,
    pub packages: PackagesState,

    pub focus_handle: FocusHandle,
    bg_tx: UnboundedSender<AppMessage>,
    #[allow(dead_code)]
    bg_task: Task<()>,
    #[allow(dead_code)]
    ime_task: Option<Task<()>>,
}

impl Focusable for AutarkApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AutarkApp {
    pub fn new(
        paths: AutarkPaths,
        boot_info: BootInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = Config::load(&paths).unwrap_or_default();
        let (themes, theme_errors) = ThemeRegistry::load(&paths.themes_dir());
        let mut warnings = boot_info.warnings.clone();
        warnings.extend(theme_errors);
        let theme = themes.resolve(&config.general.theme).clone();
        let theme_env = match theme.apply_to_environment(&paths) {
            Ok(applied) => applied.env,
            Err(err) => {
                log::warn!("theme apply failed: {err}");
                theme.env_vars()
            }
        };
        let ui_state = UiState::load(&paths);
        let (layouts, layout_errors) = LayoutRegistry::load(&paths.layouts_dir());
        warnings.extend(layout_errors);
        let ssh_paths = SshPaths::from_paths(&paths);
        let ssh_config = SshConfig::load(&ssh_paths);
        let arch = crate::bootstrap::arch_name();
        let pkg_manager = PkgManager::new(paths.clone(), arch);

        let (bg_tx, mut bg_rx): (UnboundedSender<AppMessage>, UnboundedReceiver<AppMessage>) = unbounded();
        let ipc_tx = bg_tx.clone();
        let ipc_paths = paths.clone();
        let focus_handle = cx.focus_handle();
        #[cfg(target_os = "android")]
        {
            let ime_tx = bg_tx.clone();
            gpui_mobile::set_text_input_callback(Some(Box::new(move |text: &str| {
                let _ = ime_tx.unbounded_send(AppMessage::ImeText(text.to_string()));
            })));
        }

        let mut workspace = Workspace::default();
        workspace.tabs.push(TerminalTab {
            id: 0,
            root: PaneNode::Leaf(0),
            active_pane: 0,
            title: "shell".into(),
        });
        let workspaces = vec![
            workspace,
            Workspace::default(),
            Workspace::default(),
            Workspace::default(),
        ];

        let keyboard = KeyboardState::new(&config, &layouts, &ui_state);
        let files = FilesState::new(&paths, &config, &ssh_config);
        let ssh = SshUi::new(&ssh_paths, &ssh_config);
        let packages = PackagesState::new(&pkg_manager);

        let mut app = Self {
            paths,
            config,
            themes,
            theme,
            theme_env,
            ui_state,
            layouts,
            ssh_paths,
            ssh_config,
            pkg_manager,
            boot_info: BootInfo {
                arch: boot_info.arch.clone(),
                extracted_bootstrap: boot_info.extracted_bootstrap,
                created_defaults: boot_info.created_defaults.clone(),
                warnings,
            },
            boot_error: None,
            tool: Tool::Terminal,
            menu_open: false,
            menu_closing: false,
            menu_close_token: 0,
            menu_close_task: None,
            workspaces,
            active_workspace: 0,
            panes: HashMap::new(),
            pane_tasks: HashMap::new(),
            next_pane_id: 1,
            next_tab_id: 1,
            keyboard,
            input: None,
            modal: None,
            selection_drag: None,
            toast: None,
            toast_token: 0,
            toast_task: None,
            last_landscape: None,
            repeat_task: None,
            files,
            ssh,
            packages,
            focus_handle: focus_handle.clone(),
            bg_tx,
            bg_task: cx.spawn(async move |this, cx| {
                while let Some(msg) = bg_rx.next().await {
                    let ok = this
                        .update(cx, |app, cx| {
                            app.handle_message(msg, cx);
                            cx.notify();
                        })
                        .is_ok();
                    if !ok {
                        break;
                    }
                }
            }),
            ime_task: None,
        };

        // Local IPC server for the native MCP server and CLI tools.
        crate::ipc::serve(ipc_paths, ipc_tx);

        // First shell session: launch immediately so the app opens in a terminal.
        match app.spawn_shell_pane(cx) {
            Ok(pane_id) => {
                app.workspaces[0].tabs[0].root = PaneNode::Leaf(pane_id);
                app.workspaces[0].tabs[0].active_pane = pane_id;
            }
            Err(err) => {
                app.boot_error = Some(err);
            }
        }
        app.ui_state.workspace = app.active_workspace;
        window.focus(&focus_handle, cx);
        cx.notify();
        app
    }

    // ── messaging & toasts ───────────────────────────────────────────────────

    pub fn bg_sender(&self) -> UnboundedSender<AppMessage> {
        self.bg_tx.clone()
    }

    pub fn show_toast(&mut self, message: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.toast_token = self.toast_token.wrapping_add(1);
        let token = self.toast_token;
        self.toast = Some(Toast {
            message: message.into(),
            is_error,
            token,
            closing: false,
        });
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::motion::TOAST_LIFETIME)
                .await;
            let still_visible = this
                .update(cx, |app, cx| {
                    if let Some(toast) = app.toast.as_mut().filter(|t| t.token == token) {
                        toast.closing = true;
                        cx.notify();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !still_visible {
                return;
            }
            cx.background_executor()
                .timer(crate::motion::TOAST_EXIT)
                .await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.token == token && t.closing)
                {
                    app.toast = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn handle_message(&mut self, msg: AppMessage, cx: &mut Context<Self>) {
        match msg {
            AppMessage::Files(m) => {
                let toast = self.files.handle_message(m, &self.config, &self.paths, &self.ssh_paths, &self.ssh_config, self.bg_tx.clone());
                if let Some((text, error)) = toast {
                    self.show_toast(text, error, cx);
                }
            }
            AppMessage::Packages(m) => {
                let toast = self.packages.handle_message(m, &self.paths, &self.pkg_manager);
                if let Some((text, error)) = toast {
                    self.show_toast(text, error, cx);
                }
            }
            AppMessage::Ssh(m) => {
                let toast = self.ssh.handle_message(m, &self.ssh_paths);
                if let Some((text, error)) = toast {
                    self.show_toast(text, error, cx);
                }
            }
            AppMessage::ImeText(text) => {
                self.on_ime_text(&text, cx);
            }
            AppMessage::Ipc(request) => {
                self.handle_ipc_request(request, cx);
            }
        }
    }

    // ── panes / workspaces ───────────────────────────────────────────────────

    pub fn spawn_shell_pane(&mut self, cx: &mut Context<Self>) -> Result<usize, String> {
        let (engine, rx) = spawn_default_shell(&self.paths, &self.config, &self.theme_env)?;
        let pane_id = self.next_pane_id;
        self.next_pane_id += 1;
        self.panes.insert(pane_id, engine);
        self.attach_pane_task(pane_id, rx, cx);
        Ok(pane_id)
    }

    pub fn attach_pane_task(
        &mut self,
        pane_id: usize,
        mut rx: UnboundedReceiver<autark_runtime::SessionEvent>,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                let ok = this
                    .update(cx, |app, cx| {
                        app.on_session_event(pane_id, event);
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        });
        self.pane_tasks.insert(pane_id, task);
    }

    fn on_session_event(&mut self, pane_id: usize, event: autark_runtime::SessionEvent) {
        use autark_runtime::SessionEvent;
        let Some(engine) = self.panes.get(&pane_id).cloned() else { return };
        match event {
            SessionEvent::Output(bytes) => {
                engine.feed(&bytes);
                let bell = engine.inner.borrow().bell;
                if bell {
                    platform::haptic(self.config.keyboard.haptics, 25);
                }
                let title = engine.title();
                if let Some(tab) = self.tab_containing_pane(pane_id) {
                    if !title.is_empty() {
                        tab.title = title;
                    }
                }
            }
            SessionEvent::Exit(exit) => {
                log::info!("pane {pane_id} exited: {}", exit.describe());
                engine.mark_exited(exit);
                let title = engine.title();
                if let Some(tab) = self.tab_containing_pane(pane_id) {
                    if !title.is_empty() {
                        tab.title = title;
                    }
                }
            }
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspaces[self.active_workspace.min(self.workspaces.len() - 1)]
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        let idx = self.active_workspace.min(self.workspaces.len().saturating_sub(1));
        &mut self.workspaces[idx]
    }

    pub fn active_tab(&self) -> Option<&TerminalTab> {
        let ws = self.workspace();
        ws.tabs.get(ws.active_tab).or_else(|| ws.tabs.first())
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TerminalTab> {
        let ws = self.workspace_mut();
        let idx = ws.active_tab.min(ws.tabs.len().saturating_sub(1));
        ws.tabs.get_mut(idx)
    }

    fn tab_containing_pane(&mut self, pane_id: usize) -> Option<&mut TerminalTab> {
        for ws in self.workspaces.iter_mut() {
            for tab in ws.tabs.iter_mut() {
                if tab.root.contains(pane_id) {
                    return Some(tab);
                }
            }
        }
        None
    }

    pub fn active_pane_id(&self) -> Option<usize> {
        self.active_tab().map(|t| t.active_pane)
    }

    pub fn active_engine(&self) -> Option<TerminalEngine> {
        self.active_pane_id().and_then(|id| self.panes.get(&id).cloned())
    }

    pub fn activate_pane(&mut self, pane_id: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.root.contains(pane_id) && tab.active_pane != pane_id {
                tab.active_pane = pane_id;
                cx.notify();
            }
        }
    }

    pub fn new_tab(&mut self, cx: &mut Context<Self>) -> bool {
        match self.spawn_shell_pane(cx) {
            Ok(pane_id) => {
                let id = self.next_tab_id.max(1);
                self.next_tab_id = id + 1;
                let tab = TerminalTab {
                    id,
                    root: PaneNode::Leaf(pane_id),
                    active_pane: pane_id,
                    title: "shell".into(),
                };
                let ws = self.workspace_mut();
                ws.tabs.push(tab);
                ws.active_tab = ws.tabs.len() - 1;
                self.tool = Tool::Terminal;
                self.menu_open = false;
                self.selection_drag = None;
                cx.notify();
                true
            }
            Err(err) => {
                self.show_toast(err, true, cx);
                false
            }
        }
    }

    pub fn split_active(&mut self, dir: SplitDir, cx: &mut Context<Self>) -> bool {
        let Some(old_active) = self.active_pane_id() else { return false };
        match self.spawn_shell_pane(cx) {
            Ok(new_id) => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.root.split_leaf(old_active, new_id, dir);
                    tab.active_pane = new_id;
                }
                self.tool = Tool::Terminal;
                self.menu_open = false;
                cx.notify();
                true
            }
            Err(err) => {
                self.show_toast(err, true, cx);
                false
            }
        }
    }

    pub fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        for id in leaves {
            if let Some(engine) = self.panes.remove(&id) {
                engine.terminate();
            }
            self.pane_tasks.remove(&id);
        }
        let ws = self.workspace_mut();
        let idx = ws.active_tab.min(ws.tabs.len().saturating_sub(1));
        if idx < ws.tabs.len() {
            ws.tabs.remove(idx);
        }
        if ws.tabs.is_empty() {
            ws.active_tab = 0;
            if !self.new_tab(cx) {
                return;
            }
        } else {
            ws.active_tab = idx.min(ws.tabs.len() - 1);
        }
        self.selection_drag = None;
        cx.notify();
    }

    pub fn close_active_pane(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        if leaves.len() <= 1 {
            self.close_active_tab(cx);
            return;
        }
        let active = tab.active_pane;
        if let Some(engine) = self.panes.remove(&active) {
            engine.terminate();
        }
        self.pane_tasks.remove(&active);
        if let Some(tab_mut) = self.active_tab_mut() {
            tab_mut.root.remove_pane(active);
            let mut remaining = Vec::new();
            tab_mut.root.leaves(&mut remaining);
            tab_mut.active_pane = remaining.first().copied().unwrap_or(0);
        }
        self.selection_drag = None;
        cx.notify();
    }

    pub fn switch_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.workspaces.len() {
            return;
        }
        self.active_workspace = index;
        self.ui_state.workspace = index;
        let _ = self.ui_state.save(&self.paths);
        if self.workspace().tabs.is_empty() {
            if let Ok(pane_id) = self.spawn_shell_pane(cx) {
                let id = self.next_tab_id.max(1);
                self.next_tab_id = id + 1;
                let ws = self.workspace_mut();
                ws.tabs.push(TerminalTab {
                    id,
                    root: PaneNode::Leaf(pane_id),
                    active_pane: pane_id,
                    title: "shell".into(),
                });
                ws.active_tab = 0;
            }
        }
        self.tool = Tool::Terminal;
        self.menu_open = false;
        self.selection_drag = None;
        cx.notify();
    }

    pub fn new_workspace(&mut self, cx: &mut Context<Self>) {
        if self.workspaces.len() < 8 {
            self.workspaces.push(Workspace::default());
            let idx = self.workspaces.len() - 1;
            self.switch_workspace(idx, cx);
        }
    }

    pub fn switch_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let ws = self.workspace_mut();
        if index < ws.tabs.len() {
            ws.active_tab = index;
            self.selection_drag = None;
            cx.notify();
        }
    }

    // ── tools & theme ────────────────────────────────────────────────────────

    pub fn open_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.commit_input(cx);
        // A field that belonged to the previous screen must not keep the
        // on-screen keyboard visible (or keep receiving text) in the new tool.
        self.input = None;
        self.menu_open = false;
        self.menu_closing = false;
        self.tool = tool;
        self.selection_drag = None;
        if tool != Tool::Terminal {
            self.keyboard.visible = false;
        }
        match tool {
            Tool::Files => {
                self.files.ensure_loaded(cx, &self.paths, &self.config, &self.ssh_paths, &self.ssh_config, self.bg_tx.clone());
            }
            Tool::Ssh => {
                self.ssh.reload(&self.ssh_paths);
            }
            Tool::Packages => {
                if !self.packages.loaded {
                    self.packages.refresh_index(cx, &self.pkg_manager, self.bg_tx.clone());
                }
                self.packages.refresh_installed(cx, &self.paths, self.bg_tx.clone());
            }
            Tool::Themes => {
                let (registry, _) = ThemeRegistry::load(&self.paths.themes_dir());
                self.themes = registry;
            }
            Tool::Settings => {
                self.load_settings_into_ui();
            }
            Tool::Terminal => {}
        }
        cx.notify();
    }

    pub fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_open {
            self.close_menu(cx);
        } else {
            self.menu_open = true;
            self.menu_closing = false;
            cx.notify();
        }
    }

    /// Dismiss the menu with a short exit animation. Menu navigation actions
    /// that immediately switch tools/screens still close synchronously.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if !self.menu_open || self.menu_closing {
            return;
        }
        self.menu_closing = true;
        self.menu_close_token = self.menu_close_token.wrapping_add(1);
        let token = self.menu_close_token;
        self.menu_close_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::motion::MENU_EXIT)
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.menu_closing && app.menu_close_token == token {
                    app.menu_open = false;
                    app.menu_closing = false;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn set_theme(&mut self, slug: &str, cx: &mut Context<Self>) {
        let theme = self.themes.resolve(slug).clone();
        self.config.general.theme = theme.slug.clone();
        let _ = self.config.save(&self.paths);
        match theme.apply_to_environment(&self.paths) {
            Ok(applied) => self.theme_env = applied.env,
            Err(err) => log::warn!("theme env write failed: {err}"),
        }
        self.theme = theme;
        let name = self.theme.name.clone();
        self.show_toast(format!("Тема: {name}"), false, cx);
        cx.notify();
    }

    pub fn save_config(&mut self) {
        self.config.normalize();
        if let Err(err) = self.config.save(&self.paths) {
            log::warn!("config save failed: {err}");
        }
    }

    pub fn reload_config(&mut self) {
        if let Ok(cfg) = Config::load(&self.paths) {
            self.config = cfg;
        }
    }

    // ── text inputs & modals ─────────────────────────────────────────────────

    pub fn focus_input(&mut self, target: InputTarget, text: String, secure: bool, cx: &mut Context<Self>) {
        self.commit_input(cx);
        self.input = Some(ActiveInput { target, field: TextField::new(text, secure) });
        self.keyboard.visible = self.config.keyboard.enabled;
        cx.notify();
    }

    pub fn close_input(&mut self, cx: &mut Context<Self>) {
        self.commit_input(cx);
        self.input = None;
        cx.notify();
    }

    pub fn commit_input(&mut self, _cx: &mut Context<Self>) {
        let Some(input) = self.input.as_ref() else { return };
        let text = input.field.text.clone();
        let target = input.target.clone();
        self.apply_input_text(&target, text);
    }

    fn apply_input_text(&mut self, target: &InputTarget, text: String) {
        match target {
            InputTarget::PackagesSearch => {
                self.packages.search = text;
            }
            InputTarget::SettingsIndexUrl => {
                let url = text.trim().to_string();
                if self.config.packages.index_url != url {
                    self.config.packages.index_url = url;
                    self.save_config();
                    self.pkg_manager.index_url = self.config.packages.index_url.clone();
                    self.packages.loaded = false;
                    self.packages.catalog.clear();
                    self.packages.selected = None;
                    self.packages.index_error = None;
                }
            }
            InputTarget::SettingsShell => {
                if !text.trim().is_empty() && self.config.general.shell != text {
                    self.config.general.shell = text;
                    self.save_config();
                }
            }
            InputTarget::SshField(field) => {
                if let Some(form) = self.ssh.form.as_mut() {
                    form.set_field(*field, text);
                }
            }
            InputTarget::SshKeyName => {
                self.ssh.new_key_name = text;
            }
            InputTarget::ModalPrompt => {}
        }
    }

    pub fn submit_input(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.input.clone() else { return };
        match input.target {
            InputTarget::SshField(_) => {
                self.commit_input(cx);
            }
            InputTarget::SshKeyName => {
                self.commit_input(cx);
                let name = self.ssh.new_key_name.trim().to_string();
                if name.is_empty() {
                    self.show_toast("имя ключа не задано", true, cx);
                    return;
                }
                let sp = self.ssh_paths.clone();
                match autark_ssh::generate_key(&sp, &name) {
                    Ok(info) => {
                        self.ssh.reload(&sp);
                        self.ssh.new_key_name.clear();
                        self.input = None;
                        self.show_toast(format!("ключ {} создан", info.name), false, cx);
                    }
                    Err(err) => self.show_toast(err.to_string(), true, cx),
                }
            }
            InputTarget::ModalPrompt => {
                self.submit_prompt(cx);
            }
            _ => {
                self.commit_input(cx);
                self.input = None;
            }
        }
        cx.notify();
    }

    pub fn open_prompt(&mut self, title: impl Into<String>, hint: impl Into<String>, initial: impl Into<String>, action: PromptAction, cx: &mut Context<Self>) {
        self.commit_input(cx);
        self.input = Some(ActiveInput {
            target: InputTarget::ModalPrompt,
            field: TextField::new(initial, false),
        });
        self.modal = Some(Modal::Prompt(PromptModal {
            title: title.into(),
            hint: hint.into(),
            action,
            error: None,
        }));
        self.keyboard.visible = self.config.keyboard.enabled;
        cx.notify();
    }

    pub fn open_confirm(&mut self, title: impl Into<String>, message: impl Into<String>, confirm_label: impl Into<String>, action: ConfirmAction, cx: &mut Context<Self>) {
        self.commit_input(cx);
        self.input = None;
        self.modal = Some(Modal::Confirm(ConfirmModal {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            action,
        }));
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        if matches!(self.input.as_ref().map(|i| &i.target), Some(InputTarget::ModalPrompt)) {
            self.input = None;
        }
        cx.notify();
    }

    pub fn submit_prompt_public(&mut self, cx: &mut Context<Self>) {
        self.submit_prompt(cx);
    }

    fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Prompt(prompt)) = self.modal.clone() else { return };
        let Some(input) = self.input.clone() else { return };
        let value = input.field.text.trim().to_string();
        if value.is_empty() {
            if let Some(Modal::Prompt(p)) = self.modal.as_mut() {
                p.error = Some("значение не может быть пустым".into());
            }
            cx.notify();
            return;
        }
        let result: Result<Option<String>, String> = match &prompt.action {
            PromptAction::FilesNewDir { pane } => self
                .files
                .do_new_dir(*pane, &value)
                .map(|_| None),
            PromptAction::FilesRename { pane, original } => self
                .files
                .do_rename(*pane, original, &value)
                .map(|_| None),
            PromptAction::FilesArchive { pane, source } => self
                .files
                .do_archive(*pane, source, &value)
                .map(|_| None),
            PromptAction::FilesSftpMkdir { pane, profile_id, path } => {
                let sp = self.ssh_paths.clone();
                let sc = self.ssh_config.clone();
                let tx = self.bg_sender();
                self.files.sftp_mkdir_async(*pane, profile_id.clone(), path.clone(), &value, &sp, &sc, tx);
                Ok(None)
            }
            PromptAction::SshNewTunnel => {
                self.ssh_add_tunnel_from_spec(&value, cx);
                Ok(None)
            }
            PromptAction::SshKeyImport => {
                let sp = self.ssh_paths.clone();
                let parts: Vec<&str> = value.split_whitespace().collect();
                let (name, source) = if parts.len() >= 2 {
                    (parts[0].to_string(), parts[1..].join(" "))
                } else {
                    (self.ssh.key_name_for_import(), value.clone())
                };
                match autark_ssh::import_key(&sp, &name, std::path::Path::new(&source)) {
                    Ok(info) => {
                        self.ssh.reload(&self.ssh_paths);
                        Ok(Some(format!("ключ {} импортирован", info.name)))
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
            PromptAction::SshNewKey => {
                let sp = self.ssh_paths.clone();
                autark_ssh::generate_key(&sp, &value)
                    .map(|info| Some(format!("ключ {} создан", info.name)))
                    .map_err(|e| e.to_string())
            }
            _ => Ok(None),
        };
        match result {
            Ok(message) => {
                self.modal = None;
                self.input = None;
                if matches!(
                    prompt.action,
                    PromptAction::FilesNewDir { .. }
                        | PromptAction::FilesRename { .. }
                        | PromptAction::FilesArchive { .. }
                ) {
                    let pane = self.files.active;
                    let tx = self.bg_sender();
                    self.files.refresh_pane_async(pane, &self.paths, &self.config, &self.ssh_paths, &self.ssh_config, tx);
                }
                if matches!(prompt.action, PromptAction::SshNewKey | PromptAction::SshKeyImport) {
                    self.ssh.reload(&self.ssh_paths);
                }
                if let Some(msg) = message {
                    self.show_toast(msg, false, cx);
                } else if matches!(prompt.action, PromptAction::FilesRename { .. } | PromptAction::FilesArchive { .. }) {
                    self.show_toast("готово", false, cx);
                }
                cx.notify();
            }
            Err(err) => {
                if let Some(Modal::Prompt(p)) = self.modal.as_mut() {
                    p.error = Some(err);
                }
                cx.notify();
            }
        }
    }

    pub fn confirm_modal(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Confirm(m)) = self.modal.clone() else { return };
        self.modal = None;
        match m.action {
            ConfirmAction::FilesDelete { pane, path } => {
                match crate::fsops::remove_any(&path) {
                    Ok(()) => {
                        let _ = self.files.handle_message(FilesMessage::OperationDone(Ok("удалено".into())), &self.config, &self.paths, &self.ssh_paths, &self.ssh_config, self.bg_tx.clone());
                        let pane = self.files.active;
                        let tx = self.bg_tx.clone();
                        self.files.refresh_pane_async(pane, &self.paths, &self.config, &self.ssh_paths, &self.ssh_config, tx);
                    }
                    Err(e) => self.show_toast(format!("ошибка удаления: {e}"), true, cx),
                }
            }
            ConfirmAction::SshDeleteProfile(id) => {
                self.ssh_config.profiles.retain(|p| p.id != id);
                let _ = self.ssh_config.save(&self.ssh_paths);
                self.ssh.reload(&self.ssh_paths);
                self.show_toast("профиль удалён", false, cx);
            }
            ConfirmAction::SshDeleteTunnel(id) => {
                self.ssh_config.tunnels.retain(|t| t.id != id);
                let _ = self.ssh_config.save(&self.ssh_paths);
                self.ssh.reload(&self.ssh_paths);
                self.show_toast("туннель удалён", false, cx);
            }
            ConfirmAction::SshDeleteKey(name) => {
                match autark_ssh::delete_key(&self.ssh_paths, &name) {
                    Ok(()) => {
                        self.ssh.reload(&self.ssh_paths);
                        self.show_toast(format!("ключ {name} удалён"), false, cx);
                    }
                    Err(e) => self.show_toast(e.to_string(), true, cx),
                }
            }
            ConfirmAction::ResetConfig => {
                self.config = Config::default();
                self.save_config();
                self.theme = self.themes.resolve(&self.config.general.theme).clone();
                self.load_settings_into_ui();
                self.show_toast("настройки сброшены", false, cx);
            }
            ConfirmAction::ResetState => {
                self.ui_state = UiState::default();
                let _ = self.ui_state.save(&self.paths);
                self.show_toast("состояние интерфейса сброшено", false, cx);
            }
            ConfirmAction::ForgetKnownHost(host) => {
                if let Ok(text) = std::fs::read_to_string(&self.ssh_paths.known_hosts) {
                    let kept: Vec<&str> = text
                        .lines()
                        .filter(|l| !l.starts_with(&format!("{host} ")) && !l.starts_with(&format!("[{host}]:")))
                        .collect();
                    let _ = autark_core::config::write_atomic(
                        &self.ssh_paths.known_hosts,
                        format!("{}\n", kept.join("\n")).as_bytes(),
                    );
                }
                self.ssh.reload(&self.ssh_paths);
                self.show_toast(format!("ключ узла {host} забыт"), false, cx);
            }
        }
        cx.notify();
    }

    fn load_settings_into_ui(&mut self) {
        // The Settings view reads config directly; nothing cached here yet.
    }

    // ── keyboard input routing ───────────────────────────────────────────────

    pub fn current_layout_name(&self) -> String {
        let name = self
            .ui_state
            .keyboard_layout
            .clone()
            .unwrap_or_else(|| self.config.keyboard.layout.clone());
        if self.config.keyboard.languages.iter().any(|l| l == &name) && self.layouts.get(&name).is_some() {
            name
        } else {
            self.config.keyboard.languages.first().cloned().unwrap_or_else(|| "en".into())
        }
    }

    pub fn cycle_language(&mut self, cx: &mut Context<Self>) {
        let langs = &self.config.keyboard.languages;
        if langs.is_empty() {
            return;
        }
        let current = self.current_layout_name();
        let idx = langs.iter().position(|l| l == &current).unwrap_or(0);
        let next = langs[(idx + 1) % langs.len()].clone();
        self.ui_state.keyboard_layout = Some(next.clone());
        let _ = self.ui_state.save(&self.paths);
        let title = self.layouts.resolve(&next).title.clone();
        self.show_toast(format!("Раскладка: {title}"), false, cx);
    }

    pub fn toggle_keyboard(&mut self, cx: &mut Context<Self>) {
        self.keyboard.visible = !self.keyboard.visible;
        if !self.keyboard.visible {
            platform::hide_system_keyboard();
        }
        cx.notify();
    }

    pub fn show_system_keyboard(&mut self, cx: &mut Context<Self>) {
        self.keyboard.visible = false;
        platform::show_system_keyboard();
        cx.notify();
    }

    /// Convert a GPUI physical keystroke into a logical key input.
    fn keystroke_input(event: &KeyDownEvent) -> Option<(KeyInput, Modifiers)> {
        let ks = &event.keystroke;
        let mods = Modifiers {
            shift: ks.modifiers.shift,
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            super_key: ks.modifiers.platform,
        };
        if let Some(named) = NamedKey::from_name(&ks.key) {
            return Some((KeyInput::Named(named), mods));
        }
        let ch = if let Some(s) = ks.key_char.as_ref() {
            s.chars().next()
        } else {
            let mut chars = ks.key.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => {
                    if mods.shift && c.is_alphabetic() && !c.is_uppercase() {
                        Some(c.to_uppercase().next().unwrap_or(c))
                    } else {
                        Some(c)
                    }
                }
                _ => None,
            }
        }?;
        // Ignore control characters produced by command shortcuts.
        if ch.is_control() {
            return None;
        }
        Some((KeyInput::Char(ch), mods))
    }

    pub fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Modal confirm: Escape/Enter.
        if let Some(Modal::Confirm(_)) = self.modal {
            if event.keystroke.key == "escape" {
                self.close_modal(cx);
            } else if event.keystroke.key == "enter" {
                self.confirm_modal(cx);
            }
            return;
        }
        if self.menu_open && self.modal.is_none() {
            // The menu is modal: Escape dismisses it and other keys must not
            // leak into a text field hidden behind the menu backdrop.
            if event.keystroke.key == "escape" {
                self.close_menu(cx);
            }
            return;
        }
        if matches!(self.modal, Some(Modal::Prompt(_))) {
            if event.keystroke.key == "escape" {
                self.close_modal(cx);
                return;
            }
            if event.keystroke.key == "enter" {
                self.submit_prompt(cx);
                return;
            }
        }
        if let Some((input, mods)) = Self::keystroke_input(event) {
            if self.input.is_some() {
                if event.keystroke.key == "escape" {
                    self.close_input(cx);
                    return;
                }
                if event.keystroke.key == "enter" {
                    self.submit_input(cx);
                    return;
                }
                let Some(active) = self.input.as_mut() else { return };
                if mods.ctrl && matches!(input, KeyInput::Char('v')) {
                    if let Some(text) = platform::get_clipboard() {
                        active.field.insert(&text);
                    }
                } else if mods.ctrl && matches!(input, KeyInput::Char('c')) {
                    // nothing selected; ignore
                } else {
                    active.field.handle_key(input, mods);
                }
                let (target, text) = (active.target.clone(), active.field.text.clone());
                self.apply_input_text(&target, text);
                cx.notify();
                return;
            }
            if self.tool == Tool::Terminal || self.tool == Tool::Files || self.tool == Tool::Ssh {
                if mods.ctrl && mods.shift {
                    match input {
                        KeyInput::Char('c') | KeyInput::Char('C') => {
                            self.copy_from_active(cx);
                            return;
                        }
                        KeyInput::Char('v') | KeyInput::Char('V') => {
                            self.paste_to_active(cx);
                            return;
                        }
                        _ => {}
                    }
                }
            }
            if self.tool == Tool::Terminal {
                if let Some(engine) = self.active_engine() {
                    engine.send_key(input, mods);
                    self.keyboard.visible = self.config.keyboard.enabled;
                    cx.notify();
                }
            }
        }
    }

    pub fn on_ime_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(active) = self.input.as_mut() {
            active.field.insert(text);
            let (target, value) = (active.target.clone(), active.field.text.clone());
            self.apply_input_text(&target, value);
        } else if self.tool == Tool::Terminal {
            if let Some(engine) = self.active_engine() {
                engine.write(text.as_bytes());
            }
        }
        cx.notify();
    }

    pub fn copy_from_active(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.input.as_ref() {
            platform::set_clipboard(&active.field.text);
            self.show_toast("скопировано", false, cx);
            return;
        }
        if let Some(engine) = self.active_engine() {
            if engine.copy_selection().is_some() {
                self.show_toast("скопировано", false, cx);
            } else {
                self.show_toast("ничего не выбрано", false, cx);
            }
        }
    }

    pub fn paste_to_active(&mut self, cx: &mut Context<Self>) {
        let Some(text) = platform::get_clipboard() else {
            self.show_toast("буфер обмена пуст", false, cx);
            return;
        };
        if let Some(active) = self.input.as_mut() {
            active.field.insert(&text);
            let (target, value) = (active.target.clone(), active.field.text.clone());
            self.apply_input_text(&target, value);
        } else if let Some(engine) = self.active_engine() {
            engine.paste(&text);
        }
        cx.notify();
    }

    /// Execute a virtual keyboard key press.
    pub fn press_virtual_key(&mut self, action: &KeyAction, def: &KeyDef, cx: &mut Context<Self>) {
        let haptics = self.config.keyboard.haptics;
        let haptic_ms = self.config.keyboard.haptic_ms;
        match action {
            KeyAction::Modifier(m) => {
                self.keyboard.mods.tap(*m);
                platform::haptic(haptics, haptic_ms);
                cx.notify();
                return;
            }
            KeyAction::Layer(layer) => {
                self.keyboard.layer = match layer {
                    Layer::Alpha => Layer::Alpha,
                    Layer::Symbols => {
                        if self.keyboard.layer == Layer::Symbols { Layer::Alpha } else { Layer::Symbols }
                    }
                    Layer::Fn => {
                        if self.keyboard.layer == Layer::Fn { Layer::Alpha } else { Layer::Fn }
                    }
                };
                platform::haptic(haptics, haptic_ms);
                cx.notify();
                return;
            }
            KeyAction::ToggleLanguage => {
                self.cycle_language(cx);
                platform::haptic(haptics, haptic_ms);
                return;
            }
            KeyAction::SystemKeyboard => {
                self.show_system_keyboard(cx);
                return;
            }
            KeyAction::HideKeyboard => {
                self.keyboard.visible = false;
                platform::hide_system_keyboard();
                cx.notify();
                return;
            }
            KeyAction::Copy => {
                platform::haptic(haptics, haptic_ms);
                self.copy_from_active(cx);
                return;
            }
            KeyAction::Paste => {
                platform::haptic(haptics, haptic_ms);
                self.paste_to_active(cx);
                return;
            }
            KeyAction::QuickCommand(index) => {
                if let Some(cmd) = self.config.keyboard.quick_commands.get(*index).cloned() {
                    platform::haptic(haptics, haptic_ms);
                    if let Some(active) = self.input.as_mut() {
                        active.field.insert(&cmd);
                        let (target, value) = (active.target.clone(), active.field.text.clone());
                        self.apply_input_text(&target, value);
                    } else if self.tool == Tool::Terminal {
                        if let Some(engine) = self.active_engine() {
                            engine.write(cmd.as_bytes());
                            engine.write(b"\r");
                        }
                    }
                    cx.notify();
                }
                return;
            }
            KeyAction::Char { .. } | KeyAction::Named(_) => {}
        }

        let mods_before = self.keyboard.mods.active();
        let input = match action {
            KeyAction::Char { normal, shifted } => {
                let c = if mods_before.shift { *shifted } else { *normal };
                KeyInput::Char(c)
            }
            KeyAction::Named(named) => KeyInput::Named(*named),
            _ => return,
        };

        platform::haptic(haptics, haptic_ms);
        match self.input.clone() {
            Some(mut active) => {
                if matches!(input, KeyInput::Named(NamedKey::Enter)) {
                    self.submit_input(cx);
                    return;
                }
                let consumed = active.field.handle_key(input, mods_before);
                if consumed {
                    let (target, value) = (active.target.clone(), active.field.text.clone());
                    self.input = Some(active);
                    self.apply_input_text(&target, value);
                }
                self.keyboard.mods.consume();
                self.keyboard.pressed = None;
                self.keyboard.repeat = None;
            }
            None => {
                if self.tool == Tool::Terminal {
                    if let Some(engine) = self.active_engine() {
                        engine.send_key(input, mods_before);
                    }
                    self.keyboard.mods.consume();
                }
                self.keyboard.pressed = None;
                self.keyboard.repeat = None;
            }
        }
        cx.notify();
    }

    pub fn repeat_virtual_key(&mut self, action: KeyAction, mods: Modifiers) {
        let input = match action {
            KeyAction::Char { normal, shifted } => KeyInput::Char(if mods.shift { shifted } else { normal }),
            KeyAction::Named(named) => KeyInput::Named(named),
            _ => return,
        };
        if let Some(mut active) = self.input.clone() {
            active.field.handle_key(input, mods);
            let (target, value) = (active.target.clone(), active.field.text.clone());
            self.input = Some(active);
            self.apply_input_text(&target, value);
        } else if self.tool == Tool::Terminal {
            if let Some(engine) = self.active_engine() {
                engine.send_key(input, mods);
            }
        }
    }

    pub fn virtual_key_down(&mut self, id: usize, def: &KeyDef, cx: &mut Context<Self>) {
        self.keyboard.pressed = Some(id);
        self.keyboard.repeat_token = self.keyboard.repeat_token.wrapping_add(1);
        let token = self.keyboard.repeat_token;
        let repeatable = matches!(
            def.action,
            KeyAction::Char { .. }
                | KeyAction::Named(NamedKey::Backspace | NamedKey::Delete | NamedKey::Left | NamedKey::Right | NamedKey::Up | NamedKey::Down)
        );
        let mods = self.keyboard.mods.active();
        self.press_virtual_key(&def.action, def, cx);
        if repeatable && def.repeat {
            let action = def.action.clone();
            let delay = self.config.keyboard.repeat_delay_ms;
            let interval = self.config.keyboard.repeat_interval_ms;
            self.keyboard.repeat = Some((token, action.clone()));
            self.repeat_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                loop {
                    cx.background_executor().timer(Duration::from_millis(interval)).await;
                    let keep = this
                        .update(cx, |app, cx| {
                            let still = app.keyboard.pressed == Some(id)
                                && app.keyboard.repeat.as_ref().map(|r| r.0) == Some(token);
                            if still {
                                app.repeat_virtual_key(action.clone(), mods);
                                cx.notify();
                            }
                            still
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            }));
        }
    }

    pub fn virtual_key_up(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.keyboard.pressed == Some(id) {
            self.keyboard.pressed = None;
            self.keyboard.repeat = None;
            self.keyboard.repeat_token = self.keyboard.repeat_token.wrapping_add(1);
            cx.notify();
        }
    }

    pub fn toggle_from_keyboard(&mut self, action: &KeyAction) {
        if let KeyAction::Modifier(Modifier::Shift) = action {
            if !self.keyboard.mods.shift.is_active() {
                self.keyboard.layer = Layer::Alpha;
            }
        }
    }

    pub fn current_tool_title(&self) -> String {
        match self.tool {
            Tool::Terminal => self.active_tab().map(|t| t.title.clone()).unwrap_or_else(|| "Терминал".into()),
            other => other.label().to_string(),
        }
    }
}

/// Helper to convert an Autark color into a GPUI color.
pub fn palette_for(app: &AutarkApp) -> Palette {
    Palette::from_theme(&app.theme)
}

/// Format bytes for UI labels.
pub fn fmt_size(bytes: u64) -> String {
    crate::fsops::human_size(bytes)
}

/// Convenience for starting background work from UI callbacks.
pub fn spawn_bg<F>(app: &AutarkApp, f: F)
where
    F: FnOnce(UnboundedSender<AppMessage>) + Send + 'static,
{
    let tx = app.bg_tx.clone();
    std::thread::spawn(move || f(tx));
}
