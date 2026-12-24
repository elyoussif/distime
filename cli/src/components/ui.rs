//! One visual vocabulary for the whole CLI. Human output goes through here;
//! `--json` bypasses it entirely. ui owns stdout, tracing owns stderr.

use anstyle::{Color, RgbColor, Style};
use colors::Rgb;
use std::sync::OnceLock;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::theme::Theme;

static THEME: OnceLock<Theme> = OnceLock::new();

pub fn init(theme: Theme) {
    let _ = THEME.set(theme);
}

pub fn theme() -> Theme {
    THEME.get().copied().unwrap_or_else(Theme::plain)
}

/// Prefer the actual terminal width when the shell exposes it. The upper cap
/// keeps documentation readable on ultrawide terminals; the lower bound keeps
/// layouts useful in narrow panes.
pub fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v >= 40)
        .unwrap_or(80)
        .clamp(40, 120)
}

fn content_width() -> usize {
    terminal_width().saturating_sub(6).max(34)
}

/// A single Ratatui-backed output stream for finite CLI commands. The inline
/// viewport stays one row tall; each UI primitive is inserted above it so
/// output naturally flows into the terminal's scrollback buffer.
fn output_terminal() -> &'static std::sync::Mutex<Option<ratatui::DefaultTerminal>> {
    static TERMINAL: OnceLock<std::sync::Mutex<Option<ratatui::DefaultTerminal>>> = OnceLock::new();
    TERMINAL.get_or_init(|| std::sync::Mutex::new(None))
}

/// Start a Ratatui inline-output session. Streaming commands deliberately do
/// not use this: their live log/status output remains line-oriented.
pub fn begin_session() -> bool {
    use std::io::IsTerminal;

    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return false;
    }

    let options = ratatui::TerminalOptions {
        viewport: ratatui::Viewport::Inline(1),
    };
    let mut terminal = match ratatui::try_init_with_options(options) {
        Ok(terminal) => terminal,
        Err(_) => {
            ratatui::restore();
            return false;
        }
    };

    if terminal
        .draw(|frame| {
            frame.render_widget(ratatui::widgets::Paragraph::new(""), frame.area());
        })
        .is_err()
    {
        drop(terminal);
        ratatui::restore();
        return false;
    }

    let mut slot = output_terminal()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = Some(terminal);
    true
}

/// Whether the current command is writing into the Ratatui output session.
pub fn session_active() -> bool {
    output_terminal()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

/// Flush and restore the inline terminal before diagnostics or process exit.
pub fn finish_session() {
    let terminal = output_terminal()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(mut terminal) = terminal {
        let _ = terminal.draw(|frame| {
            frame.render_widget(ratatui::widgets::Paragraph::new(""), frame.area());
        });
        drop(terminal);
        ratatui::restore();
    }
}

fn rt_color(rgb: Rgb) -> ratatui::style::Color {
    if theme().color {
        ratatui::style::Color::Rgb(rgb.r, rgb.g, rgb.b)
    } else {
        ratatui::style::Color::Reset
    }
}

fn rt_style_color(color: anstyle::Color) -> ratatui::style::Color {
    use anstyle::{AnsiColor, Color};
    use ratatui::style::Color as RatatuiColor;

    match color {
        Color::Rgb(rgb) => RatatuiColor::Rgb(rgb.r(), rgb.g(), rgb.b()),
        Color::Ansi256(index) => RatatuiColor::Indexed(index.index()),
        Color::Ansi(color) => match color {
            AnsiColor::Black => RatatuiColor::Black,
            AnsiColor::Red => RatatuiColor::Red,
            AnsiColor::Green => RatatuiColor::Green,
            AnsiColor::Yellow => RatatuiColor::Yellow,
            AnsiColor::Blue => RatatuiColor::Blue,
            AnsiColor::Magenta => RatatuiColor::Magenta,
            AnsiColor::Cyan => RatatuiColor::Cyan,
            AnsiColor::White => RatatuiColor::Gray,
            AnsiColor::BrightBlack => RatatuiColor::DarkGray,
            AnsiColor::BrightRed => RatatuiColor::LightRed,
            AnsiColor::BrightGreen => RatatuiColor::LightGreen,
            AnsiColor::BrightYellow => RatatuiColor::LightYellow,
            AnsiColor::BrightBlue => RatatuiColor::LightBlue,
            AnsiColor::BrightMagenta => RatatuiColor::LightMagenta,
            AnsiColor::BrightCyan => RatatuiColor::LightCyan,
            AnsiColor::BrightWhite => RatatuiColor::White,
        },
    }
}

fn rt_style(style: Style, fallback: Rgb) -> ratatui::style::Style {
    let mut rendered = ratatui::style::Style::default().fg(style
        .get_fg_color()
        .map(rt_style_color)
        .unwrap_or_else(|| rt_color(fallback)));
    if style.get_effects().contains(anstyle::Effects::BOLD) {
        rendered = rendered.add_modifier(ratatui::style::Modifier::BOLD);
    }
    if style.get_effects().contains(anstyle::Effects::UNDERLINE) {
        rendered = rendered.add_modifier(ratatui::style::Modifier::UNDERLINED);
    }
    rendered
}

fn rt_line(text: String, color: Rgb, bold: bool) -> ratatui::text::Line<'static> {
    let mut style = ratatui::style::Style::default().fg(rt_color(color));
    if bold {
        style = style.add_modifier(ratatui::style::Modifier::BOLD);
    }
    ratatui::text::Line::from(ratatui::text::Span::styled(text, style))
}

