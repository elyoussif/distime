//! Markdown-to-terminal renderer backed by pulldown-cmark.
//!
//! The renderer owns terminal presentation while the UI layer owns spacing,
//! width, color, and accessibility fallbacks.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::components::ui;

#[derive(Clone, Copy)]
enum InlineStyle {
    Plain,
    Strong,
    Emphasis,
    Code,
    Link,
    Strike,
}

fn paint(style: InlineStyle, text: &str) -> String {
    match style {
        InlineStyle::Plain => text.to_owned(),
        InlineStyle::Strong => ui::strong(text),
        InlineStyle::Emphasis => ui::muted(text),
        InlineStyle::Code => ui::code(text),
        InlineStyle::Link => ui::path(text),
        InlineStyle::Strike => ui::muted(text),
    }
}

fn terminal_safe(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    // CSI: ESC [ parameters/intermediates final-byte.
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC: terminate on BEL or ST (ESC backslash).
                    let mut previous_escape = false;
                    for next in chars.by_ref() {
                        if next == '\x07' || (previous_escape && next == '\\') {
                            break;
                        }
                        previous_escape = next == '\x1b';
                    }
                }
                _ => {}
            }
            continue;
        }
        if !ch.is_control() || matches!(ch, '\t' | '\n') {
            output.push(ch);
        }
    }
    output
}

fn heading(level: HeadingLevel, text: &str) {
    match level {
        HeadingLevel::H1 => {
            ui::title(text);
            ui::blank();
        }
        HeadingLevel::H2 => ui::rule(text),
        HeadingLevel::H3 | HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => {
            ui::section(text);
        }
    }
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
}

