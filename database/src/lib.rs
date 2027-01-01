use std::{fs, time::Duration};

use diagnostics::Error;
use serde_json::Value;
use surrealdb::{Surreal, engine::local::Db, opt::Config};

pub mod apis;
pub mod functions;
pub mod schema;
pub mod stdlib;
pub mod surql_scan;

pub type Connection = Surreal<Db>;

/// Whether a transaction commit failed because another transaction wrote the
/// same key first. Only this typed conflict is safe for the runtime to retry.
pub fn is_transaction_conflict(error: &surrealdb::Error) -> bool {
    matches!(
        error.query_details(),
        Some(surrealdb::types::QueryError::TransactionConflict)
    )
}

/// Every query dies here, no exceptions. The tokio watchdogs in the worker
/// decide when the USER gets told (15s interactions, 30s jobs); this decides
/// when a wedged handler actually stops burning CPU -- cancellation in tokio
/// is cooperative and cannot reach into the engine.
const QUERY_HARD_CAP: Duration = Duration::from_secs(30);

// Keep the embedded store's caches sized for a modest single-bot workload.
// Smaller limits trade some disk I/O for a predictable resident footprint.
const SURREALKV_BLOCK_CACHE_CAPACITY: usize = 64 * 1024 * 1024;
const SURREALKV_MAX_MEMTABLE_SIZE: usize = 64 * 1024 * 1024;

pub async fn connect(path: &str) -> Result<Connection, surrealdb::Error> {
    use surrealdb::engine::local::SurrealKv;
    let config = Config::new()
        .query_timeout(QUERY_HARD_CAP)
        .datastore_option(
            "surrealkv_block_cache_capacity",
            SURREALKV_BLOCK_CACHE_CAPACITY,
        )
        .datastore_option("surrealkv_max_memtable_size", SURREALKV_MAX_MEMTABLE_SIZE);
    let db = Surreal::new::<SurrealKv>((path, config)).await?;
    db.use_ns("distime").use_db("distime").await?;

    Ok(db)
}

/// A throwaway in-memory database for `--check`: same engine family as
/// production, zero disk, nothing survives the process. Schema and
/// migrations run against it for real, so syntax errors surface here
/// instead of at boot.
pub async fn connect_memory() -> Result<Connection, surrealdb::Error> {
    use surrealdb::engine::local::Mem;
    let db = Surreal::new::<Mem>(Config::new().query_timeout(QUERY_HARD_CAP)).await?;
    db.use_ns("distime").use_db("distime").await?;
    Ok(db)
}

async fn info(db: &Connection, structured: &str, plain: &str) -> Result<Value, String> {
    match one(db, plain).await {
        Ok(v) if !v.is_null() => Ok(v),
        _ => one(db, structured).await,
    }
}

async fn one(db: &Connection, sql: &str) -> Result<Value, String> {
    let mut res = db.query(sql).await.map_err(|e| e.to_string())?;
    Ok(res
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| e.to_string())?
        .into_json_value())
}

fn bind_obj(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn read_migration(path: &std::path::Path) -> Result<String, String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let sql = fs::read_to_string(path).map_err(|e| format!("failed to read {name}: {e}"))?;
    Ok(match sql.trim_end() {
        s if s.ends_with(';') => s.to_string(),
        s => format!("{s};"),
    })
}

async fn migration_row(db: &Connection, system: &str, file: &str) -> Result<Option<Value>, String> {
    let mut seen = db
        .query("SELECT * FROM migrations WHERE system = $s AND file = $f")
        .bind(bind_obj([
            ("s", Value::from(system)),
            ("f", Value::from(file)),
        ]))
        .await
        .map_err(|e| format!("failed to check migrations: {e}"))?;
    let rows: Vec<Value> = seen
        .take(0)
        .map_err(|e| format!("failed to read migration status for '{file}': {e}"))?;
    Ok(rows.into_iter().next())
}

