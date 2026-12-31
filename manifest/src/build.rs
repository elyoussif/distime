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
    expected_ids: &HashSet<String>,
) -> Result<()> {
    let file = project_root.join(&source.path);
    for definition in &source.api_definitions {
        let template = database::apis::parse_api_path(&definition.path).map_err(|message| {
            Error::source(
                &file,
                &source.source,
                definition.span,
                format!("invalid API route '{}': {message}", definition.path),
                "start the path with the owning three-scalar Distime ID, then use typed route segments for handler inputs",
            )
        })?;
        if !expected_ids.contains(&template.id) {
            return Err(Error::source(
                &file,
                &source.source,
                definition.span,
                format!(
                    "API '{}' belongs to ID '{}', which is not declared by this command or view",
                    definition.path, template.id
                ),
                "keep each DEFINE API beside the command, component, or modal whose Distime ID it implements",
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
    let mut identifiers = HashMap::<String, String>::new();

    for source in sources {
        let declaration = &source.declaration;
        let feature_name = source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                Error::project(
                    format!(
                        "feature source '{}' has no valid file name",
                        source.path.display()
                    ),
                    "use a UTF-8 .surql file name",
                )
            })?
            .to_owned();
        let owner = format!(
            "{} feature '{}' ({})",
            declaration.kind,
            feature_name,
            source.path.display()
        );
        register_distime_id(&mut identifiers, &declaration.id, &owner)?;
        let feature_location = crate::types::FeatureLocation {
            path: source.path.clone(),
            span: declaration.span,
        };
        let feature_file = dir.join(&source.path);
        let file = feature_file.to_string_lossy().into_owned();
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
                    &feature_name,
                    &declaration.id,
                    &file,
                    &spec,
                    system_name,
                )
                .map_err(|error| {
                    Error::source(
                        &feature_file,
                        &source.source,
                        declaration.span,
                        format!(
                            "invalid command declaration '{}' in '{}': {error}",
                            declaration.id,
                            source.path.display()
                        ),
                        "fix the returned command spec; it must satisfy the Discord command declaration schema",
                    )
                })?;

                for (route, execution) in &transformed.routes {
                    let default_route = route == &feature_name && execution.id == declaration.id;
                    if !default_route {
                        register_distime_id(
                            &mut identifiers,
                            &execution.id,
                            &format!("command execution '{route}' in {}", source.path.display()),
                        )?;
                    }
                }
                for (route, autocomplete) in &transformed.autocomplete {
                    register_distime_id(
                        &mut identifiers,
                        &autocomplete.id,
                        &format!("autocomplete '{route}' in {}", source.path.display()),
                    )?;
                }
                let expected_ids = transformed
                    .routes
                    .values()
                    .map(|route| route.id.clone())
                    .chain(
                        transformed
                            .autocomplete
                            .values()
                            .map(|route| route.id.clone()),
                    )
                    .collect::<HashSet<_>>();
                validate_feature_api_ownership(source, dir, &expected_ids)?;

                for route in transformed.routes.keys() {
                    routes
                        .locations
                        .commands
                        .insert(route.clone(), feature_location.clone());
                }
                for route in transformed.autocomplete.keys() {
                    routes
                        .locations
                        .autocomplete
                        .insert(route.clone(), feature_location.clone());
                }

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
                    &feature_name,
                    &declaration.id,
                    &file,
                    &spec,
                    system_name,
                    assets,
                )
                .map_err(|error| {
                    Error::source(
                        &feature_file,
                        &source.source,
                        declaration.span,
                        format!(
                            "invalid view declaration '{}' in '{}': {error}",
                            declaration.id,
                            source.path.display()
                        ),
                        "fix the returned view spec; it must satisfy the component and modal declaration schema",
                    )
                })?;

                for id in transformed.component_routes.keys() {
                    register_distime_id(
                        &mut identifiers,
                        id,
                        &format!("component '{id}' in {}", source.path.display()),
                    )?;
                }
                if let Some((id, _)) = &transformed.modal_route {
                    register_distime_id(
                        &mut identifiers,
                        id,
                        &format!("modal '{id}' in {}", source.path.display()),
                    )?;
                }
                let expected_ids = transformed
                    .component_routes
                    .keys()
                    .cloned()
                    .chain(transformed.modal_route.iter().map(|(id, _)| id.clone()))
                    .collect::<HashSet<_>>();
                validate_feature_api_ownership(source, dir, &expected_ids)?;

                for id in transformed.component_routes.keys() {
                    routes
                        .locations
                        .components
                        .insert(id.clone(), feature_location.clone());
                }
                if let Some((id, _)) = &transformed.modal_route {
                    routes
                        .locations
                        .modals
                        .insert(id.clone(), feature_location.clone());
                }

                if let Some((id, route)) = &transformed.modal_route
                    && routes.modals.insert(id.clone(), route.clone()).is_some()
                {
                    return Err(Error::project(
                        format!("duplicate modal id '{id}'"),
                        "modal IDs must be unique across the application",
                    ));
                }
                for (id, route) in &transformed.component_routes {
                    if routes
                        .components
                        .insert(id.clone(), route.clone())
                        .is_some()
                    {
                        return Err(Error::project(
                            format!("duplicate component id '{id}'"),
                            "component IDs must be unique across the application",
                        ));
                    }
                }
                if routes
                    .views
                    .insert(feature_name.clone(), transformed)
                    .is_some()
                {
                    return Err(Error::project(
                        format!("duplicate view name '{feature_name}'"),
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

fn register_distime_id(
    identifiers: &mut HashMap<String, String>,
    id: &str,
    owner: &str,
) -> Result<()> {
    database::apis::validate_identifier(id).map_err(|message| {
        Error::project(
            format!("invalid Distime ID '{id}' for {owner}: {message}"),
            "every Distime ID must contain exactly 3 Unicode scalar values and avoid route delimiters",
        )
    })?;
    if let Some(previous) = identifiers.insert(id.to_owned(), owner.to_owned()) {
        return Err(Error::project(
            format!("Distime ID '{id}' is shared by {previous} and {owner}"),
            "Distime IDs are application-wide and must be unique across commands, views, events, jobs, autocomplete, components, and modals",
        ));
    }
    Ok(())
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
        collections::{HashMap, HashSet},
        path::{Path, PathBuf},
    };

    #[test]
    fn rejects_duplicate_ids_across_feature_kinds() {
        let mut ids = HashMap::new();
        super::register_distime_id(&mut ids, "evt", "event")
            .expect("the first ID registration should succeed");
        let error = super::register_distime_id(&mut ids, "evt", "component")
            .expect_err("IDs share one application-wide namespace");
        assert!(error.to_string().contains("Distime ID 'evt' is shared"));
    }

    #[test]
    fn rejects_view_api_paths_that_are_not_in_the_returned_view() {
        let source = AppliedFeatureSource {
            path: PathBuf::from("views/shop.surql"),
            source: "DEFINE API OVERWRITE \"/bad\" FOR post;".to_owned(),
            api_definitions: vec![ApiDef {
                path: "/bad".to_owned(),
                overwrite: true,
                span: (0, 1),
            }],
            declaration: FeatureDeclaration {
                kind: "view".to_owned(),
                id: "shop".to_owned(),
                spec: serde_json::json!({ "type": "container", "components": [] }),
                span: (0, 1),
            },
        };
        let expected = HashSet::new();
        let error = validate_feature_api_ownership(&source, Path::new("."), &expected)
            .expect_err("view sources cannot define component APIs absent from their tree");
        assert!(error.to_string().contains("/bad"));
        assert!(
            error
                .to_string()
                .contains("is not declared by this command or view"),
            "unexpected ownership diagnostic: {error}"
        );
    }

    fn assert_source_diagnostic_at(error: diagnostics::Error, expected_offset: usize) {
        match error {
            diagnostics::Error::Manifest(source) => {
                assert_eq!(source.span.offset(), expected_offset);
            }
            other => panic!("expected a source-backed manifest diagnostic, got {other:?}"),
        }
    }

    #[test]
    fn invalid_command_spec_points_to_its_feature_declaration() {
        let source_text = "RETURN fn::distime::declare::command({ id: 'cmd' });";
        let source = AppliedFeatureSource {
            path: PathBuf::from("commands/buy.surql"),
            source: source_text.to_owned(),
            api_definitions: Vec::new(),
            declaration: FeatureDeclaration {
                kind: "command".to_owned(),
                id: "cmd".to_owned(),
                spec: serde_json::json!({ "options": [] }),
                span: (7, 29),
            },
        };

        let error =
            super::build_feature_manifest("app", Path::new("."), &[source], &HashMap::new())
                .expect_err("a command without a description should fail validation");
        assert_source_diagnostic_at(error, 7);
    }

    #[test]
    fn invalid_view_spec_points_to_its_feature_declaration() {
        let source_text = "RETURN fn::distime::declare::view({ id: 'shp' });";
        let source = AppliedFeatureSource {
            path: PathBuf::from("views/shop.surql"),
            source: source_text.to_owned(),
            api_definitions: Vec::new(),
            declaration: FeatureDeclaration {
                kind: "view".to_owned(),
                id: "shp".to_owned(),
                spec: serde_json::json!({
                    "type": "container",
                    "components": [{
                        "type": "button",
                        "style": "primary",
                        "label": "Buy",
                        "id": "xy"
                    }]
                }),
                span: (7, 26),
            },
        };

        let error =
            super::build_feature_manifest("app", Path::new("."), &[source], &HashMap::new())
                .expect_err("a component with an invalid ID should fail validation");
        assert_source_diagnostic_at(error, 7);
    }

    #[test]
    fn records_source_origins_for_command_autocomplete_component_and_modal_routes() {
        let command = AppliedFeatureSource {
            path: PathBuf::from("commands/buy.surql"),
            source: "RETURN fn::distime::declare::command({ id: 'cmd' });".to_owned(),
            api_definitions: Vec::new(),
            declaration: FeatureDeclaration {
                kind: "command".to_owned(),
                id: "cmd".to_owned(),
                spec: serde_json::json!({
                    "description": "Buy an item",
                    "options": [{
                        "name": "confirm",
                        "description": "Confirm purchase",
                        "type": "subcommand",
                        "id": "cnf",
                        "options": [{
                            "name": "item",
                            "description": "Which item?",
                            "type": "string",
                            "autocomplete": "ac1"
                        }]
                    }]
                }),
                span: (7, 29),
            },
        };
        let view = AppliedFeatureSource {
            path: PathBuf::from("views/shop.surql"),
            source: "RETURN fn::distime::declare::view({ id: 'shp' });".to_owned(),
            api_definitions: Vec::new(),
            declaration: FeatureDeclaration {
                kind: "view".to_owned(),
                id: "shp".to_owned(),
                spec: serde_json::json!({
                    "type": "container",
                    "components": [{
                        "type": "row",
                        "components": [{
                            "type": "button",
                            "style": "primary",
                            "label": "Buy",
                            "id": "btn"
                        }]
                    }]
                }),
                span: (7, 26),
            },
        };
        let modal = AppliedFeatureSource {
            path: PathBuf::from("views/form.surql"),
            source: "RETURN fn::distime::declare::view({ id: 'frm' });".to_owned(),
            api_definitions: Vec::new(),
            declaration: FeatureDeclaration {
                kind: "view".to_owned(),
                id: "frm".to_owned(),
                spec: serde_json::json!({
                    "type": "modal",
                    "title": "Form",
                    "id": "mdl"
                }),
                span: (7, 26),
            },
        };

        let manifest = super::build_feature_manifest(
            "app",
            Path::new("."),
            &[command, view, modal],
            &HashMap::new(),
        )
        .expect("valid command and view declarations should build");

        let command_location = manifest
            .routes
            .locations
            .commands
            .get("buy/confirm")
            .expect("subcommand route should retain its feature source");
        assert_eq!(command_location.path, PathBuf::from("commands/buy.surql"));
        assert_eq!(command_location.span, (7, 29));

        let autocomplete_location = manifest
            .routes
            .locations
            .autocomplete
            .get("buy/confirm/item")
            .expect("autocomplete route should retain its feature source");
        assert_eq!(
            autocomplete_location.path,
            PathBuf::from("commands/buy.surql")
        );

        let component_location = manifest
            .routes
            .locations
            .components
            .get("btn")
            .expect("component route should retain its view source");
        assert_eq!(component_location.path, PathBuf::from("views/shop.surql"));
        assert_eq!(component_location.span, (7, 26));

        let modal_location = manifest
            .routes
            .locations
            .modals
            .get("mdl")
            .expect("modal route should retain its view source");
        assert_eq!(modal_location.path, PathBuf::from("views/form.surql"));
    }
}
