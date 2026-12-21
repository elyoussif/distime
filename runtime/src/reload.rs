use std::{path::PathBuf, sync::Arc};

use diagnostics::Error;
use kernel::registry::{SystemState, SystemsRegistry};
use manifest::project::SystemUnit;

pub async fn reload_system(
    name: &str,
    dir: &std::path::Path,
    services: Arc<crate::Services>,
    registry: &SystemsRegistry,
) -> diagnostics::Result<()> {
    let handle = registry
        .read()
        .await
        .get(name)
        .cloned()
        .ok_or_else(|| Error::internal("system disappeared"))?;

    let mut unit = manifest::project::build_unit(name, dir)?;

    // Migrations and API declarations share the one selected project database.
    database::apply_schema(&services.database, dir, name)
        .await
        .map_err(|error| Error::internal(format!("schema/migrations failed for '{name}': {error}")))?;
    database::apis::apply_project_sources(
        &services.database,
        std::path::Path::new("systems"),
    )
    .await
    .map_err(|error| Error::internal(format!("API installation failed during reload: {error}")))?;

    unit.functions = database::functions::for_system(dir)
        .await
        .map_err(|error| Error::internal(format!("functions failed for '{name}': {error}")))?;

    let (resolved, mut errors) =
        manifest::resolve::resolve(std::path::Path::new("systems"), &services.database).await;
    unit.api_routes = resolved.for_system(name);
    let mut peers = peer_units(registry, name).await;
    peers.push(unit.clone());
    errors.extend(manifest::project::check_collisions(&peers));
    if !errors.is_empty() {
        return Err(diagnostics::Error::batch(errors));
    }

    let boot_intents = handle.intents.load(std::sync::atomic::Ordering::Relaxed);
    for route in &unit.routes.events {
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
            "system '{name}' changed its slash command definition -- restart distime to re-register it with Discord"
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
        functions: unit.functions,
        commands: unit.commands,
        assets: unit.assets,
    });
    tracing::info!("system '{name}' hot-reloaded successfully");
    Ok(())
}

/// Live peers as units. The registry's state snapshots ARE the same shape
/// boot validated, so the contract checker cannot tell them apart.
async fn peer_units(registry: &SystemsRegistry, skip: &str) -> Vec<SystemUnit> {
    let table = registry.read().await;
    let mut out = Vec::new();
    for (name, handle) in table.iter() {
        if name == skip {
            continue;
        }
        let state = handle.state.read().await;
        out.push(SystemUnit {
            name: name.clone(),
            dir: PathBuf::from("systems").join(name),
            routes: state.routes.clone(),
            api_routes: state.api_routes.clone(),
            functions: state.functions.clone(),
            commands: state.commands.clone(),
            assets: state.assets.clone(),
        });
    }
    out
}
