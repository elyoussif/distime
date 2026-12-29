use std::{
    fs,
    path::{Component, Path},
};

use diagnostics::{Error, Result};

use super::{
    engine::Story,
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
];

const README: &str = r#"# Lantern Watch

This is the official first-party Lantern Watch application assembled from a
completed Lantern Guild story playthrough.

## What is included

- Audit Chronicle: durable Discord audit-log observations.
- AutoMod Observatory: metadata-only AutoMod execution observations.
- Invitation Watch: invite lifecycle observations and aggregate joins.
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

The Watchtower reports only durable work stored by this application. It cannot
prove live Gateway connectivity, Discord intent/permission delivery, or the
complete in-memory recurring scheduler state. A missing or stale sample is
reported as a coverage gap, not as evidence that everything is healthy.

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
pub async fn run(
    root: &Path,
    store: &StoryStore,
    _story: &Story,
    destination: &Path,
) -> Result<()> {
    let name = validate_destination(destination)?;
    let destination_root = root.join(name);
    match fs::symlink_metadata(&destination_root) {
        Ok(_) => {
            return Err(Error::project(
                format!("destination '{}' already exists", destination_root.display()),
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

    let state = store.load_active(_story).map_err(|error| {
        Error::project(
            format!("could not load the completed Lantern Guild run: {error}"),
            "resume the story and verify the active save before assembling Lantern Watch",
        )
    })?.ok_or_else(|| {
        Error::project(
            "there is no active Lantern Guild playthrough to assemble",
            "complete the story first, then run distime story assemble <new-directory>",
        )
    })?;
    if !state.completed {
        return Err(Error::project(
            "Lantern Watch can only be assembled from a completed Lantern Guild playthrough",
            "finish the Watchtower chapter and reach its ending before assembling the application",
        ));
    }
    for objective_id in REQUIRED_OBJECTIVES {
        if !state.completed_objectives.contains(*objective_id) {
            return Err(Error::project(
                format!("the completed run is missing required Watch objective '{objective_id}'"),
                "finish and verify every core Watch objective before assembling the first-party application",
            ));
        }
    }

    // Refuse links and special files. Assembly reads only ordinary feature files
    // from the active project and never follows a symlink outside its root.
    for relative in WATCH_FILES {
        let source = root.join(relative);
        let metadata = fs::symlink_metadata(&source).map_err(|error| {
            Error::project(
                format!("required Lantern Watch source '{relative}' is missing or unreadable: {error}"),
                format!("complete the corresponding Watch objective and create '{relative}'"),
            )
        })?;
        if !metadata.file_type().is_file() {
            return Err(Error::project(
                format!("required Lantern Watch source '{relative}' is not a regular file"),
                "replace symlinks or special files with ordinary .surql feature files before assembly",
            ));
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
            format!("assembly destination '{name}' must use 1–32 lowercase letters, digits, '_' or '-'"),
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
            Error::internal(format!("could not create assembled {directory}/ directory: {error}"))
        })?;
    }

    crate::components::config::write(
        destination_root,
        &crate::components::config::ConfigFile {
            database: Some("data".into()),
            ..Default::default()
        },
    )?;
    fs::write(destination_root.join(".gitignore"), ".distime/\ndata/\n")
        .map_err(|error| Error::internal(format!("could not write assembled .gitignore: {error}")))?;

    for relative in WATCH_FILES {
        let source = source_root.join(relative);
        let target = destination_root.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                Error::internal(format!("could not create '{}': {error}", parent.display()))
            })?;
        }
        fs::copy(&source, &target).map_err(|error| {
            Error::internal(format!("could not copy Lantern Watch source '{relative}': {error}"))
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
        || unit.api_routes.jobs.len() != 1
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
    use super::{run, validate_destination};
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

    #[test]
    fn assembly_accepts_only_one_simple_relative_directory() {
        assert_eq!(validate_destination(Path::new("lantern-watch")).unwrap(), "lantern-watch");
        assert!(validate_destination(Path::new("../other")).is_err());
        assert!(validate_destination(Path::new("/tmp/watch")).is_err());
        assert!(validate_destination(Path::new("nested/watch")).is_err());
        assert!(validate_destination(Path::new(".")).is_err());
    }

    #[tokio::test]
    async fn incomplete_story_cannot_assemble_a_watch_or_create_a_destination() {
        let root = temporary_root("incomplete");
        fs::create_dir_all(&root).expect("source project root should be created");
        let story = Story::bundled_with_simulation().expect("bundled story should load").0;
        let store = StoryStore::new(root.clone());
        let state = story.new_state("Ada");
        store.save(&state, &story).expect("active incomplete run should save");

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
        let story = Story::bundled_with_simulation().expect("bundled story should load").0;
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
