//! Built-in on-screen keyboard rendered entirely with GPUI.
//!
//! The keyboard adapts to its available height while keeping large touch
//! targets:
//!
//! * **Full layout** (portrait/tall windows): utility strip, three letter rows
//!   (shift/backspace beside the third row), a dedicated arrows + `/ - _ |`
//!   row and a bottom row with symbols, language, punctuation and enter.
//! * **Compact layout** (wide landscape/short windows): utility strip with
//!   arrows, three letter rows and a wide bottom row with quick punctuation.
//!
//! The symbols layer exposes every printable ASCII digit and punctuation
//! character directly (no hidden shift combinations), and the Fn layer holds
//! F1–F12, navigation, clipboard, quick commands and system keys. Modifiers
//! latch on one tap (armed) or two taps (locked) with distinct visual states.

use autark_core::keyboard::Latch;
use autark_core::{
    Config, KeyAction, KeyDef, KeyStyle, Layer, LayoutDef, LayoutRegistry, NamedKey, UiState,
};
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use crate::app::AutarkApp;
use crate::ui::{Palette, alpha, c};

const FULL_LAYOUT_MIN_HEIGHT: f32 = 234.0;
const COMPACT_MIN_WIDTH: f32 = 560.0;

#[derive(Clone, Debug)]
pub struct KeyboardState {
    pub visible: bool,
    pub layer: Layer,
    pub mods: autark_core::keyboard::ModifierState,
    pub pressed: Option<usize>,
    /// (token, action) while a repeatable key is held.
    pub repeat: Option<(u64, KeyAction)>,
    pub repeat_token: u64,
}

impl KeyboardState {
    pub fn new(config: &Config, _layouts: &LayoutRegistry, ui_state: &UiState) -> Self {
        Self {
            visible: config.keyboard.enabled && ui_state.keyboard_visible,
            layer: Layer::Alpha,
            mods: Default::default(),
            pressed: None,
            repeat: None,
            repeat_token: 0,
        }
    }

    pub fn release_pressed_state(&mut self) {
        self.pressed = None;
        self.repeat = None;
        self.repeat_token = self.repeat_token.wrapping_add(1);
    }
}

fn token(t: &str) -> KeyDef {
    KeyDef::from_token(t).unwrap_or_else(|_| KeyDef::from_token("space").unwrap())
}

fn named(token_text: &str, style: KeyStyle, width: f32) -> KeyDef {
    let mut def = token(token_text);
    def.style = style;
    def.width = width;
    def
}

/// A literal symbol key: shift never changes it, because every symbol has its
/// own key on the symbols layer.
fn literal(ch: char, style: KeyStyle, width: f32) -> KeyDef {
    let mut def = KeyDef::new(KeyAction::Char {
        normal: ch,
        shifted: ch,
    });
    def.style = style;
    def.width = width;
    def
}

fn function_key(n: u8) -> KeyDef {
    named(&format!("f{n}"), KeyStyle::Muted, 1.0)
}

fn toolbar_keys(full: bool) -> Vec<KeyDef> {
    let mut keys = vec![
        named("esc", KeyStyle::Muted, 1.0),
        named("ctrl", KeyStyle::Modifier, 1.0),
        named("alt", KeyStyle::Modifier, 1.0),
        named("tab", KeyStyle::Muted, 1.0),
    ];
    if !full {
        // Landscape/wide compact strip has room for direct arrow navigation.
        for arrow in ["left", "up", "down", "right"] {
            keys.push(named(arrow, KeyStyle::Muted, 1.0));
        }
    }
    keys.push(named("fn", KeyStyle::Muted, 1.0));
    keys.push(named("hide", KeyStyle::Muted, 1.0));
    keys
}

fn alpha_bottom(full: bool) -> Vec<KeyDef> {
    let mut row = vec![named("sym", KeyStyle::Muted, 1.15)];
    if !full {
        row.extend([
            literal('-', KeyStyle::Normal, 0.8),
            literal('/', KeyStyle::Normal, 0.8),
            literal('_', KeyStyle::Normal, 0.8),
            literal('|', KeyStyle::Normal, 0.8),
        ]);
    }
    row.push(named("lang", KeyStyle::Muted, 0.95));
    row.push(literal(',', KeyStyle::Normal, 0.85));
    row.push(named("space", KeyStyle::Muted, if full { 3.6 } else { 3.2 }));
    row.push(literal('.', KeyStyle::Normal, 0.85));
    row.push(named("enter", KeyStyle::Accent, 1.45));
    row
}

