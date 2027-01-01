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
    let mut newest: Option<SystemTime> = None;
    let mut text_files = Vec::new();
    let mut asset_files = Vec::new();

    if let Ok(entries) = fs::read_dir(project_root.join("assets")) {
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            if path.is_file() {
                asset_files.push(path);
            }
        }
    }

    // Watch the current feature-source layout as well as retired formats.
    // Retired sources remain watched so edits/removals trigger a reload attempt
    // that can report the corresponding migration diagnostic instead of leaving
    // the running application silently out of sync with the project tree.
    for (directory, extension) in [
        ("migrations", "surql"),
        ("commands", "surql"),
        ("views", "surql"),
        ("events", "surql"),
        ("jobs", "surql"),
        ("commands", "json"),
        ("views", "json"),
        ("api", "surql"),
    ] {
        push_recursive_files(&mut text_files, &project_root.join(directory), extension);
    }
    for legacy in ["events.json", "jobs.json"] {
        let path = project_root.join(legacy);
        if path.is_file() {
            text_files.push(path);
        }
    }
    text_files.sort();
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

    Some(Fingerprint {
        newest: newest?,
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
        let root = std::env::temp_dir().join(format!("distime-watch-{nonce}"));
        fs::create_dir_all(&root).expect("temporary project should be created");
        root
    }

    fn hash(root: &std::path::Path) -> u64 {
        fingerprint(root)
            .expect("a project with watched source files should have a fingerprint")
            .hash
    }

    #[test]
    fn fingerprint_tracks_all_current_feature_source_directories_and_edits() {
        let root = temporary_project();
        for folder in ["commands", "views", "events", "jobs"] {
            fs::create_dir_all(root.join(folder))
                .expect("feature directory should be created");
        }

        let command = root.join("commands/buy.surql");
        fs::write(&command, "RETURN 1;").expect("initial command source should be written");
        let mut previous = hash(&root);

        for folder in ["views", "events", "jobs"] {
            fs::write(root.join(folder).join("feature.surql"), "RETURN 1;")
                .expect("feature source should be written");
            let current = hash(&root);
            assert_ne!(
                current, previous,
                "changes under {folder}/ must trigger hot reload"
            );
            previous = current;
        }

        fs::write(&command, "RETURN 2;").expect("updated command source should be written");
        assert_ne!(
            hash(&root),
            previous,
            "editing a current .surql feature must trigger hot reload"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn fingerprint_keeps_watching_retired_sources_for_migration_diagnostics() {
        let root = temporary_project();
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        fs::create_dir_all(root.join("views")).expect("views directory should be created");
        fs::create_dir_all(root.join("api")).expect("retired API directory should be created");
        fs::write(root.join("commands/current.surql"), "RETURN 1;")
            .expect("current source should be written");
        let mut previous = hash(&root);

        let retired_sources = [
            ("commands/old.json", "{}"),
            ("views/old.json", "{}"),
            ("events.json", "{}"),
            ("jobs.json", "{}"),
            ("api/old.surql", "RETURN 1;"),
        ];
        for (path, contents) in retired_sources {
            fs::write(root.join(path), contents).expect("retired source should be written");
            let current = hash(&root);
            assert_ne!(
                current, previous,
                "changes to retired source {path} must trigger diagnostics"
            );
            previous = current;
        }

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }
}

