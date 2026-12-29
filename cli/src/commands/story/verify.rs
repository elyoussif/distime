use std::path::{Component, Path};

use diagnostics::{Error, Result};
use manifest::project;

use super::engine::Objective;

fn required_config_string<'a>(objective: &'a Objective, field: &str) -> Result<&'a str> {
    objective
        .check
        .config
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            Error::project(
                format!(
                    "objective '{}' check requires a non-empty config.{field} string",
                    objective.id
                ),
                format!("set check.config.{field} to the requested project identity"),
            )
        })
}

fn valid_sql_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

async fn insert_is_rejected(db: &database::Connection, sql: &str, id: &str) -> Result<bool> {
    // A rejected statement is the expected signal for an invalid-value probe;
    // failure to execute the probe at all means the verifier is blocked.
    let response = db
        .query(sql)
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!("could not execute objective schema probe: {error}"))
        })?;
    Ok(response.check().is_err())
}

/// Verify a migration objective against the schema that SurrealDB actually
/// builds, including constraints that cannot be proven from a file's presence.
async fn verify_migration_contract(root: &Path, objective: &Objective) -> Result<()> {
    let table_name = required_config_string(objective, "table")?;
    let user_id_field = required_config_string(objective, "user_id_field")?;
    let balance_field = required_config_string(objective, "balance_field")?;
    let timestamp_field = required_config_string(objective, "timestamp_field")?;
    let unique_index = required_config_string(objective, "unique_index")?;

    for (label, identifier) in [
        ("table", table_name),
        ("user ID field", user_id_field),
        ("balance field", balance_field),
        ("timestamp field", timestamp_field),
        ("unique index", unique_index),
    ] {
        if !valid_sql_identifier(identifier) {
            return Err(Error::project(
                format!(
                    "objective '{}' has an invalid {label} identifier '{identifier}'",
                    objective.id
                ),
                "use a plain SurrealQL identifier containing ASCII letters, digits, and underscores",
            ));
        }
    }

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!("could not start isolated schema verifier: {error}"))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during schema verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;

    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect the migrated schema during objective verification: {error}"
        ))
    })?;
    let Some(table) = schema.table(table_name) else {
        return Err(Error::project(
            format!("the migration did not create the required table '{table_name}'"),
            "define the Guild member table in the required migration, then rerun distime story verify",
        ));
    };

    for field_name in [user_id_field, balance_field, timestamp_field] {
        if !table.fields.iter().any(|field| field.name == field_name) {
            return Err(Error::project(
                format!("table '{table_name}' is missing required field '{field_name}'"),
                "define the Discord ID, balance, and join timestamp fields with their required types",
            ));
        }
    }
    if !table.indexes.iter().any(|name| name == unique_index) {
        return Err(Error::project(
            format!("table '{table_name}' is missing unique index '{unique_index}'"),
            format!("define a UNIQUE index named {unique_index} on {user_id_field}"),
        ));
    }

    let valid_id = "10000000000000001";
    let insert_sql = format!("CREATE {table_name} SET {user_id_field} = $id");
    db.query(&insert_sql)
        .bind(("id", valid_id.to_owned()))
        .await
        .map_err(|error| {
            Error::project(
                format!("could not insert a valid Guild member: {error}"),
                "check the user ID field and its defaulted fields",
            )
        })?
        .check()
        .map_err(|error| {
            Error::project(
                format!("the schema rejected a valid Guild member: {error}"),
                "the user ID should use distime_user_id and the other required fields should have valid defaults",
            )
        })?;

    let select_sql = format!(
        "SELECT {balance_field}, {timestamp_field} FROM {table_name} WHERE {user_id_field} = $id"
    );
    let mut selected = db
        .query(&select_sql)
        .bind(("id", valid_id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!("could not read the inserted Guild member: {error}"))
        })?;
    let rows: Vec<serde_json::Value> = selected.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode the inserted Guild member: {error}"
        ))
    })?;
    let Some(member) = rows.first() else {
        return Err(Error::project(
            "the Guild member defaults did not produce a readable row",
            "check the migration's field definitions and database defaults",
        ));
    };
    if member
        .get(balance_field)
        .and_then(serde_json::Value::as_i64)
        != Some(0)
    {
        return Err(Error::project(
            format!("field '{balance_field}' must default to integer 0"),
            "define the balance field as TYPE int DEFAULT 0",
        ));
    }
    if member
        .get(timestamp_field)
        .is_none_or(serde_json::Value::is_null)
    {
        return Err(Error::project(
            format!("field '{timestamp_field}' must receive a timestamp by default"),
            "define the join timestamp as TYPE datetime DEFAULT time::now()",
        ));
    }

    if !insert_is_rejected(&db, &insert_sql, valid_id).await? {
        return Err(Error::project(
            format!("unique index '{unique_index}' allows duplicate member IDs"),
            format!("make {unique_index} a UNIQUE index on {user_id_field}"),
        ));
    }

    if !insert_is_rejected(&db, &insert_sql, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("field '{user_id_field}' accepts an invalid Discord ID"),
            "use TYPE distime_user_id rather than a plain string",
        ));
    }

    let wrong_balance_sql = format!(
        "CREATE {table_name} SET {user_id_field} = $id, {balance_field} = 'not-an-integer'"
    );
    if !insert_is_rejected(&db, &wrong_balance_sql, "10000000000000002").await? {
        return Err(Error::project(
            format!("field '{balance_field}' accepts a non-integer value"),
            "define the Guild balance as TYPE int",
        ));
    }

    let wrong_timestamp_sql = format!(
        "CREATE {table_name} SET {user_id_field} = $id, {timestamp_field} = 'not-a-timestamp'"
    );
    if !insert_is_rejected(&db, &wrong_timestamp_sql, "10000000000000003").await? {
        return Err(Error::project(
            format!("field '{timestamp_field}' accepts a non-timestamp value"),
            "define the join timestamp as TYPE datetime",
        ));
    }

    let unknown_field_sql =
        format!("CREATE {table_name} SET {user_id_field} = $id, unexpected_story_field = true");
    if !insert_is_rejected(&db, &unknown_field_sql, "10000000000000004").await? {
        return Err(Error::project(
            format!("table '{table_name}' accepts an undeclared field"),
            "define the Guild member table as SCHEMAFULL",
        ));
    }

    Ok(())
}