pub async fn apply_schema(
    db: &Connection,
    system_dir: &std::path::Path,
    system_name: &str,
) -> Result<(), String> {
    let migrations_dir = system_dir.join("migrations");
    if !migrations_dir.exists() {
        return Ok(());
    }
    let mut versioned: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut repeatable: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in
        fs::read_dir(&migrations_dir).map_err(|e| format!("failed to read migrations: {e}"))?
    {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().and_then(|x| x.to_str()) != Some("surql") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if name.starts_with("R__") {
            repeatable.push((name, path));
        } else {
            versioned.push((name, path));
        }
    }
    versioned.sort();
    repeatable.sort();

    db.query("DEFINE TABLE IF NOT EXISTS migrations SCHEMALESS")
        .await
        .map_err(|e| format!("failed to prepare the migrations table: {e}"))?
        .check()
        .map_err(|e| format!("failed to prepare the migrations table: {e}"))?;

    // ── Versioned: today's strict behavior, unchanged ──
    for (file_name, path) in versioned {
        let sql = read_migration(&path)?;
        if let Some(row) = migration_row(db, system_name, &file_name).await? {
            match row.get("sql").and_then(Value::as_str) {
                Some(stored) if stored == sql => continue,
                Some(_) => {
                    return Err(format!(
                        "migration '{file_name}' was edited after it ran -- write a new migration instead"
                    ));
                }
                None => {
                    db.query("UPDATE migrations SET sql = $sql WHERE system = $s AND file = $f")
                        .bind(bind_obj([
                            ("s", Value::from(system_name)),
                            ("f", Value::from(file_name.clone())),
                            ("sql", Value::from(sql.clone())),
                        ]))
                        .await
                        .map_err(|e| format!("failed to backfill migration '{file_name}': {e}"))?
                        .check()
                        .map_err(|e| format!("failed to backfill migration '{file_name}': {e}"))?;
                    continue;
                }
            }
        }
        if manages_own_transactions(&sql) {
            db.query(&sql)
                .await
                .map_err(|e| format!("migration '{file_name}' transport failed: {e}"))?
                .check()
                .map_err(|e| format!("migration '{file_name}' statement failed: {e}"))?;
            record_migration(db, system_name, &file_name, &sql).await?;
        } else {
            let wrapped = format!(
                "BEGIN TRANSACTION;\n{sql}\nCREATE migrations SET system = $s, file = $f, sql = $sql, applied_at = time::now();\nCOMMIT TRANSACTION;"
            );
            db.query(&wrapped)
                .bind(bind_obj([
                    ("s", Value::from(system_name)),
                    ("f", Value::from(file_name.clone())),
                    ("sql", Value::from(sql.clone())),
                ]))
                .await
                .map_err(|e| format!("migration '{file_name}' transport failed: {e}"))?
                .check()
                .map_err(|e| format!("migration '{file_name}' failed and was rolled back: {e}"))?;
        }
    }

    for (file_name, path) in repeatable {
        let sql = read_migration(&path)?;
        let row = migration_row(db, system_name, &file_name).await?;
        if row
            .as_ref()
            .and_then(|r| r.get("sql"))
            .and_then(Value::as_str)
            == Some(sql.as_str())
        {
            continue;
        }
        let record = if row.is_some() {
            "UPDATE migrations SET sql = $sql, applied_at = time::now() WHERE system = $s AND file = $f;"
        } else {
            "CREATE migrations SET system = $s, file = $f, sql = $sql, applied_at = time::now();"
        };
        if manages_own_transactions(&sql) {
            db.query(&sql)
                .await
                .map_err(|e| format!("repeatable '{file_name}' transport failed: {e}"))?
                .check()
                .map_err(|e| format!("repeatable '{file_name}' statement failed: {e}"))?;
            db.query(record)
                .bind(bind_obj([
                    ("s", Value::from(system_name)),
                    ("f", Value::from(file_name.clone())),
                    ("sql", Value::from(sql.clone())),
                ]))
                .await
                .map_err(|e| format!("failed to record repeatable '{file_name}': {e}"))?
                .check()
                .map_err(|e| format!("failed to record repeatable '{file_name}': {e}"))?;
        } else {
            let wrapped = format!("BEGIN TRANSACTION;\n{sql}\n{record}\nCOMMIT TRANSACTION;");
            db.query(&wrapped)
                .bind(bind_obj([
                    ("s", Value::from(system_name)),
                    ("f", Value::from(file_name.clone())),
                    ("sql", Value::from(sql.clone())),
                ]))
                .await
                .map_err(|e| format!("repeatable '{file_name}' transport failed: {e}"))?
                .check()
                .map_err(|e| format!("repeatable '{file_name}' failed and was rolled back: {e}"))?;
        }
    }
    Ok(())
}

/// Apply the application's migrations to its single database.
pub async fn apply_project_schema(
    db: &Connection,
    project_root: &std::path::Path,
) -> Result<(), String> {
    if !project_root.join("migrations").is_dir() {
        return Ok(());
    }
    apply_schema(db, project_root, "app").await
}

fn manages_own_transactions(sql: &str) -> bool {
    let up = sql.to_ascii_uppercase();
    ["BEGIN", "COMMIT", "CANCEL"].iter().any(|kw| {
        up.match_indices(kw).any(|(at, _)| {
            let before = at == 0 || !up.as_bytes()[at - 1].is_ascii_alphanumeric();
            let after = up[at + kw.len()..].trim_start();
            before && after.starts_with("TRANSACTION")
        })
    })
}

