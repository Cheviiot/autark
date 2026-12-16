//! Unified Omarchy-style menu and compact header menu button.

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, MouseUpEvent, Window, div,
    prelude::*, px, rgba,
};

use crate::app::{AutarkApp, Tool, palette_for};
use crate::ui::{Palette, alpha, c};

/// Compact header button that opens the unified Autark menu from tool pages.
pub fn menu_button(p: &Palette, cx: &mut Context<AutarkApp>) -> AnyElement {
    crate::ui::soft_button(div(), p, false)
        .w(px(40.0))
        .flex_shrink_0()
        .child("☰")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _ev, _window, cx| app.toggle_menu(cx)),
        )
        .into_any_element()
}

struct MenuEntry {
    icon: &'static str,
    label: String,
    hint: &'static str,
    action: MenuAction,
    accent: bool,
}

#[derive(Clone)]
enum MenuAction {
    Tool(Tool),
    NewTab,
    SplitRow,
    SplitColumn,
    CloseTab,
    ClosePane,
    Workspace(usize),
    ToggleKeyboard,
    SystemKeyboard,
    Theme,
}

fn menu_row(
    entry: MenuEntry,
    index: usize,
    p: &Palette,
    show_hint: bool,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let hint = entry.hint;
    let icon = entry.icon;
    let label = entry.label;
    let action = entry.action;
    let accent = entry.accent;
    let fg = if accent { p.accent } else { p.fg };
    let show_hint = show_hint && !hint.is_empty();
    div()
        .id(("menu-row", index))
        .w_full()
        .h(px(34.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .rounded(px(1.0))
        .cursor_pointer()
        .text_color(c(fg))
        .hover(|s| s.bg(c(p.selection)))
        .child(
            div()
                .w(px(28.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(if accent { c(p.accent) } else { c(p.muted) })
                .child(icon),
        )
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).child(label))
        .when(show_hint, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap().text_ellipsis()
                    .text_size(px(10.0))
                    .text_color(c(p.muted))
                    .child(hint),
            )
        })
        .on_click(cx.listener(move |app, _ev, _window, cx| {
            app.menu_action(action.clone(), cx);
        }))
        .into_any_element()
}

impl AutarkApp {
    fn menu_action(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        match action {
            MenuAction::Tool(tool) => self.open_tool(tool, cx),
            MenuAction::NewTab => {
                self.menu_open = false;
                self.new_tab(cx);
            }
            MenuAction::SplitRow => {
                self.split_active(crate::app::SplitDir::Row, cx);
            }
            MenuAction::SplitColumn => {
                self.split_active(crate::app::SplitDir::Column, cx);
            }
            MenuAction::CloseTab => {
                self.menu_open = false;
                self.close_active_tab(cx);
            }
            MenuAction::ClosePane => {
                self.menu_open = false;
                self.close_active_pane(cx);
            }
            MenuAction::Workspace(idx) => {
                self.switch_workspace(idx, cx);
            }
            MenuAction::ToggleKeyboard => {
                self.menu_open = false;
                self.toggle_keyboard(cx);
            }
            MenuAction::SystemKeyboard => {
                self.menu_open = false;
                self.show_system_keyboard(cx);
            }
            MenuAction::Theme => self.open_tool(Tool::Themes, cx),
        }
    }
}

fn push_menu_entry(
    rows: &mut Vec<AnyElement>,
    idx: &mut usize,
    entry: MenuEntry,
    p: &Palette,
    show_hints: bool,
    cx: &mut Context<AutarkApp>,
) {
    rows.push(menu_row(entry, *idx, p, show_hints, cx));
    *idx += 1;
}

fn menu_divider(p: &Palette, idx: &mut usize) -> AnyElement {
    *idx += 1;
    div()
        .my(px(4.0))
        .h(px(1.0))
        .w_full()
        .bg(c(p.border))
        .into_any_element()
}