async fn invoke_observer_event(
    db: &database::Connection,
    route: &manifest::resolve::EventRoute,
    event_name: &str,
    payload: serde_json::Value,
    delivery_id: Option<&str>,
) -> Result<()> {
    let tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!("could not begin observer verification: {error}"))
    })?;
    let mut metadata = serde_json::json!({
        "kind": "event",
        "event": event_name,
        "payload": payload.clone()
    });
    if let Some(id) = delivery_id {
        metadata["delivery_id"] = serde_json::json!(id);
    }
    let context = runtime::context::event(metadata, &route.system, &route.api, &payload);
    let body = serde_json::json!({ "event": payload });

    let reply = match database::apis::invoke(&tx, &route.api, body, context).await {
        Ok(reply) => reply,
        Err(error) => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                format!(
                    "observer API '{}' failed during event verification: {error}",
                    route.api
                ),
                "check the event handler and its persisted audit-entry schema",
            ));
        }
    };
    let outcome = match kernel::outcome::decode(reply) {
        Ok(outcome) => outcome,
        Err(error) => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                format!(
                    "observer API '{}' returned an invalid Distime response: {error}",
                    route.api
                ),
                "return a valid Distime response envelope from the event handler",
            ));
        }
    };
    if outcome.verdict != kernel::outcome::Verdict::Commit {
        tx.cancel().await.map_err(|error| {
            Error::internal(format!("could not cancel observer verification: {error}"))
        })?;
        return Err(Error::project(
            format!(
                "observer API '{}' rolled back a valid audit entry",
                route.api
            ),
            "persist the observed entry and return a committing Distime response",
        ));
    }
    tx.commit().await.map_err(|error| {
        Error::internal(format!("could not commit observer verification: {error}"))
    })?;
    Ok(())
}

