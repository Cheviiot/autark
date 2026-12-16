//! Autark design system: tokens, typography, controls and layout primitives.
//!
//! The interface is a compact, square, monospace AMOLED system inspired by
//! Omarchy.  Every control is built from the metrics below so heights,
//! paddings, radii, borders and label sizes stay identical across tools.
//! Screens should compose these primitives instead of hard-coding new sizes.
//! The full specification lives in `docs/DESIGN_SYSTEM.md`.

use autark_core::{Color, Theme};
use gpui::{
    Div, ElementId, FontWeight, Rgba, SharedString, Stateful, Window, div, prelude::*, px,
    relative, rgb, rgba,
};

/// Spacing scale on a 2/4-pixel grid (logical pixels).
pub mod space {
    pub const S2: f32 = 2.0;
    pub const S4: f32 = 4.0;
    pub const S6: f32 = 6.0;
    pub const S8: f32 = 8.0;
    pub const S10: f32 = 10.0;
    pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0;
    pub const S20: f32 = 20.0;
    pub const S24: f32 = 24.0;
}

/// Shared component dimensions (logical pixels).
pub mod size {
    /// Persistent tool header: back/title/actions/menu.
    pub const HEADER: f32 = 48.0;
    /// Terminal tab strip.
    pub const TAB_STRIP: f32 = 48.0;
    /// Embedded terminal tab inside the strip.
    pub const TAB: f32 = 40.0;
    /// Default interactive control (button, tab, input, chip).
    pub const CONTROL: f32 = 40.0;
    /// Square icon/stepper button.
    pub const ICON_BUTTON: f32 = 40.0;
    /// Long settings/package/profile row.
    pub const ROW: f32 = 44.0;
    /// File list directory/file row.
    pub const FILE_ROW: f32 = 40.0;
    /// Unified menu row.
    pub const MENU_ROW: f32 = 40.0;
    /// Pane/chrome header inside a panel.
    pub const PANE_HEADER: f32 = 32.0;
    /// Bottom status strip (hint/footer).
    pub const FOOTER: f32 = 30.0;
    /// Text input height.
    pub const INPUT: f32 = 40.0;
    /// Workspace switcher button in the menu.
    pub const WORKSPACE_BUTTON: f32 = 36.0;
    /// Palette swatch in theme cards.
    pub const SWATCH: f32 = 16.0;
    /// Compact border radius for controls and rows.
    pub const RADIUS: f32 = 2.0;
    /// Elevated surface radius (dialogs, menu panel).
    pub const RADIUS_PANEL: f32 = 3.0;
    /// Hairline border width.
    pub const BORDER: f32 = 1.0;
    /// Horizontal page inset for tool content.
    pub const PAGE_PAD: f32 = 12.0;
    /// Horizontal inset for persistent headers.
    pub const HEADER_PAD: f32 = 12.0;
    /// Height of the keyboard toolbar row.
    pub const KEYBOARD_TOOLBAR: f32 = 36.0;
    /// Gap between keyboard keys.
    pub const KEY_GAP: f32 = 2.0;
    /// Padding around the keyboard grid.
    pub const KEY_PAD: f32 = 4.0;
    /// Minimum toast height.
    pub const TOAST_MIN: f32 = 38.0;
}

/// Typography scale (font size in logical pixels).  Line height is a shared
/// 1.35 multiplier, tightened to 1.2 for single-line controls.
pub mod font {
    pub const SECTION: f32 = 10.0;
    pub const CAPTION: f32 = 10.5;
    pub const LABEL: f32 = 11.5;
    pub const BODY: f32 = 12.5;
    pub const BUTTON: f32 = 11.5;
    pub const CARD_TITLE: f32 = 13.0;
    pub const TITLE: f32 = 14.0;
    pub const PAGE_TITLE: f32 = 14.5;
    pub const DIALOG_TITLE: f32 = 15.0;
    pub const HERO: f32 = 16.0;
}

/// Root line-height multiplier for readable multi-line text.
pub const LINE_HEIGHT: f32 = 1.35;
/// Tight line-height multiplier for single-line labels inside fixed controls.
pub const CONTROL_LINE_HEIGHT: f32 = 1.2;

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

pub fn color_alpha(color: Color, a: f32) -> Rgba {
    rgba(color.with_alpha(a))
}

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

/// Base application surface.
pub fn panel(div: Div, p: &Palette) -> Div {
    div.bg(c(p.bg)).text_color(c(p.fg))
}

/// Elevated surface for cards, dialogs and grouped content.
pub fn card(div: Div, p: &Palette) -> Div {
    div.bg(c(p.surface))
        .border_1()
        .border_color(c(p.border))
        .rounded(px(size::RADIUS))
}

