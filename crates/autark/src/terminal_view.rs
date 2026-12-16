//! Fullscreen terminal rendering: tabs, split panes, GPU-drawn grid, cursor,
//! selection and scrollback gestures.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column as TermColumn, Line as TermLine, Point as TermPoint};
use alacritty_terminal::term::cell::{Cell, Flags};
use autark_core::{Color, TerminalPalette};
use gpui::{
    AnyElement, Bounds, Context, Font, FontStyle, FontWeight, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollDelta, ScrollEvent, SharedString, TextAlign,
    TextRun, Window, canvas, div, fill, point, prelude::*, px, relative, rgb, rgba, size,
};

use crate::app::{AutarkApp, PaneNode, SelectionDrag, SplitDir};
use crate::terminal::{TerminalEngine, cell_style};
use crate::ui::{
    CONTROL_LINE_HEIGHT, LINE_HEIGHT, Palette, accent_button, alpha, c, card, font, icon_button,
    size, space,
};

fn render_pane(
    app: &mut AutarkApp,
    pane_id: usize,
    is_active: bool,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let Some(engine) = app.panes.get(&pane_id).cloned() else {
        return div().flex_1().into_any_element();
    };
    let palette = app.theme.terminal.clone();
    let ui = Palette::from_theme(&app.theme);
    let font_family = app.config.general.font_family.clone();
    let font_size = app.config.general.font_size.clamp(8.0, 28.0);
    let padding = app.config.terminal.padding.max(0.0);
    let focused = is_active && app.tool == crate::app::Tool::Terminal;

    let engine_prepaint = engine.clone();
    let palette_paint = palette.clone();
    let family_paint = font_family.clone();
    let engine_paint = engine.clone();

    let canvas_el = canvas(
        move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut gpui::App| {
            let font = Font {
                family: SharedString::from(font_family.clone()),
                ..Default::default()
            };
            let fs = px(font_size);
            let text_color: gpui::Hsla = rgb(palette.foreground.to_u32()).into();
            // Resolve font id and measure a monospace cell.
            let font_id = window.text_system().resolve_font(&font);
            let sample_run = TextRun {
                len: 1,
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let sample = window.text_system().shape_line(
                "M".into(),
                fs,
                std::slice::from_ref(&sample_run),
                None,
            );
            let cell_w = sample.width().as_f32().max(1.0);
            let cell_h = (sample.ascent + sample.descent)
                .as_f32()
                .max(font_size * 1.1)
                .ceil();
            let inner_w = bounds.size.width.as_f32() - padding * 2.0;
            let inner_h = bounds.size.height.as_f32() - padding * 2.0;
            let cols = ((inner_w / cell_w).floor() as usize).max(2);
            let rows = ((inner_h / cell_h).floor() as usize).max(1);
            engine_prepaint.resize(cols, rows);
            {
                let mut inner = engine_prepaint.inner.borrow_mut();
                inner.cell_width = cell_w;
                inner.cell_height = cell_h;
                inner.origin_x = padding;
                inner.origin_y = padding;
                inner.pane_x = bounds.origin.x.as_f32();
                inner.pane_y = bounds.origin.y.as_f32();
            }
            let _ = font_id;
            (cell_w, cell_h)
        },
        move |bounds: Bounds<Pixels>,
              (cell_w, cell_h): (f32, f32),
              window: &mut Window,
              cx: &mut gpui::App| {
            let fs = px(font_size);
            let inner = engine_paint.inner.borrow();
            let rows = inner.rows;
            let cols = inner.cols;
            let ox = bounds.origin.x.as_f32() + padding;
            let oy = bounds.origin.y.as_f32() + padding;

            // Background is already painted by the wrapping div; fill explicitly
            // to cover any gap around the grid.
            window.paint_quad(fill(bounds, rgb(palette_paint.background.to_u32())));

            let content = inner.term.renderable_content();
            let display_offset = content.display_offset;
            let colors = content.colors;
            let selection = content.selection;
            let cursor_shape = content.cursor.shape;
            let cursor_pt = content.cursor.point;
            let cursor_viewport =
                alacritty_terminal::term::point_to_viewport(display_offset, cursor_pt);
            let grid = inner.term.grid();
            let palette = &palette_paint;

            let mut line_text = String::new();
            let mut runs: Vec<TextRun> = Vec::new();
            let mut run_start = 0usize;
            let mut run_key: Option<(Color, bool, bool)> = None;

            for row in 0..rows {
                let grid_line = TermLine(row as i32 - display_offset as i32);
                let mut styles: Vec<crate::terminal::TermCellInfo> = Vec::with_capacity(cols);
                for col in 0..cols {
                    let cell: &Cell = &grid[TermPoint::new(grid_line, TermColumn(col))];
                    let mut info = cell_style(cell, palette, colors);
                    let pt = TermPoint::new(grid_line, TermColumn(col));
                    if let Some(sel) = selection {
                        if sel.contains(pt) {
                            info.bg = palette.selection_background;
                            info.fg = palette.selection_foreground;
                        }
                    }
                    let is_cursor_cell =
                        focused && cursor_viewport == Some(TermPoint::new(row, TermColumn(col)));
                    if is_cursor_cell
                        && matches!(
                            cursor_shape,
                            alacritty_terminal::vte::ansi::CursorShape::Block
                        )
                    {
                        info.bg = palette.cursor;
                        info.fg = palette.background;
                    }
                    styles.push(info);
                }

                // Background runs.
                let mut col = 0usize;
                while col < cols {
                    let bg = styles[col].bg;
                    let mut end = col + 1;
                    while end < cols && styles[end].bg == bg {
                        end += 1;
                    }
                    if bg != palette.background {
                        let x = ox + col as f32 * cell_w;
                        let y = oy + row as f32 * cell_h;
                        let w = (end - col) as f32 * cell_w;
                        window.paint_quad(fill(
                            Bounds {
                                origin: point(px(x), px(y)),
                                size: size(px(w), px(cell_h)),
                            },
                            rgb(bg.to_u32()),
                        ));
                    }
                    col = end;
                }

                // Underline runs.
                let mut col = 0usize;
                while col < cols {
                    if !styles[col].underline {
                        col += 1;
                        continue;
                    }
                    let fg = styles[col].fg;
                    let mut end = col + 1;
                    while end < cols && styles[end].underline && styles[end].fg == fg {
                        end += 1;
                    }
                    let x = ox + col as f32 * cell_w;
                    let w = (end - col) as f32 * cell_w;
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(px(x), px(oy + row as f32 * cell_h + cell_h - 1.5)),
                            size: size(px(w), px(1.0)),
                        },
                        rgb(fg.to_u32()),
                    ));
                    col = end;
                }

                // Strikeout runs.
                let mut col = 0usize;
                while col < cols {
                    if !styles[col].strikeout {
                        col += 1;
                        continue;
                    }
                    let fg = styles[col].fg;
                    let mut end = col + 1;
                    while end < cols && styles[end].strikeout && styles[end].fg == fg {
                        end += 1;
                    }
                    let x = ox + col as f32 * cell_w;
                    let w = (end - col) as f32 * cell_w;
                    window.paint_quad(fill(
                        Bounds {
                            origin: point(px(x), px(oy + row as f32 * cell_h + cell_h * 0.55)),
                            size: size(px(w), px(1.0)),
                        },
                        rgb(fg.to_u32()),
                    ));
                    col = end;
                }

                // Text line with styled runs.
                line_text.clear();
                runs.clear();
                run_start = 0;
                run_key = None;
                for col in 0..cols {
                    let cell: &Cell = &grid[TermPoint::new(grid_line, TermColumn(col))];
                    if cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        continue;
                    }
                    let info = &styles[col];
                    let drawn_char = if cell.c == '\0' { ' ' } else { cell.c };
                    let ch = if info.hidden { ' ' } else { drawn_char };
                    let key = (info.fg, info.bold, info.italic);
                    if run_key != Some(key) {
                        if let Some(prev) = run_key {
                            let mut font = Font {
                                family: SharedString::from(family_paint.clone()),
                                ..Default::default()
                            };
                            if prev.1 {
                                font.weight = FontWeight::BOLD;
                            }
                            if prev.2 {
                                font.style = FontStyle::Italic;
                            }
                            runs.push(TextRun {
                                len: line_text.len() - run_start,
                                font,
                                color: rgb(prev.0.to_u32()).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            });
                        }
                        run_start = line_text.len();
                        run_key = Some(key);
                    }
                    line_text.push(ch);
                    if let Some(extra) = cell.zerowidth() {
                        for z in extra {
                            line_text.push(*z);
                        }
                    }
                }
                if let Some(prev) = run_key {
                    let mut font = Font {
                        family: SharedString::from(family_paint.clone()),
                        ..Default::default()
                    };
                    if prev.1 {
                        font.weight = FontWeight::BOLD;
                    }
                    if prev.2 {
                        font.style = FontStyle::Italic;
                    }
                    runs.push(TextRun {
                        len: line_text.len() - run_start,
                        font,
                        color: rgb(prev.0.to_u32()).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                if !line_text.is_empty() && !runs.is_empty() {
                    let shaped = window.text_system().shape_line(
                        SharedString::from(line_text.clone()),
                        fs,
                        &runs,
                        None,
                    );
                    let origin = point(px(ox), px(oy + row as f32 * cell_h));
                    let _ = shaped.paint(origin, px(cell_h), TextAlign::Left, None, window, cx);
                }
            }

            // Non-block cursor shapes.
            if focused {
                if let Some(cp) = cursor_viewport {
                    let x = ox + cp.column.0 as f32 * cell_w;
                    let y = oy + cp.line as f32 * cell_h;
                    let cursor_color = rgb(palette.cursor.to_u32());
                    use alacritty_terminal::vte::ansi::CursorShape;
                    match cursor_shape {
                        CursorShape::Hidden | CursorShape::Block => {}
                        CursorShape::Underline => {
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x), px(y + cell_h - 2.0)),
                                    size: size(px(cell_w), px(2.0)),
                                },
                                cursor_color,
                            ));
                        }
                        CursorShape::Beam => {
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x), px(y)),
                                    size: size(px(2.0), px(cell_h)),
                                },
                                cursor_color,
                            ));
                        }
                        CursorShape::HollowBlock => {
                            let border = 1.5;
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x), px(y)),
                                    size: size(px(cell_w), px(border)),
                                },
                                cursor_color,
                            ));
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x), px(y + cell_h - border)),
                                    size: size(px(cell_w), px(border)),
                                },
                                cursor_color,
                            ));
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x), px(y)),
                                    size: size(px(border), px(cell_h)),
                                },
                                cursor_color,
                            ));
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(x + cell_w - border), px(y)),
                                    size: size(px(border), px(cell_h)),
                                },
                                cursor_color,
                            ));
                        }
                    }
                }
            }
        },
    );

    let mut pane = div()
        .flex_1()
        .h_full()
        .min_w_0()
        .relative()
        .overflow_hidden()
        .bg(rgb(palette.background.to_u32()))
        .child(canvas_el.size_full())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, _window, cx| {
                app.pane_mouse_down(pane_id, ev, cx);
            }),
        )
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _window, cx| {
            app.pane_mouse_move(pane_id, ev, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseUpEvent, _window, cx| {
                app.pane_mouse_up(pane_id, ev, cx);
            }),
        )
        .on_scroll(cx.listener(move |app, ev: &ScrollEvent, _window, cx| {
            app.pane_scroll(pane_id, ev, cx);
        }));

    if let Some(exit) = engine.exit_status() {
        pane = pane.child(
            div()
                .absolute()
                .left(px(8.0))
                .bottom(px(6.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(1.0))
                .bg(alpha(ui.surface, 0.9))
                .text_size(px(10.5))
                .text_color(c(ui.muted))
                .child(format!("[процесс {}]", exit.describe())),
        );
    }
    if !is_active {
        // Keep inactive panes visually quiet with a subtle inset border.
        pane = pane.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .border_1()
                .border_color(alpha(ui.border, 0.5)),
        );
    }
    pane.into_any_element()
}