fn strip_ansi(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            if !ch.is_control() || ch == '\t' {
                output.push(ch);
            }
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for value in chars.by_ref() {
                    if ('@'..='~').contains(&value) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                let mut escaped = false;
                for value in chars.by_ref() {
                    if value == '\x07' || (escaped && value == '\\') {
                        break;
                    }
                    escaped = value == '\x1b';
                }
            }
            _ => {}
        }
    }
    output
}

fn ansi_spans(text: &str, base: ratatui::style::Style) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::style::{Color, Modifier, Style};

    fn apply(style: &mut Style, sequence: &str) {
        let values: Vec<u16> = sequence
            .split(';')
            .filter_map(|value| value.parse().ok())
            .collect();
        let mut index = 0;
        while index < values.len() {
            match values[index] {
                0 => *style = Style::default(),
                1 => *style = style.add_modifier(Modifier::BOLD),
                3 => *style = style.add_modifier(Modifier::ITALIC),
                4 => *style = style.add_modifier(Modifier::UNDERLINED),
                22 => *style = style.remove_modifier(Modifier::BOLD),
                23 => *style = style.remove_modifier(Modifier::ITALIC),
                24 => *style = style.remove_modifier(Modifier::UNDERLINED),
                39 => *style = style.fg(Color::Reset),
                49 => *style = style.bg(Color::Reset),
                38 if values.get(index + 1) == Some(&2) && index + 4 < values.len() => {
                    *style = style.fg(Color::Rgb(
                        values[index + 2].min(255) as u8,
                        values[index + 3].min(255) as u8,
                        values[index + 4].min(255) as u8,
                    ));
                    index += 4;
                }
                48 if values.get(index + 1) == Some(&2) && index + 4 < values.len() => {
                    *style = style.bg(Color::Rgb(
                        values[index + 2].min(255) as u8,
                        values[index + 3].min(255) as u8,
                        values[index + 4].min(255) as u8,
                    ));
                    index += 4;
                }
                _ => {}
            }
            index += 1;
        }
    }

    let mut style = base;
    let mut spans = Vec::new();
    let mut text_run = String::new();
    let mut chars = text.chars().peekable();
    let flush = |run: &mut String, spans: &mut Vec<ratatui::text::Span<'static>>, style: Style| {
        if !run.is_empty() {
            spans.push(ratatui::text::Span::styled(std::mem::take(run), style));
        }
    };

    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            let mut sequence = String::new();
            for value in chars.by_ref() {
                if value == 'm' {
                    break;
                }
                sequence.push(value);
            }
            flush(&mut text_run, &mut spans, style);
            apply(&mut style, &sequence);
        } else if ch != '\r' && (!ch.is_control() || ch == '\t') {
            text_run.push(ch);
        }
    }
    flush(&mut text_run, &mut spans, style);
    spans
}

