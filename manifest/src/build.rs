use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use diagnostics::{Error, Result};
use serde_json::Value;

use crate::{
    MAX_ASSET_BYTES,
    types::{Asset, Routes},
};

/// Everything a system directory declares, resolved at load time.
#[derive(Debug)]
pub struct Manifest {
    pub routes: Routes,
    pub commands: Vec<Value>,
    pub assets: HashMap<String, Asset>,
}

pub fn build_manifest(system_name: &str, dir: &Path) -> Result<Manifest> {
    let mut routes = Routes::default();
    let assets = scan_assets(dir, system_name)?;
    let commands = scan_commands(dir, system_name, &mut routes)?;
    reject_legacy_trigger_files(dir, system_name)?;
    scan_views(dir, system_name, &mut routes, &assets)?;

    for (path, route) in &routes.commands {
        if let Some(view_name) = &route.render
            && !routes.views.contains_key(view_name)
        {
            return Err(Error::project(
                format!("command '{path}' renders unknown view '{view_name}'"),
                format!("create views/{view_name}.json or fix the name"),
            ));
        }
    }

    Ok(Manifest {
        routes,
        commands,
        assets,
    })
}

/// Flat directory, one file per asset. Subdirectories are a load error rather
/// than a silent skip -- nothing in distime disappears without saying so.
pub fn scan_assets(dir: &Path, system_name: &str) -> Result<HashMap<String, Asset>> {
    let assets_dir = dir.join("assets");
    if !assets_dir.exists() {
        return Ok(HashMap::new());
    }
    let root = assets_dir.canonicalize().map_err(|e| {
        Error::internal(format!(
            "failed to resolve assets/ for '{system_name}': {e}"
        ))
    })?;

    let mut out = HashMap::new();
    let mut entries: Vec<_> = fs::read_dir(&assets_dir)
        .map_err(|e| Error::internal(format!("failed to read assets/ for '{system_name}': {e}")))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(||
                Error::project(
                    format!("asset file has no usable name: {}", path.display()),
                    "distime uses the file name to appoint the asset in other files like views and handlers",
                )
            )?
            .to_string();

        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        {
            return Err(Error::project(
                format!(
                    "asset '{name}' in system '{system_name}' must use only letters, numbers, '.', '_' or '-'"
                ),
                "spaces and symbols break attachment:// references",
            ));
        }

        let real = path
            .canonicalize()
            .map_err(|e| Error::internal(format!("failed to resolve asset '{name}': {e}")))?;

        if !real.starts_with(&root) {
            return Err(Error::project(
                format!("asset '{name}' in system '{system_name}' points outside `assets/`"),
                "symlinks may not escape the system directory",
            ));
        }

        let meta = fs::metadata(&real)
            .map_err(|e| Error::internal(format!("failed to stat asset '{name}': {e}")))?;

        if meta.is_dir() {
            return Err(Error::project(
                format!("assets/ is flat: '{name}' in system '{system_name}' is a directory"),
                "move the files up one level",
            ));
        }

        if meta.len() > MAX_ASSET_BYTES {
            return Err(Error::project(
                format!(
                    "asset '{name}' in system '{system_name}' is {} bytes, over the {} byte ceiling",
                    meta.len(),
                    MAX_ASSET_BYTES
                ),
                "consider compressing this asset using compression tools or compressed formats",
            ));
        }
        out.insert(
            name.clone(),
            Asset {
                name,
                path: real,
                size: meta.len(),
                mime: crate::mime_for(&path),
            },
        );
    }
    Ok(out)
}

fn scan_commands(dir: &Path, system_name: &str, routes: &mut Routes) -> Result<Vec<Value>> {
    let mut commands: Vec<Value> = Vec::new();

    let commands_dir = dir.join("commands");
    if commands_dir.exists() {
        let mut files: Vec<PathBuf> = fs::read_dir(&commands_dir)
            .map_err(|e| {
                Error::internal(format!("failed to read commands/ for '{system_name}': {e}"))
            })?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()) == Some("json"))
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| {
                    Error::project(
                        format!("command file has no name: {}", path.display()),
                        "distime uses the file name to appoint the command name on discord",
                    )
                })?
                .to_string();
            let file = format!("systems/{system_name}/commands/{name}.json");

            let src = fs::read_to_string(&path).map_err(|e| {
                Error::internal(format!("failed to read commands/{name}.json: {e}"))
            })?;

            let transformed = crate::commands::transform_command(&name, &file, &src, system_name)?;

            commands.push(transformed.payload);

            for (route_path, route) in transformed.routes {
                routes.commands.insert(route_path, route);
            }

            for (ac_path, ac_ref) in transformed.autocomplete {
                routes.autocomplete.insert(ac_path, ac_ref);
            }
        }
    }

    Ok(commands)
}
fn reject_legacy_trigger_files(dir: &Path, system_name: &str) -> Result<()> {
    for (file, replacement) in [
        ("events.json", "systems/<system>/api/events/<event>.surql"),
        ("jobs.json", "systems/<system>/api/jobs/<job>.surql"),
    ] {
        if dir.join(file).exists() {
            return Err(Error::project(
                format!("systems/{system_name}/{file} uses the retired pipeline trigger format"),
                format!("move the declaration to {replacement} and implement it with DEFINE API OVERWRITE"),
            ));
        }
    }
    Ok(())
}

fn scan_views(
    dir: &Path,
    system_name: &str,
    routes: &mut Routes,
    assets: &HashMap<String, Asset>,
) -> Result<()> {
    let views_dir = dir.join("views");
    if views_dir.exists() {
        let mut files: Vec<PathBuf> = fs::read_dir(&views_dir)
            .map_err(|e| {
                Error::internal(format!("failed to read views/ for '{system_name}': {e}"))
            })?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()) == Some("json"))
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| {
                    Error::project(
                        format!("view file has no name: {}", path.display()),
                        "distime uses the file name to appoint the view in the commands folder",
                    )
                })?
                .to_string();
            let file = format!("systems/{system_name}/views/{name}.json");
            let src = fs::read_to_string(&path).map_err(|e| {
                Error::project(
                    format!("failed to read views/{name}.json: {e}"),
                    "check the file exists and is readable",
                )
            })?;

            let view = crate::views::transform_view(&name, &file, &src, system_name, assets)?;

            // Register modal route
            if let Some((id, route)) = &view.modal_route {
                routes.modals.insert(id.clone(), route.clone());
            }

            // Register component routes
            for (id, route) in &view.component_routes {
                routes.components.insert(id.clone(), route.clone());
            }

            routes.views.insert(name, view);
        }
    }

    Ok(())
}
