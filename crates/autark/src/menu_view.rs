//! Unified Autark menu and its compact header button.

use gpui::{
    AnimationExt, AnyElement, Context, ElementId, FontWeight, MouseButton, MouseDownEvent,
    MouseUpEvent, Window, div, prelude::*, px, relative, rgba,
};

use crate::app::{AutarkApp, Tool, palette_for};
use crate::motion;
use crate::ui::{
    CONTROL_LINE_HEIGHT, Palette, alpha, c, font, icon_button, size, space,
};

/// 40×40 header icon button that opens the unified Autark menu.
pub fn menu_button<I: Into<ElementId>>(
    id: I,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    icon_button(id, p, false)
        .text_size(px(font::HERO))
        .line_height(relative(1.0))
        .child("☰")
        .on_click(cx.listener(|app, _ev, _window, cx| app.toggle_menu(cx)))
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
    ToggleKeyboard,
    SystemKeyboard,
}

fn menu_row(
    entry: MenuEntry,
    index: usize,
    p: &Palette,
    show_hint: bool,
    row_h: f32,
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
        .flex_shrink_0()
        .h(px(row_h))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S10))
        .px(px(space::S10))
        .rounded(px(size::RADIUS))
        .border_1()
        .border_color(rgba(0x00000000))
        .cursor_pointer()
        .text_color(c(fg))
        .hover(|s| s.bg(c(p.selection)).border_color(alpha(p.accent, 0.35)))
        .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
        .child(
            div()
                .w(px(26.0))
                .flex_shrink_0()
                .text_size(px(font::SECTION))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(if accent { c(p.accent) } else { c(p.muted) })
                .child(icon),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(font::BODY))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .child(label),
        )
        .when(show_hint, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(font::SECTION))
                    .line_height(relative(CONTROL_LINE_HEIGHT))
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
            MenuAction::ToggleKeyboard => {
                self.menu_open = false;
                self.toggle_keyboard(cx);
            }
            MenuAction::SystemKeyboard => {
                self.menu_open = false;
                self.show_system_keyboard(cx);
            }
        }
    }
}

fn push_menu_entry(
    rows: &mut Vec<AnyElement>,
    idx: &mut usize,
    entry: MenuEntry,
    p: &Palette,
    show_hints: bool,
    row_h: f32,
    cx: &mut Context<AutarkApp>,
) {
    rows.push(menu_row(entry, *idx, p, show_hints, row_h, cx));
    *idx += 1;
}

fn menu_divider(p: &Palette, idx: &mut usize, margin: f32) -> AnyElement {
    *idx += 1;
    div()
        .flex_shrink_0()
        .my(px(margin))
        .h(px(1.0))
        .w_full()
        .bg(c(p.border))
        .into_any_element()
}