fn ansi_lines(text: &str, base: ratatui::style::Style) -> Vec<ratatui::text::Line<'static>> {
    let mut lines = Vec::new();
    for line in text.split_terminator('\n') {
        lines.push(ratatui::text::Line::from(ansi_spans(line, base)));
    }
    if lines.is_empty() {
        lines.push(ratatui::text::Line::default());
    }
    lines
}

fn rt_wrap(text: &str, width: usize) -> Vec<String> {
    wrap_styled(text, width)
        .into_iter()
        .map(|line| strip_ansi(&line))
        .collect()
}

/// Insert a widget-sized block before the inline viewport. The anchor is
/// redrawn after each insert because the portable fallback clears its region.
fn emit_lines(lines: Vec<ratatui::text::Line<'static>>) -> bool {
    use ratatui::widgets::{Paragraph, Widget};

    let Ok(mut slot) = output_terminal().lock() else {
        return false;
    };
    let Some(terminal) = slot.as_mut() else {
        return false;
    };
    let height = u16::try_from(lines.len().max(1)).unwrap_or(u16::MAX);
    let inserted = terminal.insert_before(height, |buffer| {
        Paragraph::new(lines).render(buffer.area, buffer);
    });
    if inserted.is_err() {
        return false;
    }
    let _ = terminal.draw(|frame| {
        frame.render_widget(Paragraph::new(""), frame.area());
    });
    true
}

