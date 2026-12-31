use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use super::{Page, PageMode, Palette, palette};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StorySceneContext {
    pub chapter_title: String,
    pub chapter_number: usize,
    pub chapter_count: usize,
    pub scene_number: usize,
    pub chapter_scene_count: usize,
    pub visited_scenes: usize,
    pub total_scenes: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoryBeat {
    Narration {
        markdown: String,
    },
    Dialogue {
        speaker: String,
        mood: Option<String>,
        markdown: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoryObjective {
    pub title: String,
    pub instructions: String,
    pub revealed_hints: Vec<String>,
    pub remaining_hints: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoryChoice {
    pub id: String,
    pub label: String,
}

pub struct StoryScenePage {
    context: StorySceneContext,
    title: String,
    beats: Vec<StoryBeat>,
    choices: Vec<StoryChoice>,
    objective: Option<StoryObjective>,
    ending: bool,
    revealed_beats: usize,
    choices_revealed: bool,
    selected: usize,
    body_scroll: u16,
    confirmed: Option<usize>,
    completed_ending: bool,
    palette: Palette,
}

impl StoryScenePage {
    pub fn new(
        context: StorySceneContext,
        title: impl Into<String>,
        beats: Vec<StoryBeat>,
        choices: Vec<StoryChoice>,
        objective: Option<StoryObjective>,
        ending: bool,
    ) -> Self {
        let revealed_beats = usize::from(!beats.is_empty());
        let page = Self {
            context,
            title: title.into(),
            beats,
            choices,
            objective,
            ending,
            revealed_beats,
            choices_revealed: false,
            selected: 0,
            body_scroll: 0,
            confirmed: None,
            completed_ending: false,
            palette: palette(),
        };
        page.trace_progress("ready", "-");
        page
    }

    pub fn confirmed_choice(&self) -> Option<&str> {
        self.confirmed
            .and_then(|index| self.choices.get(index))
            .map(|choice| choice.id.as_str())
    }

    pub fn completed_ending(&self) -> bool {
        self.completed_ending
    }

    fn trace_progress(&self, stage: &str, key: &str) {
        let Some(path) = std::env::var_os("DISTIME_TTY_TRACE_FILE") else {
            return;
        };
        let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        else {
            return;
        };
        use std::io::Write;
        let confirmed = self.confirmed_choice().unwrap_or("-");
        let visible_content = self
            .beats
            .iter()
            .take(self.revealed_beats)
            .map(|beat| match beat {
                StoryBeat::Narration { markdown } | StoryBeat::Dialogue { markdown, .. } => {
                    markdown.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
            .replace('\n', " ")
            .replace('\r', " ");
        let _ = writeln!(
            file,
            "{stage}: key={key}; scene={}; beats={}/{}; choices_revealed={}; selected={}; confirmed={confirmed}; content={visible_content}",
            self.title,
            self.revealed_beats,
            self.beats.len(),
            self.choices_revealed,
            self.selected,
        );
    }

    fn choices_are_interactive(&self) -> bool {
        self.choices_revealed && !self.choices.is_empty() && self.objective.is_none()
    }

    fn visible_story_text(&self) -> Text<'static> {
        let mut lines = Vec::new();

        for beat in self.beats.iter().take(self.revealed_beats) {
            match beat {
                StoryBeat::Narration { markdown } => {
                    lines.extend(markdown_to_lines(markdown, self.palette));
                }
                StoryBeat::Dialogue {
                    speaker,
                    mood,
                    markdown,
                } => {
                    let mut heading = vec![Span::styled(
                        speaker.clone(),
                        Style::default()
                            .fg(self.palette.accent)
                            .add_modifier(Modifier::BOLD),
                    )];
                    if let Some(mood) = mood {
                        heading.push(Span::styled(
                            format!("  {mood}"),
                            Style::default()
                                .fg(self.palette.muted)
                                .add_modifier(Modifier::ITALIC),
                        ));
                    }
                    lines.push(Line::from(heading));
                    for line in markdown_to_lines(markdown, self.palette) {
                        let mut spans = vec![Span::styled(
                            "  ▏",
                            Style::default()
                                .fg(self.palette.value)
                                .add_modifier(Modifier::BOLD),
                        )];
                        spans.extend(line.spans);
                        lines.push(Line::from(spans));
                    }
                }
            }
            if !lines.is_empty() {
                lines.push(Line::default());
            }
        }

        if self.choices_revealed
            && let Some(objective) = &self.objective
            && !objective.revealed_hints.is_empty()
        {
            lines.push(Line::from(Span::styled(
                "Guidance revealed",
                Style::default()
                    .fg(self.palette.warning)
                    .add_modifier(Modifier::BOLD),
            )));
            for (index, hint) in objective.revealed_hints.iter().enumerate() {
                lines.push(Line::from(Span::styled(
                    format!("Hint {}", index + 1),
                    Style::default()
                        .fg(self.palette.warning)
                        .add_modifier(Modifier::BOLD),
                )));
                lines.extend(markdown_to_lines(hint, self.palette));
                lines.push(Line::default());
            }
        }

        while lines
            .last()
            .is_some_and(|line: &Line<'static>| line.spans.is_empty())
        {
            lines.pop();
        }

        if lines.is_empty() {
            lines.push(Line::from(Span::styled(
                "A quiet moment. Press Enter to continue.",
                Style::default().fg(self.palette.muted),
            )));
        }

        Text::from(lines)
    }

    fn footer(&self) -> &'static str {
        if self.revealed_beats < self.beats.len() {
            "Enter next beat   ↑/↓ scroll   PgUp/PgDn scroll faster   q leave"
        } else if !self.choices_revealed && !self.ending {
            "Enter reveal choices   ↑/↓ scroll   PgUp/PgDn scroll faster   q leave"
        } else if self.objective.is_some() {
            "Objective pending: distime story hint for guidance · distime story verify when ready   q leave"
        } else if self.choices_are_interactive() {
            "↑/↓ choose   Enter confirm   PgUp/PgDn scroll   q leave"
        } else if self.ending {
            "Enter finish this story   q leave"
        } else {
            "No choices are currently available   q leave"
        }
    }

    fn render_action_panel(&mut self, frame: &mut Frame<'_>, area: ratatui::layout::Rect) {
        if self.choices_are_interactive() {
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
            frame.render_stateful_widget(list, area, &mut state);
            return;
        }

        if self.choices_revealed {
            if let Some(objective) = &self.objective {
                let content = vec![
                    Line::from(Span::styled(
                        objective.title.clone(),
                        Style::default()
                            .fg(self.palette.warning)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(objective.instructions.clone()),
                    Line::from(Span::styled(
                        if objective.remaining_hints > 0 {
                            format!(
                                "Hints: {} revealed · {} remaining (distime story hint for the next step)",
                                objective.revealed_hints.len(),
                                objective.remaining_hints
                            )
                        } else {
                            format!(
                                "Hints: {} revealed · no more authored hints",
                                objective.revealed_hints.len()
                            )
                        },
                        Style::default().fg(self.palette.value),
                    )),
                    Line::from(Span::styled(
                        "Run distime story verify when the objective is ready.",
                        Style::default().fg(self.palette.muted),
                    )),
                ];
                let panel = Paragraph::new(content)
                    .block(
                        Block::default()
                            .title(" Project objective ")
                            .borders(Borders::ALL)
                            .border_style(self.palette.warning),
                    )
                    .wrap(Wrap { trim: true });
                frame.render_widget(panel, area);
                return;
            }

            let (title, message, color) = if self.ending {
                (
                    " The end ",
                    "This scene has reached an ending. Press Enter to finish this run.",
                    self.palette.success,
                )
            } else {
                (
                    " Awaiting a choice ",
                    "No choices are currently available in this scene.",
                    self.palette.muted,
                )
            };
            let panel = Paragraph::new(message)
                .block(
                    Block::default()
                        .title(title)
                        .borders(Borders::ALL)
                        .border_style(self.palette.accent),
                )
                .style(Style::default().fg(color))
                .wrap(Wrap { trim: true });
            frame.render_widget(panel, area);
            return;
        }

        let prompt = if self.revealed_beats < self.beats.len() {
            "The story continues. Press Enter when you are ready for the next beat."
        } else if self.ending {
            "You have reached the end of this path. Press Enter to finish."
        } else {
            "The scene has unfolded. Press Enter to reveal the choices."
        };
        let panel = Paragraph::new(prompt)
            .block(
                Block::default()
                    .title(" Continue ")
                    .borders(Borders::ALL)
                    .border_style(self.palette.border),
            )
            .style(Style::default().fg(self.palette.muted))
            .wrap(Wrap { trim: true });
        frame.render_widget(panel, area);
    }
}

impl Page for StoryScenePage {
    fn mode(&self) -> PageMode {
        PageMode::Interactive
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let action_height = if self.choices_are_interactive() {
            6
        } else if self.choices_revealed && self.objective.is_some() {
            6
        } else {
            3
        };
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(4),
                Constraint::Length(action_height),
                Constraint::Length(1),
            ])
            .split(frame.area());

        let progress_slots = 12usize;
        let filled = if self.context.total_scenes == 0 {
            0
        } else {
            self.context
                .visited_scenes
                .saturating_mul(progress_slots)
                .checked_div(self.context.total_scenes)
                .unwrap_or(0)
                .min(progress_slots)
        };
        let progress_bar = format!(
            "{}{}",
            "━".repeat(filled),
            "─".repeat(progress_slots.saturating_sub(filled))
        );
        let heading = Paragraph::new(vec![
            Line::from(Span::styled(
                self.title.clone(),
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(vec![
                Span::styled(
                    format!(
                        "Chapter {:02}/{:02} · {} · Scene {}/{}",
                        self.context.chapter_number,
                        self.context.chapter_count,
                        self.context.chapter_title,
                        self.context.scene_number,
                        self.context.chapter_scene_count
                    ),
                    Style::default().fg(self.palette.muted),
                ),
                Span::raw("   "),
                Span::styled(
                    progress_bar,
                    Style::default()
                        .fg(self.palette.value)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        " {}/{}",
                        self.context.visited_scenes, self.context.total_scenes
                    ),
                    Style::default().fg(self.palette.muted),
                ),
            ]),
        ])
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(self.palette.border),
        );
        frame.render_widget(heading, chunks[0]);

        let story_block = Block::default()
            .title(format!(
                " Story · {}/{} beats ",
                self.revealed_beats,
                self.beats.len()
            ))
            .borders(Borders::ALL)
            .border_style(self.palette.border);
        let story_inner = story_block.inner(chunks[1]);
        let story_text = self.visible_story_text();
        let line_count = wrapped_text_height(&story_text, story_inner.width);
        let story = Paragraph::new(story_text)
            .block(story_block)
            .style(Style::default().fg(self.palette.text))
            .wrap(Wrap { trim: true });
        let max_scroll = line_count.saturating_sub(story_inner.height as usize);
        self.body_scroll = self
            .body_scroll
            .min(max_scroll.min(u16::MAX as usize) as u16);
        frame.render_widget(story.scroll((self.body_scroll, 0)), chunks[1]);
        // The route-acceptance harness uses this trace to verify that the
        // currently revealed story text reached the actual Ratatui render path.
        self.trace_progress("render", "-");

        self.render_action_panel(frame, chunks[2]);
        frame.render_widget(
            Paragraph::new(self.footer()).style(Style::default().fg(self.palette.muted)),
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
        self.trace_progress("before", &format!("{:?}", key.code));
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return true;
        }

        match key.code {
            KeyCode::PageUp => {
                self.body_scroll = self.body_scroll.saturating_sub(8);
            }
            KeyCode::PageDown => {
                self.body_scroll = self.body_scroll.saturating_add(8);
            }
            KeyCode::Up | KeyCode::Char('k') if self.choices_are_interactive() => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') if self.choices_are_interactive() => {
                self.selected = (self.selected + 1).min(self.choices.len().saturating_sub(1));
            }
            KeyCode::Up => {
                self.body_scroll = self.body_scroll.saturating_sub(1);
            }
            KeyCode::Down => {
                self.body_scroll = self.body_scroll.saturating_add(1);
            }
            KeyCode::Enter if self.revealed_beats < self.beats.len() => {
                self.revealed_beats += 1;
                self.body_scroll = 0;
            }
            KeyCode::Enter if !self.choices_revealed => {
                if self.ending && self.objective.is_none() && self.choices.is_empty() {
                    self.completed_ending = true;
                    self.trace_progress("after", &format!("{:?}", key.code));
                    return true;
                }
                self.choices_revealed = true;
                self.body_scroll = 0;
            }
            KeyCode::Enter if self.choices_are_interactive() => {
                self.confirmed = Some(self.selected);
                self.trace_progress("after", &format!("{:?}", key.code));
                return true;
            }
            KeyCode::Enter if self.ending && self.objective.is_none() => {
                self.completed_ending = true;
                self.trace_progress("after", &format!("{:?}", key.code));
                return true;
            }
            _ => {}
        }
        self.trace_progress("after", &format!("{:?}", key.code));
        false
    }
}

fn markdown_to_lines(markdown: &str, palette: Palette) -> Vec<Line<'static>> {
    let parser = Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let base = Style::default().fg(palette.text);
    let mut style_stack = vec![base];
    let mut lines = Vec::new();
    let mut current = Vec::new();

    for event in parser {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                flush_line(&mut lines, &mut current);
                push_blank(&mut lines);
                style_stack.push(
                    Style::default()
                        .fg(palette.accent)
                        .add_modifier(Modifier::BOLD),
                );
            }
            Event::End(TagEnd::Heading(_)) => {
                flush_line(&mut lines, &mut current);
                pop_style(&mut style_stack);
                push_blank(&mut lines);
            }
            Event::Start(Tag::Paragraph) => {
                flush_line(&mut lines, &mut current);
            }
            Event::End(TagEnd::Paragraph) => {
                flush_line(&mut lines, &mut current);
                push_blank(&mut lines);
            }
            Event::Start(Tag::Emphasis) => {
                let style = current_style(&style_stack).add_modifier(Modifier::ITALIC);
                style_stack.push(style);
            }
            Event::End(TagEnd::Emphasis) => {
                pop_style(&mut style_stack);
            }
            Event::Start(Tag::Strong) => {
                let style = current_style(&style_stack).add_modifier(Modifier::BOLD);
                style_stack.push(style);
            }
            Event::End(TagEnd::Strong) => {
                pop_style(&mut style_stack);
            }
            Event::Start(Tag::Strikethrough) => {
                let style = current_style(&style_stack).add_modifier(Modifier::CROSSED_OUT);
                style_stack.push(style);
            }
            Event::End(TagEnd::Strikethrough) => {
                pop_style(&mut style_stack);
            }
            Event::Start(Tag::Link { .. }) => {
                let style = current_style(&style_stack)
                    .fg(palette.value)
                    .add_modifier(Modifier::UNDERLINED);
                style_stack.push(style);
            }
            Event::End(TagEnd::Link) => {
                pop_style(&mut style_stack);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush_line(&mut lines, &mut current);
                push_blank(&mut lines);
                style_stack.push(
                    Style::default()
                        .fg(palette.value)
                        .add_modifier(Modifier::ITALIC),
                );
            }
            Event::End(TagEnd::CodeBlock) => {
                flush_line(&mut lines, &mut current);
                pop_style(&mut style_stack);
                push_blank(&mut lines);
            }
            Event::Start(Tag::Item) => {
                flush_line(&mut lines, &mut current);
                current.push(Span::styled(
                    "  • ",
                    Style::default()
                        .fg(palette.value)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            Event::End(TagEnd::Item) => {
                flush_line(&mut lines, &mut current);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_line(&mut lines, &mut current);
                style_stack.push(
                    Style::default()
                        .fg(palette.muted)
                        .add_modifier(Modifier::ITALIC),
                );
                current.push(Span::styled("  │ ", Style::default().fg(palette.value)));
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_line(&mut lines, &mut current);
                pop_style(&mut style_stack);
                push_blank(&mut lines);
            }
            Event::Text(value) => {
                current.push(Span::styled(value.to_string(), current_style(&style_stack)))
            }
            Event::Code(value) => current.push(Span::styled(
                value.to_string(),
                current_style(&style_stack)
                    .fg(palette.value)
                    .add_modifier(Modifier::ITALIC),
            )),
            Event::TaskListMarker(checked) => current.push(Span::styled(
                if checked { "☑ " } else { "☐ " },
                Style::default().fg(palette.value),
            )),
            Event::SoftBreak => current.push(Span::raw(" ")),
            Event::HardBreak => flush_line(&mut lines, &mut current),
            Event::Rule => {
                flush_line(&mut lines, &mut current);
                lines.push(Line::from(Span::styled(
                    "────────────────────────────────",
                    Style::default().fg(palette.border),
                )));
                push_blank(&mut lines);
            }
            _ => {}
        }
    }

    flush_line(&mut lines, &mut current);
    while lines
        .last()
        .is_some_and(|line: &Line<'static>| line.spans.is_empty())
    {
        lines.pop();
    }
    lines
}

fn wrapped_text_height(text: &Text<'_>, width: u16) -> usize {
    let width = usize::from(width.max(1));
    text.lines
        .iter()
        .map(|line| wrapped_line_height(line, width))
        .sum()
}

fn wrapped_line_height(line: &Line<'_>, width: usize) -> usize {
    let mut content = String::new();
    for span in &line.spans {
        content.push_str(span.content.as_ref());
    }
    if content.trim().is_empty() {
        return 1;
    }

    let mut rendered_lines = 1usize;
    let mut used_width = 0usize;
    for word in content.split_whitespace() {
        let word_width = Span::raw(word).width().max(1);
        if used_width == 0 {
            if word_width > width {
                let chunks = word_width.div_ceil(width);
                rendered_lines += chunks.saturating_sub(1);
                used_width = word_width % width;
                if used_width == 0 {
                    used_width = width;
                }
            } else {
                used_width = word_width;
            }
        } else if used_width + 1 + word_width <= width {
            used_width += 1 + word_width;
        } else {
            rendered_lines += 1;
            if word_width > width {
                let chunks = word_width.div_ceil(width);
                rendered_lines += chunks.saturating_sub(1);
                used_width = word_width % width;
                if used_width == 0 {
                    used_width = width;
                }
            } else {
                used_width = word_width;
            }
        }
    }
    rendered_lines
}

fn current_style(stack: &[Style]) -> Style {
    stack.last().copied().unwrap_or_default()
}

fn pop_style(stack: &mut Vec<Style>) {
    if stack.len() > 1 {
        stack.pop();
    }
}

fn flush_line(lines: &mut Vec<Line<'static>>, current: &mut Vec<Span<'static>>) {
    if !current.is_empty() {
        lines.push(Line::from(std::mem::take(current)));
    }
}

fn push_blank(lines: &mut Vec<Line<'static>>) {
    if lines.last().is_some_and(|line| !line.spans.is_empty()) {
        lines.push(Line::default());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Line, Page, StoryBeat, StoryChoice, StoryObjective, StorySceneContext, StoryScenePage,
        Text, wrapped_text_height,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
        crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers},
    };

    fn context() -> StorySceneContext {
        StorySceneContext {
            chapter_title: "A Place to Gather".into(),
            chapter_number: 1,
            chapter_count: 9,
            scene_number: 1,
            chapter_scene_count: 4,
            visited_scenes: 1,
            total_scenes: 19,
        }
    }

    #[test]
    fn wrapped_text_height_accounts_for_words_unicode_and_blank_lines() {
        let text = Text::from(vec![
            Line::raw("one two three"),
            Line::default(),
            Line::raw("🌙"),
        ]);
        assert_eq!(wrapped_text_height(&text, 5), 5);
    }

    #[test]
    fn renders_choice_and_objective_scenes_at_normal_and_compact_sizes() {
        let beats = vec![
            StoryBeat::Narration {
                markdown: "The Guild hall is warm again.\n\n**Mira** left a note.".into(),
            },
            StoryBeat::Dialogue {
                speaker: "Mira".into(),
                mood: Some("hopeful".into()),
                markdown: "We can build something worth remembering.".into(),
            },
        ];
        let choices = vec![StoryChoice {
            id: "enter".into(),
            label: "Step into the hall.".into(),
        }];
        let objective = StoryObjective {
            title: "Create the Guild Ledger".into(),
            instructions: "Add the ledger feature to the project.".into(),
            revealed_hints: Vec::new(),
            remaining_hints: 2,
        };

        for (width, height) in [(100, 32), (40, 14)] {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).expect("test terminal should initialize");

            let mut choice_page = StoryScenePage::new(
                context(),
                "The Guild Hall",
                beats.clone(),
                choices.clone(),
                None,
                false,
            );
            terminal
                .draw(|frame| choice_page.render(frame))
                .expect("story reader should render before choices are revealed");

            let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(!choice_page.handle_event(enter()));
            assert!(!choice_page.handle_event(enter()));
            terminal
                .draw(|frame| choice_page.render(frame))
                .expect("story reader should render its choice panel");

            let mut objective_page = StoryScenePage::new(
                context(),
                "The Watchhouse",
                beats.clone(),
                Vec::new(),
                Some(objective.clone()),
                false,
            );
            terminal
                .draw(|frame| objective_page.render(frame))
                .expect("story reader should render before its objective appears");
            assert!(!objective_page.handle_event(enter()));
            assert!(!objective_page.handle_event(enter()));
            terminal
                .draw(|frame| objective_page.render(frame))
                .expect("story reader should render the project objective panel");
        }
    }

    #[test]
    fn revealed_objective_hints_are_part_of_the_scrollable_story_text() {
        let mut page = StoryScenePage::new(
            context(),
            "Watchhouse",
            vec![StoryBeat::Narration {
                markdown: "The ledger waits.".into(),
            }],
            Vec::new(),
            Some(StoryObjective {
                title: "Create the ledger".into(),
                instructions: "Add the project feature.".into(),
                revealed_hints: vec!["Begin with the schema declaration.".into()],
                remaining_hints: 1,
            }),
            false,
        );

        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!page.handle_event(enter()));
        let text = page.visible_story_text();
        assert!(
            text.lines
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| span.content.contains("Begin with the schema declaration."))
        );
    }

    #[test]
    fn choices_remain_hidden_until_every_story_beat_has_been_revealed() {
        let mut page = StoryScenePage::new(
            context(),
            "The Guild Hall",
            vec![
                StoryBeat::Narration {
                    markdown: "Mira opens the door.".into(),
                },
                StoryBeat::Dialogue {
                    speaker: "Mira".into(),
                    mood: Some("earnest".into()),
                    markdown: "Come in. We have work to do.".into(),
                },
            ],
            vec![StoryChoice {
                id: "enter".into(),
                label: "Enter the hall.".into(),
            }],
            None,
            false,
        );

        assert_eq!(page.revealed_beats, 1);
        assert!(!page.choices_revealed);

        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!page.handle_event(enter()));
        assert_eq!(page.revealed_beats, 2);
        assert!(!page.choices_revealed);

        assert!(!page.handle_event(enter()));
        assert!(page.choices_revealed);
        assert!(page.confirmed_choice().is_none());
    }

    #[test]
    fn confirming_a_choice_requires_the_reveal_step() {
        let mut page = StoryScenePage::new(
            context(),
            "The Guild Hall",
            vec![StoryBeat::Narration {
                markdown: "The hall is quiet.".into(),
            }],
            vec![StoryChoice {
                id: "stay".into(),
                label: "Stay.".into(),
            }],
            None,
            false,
        );
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!page.handle_event(enter()));
        assert!(page.choices_revealed);
        assert!(page.confirmed_choice().is_none());
        assert!(page.handle_event(enter()));
        assert_eq!(page.confirmed_choice(), Some("stay"));
    }

    #[test]
    fn objectives_appear_only_after_the_dialogue_has_finished() {
        let mut page = StoryScenePage::new(
            context(),
            "Watchhouse",
            vec![
                StoryBeat::Narration {
                    markdown: "The lantern is dark.".into(),
                },
                StoryBeat::Dialogue {
                    speaker: "Orin".into(),
                    mood: None,
                    markdown: "We need a record.".into(),
                },
            ],
            Vec::new(),
            Some(StoryObjective {
                title: "Create the ledger".into(),
                instructions: "Add the project feature.".into(),
                revealed_hints: Vec::new(),
                remaining_hints: 2,
            }),
            false,
        );
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!page.handle_event(enter()));
        assert_eq!(page.revealed_beats, 2);
        assert!(!page.choices_revealed);
        assert!(!page.handle_event(enter()));
        assert!(page.choices_revealed);
        assert!(page.objective.is_some());
    }

    #[test]
    fn ending_scene_finishes_only_after_its_beats_are_read() {
        let mut page = StoryScenePage::new(
            context(),
            "The Quiet Ending",
            vec![StoryBeat::Narration {
                markdown: "The lantern is lowered.".into(),
            }],
            Vec::new(),
            None,
            true,
        );
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(page.handle_event(enter()));
        assert!(page.completed_ending());
    }

    #[test]
    fn objective_checkpoint_does_not_finish_when_enter_is_pressed() {
        let mut page = StoryScenePage::new(
            context(),
            "Watchhouse",
            vec![StoryBeat::Narration {
                markdown: "Project objective pending.".into(),
            }],
            Vec::new(),
            Some(StoryObjective {
                title: "Create the ledger".into(),
                instructions: "Add the project feature.".into(),
                revealed_hints: Vec::new(),
                remaining_hints: 2,
            }),
            false,
        );
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!page.handle_event(enter()));
        assert!(page.choices_revealed);
        assert!(!page.completed_ending());
    }
}
