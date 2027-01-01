use std::{
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub newest: SystemTime,
    pub hash: u64,
}

fn push_recursive_files(out: &mut Vec<PathBuf>, root: &Path, extension: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<_> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            push_recursive_files(out, &path, extension);
        } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
            out.push(path);
        }
    }
}

pub fn fingerprint(project_root: &Path) -> Option<Fingerprint> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut newest: Option<SystemTime> = fs::metadata(project_root)
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    let mut text_files = Vec::new();
    let mut asset_files = Vec::new();

    // The loader validates these resource roots, even when they are empty.
    // Hash their presence and directory metadata so adding/removing an empty
    // retired or supported directory still causes a reload attempt.
    for directory in ["migrations", "commands", "views", "events", "jobs", "api", "assets"] {
        let path = project_root.join(directory);
        path.strip_prefix(project_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .hash(&mut hasher);
        match fs::metadata(&path) {
            Ok(metadata) => {
                true.hash(&mut hasher);
                if let Ok(modified) = metadata.modified() {
                    newest = Some(newest.map_or(modified, |old| old.max(modified)));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                false.hash(&mut hasher);
            }
            Err(_) => return None,
        }
    }

    // Feature discovery reads SurrealQL files from the four flat feature
    // directories. Migrations are also SurrealQL and remain versioned.
    for directory in ["migrations", "commands", "views", "events", "jobs"] {
        push_recursive_files(&mut text_files, &project_root.join(directory), "surql");
    }

    // Keep watching retired formats too: adding one while the app is running
    // must trigger reload so the loader can report the migration error.
    for directory in ["commands", "views"] {
        push_recursive_files(&mut text_files, &project_root.join(directory), "json");
    }
    push_recursive_files(&mut text_files, &project_root.join("api"), "surql");
    for legacy_file in ["events.json", "jobs.json"] {
        let path = project_root.join(legacy_file);
        if path.is_file() {
            text_files.push(path);
        }
    }
    text_files.sort();
    text_files.dedup();

    if let Ok(entries) = fs::read_dir(project_root.join("assets")) {
        for entry in entries {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_file() {
                asset_files.push(path);
            }
        }
    } else if project_root.join("assets").exists() {
        // A transient read error is not an empty asset directory.
        return None;
    }
    asset_files.sort();

    for path in &text_files {
        path.strip_prefix(project_root)
            .unwrap_or(path)
            .to_string_lossy()
            .hash(&mut hasher);
        fs::read(path).ok()?.hash(&mut hasher);
        if let Ok(metadata) = fs::metadata(path)
            && let Ok(modified) = metadata.modified()
        {
            newest = Some(newest.map_or(modified, |old| old.max(modified)));
        }
    }

    for path in &asset_files {
        path.strip_prefix(project_root)
            .unwrap_or(path)
            .to_string_lossy()
            .hash(&mut hasher);
        let metadata = fs::metadata(path).ok()?;
        metadata.len().hash(&mut hasher);
        if let Ok(modified) = metadata.modified() {
            modified
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .hash(&mut hasher);
            newest = Some(newest.map_or(modified, |old| old.max(modified)));
        }
    }

    // An empty source tree is still a fingerprintable snapshot. In particular,
    // deleting the last feature file must trigger a reload attempt instead of
    // leaving the previously loaded application alive indefinitely.
    Some(Fingerprint {
        newest: newest.unwrap_or(SystemTime::UNIX_EPOCH),
        hash: hasher.finish(),
    })
}
pub async fn watch_application(
    services: std::sync::Arc<crate::Services>,
    registry: kernel::registry::SystemsRegistry,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    let root = Path::new(".");
    let application = manifest::project::APPLICATION_NAME;
    let mut previous = fingerprint(root);

    loop {
        tokio::select! {
            _ = kernel::shutdown::wait(stop.clone()) => {
                tracing::info!("application hot-reload watcher stopped");
                return;
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
        }

        let Some(current) = fingerprint(root) else {
            continue;
        };
        match previous {
            None => previous = Some(current),
            Some(old) if old != current => {
                previous = Some(current);
                if registry.read().await.contains_key(application) {
                    tracing::info!(
                        "project changes detected, attempting application hot-reload..."
                    );
                    if let Err(error) =
                        crate::reload::reload_system(application, services.clone(), &registry).await
                    {
                        tracing::error!(
                            "application hot-reload failed, keeping old version alive: {error}"
                        );
                    }
                }
            }
            _ => {}
        }
    }
}


#[cfg(test)]
mod tests {
    use super::fingerprint;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_project() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "distime-watch-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("temporary project should be created");
        root
    }

    #[test]
    fn fingerprints_supported_surql_feature_sources_and_migrations() {
        let root = temporary_project();
        for directory in ["commands", "views", "events", "jobs", "migrations"] {
            fs::create_dir_all(root.join(directory))
                .expect("feature directory should be created");
            fs::write(
                root.join(directory).join("feature.surql"),
                "RETURN 1;",
            )
            .expect("feature source should be written");
        }

        let before = fingerprint(&root).expect("project snapshot should be fingerprinted");
        for directory in ["commands", "views", "events", "jobs", "migrations"] {
            fs::write(
                root.join(directory).join("feature.surql"),
                "RETURN 2;",
            )
            .expect("feature source should be updated");
        }
        let after = fingerprint(&root).expect("updated project should be fingerprinted");
        assert_ne!(before, after, "SurrealQL feature changes must be observed");

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[test]
    fn fingerprints_retired_formats_and_the_retired_api_directory() {
        let root = temporary_project();
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        fs::create_dir_all(root.join("views")).expect("views directory should be created");
        fs::create_dir_all(root.join("api")).expect("retired API directory should be created");
        fs::write(root.join("commands/old.json"), "{}")
            .expect("retired command format should be written");
        fs::write(root.join("views/old.json"), "{}")
            .expect("retired view format should be written");
        fs::write(root.join("api/old.surql"), "RETURN 1;")
            .expect("retired API source should be written");
        fs::write(root.join("events.json"), "{}")
            .expect("retired event manifest should be written");
        fs::write(root.join("jobs.json"), "{}")
            .expect("retired job manifest should be written");

        let before = fingerprint(&root).expect("legacy project snapshot should be fingerprinted");
        fs::write(root.join("api/old.surql"), "RETURN 2;")
            .expect("retired API source should be updated");
        let after = fingerprint(&root).expect("updated legacy project should be fingerprinted");
        assert_ne!(before, after, "changes in invalid layouts must trigger validation");

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[test]
    fn deleting_the_last_feature_source_still_produces_a_changed_snapshot() {
        let root = temporary_project();
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        let source = root.join("commands/hello.surql");
        fs::write(&source, "RETURN 1;").expect("feature source should be written");

        let before = fingerprint(&root).expect("non-empty project should be fingerprinted");
        fs::remove_file(source).expect("last feature source should be deleted");
        let after = fingerprint(&root)
            .expect("an empty source tree should still have a fingerprint");
        assert_ne!(before, after, "deleting the final source must trigger reload");

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[test]
    fn empty_projects_have_a_stable_fingerprint() {
        let root = temporary_project();
        let first = fingerprint(&root).expect("empty project should be fingerprinted");
        let second = fingerprint(&root).expect("empty project should remain fingerprintable");
        assert_eq!(first, second);
        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }
}