fn workspaces_row(
    app: &AutarkApp,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let ws_index = app.active_workspace;
    let mut ws_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .px(px(10.0))
        .py(px(6.0))
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(c(p.muted))
                .child("ПРОСТРАНСТВА"),
        );
    for i in 0..app.workspaces.len().min(8) {
        let active = i == ws_index;
        let mut b = div()
            .id(("ws", i))
            .w(px(24.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(1.0))
            .text_size(px(11.0))
            .cursor_pointer()
            .child(format!("{}", i + 1))
            .on_click(cx.listener(move |app, _ev, _window, cx| app.switch_workspace(i, cx)));
        if active {
            b = b
                .bg(c(p.accent))
                .text_color(c(p.bg))
                .font_weight(FontWeight::BOLD);
        } else {
            b = b
                .bg(c(p.overlay))
                .border_1()
                .border_color(c(p.border))
                .text_color(c(p.fg));
        }
        ws_row = ws_row.child(b);
    }
    ws_row.into_any_element()
}

pub fn render_menu(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let vw = window.viewport_size().width.as_f32();
    let vh = window.viewport_size().height.as_f32();
    let landscape = vw > vh;
    let panel_w = if landscape {
        (vw - 24.0).clamp(300.0, 560.0)
    } else {
        (vw - 24.0).clamp(240.0, 380.0).min((vw - 16.0).max(200.0))
    };
    let two_columns = landscape;
    let (sa_top, sa_bottom, _sa_left, _sa_right) = crate::ui::safe_area(window);
    // The menu is a full-screen modal: it deliberately covers the on-screen
    // keyboard (dimmed by the backdrop), so it can use the whole viewport
    // height instead of being squeezed into the strip above the keyboard.
    // In landscape it switches to two columns so every section stays visible
    // without scrolling on a phone-height window.
    let menu_max_h = (vh - sa_top - sa_bottom - 24.0).max(220.0);
    let show_hints = !two_columns && panel_w >= 340.0;

    let ws_index = app.active_workspace;
    let tab_count = app.workspace().tabs.len();
    let pane_active = app.active_engine().is_some();
    let mut idx = 0usize;

    let mut actions: Vec<AnyElement> = Vec::new();
    push_menu_entry(
        &mut actions,
        &mut idx,
        MenuEntry {
            icon: ">_",
            label: "Новая вкладка".into(),
            hint: "оболочка",
            action: MenuAction::NewTab,
            accent: true,
        },
        &p,
        show_hints,
        cx,
    );
    push_menu_entry(
        &mut actions,
        &mut idx,
        MenuEntry {
            icon: "|",
            label: "Разделить вправо".into(),
            hint: "",
            action: MenuAction::SplitRow,
            accent: false,
        },
        &p,
        show_hints,
        cx,
    );
    push_menu_entry(
        &mut actions,
        &mut idx,
        MenuEntry {
            icon: "-",
            label: "Разделить вниз".into(),
            hint: "",
            action: MenuAction::SplitColumn,
            accent: false,
        },
        &p,
        show_hints,
        cx,
    );
    if tab_count > 1 {
        push_menu_entry(
            &mut actions,
            &mut idx,
            MenuEntry {
                icon: "x",
                label: "Закрыть вкладку".into(),
                hint: "",
                action: MenuAction::CloseTab,
                accent: false,
            },
            &p,
            show_hints,
            cx,
        );
    }
    if pane_active {
        push_menu_entry(
            &mut actions,
            &mut idx,
            MenuEntry {
                icon: "x",
                label: "Закрыть панель".into(),
                hint: "",
                action: MenuAction::ClosePane,
                accent: false,
            },
            &p,
            show_hints,
            cx,
        );
    }

    let mut tools: Vec<AnyElement> = Vec::new();
    for tool in [
        Tool::Files,
        Tool::Ssh,
        Tool::Packages,
        Tool::Settings,
        Tool::Themes,
    ] {
        let label = tool.label().to_string();
        let hint = match tool {
            Tool::Files => "локально · архивы · SAF · SFTP",
            Tool::Ssh => "профили · ключи · туннели",
            Tool::Packages => "установка · обновление",
            Tool::Settings => "настройки · окружение",
            Tool::Themes => "палитра интерфейса",
            Tool::Terminal => "",
        };
        push_menu_entry(
            &mut tools,
            &mut idx,
            MenuEntry {
                icon: tool.icon(),
                label,
                hint,
                action: MenuAction::Tool(tool),
                accent: false,
            },
            &p,
            show_hints,
            cx,
        );
    }

    let mut keyboard: Vec<AnyElement> = Vec::new();
    push_menu_entry(
        &mut keyboard,
        &mut idx,
        MenuEntry {
            icon: "kb",
            label: if app.keyboard.visible {
                "Скрыть клавиатуру".into()
            } else {
                "Показать клавиатуру".into()
            },
            hint: "",
            action: MenuAction::ToggleKeyboard,
            accent: false,
        },
        &p,
        show_hints,
        cx,
    );
    if app.config.keyboard.allow_system_keyboard {
        push_menu_entry(
            &mut keyboard,
            &mut idx,
            MenuEntry {
                icon: "ime",
                label: "Системная клавиатура".into(),
                hint: "",
                action: MenuAction::SystemKeyboard,
                accent: false,
            },
            &p,
            show_hints,
            cx,
        );
    }

    let header = div()
        .px(px(14.0))
        .pt(px(10.0))
        .pb(px(8.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(p.fg))
                        .child("Autark"),
                )
                .child(div().text_size(px(10.0)).text_color(c(p.muted)).child({
                    let tabs_word = match tab_count {
                        1 => "вкладка",
                        2..=4 => "вкладки",
                        _ => "вкладок",
                    };
                    format!(
                        "пространство {} · {} {} · {}",
                        ws_index + 1,
                        tab_count,
                        tabs_word,
                        app.theme.name
                    )
                })),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(c(p.muted))
                .child(format!("v{}", autark_core::VERSION)),
        );

    let mut body = div()
        .id("menu-scroll")
        .flex_1()
        .min_h_0()
        .p(px(6.0))
        .flex()
        .overflow_y_scroll();
    if two_columns {
        let divider_color = c(p.border);
        let _ = divider_color;
        let mut left: Vec<AnyElement> = Vec::new();
        left.extend(actions);
        left.push(menu_divider(&p, &mut idx));
        left.extend(keyboard);
        left.push(menu_divider(&p, &mut idx));
        left.push(workspaces_row(app, &p, cx));
        body = body
            .flex_row()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(left),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .pt(px(4.0))
                            .pb(px(3.0))
                            .text_size(px(9.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(p.muted))
                            .child("ИНСТРУМЕНТЫ"),
                    )
                    .children(tools),
            );
    } else {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(actions);
        rows.push(menu_divider(&p, &mut idx));
        rows.extend(tools);
        rows.push(menu_divider(&p, &mut idx));
        rows.extend(keyboard);
        rows.push(workspaces_row(app, &p, cx));
        body = body.flex_col().gap(px(1.0)).children(rows);
    }

    let panel = div()
        .w(px(panel_w))
        .max_h(px(menu_max_h))
        .flex()
        .flex_col()
        .bg(alpha(p.surface, 0.97))
        .border_1()
        .border_color(alpha(p.accent, 0.35))
        .rounded(px(3.0))
        .overflow_hidden()
        .child(header)
        .child(div().h(px(1.0)).w_full().bg(c(p.border)))
        .child(body)
        // Overlapping GPUI hitboxes all receive mouse events. Stop bubbling at
        // the menu surface so an item tap cannot activate hidden content below.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _ev: &MouseDownEvent, _window, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_, _ev: &MouseUpEvent, _window, cx| cx.stop_propagation()),
        );

    // Full-screen overlay: translucent backdrop behind, panel above. Taps on
    // the backdrop dismiss; taps on the panel are handled by its rows.
    let backdrop = div()
        .id("menu-backdrop")
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .bg(rgba(0x00000088))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _ev: &MouseDownEvent, _window, cx| {
                app.close_menu(cx);
                cx.stop_propagation();
            }),
        );
    div()
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .child(backdrop)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .pt(px(sa_top + 12.0))
                .pb(px(sa_bottom + 12.0))
                .child(panel),
        )
        .into_any_element()
}
