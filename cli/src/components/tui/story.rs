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
enum Beat {
    Narration(String),
    Choice(ChoiceObjective),
}

#[derive(Clone, Debug)]
struct ChoiceObjective {
    prompt: String,
    options: Vec<String>,
    answer: usize,
    hint: String,
}

pub struct StoryPage {
    title: String,
    beats: Vec<Beat>,
    current: usize,
    selected: usize,
    scroll: u16,
    feedback: Option<bool>,
    palette: Palette,
}

impl StoryPage {
    pub fn new(title: impl Into<String>, markdown: &str) -> Result<Self, String> {
        let beats = parse_story(markdown)?;
        if beats.is_empty() {
            return Err(
                "a story chapter must contain at least one narration beat or objective".into(),
            );
        }
        Ok(Self {
            title: title.into(),
            beats,
            current: 0,
            selected: 0,
            scroll: 0,
            feedback: None,
            palette: palette(),
        })
    }

    pub fn validate(markdown: &str) -> Result<(), String> {
        let beats = parse_story(markdown)?;
        if beats.is_empty() {
            return Err(
                "a story chapter must contain at least one narration beat or objective".into(),
            );
        }
        Ok(())
    }

    /// A readable fallback for non-interactive terminals. The answer key and
    /// authoring metadata are intentionally omitted from this representation.
    pub fn plain_markdown(markdown: &str) -> String {
        let Ok(beats) = parse_story(markdown) else {
            return markdown.to_owned();
        };
        let mut output = String::new();
        for beat in beats {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            match beat {
                Beat::Narration(text) => output.push_str(&text),
                Beat::Choice(objective) => {
                    output.push_str("Objective: ");
                    output.push_str(&objective.prompt);
                    for (index, option) in objective.options.iter().enumerate() {
                        output.push_str(&format!("\n\n{}. {}", index + 1, option));
                    }
                }
            }
        }
        output
    }

    fn advance(&mut self) {
        if self.current + 1 < self.beats.len() {
            self.current += 1;
            self.selected = 0;
            self.scroll = 0;
            self.feedback = None;
        }
    }

    fn previous(&mut self) {
        if self.current > 0 {
            self.current -= 1;
            self.selected = 0;
            self.scroll = 0;
            self.feedback = None;
        }
    }
}

impl Page for StoryPage {
    fn mode(&self) -> PageMode {
        PageMode::Interactive
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(5),
                Constraint::Length(2),
            ])
            .split(frame.area());

        let progress = format!("Beat {} of {}", self.current + 1, self.beats.len());
        let header = Paragraph::new(Line::from(vec![
            Span::styled(
                self.title.clone(),
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   {progress}"),
                Style::default().fg(self.palette.muted),
            ),
        ]))
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(self.palette.border),
        );
        frame.render_widget(header, chunks[0]);

        match &self.beats[self.current] {
            Beat::Narration(markdown) => {
                let content = Paragraph::new(markdown_to_plain_text(markdown))
                    .block(
                        Block::default()
                            .title(" Story ")
                            .borders(Borders::ALL)
                            .border_style(self.palette.border),
                    )
                    .style(Style::default().fg(self.palette.text))
                    .wrap(Wrap { trim: true })
                    .scroll((self.scroll, 0));
                frame.render_widget(content, chunks[1]);
            }
            Beat::Choice(objective) => {
                let areas = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(4),
                        Constraint::Min(4),
                        Constraint::Length(3),
                    ])
                    .split(chunks[1]);

                let prompt = Paragraph::new(objective.prompt.clone())
                    .block(
                        Block::default()
                            .title(" Your objective ")
                            .borders(Borders::ALL)
                            .border_style(self.palette.accent),
                    )
                    .style(Style::default().fg(self.palette.text))
                    .wrap(Wrap { trim: true });
                frame.render_widget(prompt, areas[0]);

                let items: Vec<ListItem> = objective
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, option)| {
                        ListItem::new(Line::from(vec![
                            Span::styled(
                                format!("{}. ", index + 1),
                                Style::default().fg(self.palette.value),
                            ),
                            Span::raw(option.clone()),
                        ]))
                    })
                    .collect();
                let mut state = ListState::default();
                state.select(Some(
                    self.selected.min(objective.options.len().saturating_sub(1)),
                ));
                let list = List::new(items)
                    .block(
                        Block::default()
                            .title(" Choose an answer ")
                            .borders(Borders::ALL)
                            .border_style(self.palette.border),
                    )
                    .highlight_symbol("› ")
                    .highlight_style(
                        Style::default()
                            .fg(self.palette.accent)
                            .add_modifier(Modifier::BOLD),
                    );
                frame.render_stateful_widget(list, areas[1], &mut state);

                let feedback = match self.feedback {
                    Some(true) => Line::from(Span::styled(
                        "Correct! Press Enter to continue.",
                        Style::default().fg(self.palette.success),
                    )),
                    Some(false) => Line::from(Span::styled(
                        format!("Not quite. Hint: {}", objective.hint),
                        Style::default().fg(self.palette.warning),
                    )),
                    None => Line::from(Span::styled(
                        "Choose an answer, then press Enter to check it.",
                        Style::default().fg(self.palette.muted),
                    )),
                };
                frame.render_widget(Paragraph::new(feedback).wrap(Wrap { trim: true }), areas[2]);
            }
        }

        let footer_text = match &self.beats[self.current] {
            Beat::Narration(_) => "↑/↓ scroll   Enter/→ next beat   ← previous   q exit",
            Beat::Choice(_) => "↑/↓ choose   Enter check/continue   ← previous   q exit",
        };
        frame.render_widget(
            Paragraph::new(footer_text).style(Style::default().fg(self.palette.muted)),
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
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
            || (key.code == KeyCode::Char('c')
                && key
                    .modifiers
                    .contains(ratatui::crossterm::event::KeyModifiers::CONTROL))
        {
            return true;
        }

        let current_beat = self.beats[self.current].clone();
        match current_beat {
            Beat::Narration(_) => match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(2),
                KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(2),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(8),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(8),
                KeyCode::Enter | KeyCode::Right => self.advance(),
                KeyCode::Left => self.previous(),
                _ => {}
            },
            Beat::Choice(objective) => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    self.feedback = None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected = (self.selected + 1).min(objective.options.len() - 1);
                    self.feedback = None;
                }
                KeyCode::Enter => {
                    if self.feedback == Some(true) {
                        self.advance();
                    } else if self.selected == objective.answer {
                        self.feedback = Some(true);
                    } else {
                        self.feedback = Some(false);
                    }
                }
                KeyCode::Left => self.previous(),
                _ => {}
            },
        }
        false
    }
}

