use std::{
    fs,
    path::{Component, Path},
};

use diagnostics::{Error, Result};

use super::{
    engine::{Story, StoryState},
    save::StoryStore,
};

const REQUIRED_OBJECTIVES: &[&str] = &[
    "open-the-audit-chronicle",
    "build-audit-chronicle-view",
    "add-audit-chronicle-command",
    "persist-automod-execution",
    "build-automod-observatory-view",
    "add-automod-observatory-command",
    "persist-invitation-observations",
    "build-invitation-snapshot-job",
    "add-invitation-watch-view",
    "add-invitation-watch-command",
    "create-incident-ledger-schema",
    "build-incident-ledger-view",
    "build-incident-ledger-command",
    "build-watchtower-operational-view",
];

/// The only project files that the official Lantern Watch assembler exports.
/// This is intentionally an allowlist, not a generic project-copy facility.
const WATCH_FILES: &[&str] = &[
    "migrations/V2__audit_chronicle.surql",
    "migrations/V3__automod_observatory.surql",
    "migrations/V4__invitation_watch.surql",
    "migrations/V5__incident_ledger.surql",
    "migrations/V6__watchtower.surql",
    "migrations/V7__invitation_snapshots.surql",
    "events/guild_audit_log_entry_create.surql",
    "events/auto_moderation_action_execution.surql",
    "events/invite_create.surql",
    "events/invite_delete.surql",
    "events/guild_member_add.surql",
    "commands/audit.surql",
    "commands/automod.surql",
    "commands/invitation_watch.surql",
    "commands/incident.surql",
    "commands/watchtower.surql",
    "views/audit_chronicle.surql",
    "views/automod_observatory.surql",
    "views/invitation_watch.surql",
    "views/incident_ledger.surql",
    "views/watchtower.surql",
    "jobs/watchtower_snapshot.surql",
    "jobs/invitation_watch_snapshot.surql",
];

const README: &str = r#"# Lantern Watch

This is the official first-party Lantern Watch application assembled from a
completed Lantern Guild story playthrough.

## What is included

- Audit Chronicle: durable Discord audit-log observations.
- AutoMod Observatory: metadata-only AutoMod execution observations.
- Invitation Watch: invite lifecycle observations, aggregate joins, and permission-aware point-in-time invite snapshots.
- Incident Ledger: guild-scoped case files that reference source records.
- Watchtower: periodic durable inbox, outbox, and one-shot schedule summaries.

The Watch observes and explains. It does not ban, kick, timeout, revoke invites,
change AutoMod rules, or replace Discord's native moderation controls.

## Setup

1. Run distime login and select the guild this bot should serve.
2. Run distime lint and distime doctor.
3. Review command availability in Discord. Some operator commands have
   Manage Server as their default permission; private responses do not grant
   authorization.
4. Run distime run.

Invitation Watch snapshots run every 15 minutes and retain 30 days. Its
private report shows the latest access state; snapshots older than 30 minutes are marked stale.
Discord requires MANAGE_GUILD or VIEW_AUDIT_LOG to
list guild invites; MANAGE_GUILD includes Invite Metadata such as usage
counters. With list access alone, those counters remain unknown rather than
zero.

The Watchtower samples durable inbox, outbox, and one-shot schedule state every
five minutes. A Watchtower sample older than 15 minutes is marked stale. The
report cannot prove live Gateway connectivity, Discord intent/permission
delivery, or the complete in-memory recurring scheduler state. A missing or
stale sample is a coverage gap, not evidence that everything is healthy.

## Data and privacy

The project contains only the curated first-party Watch feature files. It does
not copy the source project's token, .env file, database, unrelated commands,
or other application data. Invitation codes, queue payloads, and internal
error strings are not part of the Watchtower report. The Incident Ledger
stores source references and human assessments rather than copying observer
payloads.
"#;

