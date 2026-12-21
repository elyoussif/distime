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
    println!(
        "{}{}",
        t.paint(t.accent, &head),
        t.paint(t.accent, &t.glyphs.rule.repeat(fill))
    );
}

pub fn section(text: &str) {
    let t = theme();
    println!();
    println!("   {}", t.paint(t.accent, text));
}

pub fn note(text: &str) {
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
        .map(|(n, _, _)| cols(n))
        .max()
        .unwrap_or(0)
        .clamp(1, name_cap);
    let kind_w = items
        .iter()
        .map(|(_, k, _)| cols(k))
        .max()
        .unwrap_or(0)
        .clamp(1, kind_cap);
    let summary_w = content_width().saturating_sub(name_w + kind_w + 4).max(8);
    for (name, kind, summary) in items {
        let name = t.paint(name_style, &pad(&clip(name, name_w), name_w));
        let kind = t.paint(t.muted, &format!("[{}]", pad(&clip(kind, kind_w), kind_w)));
        let lines = wrap_styled(summary, summary_w);
        for (index, line) in lines.into_iter().enumerate() {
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
    println!("{} {text}", t.paint(t.ok, t.glyphs.ok));
}

pub fn warn(text: &str) {
    let t = theme();
    println!("{} {text}", t.paint(t.warn, t.glyphs.warn));
}

pub fn fail(text: &str) {
    let t = theme();
    println!("{} {text}", t.paint(t.fail, t.glyphs.fail));
}

/// A list item, wrapped with a hanging indent under the text, not the glyph.
pub fn item(text: &str) {
    let t = theme();
    for (i, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let line = sealed(line);
        if i == 0 {
            println!("{} {line}", t.paint(t.accent, t.glyphs.item));
        } else {
            println!("  {line}");
        }
    }
}

/// A numbered item: the number IS the marker. No second glyph.
pub fn numbered(n: &str, text: &str) {
    let t = theme();
    let indent = " ".repeat(n.len() + 2);
    for (i, line) in wrap_styled(text, content_width()).into_iter().enumerate() {
        let line = sealed(line);
        if i == 0 {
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
    for line in wrap_styled(text, content_width()) {
        println!("   {}", sealed(line));
    }
}

/// A consistent page heading for explain/spec/overview-style commands.
pub fn header(kicker: &str, heading: &str, description: &str) {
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

/// A compact contextual callout. `kind` is one of note/info/success/warning/error.
pub fn callout(kind: &str, message: &str) {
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

/// Render a labelled fenced block. Language labels are intentionally subtle;
/// code remains readable when ANSI colors are disabled.
pub fn code_block_labeled(language: Option<&str>, text: &str) {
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