fn cols(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

fn pad(s: &str, w: usize) -> String {
    let n = cols(s);
    if n >= w {
        s.to_owned()
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

/// Cap the column AND clip the text. Padding alone lets a long name overflow
/// and shove its whole row right.
fn clip(s: &str, w: usize) -> String {
    if cols(s) <= w {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > w.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

/// Column width of text that may already carry ANSI escapes.
fn visible_cols(s: &str) -> usize {
    let mut n = 0;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                while let Some(x) = it.next() {
                    if x.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        n += UnicodeWidthChar::width(c).unwrap_or(0);
    }
    n
}

fn wrap_styled(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for word in text.split_inclusive(' ') {
        let w = visible_cols(word.trim_end());
        if used > 0 && used + w > width {
            lines.push(line.trim_end().to_string());
            line.clear();
            used = 0;
        }
        line.push_str(word);
        used += visible_cols(word);
    }
    if !line.trim().is_empty() {
        lines.push(line.trim_end().to_string());
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn sealed(line: String) -> String {
    if theme().color {
        format!("{line}\x1b[0m")
    } else {
        line
    }
}

pub fn title(text: &str) {
    let t = theme();
    if emit_lines(vec![ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            t.glyphs.rule.to_owned(),
            ratatui::style::Style::default().fg(rt_color(t.colors.accent)),
        ),
        ratatui::text::Span::raw(" "),
        ratatui::text::Span::styled(
            text.to_owned(),
            ratatui::style::Style::default()
                .fg(rt_color(t.colors.name))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
    ])]) {
        return;
    }

    let t = theme();
    println!(
        "{} {}",
        t.paint(t.accent, t.glyphs.rule),
        t.paint(t.name, text)
    );
}

pub fn rule(label: &str) {
    let t = theme();
    let head = format!("{} {label} ", t.glyphs.rule);
    let fill = terminal_width().saturating_sub(visible_cols(&head));
    if emit_lines(vec![ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            head,
            ratatui::style::Style::default().fg(rt_color(t.colors.accent)),
        ),
        ratatui::text::Span::styled(
            t.glyphs.rule.repeat(fill),
            ratatui::style::Style::default().fg(rt_color(t.colors.accent)),
        ),
    ])]) {
        return;
    }

    let t = theme();
    let head = format!("{} {label} ", t.glyphs.rule);
    let fill = terminal_width().saturating_sub(visible_cols(&head));
    println!(
        "{}{}",
        t.paint(t.accent, &head),
        t.paint(t.accent, &t.glyphs.rule.repeat(fill))
    );
}

pub fn section(text: &str) {
    let t = theme();
    if emit_lines(vec![
        ratatui::text::Line::default(),
        rt_line(format!("   {text}"), t.colors.accent, false),
    ]) {
        return;
    }

    let t = theme();
    println!();
    println!("   {}", t.paint(t.accent, text));
}

pub fn note(text: &str) {
    let t = theme();
    let base = ratatui::style::Style::default().fg(rt_color(t.colors.muted));
    let lines = text
        .lines()
        .flat_map(|source| {
            wrap_styled(source, content_width())
                .into_iter()
                .flat_map(|line| ansi_lines(&format!("   {}", t.paint(t.muted, &line)), base))
                .collect::<Vec<_>>()
        })
        .collect();
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    for source_line in text.lines() {
        for line in wrap_styled(source_line, content_width()) {
            println!("   {}", sealed(t.paint(t.muted, &line)));
        }
    }
}

pub fn rows_tinted(items: &[(&str, &str, &str)], name_style: Style) {
    let t = theme();
    let name_cap = (content_width() / 3).clamp(8, 24);
    let kind_cap = (content_width() / 6).clamp(4, 12);
    let name_w = items
        .iter()
        .map(|(name, _, _)| cols(name))
        .max()
        .unwrap_or(0)
        .clamp(1, name_cap);
    let kind_w = items
        .iter()
        .map(|(_, kind, _)| cols(kind))
        .max()
        .unwrap_or(0)
        .clamp(1, kind_cap);
    let summary_w = content_width().saturating_sub(name_w + kind_w + 4).max(8);
    let mut lines = Vec::new();
    for (name, kind, summary) in items {
        let name = pad(&clip(name, name_w), name_w);
        let kind = format!("[{}]", pad(&clip(kind, kind_w), kind_w));
        for (index, line) in wrap_styled(summary, summary_w).into_iter().enumerate() {
            let mut spans = Vec::new();
            if index == 0 {
                spans.push(ratatui::text::Span::styled(
                    format!("   {name}"),
                    rt_style(name_style, t.colors.name),
                ));
                spans.push(ratatui::text::Span::styled(
                    format!(" {kind} "),
                    ratatui::style::Style::default().fg(rt_color(t.colors.muted)),
                ));
            } else {
                spans.push(ratatui::text::Span::raw(format!(
                    "   {}{} ",
                    " ".repeat(name_w),
                    " ".repeat(kind_w + 3)
                )));
            }
            spans.extend(ansi_spans(
                &line,
                ratatui::style::Style::default().fg(rt_color(t.colors.name)),
            ));
            lines.push(ratatui::text::Line::from(spans));
        }
    }
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    let name_cap = (content_width() / 3).clamp(8, 24);
    let kind_cap = (content_width() / 6).clamp(4, 12);
    let name_w = items
        .iter()
        .map(|(name, _, _)| cols(name))
        .max()
        .unwrap_or(0)
        .clamp(1, name_cap);
    let kind_w = items
        .iter()
        .map(|(_, kind, _)| cols(kind))
        .max()
        .unwrap_or(0)
        .clamp(1, kind_cap);
    let summary_w = content_width().saturating_sub(name_w + kind_w + 4).max(8);
    for (name, kind, summary) in items {
        let name = t.paint(name_style, &pad(&clip(name, name_w), name_w));
        let kind = t.paint(t.muted, &format!("[{}]", pad(&clip(kind, kind_w), kind_w)));
        for (index, line) in wrap_styled(summary, summary_w).into_iter().enumerate() {
            if index == 0 {
                println!("   {name} {kind} {line}");
            } else {
                println!("   {}{} {line}", " ".repeat(name_w), " ".repeat(kind_w + 3));
            }
        }
    }
}
pub fn rows(items: &[(&str, &str, &str)]) {
    rows_tinted(items, theme().name);
}

pub fn row(name: &str, kind: &str, summary: &str) {
    rows(&[(name, kind, summary)]);
}

pub fn fields(items: &[(&str, &str)]) {
    let t = theme();
    let width = items
        .iter()
        .map(|(key, _)| cols(key))
        .max()
        .unwrap_or(0)
        .clamp(1, 18);
    let value_width = content_width().saturating_sub(width + 4).max(12);
    let mut lines = Vec::new();
    for (label, value) in items {
        let label = pad(&clip(label, width), width);
        for (index, value_line) in rt_wrap(value, value_width).into_iter().enumerate() {
            if index == 0 {
                lines.push(ratatui::text::Line::from(vec![
                    ratatui::text::Span::styled(
                        format!("  {label}  "),
                        ratatui::style::Style::default().fg(rt_color(t.colors.muted)),
                    ),
                    ratatui::text::Span::styled(
                        value_line,
                        ratatui::style::Style::default().fg(rt_color(t.colors.value)),
                    ),
                ]));
            } else {
                lines.push(rt_line(
                    format!("  {}  {value_line}", " ".repeat(width)),
                    t.colors.value,
                    false,
                ));
            }
        }
    }
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    let w = items
        .iter()
        .map(|(k, _)| cols(k))
        .max()
        .unwrap_or(0)
        .clamp(1, 18);
    let value_width = content_width().saturating_sub(w + 4).max(12);
    for (label, value) in items {
        let label = t.paint(t.muted, &pad(&clip(label, w), w));
        let lines = wrap_styled(value, value_width);
        for (index, line) in lines.into_iter().enumerate() {
            if index == 0 {
                println!("  {label}  {}", sealed(t.paint(t.value, &line)));
            } else {
                println!("  {}  {line}", " ".repeat(w));
            }
        }
    }
}

pub fn ok(text: &str) {
    let t = theme();
    if emit_lines(vec![ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            t.glyphs.ok.to_owned(),
            ratatui::style::Style::default().fg(rt_color(t.colors.ok)),
        ),
        ratatui::text::Span::raw(" "),
        ratatui::text::Span::styled(
            strip_ansi(text),
            ratatui::style::Style::default().fg(rt_color(t.colors.name)),
        ),
    ])]) {
        return;
    }

    let t = theme();
    println!("{} {text}", t.paint(t.ok, t.glyphs.ok));
}

