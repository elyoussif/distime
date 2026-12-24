use std::{collections::HashMap, sync::Arc};

use diagnostics::{Error, Result};
use kernel::registry::{SystemsRegistry, Work};
use manifest::intents::{MESSAGE_CONTENT, PRIVILEGED, event_intents};
use serde_json::Value;
use tokio::sync::{RwLock, mpsc};

use crate::{
    Services,
    system::{System, build_system},
};

pub async fn load_systems(
    services: Arc<Services>,
    config: &crate::Config,
) -> Result<(
    Vec<System>,
    Vec<[mpsc::Receiver<Work>; 4]>,
    u64,
    SystemsRegistry,
)> {
    let mut systems = Vec::new();
    let mut receivers = Vec::new();
    let mut commands = Vec::new();
    let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
    let project_root = std::path::Path::new(".");

    // Install Distime's own native functions, types, and durable effect
    // tables before any project migration or API definition can reference them.
    database::stdlib::bootstrap(&services.database)
        .await
        .map_err(|error| {
            Error::internal(format!(
                "Distime standard library bootstrap failed: {error}"
            ))
        })?;

    // Compile the entire project against an isolated database before touching
    // the live database. Lint, doctor, boot, and reload now share this path.
    let (mut units, mut errors) = manifest::project::inspect(project_root);
    errors.extend(manifest::project::resolve_apis(&mut units, project_root).await);
    errors.extend(manifest::project::check_collisions(&units));

    if !errors.is_empty() {
        return Err(Error::batch(errors));
    }

    // Only validated source is installed into the project's durable database.
    database::apply_project_schema(&services.database, project_root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("Project migrations failed: {error}"),
                "Inspect the named migration. Applied versioned migrations are immutable; create a new version or update a repeatable R__ migration.",
            )
        })?;
    let feature_sources = units
        .first()
        .map(|unit| unit.feature_sources.clone())
        .unwrap_or_default();
    if feature_sources.is_empty() {
        database::apis::apply_project_sources(&services.database, project_root)
            .await
            .map_err(|error| {
                Error::api_source(
                    format!("Project API installation failed: {error}"),
                    "Check DEFINE API syntax, OVERWRITE, and the api/<kind>/ folder and its matching /<kind>/<route> path.",
                )
            })?;
    } else {
        // Reuse the exact source strings already validated against memory.
        database::apis::apply_feature_sources(&services.database, &feature_sources)
            .await
            .map_err(|error| {
                Error::api_source(
                    format!("Project feature-source installation failed: {error}"),
                    "Check the feature declaration return value and its DEFINE API OVERWRITE definitions.",
                )
            })?;
    }

    if units.is_empty() {
        return Err(Error::project(
            "no application routes loaded -- refusing to register an empty command list",
            "create commands/, views/, or api/ routes at the project root",
        ));
    }

    let env = crate::system::BuildEnv {
        services: &services,
        registry: &registry,
    };

    for unit in units {
        let (system, rxs) = build_system(&env, &unit).await?;

        tracing::debug!("application '{}' is valid", &unit.name);
        commands.extend(unit.commands.clone());

        registry
            .write()
            .await
            .insert(unit.name.clone(), system.handle.clone());

        systems.push(system);
        receivers.push(rxs);
    }

    // Intent derivation: subscribe to exactly what the systems declared.
    let mut intents: u64 = 0;
    if config.message_content {
        intents |= MESSAGE_CONTENT;
    }

    for system in &systems {
        for route in &system.state.api_routes.events {
            intents |= event_intents(&route.name).unwrap_or(0);
        }

        let listens = system
            .state
            .api_routes
            .events
            .iter()
            .any(|e| e.name == "message_create" || e.name == "message_update");
        if listens && !config.message_content {
            tracing::debug!(
                "application '{}' listens to message events but `MESSAGE_CONTENT` is off in .env -- $ctx.payload.content will be empty; set message_content = true and enable the intent in the developer portal",
                system.name
            );
        }
    }

    for (bit, name) in PRIVILEGED {
        if intents & bit != 0 {
            tracing::debug!(
                "the application declares events that need the privileged '{name}' intent -- enable it in the developer portal or the gateway will close with 4014"
            );
        }
    }
    if intents == 0 {
        tracing::debug!("no gateway events declared -- running interaction-only");
    } else {
        tracing::debug!("gateway intents: {intents}");
    }

    // Record what the gateway is subscribed to, so hot-reloads can warn when
    // a new event needs intents that were never subscribed.
    for system in &systems {
        if let Some(handle) = registry.read().await.get(&system.name) {
            handle
                .intents
                .store(intents, std::sync::atomic::Ordering::Relaxed);
        }
    }

    services
        .client
        .call(
            discord::http::Method::Put,
            &format!(
                "/applications/{}/guilds/{}/commands",
                config.app_id, config.guild_id
            ),
            Some(&Value::Array(commands)),
            true,
        )
        .await
        .map_err(|e| Error::internal(format!("failed to register application commands: {e}")))?;

    Ok((systems, receivers, intents, registry))
}