fn render_node(
    app: &mut AutarkApp,
    node: &PaneNode,
    active_pane: usize,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    match node {
        PaneNode::Leaf(id) => render_pane(app, *id, *id == active_pane, window, cx),
        PaneNode::Split { dir, children } => {
            let p = Palette::from_theme(&app.theme);
            let mut container = div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .gap(px(1.0))
                .bg(c(p.border));
            container = match dir {
                SplitDir::Row => container.flex_row(),
                SplitDir::Column => container.flex_col(),
            };
            for child in children {
                container = container.child(render_node(app, child, active_pane, window, cx));
            }
            container.into_any_element()
        }
    }
}

pub fn render_terminal(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = Palette::from_theme(&app.theme);

    if let Some(err) = app.boot_error.clone() {
        let has_panes = !app.panes.is_empty();
        if !has_panes {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(space::S12))
                .p(px(space::S24))
                .bg(c(p.bg))
                .text_color(c(p.fg))
                .child(
                    div()
                        .text_size(px(20.0))
                        .line_height(relative(1.2))
                        .font_weight(FontWeight::BOLD)
                        .child("Autark"),
                )
                .child(
                    div()
                        .text_size(px(font::BODY))
                        .line_height(relative(LINE_HEIGHT))
                        .text_color(c(p.red))
                        .child("Не удалось запустить окружение"),
                )
                .child(
                    card(div(), &p)
                        .w_full()
                        .max_w(px(520.0))
                        .p(px(space::S12))
                        .text_size(px(font::LABEL))
                        .line_height(relative(LINE_HEIGHT))
                        .text_color(c(p.muted))
                        .child(err),
                )
                .child(
                    accent_button("terminal-retry", &p)
                        .min_w(px(200.0))
                        .child("Повторить запуск")
                        .on_click(cx.listener(|app, _ev, _window, cx| {
                            match app.spawn_shell_pane(cx) {
                                Ok(pane_id) => {
                                    app.boot_error = None;
                                    let next_tab_id = app.next_tab_id.max(1);
                                    app.next_tab_id = next_tab_id + 1;
                                    let ws = app.workspace_mut();
                                    if ws.tabs.is_empty() {
                                        ws.tabs.push(crate::app::TerminalTab {
                                            id: next_tab_id,
                                            root: PaneNode::Leaf(pane_id),
                                            active_pane: pane_id,
                                            title: "shell".into(),
                                        });
                                        ws.active_tab = 0;
                                    } else {
                                        let idx = ws.active_tab.min(ws.tabs.len() - 1);
                                        let tab = &mut ws.tabs[idx];
                                        tab.root = PaneNode::Leaf(pane_id);
                                        tab.active_pane = pane_id;
                                    }
                                    cx.notify();
                                }
                                Err(e) => app.show_toast(e, true, cx),
                            }
                        })),
                )
                .child(
                    div()
                        .text_size(px(font::CAPTION))
                        .line_height(relative(LINE_HEIGHT))
                        .text_color(c(p.muted))
                        .child(format!("префикс: {}", app.paths.prefix.display())),
                )
                .into_any_element();
        }
    }

    let ws = app.workspace();
    let Some(tab) = ws
        .tabs
        .get(ws.active_tab.min(ws.tabs.len().saturating_sub(1)))
        .cloned()
    else {
        return div().size_full().bg(c(p.bg)).into_any_element();
    };

    let mut root = div().size_full().flex().flex_col().bg(c(p.bg));

    {
        let mut strip = div()
            .w_full()
            .h(px(size::TAB_STRIP))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(space::S4))
            .px(px(space::S6))
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border));
        let active_tab_idx = ws.active_tab.min(ws.tabs.len() - 1);
        for (idx, t) in ws.tabs.iter().enumerate() {
            let active = idx == active_tab_idx;
            let title = if t.title.chars().count() > 18 {
                let short: String = t.title.chars().take(17).collect();
                format!("{short}…")
            } else {
                t.title.clone()
            };
            let mut tab_el = div()
                .id(("tab", t.id))
                .h(px(size::TAB))
                .min_w(px(56.0))
                .max_w(px(180.0))
                .px(px(space::S12))
                .flex_shrink_1()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(size::RADIUS))
                .border_1()
                .cursor_pointer()
                .text_size(px(font::LABEL))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
                .on_click(cx.listener(move |app, _ev, _window, cx| app.switch_tab(idx, cx)));
            if active {
                tab_el = tab_el
                    .bg(alpha(p.selection, 0.9))
                    .border_color(alpha(p.accent, 0.6))
                    .text_color(c(p.fg))
                    .font_weight(FontWeight::BOLD)
                    .hover(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
                    .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)));
            } else {
                tab_el = tab_el
                    .bg(rgba(0x00000000))
                    .border_color(rgba(0x00000000))
                    .text_color(c(p.muted))
                    .hover(|s| {
                        s.bg(c(p.overlay))
                            .border_color(alpha(p.accent, 0.35))
                            .text_color(c(p.fg))
                    })
                    .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)));
            }
            strip = strip.child(tab_el);
        }
        strip = strip.child(
            icon_button("tab-new", &p, false)
                .text_color(c(p.accent))
                .text_size(px(font::HERO))
                .child("+")
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    let _ = app.new_tab(cx);
                })),
        );
        strip = strip.child(div().flex_1());
        strip = strip.child(
            icon_button("tab-keyboard", &p, app.keyboard.visible)
                .text_size(px(font::CARD_TITLE))
                .child("⌨")
                .on_click(cx.listener(|app, _ev, _window, cx| app.toggle_keyboard(cx))),
        );
        strip = strip.child(
            icon_button("tab-close", &p, false)
                .text_color(c(p.muted))
                .text_size(px(font::HERO))
                .child("×")
                .on_click(cx.listener(|app, _ev, _window, cx| app.close_active_tab(cx))),
        );
        strip = strip.child(crate::menu_view::menu_button("terminal-menu", &p, cx));
        root = root.child(strip);
    }

    let active_pane = tab.active_pane;
    root = root.child(render_node(app, &tab.root, active_pane, window, cx));
    root.into_any_element()
}

