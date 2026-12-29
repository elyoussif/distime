use super::engine::{Campaign, StoryState, bundled_campaign_source};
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

pub struct StoryStore {
    root: PathBuf,
}

impl StoryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn load_campaign(&self) -> Result<Campaign, String> {
        let (campaign, report) = self.load_campaign_with_simulation()?;
        campaign.validate_simulation_report(&report)?;
        Ok(campaign)
    }

    pub fn load_campaign_with_simulation(&self) -> Result<(Campaign, SimulationReport), String> {
        let (_, _, campaigns_dir) = ensure_story_directories(&self.root)?;
        let path = campaigns_dir.join("lantern-guild.json");
        let source = match read_regular_file(&path)? {
            Some(bytes) => String::from_utf8(bytes)
                .map_err(|error| format!("{} is not valid UTF-8: {error}", path.display()))?,
            None => {
                let bundled = bundled_campaign_source();
                atomic_write(&path, bundled.as_bytes())?;
                bundled.to_owned()
            }
        };

        Campaign::parse_with_simulation(&source)
    }

    pub fn load_active(&self, campaign: &Campaign) -> Result<Option<StoryState>, String> {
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
        let state: StoryState = serde_json::from_slice(&save_bytes)
            .map_err(|error| format!("the active story save is invalid: {error}"))?;

        if state.schema_version != 1 || state.run_id != pointer.run_id {
            return Err("the active story save uses an unsupported schema or run ID".into());
        }
        campaign
            .validate_state(&state)
            .map_err(|error| format!("the active story save is inconsistent: {error}"))?;

        Ok(Some(state))
    }

    pub fn save(&self, state: &StoryState, campaign: &Campaign) -> Result<(), String> {
        if !valid_run_id(&state.run_id) {
            return Err("refusing to save a story state with an invalid run ID".into());
        }
        campaign
            .validate_state(state)
            .map_err(|error| format!("refusing to save an inconsistent story state: {error}"))?;

        let (story_dir, runs_dir, _) = ensure_story_directories(&self.root)?;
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

fn ensure_story_directories(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let distime_dir = root.join(".distime");
    let story_dir = distime_dir.join("story");
    let runs_dir = story_dir.join("runs");
    let campaigns_dir = story_dir.join("campaigns");

    ensure_real_directory(&distime_dir)?;
    ensure_real_directory(&story_dir)?;
    ensure_real_directory(&runs_dir)?;
    ensure_real_directory(&campaigns_dir)?;

    Ok((story_dir, runs_dir, campaigns_dir))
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
    fn campaign_is_seeded_as_an_editable_project_file() {
        let root = temporary_root("campaign");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());

        let campaign = store
            .load_campaign()
            .expect("bundled campaign should be copied to the project");
        let campaign_path = root.join(".distime/story/campaigns/lantern-guild.json");
        assert!(campaign_path.is_file());
        assert_eq!(campaign.id, "lantern-guild");
        assert_eq!(campaign.version, 2);

        let mut source =
            fs::read_to_string(&campaign_path).expect("campaign source should be readable");
        source = source.replace("\"version\": 2", "\"version\": 3");
        fs::write(&campaign_path, source).expect("custom campaign version should be written");

        let edited = store
            .load_campaign()
            .expect("edited campaign should load without rebuilding Distime");
        assert_eq!(edited.version, 3);

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn saves_from_before_objectives_default_to_no_completed_objectives() {
        use crate::commands::story::engine::{Campaign, StoryState, bundled_campaign_source};

        let campaign =
            Campaign::parse(bundled_campaign_source()).expect("bundled campaign should parse");
        let state = campaign.new_state("Ada");
        let mut serialized = serde_json::to_value(state).expect("story state should serialize");
        serialized
            .as_object_mut()
            .expect("story state should serialize as an object")
            .remove("completed_objectives");

        let restored: StoryState =
            serde_json::from_value(serialized).expect("legacy save should remain readable");
        assert!(
            restored.completed_objectives.is_empty(),
            "legacy saves should not invent completed objectives"
        );
    }

    #[test]
    fn active_save_round_trips_and_previous_runs_are_preserved() {
        let root = temporary_root("roundtrip");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let campaign = store.load_campaign().expect("campaign should load");
        let first = campaign.new_state("Ada");
        store
            .save(&first, &campaign)
            .expect("first run should be saved");
        assert_eq!(store.load_active(&campaign).unwrap(), Some(first.clone()));

        let second = campaign.new_state("Mira");
        store
            .save(&second, &campaign)
            .expect("second run should become active");
        assert_eq!(store.load_active(&campaign).unwrap(), Some(second));
        assert!(
            root.join(".distime/story/runs")
                .join(format!("{}.json", first.run_id))
                .is_file(),
            "replay should preserve the previous run"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn active_save_rejects_unknown_scene_references() {
        let root = temporary_root("corrupt-save");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let campaign = store.load_campaign().expect("campaign should load");
        let state = campaign.new_state("Ada");
        store
            .save(&state, &campaign)
            .expect("initial state should be saved");

        let save_path = root
            .join(".distime/story/runs")
            .join(format!("{}.json", state.run_id));
        let mut serialized: serde_json::Value =
            serde_json::from_slice(&fs::read(&save_path).expect("save should be readable"))
                .expect("save should be valid JSON");
        serialized["visited_scenes"]
            .as_array_mut()
            .expect("visited scenes should serialize as an array")
            .push(serde_json::Value::String("missing-scene".into()));
        fs::write(
            &save_path,
            serde_json::to_vec_pretty(&serialized).expect("corrupt save should serialize"),
        )
        .expect("tampered save should be written");

        let error = store
            .load_active(&campaign)
            .expect_err("unknown scene references must not be trusted");
        assert!(
            error.contains("unknown visited scene"),
            "unexpected corrupt-save error: {error}"
        );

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
        assert!(
            store.load_campaign().is_err(),
            "story progress must not be written through a .distime symlink"
        );
        assert!(
            fs::read_dir(&target)
                .expect("target should remain readable")
                .next()
                .is_none(),
            "the symlink target must remain untouched"
        );

        fs::remove_file(root.join(".distime")).expect("symlink should be removed");
        fs::remove_dir_all(root).expect("temporary project should be removed");
        fs::remove_dir_all(target).expect("symlink target should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn story_store_rejects_a_symlinked_campaign_file() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("campaign-symlink");
        let external = temporary_root("external");
        fs::create_dir(&root).expect("temporary project root should be created");
        fs::create_dir(&external).expect("external directory should be created");
        fs::create_dir_all(root.join(".distime/story/campaigns"))
            .expect("campaign directory should be created");
        fs::write(external.join("campaign.json"), "{}")
            .expect("external campaign file should be created");
        symlink(
            external.join("campaign.json"),
            root.join(".distime/story/campaigns/lantern-guild.json"),
        )
        .expect("campaign symlink should be created");

        let store = StoryStore::new(root.clone());
        assert!(
            store.load_campaign().is_err(),
            "campaign files must be regular files, not symlinks"
        );

        fs::remove_file(root.join(".distime/story/campaigns/lantern-guild.json"))
            .expect("campaign symlink should be removed");
        fs::remove_dir_all(root).expect("temporary project should be removed");
        fs::remove_dir_all(external).expect("external directory should be removed");
    }
}
