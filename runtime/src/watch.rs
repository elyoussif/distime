use std::{
    collections::{HashMap, hash_map::DefaultHasher},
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

fn push_if_file(out: &mut Vec<PathBuf>, path: PathBuf) {
    if path.is_file() {
        out.push(path);
    }
}

fn push_recursive_files(out: &mut Vec<PathBuf>, root: &Path, extension: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            push_recursive_files(out, &path, extension);
        } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
            out.push(path);
        }
    }
}

/// Content-aware change detection. DefaultHasher is not cryptographic and not
/// stable across Rust versions -- it doesn't need to be: the baseline lives
/// only in this process's memory.
pub fn fingerprint(system_dir: &Path) -> Option<Fingerprint> {
    let mut hasher = DefaultHasher::new();
    let mut newest: Option<SystemTime> = None;
    let mut text_files = Vec::new();
    let mut asset_files = Vec::new();

    if let Ok(entries) = fs::read_dir(system_dir.join("assets")) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_file() {
                asset_files.push(path);
            }
        }
    }

    for (subdir, ext) in [
        ("migrations", "surql"),
        ("commands", "json"),
        ("views", "json"),
    ] {
        let Ok(entries) = fs::read_dir(system_dir.join(subdir)) else {
            continue;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some(ext) {
                text_files.push(path);
            }
        }
    }

    push_recursive_files(&mut text_files, &system_dir.join("api"), "surql");

    text_files.sort();
    asset_files.sort();

    for path in &text_files {
        let rel = path.strip_prefix(system_dir).unwrap_or(path);
        rel.to_string_lossy().hash(&mut hasher);
        let Ok(bytes) = fs::read(path) else { continue };
        bytes.hash(&mut hasher);
        if let Ok(meta) = fs::metadata(path)
            && let Ok(m) = meta.modified()
        {
            newest = Some(newest.map_or(m, |old| old.max(m)));
        }
    }

    for path in &asset_files {
        let rel = path.strip_prefix(system_dir).unwrap_or(path);
        rel.to_string_lossy().hash(&mut hasher);
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        meta.len().hash(&mut hasher);
        if let Ok(m) = meta.modified() {
            m.duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .hash(&mut hasher);
            newest = Some(newest.map_or(m, |old| old.max(m)));
        }
    }

    Some(Fingerprint {
        newest: newest?,
        hash: hasher.finish(),
    })
}

pub async fn watch_systems(
    services: std::sync::Arc<crate::Services>,
    registry: kernel::registry::SystemsRegistry,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut prints: HashMap<String, Fingerprint> = HashMap::new();
    loop {
        tokio::select! {
            _ = kernel::shutdown::wait(stop.clone()) => {
                tracing::info!("hot-reload watcher stopped");
                return;
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
        }

        let Ok(dirs) = fs::read_dir("systems") else {
            continue;
        };
        for entry in dirs.filter_map(|e| e.ok()) {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };
            let Some(fp) = fingerprint(&path) else {
                continue;
            };
            let changed = match prints.get(&name) {
                Some(prev) => *prev != fp,
                None => {
                    // First sighting: record the baseline, don't reload.
                    // New systems need a restart anyway (command registration).
                    prints.insert(name.clone(), fp);
                    continue;
                }
            };
            if changed {
                prints.insert(name.clone(), fp);
                if registry.read().await.contains_key(&name) {
                    tracing::info!("changes detected in system '{name}', attempting hot-reload...");
                    if let Err(e) =
                        crate::reload::reload_system(&name, &path, services.clone(), &registry)
                            .await
                    {
                        tracing::error!(
                            "hot-reload for '{name}' failed, keeping old version alive: {e}"
                        );
                    }
                }
            }
        }
    }
}