pub fn warn(text: &str) {
    let t = theme();
    if emit_lines(vec![ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            t.glyphs.warn.to_owned(),
            ratatui::style::Style::default().fg(rt_color(t.colors.warn)),
        ),
        ratatui::text::Span::raw(" "),
        ratatui::text::Span::styled(
            strip_ansi(text),
            ratatui::style::Style::default().fg(rt_color(t.colors.name)),
        ),
    ])]) {
        return;
    }

    let t = theme();
    println!("{} {text}", t.paint(t.warn, t.glyphs.warn));
}

pub fn fail(text: &str) {
    let t = theme();
    if emit_lines(vec![ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(
            t.glyphs.fail.to_owned(),
            ratatui::style::Style::default().fg(rt_color(t.colors.fail)),
        ),
        ratatui::text::Span::raw(" "),
        ratatui::text::Span::styled(
            strip_ansi(text),
            ratatui::style::Style::default().fg(rt_color(t.colors.name)),
        ),
    ])]) {
        return;
    }

    let t = theme();
    println!("{} {text}", t.paint(t.fail, t.glyphs.fail));
}

/// A list item, wrapped with a hanging indent under the text, not the glyph.
pub fn item(text: &str) {
    let t = theme();
    let mut lines = Vec::new();
    for (index, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let mut spans = Vec::new();
        if index == 0 {
            spans.push(ratatui::text::Span::styled(
                format!("{} ", t.glyphs.item),
                ratatui::style::Style::default().fg(rt_color(t.colors.accent)),
            ));
        } else {
            spans.push(ratatui::text::Span::raw("  "));
        }
        spans.extend(ansi_spans(
            &line,
            ratatui::style::Style::default().fg(rt_color(t.colors.name)),
        ));
        lines.push(ratatui::text::Line::from(spans));
    }
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    for (index, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let line = sealed(line);
        if index == 0 {
            println!("{} {line}", t.paint(t.accent, t.glyphs.item));
        } else {
            println!("  {line}");
        }
    }
}
pub fn numbered(n: &str, text: &str) {
    let t = theme();
    let indent = " ".repeat(n.len() + 2);
    let mut lines = Vec::new();
    for (index, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let mut spans = Vec::new();
        if index == 0 {
            spans.push(ratatui::text::Span::styled(
                format!("{n}. "),
                ratatui::style::Style::default().fg(rt_color(t.colors.accent)),
            ));
        } else {
            spans.push(ratatui::text::Span::raw(indent.clone()));
        }
        spans.extend(ansi_spans(
            &line,
            ratatui::style::Style::default().fg(rt_color(t.colors.name)),
        ));
        lines.push(ratatui::text::Line::from(spans));
    }
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    let indent = " ".repeat(n.len() + 2);
    for (index, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let line = sealed(line);
        if index == 0 {
            println!("{} {line}", t.paint(t.accent, &format!("{n}.")));
        } else {
            println!("{indent}{line}");
        }
    }
}
pub fn code(text: &str) -> String {
    let t = theme();
    t.paint(t.value, text)
}