async fn record_migration(
    db: &Connection,
    system_name: &str,
    file_name: &str,
    sql: &str,
) -> Result<(), String> {
    let response = db
        .query("CREATE migrations SET system = $s, file = $f, sql = $sql, applied_at = time::now()")
        .bind(bind_obj([
            ("s", Value::from(system_name)),
            ("f", Value::from(file_name)),
            ("sql", Value::from(sql)),
        ]))
        .await
        .map_err(|e| format!("failed to record migration '{file_name}': {e}"))?;
    response
        .check()
        .map_err(|e| format!("failed to finalize migration record for '{file_name}': {e}"))?;
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct MigrationStatus {
    pub file: String,
    /// `pending`, `applied`, `drifted`, `legacy`, or `orphaned`.
    pub state: String,
    pub applied_at: Option<String>,
}

/// Compare migration files with the database's recorded migration ledger.
/// This is read-only: unlike `apply_schema`, it never creates tables or writes
/// migration records.
pub async fn inspect_migrations(
    db: &Connection,
    system_dir: &std::path::Path,
    system_name: &str,
) -> Result<Vec<MigrationStatus>, String> {
    let mut info = db
        .query("INFO FOR DB")
        .await
        .map_err(|e| format!("failed to inspect database for '{system_name}': {e}"))?;
    let root: Value = info
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| format!("failed to read database information: {e}"))?
        .into_json_value();

    let has_ledger = match root.get("tables") {
        Some(Value::Object(map)) => map.contains_key("migrations"),
        Some(Value::Array(list)) => list
            .iter()
            .any(|v| v.get("name").and_then(Value::as_str) == Some("migrations")),
        _ => false,
    };

    let mut applied = std::collections::HashMap::<String, (Option<String>, Option<String>)>::new();
    if has_ledger {
        let mut response = db
            .query(
                "SELECT file, sql, applied_at FROM migrations WHERE system = $system ORDER BY file",
            )
            .bind(("system", system_name.to_string()))
            .await
            .map_err(|e| format!("failed to read migration ledger for '{system_name}': {e}"))?;
        let rows: Vec<Value> = response
            .take(0)
            .map_err(|e| format!("failed to decode migration ledger for '{system_name}': {e}"))?;
        for row in rows {
            let Some(file) = row.get("file").and_then(Value::as_str) else {
                continue;
            };
            let sql = row.get("sql").and_then(Value::as_str).map(str::to_owned);
            let applied_at = row.get("applied_at").map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            });
            applied.insert(file.to_string(), (sql, applied_at));
        }
    }

    let migration_dir = system_dir.join("migrations");
    let mut files = Vec::<String>::new();
    if migration_dir.exists() {
        for entry in fs::read_dir(&migration_dir)
            .map_err(|e| format!("failed to read {}: {e}", migration_dir.display()))?
        {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|v| v.to_str()) == Some("surql")
                && let Some(name) = path.file_name().and_then(|v| v.to_str())
            {
                files.push(name.to_string());
            }
        }
    }
    files.sort();

    let mut out = Vec::new();
    for file in files {
        let path = migration_dir.join(&file);
        let sql = read_migration(&path)?;
        match applied.remove(&file) {
            None => out.push(MigrationStatus {
                file,
                state: "pending".into(),
                applied_at: None,
            }),
            Some((None, applied_at)) => out.push(MigrationStatus {
                file,
                state: "legacy".into(),
                applied_at,
            }),
            Some((Some(stored), applied_at)) if stored == sql => out.push(MigrationStatus {
                file,
                state: "applied".into(),
                applied_at,
            }),
            Some((Some(_), applied_at)) if file.starts_with("R__") => out.push(MigrationStatus {
                file,
                state: "pending".into(),
                applied_at,
            }),
            Some((Some(_), applied_at)) => out.push(MigrationStatus {
                file,
                state: "drifted".into(),
                applied_at,
            }),
        }
    }
    let mut orphaned: Vec<_> = applied.into_iter().collect();
    orphaned.sort_by(|a, b| a.0.cmp(&b.0));
    out.extend(
        orphaned
            .into_iter()
            .map(|(file, (_, applied_at))| MigrationStatus {
                file,
                state: "orphaned".into(),
                applied_at,
            }),
    );
    Ok(out)
}

/// Executes a stored function with $ctx bound. `function` is load-validated
/// (is_fn_name), so formatting it into the query is safe.
pub async fn call_function(
    db: &Connection,
    system: &str,
    function: &str,
    ctx: Value,
) -> diagnostics::Result<Value> {
    let sql = format!("RETURN fn::{function}($ctx);");
    let mut response = db.query(&sql).bind(("ctx", ctx)).await.map_err(|e| {
        Error::handler(
            system,
            function,
            Box::new(e),
            format!("check the migration defining fn::{function}"),
        )
    })?;
    response = response.check().map_err(|e| {
        Error::handler(
            system,
            function,
            Box::new(e),
            format!("fn::{function} failed -- its body rolled back"),
        )
    })?;
    let value: Value = response
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| {
            Error::handler(
                system,
                function,
                Box::new(e),
                format!("fn::{function} must RETURN a value"),
            )
        })?
        .into_json_value();
    Ok(value)
}