/// Assemble the official Watch into a fresh, inspectable project directory.
///
/// Only the fixed first-party file list is copied. The target must be a simple
/// new child directory; existing projects are never overwritten or merged.
pub async fn run(root: &Path, store: &StoryStore, story: &Story, destination: &Path) -> Result<()> {
    let name = validate_destination(destination)?;
    let destination_root = root.join(name);
    match fs::symlink_metadata(&destination_root) {
        Ok(_) => {
            return Err(Error::project(
                format!(
                    "destination '{}' already exists",
                    destination_root.display()
                ),
                "choose a new directory; Lantern Watch assembly never overwrites or merges an existing project",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(Error::internal(format!(
                "could not inspect assembly destination '{}': {error}",
                destination_root.display()
            )));
        }
    }

    let state = store
        .load_active(story)
        .map_err(|error| {
            Error::project(
                format!("could not load the completed Lantern Guild run: {error}"),
                "resume the story and verify the active save before assembling Lantern Watch",
            )
        })?
        .ok_or_else(|| {
            Error::project(
                "there is no active Lantern Guild playthrough to assemble",
                "complete the story first, then run distime story assemble <new-directory>",
            )
        })?;
    if !state.completed {
        return Err(Error::project(
            "Lantern Watch can only be assembled from a completed Lantern Guild playthrough",
            "complete the Watchtower, then reach a successful Lantern Guild ending before assembling the application",
        ));
    }
    validate_completed_path(story, &state)?;

    // Validate every allowlisted path before project inspection or objective
    // re-verification can read from a symlinked feature directory.
    for relative in WATCH_FILES {
        validate_watch_source(root, relative)?;
    }

    for objective_id in REQUIRED_OBJECTIVES {
        if !state.completed_objectives.contains(*objective_id) {
            return Err(Error::project(
                format!("the completed run is missing required Watch objective '{objective_id}'"),
                "finish and verify every core Watch objective before assembling the first-party application",
            ));
        }
        let objective = story.objective(objective_id).ok_or_else(|| {
            Error::internal(format!(
                "required Lantern Watch objective '{objective_id}' is missing from the bundled story"
            ))
        })?;
        match super::verify::evaluate(root, objective).await {
            super::verify::ObjectiveOutcome::Verified => {}
            super::verify::ObjectiveOutcome::NeedsWork(error)
            | super::verify::ObjectiveOutcome::Blocked(error) => return Err(error),
        }
    }

    // create_dir is exclusive: a concurrent creator cannot be overwritten.
    fs::create_dir(&destination_root).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::project(
                format!("destination '{}' already exists", destination_root.display()),
                "choose a new directory; Lantern Watch assembly never overwrites or merges an existing project",
            )
        } else {
            Error::internal(format!(
                "could not create assembly destination '{}': {error}",
                destination_root.display()
            ))
        }
    })?;

    let build_result = build_project(root, &destination_root).await;
    if let Err(error) = build_result {
        return match fs::remove_dir_all(&destination_root) {
            Ok(()) => Err(error),
            Err(cleanup) => Err(Error::internal(format!(
                "Lantern Watch assembly failed: {error}; the incomplete destination '{}' could not be removed: {cleanup}",
                destination_root.display()
            ))),
        };
    }

    crate::components::ui::ok("Assembled the official Lantern Watch.");
    crate::components::ui::note(&format!("Project: {}", destination_root.display()));
    crate::components::ui::note(&format!(
        "Next: cd {} && distime login && distime lint && distime doctor && distime run",
        name
    ));
    crate::components::ui::note(
        "The new project has its own configuration and database. No token, .env file, database, or unrelated source project files were copied.",
    );
    Ok(())
}

fn validate_completed_path(story: &Story, saved: &StoryState) -> Result<()> {
    story.validate_state(saved).map_err(|error| {
        Error::project(
            format!("the completed story save is not a valid route: {error}"),
            "replay the story from its beginning and reach a successful ending after the Watchtower without editing the save",
        )
    })
}

fn validate_watch_source(root: &Path, relative: &str) -> Result<()> {
    let relative_path = Path::new(relative);
    if relative_path.as_os_str().is_empty()
        || !relative_path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(Error::internal(format!(
            "the built-in Lantern Watch allowlist contains an unsafe path '{relative}'"
        )));
    }

    let mut current = root.to_path_buf();
    let mut components = relative_path.components().peekable();
    while let Some(component) = components.next() {
        current.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&current).map_err(|error| {
            Error::project(
                format!(
                    "required Lantern Watch source '{relative}' is missing or unreadable: {error}"
                ),
                format!("complete the corresponding Watch objective and create '{relative}'"),
            )
        })?;
        let is_final = components.peek().is_none();
        let valid_kind = if is_final {
            metadata.file_type().is_file()
        } else {
            metadata.file_type().is_dir()
        };
        if !valid_kind {
            let expected = if is_final {
                "regular file"
            } else {
                "ordinary directory"
            };
            return Err(Error::project(
                format!(
                    "required Lantern Watch source '{relative}' contains a symlink or non-{expected} path component"
                ),
                "replace symlinks and special files in every allowlisted path with ordinary project directories and .surql files",
            ));
        }
    }
    Ok(())
}

fn validate_destination(destination: &Path) -> Result<&str> {
    let mut components = destination.components();
    let Some(Component::Normal(name)) = components.next() else {
        return Err(Error::project(
            "assembly destination must be one simple relative directory name",
            "use a new child directory such as 'lantern-watch'; absolute paths, '.', '..', and nested paths are not accepted",
        ));
    };
    if components.next().is_some() {
        return Err(Error::project(
            "assembly destination cannot contain nested path components",
            "choose one new directory name inside the current project",
        ));
    }
    let Some(name) = name.to_str() else {
        return Err(Error::project(
            "assembly destination name is not valid UTF-8",
            "choose a simple lowercase directory name",
        ));
    };
    let valid = !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        });
    if !valid {
        return Err(Error::project(
            format!(
                "assembly destination '{name}' must use 1–32 lowercase letters, digits, '_' or '-'"
            ),
            "choose a simple lowercase directory name such as 'lantern-watch'",
        ));
    }
    Ok(name)
}

