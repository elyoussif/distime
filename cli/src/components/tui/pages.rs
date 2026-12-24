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
    Guide,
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
                Span::styled("Read the guide", Style::default().fg(self.palette.text)),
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
                    0 => Some(HomeAction::Guide),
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

#[derive(Clone)]
pub struct GuideEntry {
    pub slug: String,
    pub title: String,
    pub summary: String,
}

pub struct GuideIndexPage {
    entries: Vec<GuideEntry>,
    selected: usize,
    selected_slug: Option<String>,
    palette: Palette,
}

impl GuideIndexPage {
    pub fn new(entries: Vec<GuideEntry>) -> Self {
        Self {
            entries,
            selected: 0,
            selected_slug: None,
            palette: palette(),
        }
    }

    pub fn selected_slug(&self) -> Option<&str> {
        self.selected_slug.as_deref()
    }
}

impl Page for GuideIndexPage {
    fn mode(&self) -> PageMode {
        PageMode::Hybrid
    }

    fn viewport_height(&self) -> u16 {
        (self.entries.len() as u16 + 8).clamp(12, 28)
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(3),
                Constraint::Length(2),
            ])
            .split(frame.area());

        let heading = Paragraph::new(vec![
            Line::from(Span::styled(
                "The Lantern Guild",
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "Choose an episode. Your place in the story begins here.",
                Style::default().fg(self.palette.muted),
            )),
        ]);
        frame.render_widget(heading, chunks[0]);

        let items: Vec<ListItem> = self
            .entries
            .iter()
            .map(|chapter| {
                ListItem::new(vec![
                    Line::from(Span::styled(
                        chapter.title.clone(),
                        Style::default().fg(self.palette.text),
                    )),
                    Line::from(Span::styled(
                        format!("{}  ·  {}", chapter.slug, chapter.summary),
                        Style::default().fg(self.palette.muted),
                    )),
                ])
            })
            .collect();
        let mut state = ListState::default();
        if !self.entries.is_empty() {
            state.select(Some(self.selected.min(self.entries.len() - 1)));
        }
        let list = List::new(items)
            .block(
                Block::default()
                    .title(" Chapters ")
                    .borders(Borders::ALL)
                    .border_style(self.palette.border),
            )
            .highlight_symbol("› ")
            .highlight_style(
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            );
        frame.render_stateful_widget(list, chunks[1], &mut state);

        frame.render_widget(
            Paragraph::new("↑/↓ choose   Enter open episode   Esc return")
                .style(Style::default().fg(self.palette.muted)),
            chunks[2],
        );
    }

    fn handle_event(&mut self, event: ratatui::crossterm::event::Event) -> bool {
        use ratatui::crossterm::event::{KeyCode, KeyEventKind};
        let ratatui::crossterm::event::Event::Key(key) = event else {
            return false;
        };
        if key.kind != KeyEventKind::Press {
            return false;
        }
        if self.entries.is_empty() {
            return matches!(key.code, KeyCode::Esc | KeyCode::Char('q'));
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = (self.selected + 1).min(self.entries.len() - 1)
            }
            KeyCode::Enter => {
                self.selected_slug = self
                    .entries
                    .get(self.selected)
                    .map(|item| item.slug.clone());
                return true;
            }
            KeyCode::Esc | KeyCode::Char('q') => return true,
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
