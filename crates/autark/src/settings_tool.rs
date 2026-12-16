//! Settings tool: application, terminal, keyboard, packages and environment.

use gpui::{AnyElement, Context, FontWeight, Stateful, Window, div, prelude::*, px, relative};

use crate::app::{AutarkApp, ConfirmAction, InputTarget, Tool, palette_for};
use crate::platform;
use crate::ui::{
    CONTROL_LINE_HEIGHT, LINE_HEIGHT, Palette, accent_button, c, field_label, font, header_bar,
    header_title, icon_button, input_box, section_label, size, soft_button, space,
};

fn row(label: &str, p: &Palette, right: AnyElement) -> AnyElement {
    div()
        .w_full()
        .flex_shrink_0()
        .min_h(px(size::ROW))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S8))
        .py(px(space::S2))
        .child(
            div()
                .flex_1()
                .min_w(px(96.0))
                .text_size(px(font::BODY))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.fg))
                .child(label.to_string()),
        )
        .child(div().flex_shrink_0().child(right))
        .into_any_element()
}

fn section(title: &str, p: &Palette, children: Vec<AnyElement>) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S8))
        .child(section_label(title, p))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(space::S2))
                .children(children),
        )
        .into_any_element()
}

fn toggle_btn(id: &'static str, active: bool, label: &str, p: &Palette) -> Stateful<gpui::Div> {
    soft_button(id, p, active)
        .min_w(px(72.0))
        .child(label.to_string())
}

fn stepper(
    id: &'static str,
    value: String,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
    dec: impl Fn(&mut AutarkApp, &mut Context<AutarkApp>) + 'static,
    inc: impl Fn(&mut AutarkApp, &mut Context<AutarkApp>) + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S4))
        .child(
            icon_button(format!("{id}-dec"), p, false)
                .text_size(px(font::TITLE))
                .child("−")
                .on_click(cx.listener(move |app, _ev, _window, cx| dec(app, cx))),
        )
        .child(
            div()
                .w(px(48.0))
                .flex()
                .justify_center()
                .text_size(px(font::LABEL))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(c(p.fg))
                .child(value),
        )
        .child(
            icon_button(format!("{id}-inc"), p, false)
                .text_size(px(font::TITLE))
                .child("+")
                .on_click(cx.listener(move |app, _ev, _window, cx| inc(app, cx))),
        )
        .into_any_element()
}

