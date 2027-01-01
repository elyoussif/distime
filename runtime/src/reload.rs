use std::sync::Arc;

use diagnostics::Error;
use kernel::registry::{SystemState, SystemsRegistry};

pub async fn reload_system(
    name: &str,
    services: Arc<crate::Services>,
    registry: &SystemsRegistry,
) -> diagnostics::Result<()> {
    let handle = registry
        .read()
        .await
        .get(name)
        .cloned()
        .ok_or_else(|| Error::internal("system disappeared"))?;

    let project_root = std::path::Path::new(".");
    let (mut units, mut errors) = manifest::project::inspect(project_root);
    errors.extend(manifest::project::check_collisions(&units));
    errors.extend(manifest::project::resolve_apis(&mut units, std::path::Path::new(".")).await);
    if !errors.is_empty() {
        return Err(Error::batch(errors));
    }

    let index = units
        .iter()
        .position(|unit| unit.name == name)
        .ok_or_else(|| {
            Error::internal(format!(
                "application '{name}' disappeared from project sources"
            ))
        })?;
    let unit = units.swap_remove(index);

    // Compilation succeeded without mutating production state. Serialize the
    // database-definition update with every active work item, then publish the
    // matching route snapshot before allowing the next item to start.
    let _generation = handle.write_generation().await;

    database::apply_project_schema(&services.database, project_root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("Project migrations failed during reload: {error}"),
                "Inspect the named migration. Applied versioned migrations are immutable; create a new version or update a repeatable R__ migration.",
            )
        })?;
    database::apis::apply_feature_sources(&services.database, &unit.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!("Project feature-source installation failed during reload: {error}"),
                "Check the feature's DEFINE API OVERWRITE path and its final typed declare::<kind>() return value.",
            )
        })?;

    let boot_intents = handle.intents.load(std::sync::atomic::Ordering::Relaxed);
    for route in &unit.api_routes.events {
        if let Some(needed) = manifest::intents::event_intents(&route.name)
            && needed & boot_intents != needed
        {
            tracing::warn!(
                system = %name, event = %route.name,
                "hot-reload added an event that needs intents never subscribed at boot -- restart distime so Discord delivers it"
            );
        }
    }

    let old_state = handle.state.read().await.clone();
    if old_state.commands != unit.commands {
        tracing::warn!(
            "application '{name}' changed its slash command definition -- restart distime to re-register it with Discord"
        );
    }

    crate::resync_recurring(
        name,
        &old_state.api_routes,
        &unit.api_routes,
        &services.scheduler,
    )
    .await?;

    *handle.state.write().await = Arc::new(SystemState {
        routes: unit.routes,
        api_routes: unit.api_routes,
        commands: unit.commands,
        assets: unit.assets,
    });
    tracing::info!("application '{name}' hot-reloaded successfully");
    Ok(())
}