pub fn code_block(text: &str) {
    let t = theme();
    let lines = text
        .lines()
        .map(|line| rt_line(format!("    {}", strip_ansi(line)), t.colors.value, false))
        .collect();
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    for line in text.lines() {
        println!("    {}", t.paint(t.muted, line));
    }
}

pub fn path(text: &str) -> String {
    let t = theme();
    t.paint(t.path, text)
}

pub fn value(text: &str) -> String {
    let t = theme();
    t.paint(t.value, text)
}

pub fn blank() {
    if emit_lines(vec![ratatui::text::Line::default()]) {
        return;
    }

    println!();
}

pub fn strong(text: &str) -> String {
    let t = theme();
    t.paint(t.name, text)
}

pub fn muted(text: &str) -> String {
    let t = theme();
    t.paint(t.muted, text)
}

/// Render a wrapped paragraph using the same ANSI-aware width calculation
/// used by lists and notes.
pub fn prose(text: &str) {
    let t = theme();
    let base = ratatui::style::Style::default().fg(rt_color(t.colors.name));
    let lines = wrap_styled(text, content_width())
        .into_iter()
        .flat_map(|line| ansi_lines(&format!("   {line}"), base))
        .collect();
    if emit_lines(lines) {
        return;
    }

    for line in wrap_styled(text, content_width()) {
        println!("   {}", sealed(line));
    }
}

/// A consistent page heading for explain/spec/overview-style commands.
pub fn header(kicker: &str, heading: &str, description: &str) {
    let t = theme();
    let mut lines = Vec::new();
    if !kicker.is_empty() {
        lines.push(rt_line(kicker.to_ascii_uppercase(), t.colors.muted, false));
    }
    lines.push(rt_line(heading.to_owned(), t.colors.name, true));
    if !description.is_empty() {
        let base = ratatui::style::Style::default().fg(rt_color(t.colors.name));
        lines.extend(
            wrap_styled(description, content_width())
                .into_iter()
                .flat_map(|line| ansi_lines(&format!("   {line}"), base)),
        );
    }
    lines.push(ratatui::text::Line::default());
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    if !kicker.is_empty() {
        println!("{}", t.paint(t.muted, &kicker.to_ascii_uppercase()));
    }
    println!("{}", t.paint(t.name.bold(), heading));
    if !description.is_empty() {
        prose(description);
    }
    blank();
}
pub fn callout(kind: &str, message: &str) {
    let t = theme();
    let (marker, color) = match kind {
        "success" => (t.glyphs.ok, t.colors.ok),
        "warning" => (t.glyphs.warn, t.colors.warn),
        "error" => (t.glyphs.fail, t.colors.fail),
        "info" => ("i", t.colors.value),
        _ => (t.glyphs.dot, t.colors.muted),
    };
    let prefix_width = 5;
    let base = ratatui::style::Style::default().fg(rt_color(t.colors.name));
    let mut lines = Vec::new();
    for (index, line) in wrap_styled(message, content_width().saturating_sub(2))
        .into_iter()
        .enumerate()
    {
        let mut spans = Vec::new();
        if index == 0 {
            spans.push(ratatui::text::Span::styled(
                format!("   {marker} "),
                ratatui::style::Style::default().fg(rt_color(color)),
            ));
        } else {
            spans.push(ratatui::text::Span::raw(" ".repeat(prefix_width)));
        }
        spans.extend(ansi_spans(&line, base));
        lines.push(ratatui::text::Line::from(spans));
    }
    if emit_lines(lines) {
        return;
    }

    let t = theme();
    let (marker, style) = match kind {
        "success" => (t.glyphs.ok, t.ok),
        "warning" => (t.glyphs.warn, t.warn),
        "error" => (t.glyphs.fail, t.fail),
        "info" => ("i", t.value),
        _ => (t.glyphs.dot, t.muted),
    };
    let prefix = format!("{} ", t.paint(style, marker));
    let remaining = content_width().saturating_sub(2);
    for (index, line) in wrap_styled(message, remaining).into_iter().enumerate() {
        if index == 0 {
            println!("   {prefix}{line}");
        } else {
            println!("   {}{line}", " ".repeat(visible_cols(&prefix)));
        }
    }
}
pub fn code_block_labeled(language: Option<&str>, text: &str) {
    if session_active() {
        let t = theme();
        if let Some(language) = language.filter(|value| !value.trim().is_empty()) {
            let label = language.trim().to_ascii_uppercase();
            let _ = emit_lines(vec![rt_line(format!("   {label}"), t.colors.muted, false)]);
        }
        if t.color
            && let Some(highlighted) = super::syntax::highlight(language, text, t.scheme)
        {
            let base = ratatui::style::Style::default().fg(rt_color(t.colors.value));
            if emit_lines(ansi_lines(&highlighted, base)) {
                return;
            }
        }
        code_block(text);
        return;
    }

    let t = theme();
    if let Some(language) = language.filter(|v| !v.trim().is_empty()) {
        let label = language.trim().to_ascii_uppercase();
        println!("   {}", t.paint(t.muted, &label));
    }

    // Highlight only when ANSI output is enabled. The plain fallback preserves
    // every source character, which is important for copied examples and NO_COLOR.
    if t.color
        && let Some(rendered) = super::syntax::highlight(language, text, t.scheme)
    {
        print!("{rendered}");
    } else {
        code_block(text);
    }
}

