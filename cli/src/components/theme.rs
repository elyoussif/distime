//! One semantic theme for the whole CLI, resolved once from project settings.
//! Color names are shared with manifest accent_color through the `colors` crate.

use anstyle::{Color, RgbColor, Style};
use std::io::IsTerminal;

use colors::{Rgb, Scheme};
use super::config::ThemeFile;

#[derive(Clone, Copy)]
pub struct Glyphs {
    pub ok: &'static str,
    pub warn: &'static str,
    pub fail: &'static str,
    pub item: &'static str,
    pub rule: &'static str,
    pub dot: &'static str,
}

const UNICODE: Glyphs = Glyphs {
    ok: "✓",
    warn: "!",
    fail: "✗",
    item: "›",
    rule: "─",
    dot: "·",
};
const ASCII: Glyphs = Glyphs {
    ok: "v",
    warn: "!",
    fail: "x",
    item: ">",
    rule: "-",
    dot: ".",
};

/// Semantic slots accepted by `distime set theme.<role>`.
pub const ROLES: &[&str] = &[
    "accent", "name", "value", "muted", "ok", "warn", "fail", "path",
];

/// The actual resolved colors behind the semantic theme. Keeping these next
/// to the anstyle values lets other renderers (notably Miette) share the exact
/// same palette, including project overrides.
#[derive(Clone, Copy, Debug)]
pub struct SemanticColors {
    pub accent: Rgb,
    pub name: Rgb,
    pub value: Rgb,
    pub muted: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub fail: Rgb,
    pub path: Rgb,
}

impl SemanticColors {
    fn defaults(scheme: Scheme) -> Self {
        let (accent, name, value, muted, ok, warn, fail, path) = match scheme {
            Scheme::Dark => (
                "violet.11",
                "slate.12",
                "cyan.11",
                "slate.9",
                "green.11",
                "amber.11",
                "red.11",
                "blue.11",
            ),
            Scheme::Light => (
                "violet.9",
                "slate.12",
                "cyan.11",
                "slate.9",
                "green.11",
                "amber.11",
                "red.11",
                "blue.11",
            ),
        };
        let resolve = |token: &str| {
            colors::resolve(token, scheme).expect("built-in semantic color token must resolve")
        };
        Self {
            accent: resolve(accent),
            name: resolve(name),
            value: resolve(value),
            muted: resolve(muted),
            ok: resolve(ok),
            warn: resolve(warn),
            fail: resolve(fail),
            path: resolve(path),
        }
    }

    fn apply_overrides(&mut self, overrides: &ThemeFile, scheme: Scheme) {
        let set = |slot: &mut Rgb, token: &Option<String>| {
            if let Some(rgb) = token
                .as_deref()
                .and_then(|name| colors::resolve(name, scheme))
            {
                *slot = rgb;
            }
        };
        set(&mut self.accent, &overrides.accent);
        set(&mut self.name, &overrides.name);
        set(&mut self.value, &overrides.value);
        set(&mut self.muted, &overrides.muted);
        set(&mut self.ok, &overrides.ok);
        set(&mut self.warn, &overrides.warn);
        set(&mut self.fail, &overrides.fail);
        set(&mut self.path, &overrides.path);
    }
}

pub fn named(name: &str, scheme: Scheme) -> Option<Style> {
    colors::resolve(name, scheme).map(style)
}

fn style(rgb: Rgb) -> Style {
    Style::new().fg_color(Some(Color::Rgb(RgbColor(rgb.r, rgb.g, rgb.b))))
}

#[derive(Clone, Copy)]
pub struct Theme {
    /// Whether normal CLI output on stdout should use ANSI colors.
    pub color: bool,
    /// Whether diagnostic reports written to stderr should use ANSI colors.
    pub diagnostic_color: bool,
    pub scheme: Scheme,
    pub colors: SemanticColors,
    pub accent: Style,
    pub name: Style,
    pub value: Style,
    pub muted: Style,
    pub ok: Style,
    pub warn: Style,
    pub fail: Style,
    pub path: Style,
    pub glyphs: Glyphs,
}

impl Theme {
    fn build(
        color: bool,
        diagnostic_color: bool,
        scheme: Scheme,
        colors: SemanticColors,
    ) -> Self {
        let make = |rgb| if color { style(rgb) } else { Style::new() };
        Self {
            color,
            diagnostic_color,
            scheme,
            colors,
            accent: make(colors.accent),
            name: if color {
                make(colors.name).bold()
            } else {
                Style::new()
            },
            value: make(colors.value),
            muted: make(colors.muted),
            ok: make(colors.ok),
            warn: make(colors.warn),
            fail: make(colors.fail),
            path: make(colors.path),
            glyphs: if color { UNICODE } else { ASCII },
        }
    }

    pub fn plain() -> Self {
        Self::build(
            false,
            false,
            Scheme::Dark,
            SemanticColors::defaults(Scheme::Dark),
        )
    }

    pub fn resolve(choice: Option<&str>, overrides: Option<&ThemeFile>) -> Self {
        let choice = choice.unwrap_or("auto");
        let (color, diagnostic_color) = match choice {
            "always" => (true, true),
            "never" => (false, false),
            _ => {
                let forced = std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| v != "0");
                let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
                let enabled = std::env::var_os("NO_COLOR").is_none() && !dumb;
                (
                    enabled && (forced || std::io::stdout().is_terminal()),
                    enabled && (forced || std::io::stderr().is_terminal()),
                )
            }
        };

        let scheme = match overrides.and_then(|o| o.mode.as_deref()) {
            Some("light") => Scheme::Light,
            _ => Scheme::Dark,
        };
        let mut palette = SemanticColors::defaults(scheme);
        if let Some(overrides) = overrides {
            palette.apply_overrides(overrides, scheme);
        }
        Self::build(color, diagnostic_color, scheme, palette)
    }

    pub fn paint(self, style: Style, text: &str) -> String {
        if self.color {
            format!("{style}{text}{style:#}")
        } else {
            text.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_colors_follow_scheme_and_overrides() {
        let config = ThemeFile {
            mode: Some("light".into()),
            accent: Some("iris.9".into()),
            ..ThemeFile::default()
        };
        let theme = Theme::resolve(Some("always"), Some(&config));
        assert_eq!(theme.scheme, Scheme::Light);
        assert_eq!(
            theme.colors.accent,
            colors::resolve("iris.9", Scheme::Light).unwrap()
        );
        assert_eq!(
            theme.colors.fail,
            colors::resolve("red.11", Scheme::Light).unwrap()
        );
    }
}
