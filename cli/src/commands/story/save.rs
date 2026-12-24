use super::engine::{StoryState, campaign};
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

    pub fn load_active(&self) -> Result<Option<StoryState>, String> {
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

        if state.schema_version != 1
            || state.campaign_id != campaign().id
            || state.campaign_version != campaign().version
            || state.run_id != pointer.run_id
        {
            return Err(
                "the active story save belongs to an incompatible campaign or schema".into(),
            );
        }

        Ok(Some(state))
    }

    pub fn save(&self, state: &StoryState) -> Result<(), String> {
        if state.schema_version != 1
            || state.campaign_id != campaign().id
            || state.campaign_version != campaign().version
            || !valid_run_id(&state.run_id)
        {
            return Err("refusing to save an incompatible story state".into());
        }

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
        .map_err(|error| format!("could not create temporary story save: {error}"))?;

    if let Err(error) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not write story save: {error}"));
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
    use crate::commands::story::engine::campaign;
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
    fn active_save_round_trips_and_previous_runs_are_preserved() {
        let root = temporary_root("roundtrip");
        fs::create_dir(&root).expect("temporary project root should be created");
        let store = StoryStore::new(root.clone());
        let first = campaign().new_state("Ada");
        store.save(&first).expect("first run should be saved");
        assert_eq!(store.load_active().unwrap(), Some(first.clone()));

        let second = campaign().new_state("Mira");
        store
            .save(&second)
            .expect("second run should become active");
        assert_eq!(store.load_active().unwrap(), Some(second));
        assert!(
            root.join(".distime/story/runs")
                .join(format!("{}.json", first.run_id))
                .is_file(),
            "replay should preserve the previous run"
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
            store.save(&campaign().new_state("Ada")).is_err(),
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
}
