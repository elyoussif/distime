use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use diagnostics::{Error, Result};
use serde_json::Value;

use crate::build::build_feature_manifest;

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
    reject_legacy_layout(dir)?;

    let feature_sources = database::apis::collect_feature_sources(dir).map_err(|error| {
        Error::project(
            format!("could not read feature sources: {error}"),
            "check the commands/, views/, events/, and jobs/ directories",
        )
    })?;
    let assets = crate::build::scan_assets(dir, name)?;

    Ok(SystemUnit {
        name: name.to_string(),
        dir: dir.to_path_buf(),
        routes: crate::types::Routes::default(),
        api_routes: crate::resolve::RouteTable::default(),
        commands: Vec::new(),
        assets,
        feature_sources,
    })
}

/// Reject retired project formats even when no SurrealQL feature sources exist.
/// Distime has one supported application layout.
fn reject_legacy_layout(dir: &Path) -> Result<()> {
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
            if path.is_file()
                && path.extension().and_then(|extension| extension.to_str()) == Some("json")
            {
                return Err(Error::project(
                    format!(
                        "'{}' uses the retired JSON declaration format",
                        path.display()
                    ),
                    "move the declaration into a self-contained .surql feature source; JSON command and view manifests are no longer supported",
                ));
            }
        }
    }

    if dir.join("api").is_dir() {
        return Err(Error::project(
            "the separate api/ directory is retired",
            "move each DEFINE API into its owning commands/, views/, events/, or jobs/ .surql feature file",
        ));
    }

    for (legacy, replacement) in [
        ("events.json", "events/<event>.surql"),
        ("jobs.json", "jobs/<job>.surql"),
    ] {
        if dir.join(legacy).exists() {
            return Err(Error::project(
                format!("'{legacy}' uses the retired trigger declaration format"),
                format!(
                    "move the trigger declaration to {replacement} and return a typed declare::event/job value"
                ),
            ));
        }
    }
    Ok(())
}

/// Every project is one application rooted at the project directory.
pub const APPLICATION_NAME: &str = "app";

