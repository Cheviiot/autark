//! Settings tool: application, terminal, keyboard, packages and environment.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};

use crate::app::{AutarkApp, ConfirmAction, InputTarget, PromptAction, Tool, palette_for};
use crate::platform;
use crate::ui::{Palette, alpha, c, input_box};

fn row(label: &str, p: &Palette, right: AnyElement) -> AnyElement {
    div()
        .w_full()
        .min_h(px(36.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(10.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(alpha(p.border, 0.6))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.0))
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
        .gap(px(4.0))
        .child(crate::ui::section_label(title, p))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .bg(c(p.surface))
                .border_1()
                .border_color(c(p.border))
                .rounded(px(2.0))
                .children(children),
        )
        .into_any_element()
}

fn text_btn(text: &str, active: bool, p: &Palette) -> gpui::Div {
    crate::ui::soft_button(div(), p, active).child(text.to_string())
}

pub fn render_settings(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let family = app.config.general.font_family.clone();
    let header = div()
        .w_full()
        .h(px(36.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .bg(c(p.surface))
        .border_b_1()
        .border_color(c(p.border))
        .child(
            crate::ui::soft_button(div(), &p, false)
                .w(px(40.0))
                .flex_shrink_0()
                .child("←")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx)),
                ),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::BOLD)
                .child("Настройки"),
        )
        .child(div().flex_1())
        .child(
            crate::ui::soft_button(div(), &p, false)
                .flex_shrink_0()
                .child("сохранить")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.save_config();
                        app.show_toast("настройки сохранены", false, cx);
                    }),
                ),
        )
        .child(crate::menu_view::menu_button(&p, cx));

    let mut content: Vec<AnyElement> = Vec::new();

    // ── Appearance ───────────────────────────────────────────────────────────
    let theme_name = app.theme.name.clone();
    let font_size = app.config.general.font_size;
    let padding = app.config.terminal.padding;
    let scrollback = app.config.terminal.scrollback;
    content.push(section(
        "ВНЕШНИЙ ВИД",
        &p,
        vec![
            row(
                "Тема",
                &p,
                text_btn(&theme_name, true, &p)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Themes, cx)),
                    )
                    .into_any_element(),
            ),
            row(
                "Размер шрифта",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(text_btn("−", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.general.font_size =
                                (app.config.general.font_size - 0.5).max(8.0);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .w(px(40.0))
                            .text_size(px(11.5))
                            .child(format!("{font_size:.1}")),
                    )
                    .child(text_btn("+", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.general.font_size =
                                (app.config.general.font_size + 0.5).min(28.0);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ),
            row(
                "Отступы терминала",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(text_btn("−", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.terminal.padding =
                                (app.config.terminal.padding - 1.0).max(0.0);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .w(px(40.0))
                            .text_size(px(11.5))
                            .child(format!("{padding:.0}")),
                    )
                    .child(text_btn("+", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.terminal.padding =
                                (app.config.terminal.padding + 1.0).min(32.0);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ),
            row(
                "Прокрутка (строк)",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(text_btn("−", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.terminal.scrollback =
                                app.config.terminal.scrollback.saturating_sub(1000).max(100);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .w(px(56.0))
                            .text_size(px(11.5))
                            .child(format!("{scrollback}")),
                    )
                    .child(text_btn("+", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            app.config.terminal.scrollback =
                                (app.config.terminal.scrollback + 1000).min(200_000);
                            app.save_config();
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ),
            row(
                "Полоса вкладок",
                &p,
                text_btn(
                    if app.config.terminal.show_tab_strip {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    app.config.terminal.show_tab_strip,
                    &p,
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.terminal.show_tab_strip = !app.config.terminal.show_tab_strip;
                        app.save_config();
                        cx.notify();
                    }),
                )
                .into_any_element(),
            ),
            row(
                "Копировать при выборе",
                &p,
                text_btn(
                    if app.config.terminal.copy_on_select {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    app.config.terminal.copy_on_select,
                    &p,
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.terminal.copy_on_select = !app.config.terminal.copy_on_select;
                        app.save_config();
                        cx.notify();
                    }),
                )
                .into_any_element(),
            ),
        ],
    ));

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
            text_btn(&name, active, &p)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |app, _ev, _window, cx| {
                        app.ui_state.keyboard_layout = Some(lang_code.clone());
                        let _ = app.ui_state.save(&app.paths);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
    }
    let mut kb_rows = vec![
        row(
            "Встроенная клавиатура",
            &p,
            text_btn(
                if app.keyboard.visible {
                    "показана"
                } else {
                    "скрыта"
                },
                app.keyboard.visible,
                &p,
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _ev, _window, cx| app.toggle_keyboard(cx)),
            )
            .into_any_element(),
        ),
        row(
            "Включать при запуске",
            &p,
            text_btn(if kb.enabled { "вкл" } else { "выкл" }, kb.enabled, &p)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.enabled = !app.config.keyboard.enabled;
                        app.save_config();
                        app.keyboard.visible = app.config.keyboard.enabled;
                        cx.notify();
                    }),
                )
                .into_any_element(),
        ),
        row(
            "Высота портрет (dp)",
            &p,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(text_btn("−", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.height = (app.config.keyboard.height - 10.0).max(140.0);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .w(px(40.0))
                        .text_size(px(11.5))
                        .child(format!("{:.0}", kb.height)),
                )
                .child(text_btn("+", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.height = (app.config.keyboard.height + 10.0).min(480.0);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        ),
        row(
            "Высота альбом (dp)",
            &p,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(text_btn("−", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.landscape_height =
                            (app.config.keyboard.landscape_height - 8.0).max(120.0);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .w(px(40.0))
                        .text_size(px(11.5))
                        .child(format!("{:.0}", kb.landscape_height)),
                )
                .child(text_btn("+", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.landscape_height =
                            (app.config.keyboard.landscape_height + 8.0).min(380.0);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        ),
        row(
            "Непрозрачность",
            &p,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(text_btn("−", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.opacity =
                            (app.config.keyboard.opacity - 0.05).max(0.35);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .w(px(40.0))
                        .text_size(px(11.5))
                        .child(format!("{:.2}", kb.opacity)),
                )
                .child(text_btn("+", false, &p).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.opacity = (app.config.keyboard.opacity + 0.05).min(1.0);
                        app.save_config();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        ),
        row(
            "Вибрация",
            &p,
            text_btn(if kb.haptics { "вкл" } else { "выкл" }, kb.haptics, &p)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.keyboard.haptics = !app.config.keyboard.haptics;
                        app.save_config();
                        platform::haptic(app.config.keyboard.haptics, 15);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        ),
        row(
            "Системная клавиатура",
            &p,
            text_btn(
                if kb.allow_system_keyboard {
                    "вкл"
                } else {
                    "выкл"
                },
                kb.allow_system_keyboard,
                &p,
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _ev, _window, cx| {
                    app.config.keyboard.allow_system_keyboard =
                        !app.config.keyboard.allow_system_keyboard;
                    app.save_config();
                    cx.notify();
                }),
            )
            .into_any_element(),
        ),
        row(
            format!("Раскладки ({layout_title})", layout_title = layout_title).as_str(),
            &p,
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .children(lang_buttons)
                .into_any_element(),
        ),
        row(
            "Быстрые команды",
            &p,
            div()
                .text_size(px(10.5))
                .text_color(c(p.muted))
                .child(format!("задано в config.toml: {}", kb.quick_commands.len()))
                .into_any_element(),
        ),
    ];
    // Labels need 'static for section labels; `row` takes &str.
    content.push(section("КЛАВИАТУРА", &p, kb_rows.drain(..).collect()));

    // ── Packages ─────────────────────────────────────────────────────────────
    let index_url = app.config.packages.index_url.clone();
    let focused_url = matches!(
        app.input.as_ref().map(|i| &i.target),
        Some(InputTarget::SettingsIndexUrl)
    );
    let url_input = div()
        .id("settings-index-url")
        .flex_1()
        .min_w_0()
        .max_w(px(316.0))
        .cursor_pointer()
        .child(input_box(
            &index_url,
            "https://…/index/stable.json",
            focused_url,
            &p,
            false,
            true,
        ))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |app, _ev, _window, cx| {
                let url = app.config.packages.index_url.clone();
                app.focus_input(InputTarget::SettingsIndexUrl, url, false, cx);
            }),
        )
        .into_any_element();
    content.push(section(
        "ПАКЕТЫ",
        &p,
        vec![
            row("Адрес индекса", &p, url_input),
            row(
                "Обновлять индекс",
                &p,
                text_btn(
                    if app.config.packages.auto_refresh_index {
                        "вкл"
                    } else {
                        "выкл"
                    },
                    app.config.packages.auto_refresh_index,
                    &p,
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| {
                        app.config.packages.auto_refresh_index =
                            !app.config.packages.auto_refresh_index;
                        app.save_config();
                        cx.notify();
                    }),
                )
                .into_any_element(),
            ),
            row(
                "Транзакции",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(text_btn("починить", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            let mgr = app.pkg_manager.clone();
                            match mgr.recover() {
                                Ok(true) => {
                                    app.show_toast("прерванная транзакция откатена", false, cx)
                                }
                                Ok(false) => app.show_toast("прерванных транзакций нет", false, cx),
                                Err(e) => app.show_toast(format!("ошибка починки: {e}"), true, cx),
                            }
                        }),
                    ))
                    .child(text_btn("открыть пакеты", true, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Packages, cx)),
                    ))
                    .into_any_element(),
            ),
        ],
    ));

    // ── Environment ──────────────────────────────────────────────────────────
    let shells = ["bash", "sh", "dash", "mksh"];
    let mut shell_buttons: Vec<AnyElement> = Vec::new();
    for shell in shells {
        let installed = app.paths.bin_dir().join(shell).exists();
        let current = app.config.general.shell == shell;
        let shell_name = shell.to_string();
        let mut b = text_btn(
            &format!("{shell}{}", if installed { "" } else { " ·" }),
            current,
            &p,
        );
        if installed {
            b = b.on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |app, _ev, _window, cx| {
                    app.config.general.shell = shell_name.clone();
                    app.save_config();
                    app.show_toast(format!("оболочка: {}", shell_name), false, cx);
                    cx.notify();
                }),
            );
        }
        shell_buttons.push(b.into_any_element());
    }
    let index_settings = index_url.clone();
    content.push(section(
        "ОКРУЖЕНИЕ",
        &p,
        vec![
            row(
                "Оболочка",
                &p,
                div().flex().flex_row().gap(px(4.0)).children(shell_buttons).into_any_element(),
            ),
            row(
                "Настройки и состояние",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.0))
                    .child(text_btn("сброс настроек", false, &p).on_mouse_down(gpui::MouseButton::Left, cx.listener(|app, _ev, _window, cx| {
                        app.open_confirm("Сбросить настройки?", "Все значения вернутся к умолчаниям. Темы и пакеты сохранятся.", "Сбросить", ConfirmAction::ResetConfig, cx);
                    })))
                    .child(text_btn("сброс интерфейса", false, &p).on_mouse_down(gpui::MouseButton::Left, cx.listener(|app, _ev, _window, cx| {
                        app.open_confirm("Сбросить интерфейс?", "Положение виджета, раскладка и рабочие столы вернутся к умолчаниям.", "Сбросить", ConfirmAction::ResetState, cx);
                    })))
                    .into_any_element(),
            ),
        ],
    ));

    // ── About ────────────────────────────────────────────────────────────────
    let device = platform::device_description();
    let arch = app.boot_info.arch.clone();
    let health = if app.boot_error.is_some() {
        "оболочка недоступна"
    } else {
        "готово"
    };
    content.push(section(
        "О СИСТЕМЕ",
        &p,
        vec![
            row(
                "Версия",
                &p,
                div()
                    .text_size(px(11.5))
                    .child(format!("Autark {}", autark_core::VERSION))
                    .into_any_element(),
            ),
            row(
                "Устройство",
                &p,
                div()
                    .text_size(px(11.5))
                    .child(format!("{device} · {arch}"))
                    .into_any_element(),
            ),
            row(
                "Среда",
                &p,
                div()
                    .text_size(px(11.5))
                    .text_color(if app.boot_error.is_some() {
                        c(p.red)
                    } else {
                        c(p.green)
                    })
                    .child(health)
                    .into_any_element(),
            ),
            row(
                "Префикс",
                &p,
                div()
                    .max_w(px(240.0))
                    .text_size(px(10.0))
                    .text_color(c(p.muted))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(format!(
                        "…/{}",
                        app.paths
                            .prefix
                            .file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default()
                    ))
                    .into_any_element(),
            ),
            row(
                "Дом",
                &p,
                div()
                    .max_w(px(240.0))
                    .text_size(px(10.0))
                    .text_color(c(p.muted))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(format!(
                        "…/{}",
                        app.paths
                            .home
                            .file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default()
                    ))
                    .into_any_element(),
            ),
            row(
                "Диагностика",
                &p,
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(text_btn("копировать", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |app, _ev, _window, cx| {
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
                        }),
                    ))
                    .child(text_btn("поделиться", false, &p).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|app, _ev, _window, cx| {
                            let text = format!(
                                "Autark {} на {} ({}). Тема: {}",
                                autark_core::VERSION,
                                platform::device_description(),
                                app.boot_info.arch,
                                app.theme.name
                            );
                            platform::share_text(&text);
                            app.show_toast("отправлено", false, cx);
                        }),
                    ))
                    .into_any_element(),
            ),
            row(
                "Шрифт и значки",
                &p,
                div()
                    .text_size(px(10.5))
                    .text_color(c(p.muted))
                    .child("JetBrainsMono Nerd Font (OFL-1.1)")
                    .into_any_element(),
            ),
        ],
    ));

    let page = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(12.0))
        .p(px(10.0))
        .w_full()
        .max_w(px(760.0))
        .children(content);

    let _ = PromptAction::FilesNewDir { pane: 0 };
    let _ = family;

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
                .child(page),
        )
        .into_any_element()
}
