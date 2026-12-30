use super::engine::{Story, StoryState};
use super::simulation::SimulationReport;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const STORE_SCHEMA_VERSION: u32 = 1;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ActivePointer {
    schema_version: u32,
    run_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviousRun {
    pub run_id: String,
    pub player_name: String,
}

pub struct StoryStore {
    root: PathBuf,
}

impl StoryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn load_story(&self) -> Result<Story, String> {
        let (story, report) = self.load_story_with_simulation()?;
        story.validate_simulation_report(&report)?;
        Ok(story)
    }

    pub fn load_story_with_simulation(&self) -> Result<(Story, SimulationReport), String> {
        ensure_story_directories(&self.root)?;
        Story::bundled_with_simulation()
    }

    pub fn load_active(&self, story: &Story) -> Result<Option<StoryState>, String> {
        let Some((run_id, save_bytes)) = self.read_active_save()? else {
            return Ok(None);
        };
        let state: StoryState = serde_json::from_slice(&save_bytes)
            .map_err(|error| format!("the active story save is invalid: {error}"))?;

        if state.schema_version != 1 || state.run_id != run_id {
            return Err("the active story save uses an unsupported schema or run ID".into());
        }
        story
            .validate_state(&state)
            .map_err(|error| format!("the active story save is inconsistent: {error}"))?;

        Ok(Some(state))
    }

    /// Read only the identity needed to start a fresh run while preserving an
    /// active save from an older story content revision.
    ///
    /// This deliberately does not validate the old state against the current
    /// story graph; normal resume/status/verify paths remain strict.
    pub fn load_previous_run(&self) -> Result<Option<PreviousRun>, String> {
        let Some((run_id, save_bytes)) = self.read_active_save()? else {
            return Ok(None);
        };
        let state: StoryState = serde_json::from_slice(&save_bytes)
            .map_err(|error| format!("the previous story save is invalid: {error}"))?;
        if state.schema_version != 1 || state.run_id != run_id {
            return Err("the previous story save uses an unsupported schema or run ID".into());
        }

        let name_length = state.player_name.chars().count();
        if !(1..=32).contains(&name_length) || state.player_name.chars().any(char::is_control) {
            return Err("the previous story save has an invalid player name".into());
        }

        Ok(Some(PreviousRun {
            run_id,
            player_name: state.player_name,
        }))
    }

    fn read_active_save(&self) -> Result<Option<(String, Vec<u8>)>, String> {
        let distime_dir = self.root.join(".distime");
        if !real_directory_exists(&distime_dir)? {
            return Ok(None);
        }
        let story_dir = distime_dir.join("story");
        if !real_directory_exists(&story_dir)? {
            return Ok(None);
        }

        let active_path = story_dir.join("active.json");
        let Some(active_bytes) = read_regular_file(&active_path)? else {
            return Ok(None);
        };
        let pointer: ActivePointer = serde_json::from_slice(&active_bytes)
            .map_err(|error| format!("the active story pointer is invalid: {error}"))?;
        if pointer.schema_version != STORE_SCHEMA_VERSION || !valid_run_id(&pointer.run_id) {
            return Err("the active story pointer uses an unsupported schema or run ID".into());
        }

        let runs_dir = story_dir.join("runs");
        if !real_directory_exists(&runs_dir)? {
            return Err("the active story's runs directory is missing".into());
        }
        let save_path = runs_dir.join(format!("{}.json", pointer.run_id));
        let Some(save_bytes) = read_regular_file(&save_path)? else {
            return Err(format!(
                "the active story save for run '{}' is missing",
                pointer.run_id
            ));
        };

        Ok(Some((pointer.run_id, save_bytes)))
    }

    pub fn save(&self, state: &StoryState, story: &Story) -> Result<(), String> {
        if !valid_run_id(&state.run_id) {
            return Err("refusing to save a story state with an invalid run ID".into());
        }
        story
            .validate_state(state)
            .map_err(|error| format!("refusing to save an inconsistent story state: {error}"))?;

        let (story_dir, runs_dir) = ensure_story_directories(&self.root)?;
        let save_path = runs_dir.join(format!("{}.json", state.run_id));
        let save_bytes = serde_json::to_vec_pretty(state)
            .map_err(|error| format!("could not serialize the story save: {error}"))?;
        atomic_write(&save_path, &save_bytes)?;

        let pointer = ActivePointer {
            schema_version: STORE_SCHEMA_VERSION,
            run_id: state.run_id.clone(),
        };
        let pointer_bytes = serde_json::to_vec_pretty(&pointer)
            .map_err(|error| format!("could not serialize the active story pointer: {error}"))?;
        atomic_write(&story_dir.join("active.json"), &pointer_bytes)
    }
}