/// Persistent tool header bar: 48 px, 12 px horizontal inset, bottom hairline.
pub fn header_bar(p: &Palette) -> Div {
    div()
        .w_full()
        .h(px(size::HEADER))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::S8))
        .px(px(size::HEADER_PAD))
        .bg(c(p.surface))
        .border_b_1()
        .border_color(c(p.border))
}

/// Page/tool title inside the header.
pub fn header_title(text: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(font::PAGE_TITLE))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .font_weight(FontWeight::BOLD)
        .text_color(c(p.fg))
        .child(text.into())
}

/// Muted caption under a header or section.
pub fn caption(text: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(font::CAPTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(c(p.muted))
        .child(text.into())
}

/// Uppercase section label used by settings and grouped lists.
pub fn section_label(text: impl Into<String>, p: &Palette) -> Div {
    div()
        .h(px(14.0))
        .flex()
        .items_center()
        .text_size(px(font::SECTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .font_weight(FontWeight::BOLD)
        .text_color(c(p.muted))
        .child(text.into())
}

pub fn divider(p: &Palette) -> Div {
    div().h(px(1.0)).w_full().bg(c(p.border))
}

fn control_base<I: Into<ElementId>>(
    id: I,
    height: f32,
    pad_x: f32,
    text_size: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(height))
        .px(px(pad_x))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(space::S6))
        .rounded(px(size::RADIUS))
        .border_1()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(text_size))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .cursor_pointer()
}

/// Secondary control (40 px) with accent selected state.
///
/// Inactive: `surface` fill, hairline border, body text.  Hover: `overlay`
/// fill + accent border.  Pressed: `selection` fill + accent border.  Active:
/// accent fill, background-coloured bold label.
pub fn soft_button<I: Into<ElementId>>(id: I, p: &Palette, active: bool) -> Stateful<Div> {
    let base = control_base(id, size::CONTROL, space::S10, font::BUTTON);
    if active {
        base.bg(c(p.accent))
            .border_color(c(p.accent))
            .text_color(c(p.bg))
            .font_weight(FontWeight::BOLD)
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.8))
    } else {
        base.bg(c(p.surface))
            .border_color(c(p.border))
            .text_color(c(p.fg))
            .hover(|s| s.bg(c(p.overlay)).border_color(c(p.accent)))
            .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
    }
}

/// Primary action: accent fill, bold background-coloured label.
pub fn accent_button<I: Into<ElementId>>(id: I, p: &Palette) -> Stateful<Div> {
    control_base(id, size::CONTROL, space::S12, font::BUTTON)
        .bg(c(p.accent))
        .border_color(c(p.accent))
        .text_color(c(p.bg))
        .font_weight(FontWeight::BOLD)
        .hover(|s| s.opacity(0.92))
        .active(|s| s.opacity(0.8))
}

/// Destructive primary action: red fill, bold background-coloured label.
pub fn danger_button<I: Into<ElementId>>(id: I, p: &Palette) -> Stateful<Div> {
    control_base(id, size::CONTROL, space::S12, font::BUTTON)
        .bg(c(p.red))
        .border_color(c(p.red))
        .text_color(c(p.bg))
        .font_weight(FontWeight::BOLD)
        .hover(|s| s.opacity(0.92))
        .active(|s| s.opacity(0.8))
}

/// Low-emphasis action on cards and rows: no visible box until hovered.
pub fn ghost_button<I: Into<ElementId>>(id: I, p: &Palette) -> Stateful<Div> {
    control_base(id, size::CONTROL, space::S8, font::BUTTON)
        .bg(rgba(0x00000000))
        .border_color(rgba(0x00000000))
        .text_color(c(p.fg))
        .hover(|s| s.bg(c(p.overlay)).border_color(alpha(p.accent, 0.55)))
        .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
}

/// Dense toolbar action: 40 px tall, flat until hovered; `active` is accent.
pub fn toolbar_button<I: Into<ElementId>>(id: I, p: &Palette, active: bool) -> Stateful<Div> {
    let base = control_base(id, size::CONTROL, space::S8, font::CAPTION);
    if active {
        base.bg(c(p.accent))
            .border_color(c(p.accent))
            .text_color(c(p.bg))
            .font_weight(FontWeight::BOLD)
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.8))
    } else {
        base.bg(rgba(0x00000000))
            .border_color(rgba(0x00000000))
            .text_color(c(p.fg))
            .hover(|s| s.bg(c(p.overlay)).border_color(alpha(p.accent, 0.45)))
            .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
    }
}

