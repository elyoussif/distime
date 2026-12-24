use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use diagnostics::{Error, Result};
use serde_json::Value;

use crate::build::{build_manifest, build_feature_manifest};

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
    /// Feature source text read once during inspect and reused for validation
    /// and live installation.
    pub feature_sources: Vec<database::apis::FeatureSource>,
}

pub fn build_unit(name: &str, dir: &Path) -> Result<SystemUnit> {
    let feature_sources = database::apis::collect_feature_sources(dir).map_err(|error| {
        Error::project(
            format!("could not read feature sources: {error}"),
            "check the commands/, views/, events/, and jobs/ directories",
        )
    })?;

    if !feature_sources.is_empty() {
        reject_mixed_feature_layout(dir)?;
        let assets = crate::build::scan_assets(dir, name)?;
        return Ok(SystemUnit {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            routes: crate::types::Routes::default(),
            api_routes: crate::resolve::RouteTable::default(),
            commands: Vec::new(),
            assets,
            feature_sources,
        });
    }

    let manifest = build_manifest(name, dir)?;
    Ok(SystemUnit {
        name: name.to_string(),
        dir: dir.to_path_buf(),
        routes: manifest.routes,
        api_routes: crate::resolve::RouteTable::default(),
        commands: manifest.commands,
        assets: manifest.assets,
        feature_sources,
    })
}

/// The unified layout is intentionally unambiguous. Do not let JSON manifests
/// or a parallel api/ tree shadow declarations returned by feature sources.
fn reject_mixed_feature_layout(dir: &Path) -> Result<()> {
    for folder in ["commands", "views"] {
        let directory = dir.join(folder);
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(Error::project(
                    format!("could not read '{folder}/': {error}"),
                    "check that the feature directory is readable",
                ));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| {
                Error::project(
                    format!("could not read an entry in '{folder}/': {error}"),
                    "check the directory and filesystem permissions",
                )
            })?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|extension| extension.to_str()) == Some("json") {
                return Err(Error::project(
                    format!("'{}' uses the legacy JSON declaration format", path.display()),
                    "move the declaration into a self-contained .surql feature source; do not mix JSON and feature declarations",
                ));
            }
        }
    }

    if dir.join("api").is_dir() {
        return Err(Error::project(
            "the api/ directory cannot be combined with self-contained feature sources",
            "move each DEFINE API into its owning commands/, views/, events/, or jobs/ .surql feature file",
        ));
    }
    Ok(())
}

/// Every project is one application rooted at the project directory.
pub const APPLICATION_NAME: &str = "app";

pub fn has_root_layout(project_root: &Path) -> bool {
    ["commands", "views", "events", "jobs", "api", "migrations", "assets", "tests"]
        .iter()
        .any(|name| project_root.join(name).is_dir())
}

pub fn inspect(project_root: &Path) -> (Vec<SystemUnit>, Vec<Error>) {
    if !has_root_layout(project_root) {
        return (
            Vec::new(),
            vec![Error::project(
                format!(
                    "no application resources found in '{}'",
                    project_root.display()
                ),
                "create commands/, views/, api/, and migrations/ at the project root",
            )],
        );
    }

    match build_unit(APPLICATION_NAME, project_root) {
        Ok(application) => (vec![application], Vec::new()),
        Err(error) => (Vec::new(), vec![error]),
    }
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
    let feature_sources = units
        .first()
        .map(|unit| unit.feature_sources.clone())
        .unwrap_or_default();

    if !feature_sources.is_empty() {
        let applied = match database::apis::apply_feature_sources(&db, &feature_sources).await {
            Ok(applied) => applied,
            Err(error) => {
                return vec![Error::api_source(
                    format!("Project feature sources failed validation: {error}"),
                    "Check the feature folder, final declare::<kind>() return, DEFINE API OVERWRITE paths, and SurrealQL source.",
                )];
            }
        };

        for unit in units.iter_mut() {
            let manifest = match build_feature_manifest(
                &unit.name,
                &unit.dir,
                &applied,
                &unit.assets,
            ) {
                Ok(manifest) => manifest,
                Err(error) => return vec![error],
            };
            unit.routes = manifest.routes;
            unit.commands = manifest.commands;
        }

        let Some(unit) = units.first() else {
            return vec![Error::project(
                "feature declarations were installed without an application unit",
                "create the project resource folders at the project root",
            )];
        };
        let (routes, errors) =
            crate::resolve::resolve_feature_sources(&unit.routes, &applied, &db).await;
        for unit in units {
            unit.api_routes = routes.clone();
        }
        return errors;
    }

    if let Err(error) = database::apis::apply_project_sources(&db, project_sources).await {
        return vec![Error::api_source(
            format!("Project API definitions failed validation: {error}"),
            "Check the DEFINE API syntax, OVERWRITE modifier, and route path under api/.",
        )];
    }

    let (routes, errors) = crate::resolve::resolve(project_root, &db).await;
    for unit in units {
        unit.api_routes = routes.clone();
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
                            "component id '{id}' collides: {other} and application '{}' {what}",
                            unit.name
                        ),
                        "interactive IDs are project-wide; rename one of them",
                    )),
                    None => {
                        ids.insert(id, format!("application '{}' {what}", unit.name));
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
