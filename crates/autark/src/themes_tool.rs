//! Themes tool: instant switching across the entire environment.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb, relative};

use crate::app::{AutarkApp, Tool, palette_for};
use crate::ui::{
    CONTROL_LINE_HEIGHT, alpha, c, empty_state, font, header_bar, header_title, icon_button, size,
    soft_button, space,
};

pub fn render_themes(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let vw = window.viewport_size().width.as_f32();
    let geist = app.config.general.font_family.clone();
    let current_slug = app.theme.slug.clone();

    let mut themes: Vec<autark_core::Theme> = app.themes.list().into_iter().cloned().collect();
    themes.sort_by(|a, b| {
        let a_active = a.slug == current_slug;
        let b_active = b.slug == current_slug;
        b_active.cmp(&a_active).then_with(|| a.name.cmp(&b.name))
    });

    let header = header_bar(&p)
        .child(
            icon_button("themes-back", &p, false)
                .child("←")
                .on_click(cx.listener(|app, _ev, _window, cx| app.open_tool(Tool::Terminal, cx))),
        )
        .child(header_title("Темы", &p))
        .child(div().flex_1())
        .child(
            soft_button("themes-refresh", &p, false)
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
        .child(crate::menu_view::menu_button("themes-menu", &p, cx));

    let grid_pad = space::S12;
    let gap = space::S12;
    let inner_w = (vw - grid_pad * 2.0).max(1.0);
    let two_columns = vw >= 680.0;
    let card_w = if two_columns {
        ((inner_w - gap) / 2.0).clamp(300.0, 560.0)
    } else {
        inner_w.min(560.0)
    };

    let grid = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_center()
        .gap(px(gap))
        .p(px(grid_pad))
        .children(themes.into_iter().map(|theme| {
            let active = theme.slug == current_slug;
            let slug = theme.slug.clone();
            let slug_label = slug.clone();
            let ui = &theme.ui;
            let t = &theme.terminal;
            let swatch_border = rgb(ui.border.to_u32());
            let swatch = |color: u32| {
                div()
                    .w(px(size::SWATCH))
                    .h(px(size::SWATCH))
                    .rounded(px(1.5))
                    .bg(rgb(color))
                    .border_1()
                    .border_color(swatch_border)
            };
            let swatches = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::S4))
                .child(swatch(t.background.to_u32()))
                .child(swatch(t.foreground.to_u32()))
                .child(swatch(t.red.to_u32()))
                .child(swatch(t.green.to_u32()))
                .child(swatch(t.yellow.to_u32()))
                .child(swatch(t.blue.to_u32()))
                .child(swatch(t.magenta.to_u32()))
                .child(swatch(t.cyan.to_u32()));

            let preview = div()
                .w_full()
                .h(px(34.0))
                .px(px(space::S10))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::S6))
                .rounded(px(size::RADIUS))
                .bg(rgb(t.background.to_u32()))
                .border_1()
                .border_color(alpha(t.bright_black.to_u32(), 0.55))
                .font_family(geist.clone())
                .text_size(px(font::LABEL))
                .line_height(relative(CONTROL_LINE_HEIGHT))
                .child(div().text_color(rgb(t.cyan.to_u32())).child("❯"))
                .child(div().text_color(rgb(t.foreground.to_u32())).child("ls"))
                .child(div().text_color(rgb(t.blue.to_u32())).child("src"))
                .child(div().text_color(rgb(t.green.to_u32())).child("main.rs"));

            div()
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
                .gap(px(space::S8))
                .p(px(space::S12))
                .rounded(px(size::RADIUS_PANEL))
                .bg(rgb(ui.surface.to_u32()))
                .border_1()
                .border_color(if active {
                    rgb(ui.accent.to_u32())
                } else {
                    rgb(ui.border.to_u32())
                })
                .cursor_pointer()
                .text_color(rgb(ui.foreground.to_u32()))
                .hover(|s| s.border_color(rgb(ui.accent.to_u32())))
                .active(|s| s.bg(rgb(ui.overlay.to_u32())))
                .on_click(cx.listener(move |app, _ev, _window, cx| {
                    app.set_theme(&slug, cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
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
                                .child(theme.name.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h(px(22.0))
                                .px(px(space::S6))
                                .flex()
                                .items_center()
                                .rounded(px(size::RADIUS))
                                .bg(rgb(ui.overlay.to_u32()))
                                .text_size(px(font::SECTION))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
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
                        .gap(px(space::S8))
                        .child(swatches)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(font::CAPTION))
                                .line_height(relative(CONTROL_LINE_HEIGHT))
                                .font_weight(if active {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::NORMAL
                                })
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
                .into_any_element()
        }));

    let content: AnyElement = if app.themes.is_empty() {
        empty_state(
            "Темы не найдены",
            "Добавьте TOML-файлы в ~/.config/autark/themes/",
            &p,
        )
        .into_any_element()
    } else {
        grid.flex_shrink_0().into_any_element()
    };

    let footer = div()
        .w_full()
        .h(px(size::FOOTER))
        .flex_shrink_0()
        .flex()
        .items_center()
        .px(px(space::S12))
        .border_t_1()
        .border_color(c(p.border))
        .bg(c(p.surface))
        .text_size(px(font::CAPTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(c(p.muted))
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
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
                .items_center()
                .child(content),
        )
        .child(footer)
        .into_any_element()
}