/// Executes a stored function with positional args bound by name.
/// `function` and every arg name are load-validated identifiers.
pub async fn call_function_args(
    db: &Connection,
    system: &str,
    function: &str,
    args: &[(String, Value)],
) -> diagnostics::Result<Value> {
    let names: Vec<String> = args.iter().map(|(n, _)| format!("${n}")).collect();
    let sql = format!("RETURN fn::{function}({});", names.join(", "));
    let mut query = db.query(&sql);
    for (k, v) in args {
        query = query.bind((k.clone(), v.clone()));
    }
    let mut response = query.await.map_err(|e| {
        Error::handler(
            system,
            function,
            Box::new(e),
            format!("check the migration defining fn::{function}"),
        )
    })?;
    response = response.check().map_err(|e| {
        Error::handler(
            system,
            function,
            Box::new(e),
            format!("fn::{function} failed -- its body rolled back"),
        )
    })?;
    Ok(response
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| {
            Error::handler(
                system,
                function,
                Box::new(e),
                format!("fn::{function} must RETURN a value"),
            )
        })?
        .into_json_value())
}

#[cfg(test)]
mod migration_recovery_tests {
    use super::{apply_schema, connect_memory, migration_row};
    use serde_json::Value;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_project(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "distime-migrations-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("migrations"))
            .expect("temporary migrations directory should be created");
        root
    }

    #[tokio::test]
    async fn failed_versioned_migration_rolls_back_effects_and_does_not_write_ledger() {
        let root = temporary_project("rollback");
        fs::write(
            root.join("migrations/001_atomic.surql"),
            concat!(
                "DEFINE TABLE migration_probe SCHEMAFULL;\n",
                "DEFINE FIELD key ON migration_probe TYPE string;\n",
                "DEFINE INDEX migration_probe_key ON migration_probe FIELDS key UNIQUE;\n",
                "CREATE migration_probe SET key = 'duplicate';\n",
                "CREATE migration_probe SET key = 'duplicate';\n"
            ),
        )
        .expect("failing migration should be written");
        let db = connect_memory()
            .await
            .expect("in-memory SurrealDB should start");

        let result = apply_schema(&db, &root, "app").await;
        assert!(
            result.is_err(),
            "the duplicate unique-index value should fail the migration"
        );
        assert!(
            migration_row(&db, "app", "001_atomic.surql")
                .await
                .expect("migration ledger should remain queryable")
                .is_none(),
            "a failed migration must not be recorded as applied"
        );

        let mut response = db
            .query("INFO FOR DB")
            .await
            .expect("database metadata should remain queryable")
            .check()
            .expect("database metadata query should succeed");
        let info: surrealdb::types::Value = response
            .take(0)
            .expect("database metadata should decode");
        let info = info.into_json_value();
        let has_table = match info.get("tables") {
            Some(Value::Object(tables)) => tables.contains_key("migration_probe"),
            Some(Value::Array(tables)) => tables
                .iter()
                .any(|table| table.get("name").and_then(Value::as_str) == Some("migration_probe")),
            _ => false,
        };
        assert!(
            !has_table,
            "the failed migration must roll back its table definition and earlier insert"
        );

        db.shutdown()
            .await
            .expect("in-memory database should shut down cleanly");
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[tokio::test]
    async fn successful_versioned_migration_is_recorded_and_not_replayed() {
        let root = temporary_project("success");
        fs::write(
            root.join("migrations/001_probe.surql"),
            "CREATE migration_probe SET value = 1;",
        )
        .expect("successful migration should be written");
        let db = connect_memory()
            .await
            .expect("in-memory SurrealDB should start");

        apply_schema(&db, &root, "app")
            .await
            .expect("first migration application should succeed");
        apply_schema(&db, &root, "app")
            .await
            .expect("identical versioned migration should be skipped");

        assert!(
            migration_row(&db, "app", "001_probe.surql")
                .await
                .expect("migration ledger should be queryable")
                .is_some(),
            "successful migration must have a ledger entry"
        );
        let mut response = db
            .query("SELECT * FROM migration_probe")
            .await
            .expect("migration effects should be queryable")
            .check()
            .expect("migration effects query should succeed");
        let rows: Vec<Value> = response.take(0).expect("migration effects should decode");
        assert_eq!(rows.len(), 1, "the versioned migration must not replay");

        db.shutdown()
            .await
            .expect("in-memory database should shut down cleanly");
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }
}
