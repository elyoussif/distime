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

/// Everything the application declares, resolved at load time.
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
/// Build Discord-facing manifests from the declarations returned by unified
/// feature sources. Existing transformers remain the single source of truth for
/// command and view schema validation and Discord payload shaping.
pub fn build_feature_manifest(
    system_name: &str,
    dir: &Path,
    sources: &[database::apis::AppliedFeatureSource],
    assets: &HashMap<String, Asset>,
) -> Result<Manifest> {
    let mut routes = Routes::default();
    let mut commands = Vec::new();

    for source in sources {
        let declaration = &source.declaration;
        let file = dir.join(&source.path).to_string_lossy().into_owned();
        let spec = serde_json::to_string(&declaration.spec).map_err(|error| {
            Error::internal(format!(
                "could not serialize the '{}' declaration in '{}': {error}",
                declaration.kind,
                source.path.display()
            ))
        })?;

        match declaration.kind.as_str() {
            "command" => {
                let transformed = crate::commands::transform_command(
                    &declaration.id,
                    &file,
                    &spec,
                    system_name,
                )
                .map_err(|error| {
                    Error::project(
                        format!(
                            "invalid command declaration '{}' in '{}': {error}",
                            declaration.id,
                            source.path.display()
                        ),
                        "fix the returned command spec; it must satisfy the same Discord command schema as the legacy JSON declaration",
                    )
                })?;

                commands.push(transformed.payload);
                for (route_path, route) in transformed.routes {
                    if routes.commands.insert(route_path.clone(), route).is_some() {
                        return Err(Error::project(
                            format!("duplicate command route '{route_path}'"),
                            "command and subcommand route names must be unique",
                        ));
                    }
                }
                for (route_path, autocomplete) in transformed.autocomplete {
                    if routes
                        .autocomplete
                        .insert(route_path.clone(), autocomplete)
                        .is_some()
                    {
                        return Err(Error::project(
                            format!("duplicate autocomplete route '{route_path}'"),
                            "autocomplete option routes must be unique",
                        ));
                    }
                }
            }
            "view" => {
                let transformed = crate::views::transform_view(
                    &declaration.id,
                    &file,
                    &spec,
                    system_name,
                    assets,
                )
                .map_err(|error| {
                    Error::project(
                        format!(
                            "invalid view declaration '{}' in '{}': {error}",
                            declaration.id,
                            source.path.display()
                        ),
                        "fix the returned view spec; it must satisfy the same component and modal schema as the legacy JSON view",
                    )
                })?;

                if let Some((id, route)) = &transformed.modal_route
                    && routes.modals.insert(id.clone(), *route).is_some()
                {
                    return Err(Error::project(
                        format!("duplicate modal id '{id}'"),
                        "modal IDs must be unique across the application",
                    ));
                }
                for (id, route) in &transformed.component_routes {
                    if routes.components.insert(id.clone(), *route).is_some() {
                        return Err(Error::project(
                            format!("duplicate component id '{id}'"),
                            "component IDs must be unique across the application",
                        ));
                    }
                }
                if routes
                    .views
                    .insert(declaration.id.clone(), transformed)
                    .is_some()
                {
                    return Err(Error::project(
                        format!("duplicate view name '{}'", declaration.id),
                        "view file names must be unique",
                    ));
                }
            }
            "event" | "job" => {
                // Trigger metadata is resolved from the typed declaration by
                // the API resolver; it does not contribute to Discord payloads.
            }
            other => {
                return Err(Error::project(
                    format!(
                        "feature source '{}' returned unsupported declaration kind '{other}'",
                        source.path.display()
                    ),
                    "use declare::command, declare::view, declare::event, or declare::job according to the feature folder",
                ));
            }
        }
    }

    for (route, declaration) in &routes.commands {
        if let Some(view_name) = &declaration.render
            && !routes.views.contains_key(view_name)
        {
            return Err(Error::project(
                format!("command '{route}' renders unknown view '{view_name}'"),
                format!("create views/{view_name}.surql or fix the view name"),
            ));
        }
    }

    Ok(Manifest {
        routes,
        commands,
        assets: assets.clone(),
    })
}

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
                "symlinks may not escape the project assets directory",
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
            let file = path.to_string_lossy().into_owned();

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
fn reject_legacy_trigger_files(dir: &Path, _system_name: &str) -> Result<()> {
    for (file, replacement) in [
        ("events.json", "api/events/<event>.surql"),
        ("jobs.json", "api/jobs/<job>.surql"),
    ] {
        if dir.join(file).exists() {
            return Err(Error::project(
                format!("{file} uses the retired trigger format"),
                format!(
                    "move the declaration to {replacement} and implement it with DEFINE API OVERWRITE"
                ),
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
            let file = path.to_string_lossy().into_owned();
            let src = fs::read_to_string(&path).map_err(|e| {
                Error::project(
                    format!("failed to read views/{name}.json: {e}"),
                    "check the file exists and is readable",
                )
            })?;

            let view = crate::views::transform_view(&name, &file, &src, system_name, assets)?;

            // Register modal route
            if let Some((id, route)) = &view.modal_route {
                routes.modals.insert(id.clone(), *route);
            }

            // Register component routes
            for (id, route) in &view.component_routes {
                routes.components.insert(id.clone(), *route);
            }

            routes.views.insert(name, view);
        }
    }

    Ok(())
}
