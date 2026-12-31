//! Ratatui is the rendering engine for Distime's terminal pages.
//!
//! Page mode decides how the page is hosted, not how it is rendered:
//! static pages draw once in an inline viewport, hybrid pages keep a small
//! inline event loop, and interactive pages own the full terminal.

mod pages;
mod story;

pub use pages::{DocumentPage, HomeAction, HomePage};
pub use story::{StoryBeat, StoryChoice, StoryObjective, StorySceneContext, StoryScenePage};

use std::io::{self, IsTerminal};

use ratatui::{
    DefaultTerminal, Frame, TerminalOptions, Viewport,
    crossterm::event::{self, Event},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageMode {
    Static,
    Hybrid,
    Interactive,
}

pub trait Page {
    fn mode(&self) -> PageMode;

    /// Height reserved by inline pages. Full-screen pages ignore this value.
    fn viewport_height(&self) -> u16 {
        16
    }

    fn render(&mut self, frame: &mut Frame<'_>);

    /// Return true to leave the page.
    fn handle_event(&mut self, _event: Event) -> bool {
        false
    }
}

/// Whether Distime can safely enter a terminal UI without hijacking a pipe.
pub fn available() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Run a page. Returning false means the process is not attached to a TTY and
/// the caller should use its plain-text fallback instead.
pub fn run(page: &mut impl Page) -> io::Result<bool> {
    if !available() {
        return Ok(false);
    }

    match page.mode() {
        PageMode::Static | PageMode::Hybrid => {
            let mode = page.mode();
            let options = TerminalOptions {
                viewport: Viewport::Inline(page.viewport_height().clamp(8, 48)),
            };
            let mut terminal = ratatui::try_init_with_options(options)?;
            let result = match mode {
                PageMode::Static => terminal.draw(|frame| page.render(frame)).map(|_| ()),
                PageMode::Hybrid => event_loop(&mut terminal, page),
                PageMode::Interactive => unreachable!("interactive pages use the fullscreen host"),
            };
            let restore = ratatui::try_restore();
            result.and(restore)?;
        }
        PageMode::Interactive => {
            ratatui::run(|terminal| event_loop(terminal, page))?;
        }
    }

    Ok(true)
}

fn event_loop(terminal: &mut DefaultTerminal, page: &mut impl Page) -> io::Result<()> {
    loop {
        terminal.draw(|frame| page.render(frame))?;
        let event = event::read()?;
        if std::env::var_os("DISTIME_TTY_TRACE").is_some() {
            eprintln!("DISTIME_TTY_EVENT={event:?}");
        }
        if page.handle_event(event) {
            break;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub accent: ratatui::style::Color,
    pub text: ratatui::style::Color,
    pub muted: ratatui::style::Color,
    pub value: ratatui::style::Color,
    pub success: ratatui::style::Color,
    pub warning: ratatui::style::Color,
    pub border: ratatui::style::Color,
}

pub(crate) fn palette() -> Palette {
    use ratatui::style::Color;
    let theme = crate::components::ui::theme();
    let color = |rgb: colors::Rgb| {
        if theme.color {
            Color::Rgb(rgb.r, rgb.g, rgb.b)
        } else {
            Color::Reset
        }
    };
    Palette {
        accent: color(theme.colors.accent),
        text: color(theme.colors.name),
        muted: color(theme.colors.muted),
        value: color(theme.colors.value),
        success: color(theme.colors.ok),
        warning: color(theme.colors.warn),
        border: color(theme.colors.muted),
    }
}

#[cfg(test)]
mod tests {
    use super::PageMode;

    #[test]
    fn page_modes_separate_hosting_from_rendering() {
        assert_ne!(PageMode::Static, PageMode::Hybrid);
        assert_ne!(PageMode::Hybrid, PageMode::Interactive);
        assert_ne!(PageMode::Static, PageMode::Interactive);
    }
}
