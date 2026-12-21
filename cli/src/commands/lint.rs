use manifest::project;

pub async fn run(json: bool) -> diagnostics::Result<()> {
    let (mut units, mut errors) = project::inspect(std::path::Path::new("systems"));
    errors.extend(project::resolve(&mut units).await);
    errors.extend(project::check_all(&units));

    let warns = project::unused_functions(&units);
    let ghosts = project::ghost_functions(&units);
    let overwrites = project::repeatable_without_overwrite(&units);

    if json {
        let body = serde_json::json!({
            "systems": units.iter().map(|u| &u.name).collect::<Vec<_>>(),
            "errors": errors.iter().map(|e| e.to_string()).collect::<Vec<_>>(),
            "warnings": warns,
            "ghost_functions": ghosts,
            "repeatable_without_overwrite": overwrites,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
    } else {
        for (system, handler_name) in &warns {
            println!(
                "warning: handler '{handler_name}' in system '{system}' is never run and not pub"
            );
        }

        for (system, name) in project::ghost_functions(&units) {
            println!(
                "warning: fn::{name} in '{system}' is live but no migration defines it — REMOVE it in a versioned migration"
            );
        }

        for (system, file) in project::repeatable_without_overwrite(&units) {
            println!(
                "warning: {file} in '{system}' defines without OVERWRITE — a re-run will fail or silently keep the old body"
            );
        }

        if errors.is_empty() {
            println!(
                "lint passed: {} system(s), {} warning(s)",
                units.len(),
                warns.len()
            );
        } else {
            println!("lint failed: {} problem(s)", errors.len());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else if json {
        // Preserve a clean machine-readable stdout contract. The process exit
        // status still signals validation failure without adding human output.
        crate::failed()
    } else {
        Err(diagnostics::Error::batch(errors))
    }
}
