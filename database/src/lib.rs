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
        .datastore_option("surrealkv_block_cache_capacity", SURREALKV_BLOCK_CACHE_CAPACITY)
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

pub async fn scoped(db: &Connection, name: &str) -> Result<Connection, surrealdb::Error> {
    let clone = db.clone();
    clone.use_ns("distime").use_db(name).await?;
    Ok(clone)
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


/// Apply every system's migrations to the one project database. The migration
/// ledger is shared, with (system, file) identifying each source file.
pub async fn apply_project_schema(
    db: &Connection,
    systems_dir: &std::path::Path,
) -> Result<(), String> {
    let is_root_project = [
        "commands", "views", "api", "migrations", "assets", "tests",
    ]
    .iter()
    .any(|name| systems_dir.join(name).is_dir());
    if is_root_project {
        if systems_dir.join("migrations").is_dir() {
            return apply_schema(db, systems_dir, "app").await;
        }
        return Ok(());
    }

    let legacy_root = if systems_dir.join("systems").is_dir() {
        systems_dir.join("systems")
    } else {
        systems_dir.to_path_buf()
    };
    let entries = fs::read_dir(&legacy_root).map_err(|error| {
        format!(
            "failed to read project source directory '{}': {error}",
            legacy_root.display()
        )
    })?;
    let mut systems = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    systems.sort();

    for system_dir in systems {
        let Some(system) = system_dir.file_name().and_then(|name| name.to_str()) else {
            return Err(format!(
                "system directory '{}' is not valid UTF-8",
                system_dir.display()
            ));
        };
        apply_schema(db, &system_dir, system)
            .await
            .map_err(|error| format!("migrations for legacy project unit '{system}' failed: {error}"))?;
    }
    Ok(())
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

/// Database names owned by the currently selected namespace. This uses the
/// public INFO result rather than inferring database names from project files,
/// so a backup can include scopes whose system directory was later removed.
pub async fn namespace_databases(db: &Connection) -> Result<Vec<String>, String> {
    let mut response = db
        .query("INFO FOR NS")
        .await
        .map_err(|e| format!("failed to inspect namespace: {e}"))?;
    let root: Value = response
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| format!("failed to read namespace information: {e}"))?
        .into_json_value();

    let mut names = Vec::new();
    match root.get("databases") {
        Some(Value::Object(map)) => names.extend(map.keys().cloned()),
        Some(Value::Array(list)) => {
            names
                .extend(list.iter().filter_map(|item| {
                    item.get("name").and_then(Value::as_str).map(str::to_owned)
                }));
        }
        _ => {}
    }
    names.sort();
    names.dedup();
    Ok(names)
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
