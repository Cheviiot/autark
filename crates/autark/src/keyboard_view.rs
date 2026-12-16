//! Built-in on-screen keyboard rendered entirely with GPUI.
//!
//! Three layers share one compact geometry: alpha layouts loaded from
//! `~/.config/autark/layouts`, a full symbols layer, and an Fn/navigation
//! layer with F1–F12, arrows, Home/End/PgUp/PgDn, clipboard keys and quick
//! commands.  Modifiers latch via one tap (one-shot) or two taps (locked).

use autark_core::{Config, KeyAction, KeyDef, KeyStyle, Layer, LayoutRegistry, NamedKey, UiState};
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use crate::app::AutarkApp;
use crate::ui::{Palette, alpha, c};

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

fn token_w(t: &str, width: f32) -> KeyDef {
    token(t).with_width(width)
}

fn build_alpha_rows(app: &AutarkApp) -> Vec<Vec<KeyDef>> {
    let layout_name = app.current_layout_name();
    let layout = app.layouts.resolve(&layout_name);
    let mut rows = Vec::new();
    let parsed = layout.key_rows().unwrap_or_default();
    for (idx, row) in parsed.into_iter().enumerate() {
        let mut keys = row;
        if idx == 2 {
            // Shift on the left; Unix-friendly slash and dash on the right when
            // the alphabet row is short enough.
            keys.insert(0, token_w("shift", 1.35));
            if keys.len() <= 10 {
                keys.push(token("/"));
                keys.push(token("-"));
            }
        }
        rows.push(keys);
    }
    while rows.len() < 3 {
        rows.push(vec![token("a"), token("s"), token("d")]);
    }
    rows.truncate(3);
    let bottom = vec![
        token_w("symbols", 1.25),
        token_w("bksp", 1.5),
        token_w("lang", 0.95),
        token_w("space", 3.75),
        token_w(",", 0.95),
        token_w(".", 0.95),
        token_w("enter", 1.5),
    ];
    rows.push(bottom);
    rows
}

fn build_symbol_rows() -> Vec<Vec<KeyDef>> {
    let row1 = ["1!", "2@", "3#", "4$", "5%", "6^", "7&", "8*", "9(", "0)"]
        .iter()
        .map(|t| token(t))
        .collect();
    let row2 = ["-_", "=+", "[{", "]}", "\\|", ";:", "'\"", ",<", ".>", "/?"]
        .iter()
        .map(|t| token(t))
        .collect();
    let row3 = ["`~", "\\|", "/?", "-_", "=+", ";:", "'\"", ",<", ".>", "[{"]
        .iter()
        .map(|t| token(t))
        .collect();
    let bottom = vec![
        token_w("abc", 1.25),
        token_w("shift", 1.35),
        token_w("lang", 0.95),
        token_w("space", 3.6),
        token_w("enter", 1.5),
    ];
    vec![row1, row2, row3, bottom]
}

