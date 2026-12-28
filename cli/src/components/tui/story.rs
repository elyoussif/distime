use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use super::{Page, PageMode, Palette, palette};

#[derive(Clone, Debug)]
pub struct StoryChoice {
    pub id: String,
    pub label: String,
}

pub struct StoryScenePage {
    title: String,
    body: String,
    choices: Vec<StoryChoice>,
    waiting_for_objective: bool,
    selected: usize,
    confirmed: Option<usize>,
    palette: Palette,
}

impl StoryScenePage {
    pub fn new(
        title: impl Into<String>,
        markdown: &str,
        choices: Vec<StoryChoice>,
        waiting_for_objective: bool,
    ) -> Self {
        Self {
            title: title.into(),
            body: markdown_to_plain_text(markdown),
            choices,
            waiting_for_objective,
            selected: 0,
            confirmed: None,
            palette: palette(),
        }
    }

    pub fn confirmed_choice(&self) -> Option<&str> {
        self.confirmed
            .and_then(|index| self.choices.get(index))
            .map(|choice| choice.id.as_str())
    }
}

impl Page for StoryScenePage {
    fn mode(&self) -> PageMode {
        PageMode::Interactive
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Min(5),
                Constraint::Length(2),
            ])
            .split(frame.area());

        let heading = Paragraph::new(Line::from(vec![
            Span::styled(
                self.title.clone(),
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   The Lantern Guild",
                Style::default().fg(self.palette.muted),
            ),
        ]))
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(self.palette.border),
        );
        frame.render_widget(heading, chunks[0]);

        let story = Paragraph::new(self.body.clone())
            .block(
                Block::default()
                    .title(" Story ")
                    .borders(Borders::ALL)
                    .border_style(self.palette.border),
            )
            .style(Style::default().fg(self.palette.text))
            .wrap(Wrap { trim: true });
        frame.render_widget(story, chunks[1]);

        if self.choices.is_empty() {
            let (message, title, color) = if self.waiting_for_objective {
                (
                    "Complete the project objective and run 'distime story verify' to unlock the choices.",
                    " Objective required ",
                    self.palette.warning,
                )
            } else {
                (
                    "This scene has reached its ending.",
                    " The end ",
                    self.palette.success,
                )
            };
            let empty_state = Paragraph::new(message)
                .block(
                    Block::default()
                        .title(title)
                        .borders(Borders::ALL)
                        .border_style(self.palette.accent),
                )
                .style(Style::default().fg(color))
                .wrap(Wrap { trim: true });
            frame.render_widget(empty_state, chunks[2]);
        } else {
            let items: Vec<ListItem> = self
                .choices
                .iter()
                .enumerate()
                .map(|(index, choice)| {
                    ListItem::new(Line::from(vec![
                        Span::styled(
                            format!("{}. ", index + 1),
                            Style::default().fg(self.palette.value),
                        ),
                        Span::raw(choice.label.clone()),
                    ]))
                })
                .collect();
            let mut state = ListState::default();
            state.select(Some(
                self.selected.min(self.choices.len().saturating_sub(1)),
            ));
            let list = List::new(items)
                .block(
                    Block::default()
                        .title(" What will you do? ")
                        .borders(Borders::ALL)
                        .border_style(self.palette.accent),
                )
                .highlight_symbol("› ")
                .highlight_style(
                    Style::default()
                        .fg(self.palette.accent)
                        .add_modifier(Modifier::BOLD),
                );
            frame.render_stateful_widget(list, chunks[2], &mut state);
        }

        let footer = if self.choices.is_empty() && self.waiting_for_objective {
            "Complete the objective, then run 'distime story verify'   q leave story"
        } else if self.choices.is_empty() {
            "Enter continue   q leave story"
        } else {
            "↑/↓ choose   Enter confirm   q leave story"
        };
        frame.render_widget(
            Paragraph::new(footer).style(Style::default().fg(self.palette.muted)),
            chunks[3],
        );
    }

    fn handle_event(&mut self, event: ratatui::crossterm::event::Event) -> bool {
        use ratatui::crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};
        let ratatui::crossterm::event::Event::Key(key) = event else {
            return false;
        };
        if key.kind != KeyEventKind::Press {
            return false;
        }
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return true;
        }
        if self.choices.is_empty() {
            return !self.waiting_for_objective && key.code == KeyCode::Enter;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = (self.selected + 1).min(self.choices.len() - 1);
            }
            KeyCode::Enter => {
                self.confirmed = Some(self.selected);
                return true;
            }
            _ => {}
        }
        false
    }
}

fn markdown_to_plain_text(markdown: &str) -> String {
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

#[cfg(test)]
mod objective_checkpoint_tests {
    use super::{Page, StoryScenePage};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn objective_checkpoint_does_not_advance_on_enter() {
        let mut page =
            StoryScenePage::new("Watchhouse", "Project objective pending.", vec![], true);
        let enter = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            !page.handle_event(enter),
            "Enter must not close an objective checkpoint as though it were an ending"
        );
    }

    #[test]
    fn ending_scene_still_accepts_enter() {
        let mut page = StoryScenePage::new("The End", "The story is complete.", vec![], false);
        let enter = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            page.handle_event(enter),
            "ending scenes should retain their existing Enter-to-close behavior"
        );
    }
}
