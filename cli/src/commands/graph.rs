use std::collections::BTreeMap;

use diagnostics::Result;
use manifest::project;

use crate::components::ui;

/// Show the project's native API route map. Every handler addresses the one
/// application database directly.
pub async fn run(json: bool) -> Result<()> {
    let (mut units, mut errors) = project::inspect(std::path::Path::new("."));
    errors.extend(project::resolve_apis(&mut units, std::path::Path::new(".")).await);
    errors.extend(project::check_collisions(&units));

    let mut routes = BTreeMap::new();
    for unit in &units {
        let mut paths = Vec::new();
        paths.extend(
            unit.api_routes
                .commands
                .values()
                .filter_map(|route| route.api.clone()),
        );
        paths.extend(
            unit.api_routes
                .components
                .values()
                .filter_map(|route| route.api.clone()),
        );
        paths.extend(
            unit.api_routes
                .modals
                .values()
                .filter_map(|route| route.api.clone()),
        );
        paths.extend(unit.api_routes.autocomplete.values().cloned());
        paths.extend(unit.api_routes.events.iter().map(|route| route.api.clone()));
        paths.extend(unit.api_routes.jobs.values().map(|route| route.api.clone()));
        paths.sort();
        paths.dedup();
        routes.insert(unit.name.clone(), paths);
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "routes": routes,
                "errors": errors.iter().map(|error| error.to_string()).collect::<Vec<_>>(),
            }))
            .unwrap_or_default()
        );
    } else {
        ui::rule("API route map");
        for (application, paths) in &routes {
            ui::section(if application == "app" {
                "application"
            } else {
                application
            });
            if paths.is_empty() {
                ui::note("No API endpoints are currently declared.");
            } else {
                for path in paths {
                    ui::prose(&format!("• {path}"));
                }
            }
        }
        if !errors.is_empty() {
            ui::section("validation errors");
            for error in &errors {
                ui::fail(&error.to_string());
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(diagnostics::Error::batch(errors))
    }
}
