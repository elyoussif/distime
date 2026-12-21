//! Miette diagnostics rendered with Distime's semantic color system.
//!
//! Keep this as the single human-readable diagnostic path. Source spans,
//! labels, diagnostic codes, related errors, and help text remain owned by
//! the diagnostics crate; this module only supplies presentation.

use miette::{GraphicalReportHandler, GraphicalTheme, ThemeStyles};
use owo_colors::Style as OwoStyle;

use super::{
    theme::{SemanticColors, Theme},
    ui,
};

fn color(rgb: colors::Rgb) -> OwoStyle {
    OwoStyle::new().truecolor(rgb.r, rgb.g, rgb.b)
}

fn styles(palette: SemanticColors) -> ThemeStyles {
    ThemeStyles {
        error: color(palette.fail).bold(),
        warning: color(palette.warn).bold(),
        advice: color(palette.accent),
        help: color(palette.value),
        link: color(palette.path).underline().bold(),
        linum: color(palette.muted),
        highlights: vec![
            color(palette.accent).bold(),
            color(palette.warn).bold(),
            color(palette.value).bold(),
        ],
    }
}

/// Build a Miette handler from the same resolved theme used by normal CLI UI.
pub fn handler(theme: Theme) -> GraphicalReportHandler {
    let mut graphical = if theme.diagnostic_color {
        GraphicalTheme::unicode()
    } else {
        GraphicalTheme::none()
    };

    if theme.diagnostic_color {
        graphical.styles = styles(theme.colors);
    }

    GraphicalReportHandler::new_themed(graphical)
        .with_width(ui::terminal_width())
        .with_cause_chain()
}

/// Render one diagnostic for reuse by commands and tests.
pub fn render(error: &dyn miette::Diagnostic) -> String {
    let mut rendered = String::new();
    let _ = handler(ui::theme()).render_report(&mut rendered, error);
    rendered
}

/// Write a diagnostic to stderr, leaving stdout available for normal output
/// and machine-readable command responses.
pub fn print(error: &dyn miette::Diagnostic) {
    use std::io::Write;

    let rendered = render(error);
    let stderr = std::io::stderr();
    let mut stderr = stderr.lock();
    let _ = stderr.write_all(rendered.as_bytes());
    if !rendered.ends_with('\n') {
        let _ = stderr.write_all(b"\n");
    }
    let _ = stderr.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_handler_renders_project_diagnostics() {
        let error = diagnostics::Error::project("invalid setting", "run `distime set` to repair it");
        let rendered = render(&error);
        assert!(rendered.contains("invalid setting"));
        assert!(rendered.contains("distime set"));
        assert!(!rendered.contains("Project(Error"));
    }
}
