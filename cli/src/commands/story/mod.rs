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
use engine::{Story, StoryState, StoryBeat};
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
    /// Verify the current scene's project objective
    Verify,
}

pub async fn run(action: Option<Action>) -> Result<()> {
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let store = StoryStore::new(root);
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
        Some(Action::Verify) => verify_current_objective(&store, &story).await,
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
    let previous = load_active(store, story)?;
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

    verify::check(std::path::Path::new("."), objective).await?;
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

        let mut body = scene
            .beats
            .iter()
            .filter(|beat| beat.visible(&state))
            .map(|beat| {
                let markdown = beat.markdown().replace("{player}", &state.player_name);
                match beat {
                    StoryBeat::Narration { .. } => Ok(markdown),
                    StoryBeat::Dialogue { speaker, mood, .. } => {
                        let character = story.character(speaker).ok_or_else(|| {
                            Error::internal(format!(
                                "story dialogue references missing character '{speaker}'"
                            ))
                        })?;
                        Ok(match mood {
                            Some(mood) => format!(
                                "**{}** _({mood})_\n\n{markdown}",
                                character.name
                            ),
                            None => format!("**{}**\n\n{markdown}", character.name),
                        })
                    }
                }
            })
            .collect::<Result<Vec<_>>>()?
            .join("\n\n");
        let pending_objective = story
            .current_objective(&state)
            .filter(|objective| !state.completed_objectives.contains(&objective.id));
        if let Some(objective) = pending_objective {
            body.push_str(&format!(
                "\n\nPROJECT OBJECTIVE: {}\n{}\n\nRun 'distime story verify' after implementing it. The choices in this scene unlock when the project check passes.",
                objective.title, objective.instructions
            ));
        }
        let available: Vec<_> = scene
            .choices
            .iter()
            .filter(|choice| choice.available(&state))
            .filter(|_| pending_objective.is_none())
            .collect();

        let selected = if tui::available() {
            let choices = available
                .iter()
                .map(|choice| tui::StoryChoice {
                    id: choice.id.clone(),
                    label: choice.label.clone(),
                })
                .collect();
            let mut page =
                tui::StoryScenePage::new(&scene.title, &body, choices, pending_objective.is_some());
            tui::run(&mut page)
                .map_err(|error| Error::internal(format!("story terminal UI failed: {error}")))?;
            page.confirmed_choice().map(str::to_owned)
        } else {
            console_scene(&scene.title, &body, &available, pending_objective.is_some())?
        };

        if scene.ending {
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