/// Square 40x40 icon button for headers, steppers and close/menu controls.
pub fn icon_button<I: Into<ElementId>>(id: I, p: &Palette, active: bool) -> Stateful<Div> {
    let base = control_base(id, size::ICON_BUTTON, 0.0, font::TITLE)
        .w(px(size::ICON_BUTTON))
        .flex_shrink_0();
    if active {
        base.bg(c(p.accent))
            .border_color(c(p.accent))
            .text_color(c(p.bg))
            .font_weight(FontWeight::BOLD)
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.8))
    } else {
        base.bg(c(p.surface))
            .border_color(c(p.border))
            .text_color(c(p.fg))
            .hover(|s| s.bg(c(p.overlay)).border_color(c(p.accent)))
            .active(|s| s.bg(c(p.selection)).border_color(c(p.accent)))
    }
}

/// Small status badge (22 px tall) with a tinted border/background.
pub fn badge(text: impl Into<SharedString>, color: u32, p: &Palette) -> Div {
    let _ = p;
    div()
        .h(px(22.0))
        .flex_shrink_0()
        .px(px(space::S6))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size::RADIUS))
        .border_1()
        .border_color(alpha(color, 0.45))
        .bg(alpha(color, 0.14))
        .text_color(c(color))
        .text_size(px(font::SECTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(text.into())
}

/// Centered empty/unavailable state for lists and panes.
pub fn empty_state(title: impl Into<SharedString>, detail: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::S6))
        .px(px(space::S16))
        .py(px(space::S24))
        .text_align(gpui::TextAlign::Center)
        .child(
            div()
                .text_size(px(font::BODY))
                .line_height(relative(LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(c(p.fg))
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(320.0))
                .text_size(px(font::CAPTION))
                .line_height(relative(LINE_HEIGHT))
                .text_color(c(p.muted))
                .child(detail.into()),
        )
}

/// Single-line input: 40 px tall, 10 px horizontal padding, accent focus border.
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
    let empty = text.is_empty() && !focused;
    let suffix = if focused { "▏" } else { "" };
    let mut field_text = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(12.0))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(if empty { c(p.muted) } else { c(p.fg) });
    // Keep the caret visible in long single-line fields by trimming the start
    // while focused, and show a trailing ellipsis when unfocused.
    field_text = if focused {
        field_text.text_ellipsis_start()
    } else {
        field_text.text_ellipsis()
    };
    let body = div()
        .h(px(size::INPUT))
        .px(px(space::S10))
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(size::RADIUS))
        .border_1()
        .border_color(if focused { c(p.accent) } else { c(p.border) })
        .bg(c(p.bg))
        .child(field_text.child(format!("{display}{suffix}")));
    if width_full { body.w_full() } else { body }
}

/// Label shown above an input field.
pub fn field_label(text: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .text_size(px(font::CAPTION))
        .line_height(relative(CONTROL_LINE_HEIGHT))
        .text_color(c(p.muted))
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_and_radii_follow_the_square_grid() {
        for value in [
            space::S2,
            space::S4,
            space::S6,
            space::S8,
            space::S10,
            space::S12,
            space::S16,
            space::S20,
            space::S24,
        ] {
            assert!(value >= 2.0);
            assert_eq!(value % 2.0, 0.0, "spacing {value} must sit on the 2px grid");
        }
        assert!(size::RADIUS <= 2.0);
        assert!(size::RADIUS_PANEL <= 3.0);
        assert_eq!(size::BORDER, 1.0);
    }

    #[test]
    fn interactive_controls_are_touch_sized() {
        assert_eq!(size::CONTROL, 40.0);
        assert_eq!(size::ICON_BUTTON, 40.0);
        assert_eq!(size::INPUT, 40.0);
        assert!(size::ROW >= size::CONTROL);
        assert!(size::FILE_ROW >= size::CONTROL);
        assert!(size::MENU_ROW >= 36.0);
        assert!(size::WORKSPACE_BUTTON >= 32.0);
        assert!(size::HEADER >= size::ICON_BUTTON);
        assert!(size::TAB_STRIP >= size::TAB);
    }

    #[test]
    fn typography_scale_is_ordered() {
        assert!(font::SECTION < font::CAPTION);
        assert!(font::CAPTION < font::LABEL);
        assert!(font::BUTTON <= font::LABEL);
        assert!(font::LABEL < font::BODY);
        assert!(font::BODY < font::CARD_TITLE);
        assert!(font::CARD_TITLE < font::TITLE);
        assert!(font::TITLE <= font::PAGE_TITLE);
        assert!(font::PAGE_TITLE < font::DIALOG_TITLE);
        assert!(font::DIALOG_TITLE < font::HERO);
        assert!(LINE_HEIGHT > 1.0 && LINE_HEIGHT < 1.5);
    }
}