/// Render Markdown in a terminal-friendly form. Unsupported raw HTML is
/// intentionally omitted rather than interpreted or passed through to the
/// terminal, preventing embedded control sequences from reaching stdout.
pub fn markdown(src: &str) {
    let parser = Parser::new_ext(src, options());
    let mut inline = String::new();
    let mut styles = vec![InlineStyle::Plain];
    let mut link_destinations: Vec<String> = Vec::new();
    let mut heading_level: Option<HeadingLevel> = None;
    let mut heading_text = String::new();
    let mut code_language: Option<String> = None;
    let mut code_lines = Vec::new();
    let mut in_code = false;
    let mut list_depth = 0usize;
    let mut ordered_lists: Vec<Option<u64>> = Vec::new();
    let mut item_index: Vec<u64> = Vec::new();
    let mut quote_depth = 0usize;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut table_row: Vec<String> = Vec::new();
    let mut table_cell = String::new();
    let mut in_table = false;

    let flush_inline = |buffer: &mut String, quote_depth: usize, list_depth: usize| {
        if !buffer.trim().is_empty() {
            let list_prefix = "  ".repeat(list_depth);
            let quote_prefix = if quote_depth == 0 {
                String::new()
            } else {
                format!("{} ", ui::muted(&"│".repeat(quote_depth)))
            };
            ui::prose(&format!("{list_prefix}{quote_prefix}{}", buffer.trim()));
            buffer.clear();
        }
    };

    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    flush_inline(&mut inline, quote_depth, list_depth);
                    heading_level = Some(level);
                    heading_text.clear();
                }
                Tag::Paragraph => {}
                Tag::BlockQuote(_) => quote_depth += 1,
                Tag::CodeBlock(kind) => {
                    flush_inline(&mut inline, quote_depth, list_depth);
                    in_code = true;
                    code_lines.clear();
                    code_language = match kind {
                        CodeBlockKind::Fenced(language) if !language.is_empty() => {
                            Some(language.to_string())
                        }
                        _ => None,
                    };
                }
                Tag::List(start) => {
                    list_depth += 1;
                    ordered_lists.push(start);
                    item_index.push(start.map(|value| value.saturating_sub(1)).unwrap_or(0));
                }
                Tag::Item => {
                    flush_inline(&mut inline, quote_depth, list_depth.saturating_sub(1));
                    let prefix = match ordered_lists.last().copied().flatten() {
                        Some(_) => {
                            let current = item_index.last_mut().expect("list stack is balanced");
                            *current += 1;
                            format!("{}. ", current)
                        }
                        None => "• ".to_owned(),
                    };
                    inline.push_str(&prefix);
                }
                Tag::Emphasis => styles.push(InlineStyle::Emphasis),
                Tag::Strong => styles.push(InlineStyle::Strong),
                Tag::Strikethrough => styles.push(InlineStyle::Strike),
                Tag::Link { dest_url, .. } => {
                    styles.push(InlineStyle::Link);
                    link_destinations.push(terminal_safe(&dest_url));
                }
                Tag::Table(_) => {
                    flush_inline(&mut inline, quote_depth, list_depth);
                    in_table = true;
                    table_rows.clear();
                }
                Tag::TableHead | Tag::TableRow => table_row.clear(),
                Tag::TableCell => table_cell.clear(),
                Tag::Image { .. } => styles.push(InlineStyle::Emphasis),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    if let Some(level) = heading_level.take() {
                        heading(level, &heading_text);
                    }
                }
                TagEnd::Paragraph => flush_inline(&mut inline, quote_depth, list_depth),
                TagEnd::BlockQuote(_) => {
                    flush_inline(&mut inline, quote_depth, list_depth);
                    quote_depth = quote_depth.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    ui::code_block_labeled(code_language.as_deref(), &code_lines.join("\n"));
                    ui::blank();
                    in_code = false;
                    code_language = None;
                }
                TagEnd::Item => {
                    flush_inline(&mut inline, quote_depth, list_depth.saturating_sub(1));
                }
                TagEnd::List(_) => {
                    list_depth = list_depth.saturating_sub(1);
                    ordered_lists.pop();
                    item_index.pop();
                    ui::blank();
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Image => {
                    styles.pop();
                    if styles.is_empty() {
                        styles.push(InlineStyle::Plain);
                    }
                }
                TagEnd::Link => {
                    styles.pop();
                    if styles.is_empty() {
                        styles.push(InlineStyle::Plain);
                    }
                    if let Some(destination) = link_destinations.pop() {
                        if !destination.is_empty() {
                            let rendered = format!(" ({destination})");
                            if heading_level.is_some() {
                                heading_text.push_str(&rendered);
                            } else if in_table {
                                table_cell.push_str(&rendered);
                            } else {
                                inline.push_str(&rendered);
                            }
                        }
                    }
                }
                TagEnd::TableCell => table_row.push(std::mem::take(&mut table_cell)),
                TagEnd::TableHead | TagEnd::TableRow => {
                    if !table_row.is_empty() {
                        table_rows.push(std::mem::take(&mut table_row));
                    }
                }
                TagEnd::Table => {
                    ui::table(&table_rows);
                    in_table = false;
                }
                _ => {}
            },
            Event::Text(text) => {
                let safe = terminal_safe(&text);
                if in_code {
                    code_lines.push(safe.clone());
                } else if heading_level.is_some() {
                    heading_text.push_str(&safe);
                } else if in_table {
                    table_cell
                        .push_str(&paint(*styles.last().unwrap_or(&InlineStyle::Plain), &safe));
                } else {
                    inline.push_str(&paint(*styles.last().unwrap_or(&InlineStyle::Plain), &safe));
                }
            }
            Event::Code(text) => {
                let safe = terminal_safe(&text);
                let rendered = paint(InlineStyle::Code, &safe);
                if heading_level.is_some() {
                    heading_text.push_str(&safe);
                } else if in_table {
                    table_cell.push_str(&rendered);
                } else {
                    inline.push_str(&rendered);
                }
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "[✓] " } else { "[ ] " };
                if in_table {
                    table_cell.push_str(marker);
                } else {
                    inline.push_str(marker);
                }
            }
            Event::SoftBreak => {
                if in_table {
                    table_cell.push(' ');
                } else {
                    inline.push(' ');
                }
            }
            Event::HardBreak => {
                if in_table {
                    table_cell.push(' ');
                } else {
                    flush_inline(&mut inline, quote_depth, list_depth);
                }
            }
            Event::Rule => {
                flush_inline(&mut inline, quote_depth, list_depth);
                ui::blank();
                ui::rule("");
            }
            Event::FootnoteReference(label) => {
                let reference = format!("[^{}]", terminal_safe(&label));
                if in_table {
                    table_cell.push_str(&reference);
                } else {
                    inline.push_str(&reference);
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {}
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                let rendered = paint(InlineStyle::Code, &terminal_safe(&math));
                if in_table {
                    table_cell.push_str(&rendered);
                } else {
                    inline.push_str(&rendered);
                }
            }
        }
    }

    flush_inline(&mut inline, quote_depth, list_depth);
    if in_code && !code_lines.is_empty() {
        ui::code_block_labeled(code_language.as_deref(), &code_lines.join("\n"));
    }
    if in_table && !table_rows.is_empty() {
        ui::table(&table_rows);
    }
}

#[cfg(test)]
mod tests {
    use super::terminal_safe;

    #[test]
    fn strips_terminal_escape_sequences_but_keeps_code_newlines() {
        assert_eq!(terminal_safe("a\x1b[31mred\x1b[0m\nb"), "ared\nb");
        assert_eq!(
            terminal_safe("\x1b]8;;https://example.com\x07link\x1b]8;;\x07"),
            "link"
        );
    }
}
