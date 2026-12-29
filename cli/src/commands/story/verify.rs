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

async fn insert_is_rejected(db: &database::Connection, sql: &str, id: &str) -> bool {
    match db
        .query(sql)
        .bind(("id", id.to_owned()))
        .await
    {
        Ok(response) => response.check().is_err(),
        Err(_) => true,
    }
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

    let db = database::connect_memory()
        .await
        .map_err(|error| Error::internal(format!("could not start isolated schema verifier: {error}")))?;
    database::stdlib::bootstrap(&db)
        .await
        .map_err(|error| Error::internal(format!("could not install verifier standard library: {error}")))?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during schema verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;

    let schema = database::schema::introspect(&db)
        .await
        .map_err(|error| {
            Error::migration(
                format!("could not inspect the migrated schema: {error}"),
                "check the database schema definitions",
            )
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
        Error::internal(format!("could not decode the inserted Guild member: {error}"))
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

    if !insert_is_rejected(&db, &insert_sql, valid_id).await {
        return Err(Error::project(
            format!("unique index '{unique_index}' allows duplicate member IDs"),
            format!("make {unique_index} a UNIQUE index on {user_id_field}"),
        ));
    }

    if !insert_is_rejected(&db, &insert_sql, "not-a-discord-id").await {
        return Err(Error::project(
            format!("field '{user_id_field}' accepts an invalid Discord ID"),
            "use TYPE distime_user_id rather than a plain string",
        ));
    }

    let wrong_balance_sql = format!(
        "CREATE {table_name} SET {user_id_field} = $id, {balance_field} = 'not-an-integer'"
    );
    if !insert_is_rejected(&db, &wrong_balance_sql, "10000000000000002").await {
        return Err(Error::project(
            format!("field '{balance_field}' accepts a non-integer value"),
            "define the Guild balance as TYPE int",
        ));
    }

    let wrong_timestamp_sql = format!(
        "CREATE {table_name} SET {user_id_field} = $id, {timestamp_field} = 'not-a-timestamp'"
    );
    if !insert_is_rejected(&db, &wrong_timestamp_sql, "10000000000000003").await {
        return Err(Error::project(
            format!("field '{timestamp_field}' accepts a non-timestamp value"),
            "define the join timestamp as TYPE datetime",
        ));
    }

    let unknown_field_sql = format!(
        "CREATE {table_name} SET {user_id_field} = $id, unexpected_story_field = true"
    );
    if !insert_is_rejected(&db, &unknown_field_sql, "10000000000000004").await {
        return Err(Error::project(
            format!("table '{table_name}' accepts an undeclared field"),
            "define the Guild member table as SCHEMAFULL",
        ));
    }

    Ok(())
}

/// Verify an objective against the project's real declaration and API pipeline.
///
/// This deliberately checks the resolved event route, not the behavior of the
/// handler or Discord-side visibility permissions. Those require live runtime
/// conditions and are not implied by a successful project build.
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
    use super::check;
    use crate::commands::story::engine::{Objective, ObjectiveCheck, SourceLocation};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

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
    fn project_objective(id: &str, kind: &str, config: serde_json::Value) -> Objective {
        Objective {
            id: id.into(),
            title: format!("Verify {id}"),
            instructions: format!("Complete {id}."),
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
        LET $member = (SELECT gold FROM guild_member WHERE user_id = $request.body.ctx.user_id)[0];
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

RETURN fn::distime::declare::job({ id: "job", cron: "0 9 * * *", params: {} });"#,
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
                panic!("objective '{}' should resolve: {error}", objective.id)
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
            error.to_string().contains("undeclared field") || error.to_string().contains("SCHEMAFULL"),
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
