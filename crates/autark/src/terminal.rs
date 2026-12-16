//! Terminal engine: alacritty_terminal state machine attached to an Autark PTY.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors as TermColors;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Color as AnsiColor, CursorShape, CursorStyle, NamedColor, Processor, Rgb,
};
use autark_core::{
    AutarkPaths, Color, Config, KeyInput, Modifiers, TerminalPalette, Theme, encode_terminal_key,
};
use autark_runtime::{
    ChildExit, CommandSpec, SessionEvent, SessionHandle, build_shell_env, spawn_channel,
};
use futures::channel::mpsc::UnboundedReceiver;

struct TermDims {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
pub struct EventProxy {
    events: Arc<Mutex<Vec<Event>>>,
}

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}

pub struct TermInner {
    pub term: Term<EventProxy>,
    processor: Processor,
    pub cols: usize,
    pub rows: usize,
    title: String,
    exited: Option<ChildExit>,
    pub bell: bool,
    events: Arc<Mutex<Vec<Event>>>,
    /// Text/selection geometry updated by the renderer for hit testing.
    pub cell_width: f32,
    pub cell_height: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub pane_x: f32,
    pub pane_y: f32,
}

#[derive(Clone)]
pub struct TerminalEngine {
    pub inner: Rc<RefCell<TermInner>>,
    session: Rc<SessionHandle>,
}

#[derive(Clone, Debug)]
pub struct TermCellInfo {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub hidden: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub wide: bool,
}

impl TerminalEngine {
    pub fn spawn(
        spec: CommandSpec,
        title: impl Into<String>,
        scrollback: usize,
    ) -> Result<(Self, UnboundedReceiver<SessionEvent>), String> {
        let events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
        let proxy = EventProxy {
            events: Arc::clone(&events),
        };
        let config = TermConfig {
            scrolling_history: scrollback,
            default_cursor_style: CursorStyle {
                shape: CursorShape::Block,
                blinking: false,
            },
            ..TermConfig::default()
        };
        let dims = TermDims {
            cols: spec.cols as usize,
            rows: spec.rows as usize,
        };
        let term = Term::new(config, &dims, proxy);
        let (session, rx) =
            spawn_channel(spec).map_err(|e| format!("не удалось запустить процесс: {e}"))?;
        let inner = TermInner {
            term,
            processor: Processor::new(),
            cols: dims.cols,
            rows: dims.rows,
            title: title.into(),
            exited: None,
            bell: false,
            events,
            cell_width: 8.0,
            cell_height: 18.0,
            origin_x: 0.0,
            origin_y: 0.0,
            pane_x: 0.0,
            pane_y: 0.0,
        };
        Ok((
            Self {
                inner: Rc::new(RefCell::new(inner)),
                session: Rc::new(session),
            },
            rx,
        ))
    }

    pub fn pid(&self) -> i32 {
        self.session.pid()
    }

    pub fn is_exited(&self) -> bool {
        self.session.is_exited() || self.inner.borrow().exited.is_some()
    }

    pub fn exit_status(&self) -> Option<ChildExit> {
        self.inner.borrow().exited.clone()
    }

    pub fn title(&self) -> String {
        self.inner.borrow().title.clone()
    }

    /// Feed bytes from the PTY into the terminal emulator.
    pub fn feed(&self, bytes: &[u8]) {
        let mut writes: Vec<u8> = Vec::new();
        {
            let mut inner = self.inner.borrow_mut();
            let inner = &mut *inner;
            inner.processor.advance(&mut inner.term, bytes);
            inner.bell = false;
            let events = std::mem::take(&mut *inner.events.lock().expect("events mutex"));
            for event in events {
                match event {
                    Event::Title(title) => {
                        inner.title = if title.is_empty() {
                            "Terminal".into()
                        } else {
                            title
                        };
                    }
                    Event::ResetTitle => inner.title = "Terminal".into(),
                    Event::PtyWrite(text) => writes.extend_from_slice(text.as_bytes()),
                    Event::ClipboardStore(_, text) => crate::platform::set_clipboard(&text),
                    Event::ClipboardLoad(_, formatter) => {
                        if let Some(text) = crate::platform::get_clipboard() {
                            writes.extend_from_slice(formatter(&text).as_bytes());
                        }
                    }
                    Event::Bell => inner.bell = true,
                    _ => {}
                }
            }
        }
        if !writes.is_empty() {
            self.write(&writes);
        }
    }

