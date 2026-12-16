//! Packages tool: signed GitHub index, install/upgrade/remove, dependencies.

use std::collections::BTreeMap;

use autark_core::AutarkPaths;
use autark_pkg::{
    IndexPayload, InstalledDb, InstalledPackage, PackageMeta, PkgManager, Progress, VersionKey,
};
use futures::channel::mpsc::UnboundedSender;
use gpui::{AnimationExt, AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::{AppMessage, AutarkApp, InputTarget, Tool, palette_for};
use crate::motion;
use crate::ui::{
    CONTROL_LINE_HEIGHT, LINE_HEIGHT, Palette, accent_button, alpha, badge, c, card, empty_state,
    font, header_bar, header_title, icon_button, input_box, size, soft_button, space,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackagesTab {
    Catalog,
    Installed,
    Updates,
}

pub struct PackagesState {
    pub loaded: bool,
    pub catalog: Vec<PackageMeta>,
    pub installed: InstalledDb,
    pub tab: PackagesTab,
    pub search: String,
    pub selected: Option<String>,
    pub busy: Option<String>,
    pub log: Vec<String>,
    pub index_error: Option<String>,
    pub index_url: String,
}

#[derive(Debug)]
pub enum PackagesMessage {
    IndexLoaded(Result<IndexPayload, String>),
    InstalledLoaded(Result<InstalledDb, String>),
    Progress(String),
    ActionDone(Result<String, String>),
}

impl PackagesState {
    pub fn new(mgr: &PkgManager) -> Self {
        Self {
            loaded: false,
            catalog: Vec::new(),
            installed: InstalledDb::default(),
            tab: PackagesTab::Catalog,
            search: String::new(),
            selected: None,
            busy: None,
            log: Vec::new(),
            index_error: None,
            index_url: mgr.index_url.clone(),
        }
    }

    fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 120 {
            let drain = self.log.len() - 120;
            self.log.drain(0..drain);
        }
    }

    pub fn refresh_index(
        &mut self,
        _cx: &mut Context<AutarkApp>,
        mgr: &PkgManager,
        tx: UnboundedSender<AppMessage>,
    ) {
        let mgr = mgr.clone();
        self.index_error = None;
        std::thread::spawn(move || {
            let result = mgr.load_index(true).map_err(|e| e.to_string());
            let _ = tx.unbounded_send(AppMessage::Packages(PackagesMessage::IndexLoaded(result)));
        });
    }

    pub fn refresh_installed(
        &mut self,
        _cx: &mut Context<AutarkApp>,
        paths: &AutarkPaths,
        tx: UnboundedSender<AppMessage>,
    ) {
        let path = paths.installed_db();
        std::thread::spawn(move || {
            let result = InstalledDb::load(&path).map_err(|e| e.to_string());
            let _ = tx.unbounded_send(AppMessage::Packages(PackagesMessage::InstalledLoaded(
                result,
            )));
        });
    }

    pub fn latest(&self, mgr: &PkgManager) -> BTreeMap<String, PackageMeta> {
        let mut latest: BTreeMap<String, PackageMeta> = BTreeMap::new();
        for p in self.catalog.iter().filter(|p| p.matches_arch(&mgr.arch)) {
            let replace = match latest.get(&p.name) {
                Some(cur) => {
                    VersionKey::parse(&p.version) > VersionKey::parse(&cur.version)
                        || (VersionKey::parse(&p.version) == VersionKey::parse(&cur.version)
                            && p.revision > cur.revision)
                }
                None => true,
            };
            if replace {
                latest.insert(p.name.clone(), p.clone());
            }
        }
        latest
    }

    pub fn upgradable(&self, mgr: &PkgManager) -> Vec<(InstalledPackage, PackageMeta)> {
        let latest = self.latest(mgr);
        let mut out = Vec::new();
        for inst in self.installed.packages.values() {
            if let Some(meta) = latest.get(&inst.name) {
                let newer = VersionKey::parse(&meta.version) > VersionKey::parse(&inst.version)
                    || (VersionKey::parse(&meta.version) == VersionKey::parse(&inst.version)
                        && meta.revision > inst.revision);
                if newer {
                    out.push((inst.clone(), meta.clone()));
                }
            }
        }
        out
    }

    pub fn handle_message(
        &mut self,
        msg: PackagesMessage,
        _paths: &AutarkPaths,
        mgr: &PkgManager,
    ) -> Option<(String, bool)> {
        match msg {
            PackagesMessage::IndexLoaded(result) => match result {
                Ok(index) => {
                    self.loaded = true;
                    self.index_error = None;
                    self.index_url = mgr.index_url.clone();
                    self.push_log(format!("индекс обновлён: пакетов {}", index.packages.len()));
                    self.catalog = index.packages;
                    None
                }
                Err(err) => {
                    self.index_error = Some(err.clone());
                    self.push_log(format!("ошибка индекса: {err}"));
                    Some((format!("индекс пакетов: {err}"), true))
                }
            },
            PackagesMessage::InstalledLoaded(result) => match result {
                Ok(db) => {
                    self.installed = db;
                    None
                }
                Err(err) => Some((
                    format!("не удалось прочитать базу установленных: {err}"),
                    true,
                )),
            },
            PackagesMessage::Progress(line) => {
                self.push_log(line);
                None
            }
            PackagesMessage::ActionDone(result) => {
                self.busy = None;
                match result {
                    Ok(msg) => {
                        self.push_log(msg.clone());
                        Some((msg, false))
                    }
                    Err(err) => {
                        self.push_log(format!("ошибка: {err}"));
                        Some((err, true))
                    }
                }
            }
        }
    }
}

impl AutarkApp {
    fn pkg_progress_to_string(p: Progress) -> Option<String> {
        match p {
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
                } else if done > 0 && total > 0 {
                    let percent = ((done as u128 * 100) / total as u128).min(99);
                    Some(format!(
                        "скачано {package}: {percent}% ({} из {})",
                        autark_pkg::human_bytes(done),
                        autark_pkg::human_bytes(total)
                    ))
                } else {
                    Some(format!("скачивание {package}…"))
                }
            }
            Progress::Verifying { package } => Some(format!("проверка {package}…")),
            Progress::Extracting { package } => Some(format!("распаковка {package}…")),
            Progress::Applying { package } => Some(format!("применение {package}…")),
            Progress::Done(msg) => Some(msg),
        }
    }

    fn pkg_run_action(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        action: impl FnOnce(PkgManager, &mut dyn FnMut(Progress)) -> Result<String, String>
        + Send
        + 'static,
    ) {
        if self.packages.busy.is_some() {
            self.show_toast("операция с пакетами уже выполняется", false, cx);
            return;
        }
        self.packages.busy = Some(label.to_string());
        self.packages.push_log(format!("› {label}"));
        let mgr = self.pkg_manager.clone();
        let tx = self.bg_sender();
        let paths = self.paths.clone();
        let tx_done = tx.clone();
        std::thread::spawn(move || {
            let result = action(mgr, &mut |p| {
                if let Some(line) = Self::pkg_progress_to_string(p) {
                    let _ =
                        tx.unbounded_send(AppMessage::Packages(PackagesMessage::Progress(line)));
                }
            });
            let _ = tx.unbounded_send(AppMessage::Packages(PackagesMessage::ActionDone(result)));
            // Refresh installed state after any action.
            if let Ok(db) = InstalledDb::load(&paths.installed_db()) {
                let _ = tx_done.unbounded_send(AppMessage::Packages(
                    PackagesMessage::InstalledLoaded(Ok(db)),
                ));
            }
        });
        cx.notify();
    }

    fn pkg_install(&mut self, spec: String, upgrade_only: bool, cx: &mut Context<Self>) {
        let label = format!(
            "{} {}",
            if upgrade_only {
                "обновление"
            } else {
                "установка"
            },
            spec
        );
        self.pkg_run_action(&label, cx, move |mgr, progress| {
            let index = mgr.load_index(true).map_err(|e| e.to_string())?;
            let plan = mgr
                .plan_install(&index, &[spec.clone()], false, upgrade_only)
                .map_err(|e| e.to_string())?;
            if plan.is_empty() {
                return Ok("уже установлен и актуален".into());
            }
            let report = mgr
                .execute_install(&plan, progress)
                .map_err(|e| e.to_string())?;
            let mut parts = Vec::new();
            if !report.installed.is_empty() {
                parts.push(format!("установлено {}", report.installed.join(", ")));
            }
            if !report.upgraded.is_empty() {
                parts.push(format!("обновлено {}", report.upgraded.join(", ")));
            }
            Ok(if parts.is_empty() {
                "нечего делать".into()
            } else {
                parts.join("; ")
            })
        });
    }

    fn pkg_remove(&mut self, name: String, cx: &mut Context<Self>) {
        let label = format!("удаление {name}");
        self.pkg_run_action(&label, cx, move |mgr, progress| {
            let removed = mgr
                .remove(&[name], false, progress)
                .map_err(|e| e.to_string())?;
            Ok(format!("удалено {}", removed.join(", ")))
        });
    }

    fn pkg_upgrade_all(&mut self, cx: &mut Context<Self>) {
        self.pkg_run_action(
            "обновление всех пакетов",
            cx,
            |mgr, progress| {
                let index = mgr.load_index(true).map_err(|e| e.to_string())?;
                let plan = mgr
                    .plan_install(&index, &[], true, false)
                    .map_err(|e| e.to_string())?;
                if plan.is_empty() {
                    return Ok("все пакеты обновлены".into());
                }
                let report = mgr
                    .execute_install(&plan, progress)
                    .map_err(|e| e.to_string())?;
                Ok(format!(
                    "установлено {}, обновлено {}",
                    report.installed.len(),
                    report.upgraded.len()
                ))
            },
        );
    }

    fn pkg_repair(&mut self, cx: &mut Context<Self>) {
        let mgr = self.pkg_manager.clone();
        match mgr.recover() {
            Ok(true) => self.show_toast("прерванная операция отменена", false, cx),
            Ok(false) => self.show_toast("прерванных операций нет", false, cx),
            Err(e) => self.show_toast(format!("ошибка восстановления: {e}"), true, cx),
        }
        cx.notify();
    }
}

