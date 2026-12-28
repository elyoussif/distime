use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use super::{Page, PageMode, Palette, palette};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeAction {
    Story,
    Reference,
}

pub struct HomePage {
    selected: usize,
    action: Option<HomeAction>,
    palette: Palette,
}

impl HomePage {
    pub fn new() -> Self {
        Self {
            selected: 0,
            action: None,
            palette: palette(),
        }
    }

    pub fn action(&self) -> Option<HomeAction> {
        self.action
    }
}

impl Default for HomePage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for HomePage {
    fn mode(&self) -> PageMode {
        PageMode::Interactive
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(5),
                Constraint::Min(6),
                Constraint::Length(2),
            ])
            .split(frame.area());

        let heading = Paragraph::new(vec![
            Line::from(Span::styled(
                "DISTIME",
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "One application. One guild. Your next adventure starts here.",
                Style::default().fg(self.palette.muted),
            )),
        ])
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(self.palette.border),
        );
        frame.render_widget(heading, chunks[0]);

        let entries = [
            ListItem::new(Line::from(vec![
                Span::styled("Play the story", Style::default().fg(self.palette.text)),
                Span::styled(
                    "  ·  The Lantern Guild",
                    Style::default().fg(self.palette.muted),
                ),
            ])),
            ListItem::new(Line::from(vec![
                Span::styled("Open the reference", Style::default().fg(self.palette.text)),
                Span::styled(
                    "  ·  Concepts and API routes",
                    Style::default().fg(self.palette.muted),
                ),
            ])),
            ListItem::new(Span::styled(
                "Exit",
                Style::default().fg(self.palette.muted),
            )),
        ];
        let mut state = ListState::default();
        state.select(Some(self.selected));
        let menu = List::new(entries)
            .block(
                Block::default()
                    .title(" Get started ")
                    .borders(Borders::ALL)
                    .border_style(self.palette.border),
            )
            .highlight_symbol("› ")
            .highlight_style(
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            );
        frame.render_stateful_widget(menu, chunks[1], &mut state);

        let footer = Paragraph::new("↑/↓ navigate   Enter select   q exit")
            .style(Style::default().fg(self.palette.muted));
        frame.render_widget(footer, chunks[2]);
    }

    fn handle_event(&mut self, event: ratatui::crossterm::event::Event) -> bool {
        use ratatui::crossterm::event::{KeyCode, KeyEventKind};
        let ratatui::crossterm::event::Event::Key(key) = event else {
            return false;
        };
        if key.kind != KeyEventKind::Press {
            return false;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1).min(2),
            KeyCode::Enter => {
                self.action = match self.selected {
                    0 => Some(HomeAction::Story),
                    1 => Some(HomeAction::Reference),
                    _ => None,
                };
                return true;
            }
            KeyCode::Esc | KeyCode::Char('q') => return true,
            KeyCode::Char('c')
                if key
                    .modifiers
                    .contains(ratatui::crossterm::event::KeyModifiers::CONTROL) =>
            {
                return true;
            }
            KeyCode::Char('c')
                if key
                    .modifiers
                    .contains(ratatui::crossterm::event::KeyModifiers::CONTROL) =>
            {
                return true;
            }
            _ => {}
        }
        false
    }
}

pub struct DocumentPage {
    title: String,
    subtitle: String,
    body: String,
    palette: Palette,
}

impl DocumentPage {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, markdown: &str) -> Self {
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            body: markdown_to_plain_text(markdown),
            palette: palette(),
        }
    }
}

impl Page for DocumentPage {
    fn mode(&self) -> PageMode {
        PageMode::Static
    }

    fn viewport_height(&self) -> u16 {
        (self.body.lines().count() as u16 + 7).clamp(12, 30)
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(4), Constraint::Min(4)])
            .split(frame.area());

        let heading = Paragraph::new(vec![
            Line::from(Span::styled(
                self.title.clone(),
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                self.subtitle.clone(),
                Style::default().fg(self.palette.muted),
            )),
        ]);
        frame.render_widget(heading, chunks[0]);

        let content = Paragraph::new(self.body.clone())
            .block(
                Block::default()
                    .title(" Reference ")
                    .borders(Borders::ALL)
                    .border_style(self.palette.border),
            )
            .style(Style::default().fg(self.palette.text))
            .wrap(Wrap { trim: true });
        frame.render_widget(content, chunks[1]);
    }
}

fn markdown_to_plain_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    let parser = Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let mut output = String::new();
    for event in parser {
        match event {
            Event::Text(value) | Event::Code(value) => output.push_str(&value),
            Event::Start(Tag::Heading { .. }) => output.push_str("\n\n"),
            Event::End(TagEnd::Heading(_)) => output.push('\n'),
            Event::End(TagEnd::Paragraph) => output.push_str("\n\n"),
            Event::Start(Tag::Item) => output.push_str("\n  • "),
            Event::End(TagEnd::Item) => output.push('\n'),
            Event::Start(Tag::CodeBlock(_)) => output.push_str("\n"),
            Event::End(TagEnd::CodeBlock) => output.push_str("\n\n"),
            Event::SoftBreak => output.push(' '),
            Event::HardBreak => output.push('\n'),
            Event::Rule => output.push_str("\n────────────────────────\n"),
            _ => {}
        }
    }
    output.trim().to_owned()
}
