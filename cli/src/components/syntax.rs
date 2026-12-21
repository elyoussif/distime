//! Syntax highlighting for documentation code fences.
//!
//! The grammar and theme sets are loaded once. Distime maps the languages it
//! documents explicitly (including SurrealQL -> SQL and sh -> Bash), then
//! lets Syntect resolve other common Markdown fence labels.

use std::sync::OnceLock;

use colors::Scheme;
use syntect::{
    easy::HighlightLines,
    highlighting::ThemeSet,
    parsing::{SyntaxReference, SyntaxSet},
    util::{LinesWithEndings, as_24_bit_terminal_escaped},
};

static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
static THEMES: OnceLock<ThemeSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    THEMES.get_or_init(ThemeSet::load_defaults)
}

fn normalized_language(language: &str) -> String {
    let lower = language.trim().to_ascii_lowercase();
    match lower.as_str() {
        "surql" | "surrealql" => "sql".to_owned(),
        "sh" | "bash" | "shell" | "zsh" | "console" | "terminal" => "sh".to_owned(),
        "jsonc" => "json".to_owned(),
        _ => lower,
    }
}

fn find_syntax<'a>(set: &'a SyntaxSet, language: &str) -> Option<&'a SyntaxReference> {
    let token = normalized_language(language);
    if token.is_empty() || matches!(token.as_str(), "text" | "plain" | "plaintext" | "txt") {
        return None;
    }
    set.find_syntax_by_token(&token)
        .or_else(|| set.find_syntax_by_extension(&token))
}

/// Highlight a source fence into ANSI RGB text. `None` means that the caller
/// should render the original source without highlighting.
pub fn highlight(language: Option<&str>, source: &str, scheme: Scheme) -> Option<String> {
    let language = language?;
    let syntaxes = syntax_set();
    let syntax = find_syntax(syntaxes, language)?;
    let themes = theme_set();
    let theme_name = match scheme {
        Scheme::Dark => "base16-ocean.dark",
        Scheme::Light => "InspiredGitHub",
    };
    let selected_theme = themes.themes.get(theme_name)?;
    let mut highlighter = HighlightLines::new(syntax, selected_theme);
    let mut output = String::with_capacity(source.len() + source.len() / 2);

    for line in LinesWithEndings::from(source) {
        let regions = highlighter.highlight_line(line, syntaxes).ok()?;
        output.push_str("    ");
        output.push_str(&as_24_bit_terminal_escaped(&regions, false));
        // Syntect's terminal formatter intentionally leaves the final style
        // active so callers can choose their own line background. Distime
        // resets after every line to prevent color leaking into UI chrome.
        output.push_str("\x1b[0m");
        if !line.ends_with('\n') {
            output.push('\n');
        }
    }

    Some(output)
}

#[cfg(test)]
mod tests {
    use super::{find_syntax, normalized_language, syntax_set};

    #[test]
    fn aliases_cover_distime_documentation_languages() {
        assert_eq!(normalized_language("surql"), "sql");
        assert_eq!(normalized_language("sh"), "sh");
        assert_eq!(normalized_language("bash"), "sh");
        assert_eq!(normalized_language("jsonc"), "json");
    }

    #[test]
    fn common_distime_fences_resolve_to_real_grammars() {
        let set = syntax_set();
        for language in ["json", "surql", "sql", "sh", "bash"] {
            assert!(find_syntax(set, language).is_some(), "{language}");
        }
    }

    #[test]
    fn documented_languages_produce_self_contained_ansi_lines() {
        use colors::Scheme;
        use super::highlight;

        for (language, source, needle) in [
            ("json", "{\"enabled\": true}", "enabled"),
            ("surql", "RETURN 1;", "RETURN"),
            ("sh", "distime lint", "distime"),
        ] {
            let rendered = highlight(Some(language), source, Scheme::Dark)
                .expect("the documentation grammar should be available");
            assert!(rendered.contains("\x1b[0m"));
            assert!(rendered.contains(needle));
        }
    }
}