fn detail_panel(
    app: &mut AutarkApp,
    name: &str,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let mgr_arch = app.pkg_manager.arch.clone();
    let latest = app
        .packages
        .catalog
        .iter()
        .filter(|x| x.name == name && x.matches_arch(&mgr_arch))
        .max_by(|a, b| {
            VersionKey::parse(&a.version)
                .cmp(&VersionKey::parse(&b.version))
                .then(a.revision.cmp(&b.revision))
        })
        .cloned();
    let installed = app.packages.installed.get(name).cloned();
    let Some(meta) = latest else {
        return empty_state("Пакет не найден", "Его нет в загруженном индексе.", p)
            .into_any_element();
    };
    let is_installed = installed.is_some();
    let up_to_date = installed
        .as_ref()
        .map(|i| i.version == meta.version && i.revision == meta.revision)
        .unwrap_or(false);
    let busy = app.packages.busy.is_some();
    let spec_install = meta.name.clone();
    let spec_remove = meta.name.clone();

    let mut buttons: Vec<AnyElement> = Vec::new();
    if !up_to_date {
        let label = if is_installed { "обновить" } else { "установить" };
        let mut b = accent_button("pkg-detail-install", p).child(label.to_string());
        if !busy {
            b = b.on_click(cx.listener(move |app, _ev, _window, cx| {
                app.pkg_install(spec_install.clone(), is_installed, cx);
            }));
        } else {
            b = b.opacity(0.55);
        }
        buttons.push(b.into_any_element());
    }
    if is_installed {
        let mut b = soft_button("pkg-detail-remove", p, false).child("удалить");
        if !busy {
            b = b.on_click(cx.listener(move |app, _ev, _window, cx| {
                app.pkg_remove(spec_remove.clone(), cx);
            }));
        } else {
            b = b.opacity(0.55);
        }
        buttons.push(b.into_any_element());
    }
    if let Some(home) = &meta.homepage {
        let url = home.clone();
        buttons.push(
            soft_button("pkg-detail-site", p, false)
                .child("сайт")
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    crate::platform::open_url(&url);
                    app.show_toast("открыто в браузере", false, cx);
                }))
                .into_any_element(),
        );
    }

    let deps = if meta.deps.is_empty() {
        "нет".to_string()
    } else {
        meta.deps
            .iter()
            .map(|d| d.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let meta_row = |label: &'static str, value: String| {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(space::S8))
            .child(
                div()
                    .w(px(92.0))
                    .flex_shrink_0()
                    .text_size(px(font::CAPTION))
                    .line_height(relative(LINE_HEIGHT))
                    .text_color(c(p.muted))
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(font::CAPTION))
                    .line_height(relative(LINE_HEIGHT))
                    .text_color(c(p.fg))
                    .child(value),
            )
    };

    let mut card_el = card(div(), p)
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
                .items_center()
                .gap(px(space::S8))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(font::TITLE))
                        .line_height(relative(CONTROL_LINE_HEIGHT))
                        .font_weight(FontWeight::BOLD)
                        .child(meta.name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(font::LABEL))
                        .line_height(relative(CONTROL_LINE_HEIGHT))
                        .text_color(c(p.accent))
                        .child(meta.display_version()),
                )
                .child(div().flex_1())
                .child(if up_to_date {
                    badge("установлен", p.green, p).into_any_element()
                } else if is_installed {
                    badge(
                        format!(
                            "обновление {}",
                            installed
                                .as_ref()
                                .map(|i| i.display_version())
                                .unwrap_or_default()
                        ),
                        p.yellow,
                        p,
                    )
                    .into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .child(
            div()
                .text_size(px(font::BODY))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.fg))
                .child(meta.description.clone()),
        );
    card_el = card_el.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4))
            .child(meta_row("лицензия", meta.license.clone()))
            .child(meta_row(
                "загрузка",
                autark_pkg::human_bytes(meta.download_size),
            ))
            .child(meta_row(
                "установлено",
                autark_pkg::human_bytes(meta.size),
            ))
            .child(meta_row("архитектура", meta.arch.clone()))
            .child(meta_row("зависимости", deps)),
    );
    card_el = card_el.child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(space::S8))
            .children(buttons),
    );
    card_el.into_any_element()
}