fn valid_run_id(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

fn real_directory_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err(format!(
            "{} must be a real directory, not a symbolic link or special file",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("could not inspect {}: {error}", path.display())),
    }
}

fn ensure_real_directory(path: &Path) -> Result<(), String> {
    if !real_directory_exists(path)? {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!("could not create {}: {error}", path.display()));
            }
        }
    }
    if !real_directory_exists(path)? {
        return Err(format!("{} is not a real directory", path.display()));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not secure {}: {error}", path.display()))?;
    }
    Ok(())
}

fn ensure_story_directories(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let distime_dir = root.join(".distime");
    let story_dir = distime_dir.join("story");
    let runs_dir = story_dir.join("runs");
    ensure_real_directory(&distime_dir)?;
    ensure_real_directory(&story_dir)?;
    ensure_real_directory(&runs_dir)?;

    Ok((story_dir, runs_dir))
}

fn read_regular_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => fs::read(path)
            .map(Some)
            .map_err(|error| format!("could not read {}: {error}", path.display())),
        Ok(_) => Err(format!(
            "{} must be a regular file, not a symbolic link or special file",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("could not inspect {}: {error}", path.display())),
    }
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "refusing to replace {} because it is not a regular file",
                path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("could not inspect {}: {error}", path.display())),
    }

    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has an invalid file name", path.display()))?;
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{file_name}.{}.{sequence}.tmp",
        std::process::id()
    ));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| format!("could not create temporary story file: {error}"))?;

    if let Err(error) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not write story file: {error}"));
    }
    drop(file);

    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not replace {}: {error}", path.display()));
    }

    #[cfg(unix)]
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("could not sync {}: {error}", parent.display()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::StoryStore;
    use std::{fs, time::SystemTime};

    fn temporary_root(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "distime-story-{label}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn story_content_is_bundled_and_never_copied_into_project_state() {
        let root = temporary_root("bundled-content");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("bundled story should load");

        assert_eq!(story.version, 13);
        assert_eq!(story.chapters.len(), 14);
        assert_eq!(story.scenes.len(), 59);
        assert!(!root.join(".distime/story/campaigns").exists());
        assert!(root.join(".distime/story/runs").is_dir());

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn saves_from_before_objectives_default_to_no_completed_objectives() {
        use crate::commands::story::engine::{Story, StoryState};

        let (story, _) = Story::bundled_with_simulation().expect("bundled story should compile");
        let state = story.new_state("Ada");
        let mut serialized = serde_json::to_value(state).expect("story state should serialize");
        serialized
            .as_object_mut()
            .unwrap()
            .remove("completed_objectives");
        serialized.as_object_mut().unwrap().remove("revealed_hints");

        let restored: StoryState =
            serde_json::from_value(serialized).expect("legacy save should remain readable");
        assert!(restored.completed_objectives.is_empty());
        assert!(restored.revealed_hints.is_empty());
    }

    #[test]
    fn active_save_round_trips_and_previous_runs_are_preserved() {
        let root = temporary_root("roundtrip");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("story should load");
        let first = story.new_state("Ada");
        store
            .save(&first, &story)
            .expect("first run should be saved");
        assert_eq!(store.load_active(&story).unwrap(), Some(first.clone()));

        let second = story.new_state("Mira");
        store
            .save(&second, &story)
            .expect("second run should become active");
        assert_eq!(store.load_active(&story).unwrap(), Some(second));
        assert!(
            root.join(".distime/story/runs")
                .join(format!("{}.json", first.run_id))
                .is_file()
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn replay_can_preserve_an_active_save_from_an_older_story_revision() {
        let root = temporary_root("old-revision-replay");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store
            .load_story()
            .expect("current bundled story should load");
        let mut previous = story.new_state("Ada");
        previous.story_version = story.version.saturating_sub(1);

        let runs = root.join(".distime/story/runs");
        let old_save = runs.join(format!("{}.json", previous.run_id));
        fs::write(
            &old_save,
            serde_json::to_vec_pretty(&previous).expect("old save should serialize"),
        )
        .expect("old save should be written");
        fs::write(
            root.join(".distime/story/active.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "schema_version": 1,
                "run_id": previous.run_id
            }))
            .expect("active pointer should serialize"),
        )
        .expect("active pointer should be written");

        assert!(
            store.load_active(&story).is_err(),
            "the normal active-run path must reject an incompatible story revision"
        );
        let replay_source = store
            .load_previous_run()
            .expect("the previous run identity should remain readable")
            .expect("the active save should be available for replay");
        assert_eq!(replay_source.run_id, previous.run_id);
        assert_eq!(replay_source.player_name, "Ada");

        let fresh = story.new_state(&replay_source.player_name);
        store
            .save(&fresh, &story)
            .expect("replay should create a fresh current-revision run");
        assert_eq!(store.load_active(&story).unwrap(), Some(fresh));
        assert!(
            old_save.is_file(),
            "the previous run must remain preserved after replay"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn previous_run_identity_rejects_a_tampered_player_name() {
        let root = temporary_root("invalid-previous-player");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("story should load");
        let mut state = story.new_state("Ada");
        let runs = root.join(".distime/story/runs");
        let save_path = runs.join(format!("{}.json", state.run_id));
        state.player_name = "Ada\nMira".into();
        fs::write(
            &save_path,
            serde_json::to_vec_pretty(&state).expect("tampered save should serialize"),
        )
        .expect("tampered previous run should be written");
        fs::write(
            root.join(".distime/story/active.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "schema_version": 1,
                "run_id": state.run_id
            }))
            .expect("active pointer should serialize"),
        )
        .expect("active pointer should be written");

        let error = store
            .load_previous_run()
            .expect_err("replay must not reuse an invalid previous character name");
        assert!(error.contains("invalid player name"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn active_save_rejects_unknown_scene_references() {
        let root = temporary_root("corrupt-save");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("story should load");
        let state = story.new_state("Ada");
        store
            .save(&state, &story)
            .expect("initial state should be saved");

        let save_path = root
            .join(".distime/story/runs")
            .join(format!("{}.json", state.run_id));
        let mut serialized: serde_json::Value =
            serde_json::from_slice(&fs::read(&save_path).expect("save should be readable"))
                .expect("save should be valid JSON");
        serialized["visited_scenes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::Value::String("missing-scene".into()));
        fs::write(
            &save_path,
            serde_json::to_vec_pretty(&serialized).expect("corrupt save should serialize"),
        )
        .expect("tampered save should be written");

        let error = store
            .load_active(&story)
            .expect_err("unknown scene references must not be trusted");
        assert!(error.contains("unknown visited scene"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn active_save_rejects_a_known_but_forged_story_flag() {
        let root = temporary_root("forged-flag");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("story should load");
        let mut state = story.new_state("Ada");
        state.flags.insert("trusted_mira".into(), true);
        assert!(
            store.save(&state, &story).is_err(),
            "a flag must be produced by a choice on the recorded route"
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn active_save_rejects_a_disconnected_but_known_visited_scene() {
        let root = temporary_root("disconnected-scene");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let story = store.load_story().expect("story should load");
        let mut state = story.new_state("Ada");
        store
            .save(&state, &story)
            .expect("initial state should save");

        state.visited_scenes.insert("the-watchtower-ready".into());
        let error = store
            .save(&state, &story)
            .expect_err("an unrelated known scene cannot be added to the route");
        assert!(error.contains("visited-scene history does not match"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn story_store_rejects_a_symlinked_distime_directory() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("symlink");
        let target = temporary_root("target");
        fs::create_dir(&root).expect("temporary project root should be created");
        fs::create_dir(&target).expect("symlink target should be created");
        symlink(&target, root.join(".distime")).expect("state directory symlink should be created");

        let store = StoryStore::new(root.clone());
        assert!(store.load_story().is_err());
        assert!(fs::read_dir(&target).unwrap().next().is_none());

        fs::remove_file(root.join(".distime")).unwrap();
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(target).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn story_store_rejects_a_symlinked_runs_directory() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("runs-symlink");
        let external = temporary_root("external-runs");
        fs::create_dir_all(root.join(".distime/story")).unwrap();
        fs::create_dir(&external).unwrap();
        symlink(&external, root.join(".distime/story/runs")).unwrap();

        let store = StoryStore::new(root.clone());
        assert!(store.load_story().is_err());

        fs::remove_file(root.join(".distime/story/runs")).unwrap();
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(external).unwrap();
    }
}
