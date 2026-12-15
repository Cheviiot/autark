//! Floating Autark widget and the unified Omarchy-style menu.

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Window, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AutarkApp, Tool, palette_for};
use crate::ui::{ClickOnRelease as _, Palette, alpha, c};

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

pub fn render_widget(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let viewport = window.viewport_size();
    let vw = viewport.width.as_f32();
    let vh = viewport.height.as_f32();
    let size = 44.0f32;
    let margin = 10.0f32;
    let keyboard_h = if app.keyboard.visible {
        let landscape = vw > vh;
        app.config.keyboard.height_for(landscape)
    } else {
        0.0
    };
    let (sa_top, sa_bottom, sa_left, sa_right) = crate::ui::safe_area(window);
    let free_w = (vw - sa_left - sa_right - size - margin * 2.0).max(1.0);
    let free_h = (vh - sa_top - sa_bottom - keyboard_h - size - margin * 2.0).max(1.0);
    let x = sa_left + margin + app.ui_state.widget_x * free_w;
    let y = sa_top + margin + app.ui_state.widget_y * free_h;
    let active = app.menu_open;
    let accent = p.accent;
    let bg = if active { accent } else { p.surface };
    let fg = if active { p.bg } else { p.accent };

    let mut widget = div()
        .id("autark-widget")
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(size))
        .h(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(1.0))
        .bg(alpha(bg, 0.96))
        .border_1()
        .border_color(if active {
            c(accent)
        } else {
            alpha(accent, 0.65)
        })
        .text_color(c(fg))
        .text_size(px(19.0))
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .child("Λ")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                let wx = app.ui_state.widget_x;
                let wy = app.ui_state.widget_y;
                // Record grab offset relative to the widget origin in pixels so
                // dragging feels attached to the finger.
                let vp = window.viewport_size();
                let (st, sb, sl, sr) = crate::ui::safe_area(window);
                let free_w = (vp.width.as_f32() - sl - sr - size - margin * 2.0).max(1.0);
                let free_h = (vp.height.as_f32() - st - sb - margin * 2.0 - size).max(1.0);
                let px0 = sl + margin + wx * free_w;
                let py0 = st + margin + wy * free_h;
                app.widget_drag = Some(crate::app::WidgetDrag {
                    grab_dx: ev.position.x.as_f32() - px0,
                    grab_dy: ev.position.y.as_f32() - py0,
                    moved: false,
                });
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, window, cx| {
            let Some(drag) = app.widget_drag.clone() else {
                return;
            };
            if ev.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let vp = window.viewport_size();
            let vw = vp.width.as_f32();
            let vh = vp.height.as_f32();
            let (st, sb, sl, sr) = crate::ui::safe_area(window);
            let keyboard_h = if app.keyboard.visible {
                app.config.keyboard.height_for(vw > vh)
            } else {
                0.0
            };
            let free_w = (vw - sl - sr - size - margin * 2.0).max(1.0);
            let free_h = (vh - st - sb - keyboard_h - size - margin * 2.0).max(1.0);
            let nx =
                ((ev.position.x.as_f32() - drag.grab_dx - sl - margin) / free_w).clamp(0.0, 1.0);
            let ny =
                ((ev.position.y.as_f32() - drag.grab_dy - st - margin) / free_h).clamp(0.0, 1.0);
            if (nx - app.ui_state.widget_x).abs() > 0.005
                || (ny - app.ui_state.widget_y).abs() > 0.005
            {
                app.widget_drag = Some(crate::app::WidgetDrag {
                    moved: true,
                    ..drag
                });
            }
            app.ui_state.widget_x = nx;
            app.ui_state.widget_y = ny;
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, _ev: &MouseUpEvent, _window, cx| {
                let Some(drag) = app.widget_drag.take() else {
                    return;
                };
                if drag.moved {
                    let _ = app.ui_state.save(&app.paths);
                } else {
                    app.toggle_menu(cx);
                }
                cx.notify();
            }),
        );
    let _ = &mut widget;
    widget.into_any_element()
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
    app: &AutarkApp,
    p: &Palette,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let hint = entry.hint;
    let icon = entry.icon;
    let label = entry.label;
    let action = entry.action;
    let accent = entry.accent;
    let fg = if accent { p.accent } else { p.fg };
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
        .child(div().flex_1().text_size(px(12.5)).child(label))
        .child(div().text_size(px(10.0)).text_color(c(p.muted)).child(hint))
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