pub fn render_packages(
    app: &mut AutarkApp,
    window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let viewport_w = window.viewport_size().width.as_f32();
    let landscape = viewport_w > window.viewport_size().height.as_f32();
    let show_desc = viewport_w >= 520.0;
    let search_focused = matches!(
        app.input.as_ref().map(|i| &i.target),
        Some(InputTarget::PackagesSearch)
    );
    let busy = app.packages.busy.clone();
    let latest = app.packages.latest(&app.pkg_manager);
    let upgradable = app.packages.upgradable(&app.pkg_manager);
    let search = app.packages.search.to_lowercase();
    let tab = app.packages.tab;

    let header = header_bar(&p)
        .child(
            icon_button("packages-back", &p, false)
                .child("←")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(header_title("Пакеты", &p))
        .child(div().flex_1())
        .child(crate::menu_view::menu_button("packages-menu", &p, cx));

    let tabs_buttons: Vec<AnyElement> = vec![
        soft_button("pkg-tab-catalog", &p, tab == PackagesTab::Catalog)
            .child(format!("Каталог ({})", latest.len()))
            .on_click(cx.listener(|app, _ev, _window, cx| {
                app.packages.tab = PackagesTab::Catalog;
                cx.notify();
            }))
            .into_any_element(),
        soft_button("pkg-tab-installed", &p, tab == PackagesTab::Installed)
            .child(format!(
                "Установлено ({})",
                app.packages.installed.packages.len()
            ))
            .on_click(cx.listener(|app, _ev, _window, cx| {
                app.packages.tab = PackagesTab::Installed;
                cx.notify();
            }))
            .into_any_element(),
        soft_button("pkg-tab-updates", &p, tab == PackagesTab::Updates)
            .child(format!("Обновления ({})", upgradable.len()))
            .on_click(cx.listener(|app, _ev, _window, cx| {
                app.packages.tab = PackagesTab::Updates;
                cx.notify();
            }))
            .into_any_element(),
    ];
    let action_buttons: Vec<AnyElement> = vec![
        soft_button("pkg-action-refresh", &p, false)
            .child("обновить")
            .on_click(cx.listener(|app, _ev, _window, cx| {
                let mgr = app.pkg_manager.clone();
                let tx = app.bg_sender();
                app.packages.refresh_index(cx, &mgr, tx);
                let tx2 = app.bg_sender();
                app.packages.refresh_installed(cx, &app.paths, tx2);
                app.show_toast("обновление индекса пакетов…", false, cx);
            }))
            .into_any_element(),
        soft_button("pkg-action-upgrade-all", &p, false)
            .child("обновить всё")
            .on_click(cx.listener(|app, _ev, _window, cx| app.pkg_upgrade_all(cx)))
            .into_any_element(),
        soft_button("pkg-action-repair", &p, false)
            .child("восстановить")
            .on_click(cx.listener(|app, _ev, _window, cx| app.pkg_repair(cx)))
            .into_any_element(),
    ];
    let wide = window.viewport_size().width.as_f32() >= 720.0;
    let top_row = if wide {
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S8))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S6))
                    .children(tabs_buttons),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S6))
                    .children(action_buttons),
            )
    } else {
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(space::S6))
            .children(tabs_buttons.into_iter().chain(action_buttons))
    };

    let search_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S6))
        .child(
            div()
                .id("pkg-search")
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .child(input_box(
                    &app.packages.search,
                    "поиск пакетов по имени или описанию…",
                    search_focused,
                    &p,
                    false,
                    true,
                ))
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    let text = app.packages.search.clone();
                    app.focus_input(InputTarget::PackagesSearch, text, false, cx);
                })),
        )
        .when(!app.packages.search.is_empty(), |d| {
            d.child(
                soft_button("pkg-search-clear", &p, false)
                    .child("очистить")
                    .on_click(cx.listener(|app, _ev, _window, cx| {
                        app.packages.search.clear();
                        if matches!(
                            app.input.as_ref().map(|i| &i.target),
                            Some(InputTarget::PackagesSearch)
                        ) {
                            if let Some(input) = app.input.as_mut() {
                                input.field.clear();
                            }
                        }
                        cx.notify();
                    })),
            )
        });

    let controls = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S8))
        .px(px(space::S12))
        .py(px(space::S8))
        .bg(c(p.bg))
        .border_b_1()
        .border_color(alpha(p.border, 0.65))
        .child(top_row)
        .child(search_row);

    let mut rows: Vec<AnyElement> = Vec::new();
    match tab {
        PackagesTab::Catalog => {
            if app.packages.index_error.is_some() && latest.is_empty() {
                let err = app.packages.index_error.clone().unwrap_or_default();
                rows.push(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S12))
                        .py(px(space::S12))
                        .child(card(div(), &p).w_full().p(px(space::S12)).flex().flex_col().gap(px(space::S6))
                            .child(div().text_size(px(font::BODY)).font_weight(FontWeight::BOLD).text_color(c(p.red)).child("Индекс пакетов недоступен"))
                            .child(div().text_size(px(font::CAPTION)).line_height(relative(LINE_HEIGHT)).text_color(c(p.muted)).child(err))
                            .child(div().text_size(px(font::CAPTION)).text_color(c(p.muted)).child(format!("репозиторий: {}", app.package_index_url()))))
                        .into_any_element(),
                );
            }
            for (name, meta) in latest.iter() {
                if !search.is_empty()
                    && !name.to_lowercase().contains(&search)
                    && !meta.description.to_lowercase().contains(&search)
                {
                    continue;
                }
                let selected = app.packages.selected.as_deref() == Some(name.as_str());
                let installed = app.packages.installed.get(name);
                let status = match installed {
                    Some(i) if i.version == meta.version && i.revision == meta.revision => {
                        "installed"
                    }
                    Some(_) => "update",
                    None => "",
                };
                let hash = name.bytes().fold(1469598103934665603u64, |a, b| {
                    (a ^ b as u64).wrapping_mul(1099511628211)
                });
                let name_click = name.clone();
                let mut row = div()
                    .id(("pkg-row", hash))
                    .flex_shrink_0()
                    .w_full()
                    .h(px(size::ROW))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(space::S8))
                    .px(px(space::S10))
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _ev, _window, cx| {
                        app.packages.selected = Some(name_click.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(2.0))
                            .h(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(1.0))
                            .bg(if selected { c(p.accent) } else { alpha(p.accent, 0.0) }),
                    );
                if show_desc {
                    row = row.child(
                        div()
                            .w(px(160.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::BODY))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(p.fg))
                            .child(name.clone()),
                    );
                } else {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::BODY))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(p.fg))
                            .child(name.clone()),
                    );
                }
                row = row.child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .text_size(px(font::CAPTION))
                        .line_height(relative(CONTROL_LINE_HEIGHT))
                        .text_color(c(p.accent))
                        .child(meta.version.clone()),
                );
                if show_desc {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::CAPTION))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .text_color(c(p.muted))
                            .child(meta.description.clone()),
                    );
                }
                if status == "installed" {
                    row = row.child(badge("установлен", p.green, &p).flex_shrink_0());
                } else if status == "update" {
                    row = row.child(badge("обновление", p.yellow, &p).flex_shrink_0());
                }
                if selected {
                    row = row
                        .bg(alpha(p.selection, 0.9))
                        .hover(|s| s.bg(c(p.selection)))
                        .active(|s| s.bg(c(p.selection)));
                } else {
                    row = row
                        .bg(alpha(p.selection, 0.0))
                        .hover(|s| s.bg(alpha(p.overlay, 0.75)))
                        .active(|s| s.bg(c(p.selection)));
                }
                rows.push(row.into_any_element());
            }
            if rows.is_empty() {
                if !app.packages.loaded {
                    rows.push(
                        empty_state(
                            "Загрузка каталога…",
                            "Проверяем подписанный индекс пакетов.",
                            &p,
                        )
                        .with_animation(
                            "pkg-loading-pulse",
                            motion::loading_pulse(),
                            |el, t| el.opacity(t),
                        )
                        .into_any_element(),
                    );
                } else if !search.is_empty() {
                    rows.push(empty_state(
                        "Ничего не найдено",
                        format!("В каталоге нет пакетов по запросу «{}».", app.packages.search),
                        &p,
                    ).into_any_element());
                } else {
                    rows.push(empty_state(
                        "Каталог пуст",
                        format!(
                            "В индексе нет пакетов для архитектуры {}. Нажмите «обновить».",
                            app.pkg_manager.arch
                        ),
                        &p,
                    ).into_any_element());
                }
            }
        }
        PackagesTab::Installed => {
            let mut installed_list: Vec<InstalledPackage> =
                app.packages.installed.packages.values().cloned().collect();
            installed_list.sort_by(|a, b| a.name.cmp(&b.name));
            let installed_total = installed_list.len();
            for inst in installed_list {
                if !search.is_empty()
                    && !inst.name.to_lowercase().contains(&search)
                    && !inst.description.to_lowercase().contains(&search)
                {
                    continue;
                }
                let selected = app.packages.selected.as_deref() == Some(inst.name.as_str());
                let hash = inst.name.bytes().fold(1469598103934665603u64, |a, b| {
                    (a ^ b as u64).wrapping_mul(1099511628211)
                });
                let name_click = inst.name.clone();
                let mut row = div()
                    .id(("pkg-inst", hash))
                    .flex_shrink_0()
                    .w_full()
                    .h(px(size::ROW))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(space::S8))
                    .px(px(space::S10))
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _ev, _window, cx| {
                        app.packages.selected = Some(name_click.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(2.0))
                            .h(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(1.0))
                            .bg(if selected { c(p.accent) } else { alpha(p.accent, 0.0) }),
                    );
                if show_desc {
                    row = row.child(
                        div()
                            .w(px(160.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::BODY))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(p.fg))
                            .child(inst.name.clone()),
                    );
                } else {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::BODY))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(p.fg))
                            .child(inst.name.clone()),
                    );
                }
                row = row.child(
                    div()
                        .w(px(64.0))
                        .flex_shrink_0()
                        .text_size(px(font::CAPTION))
                        .line_height(relative(CONTROL_LINE_HEIGHT))
                        .text_color(c(p.green))
                        .child(inst.display_version()),
                );
                if show_desc {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(font::CAPTION))
                            .line_height(relative(CONTROL_LINE_HEIGHT))
                            .text_color(c(p.muted))
                            .child(inst.description.clone()),
                    );
                }
                if selected {
                    row = row
                        .bg(alpha(p.selection, 0.9))
                        .hover(|s| s.bg(c(p.selection)))
                        .active(|s| s.bg(c(p.selection)));
                } else {
                    row = row
                        .bg(alpha(p.selection, 0.0))
                        .hover(|s| s.bg(alpha(p.overlay, 0.75)))
                        .active(|s| s.bg(c(p.selection)));
                }
                rows.push(row.into_any_element());
            }
            if rows.is_empty() {
                if !search.is_empty() && installed_total > 0 {
                    rows.push(empty_state(
                        "Ничего не найдено",
                        format!("Среди установленных пакетов нет совпадений по запросу «{}».", app.packages.search),
                        &p,
                    ).into_any_element());
                } else if installed_total == 0 {
                    rows.push(empty_state(
                        "Пакеты ещё не установлены",
                        "Откройте «Каталог» и установите нужный пакет.",
                        &p,
                    ).into_any_element());
                }
            }
        }
        PackagesTab::Updates => {
            let updates_total = upgradable.len();
            for (old, new) in upgradable {
                if !search.is_empty()
                    && !old.name.to_lowercase().contains(&search)
                    && !old.description.to_lowercase().contains(&search)
                    && !new.description.to_lowercase().contains(&search)
                {
                    continue;
                }
                let spec = old.name.clone();
                let name_click = old.name.clone();
                let hash = old.name.bytes().fold(1469598103934665603u64, |a, b| {
                    (a ^ b as u64).wrapping_mul(1099511628211)
                });
                rows.push(
                    div()
                        .id(("pkg-upd", hash))
                        .w_full()
                        .min_h(px(size::ROW))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(space::S8))
                        .px(px(space::S10))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _ev, _window, cx| {
                            app.packages.selected = Some(name_click.clone());
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(2.0))
                                .h(px(18.0))
                                .flex_shrink_0()
                                .rounded(px(1.0))
                                .bg(alpha(p.accent, 0.0)),
                        )
                        .child(if show_desc {
                            div()
                                .w(px(160.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::BODY))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(p.fg))
                                .child(old.name.clone())
                        } else {
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(font::BODY))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(p.fg))
                                .child(old.name.clone())
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .text_color(c(p.muted))
                                .child(format!("{} → ", old.display_version())),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .text_color(c(p.accent))
                                .child(new.display_version()),
                        )
                        .when(show_desc, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(font::CAPTION))
                                    .line_height(relative(CONTROL_LINE_HEIGHT))
                                    .text_color(c(p.muted))
                                    .child(new.description.clone()),
                            )
                        })
                        .child(
                            accent_button(("pkg-update", hash), &p)
                                .flex_shrink_0()
                                .child("обновить")
                                .on_click(cx.listener(move |app, _ev, _window, cx| {
                                    app.pkg_install(spec.clone(), true, cx);
                                })),
                        )
                        .into_any_element(),
                );
            }
            if rows.is_empty() {
                if !search.is_empty() && updates_total > 0 {
                    rows.push(empty_state(
                        "Ничего не найдено",
                        format!("Среди обновлений нет совпадений по запросу «{}».", app.packages.search),
                        &p,
                    ).into_any_element());
                } else if updates_total == 0 {
                    rows.push(empty_state(
                        "Обновлений нет",
                        "Все установленные пакеты соответствуют подписанному индексу.",
                        &p,
                    ).into_any_element());
                }
            }
        }
    }

    let list = div()
        .id("pkg-list")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py(px(space::S4))
        .children(rows);

    let selected_name = app.packages.selected.clone();
    let details: Option<AnyElement> = selected_name
        .as_deref()
        .and_then(|name| {
            let latest_has = app.packages.catalog.iter().any(|p| p.name == name)
                || app.packages.installed.get(name).is_some();
            if latest_has {
                Some((name.to_string(), detail_panel(app, name, &p, cx)))
            } else {
                None
            }
        })
        .map(|(name, el)| {
            let hash = name.bytes().fold(1469598103934665603u64, |a, b| {
                (a ^ b as u64).wrapping_mul(1099511628211)
            });
            div()
                .w_full()
                .child(el)
                .with_animation(
                    format!("pkg-detail-{hash}"),
                    motion::enter(motion::DETAIL),
                    |el, t| {
                        el.opacity(t)
                            .relative()
                            .top(px((1.0 - t) * motion::LIFT * 0.7))
                    },
                )
                .into_any_element()
        });

    let main = if landscape {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(space::S8))
            .p(px(space::S8))
            .child(list);
        if let Some(d) = details {
            row = row.child(
                div()
                    .id("pkg-detail-wide")
                    .w(px(360.0))
                    .flex_shrink_0()
                    .max_h_full()
                    .overflow_y_scroll()
                    .child(d),
            );
        }
        row
    } else {
        let mut col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(space::S8))
            .p(px(space::S8))
            .child(list);
        if let Some(d) = details {
            col = col.child(
                div()
                    .id("pkg-detail-narrow")
                    .w_full()
                    .flex_shrink_0()
                    .max_h(px(236.0))
                    .overflow_y_scroll()
                    .child(d),
            );
        }
        col
    };

    let clip = |s: &str, max: usize| -> String {
        if s.chars().count() <= max {
            s.to_string()
        } else {
            let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
            out.push('…');
            out
        }
    };
    let last_log = app.packages.log.last().cloned().map(|l| clip(&l, 75));
    let footer = div()
        .w_full()
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .px(px(space::S12))
        .py(px(space::S6))
        .flex()
        .flex_col()
        .gap(px(space::S2))
        .bg(c(p.surface))
        .border_t_1()
        .border_color(c(p.border))
        .text_size(px(font::CAPTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(c(p.muted))
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(clip(&format!("источник: {}", app.packages.index_url), 56)),
        )
        .when_some(last_log, |d, line| {
            d.child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(line),
            )
        });

    let busy_bar = busy.map(|label| {
        div()
            .w_full()
            .flex_shrink_0()
            .relative()
            .overflow_hidden()
            .min_h(px(32.0))
            .px(px(space::S12))
            .py(px(space::S6))
            .flex()
            .items_center()
            .bg(alpha(p.accent, 0.12))
            .border_b_1()
            .border_color(alpha(p.accent, 0.45))
            .child(
                div()
                    .text_size(px(font::CAPTION))
                    .line_height(relative(CONTROL_LINE_HEIGHT))
                    .text_color(c(p.accent))
                    .child(format!("{label}…"))
                    .with_animation(
                        "pkg-busy-pulse",
                        motion::loading_pulse(),
                        |el, t| el.opacity(t),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(-motion::BUSY_INDICATOR))
                    .h(px(2.0))
                    .w(px(motion::BUSY_INDICATOR))
                    .bg(c(p.accent))
                    .with_animation("pkg-busy-sweep", motion::sweep(), move |el, t| {
                        el.left(px(
                            -motion::BUSY_INDICATOR + (viewport_w + motion::BUSY_INDICATOR) * t,
                        ))
                    }),
            )
    });

    let mut root = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .text_color(c(p.fg))
        .child(header)
        .child(controls);
    if let Some(b) = busy_bar {
        root = root.child(b);
    }
    root.child(main).child(footer).into_any_element()
}

impl AutarkApp {
    fn package_index_url(&self) -> String {
        self.packages.index_url.clone()
    }
}
