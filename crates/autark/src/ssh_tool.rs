//! SSH tool: connections, profiles, keys, tunnels and known hosts.

use std::collections::BTreeMap;
use std::path::PathBuf;

use autark_core::AutarkPaths;
use autark_ssh::{AuthMethod, KeyInfo, SshConfig, SshPaths, SshProfile, TunnelDef};
use gpui::{AnimationExt, AnyElement, Context, FontWeight, div, prelude::*, px, relative, rgba};

use crate::app::{
    AppMessage, AutarkApp, ConfirmAction, InputTarget, PromptAction, Tool, palette_for,
};
use crate::motion;
use crate::platform;
use crate::terminal::spawn_command_session;
use crate::ui::{
    CONTROL_LINE_HEIGHT, LINE_HEIGHT, Palette, accent_button, alpha, c, card, empty_state,
    field_label, font, ghost_button, header_bar, header_title, icon_button, input_box,
    soft_button, space,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileField {
    Name,
    Host,
    Port,
    User,
    Key,
}

#[derive(Clone, Debug)]
pub struct ProfileForm {
    pub id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub key: String,
    pub auth: AuthMethod,
}

impl ProfileForm {
    pub fn new_profile(default_key: String) -> Self {
        Self {
            id: None,
            name: String::new(),
            host: String::new(),
            port: "22".into(),
            user: String::new(),
            key: default_key,
            auth: AuthMethod::Key,
        }
    }

    pub fn from_profile(p: &SshProfile) -> Self {
        Self {
            id: Some(p.id.clone()),
            name: p.name.clone(),
            host: p.host.clone(),
            port: p.port.to_string(),
            user: p.user.clone(),
            key: p.key.clone(),
            auth: p.auth,
        }
    }

    pub fn field(&self, field: ProfileField) -> String {
        match field {
            ProfileField::Name => self.name.clone(),
            ProfileField::Host => self.host.clone(),
            ProfileField::Port => self.port.clone(),
            ProfileField::User => self.user.clone(),
            ProfileField::Key => self.key.clone(),
        }
    }

    pub fn set_field(&mut self, field: ProfileField, value: String) {
        match field {
            ProfileField::Name => self.name = value,
            ProfileField::Host => self.host = value.trim().to_string(),
            ProfileField::Port => {
                self.port = value.chars().filter(|c| c.is_ascii_digit()).collect()
            }
            ProfileField::User => self.user = value.trim().to_string(),
            ProfileField::Key => self.key = value.trim().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshTab {
    Profiles,
    Keys,
    Tunnels,
    KnownHosts,
}

#[derive(Clone, Debug)]
pub struct TunnelRuntime {
    pub status: String,
    pub running: bool,
    pub stop: Option<tokio::sync::watch::Sender<bool>>,
}

#[derive(Debug)]
pub enum SshMessage {
    TunnelStatus {
        id: String,
        status: String,
        finished: bool,
    },
}

pub struct SshUi {
    pub tab: SshTab,
    pub form: Option<ProfileForm>,
    pub new_key_name: String,
    pub keys: Vec<KeyInfo>,
    pub known_hosts: Vec<(String, String)>,
    pub tunnels: BTreeMap<String, TunnelRuntime>,
    pub last_error: Option<String>,
}

impl SshUi {
    pub fn new(sp: &SshPaths, _cfg: &SshConfig) -> Self {
        let mut ui = Self {
            tab: SshTab::Profiles,
            form: None,
            new_key_name: String::new(),
            keys: Vec::new(),
            known_hosts: Vec::new(),
            tunnels: BTreeMap::new(),
            last_error: None,
        };
        ui.reload(sp);
        ui
    }

    pub fn reload(&mut self, sp: &SshPaths) {
        self.keys = autark_ssh::list_keys(sp);
        self.known_hosts = read_known_hosts(sp);
    }

    pub fn key_name_for_import(&self) -> String {
        "imported".into()
    }

    pub fn handle_message(&mut self, msg: SshMessage, _sp: &SshPaths) -> Option<(String, bool)> {
        match msg {
            SshMessage::TunnelStatus {
                id,
                status,
                finished,
            } => {
                let entry = self.tunnels.entry(id.clone()).or_insert(TunnelRuntime {
                    status: String::new(),
                    running: false,
                    stop: None,
                });
                entry.status = status.clone();
                if finished {
                    entry.running = false;
                    entry.stop = None;
                    if status.starts_with("ошибка") || status.starts_with("error") {
                        return Some((status, true));
                    }
                }
                None
            }
        }
    }
}

fn read_known_hosts(sp: &SshPaths) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&sp.known_hosts) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((host, key)) = line.split_once(' ') {
                let preview = if key.len() > 36 {
                    format!("{}…{}", &key[..20], &key[key.len() - 10..])
                } else {
                    key.to_string()
                };
                out.push((host.to_string(), preview));
            }
        }
    }
    out
}