fn parse_story(markdown: &str) -> Result<Vec<Beat>, String> {
    let mut beats = Vec::new();
    let mut prose = Vec::new();
    let mut lines = markdown.lines();
    let mut code_fence: Option<(u8, usize)> = None;

    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let marker = trimmed.as_bytes().first().copied();
        if matches!(marker, Some(96 | 126)) {
            let marker = marker.unwrap_or_default();
            let width = trimmed
                .as_bytes()
                .iter()
                .take_while(|byte| **byte == marker)
                .count();
            if width >= 3 {
                match code_fence {
                    None => code_fence = Some((marker, width)),
                    Some((open, minimum)) if open == marker && width >= minimum => {
                        code_fence = None
                    }
                    Some(_) => {}
                }
                prose.push(line);
                continue;
            }
        }
        if code_fence.is_some() || line.trim() != ":::objective" {
            prose.push(line);
            continue;
        }

        let narration = prose.join("\n").trim().to_owned();
        if !narration.is_empty() {
            beats.push(Beat::Narration(narration));
        }
        prose.clear();

        let mut prompt = None;
        let mut answer = None;
        let mut hint = None;
        let mut options = Vec::new();
        let mut closed = false;

        for directive_line in lines.by_ref() {
            if directive_line.trim() == ":::" {
                closed = true;
                break;
            }
            let Some((key, value)) = directive_line.split_once(':') else {
                return Err(format!(
                    "invalid objective line '{directive_line}'; expected key: value"
                ));
            };
            let value = value.trim().trim_matches('"').to_owned();
            match key.trim() {
                "prompt" => prompt = Some(value),
                "answer" => {
                    answer = Some(value.parse::<usize>().map_err(|_| {
                        "objective answer must be a one-based option number".to_owned()
                    })?);
                }
                "hint" => hint = Some(value),
                "option" => options.push(value),
                unknown => return Err(format!("unknown objective field '{unknown}'")),
            }
        }

        if !closed {
            return Err("objective block is missing its closing ::: line".into());
        }
        let prompt = prompt.ok_or_else(|| "objective is missing prompt:".to_owned())?;
        let answer = answer.ok_or_else(|| "objective is missing answer:".to_owned())?;
        let hint = hint.unwrap_or_else(|| "Review the surrounding story and try again.".into());
        if options.len() < 2 {
            return Err("a choice objective needs at least two option: lines".into());
        }
        if answer == 0 || answer > options.len() {
            return Err(format!(
                "objective answer {answer} is outside the available option range 1..={}",
                options.len()
            ));
        }

        beats.push(Beat::Choice(ChoiceObjective {
            prompt,
            options,
            answer: answer - 1,
            hint,
        }));
    }

    let narration = prose.join("\n").trim().to_owned();
    if !narration.is_empty() {
        beats.push(Beat::Narration(narration));
    }
    Ok(beats)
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
mod tests {
    use super::{Beat, parse_story};

    #[test]
    fn parses_choice_objectives_between_markdown_beats() {
        let source = "# Chapter\n\nMira opens the ledger.\n\n:::objective\nprompt: What does she need?\nanswer: 2\nhint: Look at the title.\noption: A map\noption: A ledger\n:::\n\nThe steward nods.";
        let beats = parse_story(source).expect("valid story");
        assert_eq!(beats.len(), 3);
        assert!(matches!(&beats[0], Beat::Narration(_)));
        assert!(matches!(&beats[1], Beat::Choice(_)));
        assert!(matches!(&beats[2], Beat::Narration(_)));
    }

    #[test]
    fn plain_fallback_hides_answer_metadata_and_keeps_choices() {
        let source = "# Chapter\n\nA story beat.\n\n:::objective\nprompt: Pick one.\nanswer: 2\nhint: Think again.\noption: A\noption: B\n:::";
        let plain = super::StoryPage::plain_markdown(source);
        assert!(plain.contains("Objective: Pick one."));
        assert!(plain.contains("1. A"));
        assert!(plain.contains("2. B"));
        assert!(!plain.contains("answer: 2"));
        assert!(!plain.contains("Think again."));
    }

    #[test]
    fn rejects_choice_answer_outside_options() {
        let source = ":::objective\nprompt: Pick one.\nanswer: 3\noption: A\noption: B\n:::";
        assert!(parse_story(source).is_err());
    }
}