/// Render a Markdown table without requiring a terminal-table dependency.
/// ANSI styling is measured by visible width and long cells are clipped to
/// keep the layout inside the terminal.
pub fn table(rows: &[Vec<String>]) {
    if !rows.is_empty() {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns > 0 {
            let available = content_width().saturating_sub((columns - 1) * 2);
            let mut widths: Vec<usize> = (0..columns)
                .map(|column| {
                    rows.iter()
                        .filter_map(|row| row.get(column))
                        .map(|cell| cols(&strip_ansi(cell)))
                        .max()
                        .unwrap_or(0)
                        .clamp(4, 32)
                })
                .collect();
            while widths.iter().sum::<usize>() > available {
                let Some((index, _)) = widths
                    .iter()
                    .enumerate()
                    .filter(|(_, width)| **width > 4)
                    .max_by_key(|(_, width)| **width)
                else {
                    break;
                };
                widths[index] -= 1;
            }
            if widths.iter().sum::<usize>() + (columns - 1) * 2 <= content_width() {
                let t = theme();
                let mut lines = Vec::new();
                for (row_index, row) in rows.iter().enumerate() {
                    let mut spans = Vec::new();
                    for column in 0..columns {
                        let raw = row.get(column).map(String::as_str).unwrap_or("");
                        let clipped = clip_visible(raw, widths[column]);
                        let cell = pad_visible(&clipped, widths[column]);
                        if column > 0 {
                            spans.push(ratatui::text::Span::raw("  "));
                        }
                        let color = if row_index == 0 {
                            t.colors.name
                        } else {
                            t.colors.value
                        };
                        let mut style = ratatui::style::Style::default().fg(rt_color(color));
                        if row_index == 0 {
                            style = style.add_modifier(ratatui::style::Modifier::BOLD);
                        }
                        spans.extend(ansi_spans(&cell, style));
                    }
                    lines.push(ratatui::text::Line::from(spans));
                    if row_index == 0 && rows.len() > 1 {
                        let separator = widths
                            .iter()
                            .map(|width| "─".repeat(*width))
                            .collect::<Vec<_>>()
                            .join("  ");
                        lines.push(rt_line(format!("   {separator}"), t.colors.muted, false));
                    }
                }
                lines.push(ratatui::text::Line::default());
                if emit_lines(lines) {
                    return;
                }
            }
        }
    }

    if rows.is_empty() {
        return;
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }

    let available = content_width().saturating_sub((columns - 1) * 2);
    let mut widths: Vec<usize> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| visible_cols(cell))
                .max()
                .unwrap_or(0)
                .clamp(4, 32)
        })
        .collect();

    // Give columns their natural widths first, then shrink the widest ones.
    // This keeps short numeric columns compact and leaves more room for prose.
    while widths.iter().sum::<usize>() > available {
        let Some((index, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > 4)
            .max_by_key(|(_, width)| **width)
        else {
            break;
        };
        widths[index] -= 1;
    }

    if widths.iter().sum::<usize>() + (columns - 1) * 2 > content_width() {
        for row in rows.iter().skip(1) {
            if let Some(label) = row.first() {
                section(label);
                for column in 1..columns {
                    let heading = rows[0].get(column).map(String::as_str).unwrap_or("value");
                    let value = row.get(column).map(String::as_str).unwrap_or("—");
                    fields(&[(heading, value)]);
                }
            }
        }
        return;
    }

    let t = theme();
    for (row_index, row) in rows.iter().enumerate() {
        let mut cells = Vec::with_capacity(columns);
        for column in 0..columns {
            let width = widths[column];
            let raw = row.get(column).map(String::as_str).unwrap_or("");
            let clipped = clip_visible(raw, width);
            let cell = pad_visible(&clipped, width);
            cells.push(if row_index == 0 {
                t.paint(t.name.bold(), &cell)
            } else {
                cell
            });
        }
        println!("   {}", cells.join("  "));
        if row_index == 0 && rows.len() > 1 {
            let separator = widths
                .iter()
                .map(|width| "─".repeat(*width))
                .collect::<Vec<_>>()
                .join("  ");
            println!("   {}", t.paint(t.muted, &separator));
        }
    }
    blank();
}

