//! Themes tool: instant switching across the whole environment.

use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px, rgb};

use crate::app::{AutarkApp, Tool, palette_for};
use crate::ui::{ClickOnRelease as _, Palette, alpha, c};

pub fn render_themes(
    app: &mut AutarkApp,
    window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let viewport_w = window.viewport_size().width.as_f32();
    let two_columns = viewport_w >= 680.0;
    let card_w = if two_columns {
        ((viewport_w - 24.0) / 2.0).min(560.0)
    } else {
        (viewport_w - 16.0).min(560.0)
    };
    let geist = app.config.general.font_family.clone();
    let current_slug = app.theme.slug.clone();

    let mut themes: Vec<autark_core::Theme> = app.themes.list().into_iter().cloned().collect();
    themes.sort_by(|a, b| {
        let a_active = a.slug == current_slug;
        let b_active = b.slug == current_slug;
        b_active.cmp(&a_active).then_with(|| a.name.cmp(&b.name))
    });

    let header = div()
        .w_full()
        .h(px(36.0))
        .flex_shrink_0()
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
                .child("← терминал")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::BOLD)
                .child("Темы"),
        )
        .child(div().flex_1())
        .child(
            crate::ui::soft_button(div(), &p, false)
                .child("обновить")
                .on_click(cx.listener(|app, _ev, _window, cx| {
                    let (registry, errors) =
                        autark_core::ThemeRegistry::load(&app.paths.themes_dir());
                    app.themes = registry;
                    let msg = if errors.is_empty() {
                        format!("доступно тем: {}", app.themes.len())
                    } else {
                        format!("не удалось прочитать файлов тем: {}", errors.len())
                    };
                    app.show_toast(msg, !errors.is_empty(), cx);
                    cx.notify();
                })),
        )
        .child(crate::menu_view::menu_button(&p, cx));

    let mut grid = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(8.0))
        .p(px(8.0))
        .children(themes.into_iter().map(|theme| {
            let active = theme.slug == current_slug;
            let slug = theme.slug.clone();
            let slug_label = slug.clone();
            let ui = &theme.ui;
            let t = &theme.terminal;
            let swatches = div()
                .flex()
                .flex_row()
                .gap(px(2.0))
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.background.to_u32()))
                        .border_1()
                        .border_color(rgb(t.bright_black.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.foreground.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.red.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.green.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.yellow.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.blue.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.magenta.to_u32())),
                )
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(2.0))
                        .bg(rgb(t.cyan.to_u32())),
                );

            let preview = div()
                .px(px(7.0))
                .py(px(5.0))
                .rounded(px(1.0))
                .bg(rgb(t.background.to_u32()))
                .text_size(px(10.5))
                .font_family(geist.clone())
                .flex()
                .flex_row()
                .gap(px(4.0))
                .child(div().text_color(rgb(t.cyan.to_u32())).child("❯"))
                .child(div().text_color(rgb(t.foreground.to_u32())).child("ls"))
                .child(div().text_color(rgb(t.blue.to_u32())).child("src"))
                .child(div().text_color(rgb(t.green.to_u32())).child("main.rs"));

            let mut card = div()
                .id((
                    "theme",
                    theme
                        .slug
                        .bytes()
                        .fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64)),
                ))
                .w(px(card_w))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(8.0))
                .rounded(px(2.0))
                .bg(rgb(ui.surface.to_u32()))
                .border_1()
                .border_color(if active {
                    rgb(ui.accent.to_u32())
                } else {
                    rgb(ui.border.to_u32())
                })
                .cursor_pointer()
                .text_color(rgb(ui.foreground.to_u32()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::BOLD)
                                .child(theme.name.clone()),
                        )
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(1.0))
                                .bg(rgb(ui.overlay.to_u32()))
                                .text_size(px(9.5))
                                .text_color(rgb(ui.muted.to_u32()))
                                .child(if theme.is_dark() {
                                    "тёмная"
                                } else {
                                    "светлая"
                                }),
                        ),
                )
                .child(preview)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(swatches)
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(if active {
                                    rgb(ui.accent.to_u32())
                                } else {
                                    rgb(ui.muted.to_u32())
                                })
                                .child(if active {
                                    "активна".to_string()
                                } else {
                                    slug_label
                                }),
                        ),
                )
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    app.set_theme(&slug, cx);
                }));
            card.into_any_element()
        }));

    if app.themes.len() == 0 {
        grid = grid.child(
            div()
                .p(px(12.0))
                .text_color(c(p.muted))
                .child("Темы не найдены."),
        );
    }

    let footer = div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(5.0))
        .border_t_1()
        .border_color(c(p.border))
        .bg(c(p.surface))
        .text_size(px(9.5))
        .text_color(c(p.muted))
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap().text_ellipsis()
                .child(format!(
                    "тем: {} · свои темы: ~/.config/autark/themes/",
                    app.themes.len()
                )),
        );

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(p.bg))
        .text_color(c(p.fg))
        .child(header)
        .child(
            div()
                .id("themes-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(grid.flex_shrink_0()),
        )
        .child(footer)
        .into_any_element()
}

#[allow(dead_code)]
fn _keep(_: Palette, _: MouseButton, _: fn(u32, f32) -> gpui::Rgba) {
    let _ = alpha(0, 0.0);
}