pub fn render_settings(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let header = header_bar(&p)
        .child(
            icon_button("settings-back", &p, false)
                .child("←")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(header_title("Настройки", &p))
        .child(div().flex_1())
        .child(
            accent_button("settings-save", &p)
                .child("сохранить")
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.commit_input(cx);
                    app.save_config();
                    app.show_toast("настройки сохранены", false, cx);
                })),
        )
        .child(crate::menu_view::menu_button("settings-menu", &p, cx));

    // ── Appearance ───────────────────────────────────────────────────────────
    let theme_name = app.theme.name.clone();
    let font_size = app.config.general.font_size;
    let padding = app.config.terminal.padding;
    let scrollback = app.config.terminal.scrollback;
    let appearance = section(
        "ВНЕШНИЙ ВИД",
        &p,
        vec![
            row(
                "Тема",
                &p,
                soft_button("settings-theme", &p, false)
                    .min_w(px(152.0))
                    .child(theme_name)
                    .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Themes, cx)))
                    .into_any_element(),
            ),
            row(
                "Размер шрифта",
                &p,
                stepper(
                    "settings-font-size",
                    format!("{font_size:.1}"),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.general.font_size =
                            (app.config.general.font_size - 0.5).max(8.0);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.general.font_size =
                            (app.config.general.font_size + 0.5).min(28.0);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "Отступы терминала",
                &p,
                stepper(
                    "settings-padding",
                    format!("{padding:.0}"),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.terminal.padding =
                            (app.config.terminal.padding - 1.0).max(0.0);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.terminal.padding =
                            (app.config.terminal.padding + 1.0).min(32.0);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "История терминала (строк)",
                &p,
                stepper(
                    "settings-scrollback",
                    format!("{scrollback}"),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.terminal.scrollback =
                            app.config.terminal.scrollback.saturating_sub(1000).max(100);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.terminal.scrollback =
                            (app.config.terminal.scrollback + 1000).min(200_000);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "Панель вкладок",
                &p,
                toggle_btn(
                    "settings-tab-strip",
                    app.config.terminal.show_tab_strip,
                    if app.config.terminal.show_tab_strip {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.terminal.show_tab_strip = !app.config.terminal.show_tab_strip;
                    app.save_config();
                    cx.notify();
                }))
                .into_any_element(),
            ),
            row(
                "Копировать при выборе",
                &p,
                toggle_btn(
                    "settings-copy-on-select",
                    app.config.terminal.copy_on_select,
                    if app.config.terminal.copy_on_select {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.terminal.copy_on_select = !app.config.terminal.copy_on_select;
                    app.save_config();
                    cx.notify();
                }))
                .into_any_element(),
            ),
        ],
    );

    // ── Keyboard ─────────────────────────────────────────────────────────────
    let kb = app.config.keyboard.clone();
    let layout_title = app
        .layouts
        .resolve(&app.current_layout_name())
        .title
        .clone();
    let mut lang_buttons: Vec<AnyElement> = Vec::new();
    for lang in &kb.languages {
        let name = app.layouts.resolve(lang).title.clone();
        let lang_code = lang.clone();
        let active = app.current_layout_name() == *lang;
        lang_buttons.push(
            soft_button(format!("settings-lang-{lang_code}"), &p, active)
                .min_w(px(56.0))
                .child(name)
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    app.ui_state.keyboard_layout = Some(lang_code.clone());
                    let _ = app.ui_state.save(&app.paths);
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    let keyboard_section = section(
        "КЛАВИАТУРА",
        &p,
        vec![
            row(
                "Встроенная клавиатура",
                &p,
                toggle_btn(
                    "settings-keyboard-visible",
                    app.keyboard.visible,
                    if app.keyboard.visible {
                        "показана"
                    } else {
                        "скрыта"
                    },
                    &p,
                )
                .min_w(px(88.0))
                .on_click(cx.listener(|app, _ev, _window, cx| app.toggle_keyboard(cx)))
                .into_any_element(),
            ),
            row(
                "Включать при запуске",
                &p,
                toggle_btn(
                    "settings-keyboard-enabled",
                    kb.enabled,
                    if kb.enabled { "вкл" } else { "выкл" },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.keyboard.enabled = !app.config.keyboard.enabled;
                    app.save_config();
                    app.keyboard.visible = app.config.keyboard.enabled;
                    cx.notify();
                }))
                .into_any_element(),
            ),
            row(
                "Высота в портретном режиме (dp)",
                &p,
                stepper(
                    "settings-kb-height",
                    format!("{:.0}", kb.height),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.keyboard.height = (app.config.keyboard.height - 10.0).max(140.0);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.keyboard.height = (app.config.keyboard.height + 10.0).min(480.0);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "Высота в альбомном режиме (dp)",
                &p,
                stepper(
                    "settings-kb-land-height",
                    format!("{:.0}", kb.landscape_height),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.keyboard.landscape_height =
                            (app.config.keyboard.landscape_height - 8.0).max(120.0);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.keyboard.landscape_height =
                            (app.config.keyboard.landscape_height + 8.0).min(380.0);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "Непрозрачность",
                &p,
                stepper(
                    "settings-kb-opacity",
                    format!("{:.2}", kb.opacity),
                    &p,
                    cx,
                    |app, cx| {
                        app.config.keyboard.opacity =
                            (app.config.keyboard.opacity - 0.05).max(0.35);
                        app.save_config();
                        cx.notify();
                    },
                    |app, cx| {
                        app.config.keyboard.opacity =
                            (app.config.keyboard.opacity + 0.05).min(1.0);
                        app.save_config();
                        cx.notify();
                    },
                ),
            ),
            row(
                "Вибрация",
                &p,
                toggle_btn(
                    "settings-haptics",
                    kb.haptics,
                    if kb.haptics { "вкл" } else { "выкл" },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.keyboard.haptics = !app.config.keyboard.haptics;
                    app.save_config();
                    platform::haptic(app.config.keyboard.haptics, 15);
                    cx.notify();
                }))
                .into_any_element(),
            ),
            row(
                "Системная клавиатура",
                &p,
                toggle_btn(
                    "settings-system-keyboard",
                    kb.allow_system_keyboard,
                    if kb.allow_system_keyboard {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.keyboard.allow_system_keyboard =
                        !app.config.keyboard.allow_system_keyboard;
                    app.save_config();
                    cx.notify();
                }))
                .into_any_element(),
            ),
            row(
                format!("Раскладки ({layout_title})", layout_title = layout_title).as_str(),
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(space::S6))
                    .children(lang_buttons)
                    .into_any_element(),
            ),
            row(
                "Быстрые команды",
                &p,
                div()
                    .text_size(px(font::CAPTION))
                    .line_height(relative(CONTROL_LINE_HEIGHT))
                    .text_color(c(p.muted))
                    .child(format!("команд в config.toml: {}", kb.quick_commands.len()))
                    .into_any_element(),
            ),
        ],
    );

    // ── Packages ─────────────────────────────────────────────────────────────
    let index_url = app.config.packages.index_url.clone();
    let focused_url = matches!(
        app.input.as_ref().map(|i| &i.target),
        Some(InputTarget::SettingsIndexUrl)
    );
    let url_field = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S6))
        .child(
            div()
                .text_size(px(font::BODY))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.fg))
                .child("URL каталога пакетов"),
        )
        .child(
            div()
                .id("settings-index-url")
                .w_full()
                .cursor_pointer()
                .child(input_box(
                    &index_url,
                    "https://…/index/stable.json",
                    focused_url,
                    &p,
                    false,
                    true,
                ))
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    let url = app.config.packages.index_url.clone();
                    app.focus_input(InputTarget::SettingsIndexUrl, url, false, cx);
                })),
        )
        .child(field_label("Подписанный JSON-индекс пакетов", &p))
        .into_any_element();
    let packages_section = section(
        "ПАКЕТЫ",
        &p,
        vec![
            url_field,
            row(
                "Обновлять индекс",
                &p,
                toggle_btn(
                    "settings-auto-refresh",
                    app.config.packages.auto_refresh_index,
                    if app.config.packages.auto_refresh_index {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    &p,
                )
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    app.config.packages.auto_refresh_index =
                        !app.config.packages.auto_refresh_index;
                    app.save_config();
                    cx.notify();
                }))
                .into_any_element(),
            ),
            row(
                "Транзакции",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S8))
                    .child(
                        soft_button("settings-repair-txn", &p, false)
                            .child("восстановить")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                let mgr = app.pkg_manager.clone();
                                match mgr.recover() {
                                    Ok(true) => {
                                        app.show_toast("прерванная операция отменена", false, cx)
                                    }
                                    Ok(false) => {
                                        app.show_toast("прерванных операций нет", false, cx)
                                    }
                                    Err(e) => app.show_toast(
                                        format!("ошибка восстановления: {e}"),
                                        true,
                                        cx,
                                    ),
                                }
                            })),
                    )
                    .child(
                        accent_button("settings-open-packages", &p)
                            .child("открыть пакеты")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                app.open_tool(Tool::Packages, cx)
                            })),
                    )
                    .into_any_element(),
            ),
        ],
    );

    // ── Environment ──────────────────────────────────────────────────────────
    let shells = ["bash", "sh", "dash", "mksh"];
    let mut shell_buttons: Vec<AnyElement> = Vec::new();
    for shell in shells {
        let installed = crate::terminal::resolve_shell_program(&app.paths, shell).is_some();
        let current = app.config.general.shell == shell;
        let shell_name = shell.to_string();
        let mut b = soft_button(format!("settings-shell-{shell}"), &p, current).child(shell);
        if installed {
            b = b.on_click(cx.listener(move |app, _ev, _window, cx| {
                app.config.general.shell = shell_name.clone();
                app.save_config();
                app.show_toast(format!("оболочка: {}", shell_name), false, cx);
                cx.notify();
            }));
        } else {
            b = b.opacity(0.45);
        }
        shell_buttons.push(b.into_any_element());
    }
    let index_settings = index_url.clone();
    let environment = section(
        "ОКРУЖЕНИЕ",
        &p,
        vec![
            row(
                "Оболочка",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S6))
                    .children(shell_buttons)
                    .into_any_element(),
            ),
            row(
                "Настройки и состояние",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S8))
                    .child(
                        soft_button("settings-reset-config", &p, false)
                            .child("сброс настроек")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                app.open_confirm(
                                    "Сбросить настройки?",
                                    "Все значения вернутся к умолчаниям. Темы и пакеты сохранятся.",
                                    "Сбросить",
                                    ConfirmAction::ResetConfig,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        soft_button("settings-reset-state", &p, false)
                            .child("сброс интерфейса")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                app.open_confirm(
                                    "Сбросить интерфейс?",
                                    "Раскладка и рабочие столы вернутся к умолчаниям.",
                                    "Сбросить",
                                    ConfirmAction::ResetState,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            ),
        ],
    );

    // ── About ────────────────────────────────────────────────────────────────
    let device = platform::device_description();
    let arch = app.boot_info.arch.clone();
    let health = if app.boot_error.is_some() {
        "оболочка недоступна"
    } else {
        "готово"
    };
    let value_text = |value: String, color: u32| {
        div()
            .max_w(px(280.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(font::LABEL))
            .line_height(relative(CONTROL_LINE_HEIGHT))
            .text_color(c(color))
            .child(value)
            .into_any_element()
    };
    let about = section(
        "О СИСТЕМЕ",
        &p,
        vec![
            row(
                "Версия",
                &p,
                value_text(format!("Autark {}", autark_core::VERSION), p.fg),
            ),
            row("Устройство", &p, value_text(format!("{device} · {arch}"), p.fg)),
            row(
                "Среда",
                &p,
                value_text(
                    health.to_string(),
                    if app.boot_error.is_some() { p.red } else { p.green },
                ),
            ),
            row(
                "Префикс",
                &p,
                value_text(
                    format!(
                        "…/{}",
                        app.paths
                            .prefix
                            .file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default()
                    ),
                    p.muted,
                ),
            ),
            row(
                "Домашняя папка",
                &p,
                value_text(
                    format!(
                        "…/{}",
                        app.paths
                            .home
                            .file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default()
                    ),
                    p.muted,
                ),
            ),
            row(
                "Диагностика",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S8))
                    .child(
                        soft_button("settings-copy-diagnostics", &p, false)
                            .child("копировать")
                            .on_click(cx.listener(move |app, _ev, _window, cx| {
                                let text = format!(
                                    "Autark {} · {} · {} · префикс={} · дом={} · тема={} · индекс={}",
                                    autark_core::VERSION,
                                    app.boot_info.arch,
                                    platform::device_description(),
                                    app.paths.prefix.display(),
                                    app.paths.home.display(),
                                    app.theme.slug,
                                    index_settings
                                );
                                platform::set_clipboard(&text);
                                app.show_toast("диагностика скопирована", false, cx);
                            })),
                    )
                    .child(
                        soft_button("settings-share", &p, false)
                            .child("поделиться")
                            .on_click(cx.listener(|app, _ev, _window, cx| {
                                let text = format!(
                                    "Autark {} на {} ({}). Тема: {}",
                                    autark_core::VERSION,
                                    platform::device_description(),
                                    app.boot_info.arch,
                                    app.theme.name
                                );
                                platform::share_text(&text);
                                app.show_toast("отправлено", false, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            row(
                "Шрифт и значки",
                &p,
                value_text("JetBrainsMono Nerd Font (OFL-1.1)".into(), p.muted),
            ),
        ],
    );

    let landscape = window.viewport_size().width.as_f32() > window.viewport_size().height.as_f32();
    let page = if landscape {
        div()
            .w_full()
            .max_w(px(1040.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(space::S20))
            .p(px(space::S12))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S20))
                    .child(appearance)
                    .child(packages_section)
                    .child(environment),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S20))
                    .child(keyboard_section)
                    .child(about),
            )
    } else {
        div()
            .w_full()
            .max_w(px(720.0))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(space::S20))
            .p(px(space::S12))
            .child(appearance)
            .child(keyboard_section)
            .child(packages_section)
            .child(environment)
            .child(about)
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .text_color(c(p.fg))
        .child(header)
        .child(
            div()
                .id("settings-scroll")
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