impl AutarkApp {
    pub fn pane_mouse_down(&mut self, pane_id: usize, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.activate_pane(pane_id, cx);
        self.menu_open = false;
        let Some(engine) = self.panes.get(&pane_id).cloned() else {
            return;
        };
        let x = ev.position.x.as_f32();
        let y = ev.position.y.as_f32();
        if let Some((row, col)) = engine.hit_test(x, y) {
            engine.selection_start(row, col);
            self.selection_drag = Some(SelectionDrag {
                pane_id,
                start_row: row,
                start_col: col,
                active: true,
            });
        }
        cx.notify();
    }

    pub fn pane_mouse_move(&mut self, pane_id: usize, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.selection_drag.as_mut() else {
            return;
        };
        if !drag.active || drag.pane_id != pane_id {
            return;
        }
        let Some(engine) = self.panes.get(&pane_id).cloned() else {
            return;
        };
        if let Some((row, col)) = engine.hit_test(ev.position.x.as_f32(), ev.position.y.as_f32()) {
            if (row, col) != (drag.start_row, drag.start_col) {
                engine.selection_update(row, col);
                cx.notify();
            }
        }
    }

    pub fn pane_mouse_up(&mut self, pane_id: usize, _ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.selection_drag.take() else {
            return;
        };
        if drag.pane_id != pane_id {
            return;
        }
        if let Some(engine) = self.panes.get(&pane_id).cloned() {
            if drag.start_row == drag.start_col {
                // keep tiny selections harmless
                let _ = drag.start_row;
            }
            if self.config.terminal.copy_on_select {
                engine.copy_selection();
            }
        }
        cx.notify();
    }

    pub fn pane_scroll(&mut self, pane_id: usize, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(engine) = self.panes.get(&pane_id).cloned() else {
            return;
        };
        let cell_h = engine.inner.borrow().cell_height.max(1.0);
        let delta_lines = match ev.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => p.y.as_f32() / cell_h,
        };
        if delta_lines != 0.0 {
            engine.scroll_lines(delta_lines.round() as i32);
            cx.notify();
        }
    }
}
