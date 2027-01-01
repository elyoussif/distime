//! The Distime standard library: SurrealQL embedded in the binary.
//! Its installed version follows Distime's package version and an explicit
//! embedded-schema revision so additive schema changes are applied on upgrade.

use crate::Connection;

pub const MODULES: &[(&str, &str)] = &[
    ("types", include_str!("../std/types.surql")),
    ("core", include_str!("../std/core.surql")),
    ("fmt", include_str!("../std/fmt.surql")),
    ("data", include_str!("../std/data.surql")),
    ("effects", include_str!("../std/effects.surql")),
    // Durable inbox and scheduled indexes must follow effects' row migrations.
    ("event_indexes", include_str!("../std/event_indexes.surql")),
    (
        "interaction_receipts",
        include_str!("../std/interaction_receipts.surql"),
    ),
    ("middleware", include_str!("../std/middleware.surql")),
    ("audit", include_str!("../std/audit.surql")),
    ("declare", include_str!("../std/declare.surql")),
    ("build", include_str!("../std/build.surql")),
    ("transform", include_str!("../std/transform.surql")),
];

// Bump this revision whenever the embedded modules change independently of a
// workspace package-version bump. Existing databases compare this value during
// release bootstrap, so the new schema is applied even between Distime releases.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+std.5");

/// Reserved namespaces. Lint rejects user definitions in all three.
pub fn reserved_function(name: &str) -> bool {
    name.starts_with("distime::")
}
pub fn reserved_table(name: &str) -> bool {
    name.starts_with("distime_")
}
pub fn reserved_api(path: &str) -> bool {
    path.starts_with("/distime/")
}