fn menu_section_label(text: &'static str, p: &Palette, height: f32) -> AnyElement {
    div()
        .h(px(height))
        .flex_shrink_0()
        .px(px(space::S10))
        .flex()
        .items_center()
        .text_size(px(font::SECTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .font_weight(FontWeight::BOLD)
        .text_color(c(p.muted))
        .child(text)
        .into_any_element()
}

fn workspaces_row(
    app: &AutarkApp,
    p: &Palette,
    button_size: f32,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let ws_index = app.active_workspace;
    let mut ws_row = div()
        .w_full()
        .flex_shrink_0()
        .min_h(px(button_size + space::S4))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(space::S6))
        .px(px(space::S10))
        .py(px(space::S2))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(font::SECTION))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(c(p.muted))
                .child("ПРОСТРАНСТВА"),
        );
    for i in 0..app.workspaces.len().min(8) {
        let active = i == ws_index;
        let mut b = div()
            .id(("ws", i))
            .w(px(button_size))
            .h(px(button_size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(size::RADIUS))
            .border_1()
            .text_size(px(font::LABEL))
            .line_height(relative(CONTROL_LINE_HEIGHT))
            .cursor_pointer()
            .child(format!("{}", i + 1))
            .on_click(cx.listener(move |app, _ev, _window, cx| app.switch_workspace(i, cx)));
        if active {
            b = b
                .bg(c(p.accent))
                .border_color(c(p.accent))
                .text_color(c(p.bg))
                .font_weight(FontWeight::BOLD)
                .hover(|s| s.opacity(0.92))
                .active(|s| s.opacity(0.8));
        } else {
            b = b
                .bg(c(p.overlay))
                .border_color(c(p.border))
                .text_color(c(p.fg))
                .hover(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
                .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)));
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
        (vw - space::S24).clamp(320.0, 600.0)
    } else {
        (vw - space::S24).clamp(240.0, 392.0).min((vw - space::S16).max(200.0))
    };
    let two_columns = landscape;
    let dense = landscape && vh < 400.0;
    let row_h = if dense { 36.0 } else { size::MENU_ROW };
    let ws_button = if dense { 32.0 } else { size::WORKSPACE_BUTTON };
    let col_gap = if dense { 1.0 } else { space::S2 };
    let divider_margin = if dense { space::S2 } else { space::S4 };
    let body_pad = if dense { space::S4 } else { space::S8 };
    let (sa_top, sa_bottom, _sa_left, _sa_right) = crate::ui::safe_area(window);
    let menu_max_h = (vh - sa_top - sa_bottom - space::S16).max(220.0);
    let show_hints = !two_columns && panel_w >= 360.0;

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
        row_h,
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
        row_h,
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
        row_h,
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
            row_h,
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
            row_h,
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
            row_h,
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
        row_h,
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
            row_h,
            cx,
        );
    }

    let header = div()
        .px(px(space::S16))
        .pt(px(if dense { space::S8 } else { space::S12 }))
        .pb(px(if dense { space::S8 } else { space::S10 }))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(space::S12))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S2))
                .child(
                    div()
                        .text_size(px(if dense { font::TITLE } else { font::HERO }))
                        .line_height(relative(1.2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(p.fg))
                        .child("Autark"),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(font::CAPTION))
                        .line_height(relative(CONTROL_LINE_HEIGHT))
                        .text_color(c(p.muted))
                        .child({
                            let tabs_word = match tab_count {
                                1 => "вкладка",
                                2..=4 => "вкладки",
                                _ => "вкладок",
                            };
                            if panel_w < 340.0 {
                                format!("пространство {} · {} {}", ws_index + 1, tab_count, tabs_word)
                            } else {
                                format!(
                                    "пространство {} · {} {} · {}",
                                    ws_index + 1,
                                    tab_count,
                                    tabs_word,
                                    app.theme.name
                                )
                            }
                        }),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(font::CAPTION))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .text_color(c(p.muted))
                .child(format!("v{}", autark_core::VERSION)),
        );

    let mut body = div()
        .id("menu-scroll")
        .flex_1()
        .min_h_0()
        .p(px(body_pad))
        .flex()
        .overflow_y_scroll();

    if two_columns {
        let mut left: Vec<AnyElement> = Vec::new();
        left.extend(actions);
        left.push(menu_divider(&p, &mut idx, divider_margin));
        left.extend(keyboard);
        let mut right: Vec<AnyElement> = Vec::new();
        right.push(menu_section_label("ИНСТРУМЕНТЫ", &p, if dense { 18.0 } else { 24.0 }));
        right.extend(tools);
        right.push(menu_divider(&p, &mut idx, divider_margin));
        right.push(workspaces_row(app, &p, ws_button, cx));
        body = body
            .flex_row()
            .gap(px(space::S12))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(col_gap))
                    .children(left),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(col_gap))
                    .children(right),
            );
    } else {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(actions);
        rows.push(menu_divider(&p, &mut idx, divider_margin));
        rows.extend(tools);
        rows.push(menu_divider(&p, &mut idx, divider_margin));
        rows.extend(keyboard);
        rows.push(workspaces_row(app, &p, ws_button, cx));
        body = body.flex_col().gap(px(col_gap)).children(rows);
    }

    let closing = app.menu_closing;
    let close_token = app.menu_close_token;
    let panel = div()
        .w(px(panel_w))
        .max_h(px(menu_max_h))
        .flex()
        .flex_col()
        .bg(alpha(p.surface, 0.98))
        .border_1()
        .border_color(alpha(p.accent, 0.4))
        .rounded(px(size::RADIUS_PANEL))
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

    let panel: AnyElement = if closing {
        panel
            .with_animation(
                format!("menu-panel-exit-{close_token}"),
                motion::exit(motion::MENU_EXIT),
                |el, t| {
                    el.opacity(1.0 - t)
                        .relative()
                        .top(px(t * motion::LIFT))
                },
            )
            .into_any_element()
    } else {
        panel
            .with_animation(
                "menu-panel-enter",
                motion::enter(motion::MENU_PANEL),
                |el, t| {
                    el.opacity(t)
                        .relative()
                        .top(px((1.0 - t) * motion::LIFT))
                },
            )
            .into_any_element()
    };

    // Full-screen overlay: translucent backdrop behind, panel above. Taps on
    // the backdrop dismiss; taps on the panel are handled by its rows.
    let backdrop = div()
        .id("menu-backdrop")
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .bg(rgba(0x000000a8))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _ev: &MouseDownEvent, _window, cx| {
                app.close_menu(cx);
                cx.stop_propagation();
            }),
        );
    let backdrop: AnyElement = if closing {
        backdrop
            .with_animation(
                format!("menu-backdrop-exit-{close_token}"),
                motion::exit(motion::MENU_EXIT),
                |el, t| el.opacity(1.0 - t),
            )
            .into_any_element()
    } else {
        backdrop
            .with_animation(
                "menu-backdrop-enter",
                motion::enter(motion::MENU_BACKDROP),
                |el, t| el.opacity(t),
            )
            .into_any_element()
    };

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
                .pt(px(sa_top + space::S8))
                .pb(px(sa_bottom + space::S8))
                .child(panel),
        )
        .into_any_element()
}
