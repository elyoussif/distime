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

    for (directory, extension) in [
        ("migrations", "surql"),
        ("commands", "json"),
        ("views", "json"),
    ] {
        push_recursive_files(&mut text_files, &project_root.join(directory), extension);
    }
    push_recursive_files(&mut text_files, &project_root.join("api"), "surql");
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
