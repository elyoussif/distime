use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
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

/// Flat directory, one file per asset. Subdirectories are a load error rather
/// than a silent skip -- nothing in distime disappears without saying so.
fn validate_feature_api_ownership(
    source: &database::apis::AppliedFeatureSource,
    project_root: &Path,
    expected_paths: &HashSet<String>,
) -> Result<()> {
    let file = project_root.join(&source.path);
    for definition in &source.api_definitions {
        if !expected_paths.contains(&definition.path) {
            return Err(Error::source(
                &file,
                &source.source,
                definition.span,
                format!(
                    "API '{}' does not belong to the command or view declared in this feature source",
                    definition.path
                ),
                "keep each DEFINE API beside the declaration whose route IDs it implements",
            ));
        }
    }
    Ok(())
}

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
                        "fix the returned command spec; it must satisfy the Discord command declaration schema",
                    )
                })?;

                let expected_paths = transformed
                    .routes
                    .keys()
                    .map(|route| format!("/commands/{route}"))
                    .chain(
                        transformed
                            .autocomplete
                            .keys()
                            .map(|route| format!("/autocomplete/{route}")),
                    )
                    .collect::<HashSet<_>>();
                validate_feature_api_ownership(source, dir, &expected_paths)?;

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
                        "fix the returned view spec; it must satisfy the component and modal declaration schema",
                    )
                })?;

                let expected_paths = transformed
                    .component_routes
                    .keys()
                    .map(|id| format!("/components/{id}"))
                    .chain(
                        transformed
                            .modal_route
                            .iter()
                            .map(|(id, _)| format!("/modals/{id}")),
                    )
                    .collect::<HashSet<_>>();
                validate_feature_api_ownership(source, dir, &expected_paths)?;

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

#[cfg(test)]
mod feature_api_ownership_tests {
    use super::validate_feature_api_ownership;
    use database::apis::{AppliedFeatureSource, FeatureDeclaration};
    use database::surql_scan::ApiDef;
    use std::{
        collections::HashSet,
        path::{Path, PathBuf},
    };

    #[test]
    fn rejects_view_api_paths_that_are_not_in_the_returned_view() {
        let source = AppliedFeatureSource {
            path: PathBuf::from("views/shop.surql"),
            source: "DEFINE API OVERWRITE \"/components/not-in-shop\" FOR post;".to_owned(),
            api_definitions: vec![ApiDef {
                path: "/components/not-in-shop".to_owned(),
                overwrite: true,
                span: (0, 1),
            }],
            declaration: FeatureDeclaration {
                kind: "view".to_owned(),
                id: "shop".to_owned(),
                spec: serde_json::json!({ "type": "container", "components": [] }),
            },
        };
        let expected = HashSet::new();
        let error = validate_feature_api_ownership(&source, Path::new("."), &expected)
            .expect_err("view sources cannot define component APIs absent from their tree");
        assert!(error.to_string().contains("/components/not-in-shop"));
        assert!(error.to_string().contains("does not belong"));
    }
}