/// Exercise a real project Gateway API twice with the same Discord audit-entry
/// identity. The observer must preserve provenance and make replay harmless.
async fn verify_observer_event_contract(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let event_name = required_config_string(objective, "event")?;
    let migration = required_config_string(objective, "migration")?;
    let table_name = required_config_string(objective, "table")?;
    let id_field = required_config_string(objective, "id_field")?;
    let guild_field = required_config_string(objective, "guild_field")?;
    let actor_field = required_config_string(objective, "actor_field")?;
    let target_field = required_config_string(objective, "target_field")?;
    let action_field = required_config_string(objective, "action_field")?;
    let reason_field = required_config_string(objective, "reason_field")?;
    let source_field = required_config_string(objective, "source_field")?;
    let payload_field = required_config_string(objective, "payload_field")?;
    let received_field = required_config_string(objective, "received_field")?;
    let unique_index = required_config_string(objective, "unique_index")?;

    let relative = Path::new(migration);
    let safe_relative_path = !relative.as_os_str().is_empty()
        && relative
            .extension()
            .and_then(|extension| extension.to_str())
            == Some("surql")
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !safe_relative_path {
        return Err(Error::project(
            format!(
                "objective '{}' has an invalid observer migration path '{migration}'",
                objective.id
            ),
            "set config.migration to a relative .surql file inside migrations/",
        ));
    }
    if !root.join("migrations").join(relative).is_file() {
        return Err(Error::project(
            format!("the observer migration 'migrations/{migration}' does not exist"),
            format!("create migrations/{migration} before verifying the Audit Chronicle"),
        ));
    }

    for (label, identifier) in [
        ("table", table_name),
        ("Discord entry ID field", id_field),
        ("guild ID field", guild_field),
        ("actor ID field", actor_field),
        ("target ID field", target_field),
        ("action type field", action_field),
        ("reason field", reason_field),
        ("source event field", source_field),
        ("raw payload field", payload_field),
        ("received timestamp field", received_field),
        ("unique index", unique_index),
    ] {
        if !valid_sql_identifier(identifier) {
            return Err(Error::project(
                format!(
                    "objective '{}' has an invalid {label} identifier '{identifier}'",
                    objective.id
                ),
                "use plain SurrealQL identifiers containing ASCII letters, digits, and underscores",
            ));
        }
    }

    let Some(route) = application
        .api_routes
        .events
        .iter()
        .find(|route| route.name == event_name)
    else {
        return Err(Error::project(
            format!("the Gateway event route '{event_name}' is not registered"),
            format!(
                "create events/{event_name}.surql with a matching API handler and typed event declaration"
            ),
        ));
    };

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated observer verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install observer verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during observer verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;
    database::apis::apply_feature_sources(&db, &application.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!(
                    "project feature installation failed during observer verification: {error}"
                ),
                "fix the event feature source and rerun distime story verify",
            )
        })?;

    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect the observer schema during objective verification: {error}"
        ))
    })?;
    let Some(table) = schema.table(table_name) else {
        return Err(Error::project(
            format!("the migration did not create the required observer table '{table_name}'"),
            format!("define the '{table_name}' table in migrations/{migration}"),
        ));
    };
    for field_name in [
        id_field,
        guild_field,
        actor_field,
        target_field,
        action_field,
        reason_field,
        source_field,
        payload_field,
        received_field,
    ] {
        if !table.fields.iter().any(|field| field.name == field_name) {
            return Err(Error::project(
                format!("observer table '{table_name}' is missing field '{field_name}'"),
                "define the Discord entry ID, guild, actor, target, action, reason, source, raw payload, and received timestamp fields",
            ));
        }
    }
    if !table.indexes.iter().any(|name| name == unique_index) {
        return Err(Error::project(
            format!("observer table '{table_name}' is missing unique index '{unique_index}'"),
            format!("define {unique_index} as a UNIQUE index on {id_field}"),
        ));
    }

    let entry_id = "10000000000000001";
    let guild_id = "10000000000000002";
    let actor_id = "10000000000000003";
    let target_id = "10000000000000004";
    let payload = serde_json::json!({
        "id": entry_id,
        "guild_id": guild_id,
        "action_type": 1,
        "user_id": actor_id,
        "target_id": target_id,
        "reason": "Lantern Guild observer verification",
        "changes": [],
        "options": null
    });

    invoke_observer_event(&db, route, event_name, payload.clone(), None).await?;
    let mut replay_payload = payload.clone();
    replay_payload["reason"] = serde_json::Value::String("conflicting replay detail".into());
    invoke_observer_event(&db, route, event_name, replay_payload, None).await?;

    let query = format!("SELECT * FROM {table_name} WHERE {id_field} = $entry_id LIMIT 2");
    let mut response = db
        .query(&query)
        .bind(("entry_id", entry_id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not query the persisted audit entry: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!("could not read the persisted audit entry: {error}"))
        })?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode the persisted audit entry: {error}"
        ))
    })?;
    if rows.len() != 1 {
        return Err(Error::project(
            format!(
                "the observer persisted {} rows for one Discord audit entry",
                rows.len()
            ),
            "key the durable audit entry by Discord's event ID and make replay idempotent (for example, INSERT IGNORE with a stable record ID)",
        ));
    }

    let stored = &rows[0];
    let provenance_ok = stored.get(guild_field).and_then(serde_json::Value::as_str)
        == Some(guild_id)
        && stored.get(actor_field).and_then(serde_json::Value::as_str) == Some(actor_id)
        && stored.get(target_field).and_then(serde_json::Value::as_str) == Some(target_id)
        && stored.get(action_field).and_then(serde_json::Value::as_i64) == Some(1)
        && stored.get(reason_field).and_then(serde_json::Value::as_str)
            == Some("Lantern Guild observer verification")
        && stored.get(source_field).and_then(serde_json::Value::as_str) == Some(event_name)
        && stored
            .get(payload_field)
            .and_then(|value| value.get("id"))
            .and_then(serde_json::Value::as_str)
            == Some(entry_id)
        && stored
            .get(payload_field)
            .and_then(|value| value.get("reason"))
            .and_then(serde_json::Value::as_str)
            == Some("Lantern Guild observer verification")
        && stored
            .get(received_field)
            .is_some_and(|value| !value.is_null());
    if !provenance_ok {
        return Err(Error::project(
            "the persisted audit entry is missing source context or raw event evidence",
            "preserve the guild, actor, target, action type, reason, source event, raw payload, and received timestamp",
        ));
    }

    let duplicate_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'duplicate probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_probe, entry_id).await? {
        return Err(Error::project(
            format!("unique index '{unique_index}' allows duplicate Discord audit entry IDs"),
            format!("make {unique_index} a UNIQUE index on {id_field}"),
        ));
    }

    let invalid_id_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'invalid ID probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_id_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("observer field '{id_field}' accepts a non-Snowflake value"),
            "define Discord IDs with TYPE distime_snowflake (or a semantic alias)",
        ));
    }

    let invalid_guild_probe = format!(
        "CREATE {table_name} SET {id_field} = '10000000000000006', {guild_field} = $id, {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'invalid guild probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_guild_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("observer field '{guild_field}' accepts a non-Snowflake value"),
            "define the guild ID with TYPE distime_snowflake",
        ));
    }

    let invalid_actor_probe = format!(
        "CREATE {table_name} SET {id_field} = '10000000000000007', {guild_field} = '{guild_id}', {actor_field} = $id, {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'invalid actor probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_actor_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("observer field '{actor_field}' accepts a non-Snowflake value"),
            "define the actor ID with TYPE option<distime_user_id>",
        ));
    }

    let invalid_target_probe = format!(
        "CREATE {table_name} SET {id_field} = '10000000000000008', {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = $id, {action_field} = 1, {reason_field} = 'invalid target probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_target_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("observer field '{target_field}' accepts a non-Snowflake value"),
            "define the target ID with TYPE option<distime_snowflake>",
        ));
    }

    let invalid_action_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 'not-an-integer', {reason_field} = 'invalid action probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_action_probe, "10000000000000009").await? {
        return Err(Error::project(
            format!("observer field '{action_field}' accepts a non-integer action type"),
            "define the action type as int",
        ));
    }

    let invalid_received_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'invalid timestamp probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = 'not-a-timestamp'"
    );
    if !insert_is_rejected(&db, &invalid_received_probe, "10000000000000010").await? {
        return Err(Error::project(
            format!("observer field '{received_field}' accepts a non-timestamp value"),
            "define the received timestamp as datetime",
        ));
    }

    let invalid_payload_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'invalid payload probe', {source_field} = '{event_name}', {payload_field} = 'not-an-object', {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_payload_probe, "10000000000000012").await? {
        return Err(Error::project(
            format!("observer field '{payload_field}' accepts a non-object payload"),
            "define the raw Gateway payload as TYPE object FLEXIBLE",
        ));
    }

    let strict_probe = format!(
        "CREATE {table_name} SET {id_field} = $id, {guild_field} = '{guild_id}', {actor_field} = '{actor_id}', {target_field} = '{target_id}', {action_field} = 1, {reason_field} = 'strict schema probe', {source_field} = '{event_name}', {payload_field} = {{}}, {received_field} = time::now(), unexpected_story_field = true"
    );
    if !insert_is_rejected(&db, &strict_probe, "10000000000000011").await? {
        return Err(Error::project(
            format!("observer table '{table_name}' accepts undeclared fields"),
            "define the audit-entry table as SCHEMAFULL",
        ));
    }

    Ok(())
}