impl AutarkApp {
    fn ssh_reload_all(&mut self) {
        self.ssh_config = SshConfig::load(&self.ssh_paths);
        self.ssh.reload(&self.ssh_paths);
    }

    fn ssh_save_profile(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.ssh.form.clone() else {
            return;
        };
        let host = form.host.trim().to_string();
        let user = form.user.trim().to_string();
        if host.is_empty() || user.is_empty() {
            self.show_toast("нужны хост и пользователь", true, cx);
            return;
        }
        let port: u16 = form.port.parse().unwrap_or(22).max(1);
        let key = if form.key.trim().is_empty() {
            "id_ed25519".to_string()
        } else {
            form.key.trim().to_string()
        };
        let id = form
            .id
            .clone()
            .unwrap_or_else(|| self.ssh_config.next_profile_id());
        let profile = SshProfile {
            id: id.clone(),
            name: form.name.trim().to_string(),
            host,
            port,
            user,
            auth: form.auth,
            key,
        };
        if let Some(existing) = self.ssh_config.profiles.iter_mut().find(|p| p.id == id) {
            *existing = profile;
        } else {
            self.ssh_config.profiles.push(profile);
        }
        if let Err(e) = self.ssh_config.save(&self.ssh_paths) {
            self.show_toast(format!("не удалось сохранить ssh.toml: {e}"), true, cx);
            return;
        }
        self.ssh.form = None;
        self.input = None;
        self.ssh_reload_all();
        self.show_toast("SSH-профиль сохранён", false, cx);
        cx.notify();
    }