fn alpha_rows_from_layout(layout: &LayoutDef, full: bool) -> Vec<Vec<KeyDef>> {
    let parsed = layout.key_rows().unwrap_or_default();
    let mut rows: Vec<Vec<KeyDef>> = Vec::new();
    for (idx, mut row) in parsed.into_iter().take(3).enumerate() {
        if idx == 2 {
            // Shift and backspace flank the bottom letter row, like mobile
            // keyboards, instead of being buried in the bottom row.
            let mut line = Vec::with_capacity(row.len() + 2);
            line.push(named("shift", KeyStyle::Modifier, 1.15));
            line.append(&mut row);
            line.push(named("bksp", KeyStyle::Muted, 1.15));
            rows.push(line);
        } else {
            rows.push(row);
        }
    }
    while rows.len() < 3 {
        rows.push(vec![
            named("a", KeyStyle::Normal, 1.0),
            named("s", KeyStyle::Normal, 1.0),
            named("d", KeyStyle::Normal, 1.0),
        ]);
    }
    if full {
        rows.push(vec![
            named("left", KeyStyle::Muted, 1.0),
            named("up", KeyStyle::Muted, 1.0),
            named("down", KeyStyle::Muted, 1.0),
            named("right", KeyStyle::Muted, 1.0),
            literal('-', KeyStyle::Normal, 1.0),
            literal('/', KeyStyle::Normal, 1.0),
            literal('_', KeyStyle::Normal, 1.0),
            literal('|', KeyStyle::Normal, 1.0),
        ]);
    }
    rows.push(alpha_bottom(full));
    rows
}

fn build_alpha_rows(app: &AutarkApp, full: bool) -> Vec<Vec<KeyDef>> {
    let layout_name = app.current_layout_name();
    let layout = app.layouts.resolve(&layout_name);
    alpha_rows_from_layout(layout, full)
}

fn symbol_bottom() -> Vec<KeyDef> {
    vec![
        named("abc", KeyStyle::Muted, 1.15),
        named("bksp", KeyStyle::Muted, 1.25),
        named("lang", KeyStyle::Muted, 0.95),
        literal(',', KeyStyle::Normal, 0.85),
        named("space", KeyStyle::Muted, 3.2),
        literal('.', KeyStyle::Normal, 0.85),
        named("enter", KeyStyle::Accent, 1.45),
    ]
}

fn build_symbol_rows(full: bool) -> Vec<Vec<KeyDef>> {
    let char_rows: Vec<Vec<char>> = if full {
        vec![
            "1234567890".chars().collect(),
            vec!['-', '_', '=', '+', '/', '\\', '|', '~', '^', '`'],
            vec!['!', '?', '@', '#', '$', '%', '&', '*', '(', ')'],
            vec!['[', ']', '{', '}', '<', '>', ';', ':', '\'', '"'],
        ]
    } else {
        // Wide landscape rows hold every symbol directly in three rows.
        vec![
            vec!['1', '2', '3', '4', '5', '6', '7', '8', '9', '0', '-', '_', '=', '+'],
            vec!['/', '\\', '|', '~', '^', '`', '!', '?', '@', '#', '$', '%', '&'],
            vec!['*', '(', ')', '[', ']', '{', '}', '<', '>', ';', ':', '\'', '"'],
        ]
    };
    let mut rows: Vec<Vec<KeyDef>> = char_rows
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|ch| literal(ch, KeyStyle::Normal, 1.0))
                .collect()
        })
        .collect();
    rows.push(symbol_bottom());
    rows
}

fn fn_bottom(full: bool) -> Vec<KeyDef> {
    vec![
        named("abc", KeyStyle::Muted, if full { 1.25 } else { 1.2 }),
        named("lang", KeyStyle::Muted, if full { 0.95 } else { 0.9 }),
        named("space", KeyStyle::Muted, if full { 3.8 } else { 3.5 }),
        named("enter", KeyStyle::Accent, 1.45),
    ]
}