/// Verify an AutoMod observer against Distime's durable event-receipt identity.
/// Discord's execution payload has no event ID, so the project must use
/// ctx.delivery_id rather than inventing a Discord request ID.
async fn verify_automod_observer_contract(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let event_name = required_config_string(objective, "event")?;
    let migration = required_config_string(objective, "migration")?;
    let table_name = required_config_string(objective, "table")?;
    let delivery_field = required_config_string(objective, "delivery_field")?;
    let guild_field = required_config_string(objective, "guild_field")?;
    let user_field = required_config_string(objective, "user_field")?;
    let rule_field = required_config_string(objective, "rule_field")?;
    let trigger_field = required_config_string(objective, "trigger_field")?;
    let action_field = required_config_string(objective, "action_field")?;
    let channel_field = required_config_string(objective, "channel_field")?;
    let message_field = required_config_string(objective, "message_field")?;
    let alert_field = required_config_string(objective, "alert_message_field")?;
    let source_field = required_config_string(objective, "source_field")?;
    let received_field = required_config_string(objective, "received_field")?;
    let unique_index = required_config_string(objective, "unique_index")?;

    let relative = Path::new(migration);
    let safe_relative_path = !relative.as_os_str().is_empty()
        && relative
            .extension()
            .and_then(|extension| extension.to_str())
            == Some("surql")
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !safe_relative_path {
        return Err(Error::project(
            format!(
                "objective '{}' has an invalid AutoMod migration path '{migration}'",
                objective.id
            ),
            "set config.migration to a relative .surql file inside migrations/",
        ));
    }
    if !root.join("migrations").join(relative).is_file() {
        return Err(Error::project(
            format!("the AutoMod migration 'migrations/{migration}' does not exist"),
            format!("create migrations/{migration} before verifying the Observatory"),
        ));
    }

    for (label, identifier) in [
        ("table", table_name),
        ("delivery ID field", delivery_field),
        ("guild ID field", guild_field),
        ("user ID field", user_field),
        ("rule ID field", rule_field),
        ("trigger type field", trigger_field),
        ("action type field", action_field),
        ("channel ID field", channel_field),
        ("message ID field", message_field),
        ("alert message ID field", alert_field),
        ("source event field", source_field),
        ("received timestamp field", received_field),
        ("unique index", unique_index),
    ] {
        if !valid_sql_identifier(identifier) {
            return Err(Error::project(
                format!(
                    "objective '{}' has an invalid {label} identifier '{identifier}'",
                    objective.id
                ),
                "use plain SurrealQL identifiers containing ASCII letters, digits, and underscores",
            ));
        }
    }

    let Some(route) = application
        .api_routes
        .events
        .iter()
        .find(|route| route.name == event_name)
    else {
        return Err(Error::project(
            format!("the Gateway event route '{event_name}' is not registered"),
            format!(
                "create events/{event_name}.surql with a matching API handler and typed event declaration"
            ),
        ));
    };

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated AutoMod verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install AutoMod verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during AutoMod verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;
    database::apis::apply_feature_sources(&db, &application.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!("project feature installation failed during AutoMod verification: {error}"),
                "fix the AutoMod event feature and rerun distime story verify",
            )
        })?;

    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect the AutoMod schema during objective verification: {error}"
        ))
    })?;
    let Some(table) = schema.table(table_name) else {
        return Err(Error::project(
            format!("the migration did not create the AutoMod table '{table_name}'"),
            format!("define the '{table_name}' table in migrations/{migration}"),
        ));
    };
    for field_name in [
        delivery_field,
        guild_field,
        user_field,
        rule_field,
        trigger_field,
        action_field,
        channel_field,
        message_field,
        alert_field,
        source_field,
        received_field,
    ] {
        if !table.fields.iter().any(|field| field.name == field_name) {
            return Err(Error::project(
                format!("AutoMod table '{table_name}' is missing field '{field_name}'"),
                "define the durable receipt, guild, user, rule, trigger/action, optional channel/message, source, and received-time fields",
            ));
        }
    }
    if !table.indexes.iter().any(|name| name == unique_index) {
        return Err(Error::project(
            format!("AutoMod table '{table_name}' is missing unique index '{unique_index}'"),
            format!("define {unique_index} as a UNIQUE index on {delivery_field}"),
        ));
    }

    for forbidden in ["content", "matched_keyword", "matched_content", "payload"] {
        if table.fields.iter().any(|field| field.name == forbidden) {
            return Err(Error::project(
                format!("AutoMod table '{table_name}' stores unnecessary field '{forbidden}'"),
                "minimise the Observatory to execution metadata; do not persist message content, matched content, or the raw event payload",
            ));
        }
    }

    let delivery_id = "durable-receipt-42";
    let guild_id = "10000000000000001";
    let user_id = "10000000000000002";
    let rule_id = "10000000000000003";
    let channel_id = "10000000000000004";
    let message_id = "10000000000000005";
    let alert_message_id = "10000000000000006";
    let payload = serde_json::json!({
        "guild_id": guild_id,
        "action": { "type": 1 },
        "rule_id": rule_id,
        "rule_trigger_type": 1,
        "user_id": user_id,
        "channel_id": channel_id,
        "message_id": message_id,
        "alert_system_message_id": alert_message_id
    });

    invoke_observer_event(&db, route, event_name, payload.clone(), Some(delivery_id)).await?;
    let mut replay_payload = payload.clone();
    replay_payload["rule_id"] = serde_json::Value::String("10000000000000007".into());
    replay_payload["action"]["type"] = serde_json::json!(2);
    invoke_observer_event(&db, route, event_name, replay_payload, Some(delivery_id)).await?;

    let query = format!("SELECT * FROM {table_name} WHERE {delivery_field} = $delivery_id LIMIT 2");
    let mut response = db
        .query(&query)
        .bind(("delivery_id", delivery_id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not query the persisted AutoMod execution: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not read the persisted AutoMod execution: {error}"
            ))
        })?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode the persisted AutoMod execution: {error}"
        ))
    })?;
    if rows.len() != 1 {
        return Err(Error::project(
            format!(
                "the AutoMod observer persisted {} rows for one durable event receipt",
                rows.len()
            ),
            "use ctx.delivery_id as the stable record identity and make replays idempotent",
        ));
    }

    let stored = &rows[0];
    let provenance_ok = stored
        .get(delivery_field)
        .and_then(serde_json::Value::as_str)
        == Some(delivery_id)
        && stored.get(guild_field).and_then(serde_json::Value::as_str) == Some(guild_id)
        && stored.get(user_field).and_then(serde_json::Value::as_str) == Some(user_id)
        && stored.get(rule_field).and_then(serde_json::Value::as_str) == Some(rule_id)
        && stored
            .get(trigger_field)
            .and_then(serde_json::Value::as_i64)
            == Some(1)
        && stored.get(action_field).and_then(serde_json::Value::as_i64) == Some(1)
        && stored
            .get(channel_field)
            .and_then(serde_json::Value::as_str)
            == Some(channel_id)
        && stored
            .get(message_field)
            .and_then(serde_json::Value::as_str)
            == Some(message_id)
        && stored.get(alert_field).and_then(serde_json::Value::as_str) == Some(alert_message_id)
        && stored.get(source_field).and_then(serde_json::Value::as_str) == Some(event_name)
        && stored
            .get(received_field)
            .is_some_and(|value| !value.is_null());
    if !provenance_ok {
        return Err(Error::project(
            "the AutoMod execution is missing source metadata or did not preserve its first delivery",
            "store the durable receipt ID, guild/user/rule IDs, trigger/action types, optional message references, source event, and received time without overwriting on replay",
        ));
    }

    let duplicate_probe = format!(
        "CREATE {table_name} SET {delivery_field} = $id, {guild_field} = '{guild_id}', {user_field} = '{user_id}', {rule_field} = '{rule_id}', {trigger_field} = 1, {action_field} = 1, {source_field} = '{event_name}', {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_probe, delivery_id).await? {
        return Err(Error::project(
            format!("unique index '{unique_index}' allows duplicate delivery IDs"),
            format!("make {unique_index} a UNIQUE index on {delivery_field}"),
        ));
    }

    let invalid_guild_probe = format!(
        "CREATE {table_name} SET {delivery_field} = 'invalid-guild-probe', {guild_field} = $id, {user_field} = '{user_id}', {rule_field} = '{rule_id}', {trigger_field} = 1, {action_field} = 1, {source_field} = '{event_name}', {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_guild_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("AutoMod field '{guild_field}' accepts an invalid Snowflake"),
            "define the guild ID with TYPE distime_snowflake",
        ));
    }

    let invalid_user_probe = format!(
        "CREATE {table_name} SET {delivery_field} = 'invalid-user-probe', {guild_field} = '{guild_id}', {user_field} = $id, {rule_field} = '{rule_id}', {trigger_field} = 1, {action_field} = 1, {source_field} = '{event_name}', {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_user_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("AutoMod field '{user_field}' accepts an invalid Snowflake"),
            "define the user ID with TYPE distime_user_id",
        ));
    }

    let invalid_rule_probe = format!(
        "CREATE {table_name} SET {delivery_field} = 'invalid-rule-probe', {guild_field} = '{guild_id}', {user_field} = '{user_id}', {rule_field} = $id, {trigger_field} = 1, {action_field} = 1, {source_field} = '{event_name}', {received_field} = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_rule_probe, "not-a-discord-id").await? {
        return Err(Error::project(
            format!("AutoMod field '{rule_field}' accepts an invalid Snowflake"),
            "define the rule ID with TYPE distime_snowflake",
        ));
    }

    let strict_probe = format!(
        "CREATE {table_name} SET {delivery_field} = 'strict-schema-probe', {guild_field} = '{guild_id}', {user_field} = '{user_id}', {rule_field} = '{rule_id}', {trigger_field} = 1, {action_field} = 1, {source_field} = '{event_name}', {received_field} = time::now(), unexpected_story_field = true"
    );
    if !insert_is_rejected(&db, &strict_probe, "unused").await? {
        return Err(Error::project(
            format!("AutoMod table '{table_name}' accepts undeclared fields"),
            "define the AutoMod execution table as SCHEMAFULL",
        ));
    }

    Ok(())
}

