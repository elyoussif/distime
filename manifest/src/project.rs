use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use diagnostics::{Error, Result};
use serde_json::Value;

use crate::build::build_manifest;

/// One system's Discord declarations, views, assets, and its filtered view of
/// the project-wide native API route table.
#[derive(Clone)]
pub struct SystemUnit {
    pub name: String,
    pub dir: PathBuf,
    pub routes: crate::types::Routes,
    pub api_routes: crate::resolve::RouteTable,
    pub commands: Vec<Value>,
    pub assets: HashMap<String, crate::types::Asset>,
}

pub fn build_unit(name: &str, dir: &Path) -> Result<SystemUnit> {
    let manifest = build_manifest(name, dir)?;
    Ok(SystemUnit {
        name: name.to_string(),
        dir: dir.to_path_buf(),
        routes: manifest.routes,
        api_routes: crate::resolve::RouteTable::default(),
        commands: manifest.commands,
        assets: manifest.assets,
    })
}

/// The canonical layout is one application at the project root. The old
/// systems/<name>/ layout is read only as a compatibility path.
pub const APPLICATION_NAME: &str = "app";

pub fn has_root_layout(project_root: &Path) -> bool {
    ["commands", "views", "api", "migrations", "assets", "tests"]
        .iter()
        .any(|name| project_root.join(name).is_dir())
}

pub fn inspect(project_root: &Path) -> (Vec<SystemUnit>, Vec<Error>) {
    if has_root_layout(project_root) {
        return match build_unit(APPLICATION_NAME, project_root) {
            Ok(unit) => (vec![unit], Vec::new()),
            Err(error) => (Vec::new(), vec![error]),
        };
    }

    // Compatibility: accept callers passing systems/ directly, or projects
    // containing systems/<name>/ from older Distime versions.
    let legacy_root = if project_root.join("systems").is_dir() {
        project_root.join("systems")
    } else {
        project_root.to_path_buf()
    };
    let entries = match fs::read_dir(&legacy_root) {
        Ok(entries) => entries,
        Err(error) => {
            return (
                Vec::new(),
                vec![Error::project(
                    format!("no application resources found in '{}': {error}", project_root.display()),
                    "create commands/, views/, api/, and migrations/ at the project root",
                )],
            );
        }
    };

    let mut dirs: Vec<_> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    if dirs.is_empty() {
        return (
            Vec::new(),
            vec![Error::project(
                format!("no project resources found in '{}'", project_root.display()),
                "create commands/, views/, api/, and migrations/ at the project root",
            )],
        );
    }

    let mut units = Vec::new();
    let mut errors = Vec::new();
    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
            errors.push(Error::project(
                format!("project directory '{}' is not valid UTF-8", dir.display()),
                "rename the directory",
            ));
            continue;
        };
        match build_unit(name, &dir) {
            Ok(unit) => units.push(unit),
            Err(error) => errors.push(error),
        }
    }
    (units, errors)
}

/// Validate the exact project database model in an isolated in-memory
/// SurrealDB instance, then attach the same resolved route table used at
/// runtime. This keeps lint/doctor/overview from maintaining a second,
/// pipeline-shaped approximation of the project.
pub async fn resolve_apis(units: &mut [SystemUnit], project_root: &Path) -> Vec<Error> {
    let project_sources = project_root;
    let db = match database::connect_memory().await {
        Ok(db) => db,
        Err(error) => {
            return vec![Error::internal(format!(
                "could not create in-memory project database for API validation: {error}"
            ))];
        }
    };

    if let Err(error) = database::stdlib::bootstrap(&db).await {
        return vec![Error::project(
            format!("Distime standard library failed validation: {error}"),
            "this is an engine/runtime compatibility issue; check the installed Distime standard library",
        )];
    }

    if let Err(error) = database::apply_project_schema(&db, project_sources).await {
        return vec![Error::migration(
            format!("Project migrations failed validation: {error}"),
            "Fix the migration source reported above, then rerun distime lint.",
        )];
    }
    if let Err(error) = database::apis::apply_project_sources(&db, project_sources).await {
        return vec![Error::api_source(
            format!("Project API definitions failed validation: {error}"),
            "Check the DEFINE API syntax, OVERWRITE modifier, and route path under api/.",
        )];
    }

    let (routes, errors) = crate::resolve::resolve(project_root, &db).await;
    for unit in units {
        unit.api_routes = routes.for_system(&unit.name);
    }
    errors
}

/// Discord command names and interactive component IDs occupy project-wide
/// namespaces. Jobs and API paths are already namespaced by owning system.
pub fn check_collisions(units: &[SystemUnit]) -> Vec<Error> {
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut commands: HashMap<String, String> = HashMap::new();
    let mut errors = Vec::new();

    for unit in units {
        for (view_name, view) in &unit.routes.views {
            let mut entries = Vec::new();
            if let Some((id, _)) = &view.modal_route {
                entries.push((id.clone(), format!("modal view '{view_name}'")));
            }
            for id in view.component_routes.keys() {
                entries.push((id.clone(), format!("view '{view_name}' component")));
            }
            for (id, what) in entries {
                match ids.get(&id) {
                    Some(other) => errors.push(Error::project(
                        format!(
                            "component id '{id}' collides: {other} and system '{}' {what}",
                            unit.name
                        ),
                        "interactive IDs are project-wide; rename one of them",
                    )),
                    None => {
                        ids.insert(id, format!("system '{}' {what}", unit.name));
                    }
                }
            }
        }

        for payload in &unit.commands {
            let command = payload["name"].as_str().unwrap_or_default().to_string();
            match commands.get(&command) {
                Some(other) => errors.push(Error::project(
                    format!(
                        "command '{command}' is declared by both {other} and system '{}'",
                        unit.name
                    ),
                    "Discord command names are global within the serving guild; rename one",
                )),
                None => {
                    commands.insert(command, format!("system '{}'", unit.name));
                }
            }
        }
    }

    errors
}