fn build_fn_rows(commands: &[String], full: bool) -> Vec<Vec<KeyDef>> {
    let nav_row = || {
        [
            "home", "end", "pgup", "pgdn", "ins", "del", "copy", "paste",
        ]
        .into_iter()
        .map(|t| named(t, KeyStyle::Muted, 1.0))
        .collect::<Vec<_>>()
    };
    let quick_row = |count: usize| {
        let mut row = vec![
            named("super", KeyStyle::Modifier, 1.0),
            named("sys", KeyStyle::Muted, 1.0),
        ];
        for i in 0..count {
            let mut def = KeyDef::new(KeyAction::QuickCommand(i));
            def.width = 1.0;
            def.style = KeyStyle::Normal;
            row.push(def);
        }
        row
    };
    let count = commands.len().min(4);
    let mut rows = Vec::new();
    if full {
        rows.push((1..=6).map(function_key).collect());
        rows.push((7..=12).map(function_key).collect());
        rows.push(nav_row());
        rows.push(quick_row(count));
    } else {
        rows.push((1..=12).map(function_key).collect());
        rows.push(nav_row());
        rows.push(quick_row(count));
    }
    rows.push(fn_bottom(full));
    rows
}

fn build_keyboard_rows(app: &AutarkApp, full: bool) -> Vec<Vec<KeyDef>> {
    match app.keyboard.layer {
        Layer::Alpha => build_alpha_rows(app, full),
        Layer::Symbols => build_symbol_rows(full),
        Layer::Fn => build_fn_rows(&app.config.keyboard.quick_commands, full),
    }
}

fn label_for(app: &AutarkApp, action: &KeyAction, shift: bool) -> String {
    match action {
        KeyAction::Char { normal, shifted } => {
            let ch = if shift { *shifted } else { *normal };
            if ch == ' ' {
                "пробел".into()
            } else {
                ch.to_string()
            }
        }
        KeyAction::Named(n) => match n {
            NamedKey::Backspace => "⌫".into(),
            NamedKey::Enter => "ввод".into(),
            NamedKey::Esc => "esc".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::Insert => "ins".into(),
            NamedKey::Delete => "del".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::PageUp => "pg↑".into(),
            NamedKey::PageDown => "pg↓".into(),
            other => other.label(),
        },
        KeyAction::Modifier(m) => match m {
            autark_core::Modifier::Ctrl => "ctrl".into(),
            autark_core::Modifier::Alt => "alt".into(),
            autark_core::Modifier::Shift => "⇧".into(),
            autark_core::Modifier::Super => "super".into(),
        },
        KeyAction::Layer(layer) => match layer {
            Layer::Alpha => "абв".into(),
            Layer::Symbols => "?123".into(),
            Layer::Fn => "доп.".into(),
        },
        KeyAction::ToggleLanguage => {
            let layout = app.layouts.resolve(&app.current_layout_name());
            layout.title.clone()
        }
        KeyAction::SystemKeyboard => "сист.".into(),
        KeyAction::HideKeyboard => "скрыть".into(),
        KeyAction::QuickCommand(i) => app
            .config
            .keyboard
            .quick_commands
            .get(*i)
            .cloned()
            .unwrap_or_else(|| "ком.".into()),
        KeyAction::Copy => "копир.".into(),
        KeyAction::Paste => "встав.".into(),
    }
}

fn label_font_size(label: &str, is_quick: bool) -> f32 {
    let count = label.chars().count();
    if is_quick {
        if count > 8 {
            8.5
        } else if count > 5 {
            9.5
        } else {
            10.5
        }
    } else if count <= 1 {
        16.0
    } else if count == 2 {
        13.0
    } else if count <= 4 {
        11.5
    } else if count <= 6 {
        9.5
    } else {
        9.0
    }
}

fn layer_active_for(app: &AutarkApp, action: &KeyAction) -> bool {
    match action {
        KeyAction::Layer(layer) => app.keyboard.layer == *layer,
        _ => false,
    }
}