/// Result of checking a story objective against the real project.
#[derive(Debug)]
pub enum ObjectiveOutcome {
    /// The project's implementation does not yet satisfy the acceptance checks.
    NeedsWork(Error),
    /// The verifier or an external dependency prevented a fair check.
    Blocked(Error),
    /// Every authored acceptance check passed.
    Verified,
}

fn contains_blocking_error(error: &Error) -> bool {
    match error {
        Error::Internal(_) | Error::Engine(_) | Error::Discord(_) => true,
        Error::Batch(errors) => errors.iter().any(contains_blocking_error),
        _ => false,
    }
}

fn classify(result: Result<()>) -> ObjectiveOutcome {
    match result {
        Ok(()) => ObjectiveOutcome::Verified,
        Err(error) if contains_blocking_error(&error) => ObjectiveOutcome::Blocked(error),
        Err(error) => ObjectiveOutcome::NeedsWork(error),
    }
}

/// Evaluate an objective without confusing a project defect with a verifier outage.
///
/// The lower-level `check` function remains available to tests and callers that
/// need the original diagnostic result.
pub async fn evaluate(root: &Path, objective: &Objective) -> ObjectiveOutcome {
    classify(check(root, objective).await)
}

/// Verify an objective against the project's real declaration and API pipeline.
///
/// Observer objectives additionally execute a synthetic Gateway event against
/// the installed project handler. This never contacts Discord or proves the
/// bot has the required live permissions or Gateway visibility.
pub async fn check(root: &Path, objective: &Objective) -> Result<()> {
    let (mut units, mut errors) = project::inspect(root);
    if !errors.is_empty() {
        return Err(Error::batch(errors));
    }

    errors.extend(project::resolve_apis(&mut units, root).await);
    errors.extend(project::check_collisions(&units));
    if !errors.is_empty() {
        return Err(Error::batch(errors));
    }

    let application = units.first().ok_or_else(|| {
        Error::project(
            "no application resources were found",
            "run this objective from the root of a Distime application",
        )
    })?;

    match objective.check.kind.as_str() {
        "project_valid" => Ok(()),
        "migration_file" => {
            let migration = required_config_string(objective, "path")?;
            let relative = Path::new(migration);
            let safe_relative_path = !relative.as_os_str().is_empty()
                && relative
                    .extension()
                    .and_then(|extension| extension.to_str())
                    == Some("surql")
                && relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)));
            if !safe_relative_path {
                return Err(Error::project(
                    format!(
                        "objective '{}' has an invalid migration path '{migration}'",
                        objective.id
                    ),
                    "set config.path to a relative .surql file inside migrations/; do not use absolute paths or parent-directory components",
                ));
            }
            if !root.join("migrations").join(relative).is_file() {
                return Err(Error::project(
                    format!("the required migration 'migrations/{migration}' does not exist"),
                    format!("create migrations/{migration}, then run 'distime story verify' again"),
                ));
            }
            if objective.check.config.get("table").is_some() {
                verify_migration_contract(root, objective).await
            } else {
                Ok(())
            }
        }
        "observer_event" => verify_observer_event_contract(root, application, objective).await,
        "observer_automod" => verify_automod_observer_contract(root, application, objective).await,
        "command" => {
            let id = required_config_string(objective, "id")?;
            if application
                .api_routes
                .commands
                .values()
                .any(|route| route.id == id)
            {
                Ok(())
            } else {
                Err(Error::project(
                    format!("the command with Distime ID '{id}' is not registered"),
                    format!(
                        "create a commands/<name>.surql feature with a resolved command declaration using id: \"{id}\" and its matching API route"
                    ),
                ))
            }
        }
        "view" => {
            let name = required_config_string(objective, "name")?;
            if application
                .routes
                .views
                .values()
                .any(|view| view.name == name)
            {
                Ok(())
            } else {
                Err(Error::project(
                    format!("the view '{name}' is not registered"),
                    format!(
                        "create views/{name}.surql and return a valid fn::distime::declare::view declaration"
                    ),
                ))
            }
        }
        "job" => {
            let name = required_config_string(objective, "name")?;
            if application
                .api_routes
                .jobs
                .values()
                .any(|route| route.name == name)
            {
                Ok(())
            } else {
                Err(Error::project(
                    format!("the scheduled job '{name}' is not registered"),
                    format!(
                        "create jobs/{name}.surql with a matching API handler and typed fn::distime::declare::job declaration"
                    ),
                ))
            }
        }
        "gateway_event" => {
            let event = required_config_string(objective, "event")?;
            if application
                .api_routes
                .events
                .iter()
                .any(|route| route.name == event)
            {
                Ok(())
            } else {
                Err(Error::project(
                    format!("the Gateway event route '{event}' is not registered"),
                    format!(
                        "create events/{event}.surql with a matching API handler and typed fn::distime::declare::event declaration"
                    ),
                ))
            }
        }
        kind => Err(Error::project(
            format!("no project verifier is registered for objective check kind '{kind}'"),
            "use a check kind supported by the project verification adapter",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, ObjectiveOutcome, check, classify};
    use crate::commands::story::engine::{Objective, ObjectiveCheck, SourceLocation};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn objective_outcomes_distinguish_project_work_from_blocked_verification() {
        assert!(matches!(
            classify(Ok(())),
            ObjectiveOutcome::Verified
        ));
        assert!(matches!(
            classify(Err(Error::project("missing field", "define the field"))),
            ObjectiveOutcome::NeedsWork(_)
        ));
        assert!(matches!(
            classify(Err(Error::internal("isolated database unavailable"))),
            ObjectiveOutcome::Blocked(_)
        ));
        assert!(matches!(
            classify(Err(Error::outbound(
                "objective verifier",
                "Discord lookup",
                "rate limited"
            ))),
            ObjectiveOutcome::Blocked(_)
        ));
        assert!(matches!(
            classify(Err(Error::batch(vec![
                Error::project("missing declaration", "add the declaration"),
                Error::internal("verifier process failed"),
            ]))),
            ObjectiveOutcome::Blocked(_)
        ));
    }

    fn temporary_root() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "distime-story-objective-{}-{nonce}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn audit_objective() -> Objective {
        Objective {
            id: "observe-audit-records".into(),
            title: "Open the audit listening post".into(),
            instructions: "Declare the guild audit log event route.".into(),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: "gateway_event".into(),
                config: serde_json::json!({
                    "event": "guild_audit_log_entry_create"
                }),
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    #[tokio::test]
    async fn gateway_event_objective_requires_a_resolved_event_api() {
        let root = temporary_root();
        let events = root.join("events");
        fs::create_dir_all(&events).expect("event feature directory should be created");

        let objective = audit_objective();
        let missing = check(&root, &objective)
            .await
            .expect_err("an absent event route must not satisfy the objective");
        assert!(
            missing.to_string().contains("not registered"),
            "unexpected missing-route error: {missing}"
        );

        fs::write(
            events.join("guild_audit_log_entry_create.surql"),
            r#"DEFINE API OVERWRITE "/aud"
    FOR post
    PERMISSIONS NONE
    THEN {
        RETURN { received: $request.body.event };
    };

RETURN fn::distime::declare::event({
    id: "aud",
    ignore_bots: false,
    channels: []
});"#,
        )
        .expect("event API source should be written");

        check(&root, &objective)
            .await
            .expect("the resolved event API should satisfy the objective");

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }
    fn observer_event_objective() -> Objective {
        Objective {
            id: "persist-audit-entry".into(),
            title: "Persist a Discord audit entry".into(),
            instructions: "Preserve an audit-entry event idempotently.".into(),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: "observer_event".into(),
                config: serde_json::json!({
                    "event": "guild_audit_log_entry_create",
                    "migration": "V1__audit_chronicle.surql",
                    "table": "guild_audit_entry",
                    "id_field": "discord_id",
                    "guild_field": "guild_id",
                    "actor_field": "actor_id",
                    "target_field": "target_id",
                    "action_field": "action_type",
                    "reason_field": "reason",
                    "source_field": "source_event",
                    "payload_field": "payload",
                    "received_field": "received_at",
                    "unique_index": "guild_audit_entry_discord_id"
                }),
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    fn audit_migration() -> &'static str {
        r#"DEFINE TABLE OVERWRITE guild_audit_entry SCHEMAFULL;
DEFINE FIELD OVERWRITE discord_id ON guild_audit_entry TYPE distime_snowflake;
DEFINE FIELD OVERWRITE guild_id ON guild_audit_entry TYPE distime_snowflake;
DEFINE FIELD OVERWRITE actor_id ON guild_audit_entry TYPE option<distime_user_id>;
DEFINE FIELD OVERWRITE target_id ON guild_audit_entry TYPE option<distime_snowflake>;
DEFINE FIELD OVERWRITE action_type ON guild_audit_entry TYPE int;
DEFINE FIELD OVERWRITE reason ON guild_audit_entry TYPE option<string>;
DEFINE FIELD OVERWRITE source_event ON guild_audit_entry TYPE string;
DEFINE FIELD OVERWRITE payload ON guild_audit_entry TYPE object FLEXIBLE;
DEFINE FIELD OVERWRITE received_at ON guild_audit_entry TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE guild_audit_entry_discord_id ON guild_audit_entry FIELDS discord_id UNIQUE;"#
    }

    fn audit_event_source(persist: bool) -> String {
        let handler = if persist {
            r#"LET $entry = $request.body.event;
INSERT IGNORE INTO guild_audit_entry {
    id: type::record('guild_audit_entry', $entry.id),
    discord_id: $entry.id,
    guild_id: $entry.guild_id,
    actor_id: $entry.user_id,
    target_id: $entry.target_id,
    action_type: $entry.action_type,
    reason: $entry.reason,
    source_event: 'guild_audit_log_entry_create',
    payload: $entry,
    received_at: time::now()
};
RETURN fn::distime::none();"#
        } else {
            "RETURN fn::distime::none();"
        };
        format!(
            r#"DEFINE API OVERWRITE "/aud" FOR post PERMISSIONS NONE THEN {{
{handler}
}};
RETURN fn::distime::declare::event({{ id: "aud", ignore_bots: false, channels: [] }});"#
        )
    }

    #[tokio::test]
    async fn observer_event_objective_executes_the_handler_and_checks_idempotent_provenance() {
        let root = temporary_root();
        let migrations = root.join("migrations");
        let events = root.join("events");
        fs::create_dir_all(&migrations).expect("migration directory should be created");
        fs::create_dir_all(&events).expect("event directory should be created");
        fs::write(
            migrations.join("V1__audit_chronicle.surql"),
            audit_migration(),
        )
        .expect("audit migration should be written");
        fs::write(
            events.join("guild_audit_log_entry_create.surql"),
            audit_event_source(true),
        )
        .expect("audit observer feature should be written");

        let objective = observer_event_objective();
        check(&root, &objective)
            .await
            .expect("an idempotent observer should persist source-backed evidence");

        fs::write(
            events.join("guild_audit_log_entry_create.surql"),
            audit_event_source(false),
        )
        .expect("empty observer handler should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("a handler that discards the event must not satisfy the objective");
        assert!(
            error.to_string().contains("persisted 0 rows"),
            "unexpected empty observer error: {error}"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn automod_observer_objective() -> Objective {
        Objective {
            id: "persist-automod-execution".into(),
            title: "Observe an AutoMod execution".into(),
            instructions: "Store metadata idempotently.".into(),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: "observer_automod".into(),
                config: serde_json::json!({
                    "event": "auto_moderation_action_execution",
                    "migration": "V3__automod_observatory.surql",
                    "table": "automod_execution",
                    "delivery_field": "delivery_id",
                    "guild_field": "guild_id",
                    "user_field": "user_id",
                    "rule_field": "rule_id",
                    "trigger_field": "rule_trigger_type",
                    "action_field": "action_type",
                    "channel_field": "channel_id",
                    "message_field": "message_id",
                    "alert_message_field": "alert_system_message_id",
                    "source_field": "source_event",
                    "received_field": "received_at",
                    "unique_index": "automod_execution_delivery"
                }),
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    fn automod_migration() -> &'static str {
        r#"DEFINE TABLE OVERWRITE automod_execution SCHEMAFULL;
DEFINE FIELD OVERWRITE delivery_id ON automod_execution TYPE string;
DEFINE FIELD OVERWRITE guild_id ON automod_execution TYPE distime_snowflake;
DEFINE FIELD OVERWRITE user_id ON automod_execution TYPE distime_user_id;
DEFINE FIELD OVERWRITE rule_id ON automod_execution TYPE distime_snowflake;
DEFINE FIELD OVERWRITE rule_trigger_type ON automod_execution TYPE int;
DEFINE FIELD OVERWRITE action_type ON automod_execution TYPE int;
DEFINE FIELD OVERWRITE channel_id ON automod_execution TYPE option<distime_snowflake>;
DEFINE FIELD OVERWRITE message_id ON automod_execution TYPE option<distime_snowflake>;
DEFINE FIELD OVERWRITE alert_system_message_id ON automod_execution TYPE option<distime_snowflake>;
DEFINE FIELD OVERWRITE source_event ON automod_execution TYPE string;
DEFINE FIELD OVERWRITE received_at ON automod_execution TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE automod_execution_delivery ON automod_execution FIELDS delivery_id UNIQUE;"#
    }

    fn automod_event_source(persist: bool) -> String {
        let handler = if persist {
            r#"LET $execution = $request.body.event;
LET $delivery = $request.context.delivery_id;
INSERT IGNORE INTO automod_execution {
    id: type::record('automod_execution', $delivery),
    delivery_id: $delivery,
    guild_id: $execution.guild_id,
    user_id: $execution.user_id,
    rule_id: $execution.rule_id,
    rule_trigger_type: $execution.rule_trigger_type,
    action_type: $execution.action.type,
    channel_id: $execution.channel_id,
    message_id: $execution.message_id,
    alert_system_message_id: $execution.alert_system_message_id,
    source_event: 'auto_moderation_action_execution',
    received_at: time::now()
};
RETURN fn::distime::none();"#
        } else {
            "RETURN fn::distime::none();"
        };
        format!(
            r#"DEFINE API OVERWRITE "/amo" FOR post PERMISSIONS NONE THEN {{
{handler}
}};
RETURN fn::distime::declare::event({{ id: "amo", ignore_bots: false, channels: [] }});"#
        )
    }

    #[tokio::test]
    async fn automod_observer_uses_delivery_id_and_keeps_replays_idempotent() {
        let root = temporary_root();
        let migrations = root.join("migrations");
        let events = root.join("events");
        fs::create_dir_all(&migrations).expect("migration directory should be created");
        fs::create_dir_all(&events).expect("event directory should be created");
        fs::write(
            migrations.join("V3__automod_observatory.surql"),
            automod_migration(),
        )
        .expect("AutoMod migration should be written");
        fs::write(
            events.join("auto_moderation_action_execution.surql"),
            automod_event_source(true),
        )
        .expect("AutoMod observer feature should be written");

        let objective = automod_observer_objective();
        check(&root, &objective)
            .await
            .expect("a durable AutoMod observer should persist minimal execution metadata");

        fs::write(
            events.join("auto_moderation_action_execution.surql"),
            automod_event_source(false),
        )
        .expect("empty AutoMod handler should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("a handler that discards the AutoMod event must not satisfy the objective");
        assert!(
            error.to_string().contains("persisted 0 rows"),
            "unexpected empty AutoMod observer error: {error}"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn project_objective(id: &str, kind: &str, config: serde_json::Value) -> Objective {
        Objective {
            id: id.into(),
            title: format!("Verify {id}"),
            instructions: format!("Complete {id}."),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: kind.into(),
                config,
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    #[tokio::test]
    async fn project_artifact_objectives_check_resolved_features() {
        let root = temporary_root();
        for directory in ["migrations", "commands", "views", "events", "jobs"] {
            fs::create_dir_all(root.join(directory)).expect("project directory should be created");
        }
        fs::write(
            root.join("migrations/V1__guild_ledger.surql"),
            "DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;\nDEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;\nDEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;\nDEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();\nDEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;",
        ).expect("ledger migration should be written");
        fs::write(root.join("commands/balance.surql"), r#"DEFINE API OVERWRITE "/bal"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $member = (SELECT gold FROM guild_member WHERE user_id = $request.context.user_id)[0];
        LET $gold = $member.gold ?? 0;
        fn::distime::reply({ content: "Your guild balance is " + <string>$gold + " gold.", ephemeral: true });
    };

RETURN fn::distime::declare::command({ id: "bal", description: "Show the guild balance", options: [] });"#)
            .expect("command source should be written");
        fs::write(
            root.join("views/marketplace.surql"),
            r#"RETURN fn::distime::declare::view({
    id: "vw1",
    type: "container",
    accent_color: "violet.9",
    components: [
        { type: "text_display", content: "The Lantern Guild Marketplace" },
        { type: "text_display", content: "{name} — {price} gold", each: true }
    ],
    empty: "The stalls are quiet today."
});"#,
        )
        .expect("view source should be written");
        fs::write(
            root.join("events/guild_audit_log_entry_create.surql"),
            r#"DEFINE API OVERWRITE "/aud"
    FOR post
    PERMISSIONS NONE
    THEN { RETURN { received: $request.body.event }; };

RETURN fn::distime::declare::event({ id: "aud", ignore_bots: false, channels: [] });"#,
        )
        .expect("event source should be written");
        fs::write(
            root.join("jobs/daily-report.surql"),
            r#"DEFINE API OVERWRITE "/job"
    FOR post
    PERMISSIONS NONE
    THEN { fn::distime::none(); };

RETURN fn::distime::declare::job({ id: "job", cron: "0 9 * * *" });"#,
        )
        .expect("job source should be written");

        let objectives = [
            project_objective("project", "project_valid", serde_json::json!({})),
            project_objective(
                "migration",
                "migration_file",
                serde_json::json!({
                    "path": "V1__guild_ledger.surql",
                    "table": "guild_member",
                    "user_id_field": "user_id",
                    "balance_field": "gold",
                    "timestamp_field": "joined_at",
                    "unique_index": "guild_member_user"
                }),
            ),
            project_objective("command", "command", serde_json::json!({"id":"bal"})),
            project_objective("view", "view", serde_json::json!({"name":"marketplace"})),
            project_objective(
                "event",
                "gateway_event",
                serde_json::json!({"event":"guild_audit_log_entry_create"}),
            ),
            project_objective("job", "job", serde_json::json!({"name":"daily-report"})),
        ];
        for objective in &objectives {
            check(&root, objective).await.unwrap_or_else(|error| {
                panic!("objective '{}' should resolve: {error:#?}", objective.id)
            });
        }

        let migration_objective = project_objective(
            "migration-contract",
            "migration_file",
            serde_json::json!({
                "path": "V1__guild_ledger.surql",
                "table": "guild_member",
                "user_id_field": "user_id",
                "balance_field": "gold",
                "timestamp_field": "joined_at",
                "unique_index": "guild_member_user"
            }),
        );

        fs::write(
            root.join("migrations/V1__guild_ledger.surql"),
            "DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;\nDEFINE FIELD OVERWRITE user_id ON guild_member TYPE string;\nDEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;\nDEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();\nDEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;",
        )
        .expect("weak user ID migration should be written");
        let error = check(&root, &migration_objective)
            .await
            .expect_err("a plain string must not satisfy the Discord ID contract");
        assert!(
            error.to_string().contains("invalid Discord ID"),
            "unexpected weak user ID error: {error}"
        );

        fs::write(
            root.join("migrations/V1__guild_ledger.surql"),
            "DEFINE TABLE OVERWRITE guild_member SCHEMALESS;\nDEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;\nDEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;\nDEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();\nDEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;",
        )
        .expect("schemaless migration should be written");
        let error = check(&root, &migration_objective)
            .await
            .expect_err("a schemaless table must not satisfy the Guild ledger contract");
        assert!(
            error.to_string().contains("undeclared field")
                || error.to_string().contains("SCHEMAFULL"),
            "unexpected schema mode error: {error}"
        );

        let missing = project_objective(
            "missing",
            "migration_file",
            serde_json::json!({"path":"V2__missing.surql"}),
        );
        assert!(check(&root, &missing).await.is_err());
        let unsafe_path = project_objective(
            "unsafe",
            "migration_file",
            serde_json::json!({"path":"../outside.surql"}),
        );
        let error = check(&root, &unsafe_path)
            .await
            .expect_err("unsafe migration path must fail");
        assert!(error.to_string().contains("invalid migration path"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }
}