    fn ssh_connect(&mut self, profile_id: String, cx: &mut Context<Self>) {
        let Some(profile) = self
            .ssh_config
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            self.show_toast("профиль не найден", true, cx);
            return;
        };
        let cli = self.paths.bin_dir().join("autark");
        if !cli.exists() {
            self.show_toast("CLI autark не установлен в префиксе", true, cx);
            return;
        }
        let args = vec!["ssh".to_string(), "connect".to_string(), profile.id.clone()];
        let title = format!("ssh · {}", profile.display_name());
        match spawn_command_session(
            &self.paths,
            &self.config,
            &self.theme_env,
            cli.to_string_lossy().as_ref(),
            args,
            &title,
        ) {
            Ok((engine, rx)) => {
                let pane_id = self.next_pane_id;
                self.next_pane_id += 1;
                self.panes.insert(pane_id, engine);
                self.attach_pane_task(pane_id, rx, cx);
                let tab_id = self.next_tab_id.max(1);
                self.next_tab_id = tab_id + 1;
                let tab = crate::app::TerminalTab {
                    id: tab_id,
                    root: crate::app::PaneNode::Leaf(pane_id),
                    active_pane: pane_id,
                    title,
                };
                let ws = self.workspace_mut();
                ws.tabs.push(tab);
                ws.active_tab = ws.tabs.len() - 1;
                self.tool = Tool::Terminal;
                self.keyboard.visible = self.config.keyboard.enabled;
                self.menu_open = false;
                cx.notify();
            }
            Err(e) => self.show_toast(e, true, cx),
        }
    }

    pub(crate) fn ssh_add_tunnel_from_spec(&mut self, spec: &str, cx: &mut Context<Self>) {
        let parts: Vec<&str> = spec.split_whitespace().collect();
        if parts.len() < 2 {
            self.show_toast(
                "формат: локальный_порт remote_host:remote_port [профиль]",
                true,
                cx,
            );
            return;
        }
        let Ok(local_port) = parts[0].parse::<u16>() else {
            self.show_toast("неверный локальный порт", true, cx);
            return;
        };
        let Some((remote_host, remote_port_str)) = parts[1].rsplit_once(':') else {
            self.show_toast("удалённый адрес должен быть host:port", true, cx);
            return;
        };
        let Ok(remote_port) = remote_port_str.parse::<u16>() else {
            self.show_toast("неверный удалённый порт", true, cx);
            return;
        };
        let profile = if let Some(q) = parts.get(2) {
            self.ssh_config.profile(q).cloned()
        } else {
            self.ssh_config.profiles.first().cloned()
        };
        let Some(profile) = profile else {
            self.show_toast("сначала создайте SSH-профиль", true, cx);
            return;
        };
        let id = self.ssh_config.next_tunnel_id();
        let tunnel = TunnelDef {
            id,
            name: format!("{local_port} → {remote_host}:{remote_port}"),
            profile_id: profile.id.clone(),
            local_port,
            remote_host: remote_host.to_string(),
            remote_port,
        };
        self.ssh_config.tunnels.push(tunnel);
        if let Err(e) = self.ssh_config.save(&self.ssh_paths) {
            self.show_toast(format!("не удалось сохранить туннель: {e}"), true, cx);
            return;
        }
        self.ssh_reload_all();
        self.show_toast("туннель добавлен", false, cx);
        cx.notify();
    }

    fn ssh_start_tunnel(&mut self, tunnel_id: String, cx: &mut Context<Self>) {
        let Some(tunnel) = self.ssh_config.tunnel(&tunnel_id).cloned() else {
            return;
        };
        let Some(profile) = self.ssh_config.profile(&tunnel.profile_id).cloned() else {
            self.show_toast("профиль туннеля не найден", true, cx);
            return;
        };
        if profile.auth == AuthMethod::Password {
            self.show_toast("туннелям нужен профиль с ключом", true, cx);
            return;
        }
        if self.ssh.tunnels.get(&tunnel_id).is_some_and(|t| t.running) {
            self.show_toast("туннель уже запущен", false, cx);
            return;
        }
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        self.ssh.tunnels.insert(
            tunnel_id.clone(),
            TunnelRuntime {
                status: "подключение…".into(),
                running: true,
                stop: Some(stop_tx),
            },
        );
        let tx = self.bg_sender();
        let sp = self.ssh_paths.clone();
        let id = tunnel_id.clone();
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = tx.unbounded_send(AppMessage::Ssh(SshMessage::TunnelStatus {
                        id,
                        status: format!("ошибка: среда выполнения: {e}"),
                        finished: true,
                    }));
                    return;
                }
            };
            let tx_status = tx.clone();
            let id_status = id.clone();
            let result = runtime.block_on(autark_ssh::run_tunnel(
                &sp,
                &profile,
                &tunnel,
                None,
                stop_rx,
                move |line| {
                    let _ = tx_status.unbounded_send(AppMessage::Ssh(SshMessage::TunnelStatus {
                        id: id_status.clone(),
                        status: line,
                        finished: false,
                    }));
                },
            ));
            let final_status = match result {
                Ok(()) => "остановлен".to_string(),
                Err(e) => format!("ошибка: {e}"),
            };
            let _ = tx.unbounded_send(AppMessage::Ssh(SshMessage::TunnelStatus {
                id,
                status: final_status,
                finished: true,
            }));
        });
        cx.notify();
    }

    fn ssh_stop_tunnel(&mut self, tunnel_id: &str, cx: &mut Context<Self>) {
        if let Some(rt) = self.ssh.tunnels.get_mut(tunnel_id) {
            if let Some(tx) = &rt.stop {
                let _ = tx.send(true);
                rt.status = "остановка…".into();
            }
        }
        cx.notify();
    }
}

fn field_box(
    app: &AutarkApp,
    label: &str,
    field: ProfileField,
    form: &ProfileForm,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let focused = matches!(
        app.input.as_ref().map(|i| &i.target),
        Some(InputTarget::SshField(f)) if *f == field
    );
    let value = form.field(field);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S4))
        .child(field_label(label, p))
        .child(
            div()
                .id(("ssh-field", field as usize))
                .w_full()
                .cursor_pointer()
                .child(input_box(&value, "", focused, p, false, true))
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    let text = app
                        .ssh
                        .form
                        .as_ref()
                        .map(|f| f.field(field))
                        .unwrap_or_default();
                    app.focus_input(InputTarget::SshField(field), text, false, cx);
                })),
        )
        .into_any_element()
}