fn build_fn_rows(app: &AutarkApp) -> Vec<Vec<KeyDef>> {
    let f_row: Vec<KeyDef> = (1..=12).map(|n| token_w(&format!("f{n}"), 1.0)).collect();
    let nav: Vec<KeyDef> = [
        "home", "end", "pgup", "pgdn", "ins", "del", "left", "up", "down", "right",
    ]
    .iter()
    .map(|t| token(t))
    .collect();
    let mut quick = vec![token_w("copy", 1.1), token_w("paste", 1.2)];
    let count = app.config.keyboard.quick_commands.len().min(4);
    for i in 0..count {
        let def = KeyDef::new(KeyAction::QuickCommand(i)).with_width(2.1);
        quick.push(def);
    }
    let bottom = vec![
        token_w("abc", 1.25),
        token_w("lang", 0.95),
        token_w("space", 3.6),
        token_w("enter", 1.5),
    ];
    vec![f_row, nav, quick, bottom]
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
            other => other.label(),
        },
        KeyAction::Modifier(m) => match m {
            autark_core::Modifier::Ctrl => "ctrl".into(),
            autark_core::Modifier::Alt => "alt".into(),
            autark_core::Modifier::Shift => "shift".into(),
            autark_core::Modifier::Super => "super".into(),
        },
        KeyAction::Layer(layer) => match layer {
            Layer::Alpha => "абв".into(),
            Layer::Symbols => {
                if app.keyboard.layer == Layer::Symbols {
                    "абв".into()
                } else {
                    "?123".into()
                }
            }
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

fn key_is_active(app: &AutarkApp, def: &KeyDef) -> bool {
    match &def.action {
        KeyAction::Modifier(m) => app.keyboard.mods.latch(*m).is_active(),
        KeyAction::Layer(layer) => match layer {
            Layer::Fn => app.keyboard.layer == Layer::Fn,
            Layer::Symbols => app.keyboard.layer == Layer::Symbols,
            Layer::Alpha => app.keyboard.layer == Layer::Alpha,
        },
        _ => false,
    }
}

fn label_font_size(label: &str, is_quick: bool) -> f32 {
    if is_quick {
        10.0
    } else if label.chars().count() <= 1 {
        16.0
    } else if label.chars().count() <= 2 {
        13.0
    } else if label.chars().count() <= 4 {
        11.5
    } else {
        10.0
    }
}

pub fn render_keyboard(
    app: &mut AutarkApp,
    window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
) -> AnyElement {
    let p = Palette::from_theme(&app.theme);
    let viewport = window.viewport_size();
    let landscape = viewport.width.as_f32() > viewport.height.as_f32();
    let opacity = app.config.keyboard.opacity.clamp(0.35, 1.0);
    let total_h = app.config.keyboard.height_for(landscape);
    let pad = crate::ui::size::KEY_PAD;
    let gap = crate::ui::size::KEY_GAP;
    let toolbar_h = crate::ui::size::KEYBOARD_TOOLBAR;
    let row_h = ((total_h - pad * 2.0 - toolbar_h - gap * 4.0) / 4.0).max(34.0);
    let family = app.config.general.font_family.clone();
    build_keyboard_element(
        app, window, cx, p, opacity, total_h, pad, gap, toolbar_h, row_h, family,
    )
}

fn build_keyboard_element(
    app: &mut AutarkApp,
    _window: &mut gpui::Window,
    cx: &mut Context<AutarkApp>,
    p: Palette,
    opacity: f32,
    total_h: f32,
    pad: f32,
    gap: f32,
    toolbar_h: f32,
    row_h: f32,
    family: String,
) -> AnyElement {
    let shift_active = app.keyboard.mods.shift.is_active();
    let mut toolbar = vec![
        token_w("esc", 1.05),
        token_w("ctrl", 0.95),
        token_w("alt", 0.85),
        token_w("super", 1.0),
        token_w("tab", 0.95),
        token_w("fn", 0.95),
    ];
    if app.config.keyboard.allow_system_keyboard {
        toolbar.push(token_w("sys", 1.0));
    }
    toolbar.push(token_w("hide", 1.2));

    let mut rows: Vec<(Vec<KeyDef>, f32)> = vec![(toolbar, toolbar_h)];
    let content_rows = match app.keyboard.layer {
        Layer::Alpha => build_alpha_rows(app),
        Layer::Symbols => build_symbol_rows(),
        Layer::Fn => build_fn_rows(app),
    };
    for row in content_rows {
        rows.push((row, row_h));
    }

    let mut flat_id = 0usize;
    let mut row_elements: Vec<AnyElement> = Vec::new();
    for (row, h) in rows {
        let mut keys: Vec<AnyElement> = Vec::new();
        for def in row {
            let id = flat_id;
            flat_id += 1;
            let active = key_is_active(app, &def);
            let pressed = app.keyboard.pressed == Some(id);
            let label = label_for(app, &def.action, shift_active);
            let is_quick = matches!(def.action, KeyAction::QuickCommand(_));
            let font_size = label_font_size(&label, is_quick);
            let mut key = div()
                .id(("kb", id))
                .flex_grow(def.width)
                .flex_shrink_1()
                .flex_basis(px(0.0))
                .h(px(h))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded(px(crate::ui::size::RADIUS))
                .border_1()
                .text_size(px(font_size))
                .font_family(family.clone())
                .cursor_pointer()
                .child(label);
            let surface = if active {
                alpha(p.accent, opacity)
            } else {
                match def.style {
                    KeyStyle::Accent => alpha(p.accent, opacity),
                    KeyStyle::Muted => alpha(p.overlay, opacity),
                    _ => alpha(p.surface, opacity),
                }
            };
            let text = if active || def.style == KeyStyle::Accent {
                c(p.bg)
            } else if def.style == KeyStyle::Muted {
                c(p.muted)
            } else {
                c(p.fg)
            };
            key = key
                .bg(surface)
                .border_color(if active || def.style == KeyStyle::Accent {
                    c(p.accent)
                } else {
                    alpha(p.border, opacity)
                })
                .text_color(text);
            if def.style == KeyStyle::Accent {
                key = key.font_weight(FontWeight::BOLD);
            }
            if pressed {
                key = key
                    .bg(alpha(p.accent, (opacity * 0.75).max(0.5)))
                    .border_color(c(p.accent))
                    .text_color(c(p.bg));
            } else {
                key = key.hover(|s| s.bg(alpha(p.selection, opacity)).border_color(c(p.accent)));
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