    pub fn write(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Err(err) = self.session.write(bytes) {
            log::debug!("ошибка записи в PTY: {err}");
        }
    }

    /// Send encoded key bytes to the child, honoring application cursor mode.
    pub fn send_key(&self, input: KeyInput, mods: Modifiers) {
        let app_cursor = self.mode().contains(TermMode::APP_CURSOR);
        let bytes = encode_terminal_key(input, mods, app_cursor);
        self.write(&bytes);
    }

    pub fn paste(&self, text: &str) {
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.mode().contains(TermMode::BRACKETED_PASTE) {
            let mut bytes = Vec::with_capacity(normalized.len() + 12);
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend_from_slice(normalized.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
            self.write(&bytes);
        } else {
            self.write(normalized.as_bytes());
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.inner.borrow().term.mode()
    }

    pub fn resize(&self, cols: usize, rows: usize) -> bool {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let changed = {
            let mut inner = self.inner.borrow_mut();
            if inner.cols == cols && inner.rows == rows {
                false
            } else {
                inner.term.resize(TermDims { cols, rows });
                inner.cols = cols;
                inner.rows = rows;
                true
            }
        };
        if changed {
            let _ = self.session.resize(cols as u16, rows as u16);
        }
        changed
    }

    pub fn dimensions(&self) -> (usize, usize) {
        let inner = self.inner.borrow();
        (inner.cols, inner.rows)
    }

    pub fn scroll_lines(&self, delta: i32) {
        let mut inner = self.inner.borrow_mut();
        inner.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_page(&self, up: bool) {
        let rows = self.inner.borrow().rows as i32;
        let delta = if up {
            rows.saturating_sub(2).max(1)
        } else {
            -rows.saturating_sub(2).max(1)
        };
        self.scroll_lines(delta);
    }

    pub fn scroll_to_bottom(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.inner.borrow().term.grid().display_offset()
    }

    /// Plain-text snapshot of the last `max_lines` terminal rows, including
    /// scrollback when requested.  Used by the native MCP server and IPC.
    pub fn screen_text(&self, max_lines: usize, include_scrollback: bool) -> String {
        let inner = self.inner.borrow();
        let grid = inner.term.grid();
        let rows = inner.rows;
        let cols = inner.cols;
        let history = if include_scrollback {
            grid.history_size()
        } else {
            0
        };
        let total = history + rows;
        let take = max_lines.max(1).min(total);
        let end = rows as i32 - 1;
        let start = end - take as i32 + 1;
        let mut lines = Vec::with_capacity(take);
        for line_idx in start..=end {
            let mut line = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid[TermPoint::new(Line(line_idx), Column(col))];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                line.push(if cell.c == '\0' { ' ' } else { cell.c });
                if let Some(extra) = cell.zerowidth() {
                    for ch in extra {
                        line.push(*ch);
                    }
                }
            }
            lines.push(line.trim_end().to_string());
        }
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    pub fn mark_exited(&self, exit: ChildExit) {
        self.inner.borrow_mut().exited = Some(exit);
    }

    pub fn terminate(&self) {
        self.session.terminate();
    }

    pub fn signal(&self, sig: i32) {
        let _ = self.session.signal(sig);
    }

    /// Start a selection at viewport (row, col).
    pub fn selection_start(&self, row: usize, col: usize) {
        let mut inner = self.inner.borrow_mut();
        let display_offset = inner.term.grid().display_offset();
        let point = alacritty_terminal::term::viewport_to_point(
            display_offset,
            TermPoint::new(row, Column(col.min(inner.cols.saturating_sub(1)))),
        );
        inner.term.selection = Some(Selection::new(SelectionType::Simple, point, Side::Left));
    }

    pub fn selection_update(&self, row: usize, col: usize) {
        let mut inner = self.inner.borrow_mut();
        let display_offset = inner.term.grid().display_offset();
        let point = alacritty_terminal::term::viewport_to_point(
            display_offset,
            TermPoint::new(row, Column(col.min(inner.cols.saturating_sub(1)))),
        );
        if let Some(selection) = inner.term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    }

    pub fn selection_clear(&self) {
        self.inner.borrow_mut().term.selection = None;
    }

    pub fn selection_text(&self) -> Option<String> {
        let inner = self.inner.borrow();
        inner.term.selection.as_ref()?;
        inner.term.selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn copy_selection(&self) -> Option<String> {
        let text = self.selection_text()?;
        crate::platform::set_clipboard(&text);
        Some(text)
    }

    /// Map a window pixel position to a terminal (row, col).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let inner = self.inner.borrow();
        if inner.cell_width <= 0.0 || inner.cell_height <= 0.0 {
            return None;
        }
        let lx = x - inner.pane_x - inner.origin_x;
        let ly = y - inner.pane_y - inner.origin_y;
        if lx < 0.0 || ly < 0.0 {
            return Some((0, 0));
        }
        let col = (lx / inner.cell_width).floor() as usize;
        let row = (ly / inner.cell_height).floor() as usize;
        Some((
            row.min(inner.rows.saturating_sub(1)),
            col.min(inner.cols.saturating_sub(1)),
        ))
    }
}

/// Build the shell command specification from config and environment.
pub fn shell_command_spec(
    paths: &AutarkPaths,
    config: &Config,
    theme_env: &BTreeMap<String, String>,
    title: Option<&str>,
) -> Result<CommandSpec, String> {
    let android = cfg!(target_os = "android");
    let mut env = build_shell_env(paths, theme_env, android);
    env.insert("TERM".into(), config.general.term.clone());
    env.insert("AUTARK_SESSION".into(), "1".into());
    let cwd = paths.home.clone();
    let shell_name = config.general.shell.trim();
    let shell_name = if shell_name.is_empty() {
        "bash"
    } else {
        shell_name
    };
    let Some(program) = resolve_shell_program(paths, shell_name) else {
        let missing = paths.bin_dir().join(shell_name);
        return Err(format!(
            "оболочка {} ещё не установлена. Установите пакеты: autark pkg install bash ncurses",
            missing.display()
        ));
    };
    #[cfg(not(target_os = "android"))]
    {
        // Native Linux preview: keep host tools on PATH when the Android prefix
        // is not populated, and tell child tools which shell actually runs.
        if let Some(host_path) = std::env::var_os("PATH") {
            let mut parts = vec![paths.bin_dir().to_string_lossy().into_owned()];
            parts.push(host_path.to_string_lossy().into_owned());
            env.insert("PATH".into(), parts.join(":"));
        }
        env.insert("SHELL".into(), program.to_string_lossy().into_owned());
    }
    let args = if android {
        vec!["--login".to_string()]
    } else {
        vec!["-i".to_string()]
    };
    let spec = CommandSpec::new(program, args, env, cwd, &paths.prefix, android).with_size(80, 24);
    let _ = title;
    Ok(spec)
}

/// Locate an installed shell in the Autark prefix.  On a Linux host preview
/// this falls back to the host PATH so the UI can be developed against a real
/// shell before an Android bootstrap is present.
pub fn resolve_shell_program(paths: &AutarkPaths, name: &str) -> Option<std::path::PathBuf> {
    let program = paths.bin_dir().join(name);
    if program.is_file() {
        return Some(program);
    }
    #[cfg(not(target_os = "android"))]
    {
        find_host_program(name)
    }
    #[cfg(target_os = "android")]
    {
        None
    }
}

#[cfg(not(target_os = "android"))]
fn find_host_program(name: &str) -> Option<std::path::PathBuf> {
    let candidate = std::path::PathBuf::from(name);
    if candidate.is_absolute() {
        return candidate.is_file().then_some(candidate);
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    for dir in ["/bin", "/usr/bin", "/usr/local/bin"] {
        let candidate = std::path::Path::new(dir).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Spawn the default interactive shell session.
pub fn spawn_default_shell(
    paths: &AutarkPaths,
    config: &Config,
    theme_env: &BTreeMap<String, String>,
) -> Result<(TerminalEngine, UnboundedReceiver<SessionEvent>), String> {
    let spec = shell_command_spec(paths, config, theme_env, None)?;
    TerminalEngine::spawn(spec, "shell", config.terminal.scrollback)
}

/// Spawn a command in a terminal tab (used for SSH sessions).
pub fn spawn_command_session(
    paths: &AutarkPaths,
    config: &Config,
    theme_env: &BTreeMap<String, String>,
    program: &str,
    args: Vec<String>,
    title: &str,
) -> Result<(TerminalEngine, UnboundedReceiver<SessionEvent>), String> {
    let android = cfg!(target_os = "android");
    let env = build_shell_env(paths, theme_env, android);
    let cwd = paths.home.clone();
    let spec = CommandSpec::new(program, args, env, cwd, &paths.prefix, android).with_size(80, 24);
    TerminalEngine::spawn(spec, title, config.terminal.scrollback)
}

// ── Colour resolution for rendering ─────────────────────────────────────────

fn ansi256(index: u8) -> Color {
    match index {
        0..=15 => Color::new(0, 0, 0), // replaced by theme palette in caller
        16..=231 => {
            let i = index - 16;
            let r = i / 36;
            let g = (i % 36) / 6;
            let b = i % 6;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color::new(level(r), level(g), level(b))
        }
        232..=255 => {
            let v = 8 + (index - 232) * 10;
            Color::new(v, v, v)
        }
    }
}

fn named_color(named: NamedColor) -> Option<usize> {
    let idx = named as usize;
    if idx <= NamedColor::BrightWhite as usize {
        Some(idx)
    } else {
        None
    }
}

/// Resolve an alacritty colour to an Autark RGB colour for the active theme.
pub fn resolve_color(
    color: AnsiColor,
    palette: &TerminalPalette,
    overrides: &TermColors,
    bold: bool,
) -> Color {
    let ansi = |idx: usize| -> Color {
        if let Some(rgb) = overrides[idx] {
            Color::new(rgb.r, rgb.g, rgb.b)
        } else if idx < 16 {
            palette_ansi(palette)[idx]
        } else {
            // Standard xterm 256-colour cube and greyscale ramp.  Clamping
            // indexed colours to the 16-colour theme palette made every
            // 256-colour prompt (e.g. bold blue or magenta) render as
            // bright white — invisible on light themes.
            ansi256(idx.min(255) as u8)
        }
    };
    match color {
        AnsiColor::Spec(Rgb { r, g, b }) => Color::new(r, g, b),
        AnsiColor::Indexed(i) => ansi(i as usize),
        AnsiColor::Named(name) => {
            if let Some(idx) = named_color(name) {
                if let Some(rgb) = overrides[name] {
                    return Color::new(rgb.r, rgb.g, rgb.b);
                }
                let mut c = palette_ansi(palette)[idx];
                if bold && idx < 8 {
                    c = palette_ansi(palette)[idx + 8];
                }
                return c;
            }
            match name {
                NamedColor::Foreground => palette.foreground,
                NamedColor::BrightForeground => palette.foreground,
                NamedColor::Background => palette.background,
                NamedColor::Cursor => palette.cursor,
                NamedColor::DimForeground => palette.foreground.mix(palette.background, 0.45),
                NamedColor::DimBlack
                | NamedColor::DimRed
                | NamedColor::DimGreen
                | NamedColor::DimYellow
                | NamedColor::DimBlue
                | NamedColor::DimMagenta
                | NamedColor::DimCyan
                | NamedColor::DimWhite => {
                    let base = match name {
                        NamedColor::DimBlack => palette.black,
                        NamedColor::DimRed => palette.red,
                        NamedColor::DimGreen => palette.green,
                        NamedColor::DimYellow => palette.yellow,
                        NamedColor::DimBlue => palette.blue,
                        NamedColor::DimMagenta => palette.magenta,
                        NamedColor::DimCyan => palette.cyan,
                        _ => palette.white,
                    };
                    base.mix(palette.background, 0.45)
                }
                _ => palette.foreground,
            }
        }
    }
}

pub fn palette_ansi(p: &TerminalPalette) -> [Color; 16] {
    [
        p.black,
        p.red,
        p.green,
        p.yellow,
        p.blue,
        p.magenta,
        p.cyan,
        p.white,
        p.bright_black,
        p.bright_red,
        p.bright_green,
        p.bright_yellow,
        p.bright_blue,
        p.bright_magenta,
        p.bright_cyan,
        p.bright_white,
    ]
}

/// Compute the resolved style of one grid cell for a theme and terminal override palette.
pub fn cell_style(cell: &Cell, palette: &TerminalPalette, overrides: &TermColors) -> TermCellInfo {
    let flags = cell.flags;
    if flags.contains(Flags::WIDE_CHAR_SPACER) || flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
        return TermCellInfo {
            ch: ' ',
            fg: palette.foreground,
            bg: palette.background,
            bold: false,
            italic: false,
            hidden: true,
            underline: false,
            strikeout: false,
            wide: false,
        };
    }
    let bold = flags.contains(Flags::BOLD);
    let italic = flags.contains(Flags::ITALIC);
    let mut fg = resolve_color(cell.fg, palette, overrides, bold);
    let mut bg = resolve_color(cell.bg, palette, overrides, false);
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if flags.contains(Flags::DIM) {
        fg = fg.mix(bg, 0.45);
    }
    let hidden = flags.contains(Flags::HIDDEN) || cell.c == '\0';
    TermCellInfo {
        ch: if cell.c == '\0' { ' ' } else { cell.c },
        fg,
        bg,
        bold,
        italic,
        hidden,
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        strikeout: flags.contains(Flags::STRIKEOUT),
        wide: flags.contains(Flags::WIDE_CHAR),
    }
}

pub fn ansi_to_theme(palette: &TerminalPalette) -> [Color; 16] {
    palette_ansi(palette)
}

pub fn theme_palette(theme: &Theme) -> TerminalPalette {
    theme.terminal.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xterm_256_palette_is_standard() {
        assert_eq!(ansi256(16), Color::new(0, 0, 0));
        assert_eq!(ansi256(231), Color::new(255, 255, 255));
        assert_eq!(ansi256(196), Color::new(255, 0, 0));
        assert_eq!(ansi256(232), Color::new(8, 8, 8));
    }

    #[test]
    fn resolves_shell_in_prefix_before_host() {
        let root = std::env::temp_dir().join(format!("autark-shell-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
        std::fs::create_dir_all(paths.bin_dir()).unwrap();
        let fake = paths.bin_dir().join("my-shell");
        std::fs::write(&fake, b"#!/bin/sh\n").unwrap();
        assert_eq!(resolve_shell_program(&paths, "my-shell"), Some(fake));
        assert!(resolve_shell_program(&paths, "missing-shell").is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolves_theme_colors() {
        let theme = autark_core::ThemeRegistry::builtin()
            .resolve("tokyo-night")
            .clone();
        let colors = TermColors::default();
        let fg = resolve_color(
            AnsiColor::Named(NamedColor::Foreground),
            &theme.terminal,
            &colors,
            false,
        );
        assert_eq!(fg, theme.terminal.foreground);
        let red = resolve_color(AnsiColor::Indexed(1), &theme.terminal, &colors, false);
        assert_eq!(red, theme.terminal.red);
        // xterm 256-colour indices are not clamped to the 16-colour palette.
        assert_eq!(
            resolve_color(AnsiColor::Indexed(75), &theme.terminal, &colors, false),
            ansi256(75)
        );
        assert_eq!(
            resolve_color(AnsiColor::Indexed(250), &theme.terminal, &colors, false),
            ansi256(250)
        );
        let bright_red = resolve_color(AnsiColor::Indexed(9), &theme.terminal, &colors, false);
        assert_eq!(bright_red, theme.terminal.bright_red);
        let spec = resolve_color(
            AnsiColor::Spec(Rgb { r: 1, g: 2, b: 3 }),
            &theme.terminal,
            &colors,
            false,
        );
        assert_eq!(spec, Color::new(1, 2, 3));
    }
}
