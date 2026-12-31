mod assemble;
mod content;
mod engine;
mod save;
mod simulation;
mod verify;

use diagnostics::{Error, Result};
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

use crate::components::{self, tui};
use engine::{Story, StoryBeat, StoryState};
use save::StoryStore;
use simulation::{PathWitness, SimulationReport};

#[derive(clap::Subcommand)]
pub enum Action {
    /// Start a new Lantern Guild playthrough
    Begin {
        /// Name the villagers will use for your character
        #[arg(long)]
        name: Option<String>,
    },
    /// Continue the active playthrough
    Resume,
    /// Start a fresh playthrough while preserving previous runs
    Replay {
        /// Use a different character name for the new run
        #[arg(long)]
        name: Option<String>,
    },
    /// Inspect the active playthrough
    Status {
        /// Emit the complete story state as JSON
        #[arg(long)]
        json: bool,
    },
    /// Explore reachable story states and report path coverage
    Simulate {
        /// Emit the full simulation report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate the bundled Lantern Guild story
    Validate,
    /// Reveal the next optional hint for the current project objective
    Hint,
    /// Verify the current scene's project objective
    Verify,
    /// Assemble the official Lantern Watch into a new, inspectable project directory
    Assemble {
        /// New child directory to create; an existing directory is never overwritten
        directory: PathBuf,
    },
}

pub async fn run(action: Option<Action>) -> Result<()> {
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let store = StoryStore::new(root.clone());
    let (story, simulation) = store.load_story_with_simulation().map_err(|error| {
        Error::project(
            format!("could not compile the bundled Lantern Guild story: {error}"),
            "check the chapter/line diagnostic and correct the bundled Markdown source",
        )
    })?;
    if !matches!(&action, Some(Action::Simulate { .. })) {
        story
            .validate_simulation_report(&simulation)
            .map_err(|error| {
                Error::project(
                    format!("story validation failed: {error}"),
                    "run 'distime story simulate' to inspect reachable paths and coverage",
                )
            })?;
    }

    match action {
        None => match load_active(&store, &story)? {
            Some(state) => play(state, &store, &story),
            None => begin(None, &store, &story),
        },
        Some(Action::Begin { name }) => begin(name, &store, &story),
        Some(Action::Resume) => {
            let state = load_active(&store, &story)?.ok_or_else(|| {
                Error::project(
                    "there is no active story to resume",
                    "start one with 'distime story begin'",
                )
            })?;
            play(state, &store, &story)
        }
        Some(Action::Replay { name }) => replay(name, &store, &story),
        Some(Action::Status { json }) => status(json, &store, &story),
        Some(Action::Simulate { json }) => simulate(&story, &simulation, json),
        Some(Action::Validate) => {
            components::ui::ok("The bundled Lantern Guild story is valid.");
            components::ui::note(
                "Every reachable flag state has a way forward, every scene is reachable, and an ending can be reached.",
            );
            components::ui::note("Story source: bundled Markdown chapters in the Distime binary.");
            Ok(())
        }
        Some(Action::Hint) => reveal_current_hint(&store, &story),
        Some(Action::Verify) => verify_current_objective(&store, &story).await,
        Some(Action::Assemble { directory }) => {
            assemble::run(&root, &store, &story, &directory).await
        }
    }
}

fn begin(name: Option<String>, store: &StoryStore, story: &Story) -> Result<()> {
    if load_active(store, story)?.is_some() {
        return Err(Error::project(
            "a story run already exists",
            "continue it with 'distime story resume', or preserve it and start over with 'distime story replay'",
        ));
    }

    let player_name = resolve_player_name(name)?;
    let state = story.new_state(&player_name);
    save_state(store, &state, story)?;
    components::ui::note(&format!(
        "The Lantern Guild will remember you as {}.",
        state.player_name
    ));
    play(state, store, story)
}

fn replay(name: Option<String>, store: &StoryStore, story: &Story) -> Result<()> {
    let previous = store.load_previous_run().map_err(|error| {
        Error::project(
            format!("could not read the previous story run for replay: {error}"),
            "inspect .distime/story/active.json and its matching runs/<run-id>.json save before replaying",
        )
    })?;
    let player_name = match name {
        Some(name) => validate_player_name(&name)?,
        None => match previous.as_ref() {
            Some(previous) => previous.player_name.clone(),
            None => resolve_player_name(None)?,
        },
    };

    let state = story.new_state(&player_name);
    save_state(store, &state, story)?;
    if let Some(previous) = previous {
        components::ui::note(&format!(
            "Previous run {} is preserved in .distime/story/runs/.",
            previous.run_id
        ));
    }
    play(state, store, story)
}

fn load_active(store: &StoryStore, story: &Story) -> Result<Option<StoryState>> {
    store.load_active(story).map_err(|error| {
        Error::project(
            format!("could not load the active story: {error}"),
            "inspect .distime/story/ and restore a valid story save before continuing",
        )
    })
}

fn save_state(store: &StoryStore, state: &StoryState, story: &Story) -> Result<()> {
    store
        .save(state, story)
        .map_err(|error| Error::internal(format!("could not persist story progress: {error}")))
}

fn reveal_current_hint(store: &StoryStore, story: &Story) -> Result<()> {
    let mut state = load_active(store, story)?.ok_or_else(|| {
        Error::project(
            "there is no active story run",
            "start the Lantern Guild story with 'distime story begin'",
        )
    })?;
    if !story.is_compatible_with(&state) {
        return Err(Error::project(
            "the active save belongs to a different story content revision",
            "use 'distime story replay' to start a new run while preserving the older save",
        ));
    }

    let (objective_id, objective_title, hint_count) = story
        .current_objective(&state)
        .map(|objective| {
            (
                objective.id.clone(),
                objective.title.clone(),
                objective.hints.len(),
            )
        })
        .ok_or_else(|| {
            Error::project(
                "the current scene has no project objective",
                "continue the story until you reach a scene that assigns a project objective",
            )
        })?;
    if state.completed_objectives.contains(&objective_id) {
        return Err(Error::project(
            "the current project objective has already been verified",
            "continue the story; hints are only available while an objective is pending",
        ));
    }

    let Some(hint) = story.reveal_next_hint(&mut state).map_err(|error| {
        Error::project(error, "resume the story and inspect the current objective")
    })?
    else {
        if hint_count == 0 {
            components::ui::note(&format!("'{}' has no authored hints.", objective_title));
        } else {
            components::ui::note(&format!(
                "All {hint_count} hints for '{}' have already been revealed.",
                objective_title
            ));
        }
        return Ok(());
    };

    save_state(store, &state, story)?;
    components::ui::header(
        "story hint",
        &objective_title,
        &format!("Hint {} of {hint_count}", hint.level),
    );
    println!("{}", hint.markdown);
    components::ui::note(
        "This hint is saved to the current run. Use 'distime story resume' to see all revealed hints beside the objective.",
    );
    Ok(())
}

async fn verify_current_objective(store: &StoryStore, story: &Story) -> Result<()> {
    let mut state = load_active(store, story)?.ok_or_else(|| {
        Error::project(
            "there is no active story run",
            "start the Lantern Guild story with 'distime story begin'",
        )
    })?;
    if !story.is_compatible_with(&state) {
        return Err(Error::project(
            "the active save belongs to a different story content revision",
            "use 'distime story replay' to start a new run while preserving the older save",
        ));
    }

    let objective = story.current_objective(&state).ok_or_else(|| {
        Error::project(
            "the current scene has no project objective",
            "continue the story until you reach a scene that assigns a project objective",
        )
    })?;
    if state.completed_objectives.contains(&objective.id) {
        components::ui::ok(&format!(
            "Objective '{}' was already verified.",
            objective.title
        ));
        return Ok(());
    }

    match verify::evaluate(std::path::Path::new("."), objective).await {
        verify::ObjectiveOutcome::Verified => {}
        verify::ObjectiveOutcome::NeedsWork(error) => {
            components::ui::note(
                "This objective needs work: the project does not yet meet its acceptance conditions. Your story progress is safe; fix the reported issue and verify again.",
            );
            return Err(error);
        }
        verify::ObjectiveOutcome::Blocked(error) => {
            components::ui::note(
                "Objective verification is blocked by Distime or an external dependency. This is not a player failure, and the story will not judge or advance this objective. Resolve the issue and retry.",
            );
            return Err(error);
        }
    }
    story
        .mark_current_objective_complete(&mut state)
        .map_err(|error| {
            Error::internal(format!("could not record objective completion: {error}"))
        })?;
    save_state(store, &state, story)?;
    components::ui::ok(&format!("Objective '{}' verified.", objective.title));
    components::ui::note("Continue with 'distime story resume'.");
    Ok(())
}

fn resolve_player_name(name: Option<String>) -> Result<String> {
    match name {
        Some(name) => validate_player_name(&name),
        None => {
            if !io::stdin().is_terminal() {
                return Err(Error::project(
                    "starting the story needs a character name",
                    "run 'distime story begin --name <name>' from a non-interactive terminal",
                ));
            }
            print!("Before the journey begins, what should the villagers call you? ");
            io::stdout().flush().map_err(|error| {
                Error::internal(format!("could not prompt for a name: {error}"))
            })?;
            let mut name = String::new();
            io::stdin().read_line(&mut name).map_err(|error| {
                Error::internal(format!("could not read the character name: {error}"))
            })?;
            validate_player_name(&name)
        }
    }
}

fn validate_player_name(name: &str) -> Result<String> {
    let name = name.trim();
    let length = name.chars().count();
    if !(1..=32).contains(&length) || name.chars().any(char::is_control) {
        return Err(Error::project(
            "character names must contain 1–32 visible characters",
            "choose a short name without control characters",
        ));
    }
    Ok(name.to_owned())
}

fn play(mut state: StoryState, store: &StoryStore, story: &Story) -> Result<()> {
    if !story.is_compatible_with(&state) {
        return Err(Error::project(
            "the active save belongs to a different story version",
            "the story was edited in a save-incompatible way; use 'distime story replay' to start a new run while preserving the old one",
        ));
    }

    loop {
        let scene = story.scene(&state.current_scene).ok_or_else(|| {
            Error::internal(format!(
                "story scene '{}' does not exist",
                state.current_scene
            ))
        })?;
        let chapter = story.chapter(&scene.chapter_id).ok_or_else(|| {
            Error::internal(format!(
                "story scene '{}' references missing chapter '{}'",
                scene.id, scene.chapter_id
            ))
        })?;
        let chapter_number = story
            .chapters
            .iter()
            .position(|candidate| candidate.id == chapter.id)
            .map(|index| index + 1)
            .ok_or_else(|| Error::internal("the current story chapter is not indexed"))?;
        let scene_number = chapter
            .scene_ids
            .iter()
            .position(|scene_id| scene_id == &scene.id)
            .map(|index| index + 1)
            .ok_or_else(|| Error::internal("the current scene is not listed in its chapter"))?;

        let context = tui::StorySceneContext {
            chapter_title: chapter.title.clone(),
            chapter_number,
            chapter_count: story.chapters.len(),
            scene_number,
            chapter_scene_count: chapter.scene_ids.len(),
            visited_scenes: state.visited_scenes.len(),
            total_scenes: story.scenes.len(),
        };

        let mut visible_beats = Vec::new();
        let mut console_body = Vec::new();
        for beat in scene.beats.iter().filter(|beat| beat.visible(&state)) {
            let markdown = beat.markdown().replace("{player}", &state.player_name);
            match beat {
                StoryBeat::Narration { .. } => {
                    visible_beats.push(tui::StoryBeat::Narration {
                        markdown: markdown.clone(),
                    });
                    console_body.push(markdown);
                }
                StoryBeat::Dialogue { speaker, mood, .. } => {
                    let character = story.character(speaker).ok_or_else(|| {
                        Error::internal(format!(
                            "story dialogue references missing character '{speaker}'"
                        ))
                    })?;
                    visible_beats.push(tui::StoryBeat::Dialogue {
                        speaker: character.name.clone(),
                        mood: mood.clone(),
                        markdown: markdown.clone(),
                    });
                    let speaker_line = match mood {
                        Some(mood) => format!("**{}** _({mood})_", character.name),
                        None => format!("**{}**", character.name),
                    };
                    console_body.push(format!("{speaker_line}\n\n{markdown}"));
                }
            }
        }
        let mut console_body = console_body.join("\n\n");

        let pending_objective = story
            .current_objective(&state)
            .filter(|objective| !state.completed_objectives.contains(&objective.id));
        if let Some(objective) = pending_objective {
            console_body.push_str(&format!(
                "\n\nPROJECT OBJECTIVE: {}\n{}\n\nRun 'distime story hint' to reveal optional guidance one step at a time, then run 'distime story verify' after implementing it. The choices in this scene unlock when the project check passes.",
                objective.title, objective.instructions
            ));
            let revealed_count = state
                .revealed_hints
                .get(&objective.id)
                .copied()
                .unwrap_or(0) as usize;
            for hint in objective.hints.iter().take(revealed_count) {
                console_body.push_str(&format!("\n\nHINT {}:\n{}", hint.level, hint.markdown));
            }
        }
        let objective_view = pending_objective.map(|objective| {
            let revealed_count = state
                .revealed_hints
                .get(&objective.id)
                .copied()
                .unwrap_or(0) as usize;
            tui::StoryObjective {
                title: objective.title.clone(),
                instructions: objective.instructions.clone(),
                revealed_hints: objective
                    .hints
                    .iter()
                    .take(revealed_count)
                    .map(|hint| hint.markdown.clone())
                    .collect(),
                remaining_hints: objective.hints.len().saturating_sub(revealed_count),
            }
        });
        let available: Vec<_> = scene
            .choices
            .iter()
            .filter(|choice| choice.available(&state))
            .filter(|_| pending_objective.is_none())
            .collect();

        let (selected, completed_ending) = if tui::available() {
            let choices = available
                .iter()
                .map(|choice| tui::StoryChoice {
                    id: choice.id.clone(),
                    label: choice.label.clone(),
                })
                .collect();
            let mut page = tui::StoryScenePage::new(
                context,
                &scene.title,
                visible_beats,
                choices,
                objective_view,
                scene.ending,
            );
            tui::run(&mut page)
                .map_err(|error| Error::internal(format!("story terminal UI failed: {error}")))?;
            (
                page.confirmed_choice().map(str::to_owned),
                page.completed_ending(),
            )
        } else {
            (
                console_scene(
                    &scene.title,
                    &console_body,
                    &available,
                    pending_objective.is_some(),
                )?,
                scene.ending,
            )
        };

        if scene.ending && completed_ending {
            show_creator_epilogue(&state, story)?;
            components::ui::ok("This chapter of the Lantern Guild story has reached an ending.");
            components::ui::note(
                "Your decisions are saved. Use 'distime story replay' to explore another path.",
            );
            return Ok(());
        }

        let Some(choice_id) = selected else {
            return Ok(());
        };
        story
            .choose(&mut state, &choice_id)
            .map_err(|error| Error::internal(format!("could not apply story choice: {error}")))?;
        save_state(store, &state, story)?;
    }
}

fn show_creator_epilogue(state: &StoryState, story: &Story) -> Result<()> {
    let completed_watch = !story.objectives.is_empty()
        && story
            .objectives
            .iter()
            .all(|objective| state.completed_objectives.contains(&objective.id));
    let project_progress = if completed_watch {
        "You carried the Guild all the way to the Lantern Watch. You built a complete application with real features and operating tools. Your ending changed what the valley chose to remember; the useful work you built remains."
    } else {
        "You may not have reached the Watchtower or completed every objective in this run. That is all right. The work you did and the ideas you learned still belong to you. You can return to your project, finish what remains, or replay the journey."
    };
    let body = include_str!("EPILOGUE.md")
        .replace("{player}", &state.player_name)
        .replace("{project_progress}", project_progress);
    let title = "A Note Before You Go";

    if tui::available() {
        let chapter_number = story.chapters.len() + 1;
        let mut page = tui::StoryScenePage::new(
            tui::StorySceneContext {
                chapter_title: "A message from the creator".to_owned(),
                chapter_number,
                chapter_count: chapter_number,
                scene_number: 1,
                chapter_scene_count: 1,
                visited_scenes: state.visited_scenes.len() + 1,
                total_scenes: story.scenes.len() + 1,
            },
            title,
            body
                .split("\n\n")
                .map(str::trim)
                .filter(|paragraph| !paragraph.is_empty())
                .map(|paragraph| tui::StoryBeat::Narration {
                    markdown: paragraph.to_owned(),
                })
                .collect(),
            Vec::new(),
            None,
            true,
        );
        let rendered = tui::run(&mut page)
            .map_err(|error| Error::internal(format!("creator epilogue UI failed: {error}")))?;
        if rendered {
            return Ok(());
        }
    }

    let _ = console_scene(title, &body, &[], false)?;
    Ok(())
}

fn console_scene(
    title: &str,
    body: &str,
    choices: &[&engine::Choice],
    waiting_for_objective: bool,
) -> Result<Option<String>> {
    if !io::stdin().is_terminal() {
        return Err(Error::project(
            "the story needs an interactive terminal",
            "run 'distime story' from a terminal that accepts keyboard input",
        ));
    }

    components::ui::rule(title);
    println!("\n{body}\n");

    if choices.is_empty() && waiting_for_objective {
        components::ui::note(
            "This checkpoint is waiting for a verified project objective. Run 'distime story verify' after implementing it, then resume the story.",
        );
        return Ok(None);
    }

    if choices.is_empty() {
        print!("Press Enter to leave this scene: ");
        io::stdout()
            .flush()
            .map_err(|error| Error::internal(format!("could not write story prompt: {error}")))?;
        let mut ignored = String::new();
        io::stdin()
            .read_line(&mut ignored)
            .map_err(|error| Error::internal(format!("could not read story input: {error}")))?;
        return Ok(None);
    }

    for (index, choice) in choices.iter().enumerate() {
        println!("  {}. {}", index + 1, choice.label);
    }

    loop {
        print!("\nChoose 1–{} (or q to leave): ", choices.len());
        io::stdout()
            .flush()
            .map_err(|error| Error::internal(format!("could not write story prompt: {error}")))?;
        let mut input = String::new();
        let read = io::stdin()
            .read_line(&mut input)
            .map_err(|error| Error::internal(format!("could not read story input: {error}")))?;
        if read == 0 {
            return Ok(None);
        }
        let input = input.trim();
        if input.eq_ignore_ascii_case("q") {
            return Ok(None);
        }
        if let Ok(number) = input.parse::<usize>()
            && let Some(choice) = number.checked_sub(1).and_then(|index| choices.get(index))
        {
            return Ok(Some(choice.id.clone()));
        }
        components::ui::note("Choose one of the listed numbers, or q to leave the story.");
    }
}

fn simulate(story: &Story, report: &SimulationReport, json: bool) -> Result<()> {
    if json {
        let serialized = serde_json::to_string_pretty(report).map_err(|error| {
            Error::internal(format!("could not serialize the story simulation: {error}"))
        })?;
        println!("{serialized}");
        return Ok(());
    }

    components::ui::header(
        "story simulation",
        "The Lantern Guild",
        "Deterministic breadth-first exploration of reachable scene and flag states.",
    );
    components::ui::item(&format!(
        "States explored: {} / {}",
        report.explored_states, report.state_limit
    ));
    components::ui::item(&format!(
        "Available transitions explored: {}",
        report.explored_transitions
    ));
    components::ui::item(&format!(
        "Reachable scenes: {} / {}",
        report
            .scenes
            .iter()
            .filter(|scene| scene.reachable_states > 0)
            .count(),
        report.scenes.len()
    ));
    components::ui::item(&format!("Reachable endings: {}", report.endings.len()));

    components::ui::note("Scene coverage:");
    for scene in &report.scenes {
        let status = if scene.reachable_states == 0 {
            "unreachable".to_owned()
        } else {
            format!("{} reachable state(s)", scene.reachable_states)
        };
        components::ui::item(&format!("{}: {status}", scene.scene_id));
        if let Some(witness) = &scene.witness {
            components::ui::note(&format!("  witness: {}", format_witness(report, witness)));
        }
    }

    components::ui::note("Choice coverage:");
    for choice in &report.choices {
        components::ui::item(&format!(
            "{}/{}: available in {} state(s), locked in {} state(s)",
            choice.scene_id, choice.choice_id, choice.available_states, choice.locked_states
        ));
        if let Some(witness) = &choice.witness {
            components::ui::note(&format!("  witness: {}", format_witness(report, witness)));
        }
    }

    components::ui::note("Ending witnesses:");
    for ending in &report.endings {
        components::ui::item(&ending.scene_id);
        components::ui::note(&format!(
            "  witness: {}",
            format_witness(report, &ending.witness)
        ));
    }

    if !report.dead_ends.is_empty() {
        components::ui::note("Reachable dead ends:");
        for dead_end in &report.dead_ends {
            let flags = if dead_end.active_flags.is_empty() {
                "none".to_owned()
            } else {
                dead_end.active_flags.join(", ")
            };
            components::ui::item(&format!(
                "{} with active flags [{flags}]",
                dead_end.scene_id
            ));
            components::ui::note(&format!(
                "  witness: {}",
                format_witness(report, &dead_end.witness)
            ));
        }
    }

    if report.dead_ends.is_empty()
        && report.scenes.iter().all(|scene| scene.reachable_states > 0)
        && !report.endings.is_empty()
    {
        components::ui::ok(
            "Every scene is reachable, every reachable state can continue, and an ending is reachable.",
        );
    } else {
        components::ui::note(
            "The simulation found story paths that need attention. Run 'distime story validate' after fixing them.",
        );
    }

    let authored_endings = story.scenes.iter().filter(|scene| scene.ending).count();
    components::ui::item(&format!(
        "Ending coverage: {} / {authored_endings}",
        report.endings.len()
    ));
    Ok(())
}

fn format_witness(report: &SimulationReport, witness: &PathWitness) -> String {
    if witness.transitions == 0 {
        return "start scene".into();
    }
    if witness.transitions > 16 {
        return format!(
            "path #{} ({} transitions; use --json for the full path)",
            witness.node_id, witness.transitions
        );
    }
    report
        .witness_steps(witness)
        .map(|steps| {
            steps
                .iter()
                .map(|step| {
                    format!(
                        "{} --{}--> {}",
                        step.from_scene, step.choice_id, step.to_scene
                    )
                })
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .unwrap_or_else(|error| format!("invalid witness: {error}"))
}

fn status(json: bool, store: &StoryStore, story: &Story) -> Result<()> {
    let state = load_active(store, story)?.ok_or_else(|| {
        Error::project(
            "there is no active story run",
            "start the Lantern Guild story with 'distime story begin'",
        )
    })?;
    if !story.is_compatible_with(&state) {
        return Err(Error::project(
            "the active save belongs to a different story version",
            "use 'distime story replay' to start a new run while preserving the older save",
        ));
    }
    let scene = story
        .scene(&state.current_scene)
        .ok_or_else(|| Error::internal("the active story references a missing scene"))?;

    if json {
        let value = serde_json::json!({
            "story": "lantern-guild",
            "story_version": state.story_version,
            "run_id": state.run_id,
            "player_name": state.player_name,
            "current_scene": state.current_scene,
            "current_scene_title": scene.title,
            "visited_scenes": state.visited_scenes,
            "decisions": state.decisions,
            "flags": state.flags,
            "completed_objectives": state.completed_objectives,
            "revealed_hints": state.revealed_hints,
            "completed": state.completed,
            "created_at_unix_ms": state.created_at_unix_ms,
            "updated_at_unix_ms": state.updated_at_unix_ms,
            "completed_at_unix_ms": state.completed_at_unix_ms,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return Ok(());
    }

    components::ui::header(
        "story",
        "The Lantern Guild",
        "A village, an old kingdom, and the first steps toward a watch that remembers.",
    );
    components::ui::item(&format!("Character: {}", state.player_name));
    components::ui::item(&format!("Current scene: {}", scene.title));
    components::ui::item(&format!("Scenes visited: {}", state.visited_scenes.len()));
    components::ui::item(&format!("Decisions recorded: {}", state.decisions.len()));
    components::ui::item(&format!(
        "Project objectives completed: {}",
        state.completed_objectives.len()
    ));
    components::ui::item(&format!(
        "Progressive hints revealed: {}",
        state
            .revealed_hints
            .values()
            .map(|count| *count as usize)
            .sum::<usize>()
    ));
    if let Some(objective) = story.current_objective(&state) {
        components::ui::item(if state.completed_objectives.contains(&objective.id) {
            "Current project objective: verified"
        } else {
            "Current project objective: pending"
        });
    }
    components::ui::item(if state.completed {
        "Run status: ending reached"
    } else {
        "Run status: in progress"
    });
    components::ui::note("Continue with 'distime story resume'.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_player_name;

    #[test]
    fn player_names_are_trimmed_and_bounded() {
        assert_eq!(validate_player_name("  Ada  ").unwrap(), "Ada");
        assert!(validate_player_name("").is_err());
        assert!(validate_player_name("a".repeat(33).as_str()).is_err());
        assert!(validate_player_name("Ada\nMira").is_err());
    }
}