pub fn render_keyboard(
    app: &mut AutarkApp,
    window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = Palette::from_theme(&app.theme);
    let viewport = window.viewport_size();
    let viewport_w = viewport.width.as_f32();
    let landscape = viewport_w > viewport.height.as_f32();
    let opacity = app.config.keyboard.opacity.clamp(0.35, 1.0);
    let total_h = app.config.keyboard.height_for(landscape);
    let pad = crate::ui::size::KEY_PAD;
    let gap = crate::ui::size::KEY_GAP;
    let toolbar_h = crate::ui::size::KEYBOARD_TOOLBAR;
    // Tall/narrow windows get the full six-row layout; short landscape windows
    // collapse the navigation/punctuation row into the toolbar and bottom row
    // so keys stay finger-sized.
    let full = total_h >= FULL_LAYOUT_MIN_HEIGHT || viewport_w < COMPACT_MIN_WIDTH;
    let content_rows: f32 = if full { 5.0 } else { 4.0 };
    let row_h =
        ((total_h - pad * 2.0 - toolbar_h - gap * content_rows) / content_rows).max(28.0);
    let family = app.config.general.font_family.clone();
    build_keyboard_element(
        app, cx, p, opacity, total_h, pad, gap, toolbar_h, row_h, full, family,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_keyboard_element(
    app: &mut AutarkApp,
    cx: &mut Context<AutarkApp>,
    p: Palette,
    opacity: f32,
    total_h: f32,
    pad: f32,
    gap: f32,
    toolbar_h: f32,
    row_h: f32,
    full: bool,
    family: String,
) -> AnyElement {
    let shift_active = app.keyboard.mods.shift.is_active();
    let base_id = match app.keyboard.layer {
        Layer::Alpha => 0usize,
        Layer::Symbols => 1000usize,
        Layer::Fn => 2000usize,
    };

    let mut rows: Vec<(Vec<KeyDef>, f32)> = vec![(toolbar_keys(full), toolbar_h)];
    for row in build_keyboard_rows(app, full) {
        rows.push((row, row_h));
    }

    let mut flat_id = 0usize;
    let mut row_elements: Vec<AnyElement> = Vec::new();
    for (row, h) in rows {
        let mut keys: Vec<AnyElement> = Vec::new();
        for def in row {
            let id = base_id + flat_id;
            flat_id += 1;
            let latch = match &def.action {
                KeyAction::Modifier(m) => Some(app.keyboard.mods.latch(*m)),
                _ => None,
            };
            let armed = latch == Some(Latch::Armed);
            let locked = latch == Some(Latch::Locked);
            let layer_active = layer_active_for(app, &def.action);
            let active_full = locked || layer_active;
            let pressed = app.keyboard.pressed == Some(id);
            let label = label_for(app, &def.action, shift_active);
            let is_quick = matches!(def.action, KeyAction::QuickCommand(_));
            let font_size = label_font_size(&label, is_quick);

            let (base_bg, base_text) = match def.style {
                KeyStyle::Accent => (alpha(p.accent, opacity), c(p.bg)),
                KeyStyle::Muted | KeyStyle::Modifier => (alpha(p.overlay, opacity), c(p.fg)),
                KeyStyle::Normal => (alpha(p.surface, opacity), c(p.fg)),
            };
            let (bg, border, text, bold) = if pressed {
                (
                    alpha(p.accent, (opacity * 0.75).max(0.5)),
                    c(p.accent),
                    c(p.bg),
                    true,
                )
            } else if active_full {
                (alpha(p.accent, opacity), c(p.accent), c(p.bg), true)
            } else if armed {
                (
                    alpha(p.accent, (opacity * 0.28).max(0.18)),
                    c(p.accent),
                    c(p.accent),
                    false,
                )
            } else {
                (
                    base_bg,
                    if def.style == KeyStyle::Accent {
                        c(p.accent)
                    } else {
                        alpha(p.border, opacity)
                    },
                    base_text,
                    def.style == KeyStyle::Accent,
                )
            };

            let mut key = div()
                .id(("kb", id))
                .relative()
                .flex_grow(def.width)
                .flex_shrink_1()
                .flex_basis(px(0.0))
                .h(px(h))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .px(px(2.0))
                .rounded(px(crate::ui::size::RADIUS))
                .border_1()
                .bg(bg)
                .border_color(border)
                .text_size(px(font_size))
                .text_color(text)
                .font_family(family.clone())
                .cursor_pointer()
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                );
            if bold {
                key = key.font_weight(FontWeight::BOLD);
            }
            if armed || locked {
                key = key.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .right(px(3.0))
                        .w(px(4.0))
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(if locked { c(p.bg) } else { c(p.accent) }),
                );
            }
            if !pressed {
                if active_full || armed || def.style == KeyStyle::Accent {
                    // Keep the accent fill visible while the pointer rests on
                    // an active modifier/layer or the enter key.
                    key = key.hover(|s| s.opacity(0.9));
                } else {
                    key = key.hover(move |s| {
                        s.bg(alpha(p.selection, opacity.max(0.65)))
                            .border_color(c(p.accent))
                    });
                }
            }
            let def_down = def.clone();
            key = key
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _ev, _window, cx| {
                        app.virtual_key_down(id, &def_down, cx);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |app, _ev, _window, cx| {
                        app.virtual_key_up(id, cx);
                    }),
                );
            keys.push(key.into_any_element());
        }
        row_elements.push(
            div()
                .flex()
                .flex_row()
                .w_full()
                .h(px(h))
                .flex_shrink_0()
                .gap(px(gap))
                .children(keys)
                .into_any_element(),
        );
    }

    div()
        .w_full()
        .h(px(total_h))
        .flex()
        .flex_col()
        .gap(px(gap))
        .px(px(pad))
        .pt(px(pad))
        .pb(px(pad))
        .bg(alpha(p.bg, opacity.max(0.55)))
        .border_t_1()
        .border_color(alpha(p.border, opacity))
        .font_family(family)
        .children(row_elements)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn char_set(rows: &[Vec<KeyDef>]) -> BTreeSet<char> {
        let mut set = BTreeSet::new();
        for def in rows.iter().flatten() {
            if let KeyAction::Char { normal, shifted } = def.action {
                if normal == shifted && normal != ' ' {
                    set.insert(normal);
                }
            }
        }
        set
    }

    #[test]
    fn symbols_layer_covers_all_printable_ascii_punctuation() {
        let punctuation: BTreeSet<char> =
            "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~".chars().collect();
        let digits: BTreeSet<char> = "0123456789".chars().collect();
        for full in [true, false] {
            let rows = build_symbol_rows(full);
            assert_eq!(rows.len(), if full { 5 } else { 4 });
            let chars = char_set(&rows);
            for ch in punctuation.iter().chain(digits.iter()) {
                assert!(chars.contains(ch), "missing symbol {ch:?} (full={full})");
            }
            for row in &rows {
                if full {
                    assert!(row.len() <= 10, "full row too wide: {}", row.len());
                } else {
                    assert!(row.len() <= 14, "compact row too wide: {}", row.len());
                }
            }
        }
    }

    #[test]
    fn rows_match_adaptive_layout() {
        let layouts = LayoutRegistry::builtin();
        for full in [true, false] {
            for name in ["en", "ru"] {
                let rows = alpha_rows_from_layout(layouts.resolve(name), full);
                assert_eq!(rows.len(), if full { 5 } else { 4 });
                let last_letter = &rows[2];
                assert!(matches!(
                    last_letter.first().map(|k| &k.action),
                    Some(KeyAction::Modifier(autark_core::Modifier::Shift))
                ));
                assert!(matches!(
                    last_letter.last().map(|k| &k.action),
                    Some(KeyAction::Named(NamedKey::Backspace))
                ));
            }
            let rows = build_fn_rows(&["clear".into(), "ls -la".into()], full);
            assert_eq!(rows.len(), if full { 5 } else { 4 });
            let toolbar = toolbar_keys(full);
            assert_eq!(toolbar.len(), if full { 6 } else { 10 });
            if !full {
                let actions: Vec<KeyAction> = toolbar.iter().map(|k| k.action.clone()).collect();
                assert!(actions.contains(&KeyAction::Named(NamedKey::Left)));
                assert!(actions.contains(&KeyAction::Named(NamedKey::Up)));
                assert!(actions.contains(&KeyAction::Named(NamedKey::Down)));
                assert!(actions.contains(&KeyAction::Named(NamedKey::Right)));
            }
        }
    }
}