pub fn has_root_layout(project_root: &Path) -> bool {
    [
        "commands",
        "views",
        "events",
        "jobs",
        "api", // Recognized only to report the retired separate API layout.
        "migrations",
        "assets",
        "tests",
    ]
    .iter()
    .any(|name| project_root.join(name).is_dir())
        || ["events.json", "jobs.json"]
            .iter()
            .any(|name| project_root.join(name).is_file())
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
                "create commands/, views/, events/, jobs/, and migrations/ at the project root",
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
    let Some(unit) = units.first() else {
        return vec![Error::project(
            "no application unit is available for feature resolution",
            "create the project resource folders at the application root",
        )];
    };
    let feature_sources = unit.feature_sources.clone();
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
        let manifest = match build_feature_manifest(&unit.name, &unit.dir, &applied, &unit.assets) {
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
        crate::resolve::resolve_feature_sources(&unit.routes, &applied, project_root, &db).await;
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

#[cfg(test)]
mod feature_project_tests {
    use super::{check_collisions, inspect, resolve_apis};
    use std::{fs, time::SystemTime};

    fn temporary_project() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("distime-feature-project-{nonce}"))
    }

    fn api(path: &str) -> String {
        format!(
            r#"
            DEFINE API OVERWRITE "{path}"
                FOR post
                PERMISSIONS NONE
                THEN {{
                    {{ status: 200, body: {{ "$distime": "none", "tx": "commit" }} }};
                }};
            "#
        )
    }

    #[tokio::test]
    async fn typed_feature_sources_resolve_commands_views_events_and_jobs() {
        let root = temporary_project();
        for folder in ["commands", "views", "events", "jobs"] {
            fs::create_dir_all(root.join(folder)).expect("feature directory should be created");
        }

        let mut command = String::from(
            r#"
            DEFINE FUNCTION OVERWRITE fn::app::greet($name: string) -> string {
                RETURN "Hello, " + $name;
            };
            "#,
        );
        command.push_str(&api("/h3y"));
        command.push_str(
            r#"
            RETURN fn::distime::declare::command({
                id: "h3y",
                description: "Say hello",
                options: []
            });
            "#,
        );
        fs::write(root.join("commands/hello.surql"), command)
            .expect("command feature source should be written");

        fs::write(
            root.join("views/shop.surql"),
            r#"
            RETURN fn::distime::declare::view({
                id: "vïe",
                type: "container",
                components: []
            });
            "#,
        )
        .expect("view feature source should be written");

        let mut event = api("/evt");
        event.push_str(
            r#"
            RETURN fn::distime::declare::event({
                id: "evt",
                ignore_bots: true,
                channels: ["12345678901234567"]
            });
            "#,
        );
        fs::write(root.join("events/message_create.surql"), event)
            .expect("event feature source should be written");

        let mut job = api("/job/:market<string>");
        job.push_str(
            r#"
            RETURN fn::distime::declare::job({
                id: "job"
            });
            "#,
        );
        fs::write(root.join("jobs/refresh_prices.surql"), job)
            .expect("job feature source should be written");

        let (mut units, inspect_errors) = inspect(&root);
        assert!(
            inspect_errors.is_empty(),
            "inspect errors: {inspect_errors:#?}"
        );
        assert_eq!(units.len(), 1);
        assert_eq!(
            units[0].feature_sources.len(),
            4,
            "all feature SQL should be read into the project snapshot"
        );

        let errors = resolve_apis(&mut units, &root).await;
        assert!(errors.is_empty(), "feature resolution errors: {errors:#?}");
        assert!(check_collisions(&units).is_empty());

        let unit = &units[0];
        assert_eq!(unit.commands.len(), 1);
        assert_eq!(unit.commands[0]["name"], "hello");
        assert!(unit.routes.views.contains_key("shop"));
        assert_eq!(
            unit.api_routes
                .commands
                .get("hello")
                .and_then(|route| route.api.as_deref()),
            Some("/h3y")
        );
        assert_eq!(unit.api_routes.events.len(), 1);
        assert_eq!(unit.api_routes.events[0].name, "message_create");
        assert!(unit.api_routes.events[0].ignore_bots);
        assert_eq!(
            unit.api_routes.events[0].channels,
            vec!["12345678901234567".to_owned()]
        );
        let job = unit
            .api_routes
            .jobs
            .get("refresh_prices")
            .expect("typed job declaration should become a scheduled route");
        assert!(
            job.cron.is_none(),
            "typed values belong to scheduled one-shot jobs"
        );
        let template = database::apis::parse_api_path(&job.api)
            .expect("job API route should define its typed inputs");
        assert_eq!(template.params.len(), 1);
        assert_eq!(template.params[0].name, "market");
        assert_eq!(
            template.params[0].kind,
            database::apis::ApiPathParamType::String
        );

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn empty_unified_project_resolves_without_legacy_fallback() {
        let root = temporary_project();
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");

        let (mut units, inspect_errors) = inspect(&root);
        assert!(
            inspect_errors.is_empty(),
            "empty unified project should inspect cleanly: {inspect_errors:#?}"
        );
        assert_eq!(units.len(), 1);
        assert!(units[0].feature_sources.is_empty());

        let errors = resolve_apis(&mut units, &root).await;
        assert!(
            errors.is_empty(),
            "empty feature-source pipeline should resolve cleanly: {errors:#?}"
        );
        assert!(units[0].api_routes.commands.is_empty());
        assert!(units[0].api_routes.events.is_empty());
        assert!(units[0].api_routes.jobs.is_empty());

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[test]
    fn legacy_layouts_are_rejected_even_without_feature_sources() {
        let root = temporary_project();
        fs::create_dir_all(root.join("api/commands"))
            .expect("legacy API directory should be created");

        let (units, errors) = inspect(&root);
        assert!(units.is_empty());
        assert!(
            errors.iter().any(|error| error
                .to_string()
                .contains("separate api/ directory is retired")),
            "legacy api-only project should be rejected clearly: {errors:#?}"
        );

        fs::remove_dir_all(root.join("api")).expect("legacy API directory should be removed");
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        fs::write(
            root.join("commands/hello.json"),
            r#"{"description":"Hello"}"#,
        )
        .expect("legacy command declaration should be written");

        let (units, errors) = inspect(&root);
        assert!(units.is_empty());
        assert!(
            errors
                .iter()
                .any(|error| error.to_string().contains("retired JSON declaration")),
            "legacy JSON-only project should be rejected clearly: {errors:#?}"
        );

        fs::remove_file(root.join("commands/hello.json"))
            .expect("legacy command declaration should be removed");
        fs::remove_dir(root.join("commands")).expect("empty commands directory should be removed");
        fs::write(root.join("events.json"), r#"{"message_create":{}}"#)
            .expect("legacy event manifest should be written");

        let (units, errors) = inspect(&root);
        assert!(units.is_empty());
        assert!(
            errors
                .iter()
                .any(|error| error.to_string().contains("events.json")),
            "legacy event manifest should be rejected even without project directories: {errors:#?}"
        );

        fs::remove_file(root.join("events.json")).expect("legacy event manifest should be removed");
        fs::write(root.join("jobs.json"), r#"{"daily-report":{}}"#)
            .expect("legacy job manifest should be written");

        let (units, errors) = inspect(&root);
        assert!(units.is_empty());
        assert!(
            errors
                .iter()
                .any(|error| error.to_string().contains("jobs.json")),
            "legacy job manifest should be rejected even without project directories: {errors:#?}"
        );

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }
}
