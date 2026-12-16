//! Shared visual language for Autark: an independent, compact, monospace
//! design system inspired by Omarchy (no Material Design / Material You).

use std::cell::RefCell;
use std::rc::Rc;

use autark_core::{Color, Theme};
use gpui::{
    ClickEvent, Div, FontWeight, MouseButton, MouseClickEvent, MouseDownEvent, Rgba,
    SharedString, Window, div, prelude::*, px, rgb, rgba,
};

/// Maximum pointer travel (in logical pixels) still treated as a tap.
pub const TAP_SLOP: f32 = 12.0;

/// Attach a release-based click to a plain Div.
///
/// GPUI's stateful `on_click` requires an element id to keep per-element state.
/// Autark's compact controls are intentionally stateless, so this attaches the
/// same tap semantics directly: record the press, and fire on release only when
/// the pointer is still over the element and has not travelled far enough to
/// count as a drag. Touch pans never synthesize a release tap, so scrolling a
/// list does not accidentally activate rows.
pub trait ClickOnRelease {
    fn on_click(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Self;
}

impl ClickOnRelease for Div {
    fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        let pending: Rc<RefCell<Option<MouseDownEvent>>> = Rc::new(RefCell::new(None));
        let listener: Rc<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)> = Rc::new(listener);

        let down_pending = pending.clone();
        self = self.on_mouse_down(MouseButton::Left, move |ev, _window, _cx| {
            *down_pending.borrow_mut() = Some(ev.clone());
        });

        let up_pending = pending;
        self = self.on_mouse_up(MouseButton::Left, move |ev, window, cx| {
            let Some(down) = up_pending.borrow_mut().take() else {
                return;
            };
            let dx = ev.position.x.as_f32() - down.position.x.as_f32();
            let dy = ev.position.y.as_f32() - down.position.y.as_f32();
            if dx * dx + dy * dy > TAP_SLOP * TAP_SLOP {
                return;
            }
            let click = ClickEvent::Mouse(MouseClickEvent {
                down,
                up: ev.clone(),
            });
            listener(&click, window, cx);
        });
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: u32,
    pub surface: u32,
    pub overlay: u32,
    pub border: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub selection: u32,
    pub red: u32,
    pub orange: u32,
    pub yellow: u32,
    pub green: u32,
    pub cyan: u32,
    pub blue: u32,
    pub magenta: u32,
}

impl Palette {
    pub fn from_theme(theme: &Theme) -> Self {
        let ui = &theme.ui;
        Self {
            bg: ui.background.to_u32(),
            surface: ui.surface.to_u32(),
            overlay: ui.overlay.to_u32(),
            border: ui.border.to_u32(),
            fg: ui.foreground.to_u32(),
            muted: ui.muted.to_u32(),
            accent: ui.accent.to_u32(),
            selection: ui.selection.to_u32(),
            red: ui.red.to_u32(),
            orange: ui.orange.to_u32(),
            yellow: ui.yellow.to_u32(),
            green: ui.green.to_u32(),
            cyan: ui.cyan.to_u32(),
            blue: ui.blue.to_u32(),
            magenta: ui.magenta.to_u32(),
        }
    }
}

pub fn c(v: u32) -> Rgba {
    rgb(v)
}

pub fn alpha(v: u32, a: f32) -> Rgba {
    let a = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba(((v & 0x00ff_ffff) << 8) | a)
}

pub fn color_rgba(color: Color) -> Rgba {
    rgb(color.to_u32())
}

pub fn color_alpha(color: Color, a: f32) -> Rgba {
    rgba(color.with_alpha(a))
}

/// Base surface style for tool panels and cards.

/// Logical-pixel safe-area insets (top, bottom, left, right) reported by the
/// platform: display cutout, status area and gesture/navigation bar.
pub fn safe_area(window: &Window) -> (f32, f32, f32, f32) {
    let sa = window.insets().safe_area;
    (
        sa.top.as_f32().max(0.0),
        sa.bottom.as_f32().max(0.0),
        sa.left.as_f32().max(0.0),
        sa.right.as_f32().max(0.0),
    )
}

pub fn panel(div: Div, p: &Palette) -> Div {
    div.bg(c(p.bg)).text_color(c(p.fg))
}

pub fn card(div: Div, p: &Palette) -> Div {
    div.bg(c(p.surface))
        .border_1()
        .border_color(c(p.border))
        .rounded(px(2.0))
}

pub fn soft_button(div: Div, p: &Palette, active: bool) -> Div {
    let base = div
        .px(px(8.0))
        .py(px(8.0))
        .min_h(px(40.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.0))
        .border_1()
        .border_color(alpha(p.border, 0.0))
        .text_size(px(11.5))
        .cursor_pointer();
    if active {
        base.bg(c(p.accent))
            .border_color(c(p.accent))
            .text_color(c(p.bg))
    } else {
        base.bg(c(p.surface))
            .text_color(c(p.fg))
            .hover(|s| s.bg(c(p.overlay)).border_color(c(p.accent)))
    }
}

pub fn accent_button(div: Div, p: &Palette) -> Div {
    div.px(px(10.0))
        .py(px(5.0))
        .rounded(px(2.0))
        .bg(c(p.accent))
        .text_color(c(p.bg))
        .text_size(px(11.5))
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
}

pub fn danger_button(div: Div, p: &Palette) -> Div {
    div.px(px(10.0))
        .py(px(5.0))
        .rounded(px(2.0))
        .bg(c(p.red))
        .text_color(c(p.bg))
        .text_size(px(11.5))
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
}

pub fn section_label(text: impl Into<String>, p: &Palette) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::BOLD)
        .text_color(c(p.muted))
        .child(text.into())
}

pub fn divider(p: &Palette) -> Div {
    div().h(px(1.0)).w_full().bg(c(p.border))
}

/// Render a single-line text input box with a cursor marker at the end.
pub fn input_box(
    text: &str,
    placeholder: &str,
    focused: bool,
    p: &Palette,
    secure: bool,
    width_full: bool,
) -> Div {
    let shown = if secure {
        "•".repeat(text.chars().count())
    } else {
        text.to_string()
    };
    let display = if shown.is_empty() && !focused {
        placeholder.to_string()
    } else {
        shown
    };
    let mut body = div()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(2.0))
        .border_1()
        .border_color(if focused { c(p.accent) } else { c(p.border) })
        .bg(c(p.bg))
        .text_size(px(12.0))
        .text_color(if text.is_empty() && !focused {
            c(p.muted)
        } else {
            c(p.fg)
        })
        .overflow_hidden()
        .whitespace_nowrap();
    // Keep the caret visible in long single-line fields by trimming the start
    // while focused, and show a trailing ellipsis when unfocused.
    body = if focused {
        body.text_ellipsis_start()
    } else {
        body.text_ellipsis()
    };
    let body = body.child(format!("{display}{}", if focused { "▏" } else { "" }));
    if width_full { body.w_full() } else { body }
}

pub fn font_family(name: &str) -> SharedString {
    SharedString::from(name.to_string())
}