async fn build_project(source_root: &Path, destination_root: &Path) -> Result<()> {
    for directory in [
        "migrations",
        "commands",
        "views",
        "events",
        "jobs",
        "assets",
        "tests/commands",
    ] {
        fs::create_dir_all(destination_root.join(directory)).map_err(|error| {
            Error::internal(format!(
                "could not create assembled {directory}/ directory: {error}"
            ))
        })?;
    }

    crate::components::config::write(
        destination_root,
        &crate::components::config::ConfigFile {
            database: Some("data".into()),
            ..Default::default()
        },
    )?;
    fs::write(destination_root.join(".gitignore"), ".distime/\ndata/\n").map_err(|error| {
        Error::internal(format!("could not write assembled .gitignore: {error}"))
    })?;

    for relative in WATCH_FILES {
        let source = source_root.join(relative);
        let target = destination_root.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                Error::internal(format!("could not create '{}': {error}", parent.display()))
            })?;
        }
        fs::copy(&source, &target).map_err(|error| {
            Error::internal(format!(
                "could not copy Lantern Watch source '{relative}': {error}"
            ))
        })?;
    }
    fs::write(destination_root.join("README.md"), README)
        .map_err(|error| Error::internal(format!("could not write assembled README: {error}")))?;

    // Run exactly the same project inspection, migration, feature installation,
    // and typed API route resolution used by the normal Distime toolchain.
    let (mut units, inspect_errors) = manifest::project::inspect(destination_root);
    if !inspect_errors.is_empty() {
        return Err(Error::batch(inspect_errors));
    }
    let resolve_errors = manifest::project::resolve_apis(&mut units, destination_root).await;
    if !resolve_errors.is_empty() {
        return Err(Error::batch(resolve_errors));
    }
    let collision_errors = manifest::project::check_collisions(&units);
    if !collision_errors.is_empty() {
        return Err(Error::batch(collision_errors));
    }
    let unit = units.first().ok_or_else(|| {
        Error::internal("the assembled Lantern Watch did not produce an application unit")
    })?;
    if unit.commands.len() != 5
        || unit.routes.views.len() != 5
        || unit.api_routes.events.len() != 5
        || unit.api_routes.jobs.len() != 2
        || unit.api_routes.commands.len() != 8
    {
        return Err(Error::internal(format!(
            "the assembled Lantern Watch is incomplete: {} commands, {} views, {} events, {} jobs, and {} command routes were resolved",
            unit.commands.len(),
            unit.routes.views.len(),
            unit.api_routes.events.len(),
            unit.api_routes.jobs.len(),
            unit.api_routes.commands.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        REQUIRED_OBJECTIVES, WATCH_FILES, run, validate_completed_path, validate_destination,
    };
    use crate::commands::story::{engine::Story, save::StoryStore};
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_root(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "distime-story-assemble-{label}-{}-{nonce}",
            std::process::id()
        ))
    }

    fn export_assembled_fixture(source: &Path) {
        let Some(destination) = std::env::var_os("DISTIME_ASSEMBLY_ARTIFACT_DIR") else {
            return;
        };
        let destination = PathBuf::from(destination);
        assert!(
            !destination.exists(),
            "assembly artifact destination must be fresh: {}",
            destination.display()
        );
        copy_assembled_tree(source, &destination).unwrap_or_else(|error| {
            panic!(
                "could not export assembled Lantern Watch to '{}': {error}",
                destination.display()
            )
        });
    }

    fn export_route_project(source: &Path) {
        let Some(destination) = std::env::var_os("DISTIME_STORY_ROUTE_PROJECT_DIR") else {
            return;
        };
        let destination = PathBuf::from(destination);
        assert!(
            !destination.exists(),
            "route-playthrough project destination must be fresh: {}",
            destination.display()
        );
        copy_assembled_tree(source, &destination).unwrap_or_else(|error| {
            panic!(
                "could not export the verified Lantern Guild route project to '{}': {error}",
                destination.display()
            )
        });
    }

    fn copy_assembled_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let source_path = entry.path();
            let target_path = destination.join(entry.file_name());
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                copy_assembled_tree(&source_path, &target_path)?;
            } else if file_type.is_file() {
                fs::copy(&source_path, &target_path)?;
            } else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "unexpected special file in assembled output: {}",
                        source_path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    struct RemoveTreeOnDrop(PathBuf);

    impl Drop for RemoveTreeOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn completed_path_reconstructs_and_rejects_a_forged_story_flag() {
        let (story, report) = Story::bundled_with_simulation()
            .expect("bundled story and deterministic simulation should load");
        let ending = report
            .endings
            .iter()
            .find(|ending| ending.scene_id == "the-open-chronicle-ending")
            .expect("simulation should find the successful public-chronicle ending");
        let steps = report
            .witness_steps(&ending.witness)
            .expect("the successful ending should have a valid witness");
        let mut state = story.new_state("Ada");
        for step in steps {
            if let Some(objective) = story.current_objective(&state) {
                state.completed_objectives.insert(objective.id.clone());
            }
            story
                .choose(&mut state, &step.choice_id)
                .expect("the simulation witness should be a valid route");
        }
        assert!(
            state.completed,
            "the witness should reach the successful Lantern Guild ending"
        );
        for objective in REQUIRED_OBJECTIVES {
            assert!(
                state.completed_objectives.contains(*objective),
                "the Watchtower route should verify required objective '{objective}'"
            );
        }
        validate_completed_path(&story, &state)
            .expect("the saved route should reconstruct from the bundled graph");

        let mut forged = state.clone();
        let forged_flag = if forged.flags.contains_key("watchtower_focused_inbox") {
            "watchtower_focused_outbox"
        } else {
            "watchtower_focused_inbox"
        };
        forged.flags.insert(forged_flag.into(), true);
        assert!(
            validate_completed_path(&story, &forged).is_err(),
            "a save with a route flag not produced by its choices must not assemble"
        );
    }

    #[test]
    fn every_successful_finale_has_a_complete_replayable_watch_route() {
        let (story, report) =
            Story::bundled_with_simulation().expect("bundled story and simulation should load");
        for ending_id in [
            "the-open-chronicle-ending",
            "the-quiet-archive-ending",
            "the-many-lamps-ending",
        ] {
            let ending = report
                .endings
                .iter()
                .find(|ending| ending.scene_id == ending_id)
                .expect("each successful finale should have a simulator witness");
            let steps = report
                .witness_steps(&ending.witness)
                .expect("each successful finale should have a valid witness");
            let mut state = story.new_state("Ada");
            for step in steps {
                if let Some(objective) = story.current_objective(&state) {
                    state.completed_objectives.insert(objective.id.clone());
                }
                story
                    .choose(&mut state, &step.choice_id)
                    .expect("each final route should be legal");
            }
            assert!(
                state.completed,
                "'{ending_id}' should complete the playthrough"
            );
            for objective_id in REQUIRED_OBJECTIVES {
                assert!(
                    state.completed_objectives.contains(*objective_id),
                    "'{ending_id}' should contain required objective '{objective_id}'"
                );
            }
            validate_completed_path(&story, &state)
                .expect("each successful ending should pass canonical route validation");
        }
    }

    #[tokio::test]
    async fn every_choice_and_all_six_endings_replay_with_verified_objectives_and_callbacks() {
        use std::collections::BTreeSet;

        let root = temporary_root("route-walkthrough");
        let _cleanup = RemoveTreeOnDrop(root.clone());
        fs::create_dir_all(&root).expect("source project root should be created");
        super::super::verify::tests::write_complete_story_project(&root);

        let (story, report) =
            Story::bundled_with_simulation().expect("bundled story and simulation should load");
        assert_eq!(story.objectives.len(), 20);
        assert_eq!(report.choices.len(), 78);
        assert_eq!(report.endings.len(), 6);

        // A route checkpoint is only treated as verified after the exact same
        // project has passed every real story objective verifier.
        for objective in &story.objectives {
            super::super::verify::check(&root, objective)
                .await
                .unwrap_or_else(|error| {
                    panic!(
                        "objective '{}' ({}) failed on the complete reference project: {error:#?}",
                        objective.id, objective.check.kind
                    )
                });
        }
        // CI reuses this exact all-objectives-verified project for a real
        // player-facing TTY walkthrough of all six endings.
        export_route_project(&root);

        let verified_objectives: BTreeSet<_> = story
            .objectives
            .iter()
            .map(|objective| objective.id.as_str())
            .collect();
        assert_eq!(verified_objectives.len(), 20);

        // Replay the deterministic witness for every authored choice through
        // the same state transition and save validation used by the CLI.
        for coverage in &report.choices {
            let witness = coverage.witness.as_ref().unwrap_or_else(|| {
                panic!("choice '{}' has no reachable witness", coverage.choice_id)
            });
            let steps = report
                .witness_steps(witness)
                .unwrap_or_else(|error| panic!("choice witness is invalid: {error}"));
            assert!(
                !steps.is_empty(),
                "an authored choice witness must include its selected transition"
            );

            let mut state = story.new_state("Ada");
            for step in &steps {
                assert_eq!(
                    state.current_scene, step.from_scene,
                    "witness for '{}' must follow the current scene",
                    coverage.choice_id
                );
                if let Some(objective) = story.current_objective(&state) {
                    assert!(
                        verified_objectives.contains(objective.id.as_str()),
                        "route cannot cross unverified objective '{}'",
                        objective.id
                    );
                    story
                        .mark_current_objective_complete(&mut state)
                        .unwrap_or_else(|error| {
                            panic!(
                                "verified objective '{}' should advance: {error}",
                                objective.id
                            )
                        });
                }

                story
                    .choose(&mut state, &step.choice_id)
                    .unwrap_or_else(|error| {
                        panic!(
                            "choice '{}' on witness for '{}' should be selectable: {error}",
                            step.choice_id, coverage.choice_id
                        )
                    });
                assert_eq!(state.current_scene, step.to_scene);
                story.validate_state(&state).unwrap_or_else(|error| {
                    panic!(
                        "save state after '{}' should reconstruct: {error}",
                        step.choice_id
                    )
                });
            }

            let last = steps.last().unwrap();
            assert_eq!(last.choice_id, coverage.choice_id);
            assert_eq!(last.from_scene, coverage.scene_id);
            story
                .validate_state(&state)
                .unwrap_or_else(|error| panic!("choice witness save should remain valid: {error}"));
        }

        // The simulator keeps every unique scene/flag state in test builds.
        // Use that exhaustive set rather than the single deterministic witness
        // per choice; converging scenes can have more flag combinations than
        // those selected witnesses happen to demonstrate.
        let mut conditional_beats = 0usize;
        for scene in &story.scenes {
            let reachable_flags: Vec<_> = report
                .scene_flag_states
                .iter()
                .filter(|(scene_id, _)| scene_id == &scene.id)
                .map(|(_, flags)| flags)
                .collect();
            let expected_states = report
                .scenes
                .iter()
                .find(|coverage| coverage.scene_id == scene.id)
                .map(|coverage| coverage.reachable_states)
                .unwrap_or_default();
            assert_eq!(
                reachable_flags.len(),
                expected_states,
                "test flag coverage should include every reachable state for '{}'",
                scene.id
            );

            for beat in &scene.beats {
                let Some(condition) = beat.condition() else {
                    continue;
                };
                conditional_beats += 1;
                let matching_flags = reachable_flags
                    .iter()
                    .find(|flags| flags.contains(&condition.flag) == condition.value)
                    .unwrap_or_else(|| {
                        panic!(
                            "conditional callback in '{}' has no reachable state with {}={}",
                            scene.id, condition.flag, condition.value
                        )
                    });
                let mut visible_state = story.new_state("Ada");
                visible_state.current_scene = scene.id.clone();
                visible_state.flags = matching_flags
                    .iter()
                    .map(|flag| (flag.clone(), true))
                    .collect();
                assert!(
                    beat.visible(&visible_state),
                    "conditional callback in '{}' should render when '{}' matches",
                    scene.id,
                    condition.flag
                );

                if let Some(non_matching_flags) = reachable_flags
                    .iter()
                    .find(|flags| flags.contains(&condition.flag) != condition.value)
                {
                    let mut hidden_state = story.new_state("Ada");
                    hidden_state.current_scene = scene.id.clone();
                    hidden_state.flags = non_matching_flags
                        .iter()
                        .map(|flag| (flag.clone(), true))
                        .collect();
                    assert!(
                        !beat.visible(&hidden_state),
                        "conditional callback in '{}' must stay hidden when '{}' does not match",
                        scene.id,
                        condition.flag
                    );
                }
            }
        }
        assert!(conditional_beats > 0);

        // Finally persist and replay every ending, including the three earned
        // failures. Prior runs must remain byte-for-byte present after replay.
        let store = StoryStore::new(root.clone());
        let ending_ids = [
            "the-false-alarm",
            "the-quiet-ending",
            "the-festival-with-blind-spots",
            "the-open-chronicle-ending",
            "the-quiet-archive-ending",
            "the-many-lamps-ending",
        ];
        for ending_id in ending_ids {
            let ending = report
                .endings
                .iter()
                .find(|ending| ending.scene_id == ending_id)
                .unwrap_or_else(|| panic!("ending '{ending_id}' must be reachable"));
            let steps = report
                .witness_steps(&ending.witness)
                .unwrap_or_else(|error| panic!("ending '{ending_id}' witness is invalid: {error}"));
            let mut state = story.new_state("Ada");
            for step in &steps {
                if let Some(objective) = story.current_objective(&state) {
                    assert!(verified_objectives.contains(objective.id.as_str()));
                    story
                        .mark_current_objective_complete(&mut state)
                        .unwrap_or_else(|error| {
                            panic!("objective '{}' should verify: {error}", objective.id)
                        });
                }
                story
                    .choose(&mut state, &step.choice_id)
                    .unwrap_or_else(|error| panic!("ending '{ending_id}' route failed: {error}"));
                story.validate_state(&state).unwrap_or_else(|error| {
                    panic!("ending '{ending_id}' save is invalid: {error}")
                });
            }

            assert!(
                state.completed,
                "ending '{ending_id}' must complete the run"
            );
            assert_eq!(state.current_scene, ending_id);
            store
                .save(&state, &story)
                .unwrap_or_else(|error| panic!("ending '{ending_id}' should save: {error}"));
            assert_eq!(
                store.load_active(&story).unwrap(),
                Some(state.clone()),
                "the CLI save store should reload ending '{ending_id}'"
            );

            let previous_path = root
                .join(".distime/story/runs")
                .join(format!("{}.json", state.run_id));
            let previous_bytes =
                fs::read(&previous_path).expect("completed run should be present before replay");
            let previous = store
                .load_previous_run()
                .expect("completed run identity should remain readable")
                .expect("the active completed run should be available for replay");
            assert_eq!(previous.run_id, state.run_id);
            assert_eq!(previous.player_name, "Ada");

            let replay = story.new_state(&previous.player_name);
            store
                .save(&replay, &story)
                .expect("replay should create a fresh run");
            assert_ne!(replay.run_id, previous.run_id);
            assert_eq!(store.load_active(&story).unwrap(), Some(replay));
            assert_eq!(
                fs::read(&previous_path).expect("previous completed run should remain present"),
                previous_bytes,
                "replay must not rewrite or delete the completed run for '{ending_id}'"
            );
        }
    }

    #[tokio::test]
    async fn every_successful_ending_assembles_the_same_resolved_watch_project() {
        use std::collections::BTreeMap;

        let root = temporary_root("all-finales");
        let _cleanup = RemoveTreeOnDrop(root.clone());
        fs::create_dir_all(&root).expect("source project root should be created");
        super::super::verify::tests::write_complete_watch_project(&root);

        let (story, report) =
            Story::bundled_with_simulation().expect("bundled story and simulation should load");
        let store = StoryStore::new(root.clone());
        let mut baseline: Option<BTreeMap<String, Vec<u8>>> = None;

        for (index, ending_id) in [
            "the-open-chronicle-ending",
            "the-quiet-archive-ending",
            "the-many-lamps-ending",
        ]
        .into_iter()
        .enumerate()
        {
            let ending = report
                .endings
                .iter()
                .find(|ending| ending.scene_id == ending_id)
                .unwrap_or_else(|| panic!("the simulator should find '{ending_id}'"));
            let steps = report
                .witness_steps(&ending.witness)
                .unwrap_or_else(|error| {
                    panic!("'{ending_id}' should have a valid witness: {error}")
                });

            let mut state = story.new_state("Ada");
            for step in steps {
                if let Some(objective) = story.current_objective(&state) {
                    state.completed_objectives.insert(objective.id.clone());
                }
                story
                    .choose(&mut state, &step.choice_id)
                    .unwrap_or_else(|error| panic!("'{ending_id}' route should be legal: {error}"));
            }

            assert!(
                state.completed,
                "'{ending_id}' should complete the Lantern Guild playthrough"
            );
            assert_eq!(
                state.current_scene, ending_id,
                "the replayed witness should reach the requested successful ending"
            );
            for objective_id in REQUIRED_OBJECTIVES {
                assert!(
                    state.completed_objectives.contains(*objective_id),
                    "'{ending_id}' should include required Watch objective '{objective_id}'"
                );
            }
            validate_completed_path(&story, &state)
                .unwrap_or_else(|error| panic!("'{ending_id}' should be replay-valid: {error}"));

            store
                .save(&state, &story)
                .unwrap_or_else(|error| panic!("'{ending_id}' save should persist: {error}"));

            let destination = format!("lantern-watch-route-{index}");
            run(&root, &store, &story, Path::new(&destination))
                .await
                .unwrap_or_else(|error| panic!("'{ending_id}' Watch assembly failed: {error}"));

            let assembled = root.join(&destination);
            for relative in WATCH_FILES {
                assert!(
                    assembled.join(relative).is_file(),
                    "'{ending_id}' assembly is missing '{relative}'"
                );
            }
            assert_eq!(
                WATCH_FILES.len(),
                23,
                "the first-party Watch allowlist should remain an explicit 23-file contract"
            );

            let snapshot = WATCH_FILES
                .iter()
                .copied()
                .chain(["README.md", ".gitignore", ".distime/config.json"])
                .map(|relative| {
                    let bytes = fs::read(assembled.join(relative)).unwrap_or_else(|error| {
                        panic!("'{ending_id}' output file '{relative}' should be readable: {error}")
                    });
                    (relative.to_owned(), bytes)
                })
                .collect::<BTreeMap<_, _>>();

            if let Some(expected) = &baseline {
                assert_eq!(
                    &snapshot, expected,
                    "'{ending_id}' must assemble byte-identical Watch files and project scaffolding"
                );
            } else {
                baseline = Some(snapshot);
            }

            let (mut units, inspect_errors) = manifest::project::inspect(&assembled);
            assert!(
                inspect_errors.is_empty(),
                "'{ending_id}' assembled project inspection errors: {inspect_errors:#?}"
            );
            let resolve_errors = manifest::project::resolve_apis(&mut units, &assembled).await;
            assert!(
                resolve_errors.is_empty(),
                "'{ending_id}' assembled project resolution errors: {resolve_errors:#?}"
            );
            assert_eq!(
                units.len(),
                1,
                "'{ending_id}' should resolve one application unit"
            );
            assert_eq!(units[0].commands.len(), 5);
            assert_eq!(units[0].routes.views.len(), 5);
            assert_eq!(units[0].api_routes.events.len(), 5);
            assert_eq!(units[0].api_routes.jobs.len(), 2);
            assert_eq!(units[0].api_routes.commands.len(), 8);
        }
    }

    #[cfg(unix)]
    #[test]
    fn source_allowlist_rejects_symlinked_parent_directories() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("symlink-source");
        let outside = temporary_root("symlink-outside");
        fs::create_dir_all(&root).expect("source project root should be created");
        fs::create_dir_all(&outside).expect("outside directory should be created");
        fs::write(outside.join("event.surql"), "RETURN fn::distime::none();")
            .expect("outside feature should be written");
        symlink(&outside, root.join("events")).expect("source event directory should be symlinked");

        let error = super::validate_watch_source(&root, "events/event.surql")
            .expect_err("the allowlist must reject a symlinked parent directory");
        assert!(
            error
                .to_string()
                .contains("symlink or non-ordinary directory"),
            "unexpected symlink validation error: {error}"
        );

        fs::remove_dir_all(root).expect("source project should be removed");
        fs::remove_dir_all(outside).expect("outside directory should be removed");
    }

    #[test]
    fn assembly_accepts_only_one_simple_relative_directory() {
        assert_eq!(
            validate_destination(Path::new("lantern-watch")).unwrap(),
            "lantern-watch"
        );
        assert!(validate_destination(Path::new("../other")).is_err());
        assert!(validate_destination(Path::new("/tmp/watch")).is_err());
        assert!(validate_destination(Path::new("nested/watch")).is_err());
        assert!(validate_destination(Path::new(".")).is_err());
    }

    #[tokio::test]
    async fn completed_watch_assembles_all_first_party_features_without_copying_source_secrets() {
        let root = temporary_root("complete");
        let _cleanup = RemoveTreeOnDrop(root.clone());
        fs::create_dir_all(&root).expect("source project root should be created");
        super::super::verify::tests::write_complete_watch_project(&root);

        fs::create_dir_all(root.join("data")).expect("source data directory should be created");
        fs::create_dir_all(root.join(".distime"))
            .expect("source Distime config directory should be created");
        fs::create_dir_all(root.join("notes")).expect("source notes directory should be created");
        fs::write(root.join(".env"), "DISCORD_TOKEN=source-token-secret\n")
            .expect("source environment file should be written");
        fs::write(
            root.join(".distime/config.json"),
            r#"{"token":"source-config-token-secret","database":"data"}"#,
        )
        .expect("source configuration should be written");
        fs::write(root.join("data/source.db"), "source-database-sentinel")
            .expect("source database sentinel should be written");
        fs::write(
            root.join("notes/unrelated.txt"),
            "unrelated-project-sentinel",
        )
        .expect("unrelated project note should be written");

        let (story, report) =
            Story::bundled_with_simulation().expect("bundled story and simulation should load");
        let ending = report
            .endings
            .iter()
            .find(|ending| ending.scene_id == "the-open-chronicle-ending")
            .expect("the simulator should find the successful public-chronicle ending");
        let steps = report
            .witness_steps(&ending.witness)
            .expect("the Watchtower witness should be reconstructable");
        let mut state = story.new_state("Ada");
        for step in steps {
            if let Some(objective) = story.current_objective(&state) {
                state.completed_objectives.insert(objective.id.clone());
            }
            story
                .choose(&mut state, &step.choice_id)
                .expect("the deterministic witness should be a legal route");
        }
        assert!(
            state.completed,
            "the route should reach the successful Lantern Guild ending"
        );
        for objective_id in REQUIRED_OBJECTIVES {
            assert!(
                state.completed_objectives.contains(*objective_id),
                "the selected route should visit and complete '{objective_id}'"
            );
        }

        let store = StoryStore::new(root.clone());
        store
            .save(&state, &story)
            .expect("the completed story run should be persisted");
        run(&root, &store, &story, Path::new("lantern-watch"))
            .await
            .expect("a completed, verified Watch project should assemble successfully");

        let assembled = root.join("lantern-watch");
        assert!(assembled.is_dir(), "the new project directory should exist");
        for relative in WATCH_FILES {
            assert!(
                assembled.join(relative).is_file(),
                "the assembled Watch is missing '{relative}'"
            );
        }
        assert_eq!(
            WATCH_FILES.len(),
            23,
            "the first-party allowlist should remain an explicit 23-file contract"
        );
        assert!(assembled.join("README.md").is_file());
        assert!(assembled.join(".distime/config.json").is_file());

        let assembled_readme = fs::read_to_string(assembled.join("README.md"))
            .expect("the assembled operator README should be readable");
        assert!(
            assembled_readme.contains("Invitation Watch snapshots run every 15 minutes"),
            "the README should describe Invitation Watch snapshot cadence"
        );
        assert!(
            assembled_readme.contains("snapshots older than 30 minutes are marked stale"),
            "the README should describe Invitation Watch's thirty-minute stale threshold"
        );
        assert!(
            assembled_readme.contains("A Watchtower sample older than 15 minutes is marked stale"),
            "the README should describe Watchtower's fifteen-minute stale threshold"
        );
        assert_eq!(
            assembled_readme.matches("older than 15 minutes").count(),
            1,
            "the README should explain the Watchtower stale threshold exactly once"
        );
        assert_eq!(
            assembled_readme.matches("older than 30 minutes").count(),
            1,
            "the README should explain the Invitation Watch stale threshold exactly once"
        );

        let assembled_config = fs::read_to_string(assembled.join(".distime/config.json"))
            .expect("the new project config should be readable");
        assert!(
            !assembled_config.contains("source-config-token-secret"),
            "the source token must not be copied into the assembled config"
        );
        assert!(
            !assembled.join(".env").exists(),
            "the source .env file must not be copied"
        );
        assert!(
            !assembled.join("data").exists(),
            "the source database must not be copied or initialized during assembly"
        );
        assert!(
            !assembled.join(".distime/story").exists(),
            "the player's story save must not be copied into the Watch project"
        );
        assert!(
            !assembled.join("notes").exists(),
            "unrelated project files must not be copied"
        );

        // Assembly must leave every source secret and database byte untouched.
        assert_eq!(
            fs::read_to_string(root.join(".env")).unwrap(),
            "DISCORD_TOKEN=source-token-secret\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("data/source.db")).unwrap(),
            "source-database-sentinel"
        );
        assert_eq!(
            fs::read_to_string(root.join("notes/unrelated.txt")).unwrap(),
            "unrelated-project-sentinel"
        );

        // The output is an ordinary project; inspect and resolve it independently
        // after the assembler has already run its own validation pipeline.
        let (mut units, inspect_errors) = manifest::project::inspect(&assembled);
        assert!(
            inspect_errors.is_empty(),
            "assembled project inspection errors: {inspect_errors:#?}"
        );
        let resolve_errors = manifest::project::resolve_apis(&mut units, &assembled).await;
        assert!(
            resolve_errors.is_empty(),
            "assembled project resolution errors: {resolve_errors:#?}"
        );
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].commands.len(), 5);
        assert_eq!(units[0].routes.views.len(), 5);
        assert_eq!(units[0].api_routes.events.len(), 5);
        assert_eq!(units[0].api_routes.jobs.len(), 2);
        assert_eq!(units[0].api_routes.commands.len(), 8);

        // CI opts in to preserving this already-validated output so it can run
        // the actual CLI lint/doctor commands and publish the reviewed fixture.
        export_assembled_fixture(&assembled);

        fs::remove_dir_all(root).expect("temporary source project should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn assembler_rejects_symlinked_allowlisted_source_components() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("symlink-source");
        fs::create_dir_all(root.join("migrations"))
            .expect("ordinary allowlisted parent directory should be created");
        fs::create_dir_all(root.join("outside")).expect("outside directory should be created");
        fs::write(
            root.join("outside/V2__audit_chronicle.surql"),
            "-- outside sentinel",
        )
        .expect("outside source sentinel should be written");
        symlink(
            root.join("outside/V2__audit_chronicle.surql"),
            root.join(WATCH_FILES[0]),
        )
        .expect("allowlisted file symlink should be created");

        let file_error = super::validate_watch_source(&root, WATCH_FILES[0])
            .expect_err("an allowlisted source file symlink must be rejected");
        assert!(
            file_error.to_string().contains("symlink"),
            "unexpected file-symlink error: {file_error}"
        );

        fs::remove_file(root.join(WATCH_FILES[0])).expect("file symlink should be removed");
        fs::remove_dir(root.join("migrations"))
            .expect("ordinary migration directory should be removed");
        symlink(root.join("outside"), root.join("migrations"))
            .expect("allowlisted parent directory symlink should be created");

        let directory_error = super::validate_watch_source(&root, WATCH_FILES[0])
            .expect_err("an allowlisted parent-directory symlink must be rejected");
        assert!(
            directory_error.to_string().contains("symlink"),
            "unexpected directory-symlink error: {directory_error}"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn incomplete_story_cannot_assemble_a_watch_or_create_a_destination() {
        let root = temporary_root("incomplete");
        fs::create_dir_all(&root).expect("source project root should be created");
        let story = Story::bundled_with_simulation()
            .expect("bundled story should load")
            .0;
        let store = StoryStore::new(root.clone());
        let state = story.new_state("Ada");
        store
            .save(&state, &story)
            .expect("active incomplete run should save");

        let error = run(&root, &store, &story, Path::new("lantern-watch"))
            .await
            .expect_err("incomplete runs must not assemble the Watch");
        assert!(
            error.to_string().contains("completed Lantern Guild"),
            "unexpected assembly error: {error}"
        );
        assert!(!root.join("lantern-watch").exists());
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn existing_destination_is_never_overwritten() {
        let root = temporary_root("existing");
        fs::create_dir_all(root.join("lantern-watch"))
            .expect("existing destination should be created");
        fs::write(root.join("lantern-watch/keep.txt"), "keep")
            .expect("existing sentinel should be written");
        let story = Story::bundled_with_simulation()
            .expect("bundled story should load")
            .0;
        let store = StoryStore::new(root.clone());

        let error = run(&root, &store, &story, Path::new("lantern-watch"))
            .await
            .expect_err("existing destinations must not be overwritten");
        assert!(
            error.to_string().contains("already exists"),
            "unexpected existing-destination error: {error}"
        );
        assert_eq!(
            fs::read_to_string(root.join("lantern-watch/keep.txt"))
                .expect("existing sentinel should remain"),
            "keep"
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }
}