pub fn render_menu(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let vw = window.viewport_size().width.as_f32();
    let vh = window.viewport_size().height.as_f32();
    let landscape = vw > vh;
    let panel_w = (vw - 24.0).min(380.0).max(260.0);
    let (sa_top, sa_bottom, _sa_left, _sa_right) = crate::ui::safe_area(window);
    let keyboard_h = if app.keyboard.visible {
        app.config.keyboard.height_for(landscape)
    } else {
        0.0
    };
    let available_h = (vh - sa_top - sa_bottom - keyboard_h - 24.0).max(240.0);
    let menu_max_h = (available_h - 24.0).max(220.0);

    let mut rows: Vec<AnyElement> = Vec::new();
    let mut idx = 0usize;
    let mut push = |entry: MenuEntry, rows: &mut Vec<AnyElement>, idx: &mut usize| {
        rows.push(menu_row(entry, *idx, app, &p, cx));
        *idx += 1;
    };

    let ws_index = app.active_workspace;
    let tab_count = app.workspace().tabs.len();
    let pane_active = app.active_engine().is_some();

    push(
        MenuEntry {
            icon: ">_",
            label: "Новая вкладка".into(),
            hint: "оболочка",
            action: MenuAction::NewTab,
            accent: true,
        },
        &mut rows,
        &mut idx,
    );
    push(
        MenuEntry {
            icon: "|",
            label: "Разделить вправо".into(),
            hint: "",
            action: MenuAction::SplitRow,
            accent: false,
        },
        &mut rows,
        &mut idx,
    );
    push(
        MenuEntry {
            icon: "-",
            label: "Разделить вниз".into(),
            hint: "",
            action: MenuAction::SplitColumn,
            accent: false,
        },
        &mut rows,
        &mut idx,
    );
    if tab_count > 1 {
        push(
            MenuEntry {
                icon: "x",
                label: "Закрыть вкладку".into(),
                hint: "",
                action: MenuAction::CloseTab,
                accent: false,
            },
            &mut rows,
            &mut idx,
        );
    }
    if pane_active {
        push(
            MenuEntry {
                icon: "x",
                label: "Закрыть панель".into(),
                hint: "",
                action: MenuAction::ClosePane,
                accent: false,
            },
            &mut rows,
            &mut idx,
        );
    }

    rows.push(div().h(px(1.0)).w_full().bg(c(p.border)).into_any_element());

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
        push(
            MenuEntry {
                icon: tool.icon(),
                label,
                hint,
                action: MenuAction::Tool(tool),
                accent: false,
            },
            &mut rows,
            &mut idx,
        );
    }

    rows.push(div().h(px(1.0)).w_full().bg(c(p.border)).into_any_element());

    push(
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
        &mut rows,
        &mut idx,
    );
    if app.config.keyboard.allow_system_keyboard {
        push(
            MenuEntry {
                icon: "ime",
                label: "Системная клавиатура".into(),
                hint: "",
                action: MenuAction::SystemKeyboard,
                accent: false,
            },
            &mut rows,
            &mut idx,
        );
    }

    // Workspaces row.
    let mut ws_row = div()
        .flex()
        .flex_row()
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
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |app, _ev, _window, cx| app.switch_workspace(i, cx)),
            );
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
    rows.push(ws_row.into_any_element());

    let current_theme = app.theme.name.clone();
    let theme_entry = div()
        .id(("menu-theme", idx))
        .px(px(10.0))
        .pb(px(8.0))
        .pt(px(2.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(c(p.muted))
                .child("Тема"),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(c(p.accent))
                .child(current_theme),
        )
        .cursor_pointer()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Themes, cx)),
        );
    let _ = theme_entry;

    let header = div()
        .px(px(14.0))
        .pt(px(12.0))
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
        .child(
            div()
                .flex()
                .flex_col()
                .id("menu-scroll")
                .flex_1()
                .min_h_0()
                .p(px(6.0))
                .gap(px(1.0))
                .overflow_y_scroll()
                .children(rows),
        )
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

    // Full-screen overlay: translucent backdrop behind, panel above.  Taps on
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
                .pt(px(sa_top))
                .pb(px(sa_bottom + keyboard_h))
                .child(panel),
        )
        .into_any_element()
}
