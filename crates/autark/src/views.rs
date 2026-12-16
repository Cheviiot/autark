//! Root view, modal dialogs and toast notifications.

use gpui::{
    AnimationExt, AnyElement, Context, FontWeight, MouseButton, Window, div, prelude::*, px,
    relative,
};

use crate::app::{AutarkApp, ConfirmAction, Modal, Tool, palette_for};
use crate::motion;
use crate::files_tool::render_files;
use crate::keyboard_view::render_keyboard;
use crate::menu_view::render_menu;
use crate::packages_tool::render_packages;
use crate::settings_tool::render_settings;
use crate::ssh_tool::render_ssh;
use crate::terminal_view::render_terminal;
use crate::themes_tool::render_themes;
use crate::ui::{
    LINE_HEIGHT, Palette, accent_button, alpha, c, danger_button, font, input_box, size, soft_button,
    space,
};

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
    let landscape = viewport.width.as_f32() > viewport.height.as_f32();
    let prompt_keyboard = matches!(&modal, Modal::Prompt(_))
        && app.input.is_some()
        && app.keyboard.visible
        && app.config.keyboard.enabled;
    let kb_h = if prompt_keyboard {
        app.config.keyboard.height_for(landscape)
    } else {
        0.0
    };
    let avail_h = viewport.height.as_f32() - kb_h;
    let compact = avail_h < 250.0;
    let panel_w = (viewport.width.as_f32() - space::S24 * 2.0).clamp(240.0, 360.0);
    let panel_max_h = (avail_h - space::S24).max(110.0);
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
                .text_size(px(font::BODY))
                .line_height(relative(LINE_HEIGHT))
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
    let destructive = matches!(
        &modal,
        Modal::Confirm(m)
            if matches!(
                m.action,
                ConfirmAction::FilesDelete { .. }
                    | ConfirmAction::SshDeleteProfile(_)
                    | ConfirmAction::SshDeleteTunnel(_)
                    | ConfirmAction::SshDeleteKey(_)
                    | ConfirmAction::ResetConfig
                    | ConfirmAction::ResetState
                    | ConfirmAction::ForgetKnownHost(_)
            )
    );

    let mut panel = div()
        .id("modal-panel")
        .w(px(panel_w))
        .max_h(px(panel_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(if compact { space::S6 } else { space::S12 }))
        .p(px(if compact { space::S8 } else { space::S16 }))
        .bg(c(p.surface))
        .border_1()
        .border_color(alpha(p.accent, 0.5))
        .rounded(px(size::RADIUS_PANEL))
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
                .flex_shrink_0()
                .text_size(px(if compact {
                    font::CARD_TITLE
                } else {
                    font::DIALOG_TITLE
                }))
                .line_height(relative(1.2))
                .font_weight(FontWeight::BOLD)
                .child(title),
        );
    if !hint.is_empty() && !compact {
        panel = panel.child(
            div()
                .flex_shrink_0()
                .text_size(px(font::CAPTION))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.muted))
                .child(hint),
        );
    }
    panel = panel.child(body);
    if let Some(err) = error {
        panel = panel.child(
            div()
                .text_size(px(font::LABEL))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.red))
                .child(err),
        );
    }
    let cancel = soft_button("modal-cancel", &p, false)
        .min_w(px(88.0))
        .child("отмена")
        .on_click(cx.listener(|app, _ev, _window, cx| app.close_modal(cx)));
    let confirm = if destructive {
        danger_button("modal-confirm", &p)
            .min_w(px(88.0))
            .child(confirm_label)
            .on_click(cx.listener(move |app, _ev, _window, cx| {
                if is_prompt {
                    app.submit_prompt_public(cx);
                } else {
                    app.confirm_modal(cx);
                }
            }))
            .into_any_element()
    } else {
        accent_button("modal-confirm", &p)
            .min_w(px(88.0))
            .child(confirm_label)
            .on_click(cx.listener(move |app, _ev, _window, cx| {
                if is_prompt {
                    app.submit_prompt_public(cx);
                } else {
                    app.confirm_modal(cx);
                }
            }))
            .into_any_element()
    };
    let actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(space::S8))
        .child(cancel)
        .child(confirm);
    panel = panel.child(actions);

    let backdrop = div()
        .id("modal-backdrop")
        .absolute()
        .left_0()
        .top_0()
        .right_0()
        .bottom(px(kb_h))
        .bg(gpui::rgba(0x000000b8))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _ev, _window, cx| app.close_modal(cx)),
        )
        .with_animation(
            "modal-backdrop-enter",
            motion::enter(motion::MODAL_BACKDROP),
            |el, t| el.opacity(t),
        );
    let panel = panel.with_animation(
        "modal-panel-enter",
        motion::enter(motion::MODAL_PANEL),
        |el, t| {
            el.opacity(t)
                .relative()
                .top(px((1.0 - t) * motion::LIFT))
        },
    );
    // Keep the prompt dialog and its backdrop above the built-in keyboard so
    // the on-screen keys stay tappable on short landscape windows.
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
                .right_0()
                .bottom(px(kb_h))
                .p(px(space::S12))
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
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
        keyboard_height + space::S12 + safe_bottom
    } else {
        space::S16 + safe_bottom
    };
    let max_w = (viewport_width - space::S24).clamp(160.0, 520.0);
    let body = div()
        .absolute()
        .left(px(space::S12))
        .right(px(space::S12))
        .bottom(px(bottom))
        .flex()
        .justify_center()
        .child(
            div()
                .max_w(px(max_w))
                .min_w_0()
                .min_h(px(size::TOAST_MIN))
                .overflow_hidden()
                .flex()
                .items_center()
                .px(px(space::S12))
                .py(px(space::S8))
                .rounded(px(size::RADIUS_PANEL))
                .bg(alpha(p.surface, 0.98))
                .border_1()
                .border_color(alpha(border, 0.8))
                .text_size(px(font::LABEL))
                .line_height(relative(LINE_HEIGHT))
                .text_color(if toast.is_error { c(p.red) } else { c(p.fg) })
                .child(toast.message.clone()),
        );
    if toast.closing {
        body.with_animation(
            format!("toast-exit-{}", toast.token),
            motion::exit(motion::TOAST_EXIT),
            move |el, t| {
                el.opacity(1.0 - t)
                    .bottom(px(bottom + motion::LIFT * t))
            },
        )
        .into_any_element()
    } else {
        body.with_animation(
            format!("toast-enter-{}", toast.token),
            motion::enter(motion::TOAST_ENTER),
            move |el, t| {
                el.opacity(t)
                    .bottom(px(bottom - motion::LIFT * (1.0 - t)))
            },
        )
        .into_any_element()
    }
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
            .text_size(px(font::BODY))
            .line_height(relative(LINE_HEIGHT))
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
        let screen = div()
            .size_full()
            .relative()
            .child(content)
            .with_animation(
                format!("tool-screen-{}", self.tool.id()),
                motion::enter(motion::SCREEN),
                |el, t| {
                    el.opacity(t)
                        .relative()
                        .top(px((1.0 - t) * motion::LIFT * 0.8))
                },
            );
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
                    .child(screen),
            );
        if keyboard_visible {
            let keyboard = div()
                .w_full()
                .flex_shrink_0()
                .child(render_keyboard(self, window, cx))
                .with_animation(
                    "keyboard-enter",
                    motion::enter(motion::KEYBOARD),
                    |el, t| {
                        el.opacity(t)
                            .relative()
                            .top(px((1.0 - t) * motion::LIFT * 1.2))
                    },
                );
            column = column.child(keyboard);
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
