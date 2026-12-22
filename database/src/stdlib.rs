//! The Distime standard library: SurrealQL embedded in the binary.
//! Its version IS the Distime version — there is no separate std identity.

use crate::Connection;

pub const MODULES: &[(&str, &str)] = &[
    ("types", include_str!("../std/types.surql")),
    ("core", include_str!("../std/core.surql")),
    ("fmt", include_str!("../std/fmt.surql")),
    ("data", include_str!("../std/data.surql")),
    ("effects", include_str!("../std/effects.surql")),
    ("guards", include_str!("../std/guards.surql")),
    ("audit", include_str!("../std/audit.surql")),
];

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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
/// binary; debug builds always re-apply so std edits take effect immediately.
pub async fn bootstrap(db: &Connection) -> Result<(), String> {
    if !cfg!(debug_assertions) && installed(db).await == VERSION {
        return Ok(());
    }
    let tx = db.clone().begin().await.map_err(|e| e.to_string())?;
    for (name, src) in MODULES {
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
        let _: Value = emitted
            .take::<surrealdb::types::Value>(0)
            .expect("the outbox helper should return its record")
            .into_json_value();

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
    async fn counter_creates_missing_records_and_increments_existing_ones() {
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

        db.query("DEFINE TABLE OVERWRITE counter_test SCHEMALESS")
            .await
            .expect("counter table should be defined")
            .check()
            .expect("counter table should be usable");

        for (by, expected) in [(2, 2), (3, 5)] {
            let mut response = db
                .query("RETURN fn::distime::counter('counter_test', 'one', 'count', $by)")
                .bind(("by", by))
                .await
                .expect("counter should execute")
                .check()
                .expect("counter should upsert the target row");
            let actual: surrealdb::types::Value =
                response.take(0).expect("counter result should decode");
            assert_eq!(actual.into_json_value(), serde_json::json!(expected));
        }
    }
}