async fn installed(db: &Connection) -> String {
    // The first boot has no distime_meta record (and may not yet have the
    // schemaless table). Treat that as "not installed"; bootstrap's write
    // transaction will report any real database availability/schema failure.
    let Ok(mut response) = db.query("SELECT version FROM distime_meta:std").await else {
        return String::new();
    };
    let Ok(rows) = response.take::<Vec<serde_json::Value>>(0) else {
        return String::new();
    };
    rows.first()
        .and_then(|row| row["version"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// Idempotent. Release builds skip when the installed version matches the
/// embedded standard-library revision; debug builds always re-apply so edits
/// take effect immediately.
pub async fn bootstrap(db: &Connection) -> Result<(), String> {
    bootstrap_with_mode(db, cfg!(debug_assertions)).await
}

async fn bootstrap_with_mode(db: &Connection, debug_build: bool) -> Result<(), String> {
    if !debug_build && installed(db).await == VERSION {
        return Ok(());
    }
    let mut tx = db.clone().begin().await.map_err(|e| e.to_string())?;
    for (name, src) in MODULES {
        if *name == "event_indexes" {
            // SurrealDB 4 requires a field migration to commit before indexes
            // on that table are created. The remaining standard modules are
            // idempotent and can safely finish in this follow-up transaction.
            tx.commit()
                .await
                .map_err(|e| format!("could not commit standard-library schema migration: {e}"))?;
            tx = db.clone().begin().await.map_err(|e| {
                format!("could not begin post-migration standard-library transaction: {e}")
            })?;
        }
        tx.query(*src)
            .await
            .map_err(|e| format!("std::{name}: {e}"))?
            .check()
            .map_err(|e| format!("std::{name}: {e}"))?;
    }
    tx.query("UPSERT distime_meta:std SET version = $v, applied_at = time::now()")
        .bind(("v", VERSION))
        .await
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod bootstrap_tests {
    use super::bootstrap;
    use serde_json::Value;
    use surrealdb::{Surreal, engine::local::Mem, opt::Config};

    #[tokio::test]
    async fn scheduled_jobs_migrate_to_fenced_claim_fields() {
        use super::{MODULES, VERSION, bootstrap_with_mode};

        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");

        // Recreate the previous +std.3 definitions, before running claims were
        // added to the schedule state and durable one-shot table.
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("legacy standard-library transaction should begin");
        let new_running_state =
            "ALTER TYPE distime_schedule_state ADD VALUE IF NOT EXISTS 'running';";
        let new_claim_generation = "DEFINE FIELD OVERWRITE claim_generation ON distime_scheduled TYPE int DEFAULT 0\n    MIGRATE EXISTING ROWS AS distime_scheduled_claim_generation_v1 USING 0;\n";
        let new_lease =
            "DEFINE FIELD OVERWRITE lease_until  ON distime_scheduled TYPE option<datetime>;\n";
        let new_due_index = "DEFINE INDEX OVERWRITE distime_scheduled_due ON distime_scheduled FIELDS state, available_at, lease_until;";
        for (name, embedded) in MODULES {
            let legacy = match *name {
                "types" => {
                    assert!(embedded.contains(new_running_state));
                    embedded.replace(new_running_state, "")
                }
                "effects" => {
                    assert!(embedded.contains(new_claim_generation));
                    assert!(embedded.contains(new_lease));
                    embedded
                        .replace(new_claim_generation, "")
                        .replace(new_lease, "")
                }
                "event_indexes" => {
                    assert!(embedded.contains(new_due_index));
                    embedded.replace(new_due_index, "")
                }
                _ => (*embedded).to_owned(),
            };
            transaction
                .query(&legacy)
                .await
                .unwrap_or_else(|error| panic!("legacy std::{name} should execute: {error}"))
                .check()
                .unwrap_or_else(|error| panic!("legacy std::{name} should install: {error}"));
        }
        let previous_version = format!("{}+std.4", env!("CARGO_PKG_VERSION"));
        assert_ne!(VERSION, previous_version);
        transaction
            .query("UPSERT distime_meta:std SET version = $version, applied_at = time::now()")
            .bind(("version", previous_version))
            .await
            .expect("legacy standard-library version should be stored")
            .check()
            .expect("legacy standard-library version should persist");
        transaction
            .commit()
            .await
            .expect("legacy standard-library schema should commit");

        // This record is valid under the old SCHEMAFULL definition, but has
        // neither claim_generation nor lease_until.
        db.query(
            "CREATE type::record('distime_scheduled', 'legacy-job') \
             SET system = 'test', job = 'run', at = time::now(), params = {}, \
                 state = 'pending', attempts = 2, available_at = time::now()",
        )
        .await
        .expect("legacy scheduled row should be created")
        .check()
        .expect("legacy scheduled row should satisfy the previous schema");

        bootstrap_with_mode(&db, false)
            .await
            .expect("release bootstrap should migrate the previous scheduled-job schema");

        let mut response = db
            .query(
                "SELECT state, attempts, claim_generation, lease_until \
                 FROM type::record('distime_scheduled', 'legacy-job')",
            )
            .await
            .expect("migrated scheduled row should be queryable")
            .check()
            .expect("migrated scheduled row query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("migrated scheduled rows should decode");
        assert_eq!(rows.len(), 1);
        let row = rows.first().expect("legacy scheduled row should remain");
        assert_eq!(row["state"], "pending");
        assert_eq!(row["attempts"], 2);
        assert_eq!(row["claim_generation"], 0);
        assert!(row["lease_until"].is_null());

        db.query(
            "UPDATE type::record('distime_scheduled', 'legacy-job') \
             SET state = 'running', claim_generation = 1, lease_until = time::now() + 60s",
        )
        .await
        .expect("the upgraded state type should accept a running claim")
        .check()
        .expect("the new claim state and lease should persist");

        db.query(
            "CREATE type::record('distime_interaction_receipts', 'legacy-replay') \
             SET system = 'test', state_token = 'claim-token', kind = 'modal', \
                 created_at = time::now(), expires_at = time::now() + 7d",
        )
        .await
        .expect("the upgraded schema should accept durable interaction receipts")
        .check()
        .expect("interaction receipt fields and expiry should persist");
    }

    #[tokio::test]
    async fn declaration_helpers_return_pure_tagged_values() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");

        bootstrap(&db)
            .await
            .expect("the standard library should install");

        let mut response = db
            .query(
                "RETURN fn::distime::declare::command({ id: 'h3y', description: 'Say hello', options: [] }); RETURN fn::distime::declare::view({ id: 'vïe', components: [] });",
            )
            .await
            .expect("declaration helpers should execute")
            .check()
            .expect("declaration helpers should return values");

        assert_eq!(response.num_statements(), 2);
        let command: Value = response
            .take::<surrealdb::types::Value>(0)
            .expect("command declaration should be returned")
            .into_json_value();
        let view: Value = response
            .take::<surrealdb::types::Value>(1)
            .expect("view declaration should be returned")
            .into_json_value();

        assert_eq!(
            command,
            serde_json::json!({
                "$distime": "declaration",
                "kind": "command",
                "id": "h3y",
                "spec": {
                    "id": "h3y",
                    "description": "Say hello",
                    "options": []
                }
            })
        );
        assert_eq!(
            view,
            serde_json::json!({
                "$distime": "declaration",
                "kind": "view",
                "id": "vïe",
                "spec": {
                    "id": "vïe",
                    "components": []
                }
            })
        );
    }

    #[tokio::test]
    async fn build_and_transform_helpers_return_compiler_ready_objects() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        let mut response = db
            .query(
                r#"
                RETURN fn::distime::build::command({
                    id: "cmd",
                    description: "A command",
                    options: []
                });
                RETURN fn::distime::build::view({
                    id: "vie",
                    components: []
                });
                RETURN fn::distime::build::event({
                    id: "evt",
                    ignore_bots: true
                });
                RETURN fn::distime::build::job({
                    id: "job",
                    cron: "0 8 * * *"
                });
                RETURN fn::distime::build::middleware({
                    defer: "ephemeral"
                });
                RETURN fn::distime::build::text("Hello");
                RETURN fn::distime::build::buttons([
                    { type: "button", style: "primary", id: "yes", label: "Yes" },
                    { type: "button", style: "secondary", id: "noo", label: "No" }
                ]);
                RETURN fn::distime::build::select({
                    type: "string_select",
                    id: "sel",
                    options: []
                });
                RETURN fn::distime::build::raw({ type: "separator", divider: true });
                RETURN fn::distime::transform::each({
                    type: "button",
                    id: "nxt",
                    label: "Next"
                });
                "#,
            )
            .await
            .expect("builder functions should execute")
            .check()
            .expect("builder functions should return compiler-ready values");

        let mut values = Vec::new();
        for index in 0..response.num_statements() {
            let value: Value = response
                .take::<surrealdb::types::Value>(index)
                .expect("builder result should decode")
                .into_json_value();
            values.push(value);
        }

        assert_eq!(values[0]["$distime"], "declaration");
        assert_eq!(values[0]["kind"], "command");
        assert_eq!(values[1]["kind"], "view");
        assert_eq!(values[2]["kind"], "event");
        assert_eq!(values[3]["kind"], "job");
        assert_eq!(values[4]["$distime"], "middleware");
        assert_eq!(values[4]["spec"]["defer"], "ephemeral");
        assert_eq!(
            values[5],
            serde_json::json!({
                "type": "text_display",
                "content": "Hello"
            })
        );
        assert_eq!(
            values[6],
            serde_json::json!({
                "type": "row",
                "components": [
                    { "type": "button", "style": "primary", "id": "yes", "label": "Yes" },
                    { "type": "button", "style": "secondary", "id": "noo", "label": "No" }
                ]
            })
        );
        assert_eq!(
            values[7],
            serde_json::json!({
                "type": "row",
                "components": [{
                    "type": "string_select",
                    "id": "sel",
                    "options": []
                }]
            })
        );
        assert_eq!(
            values[8],
            serde_json::json!({
                "type": "separator",
                "divider": true
            })
        );
        assert_eq!(values[9]["each"], true);
        assert_eq!(values[9]["id"], "nxt");
    }

    #[tokio::test]
    async fn bootstrap_installs_typed_event_and_job_declaration_helpers() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        let mut response = db
            .query(
                r#"
                RETURN fn::distime::declare::event({
                    id: "éx",
                    ignore_bots: true,
                    channels: ["12345678901234567"]
                });
                RETURN fn::distime::declare::job({
                    id: "job",
                    cron: "*/5 * * * *"
                });
                "#,
            )
            .await
            .expect("typed declarations should execute")
            .check()
            .expect("event and job declarations should pass their types");

        let event: Value = response
            .take::<surrealdb::types::Value>(0)
            .expect("event declaration should return")
            .into_json_value();
        let job: Value = response
            .take::<surrealdb::types::Value>(1)
            .expect("job declaration should return")
            .into_json_value();

        assert_eq!(event["kind"], "event");
        assert_eq!(event["id"], "éx");
        assert_eq!(event["spec"]["id"], "éx");
        assert!(event["spec"]["ignore_bots"].as_bool().unwrap_or(false));
        assert_eq!(event["spec"]["channels"][0], "12345678901234567");
        assert_eq!(job["kind"], "job");
        assert_eq!(job["id"], "job");
        assert_eq!(job["spec"]["id"], "job");
        assert_eq!(job["spec"]["cron"], "*/5 * * * *");
        assert!(job["spec"].get("params").is_none());

        let invalid = db
            .query(
                r#"
                RETURN fn::distime::declare::event({
                    id: "evt",
                    ignore_bots: false,
                    channels: ["invalid"]
                });
                "#,
            )
            .await
            .expect("invalid call should reach type validation")
            .check();
        assert!(invalid.is_err(), "invalid channel IDs must be rejected");

        let invalid_cron = db
            .query(
                r#"
                RETURN fn::distime::declare::job({
                    id: "job",
                    cron: ""
                });
                "#,
            )
            .await
            .expect("invalid cron call should reach type validation")
            .check();
        assert!(
            invalid_cron.is_err(),
            "empty cron expressions must be rejected"
        );

        let legacy_job_params = db
            .query(
                r#"
                RETURN fn::distime::declare::job({
                    id: "job",
                    params: { market: { type: "string" } }
                });
                "#,
            )
            .await
            .expect("legacy job params should reach typed validation")
            .check();
        assert!(
            legacy_job_params.is_err(),
            "job inputs must be declared by typed API route segments"
        );
    }

    #[tokio::test]
    async fn declaration_helper_returns_typed_middleware_values() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        let mut response = db
            .query(
                r#"
                RETURN fn::distime::declare::middleware({
                    defer: "ephemeral",
                    cooldown: { mode: "user", time: 15 },
                    limit: 2,
                    ttl: 3600
                });
                "#,
            )
            .await
            .expect("typed middleware helper should execute")
            .check()
            .expect("typed middleware values should satisfy the standard type");

        let middleware: Value = response
            .take::<surrealdb::types::Value>(0)
            .expect("middleware declaration should return")
            .into_json_value();
        assert_eq!(middleware["$distime"], "middleware");
        assert_eq!(middleware["spec"]["defer"], "ephemeral");
        assert_eq!(middleware["spec"]["cooldown"]["mode"], "user");
        assert_eq!(middleware["spec"]["cooldown"]["time"], 15);
        assert_eq!(middleware["spec"]["limit"], 2);
        assert_eq!(middleware["spec"]["ttl"], 3600);
        assert!(middleware["spec"].get("params").is_none());

        let legacy_middleware_params = db
            .query(
                r#"
                RETURN fn::distime::declare::middleware({
                    params: { page: { type: "integer", default: 1 } }
                });
                "#,
            )
            .await
            .expect("legacy middleware params should reach typed validation")
            .check();
        assert!(
            legacy_middleware_params.is_err(),
            "middleware must not define a duplicate handler input schema"
        );

        let invalid_defer = db
            .query(
                r#"
                RETURN fn::distime::declare::middleware({
                    defer: "later"
                });
                "#,
            )
            .await
            .expect("invalid defer should reach typed validation")
            .check();
        assert!(
            invalid_defer.is_err(),
            "unknown defer modes must be rejected"
        );

        let invalid_cooldown_scope = db
            .query(
                r#"
                RETURN fn::distime::declare::middleware({
                    cooldown: { mode: "member", time: 15 }
                });
                "#,
            )
            .await
            .expect("invalid cooldown scope should reach typed validation")
            .check();
        assert!(
            invalid_cooldown_scope.is_err(),
            "unknown cooldown scopes must be rejected"
        );
    }

    #[tokio::test]
    async fn bootstrap_installs_types_functions_and_transactional_outbox() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");

        bootstrap(&db)
            .await
            .expect("the standard library should install");

        let mut emitted = db
            .query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '123', content: 'hello' }, 'test-effect-1')",
            )
            .await
            .expect("the outbox helper should execute")
            .check()
            .expect("the outbox helper should succeed");
        let emitted_record: Value = emitted
            .take::<surrealdb::types::Value>(0)
            .expect("the outbox helper should return its record")
            .into_json_value();
        assert!(
            !emitted_record.is_array(),
            "the outbox helper must return one record ID, not an array"
        );

        let mut helper = db
            .query("RETURN fn::distime::discord::send('12345678901234567', 'hello from the typed helper')")
            .await
            .expect("the typed Discord helper should execute")
            .check()
            .expect("the typed Discord helper should succeed");
        let _: Value = helper
            .take::<surrealdb::types::Value>(0)
            .expect("the typed helper should return its outbox record")
            .into_json_value();

        let mut rows = db
            .query("SELECT kind, payload, key, state FROM distime_outbox")
            .await
            .expect("outbox should be queryable")
            .check()
            .expect("outbox query should succeed");
        let effects: Vec<Value> = rows.take(0).expect("outbox rows should decode");
        assert_eq!(effects.len(), 2);
        assert!(effects.iter().any(|effect| {
            effect["kind"] == "discord.message.create"
                && effect["key"] == "test-effect-1"
                && effect["state"] == "pending"
        }));
        assert!(effects.iter().any(|effect| {
            effect["kind"] == "discord.message.create"
                && effect["payload"]["channel"] == "12345678901234567"
                && effect["payload"]["content"] == "hello from the typed helper"
        }));

        // Reapplying the installed definitions must not erase durable outbox
        // work. Debug builds deliberately bootstrap on every invocation.
        bootstrap(&db)
            .await
            .expect("reapplying the standard library should succeed");
        let mut rows = db
            .query("SELECT key FROM distime_outbox")
            .await
            .expect("outbox should remain queryable")
            .check()
            .expect("outbox query should succeed");
        let effects: Vec<Value> = rows.take(0).expect("outbox rows should remain readable");
        assert_eq!(effects.len(), 2);
    }

    #[tokio::test]
    async fn stable_outbox_keys_reuse_the_original_effect_without_resetting_it() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("the standard library should install");

        let mut first = db
            .query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: 'first' }, 'stable-outbox-key')",
            )
            .await
            .expect("first emission should execute")
            .check()
            .expect("first emission should persist");
        let first_id: Value = first
            .take::<surrealdb::types::Value>(0)
            .expect("first emission should return its row id")
            .into_json_value();

        db.query(
            "UPDATE distime_outbox SET state = 'done', delivered_at = time::now() WHERE key = 'stable-outbox-key'",
        )
        .await
        .expect("test delivery state should be updated")
        .check()
        .expect("test delivery state should persist");

        let mut replay = db
            .query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: 'first' }, 'stable-outbox-key')",
            )
            .await
            .expect("matching replay should execute")
            .check()
            .expect("matching replay should return the existing effect");
        let replay_id: Value = replay
            .take::<surrealdb::types::Value>(0)
            .expect("matching replay should return a row id")
            .into_json_value();
        assert_eq!(replay_id, first_id);

        let mut rows = db
            .query("SELECT kind, payload, key, state FROM distime_outbox WHERE key = 'stable-outbox-key'")
            .await
            .expect("stable-key row should be queryable")
            .check()
            .expect("stable-key query should succeed");
        let rows: Vec<Value> = rows.take(0).expect("stable-key rows should decode");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["payload"]["content"], "first");
        assert_eq!(
            rows[0]["state"], "done",
            "replay must not resurrect delivered work"
        );

        assert!(
            db.query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: 'different' }, 'stable-outbox-key')",
            )
            .await
            .expect("mismatched replay query should execute")
            .check()
            .is_err(),
            "reusing a stable key for a different payload must fail"
        );
        let mut count = db
            .query("SELECT VALUE id FROM distime_outbox WHERE key = 'stable-outbox-key'")
            .await
            .expect("stable-key count should be queryable")
            .check()
            .expect("stable-key count query should succeed");
        let ids: Vec<Value> = count.take(0).expect("stable-key ids should decode");
        assert_eq!(
            ids.len(),
            1,
            "a failed mismatched replay must not add a row"
        );
    }

    #[tokio::test]
    async fn bootstrap_overwrites_scalar_type_definitions() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");

        bootstrap(&db)
            .await
            .expect("initial bootstrap should succeed");
        db.query("DEFINE TYPE OVERWRITE distime_message_content AS string CONSTRAINT temporary_test_limit ASSERT string::len($value) <= 3")
            .await
            .expect("test type override should execute")
            .check()
            .expect("test type override should succeed");
        bootstrap(&db)
            .await
            .expect("bootstrap should reapply type definitions");

        db.query("RETURN fn::distime::discord::send('12345678901234567', 'hello')")
            .await
            .expect("message helper should execute after type restoration")
            .check()
            .expect("the original type constraint should be restored");
    }

    #[tokio::test]
    async fn counters_are_durable_and_scoped_by_table_record_and_field() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        for (table, id, field, by, expected) in [
            ("counter_test", "one", "count", 2, 2),
            ("counter_test", "one", "count", 3, 5),
            ("counter_test", "one", "visits", 4, 4),
            ("counter_test", "two", "count", 7, 7),
            ("other_table", "one", "count", 11, 11),
        ] {
            let mut response = db
                .query("RETURN fn::distime::counter($table, $id, $field, $by)")
                .bind(("table", table))
                .bind(("id", id))
                .bind(("field", field))
                .bind(("by", by))
                .await
                .expect("counter should execute")
                .check()
                .expect("counter should upsert its dedicated record");
            let actual: surrealdb::types::Value =
                response.take(0).expect("counter result should decode");
            assert_eq!(actual.into_json_value(), serde_json::json!(expected));
        }

        let mut rows = db
            .query("SELECT table_name, record_id, field_name, value FROM distime_counter")
            .await
            .expect("counter records should be queryable")
            .check()
            .expect("counter query should succeed");
        let rows: Vec<Value> = rows.take(0).expect("counter records should decode");
        assert_eq!(rows.len(), 4);
        assert!(
            rows.iter().any(|row| {
                row["table_name"] == "counter_test"
                    && row["record_id"] == "one"
                    && row["field_name"] == "count"
                    && row["value"] == 5
            }),
            "the counter should retain its accumulated value"
        );
    }

    #[tokio::test]
    async fn audit_normalizes_missing_context_ids_and_remains_transactional() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        db.query(
            r#"
            DEFINE API OVERWRITE "/test/audit_commit"
                FOR post
                MIDDLEWARE fn::distime::audit()
                PERMISSIONS NONE
                THEN {
                    { status: 200, body: { "$distime": "none", "tx": "commit" } };
                };
            DEFINE API OVERWRITE "/test/audit_rollback"
                FOR post
                MIDDLEWARE fn::distime::audit()
                PERMISSIONS NONE
                THEN {
                    { status: 409, body: { "$distime": "deny", "tx": "rollback", message: "no" } };
                };
            "#,
        )
        .await
        .expect("audit test APIs should be defined")
        .check()
        .expect("audit test API definitions should succeed");

        let body = serde_json::json!({});
        let context = serde_json::json!({
            "route": "/test/audit_commit",
            "request_id": null,
            "user_id": null
        });
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("audit commit transaction should begin");
        let reply = crate::apis::invoke(&transaction, "/test/audit_commit", body, context)
            .await
            .expect("audit middleware should accept absent optional IDs");
        assert_eq!(reply.status, 200);
        transaction
            .commit()
            .await
            .expect("audit row should commit with the handler transaction");

        let body = serde_json::json!({});
        let context = serde_json::json!({
            "route": "/test/audit_rollback",
            "request_id": null,
            "user_id": null
        });
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("audit rollback transaction should begin");
        let reply = crate::apis::invoke(&transaction, "/test/audit_rollback", body, context)
            .await
            .expect("rollback audit middleware should execute");
        assert_eq!(reply.status, 409);
        transaction
            .cancel()
            .await
            .expect("handler and transactional audit row should roll back");

        let mut response = db
            .query("SELECT route FROM distime_audit")
            .await
            .expect("audit table should be queryable")
            .check()
            .expect("audit query should succeed");
        let rows: Vec<Value> = response.take(0).expect("audit records should decode");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["route"], "/test/audit_commit");
    }

    #[tokio::test]
    async fn release_bootstrap_migrates_existing_event_deliveries_to_the_new_schema() {
        use super::{MODULES, VERSION, bootstrap_with_mode};

        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");

        // Install the previous package-only standard-library source. It has
        // every current definition except the newly added claim-generation
        // field and has the version stored by existing deployed databases.
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("legacy standard-library transaction should begin");
        let new_field = "DEFINE FIELD OVERWRITE claim_generation ON distime_event_deliveries TYPE int DEFAULT 0\n    MIGRATE EXISTING ROWS AS distime_event_claim_generation_v2 USING 0;\n";
        for (name, source) in MODULES {
            let legacy_source = if *name == "effects" {
                let legacy = source.replace(new_field, "");
                assert_ne!(
                    legacy, *source,
                    "the effects module should contain the new claim-generation field"
                );
                legacy
            } else {
                (*source).to_owned()
            };
            transaction
                .query(&legacy_source)
                .await
                .unwrap_or_else(|error| panic!("legacy std::{name} should execute: {error}"))
                .check()
                .unwrap_or_else(|error| panic!("legacy std::{name} should install: {error}"));
        }
        transaction
            .query("UPSERT distime_meta:std SET version = $version, applied_at = time::now()")
            .bind(("version", env!("CARGO_PKG_VERSION")))
            .await
            .expect("legacy standard-library version should be stored")
            .check()
            .expect("legacy standard-library version should persist");
        transaction
            .commit()
            .await
            .expect("legacy standard-library schema should commit");

        db.query(
            "CREATE type::record('distime_event_deliveries', 'legacy-upgrade') SET \
             system = 'audit', event = 'message_create', payload = {}, \
             session_id = 'legacy-session', sequence = 1, state = 'pending'",
        )
        .await
        .expect("legacy event delivery should be created without a generation")
        .check()
        .expect("legacy event delivery should satisfy the previous schema");

        assert_ne!(
            VERSION,
            env!("CARGO_PKG_VERSION"),
            "the embedded schema revision must differ from the previous package-only version"
        );
        bootstrap_with_mode(&db, false)
            .await
            .expect("release bootstrap should apply and migrate the newer embedded revision");

        let mut response = db
            .query("SELECT state, claim_generation FROM type::record('distime_event_deliveries', 'legacy-upgrade')")
            .await
            .expect("migrated event delivery should be queryable")
            .check()
            .expect("migrated event delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("migrated event row should decode");
        assert_eq!(rows[0]["state"], "pending");
        assert_eq!(
            rows[0]["claim_generation"], 0,
            "existing inbox rows should receive generation zero during the schema migration"
        );
    }

    #[tokio::test]
    async fn durable_cooldown_reads_native_request_context_and_isolates_users() {
        let db = Surreal::new::<Mem>(Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        bootstrap(&db)
            .await
            .expect("standard library should install");

        db.query(
            r#"
            DEFINE API OVERWRITE "/test/cooldown"
                FOR post
                MIDDLEWARE fn::distime::rate::cooldown("user", 1s)
                PERMISSIONS NONE
                THEN {
                    { status: 200, body: { "$distime": "none", "tx": "commit" } };
                };
            "#,
        )
        .await
        .expect("cooldown test API should be defined")
        .check()
        .expect("cooldown API definition should succeed");

        let body = serde_json::json!({});
        let first_context = serde_json::json!({
            "route": "/test/cooldown",
            "user_id": "11111111111111111",
            "guild_id": "22222222222222222",
            "channel_id": "33333333333333333"
        });
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("first cooldown transaction should begin");
        let first = crate::apis::invoke(
            &transaction,
            "/test/cooldown",
            body.clone(),
            first_context.clone(),
        )
        .await
        .expect("the first user invocation should be admitted");
        assert_eq!(first.status, 200);
        transaction
            .commit()
            .await
            .expect("the first cooldown bucket should commit");

        let transaction = db
            .clone()
            .begin()
            .await
            .expect("repeated cooldown transaction should begin");
        let repeated =
            crate::apis::invoke(&transaction, "/test/cooldown", body.clone(), first_context)
                .await
                .expect("a repeated user invocation should return a cooldown response");
        assert_eq!(repeated.status, 429);
        transaction
            .commit()
            .await
            .expect("the cooldown response should complete normally");

        let other_user_context = serde_json::json!({
            "route": "/test/cooldown",
            "user_id": "44444444444444444",
            "guild_id": "22222222222222222",
            "channel_id": "33333333333333333"
        });
        let transaction = db
            .clone()
            .begin()
            .await
            .expect("independent cooldown transaction should begin");
        let other_user =
            crate::apis::invoke(&transaction, "/test/cooldown", body, other_user_context)
                .await
                .expect("a different user should have an independent cooldown bucket");
        assert_eq!(other_user.status, 200);
        transaction
            .commit()
            .await
            .expect("the independent cooldown bucket should commit");
    }
}
