use manifest::project;

pub async fn run(json: bool) -> diagnostics::Result<()> {
    let mut units;
    let mut errors;
    (units, errors) = project::inspect(std::path::Path::new("."));
    errors.extend(project::resolve_apis(&mut units, std::path::Path::new(".")).await);
    errors.extend(project::check_collisions(&units));

    let route_count: usize = units
        .iter()
        .map(|unit| {
            unit.api_routes.commands.len()
                + unit.api_routes.components.len()
                + unit.api_routes.modals.len()
                + unit.api_routes.autocomplete.len()
                + unit.api_routes.events.len()
                + unit.api_routes.jobs.len()
        })
        .sum();

    if json {
        let body = serde_json::json!({
            "applications": units.len(),
            "api_routes": route_count,
            "errors": errors.iter().map(|error| error.to_string()).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
    } else if errors.is_empty() {
        println!(
            "lint passed: {} application(s), {} API route(s)",
            units.len(),
            route_count
        );
    } else {
        println!("lint failed: {} problem(s)", errors.len());
        for error in &errors {
            println!("{error}");
        }
    }

    if errors.is_empty() {
        Ok(())
    } else if json {
        crate::failed()
    } else {
        Err(diagnostics::Error::batch(errors))
    }
}