pub fn render_ssh(
    app: &mut AutarkApp,
    _window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);

    let header = header_bar(&p)
        .child(
            icon_button("ssh-back", &p, false)
                .child("←")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(header_title("SSH", &p))
        .child(div().flex_1())
        .child(crate::menu_view::menu_button("ssh-menu", &p, cx));

    let tabs = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(space::S6))
        .px(px(space::S12))
        .py(px(space::S8))
        .bg(c(p.bg))
        .border_b_1()
        .border_color(alpha(p.border, 0.65))
        .child(
            soft_button("ssh-tab-profiles", &p, app.ssh.tab == SshTab::Profiles)
                .child("Подключения")
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.ssh.tab = SshTab::Profiles;
                    cx.notify();
                })),
        )
        .child(
            soft_button("ssh-tab-keys", &p, app.ssh.tab == SshTab::Keys)
                .child(format!("Ключи ({})", app.ssh.keys.len()))
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.ssh.tab = SshTab::Keys;
                    cx.notify();
                })),
        )
        .child(
            soft_button("ssh-tab-tunnels", &p, app.ssh.tab == SshTab::Tunnels)
                .child(format!("Туннели ({})", app.ssh_config.tunnels.len()))
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.ssh.tab = SshTab::Tunnels;
                    cx.notify();
                })),
        )
        .child(
            soft_button("ssh-tab-hosts", &p, app.ssh.tab == SshTab::KnownHosts)
                .child("Узлы")
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.ssh.tab = SshTab::KnownHosts;
                    cx.notify();
                })),
        );

    let mut body: Vec<AnyElement> = Vec::new();
    match app.ssh.tab {
        SshTab::Profiles => {
            let form = app.ssh.form.clone();
            if let Some(form) = form {
                let is_new = form.id.is_none();
                let auth = form.auth;
                body.push(
                    card(div(), &p)
                        .w_full()
                        .p(px(space::S12))
                        .flex()
                        .flex_col()
                        .gap(px(space::S12))
                        .child(
                            div()
                                .text_size(px(font::CARD_TITLE))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .font_weight(FontWeight::BOLD)
                                .child(if is_new {
                                    "Новый SSH-профиль"
                                } else {
                                    "Изменить SSH-профиль"
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_start()
                                .gap(px(space::S10))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.0))
                                        .child(field_box(app, "Имя", ProfileField::Name, &form, &p, cx)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.0))
                                        .child(field_box(app, "Хост", ProfileField::Host, &form, &p, cx)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.0))
                                        .child(field_box(
                                            app,
                                            "Пользователь",
                                            ProfileField::User,
                                            &form,
                                            &p,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.0))
                                        .child(field_box(app, "Ключ", ProfileField::Key, &form, &p, cx)),
                                )
                                .child(
                                    div()
                                        .w(px(84.0))
                                        .flex_shrink_0()
                                        .child(field_box(app, "Порт", ProfileField::Port, &form, &p, cx)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(space::S4))
                                .child(field_label("Вход", &p))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S6))
                                        .child(
                                            soft_button("ssh-auth-key", &p, auth == AuthMethod::Key)
                                                .min_w(px(88.0))
                                                .child("Ключ")
                                                .on_click(cx.listener(|app, _ev, _window, cx| {
                                                    if let Some(f) = app.ssh.form.as_mut() {
                                                        f.auth = AuthMethod::Key;
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            soft_button(
                                                "ssh-auth-password",
                                                &p,
                                                auth == AuthMethod::Password,
                                            )
                                            .min_w(px(88.0))
                                            .child("Пароль")
                                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                                if let Some(f) = app.ssh.form.as_mut() {
                                                    f.auth = AuthMethod::Password;
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .justify_end()
                                .items_center()
                                .gap(px(space::S8))
                                .child(
                                    soft_button("ssh-form-cancel", &p, false)
                                        .min_w(px(96.0))
                                        .child("отмена")
                                        .on_click(cx.listener(|app, _ev, _window, cx| {
                                            app.commit_input(cx);
                                            app.ssh.form = None;
                                            app.input = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    accent_button("ssh-form-save", &p)
                                        .min_w(px(160.0))
                                        .child("сохранить профиль")
                                        .on_click(cx.listener(|app, _ev, _window, cx| {
                                            app.commit_input(cx);
                                            app.ssh_save_profile(cx);
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
            } else {
                let default_key = app
                    .ssh
                    .keys
                    .first()
                    .map(|k| k.name.clone())
                    .unwrap_or_else(|| "id_ed25519".into());
                body.push(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .child(
                            accent_button("ssh-new-profile", &p)
                                .child("+ новый профиль")
                                .on_click(cx.listener(move |app, _ev, _window, cx| {
                                    app.ssh.form =
                                        Some(ProfileForm::new_profile(default_key.clone()));
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
            }

            let profiles = app.ssh_config.profiles.clone();
            if profiles.is_empty() && app.ssh.form.is_none() {
                body.push(
                    card(div(), &p)
                        .w_full()
                        .child(empty_state(
                            "SSH-подключений пока нет",
                            "Профили хранятся в ~/.config/autark/ssh.toml. Ключи Ed25519; пароли хранятся только в памяти до конца сеанса.",
                            &p,
                        ))
                        .into_any_element(),
                );
            }
            for profile in profiles {
                let id = profile.id.clone();
                let id_del = id.clone();
                let edit_form = ProfileForm::from_profile(&profile);
                body.push(
                    card(div(), &p)
                        .w_full()
                        .p(px(space::S12))
                        .flex()
                        .flex_col()
                        .gap(px(space::S8))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S2))
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(font::CARD_TITLE))
                                        .line_height(relative(CONTROL_LINE_HEIGHT))
                                        .font_weight(FontWeight::BOLD)
                                        .child(profile.display_name()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(font::CAPTION))
                                        .line_height(relative(LINE_HEIGHT))
                                        .text_color(c(p.muted))
                                        .child(format!(
                                            "{} · {} · ключ={}",
                                            profile.target(),
                                            if profile.auth == AuthMethod::Key {
                                                "открытый ключ"
                                            } else {
                                                "пароль (запрос)"
                                            },
                                            profile.key
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S8))
                                .child(
                                    accent_button(format!("ssh-connect-{id}"), &p)
                                        .child("подключиться")
                                        .on_click(cx.listener({
                                            let id_connect = id.clone();
                                            move |app, _ev, _window, cx| {
                                                app.ssh_connect(id_connect.clone(), cx);
                                            }
                                        })),
                                )
                                .child(
                                    soft_button(format!("ssh-edit-{id}"), &p, false)
                                        .child("изменить")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.commit_input(cx);
                                            app.ssh.form = Some(edit_form.clone());
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ghost_button(format!("ssh-delete-{id}"), &p)
                                        .text_color(c(p.red))
                                        .child("удалить")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.open_confirm(
                                                "Удалить SSH-профиль?",
                                                "Профиль будет удалён из ssh.toml. Ключи останутся на диске.",
                                                "Удалить",
                                                ConfirmAction::SshDeleteProfile(id_del.clone()),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        SshTab::Keys => {
            body.push(
                card(div(), &p)
                    .w_full()
                    .p(px(space::S12))
                    .flex()
                    .flex_col()
                    .gap(px(space::S8))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_end()
                            .gap(px(space::S8))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(140.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S4))
                                    .child(field_label("Имя нового ключа", &p))
                                    .child(
                                        div()
                                            .id("ssh-new-key-name")
                                            .w_full()
                                            .cursor_pointer()
                                            .child(input_box(
                                                &app.ssh.new_key_name,
                                                "например, work",
                                                matches!(
                                                    app.input.as_ref().map(|i| &i.target),
                                                    Some(InputTarget::SshKeyName)
                                                ),
                                                &p,
                                                false,
                                                true,
                                            ))
                                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                                let text = app.ssh.new_key_name.clone();
                                                app.focus_input(InputTarget::SshKeyName, text, false, cx);
                                            })),
                                    ),
                            )
                            .child(
                                accent_button("ssh-key-create", &p)
                                    .child("создать")
                                    .on_click(cx.listener(|app, _ev, _window, cx| {
                                        app.commit_input(cx);
                                        let name = app.ssh.new_key_name.trim().to_string();
                                        if name.is_empty() {
                                            app.show_toast("сначала введите имя ключа", true, cx);
                                        } else {
                                            match autark_ssh::generate_key(&app.ssh_paths, &name) {
                                                Ok(info) => {
                                                    app.ssh.new_key_name.clear();
                                                    app.input = None;
                                                    app.ssh.reload(&app.ssh_paths);
                                                    app.show_toast(
                                                        format!("ключ {} создан", info.name),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => app.show_toast(e.to_string(), true, cx),
                                            }
                                        }
                                    })),
                            )
                            .child(
                                soft_button("ssh-key-import", &p, false)
                                    .child("импорт")
                                    .on_click(cx.listener(|app, _ev, _window, cx| {
                                        app.open_prompt(
                                            "Импорт закрытого ключа OpenSSH",
                                            "Формат: имя_ключа /путь/к/id_ed25519",
                                            "",
                                            PromptAction::SshKeyImport,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
            if app.ssh.keys.is_empty() {
                body.push(
                    card(div(), &p)
                        .w_full()
                        .child(empty_state(
                            "Ключей пока нет",
                            "Создайте Ed25519-ключ или импортируйте существующий.",
                            &p,
                        ))
                        .into_any_element(),
                );
            }
            for key in app.ssh.keys.clone() {
                let name = key.name.clone();
                let pubkey = key.public_key.clone();
                let fingerprint = key.fingerprint.clone();
                body.push(
                    card(div(), &p)
                        .w_full()
                        .p(px(space::S12))
                        .flex()
                        .flex_col()
                        .gap(px(space::S6))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(space::S8))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(font::CARD_TITLE))
                                        .line_height(relative(CONTROL_LINE_HEIGHT))
                                        .font_weight(FontWeight::BOLD)
                                        .child(name.clone()),
                                )
                                .child(div().flex_1())
                                .child(
                                    ghost_button(format!("ssh-key-copy-{name}"), &p)
                                        .child("копировать")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            platform::set_clipboard(&pubkey);
                                            app.show_toast(
                                                "открытый ключ скопирован",
                                                false,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    ghost_button(format!("ssh-key-delete-{name}"), &p)
                                        .text_color(c(p.red))
                                        .child("удалить")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.open_confirm(
                                                "Удалить SSH-ключ?",
                                                format!("Удалить {name} и его .pub?"),
                                                "Удалить",
                                                ConfirmAction::SshDeleteKey(name.clone()),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(LINE_HEIGHT))
                                .text_color(c(p.muted))
                                .child(fingerprint.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(LINE_HEIGHT))
                                .text_color(c(p.cyan))
                                .child({
                                    let full = key.public_key.clone();
                                    if full.chars().count() > 64 {
                                        let mut short: String = full.chars().take(63).collect();
                                        short.push('…');
                                        short
                                    } else {
                                        full
                                    }
                                }),
                        )
                        .into_any_element(),
                );
            }
        }
        SshTab::Tunnels => {
            body.push(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .child(
                        accent_button("ssh-new-tunnel", &p)
                            .child("+ новый туннель")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                app.open_prompt(
                                    "Новый локальный туннель",
                                    "локальный_порт remote_host:remote_port [профиль]",
                                    "8080 127.0.0.1:80",
                                    PromptAction::SshNewTunnel,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            );
            if app.ssh_config.tunnels.is_empty() {
                body.push(
                    card(div(), &p)
                        .w_full()
                        .child(empty_state(
                            "Туннелей нет",
                            "Туннель пробрасывает локальный порт на 127.0.0.1 к узлу, доступному с SSH-сервера.",
                            &p,
                        ))
                        .into_any_element(),
                );
            }
            for tunnel in app.ssh_config.tunnels.clone() {
                let rt = app.ssh.tunnels.get(&tunnel.id).cloned();
                let running = rt.as_ref().is_some_and(|r| r.running);
                let status = rt.map(|r| r.status).unwrap_or_else(|| "остановлен".into());
                let id_start = tunnel.id.clone();
                let id_stop = tunnel.id.clone();
                let id_del = tunnel.id.clone();
                let profile_name = app
                    .ssh_config
                    .profile(&tunnel.profile_id)
                    .map(|p| p.display_name())
                    .unwrap_or_else(|| tunnel.profile_id.clone());
                let status_color = if status.starts_with("ошибка") || status.starts_with("error") {
                    c(p.red)
                } else if running {
                    c(p.green)
                } else {
                    c(p.muted)
                };
                body.push(
                    card(div(), &p)
                        .w_full()
                        .p(px(space::S12))
                        .flex()
                        .flex_col()
                        .gap(px(space::S8))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S2))
                                .child(
                                    div()
                                        .text_size(px(font::CARD_TITLE))
                                        .line_height(relative(CONTROL_LINE_HEIGHT))
                                        .font_weight(FontWeight::BOLD)
                                        .child(tunnel.label()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(font::CAPTION))
                                        .line_height(relative(LINE_HEIGHT))
                                        .text_color(status_color)
                                        .child(format!("{profile_name} · {status}")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S8))
                                .child(if running {
                                    soft_button(format!("ssh-tunnel-stop-{}", tunnel.id), &p, false)
                                        .child("стоп")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.ssh_stop_tunnel(&id_stop, cx)
                                        }))
                                        .into_any_element()
                                } else {
                                    accent_button(format!("ssh-tunnel-start-{}", tunnel.id), &p)
                                        .child("запуск")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.ssh_start_tunnel(id_start.clone(), cx)
                                        }))
                                        .into_any_element()
                                })
                                .child(
                                    ghost_button(format!("ssh-tunnel-delete-{}", tunnel.id), &p)
                                        .text_color(c(p.red))
                                        .child("удалить")
                                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                                            app.open_confirm(
                                                "Удалить туннель?",
                                                "Описание туннеля будет удалено из ssh.toml.",
                                                "Удалить",
                                                ConfirmAction::SshDeleteTunnel(id_del.clone()),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        SshTab::KnownHosts => {
            if app.ssh.known_hosts.is_empty() {
                body.push(
                    card(div(), &p)
                        .w_full()
                        .child(empty_state(
                            "Сохранённых узлов нет",
                            "При первом подключении ключ сервера сохранится здесь. При следующих подключениях Autark проверит, что он не изменился.",
                            &p,
                        ))
                        .into_any_element(),
                );
            }
            for (host, preview) in app.ssh.known_hosts.clone() {
                let host_forget = host.clone();
                body.push(
                    card(div(), &p)
                        .w_full()
                        .p(px(space::S12))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(space::S8))
                        .child(
                            div()
                                .w(px(170.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::BODY))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .font_weight(FontWeight::BOLD)
                                .child(host),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(LINE_HEIGHT))
                                .text_color(c(p.muted))
                                .child(preview),
                        )
                        .child(
                            ghost_button(format!("ssh-forget-{host_forget}"), &p)
                                .text_color(c(p.red))
                                .child("забыть")
                                .on_click(cx.listener(move |app, _ev, _window, cx| {
                                    app.open_confirm(
                                        "Забыть ключ узла?",
                                        format!("Следующее подключение к {host_forget} примет новый ключ."),
                                        "Забыть",
                                        ConfirmAction::ForgetKnownHost(host_forget.clone()),
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element(),
                );
            }
        }
    }

    let tab_key = match app.ssh.tab {
        SshTab::Profiles => "profiles",
        SshTab::Keys => "keys",
        SshTab::Tunnels => "tunnels",
        SshTab::KnownHosts => "hosts",
    };
    let page = div()
        .w_full()
        .max_w(px(880.0))
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S12))
        .p(px(space::S12))
        .children(body)
        .with_animation(
            format!("ssh-tab-{tab_key}"),
            motion::enter(motion::TAB),
            |el, t| {
                el.opacity(t)
                    .relative()
                    .top(px((1.0 - t) * motion::LIFT * 0.6))
            },
        );

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .text_color(c(p.fg))
        .child(header)
        .child(tabs)
        .child(
            div()
                .id("ssh-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .child(page),
        )
        .into_any_element()
}

#[allow(dead_code)]
fn _unused(_: PathBuf, _: &AutarkPaths) {
    let _ = rgba(0x00000000);
}
