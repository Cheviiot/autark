//! Root view, modal dialogs and toast notifications.

use gpui::{AnyElement, Context, FontWeight, MouseButton, Window, div, prelude::*, px, rgb};

use crate::app::{AutarkApp, Modal, Tool, palette_for};
use crate::files_tool::render_files;
use crate::keyboard_view::render_keyboard;
use crate::menu_view::render_menu;
use crate::packages_tool::render_packages;
use crate::settings_tool::render_settings;
use crate::ssh_tool::render_ssh;
use crate::terminal_view::render_terminal;
use crate::themes_tool::render_themes;
use crate::ui::{Palette, alpha, c, input_box};

fn render_modal(
    app: &mut AutarkApp,
    window: &mut Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = palette_for(app);
    let Some(modal) = app.modal.clone() else {
        return div().into_any_element();
    };
    let viewport = window.viewport_size();
    let panel_w = (viewport.width.as_f32() - 32.0).clamp(200.0, 360.0);
    let panel_max_h = (viewport.height.as_f32() - 48.0).max(160.0);
    let (title, body, error, confirm_label, is_prompt) = match &modal {
        Modal::Prompt(m) => {
            let text = app
                .input
                .as_ref()
                .filter(|i| i.target == crate::app::InputTarget::ModalPrompt)
                .map(|i| i.field.text.clone())
                .unwrap_or_default();
            let focused = app.input.is_some();
            (
                m.title.clone(),
                input_box(&text, "введите здесь…", focused, &p, false, true).into_any_element(),
                m.error.clone(),
                "ОК".to_string(),
                true,
            )
        }
        Modal::Confirm(m) => (
            m.title.clone(),
            div()
                .text_size(px(12.0))
                .text_color(c(p.fg))
                .child(m.message.clone())
                .into_any_element(),
            None,
            m.confirm_label.clone(),
            false,
        ),
    };
    let hint = match &modal {
        Modal::Prompt(m) => m.hint.clone(),
        Modal::Confirm(_) => String::new(),
    };

    let mut panel = div()
        .w(px(panel_w))
        .max_h(px(panel_max_h))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .bg(c(p.surface))
        .border_1()
        .border_color(alpha(p.accent, 0.45))
        .rounded(px(3.0))
        .text_color(c(p.fg))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _ev, _window, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_, _ev, _window, cx| cx.stop_propagation()),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .child(title),
        );
    if !hint.is_empty() {
        panel = panel.child(div().text_size(px(10.5)).text_color(c(p.muted)).child(hint));
    }
    panel = panel.child(body);
    if let Some(err) = error {
        panel = panel.child(div().text_size(px(11.0)).text_color(c(p.red)).child(err));
    }
    let actions = div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(6.0))
        .child(
            crate::ui::soft_button(div(), &p, false)
                .child("отмена")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _ev, _window, cx| app.close_modal(cx)),
                ),
        )
        .child(
            crate::ui::accent_button(div(), &p)
                .child(confirm_label)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |app, _ev, _window, cx| {
                        if is_prompt {
                            app.submit_prompt_public(cx);
                        } else {
                            app.confirm_modal(cx);
                        }
                    }),
                ),
        );
    panel = panel.child(actions);

    let backdrop = div()
        .id("modal-backdrop")
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .bg(gpui::rgba(0x00000099))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _ev, _window, cx| app.close_modal(cx)),
        );
    div()
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(backdrop)
        .child(panel)
        .into_any_element()
}

fn render_toast(
    toast: &crate::app::Toast,
    p: &Palette,
    keyboard_visible: bool,
    keyboard_height: f32,
    safe_bottom: f32,
    viewport_width: f32,
) -> AnyElement {
    let border = if toast.is_error { p.red } else { p.accent };
    let bottom = if keyboard_visible {
        keyboard_height + 12.0 + safe_bottom
    } else {
        16.0 + safe_bottom
    };
    let max_w = (viewport_width - 24.0).clamp(160.0, 520.0);
    div()
        .absolute()
        .left(px(12.0))
        .right(px(12.0))
        .bottom(px(bottom))
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(max_w))
                .min_w_0()
                .overflow_hidden()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(2.0))
                .bg(alpha(p.surface, 0.96))
                .border_1()
                .border_color(c(border))
                .text_size(px(11.5))
                .text_color(if toast.is_error { c(p.red) } else { c(p.fg) })
                .child(toast.message.clone()),
        )
        .into_any_element()
}

impl gpui::Render for AutarkApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette_for(self);
        let family = gpui::SharedString::from(self.config.general.font_family.clone());
        let vp = window.viewport_size();
        let landscape = vp.width.as_f32() > vp.height.as_f32();
        let kb_cfg_height = self.config.keyboard.height_for(landscape);

        let content: AnyElement = match self.tool {
            Tool::Terminal => render_terminal(self, window, cx),
            Tool::Files => render_files(self, window, cx),
            Tool::Ssh => render_ssh(self, window, cx),
            Tool::Packages => render_packages(self, window, cx),
            Tool::Settings => render_settings(self, window, cx),
            Tool::Themes => render_themes(self, window, cx),
        };

        let keyboard_visible = self.keyboard.visible
            && self.config.keyboard.enabled
            && (self.tool == Tool::Terminal || self.input.is_some());

        let mut stack = div()
            .size_full()
            .relative()
            .bg(c(p.bg))
            .text_color(c(p.fg))
            .font_family(family)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|app, ev, window, cx| app.on_key_down(ev, window, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _ev, _window, cx| {
                    if app.keyboard.pressed.is_some() || app.keyboard.repeat.is_some() {
                        app.keyboard.release_pressed_state();
                        cx.notify();
                    }
                }),
            );
        let (sa_top, sa_bottom, sa_left, sa_right) = crate::ui::safe_area(window);
        let mut column = div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(sa_top))
            .pb(px(sa_bottom))
            .pl(px(sa_left))
            .pr(px(sa_right))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .child(content),
            );
        if keyboard_visible {
            column = column.child(render_keyboard(self, window, cx));
        }
        stack = stack.child(column);
        if self.menu_open {
            stack = stack.child(render_menu(self, window, cx));
        }
        if self.modal.is_some() {
            stack = stack.child(render_modal(self, window, cx));
        }
        if let Some(toast) = self.toast.clone() {
            stack = stack.child(render_toast(
                &toast,
                &p,
                keyboard_visible,
                kb_cfg_height,
                sa_bottom,
                vp.width.as_f32(),
            ));
        }
        stack
    }
}