/// A compact terminal swatch used by `distime colors` and theme previews.
pub fn swatch(rgb: Rgb) -> String {
    if !theme().color {
        return "[##]".to_owned();
    }
    let background = Style::new().bg_color(Some(Color::Rgb(RgbColor(rgb.r, rgb.g, rgb.b))));
    format!("{background}    {background:#}")
}

fn pad_visible(text: &str, width: usize) -> String {
    let used = visible_cols(text);
    if used >= width {
        text.to_owned()
    } else {
        format!("{text}{}", " ".repeat(width - used))
    }
}

fn clip_visible(text: &str, width: usize) -> String {
    if visible_cols(text) <= width {
        return text.to_owned();
    }
    // Preserve ANSI sequences by clipping only visible characters. This is
    // sufficient for the short, styled cells produced by the Markdown layer.
    let mut out = String::new();
    let mut used = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            out.push(ch);
            if chars.peek() == Some(&'[') {
                out.push(chars.next().unwrap_or('['));
                for esc in chars.by_ref() {
                    out.push(esc);
                    if esc.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > width.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    if theme().color {
        out.push_str("\x1b[0m");
    }
    out
}

#[cfg(test)]
mod ratatui_output_tests {
    use super::{rt_wrap, strip_ansi};

    #[test]
    fn strips_sgr_and_osc_sequences_before_widget_rendering() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m text"), "red text");
        assert_eq!(
            strip_ansi("\x1b]8;;https://example.com\x07link\x1b]8;;\x07"),
            "link"
        );
    }

    #[test]
    fn wraps_terminal_output_without_counting_escape_sequences() {
        let wrapped = rt_wrap("\x1b[31mred\x1b[0m blue", 5);
        assert_eq!(wrapped, vec!["red".to_owned(), "blue".to_owned()]);
    }
    #[test]
    fn converts_syntect_rgb_spans_into_ratatui_styles() {
        use ratatui::style::{Color, Modifier, Style};

        let spans = super::ansi_spans("\x1b[38;2;12;34;56;1mred\x1b[0mplain", Style::default());

        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].content, "red");
        assert_eq!(spans[0].style.fg, Some(Color::Rgb(12, 34, 56)));
        assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[1].content, "plain");
    }
}
