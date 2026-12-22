use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

use diagnostics::{Error, Result};
use serde_json::{Value, json};

use crate::components::{config, ui};

/// A database maintenance process must not open the embedded store while the
/// bot is still using it. The shared OS-level project lock closes the startup
/// race and remains held for the complete maintenance operation.
fn ensure_runtime_stopped() -> Result<crate::components::runtime_status::RuntimeLock> {
    crate::components::runtime_status::maintenance_lock().map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists
            || error.kind() == std::io::ErrorKind::WouldBlock
        {
            Error::project(
                format!("Distime is running or still booting: {error}"),
                "stop the bot and wait for it to finish shutting down before database maintenance",
            )
        } else {
            Error::project(
                format!("could not acquire the project database-maintenance lock: {error}"),
                "check that `.distime/` is readable and writable, then stop any Distime process using this project",
            )
        }
    })
}

/// The canonical project has one application directory (the project root).
/// Legacy projects may still use a systems/ tree while migrating.
fn is_root_application() -> bool {
    ["commands", "views", "api", "migrations", "assets", "tests"]
        .iter()
        .any(|directory| Path::new(directory).is_dir())
}

fn system_directory(name: &str) -> Option<PathBuf> {
    if is_root_application() {
        return (name == "app").then(|| PathBuf::from("."));
    }
    if is_root_application() {
        return (name == "app").then(|| PathBuf::from("."));
    }
    let path = Path::new(name);
    let safe = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|character| {
            matches!(
                character,
                '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\0'
            )
        })
        && path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)));
    safe.then(|| Path::new("systems").join(name))
}

#[derive(clap::Subcommand)]
pub enum Action {
    /// Plan system migrations, or explicitly apply them to the configured store
    Migrate {
        /// Optional legacy unit name; root applications use the single name "app".
        system: Option<String>,
        #[arg(long, requires = "yes")]
        apply: bool,
        #[arg(long, requires = "apply")]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Inspect the one application database (or legacy scopes during migration)
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Compare migration files with the recorded migration ledger
    Migrations {
        system: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect tables, fields, and indexes in the application database
    Schema {
        #[arg(default_value = "app")]
        system: String,
        #[arg(long)]
        json: bool,
    },
    /// Export the application database to a portable backup
    Backup {
        directory: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Restore a backup into a new, separate database directory
    Restore {
        directory: PathBuf,
        #[arg(long)]
        into: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

async fn open_unit_database(
    database: &database::Connection,
    name: &str,
) -> Result<database::Connection, surrealdb::Error> {
    if is_root_application() && name == "app" {
        Ok(database.clone())
    } else {
        database::scoped(database, name).await
    }
}

async fn existing_database_names(
    database: &database::Connection,
) -> Result<Vec<String>, String> {
    if is_root_application() {
        Ok(vec!["app".to_owned()])
    } else {
        database::namespace_databases(database).await
    }
}

fn database_path() -> Result<String> {
    let cfg = config::read(Path::new("."))?;
    Ok(std::env::var("DATABASE")
        .ok()
        .or(cfg.database)
        .unwrap_or_else(|| "data".into()))
}

fn path_entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn create_new_directory(path: &Path, purpose: &str) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| {
            Error::project(
                format!(
                    "could not create {purpose} parent '{}': {error}",
                    parent.display()
                ),
                "choose a writable parent directory",
            )
        })?;
    }
    fs::create_dir(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::project(
                format!("{purpose} destination '{}' already exists", path.display()),
                "choose a new path; existing data is never overwritten",
            )
        } else {
            Error::project(
                format!(
                    "could not create {purpose} directory '{}': {error}",
                    path.display()
                ),
                "choose a writable destination path",
            )
        }
    })
}

async fn status(json_output: bool) -> Result<()> {
    let _runtime_lock = ensure_runtime_stopped()?;
    let path = database_path()?;
    let local = local_systems(None)?;
    let database = connect_optional(&path).await?;

    let Some(database) = database else {
        let mut systems = Vec::with_capacity(local.len());
        for (name, dir) in &local {
            let files = migration_file_names(name)?;
            systems.push(json!({
                "name": name,
                "database": "not_created",
                "migration_files": files.len(),
                "pending_migrations": files,
                "path": dir,
            }));
        }
        let pending_count: usize = systems
            .iter()
            .map(|item| item["migration_files"].as_u64().unwrap_or_default() as usize)
            .sum();
        let report = json!({
            "path": path,
            "namespace": "distime",
            "initialized": false,
            "database_count": 0,
            "databases": [],
            "local_systems": systems,
            "pending_migration_count": pending_count,
        });
        if json_output {
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
        } else {
            ui::rule("database status");
            ui::warn("database store has not been initialized");
            ui::fields(&[
                ("path", &path),
                ("namespace", "distime"),
                ("local systems", &local.len().to_string()),
                ("pending migrations", &pending_count.to_string()),
            ]);
            if local.is_empty() {
                ui::note("No system folders were found under systems/.");
            } else {
                ui::section("local systems");
                let mut rows = vec![vec![
                    "System".to_string(),
                    "Migration files".to_string(),
                    "Database".to_string(),
                ]];
                for item in &systems {
                    rows.push(vec![
                        item["name"].as_str().unwrap_or("?").to_string(),
                        item["migration_files"]
                            .as_u64()
                            .unwrap_or_default()
                            .to_string(),
                        "not created".into(),
                    ]);
                }
                ui::table(&rows);
            }
            ui::note(
                "Run `distime database migrate` to review the plan, or `distime database migrate --apply --yes` to apply it.",
            );
        }
        return Ok(());
    };

    let names = existing_database_names(&database)
        .await
        .map_err(Error::internal)?;
    let mut databases = Vec::new();
    for name in &names {
        databases.push(inspect_database(&database, name).await?);
    }

    let mut uncreated = Vec::new();
    for (name, _) in &local {
        if !names.iter().any(|existing| existing == name) {
            let files = migration_file_names(name)?;
            uncreated.push(
                json!({ "name": name, "database": "not_created", "pending_migrations": files }),
            );
        }
    }
    let report = json!({
        "path": path,
        "namespace": "distime",
        "initialized": true,
        "database_count": names.len(),
        "databases": databases,
        "local_systems_not_created": uncreated,
    });
    database
        .shutdown()
        .await
        .map_err(|error| Error::internal(format!("could not close database cleanly: {error}")))?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        ui::rule("database status");
        ui::fields(&[
            ("path", &path),
            ("namespace", "distime"),
            ("databases", &names.len().to_string()),
        ]);
        if names.is_empty() {
            ui::note("No database scopes exist in the Distime namespace yet.");
        } else {
            ui::section("system databases");
            let mut rows = vec![vec![
                "Database".to_string(),
                "System folder".to_string(),
                "Tables".to_string(),
                "Applied".to_string(),
                "Pending".to_string(),
                "Drifted".to_string(),
                "Legacy".to_string(),
                "Orphaned".to_string(),
            ]];
            for item in &databases {
                let counts = &item["migration_counts"];
                rows.push(vec![
                    item["name"].as_str().unwrap_or("?").to_string(),
                    if item["local_system_directory"].as_bool().unwrap_or(false) {
                        "present"
                    } else {
                        "missing"
                    }
                    .into(),
                    item["table_count"].as_u64().unwrap_or_default().to_string(),
                    counts["applied"].as_u64().unwrap_or_default().to_string(),
                    counts["pending"].as_u64().unwrap_or_default().to_string(),
                    counts["drifted"].as_u64().unwrap_or_default().to_string(),
                    counts["legacy"].as_u64().unwrap_or_default().to_string(),
                    counts["orphaned"].as_u64().unwrap_or_default().to_string(),
                ]);
            }
            ui::table(&rows);
        }
        if !uncreated.is_empty() {
            ui::section("local systems without a database scope");
            let mut rows = vec![vec!["System".to_string(), "Pending files".to_string()]];
            for item in &uncreated {
                rows.push(vec![
                    item["name"].as_str().unwrap_or("?").to_string(),
                    item["pending_migrations"]
                        .as_array()
                        .map(Vec::len)
                        .unwrap_or_default()
                        .to_string(),
                ]);
            }
            ui::table(&rows);
        }
        ui::note(
            "Use `distime database migrations` for file-level status or `distime database schema <system>` for table details.",
        );
    }
    Ok(())
}

fn store_has_entries(path: &Path) -> Result<bool> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if path_entry_exists(path) {
                return Err(Error::project(
                    format!("database path '{}' is a dangling symlink", path.display()),
                    "repair the symlink or choose a valid database directory with `distime set database <path>`",
                ));
            }
            return Ok(false);
        }
        Err(error) => {
            return Err(Error::project(
                format!(
                    "could not inspect database path '{}': {error}",
                    path.display()
                ),
                "check that the configured database path is accessible",
            ));
        }
    };
    if !metadata.is_dir() {
        return Err(Error::project(
            format!("database path '{}' is not a directory", path.display()),
            "set the database path to a directory with `distime set database <path>`",
        ));
    }
    let mut entries = fs::read_dir(path).map_err(|error| {
        Error::project(
            format!(
                "could not inspect database directory '{}': {error}",
                path.display()
            ),
            "check that the database directory is readable",
        )
    })?;
    match entries.next() {
        None => Ok(false),
        Some(Ok(_)) => Ok(true),
        Some(Err(error)) => Err(Error::project(
            format!(
                "could not inspect database directory '{}': {error}",
                path.display()
            ),
            "check that the database directory is readable",
        )),
    }
}

async fn connect_optional(path: &str) -> Result<Option<database::Connection>> {
    if !store_has_entries(Path::new(path))? {
        return Ok(None);
    }
    let database = database::connect(path)
        .await
        .map_err(|error| Error::internal(format!("could not open database '{}': {error}", path)))?;
    Ok(Some(database))
}

async fn connect_existing() -> Result<(
    database::Connection,
    String,
    crate::components::runtime_status::RuntimeLock,
)> {
    let runtime_lock = ensure_runtime_stopped()?;
    let path = database_path()?;
    let database = connect_optional(&path).await?.ok_or_else(|| {
        Error::project(
            format!("database store '{}' has not been initialized", path),
            "start the project with `distime run`, restore a backup, or inspect pending files with `distime database migrations`",
        )
    })?;
    Ok((database, path, runtime_lock))
}

fn state_counts(migrations: &[database::MigrationStatus]) -> Value {
    let mut counts = serde_json::Map::new();
    for state in ["applied", "legacy", "pending", "drifted", "orphaned"] {
        counts.insert(
            state.to_string(),
            Value::from(migrations.iter().filter(|m| m.state == state).count()),
        );
    }
    Value::Object(counts)
}

async fn inspect_database(root: &database::Connection, name: &str) -> Result<Value> {
    let scoped = open_unit_database(root, name).await.map_err(|error| {
        Error::internal(format!("could not open database scope '{name}': {error}"))
    })?;
    let schema = database::schema::introspect(&scoped)
        .await
        .map_err(|error| {
            Error::internal(format!("could not inspect schema for '{name}': {error}"))
        })?;
    let local_system_dir = system_directory(name);
    let migrations = database::inspect_migrations(
        &scoped,
        local_system_dir
            .as_deref()
            .unwrap_or_else(|| Path::new(".distime/no-local-system-directory")),
        name,
    )
    .await
    .map_err(|error| {
        Error::internal(format!(
            "could not inspect migrations for '{name}': {error}"
        ))
    })?;
    Ok(json!({
        "name": name,
        "tables": schema.tables.iter().map(|table| json!({
            "name": table.name,
            "fields": table.fields.len(),
            "indexes": table.indexes.len(),
        })).collect::<Vec<_>>(),
        "table_count": schema.tables.len(),
        "local_system_directory": local_system_dir.as_deref().is_some_and(Path::is_dir),
        "migration_counts": state_counts(&migrations),
        "migrations": migrations,
    }))
}

fn migration_file_names(system: &str) -> Result<Vec<String>> {
    let Some(system_dir) = system_directory(system) else {
        return Err(Error::project(
            format!("'{system}' is not a safe system directory name"),
            "use a single system folder name from `systems/`",
        ));
    };
    let dir = system_dir.join("migrations");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&dir).map_err(|error| {
        Error::project(
            format!("could not read {}: {error}", dir.display()),
            "check that the migrations directory is readable",
        )
    })?;
    let mut names = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| Error::internal(format!("could not read migration entry: {error}")))?
            .path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("surql") {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    Ok(names)
}

fn local_systems(system: Option<&str>) -> Result<Vec<(String, PathBuf)>> {
    if is_root_application() {
        if let Some(system) = system
            && system != "app"
        {
            return Err(Error::project(
                format!("no application unit named '{system}'"),
                "this project has one application named 'app'",
            ));
        }
        return Ok(vec![("app".to_owned(), PathBuf::from("."))]);
    }

    if let Some(system) = system {
        let dir = system_directory(system).ok_or_else(|| {
            Error::project(
                format!("'{system}' is not a safe system directory name"),
                "use a single system folder name from `systems/`",
            )
        })?;
        if !dir.is_dir() {
            return Err(Error::project(
                format!("system directory '{}' does not exist", dir.display()),
                "choose a system folder from `systems/`",
            ));
        }
        return Ok(vec![(system.to_string(), dir)]);
    }

    let root = Path::new("systems");
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Error::project(
                format!("could not read systems directory: {error}"),
                "check that `systems/` is readable",
            ));
        }
    };
    let mut systems = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            Error::project(
                format!("could not read an entry in systems/: {error}"),
                "check that `systems/` is readable",
            )
        })?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            return Err(Error::project(
                "a system directory has a non-UTF-8 name",
                "rename the folder using a UTF-8 system identifier",
            ));
        };
        if system_directory(&name).is_none() {
            return Err(Error::project(
                format!("system directory '{name}' is not a valid Distime system name"),
                "rename the folder to a simple system identifier",
            ));
        }
        systems.push((name, path));
    }
    systems.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(systems)
}

async fn migration_status_for(
    database: Option<&database::Connection>,
    existing: &[String],
    system: &str,
    system_dir: &Path,
) -> Result<Vec<database::MigrationStatus>> {
    if let Some(database) = database.filter(|_| existing.iter().any(|name| name == system)) {
        let scoped = open_unit_database(database, system).await.map_err(|error| {
            Error::internal(format!("could not open database scope '{system}': {error}"))
        })?;
        return database::inspect_migrations(&scoped, system_dir, system)
            .await
            .map_err(Error::internal);
    }

    let dir = system_dir.join("migrations");
    let mut pending = Vec::new();
    if dir.exists() {
        for entry in fs::read_dir(&dir).map_err(|error| {
            Error::project(
                format!("could not read {}: {error}", dir.display()),
                "check that the migrations directory is readable",
            )
        })? {
            let path = entry
                .map_err(|error| {
                    Error::internal(format!("could not read migration entry: {error}"))
                })?
                .path();
            if path.extension().and_then(|extension| extension.to_str()) == Some("surql") {
                let file = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| {
                        Error::project(
                            format!(
                                "migration filename in '{}' is not valid UTF-8",
                                dir.display()
                            ),
                            "rename the migration file using a UTF-8 filename",
                        )
                    })?;
                pending.push(database::MigrationStatus {
                    file: file.to_string(),
                    state: "pending".into(),
                    applied_at: None,
                });
            }
        }
    }
    pending.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(pending)
}

async fn migrations(system: Option<&str>, json_output: bool) -> Result<()> {
    let _runtime_lock = ensure_runtime_stopped()?;
    let path = database_path()?;
    let database = connect_optional(&path).await?;
    let existing = if let Some(database) = database.as_ref() {
        existing_database_names(database)
            .await
            .map_err(Error::internal)?
    } else {
        Vec::new()
    };

    let mut names = BTreeSet::new();
    if let Some(system) = system {
        let local_dir = system_directory(system);
        let local_exists = local_dir.as_deref().is_some_and(Path::is_dir);
        let database_exists = existing.iter().any(|name| name == system);
        if !local_exists && !database_exists {
            if let Some(database) = database.as_ref() {
                database.shutdown().await.map_err(|error| {
                    Error::internal(format!("could not close database cleanly: {error}"))
                })?;
            }
            return Err(Error::project(
                format!("no local system directory or database scope named '{system}' exists"),
                "use a system folder from `systems/` or a scope shown by `distime database status`",
            ));
        }
        names.insert(system.to_string());
    } else {
        names.extend(existing.iter().cloned());
        names.extend(local_systems(None)?.into_iter().map(|(name, _)| name));
    }

    let mut result = Vec::new();
    for name in names {
        let dir = system_directory(&name)
            .unwrap_or_else(|| PathBuf::from(".distime/no-local-system-directory"));
        let entries = if dir.is_dir() {
            migration_status_for(database.as_ref(), &existing, &name, &dir).await?
        } else if let Some(database) = database
            .as_ref()
            .filter(|_| existing.iter().any(|item| item == &name))
        {
            let scoped = open_unit_database(database, &name).await.map_err(|error| {
                Error::internal(format!("could not open database scope '{name}': {error}"))
            })?;
            database::inspect_migrations(&scoped, &dir, &name)
                .await
                .map_err(Error::internal)?
        } else {
            Vec::new()
        };
        let database_state = if existing.iter().any(|item| item == &name) {
            "present"
        } else {
            "not_created"
        };
        result.push(json!({
            "system": name,
            "database": database_state,
            "migrations": entries,
        }));
    }

    if let Some(database) = database {
        database.shutdown().await.map_err(|error| {
            Error::internal(format!("could not close database cleanly: {error}"))
        })?;
    }
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "path": path, "systems": result }))
                .unwrap_or_default()
        );
    } else {
        ui::rule("migration status");
        ui::note(&format!("database: {path}"));
        if result.is_empty() {
            ui::note("No system databases or migration directories were found.");
        }
        for system in &result {
            let name = system["system"].as_str().unwrap_or("?");
            ui::section(name);
            if system["database"] == "not_created" {
                ui::warn("database scope has not been created; local migration files are pending");
            }
            let entries = system["migrations"].as_array().cloned().unwrap_or_default();
            if entries.is_empty() {
                ui::note("No migration files or ledger entries.");
                continue;
            }
            let mut rows = vec![vec![
                "File".to_string(),
                "State".to_string(),
                "Applied at".to_string(),
            ]];
            for entry in entries {
                rows.push(vec![
                    entry["file"].as_str().unwrap_or("?").to_string(),
                    entry["state"].as_str().unwrap_or("?").to_string(),
                    entry["applied_at"].as_str().unwrap_or("—").to_string(),
                ]);
            }
            ui::table(&rows);
        }
    }
    Ok(())
}

fn render_migration_report(path: &str, mode: &str, systems: &[Value], json_output: bool) {
    let migration_count: usize = systems
        .iter()
        .map(|item| {
            item["migrations"]
                .as_array()
                .map(Vec::len)
                .unwrap_or_default()
        })
        .sum();
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "path": path,
                "namespace": "distime",
                "mode": mode,
                "system_count": systems.len(),
                "migration_count": migration_count,
                "systems": systems,
            }))
            .unwrap_or_default()
        );
        return;
    }

    ui::rule(match mode {
        "applied" => "database migrations applied",
        "noop" => "database migration plan",
        _ => "database migration plan",
    });
    ui::note(&format!("database: {path}"));
    if systems.is_empty() {
        ui::note("No local system directories were found.");
        return;
    }
    if mode == "noop" {
        ui::ok("no migration files need applying; the database store was left unchanged");
    }
    let mut pending_total = 0usize;
    let mut drifted_total = 0usize;
    for system in systems {
        let name = system["system"].as_str().unwrap_or("?");
        ui::section(name);
        let state = system["database"].as_str().unwrap_or("unknown");
        ui::note(&format!("database scope: {state}"));
        let entries = system["migrations"].as_array().cloned().unwrap_or_default();
        if entries.is_empty() {
            ui::note("No migration files or ledger entries.");
            continue;
        }
        let mut rows = vec![vec![
            "File".to_string(),
            "State".to_string(),
            "Applied at".to_string(),
        ]];
        for entry in entries {
            let state = entry["state"].as_str().unwrap_or("?");
            if state == "pending" {
                pending_total += 1;
            } else if state == "drifted" {
                drifted_total += 1;
            }
            rows.push(vec![
                entry["file"].as_str().unwrap_or("?").to_string(),
                state.to_string(),
                entry["applied_at"].as_str().unwrap_or("—").to_string(),
            ]);
        }
        ui::table(&rows);
    }
    if mode == "noop" {
        return;
    } else if mode == "applied" {
        ui::ok(&format!(
            "migration pass finished · {migration_count} file(s) verified"
        ));
    } else if drifted_total > 0 {
        ui::warn(&format!(
            "{drifted_total} applied versioned migration(s) have changed on disk"
        ));
        ui::note("Do not edit an applied versioned migration. Add a new migration instead.");
    } else if pending_total == 0 {
        ui::ok("all local migrations are current");
    } else {
        ui::note(&format!(
            "{pending_total} migration file(s) need applying or re-applying"
        ));
        ui::note(
            "Review the plan, then run `distime database migrate --apply --yes` to apply all local systems.",
        );
    }
}

async fn migrate(system: Option<&str>, apply: bool, json_output: bool) -> Result<()> {
    let _runtime_lock = ensure_runtime_stopped()?;
    let systems = local_systems(system)?;
    if systems.is_empty() {
        return Err(Error::project(
            "no local system directories were found",
            "create a system under `systems/` before managing its migrations",
        ));
    }
    let path = database_path()?;
    let existing_database = connect_optional(&path).await?;
    let existing_names = if let Some(database) = existing_database.as_ref() {
        existing_database_names(database)
            .await
            .map_err(Error::internal)?
    } else {
        Vec::new()
    };

    let mut plans = Vec::with_capacity(systems.len());
    for (name, directory) in &systems {
        let migrations =
            migration_status_for(existing_database.as_ref(), &existing_names, name, directory)
                .await?;
        plans.push(json!({
            "system": name,
            "database": if existing_names.iter().any(|item| item == name) { "present" } else { "not_created" },
            "migrations": migrations,
        }));
    }

    if !apply {
        if let Some(database) = existing_database.as_ref() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        render_migration_report(&path, "plan", &plans, json_output);
        return Ok(());
    }

    let drifted: Vec<String> = plans
        .iter()
        .filter_map(|system| {
            let has_drift = system["migrations"]
                .as_array()
                .is_some_and(|entries| entries.iter().any(|entry| entry["state"] == "drifted"));
            has_drift.then(|| system["system"].as_str().unwrap_or("?").to_string())
        })
        .collect();
    if !drifted.is_empty() {
        if let Some(database) = existing_database.as_ref() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        return Err(Error::project(
            format!(
                "refusing to apply migrations because versioned files have drifted in: {}",
                drifted.join(", ")
            ),
            "never edit an applied versioned migration; add a new versioned file, or update a repeatable R__ migration",
        ));
    }

    let mut files_by_system = Vec::with_capacity(systems.len());
    for (name, directory) in &systems {
        files_by_system.push((name.clone(), directory.clone(), migration_file_names(name)?));
    }
    let has_migration_files = files_by_system
        .iter()
        .any(|(_, _, files)| !files.is_empty());
    if !has_migration_files {
        if let Some(database) = existing_database.as_ref() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        render_migration_report(&path, "noop", &plans, json_output);
        return Ok(());
    }

    let database = match existing_database {
        Some(database) => database,
        None => {
            if let Some(parent) = Path::new(&path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent).map_err(|error| {
                    Error::project(
                        format!(
                            "could not create database parent '{}': {error}",
                            parent.display()
                        ),
                        "choose a writable database path with `distime set database <path>`",
                    )
                })?;
            }
            database::connect(&path).await.map_err(|error| {
                Error::internal(format!("could not initialize database '{path}': {error}"))
            })?
        }
    };

    let mut applied_systems = Vec::new();
    for (name, directory, files) in &files_by_system {
        if files.is_empty() {
            continue;
        }
        let scoped = match open_unit_database(&database, name).await {
            Ok(scoped) => scoped,
            Err(error) => {
                let _ = database.shutdown().await;
                return Err(Error::internal(format!(
                    "could not open database scope '{name}': {error}; previously processed systems: {}",
                    applied_systems.join(", ")
                )));
            }
        };
        if let Err(error) = database::apply_schema(&scoped, directory, name).await {
            drop(scoped);
            let _ = database.shutdown().await;
            let previous = if applied_systems.is_empty() {
                "none".to_string()
            } else {
                applied_systems.join(", ")
            };
            return Err(Error::internal(format!(
                "migration application failed for '{name}': {error}\nSystems already processed in this pass: {previous}. The current system may also contain partial changes if a migration manages its own transactions. Inspect `distime database migrations {name}` before retrying."
            )));
        }
        drop(scoped);
        applied_systems.push(name.clone());
    }

    // Always shut down the embedded engine, even when post-apply inspection
    // fails. A successful apply is only reported after the ledger is checked
    // again, so a partially completed migration can never look green.
    let refreshed_result: Result<Vec<Value>> = async {
        let refreshed_names = existing_database_names(&database)
            .await
            .map_err(Error::internal)?;
        let mut refreshed = Vec::with_capacity(systems.len());
        for (name, directory) in &systems {
            let migrations = migration_status_for(Some(&database), &refreshed_names, name, directory).await?;
            refreshed.push(json!({
                "system": name,
                "database": if refreshed_names.iter().any(|item| item == name) { "present" } else { "not_created" },
                "migrations": migrations,
            }));
        }
        Ok(refreshed)
    }
    .await;
    let shutdown_result = database.shutdown().await;
    let refreshed = refreshed_result?;
    shutdown_result.map_err(|error| {
        Error::internal(format!(
            "could not close database cleanly after migration: {error}"
        ))
    })?;

    let unresolved: Vec<String> = refreshed
        .iter()
        .filter_map(|system| {
            let name = system["system"].as_str().unwrap_or("?");
            let states = system["migrations"].as_array()?;
            let pending: Vec<&str> = states
                .iter()
                .filter(|entry| matches!(entry["state"].as_str(), Some("pending" | "drifted")))
                .filter_map(|entry| entry["file"].as_str())
                .collect();
            (!pending.is_empty()).then(|| format!("{name}: {}", pending.join(", ")))
        })
        .collect();
    if !unresolved.is_empty() {
        return Err(Error::internal(format!(
            "migration pass finished but some files are still pending or drifted:\n{}\nInspect `distime database migrations` before retrying.",
            unresolved.join("\n")
        )));
    }

    render_migration_report(&path, "applied", &refreshed, json_output);
    Ok(())
}

async fn schema(system: &str, json_output: bool) -> Result<()> {
    let (database, path, _runtime_lock) = connect_existing().await?;
    let names = existing_database_names(&database)
        .await
        .map_err(Error::internal)?;
    if !names.iter().any(|name| name == system) {
        return Err(Error::project(
            format!("no database scope named '{system}' exists"),
            "run `distime database status` to see the available scopes",
        ));
    }
    let scoped = open_unit_database(&database, system).await.map_err(|error| {
        Error::internal(format!("could not open database scope '{system}': {error}"))
    })?;
    let schema = database::schema::introspect(&scoped)
        .await
        .map_err(Error::internal)?;

    let body = json!({
        "path": path,
        "system": system,
        "tables": schema.tables.iter().map(|table| json!({
            "name": table.name,
            "fields": table.fields.iter().map(|field| json!({
                "name": field.name,
                "type": field.kind,
                "default": field.default,
                "readonly": field.readonly,
            })).collect::<Vec<_>>(),
            "indexes": table.indexes,
        })).collect::<Vec<_>>(),
    });
    drop(scoped);
    database
        .shutdown()
        .await
        .map_err(|error| Error::internal(format!("could not close database cleanly: {error}")))?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
    } else {
        ui::rule(&format!("database schema · {system}"));
        ui::note(&format!("store: {path}"));
        if schema.tables.is_empty() {
            ui::note("No tables are defined in this system database.");
        }
        for table in schema.tables {
            ui::section(&table.name);
            let mut rows = vec![vec![
                "Field".to_string(),
                "Type".to_string(),
                "Default".to_string(),
                "Readonly".to_string(),
            ]];
            for field in table.fields {
                rows.push(vec![
                    field.name,
                    field.kind.unwrap_or_else(|| "—".into()),
                    field.default.unwrap_or_else(|| "—".into()),
                    if field.readonly { "yes" } else { "no" }.into(),
                ]);
            }
            if rows.len() > 1 {
                ui::table(&rows);
            }
            if !table.indexes.is_empty() {
                ui::note(&format!("indexes: {}", table.indexes.join(", ")));
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupManifest {
    format: String,
    namespace: String,
    created_at: String,
    databases: Vec<BackupDatabase>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupDatabase {
    name: String,
    file: String,
}

async fn backup(directory: &Path, json_output: bool) -> Result<()> {
    let (database, source_path, _runtime_lock) = connect_existing().await?;
    if path_entry_exists(directory) {
        return Err(Error::project(
            format!(
                "backup destination '{}' already exists",
                directory.display()
            ),
            "choose a new directory so an existing backup is never overwritten",
        ));
    }
    let source_absolute = fs::canonicalize(Path::new(&source_path)).map_err(|error| {
        Error::project(
            format!("could not resolve database directory '{source_path}': {error}"),
            "check the configured database path and its permissions",
        )
    })?;
    let destination_absolute = resolved_path(directory).map_err(|error| {
        Error::project(
            format!(
                "could not resolve backup destination '{}': {error}",
                directory.display()
            ),
            "choose a destination beneath a directory that exists and is writable",
        )
    })?;
    if destination_absolute.starts_with(&source_absolute) {
        return Err(Error::project(
            "backup destination is inside the active database directory",
            "write backups outside the configured database directory so exports cannot interfere with the store",
        ));
    }
    let names = existing_database_names(&database)
        .await
        .map_err(Error::internal)?;
    if names.is_empty() {
        return Err(Error::project(
            "the Distime namespace contains no databases to back up",
            "start the project once with `distime run` or restore an existing backup",
        ));
    }
    create_new_directory(directory, "backup")?;
    let created_absolute = fs::canonicalize(directory).map_err(|error| {
        let _ = fs::remove_dir_all(directory);
        Error::project(
            format!(
                "could not resolve newly created backup directory '{}': {error}",
                directory.display()
            ),
            "choose a local writable destination path",
        )
    })?;
    if created_absolute.starts_with(&source_absolute) {
        let _ = fs::remove_dir_all(directory);
        return Err(Error::project(
            "backup destination resolved inside the active database directory",
            "write backups outside the configured database directory",
        ));
    }

    let mut entries = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let scoped = match open_unit_database(&database, name).await {
            Ok(scoped) => scoped,
            Err(error) => {
                let _ = fs::remove_dir_all(directory);
                return Err(Error::internal(format!(
                    "could not open database scope '{name}': {error}"
                )));
            }
        };
        let file = format!("database-{index:04}.surql");
        let destination = directory.join(&file);
        if let Err(error) = scoped.export(&destination).await {
            let _ = fs::remove_dir_all(directory);
            return Err(Error::internal(format!(
                "failed to export database '{name}': {error}"
            )));
        }
        entries.push(BackupDatabase {
            name: name.clone(),
            file,
        });
    }

    let manifest = BackupManifest {
        format: "distime-surreal-backup-v1".into(),
        namespace: "distime".into(),
        created_at: chrono::Utc::now().to_rfc3339(),
        databases: entries,
    };
    database.shutdown().await.map_err(|error| {
        let _ = fs::remove_dir_all(directory);
        Error::internal(format!(
            "could not close database cleanly after backup: {error}"
        ))
    })?;
    let manifest_path = directory.join("backup.json");
    let body = match serde_json::to_vec_pretty(&manifest) {
        Ok(body) => body,
        Err(error) => {
            let _ = fs::remove_dir_all(directory);
            return Err(Error::internal(format!(
                "could not encode backup manifest: {error}"
            )));
        }
    };
    if let Err(error) = fs::write(&manifest_path, body) {
        let _ = fs::remove_dir_all(directory);
        return Err(Error::internal(format!(
            "could not write backup manifest: {error}"
        )));
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "backup": directory,
                "source": source_path,
                "namespace": manifest.namespace,
                "created_at": manifest.created_at,
                "databases": manifest.databases.iter().map(|database| &database.name).collect::<Vec<_>>(),
            }))
            .unwrap_or_default()
        );
    } else {
        ui::ok(&format!(
            "backed up {} database(s)",
            manifest.databases.len()
        ));
        ui::note(&format!("source: {source_path}"));
        ui::note(&format!("backup: {}", directory.display()));
        ui::note("Keep this directory somewhere safe; it contains your project data.");
    }
    Ok(())
}

fn absolute_normalized(path: &Path) -> PathBuf {
    let input = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for component in input.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve all existing ancestors so a symlink cannot disguise a destination
/// inside the active store or backup directory. Missing suffix components are
/// appended after the nearest canonical ancestor.
fn resolved_path(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = absolute_normalized(path);
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::<OsString>::new();
    while !path_entry_exists(ancestor) {
        let name = ancestor.file_name().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "path has no existing ancestor",
            )
        })?;
        missing.push(name.to_os_string());
        ancestor = ancestor.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "path has no existing ancestor",
            )
        })?;
    }
    let mut resolved = fs::canonicalize(ancestor)?;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

async fn restore(directory: &Path, into: &Path, json_output: bool) -> Result<()> {
    let manifest_path = directory.join("backup.json");
    let source = fs::read_to_string(&manifest_path).map_err(|error| {
        Error::project(
            format!(
                "could not read backup manifest '{}': {error}",
                manifest_path.display()
            ),
            "choose a Distime backup directory containing backup.json",
        )
    })?;
    let manifest: BackupManifest = serde_json::from_str(&source).map_err(|error| {
        Error::project(
            format!("backup manifest is invalid: {error}"),
            "use a backup created by `distime database backup`",
        )
    })?;
    if manifest.format != "distime-surreal-backup-v1" || manifest.namespace != "distime" {
        return Err(Error::project(
            "backup format or namespace is not supported",
            "use a backup created by this version of Distime",
        ));
    }
    if manifest.databases.is_empty() {
        return Err(Error::project(
            "backup contains no databases",
            "create a fresh backup with `distime database backup`",
        ));
    }

    let configured = PathBuf::from(database_path()?);
    let restore_absolute = resolved_path(into).map_err(|error| {
        Error::project(
            format!(
                "could not resolve restore destination '{}': {error}",
                into.display()
            ),
            "choose a destination beneath a directory that exists and is writable",
        )
    })?;
    let configured_absolute = resolved_path(&configured).map_err(|error| {
        Error::project(
            format!(
                "could not resolve configured database path '{}': {error}",
                configured.display()
            ),
            "check the configured database path before restoring",
        )
    })?;
    if restore_absolute.starts_with(&configured_absolute) {
        return Err(Error::project(
            "restore destination is inside the currently configured database directory",
            "restore outside the active store, inspect the result, then switch with `distime set database <path>`",
        ));
    }
    let backup_absolute = fs::canonicalize(directory).map_err(|error| {
        Error::project(
            format!(
                "could not resolve backup directory '{}': {error}",
                directory.display()
            ),
            "choose a readable backup directory",
        )
    })?;
    if restore_absolute.starts_with(&backup_absolute) {
        return Err(Error::project(
            "restore destination is inside the backup directory",
            "keep the portable backup unchanged and restore into a separate directory",
        ));
    }
    if path_entry_exists(into) {
        return Err(Error::project(
            format!("restore destination '{}' already exists", into.display()),
            "restore is deliberately non-destructive: choose a path that does not exist",
        ));
    }
    let mut database_names = BTreeSet::new();
    let mut file_names = BTreeSet::new();
    if manifest.databases.iter().any(|entry| {
        entry.name.is_empty()
            || entry.file.is_empty()
            || Path::new(&entry.file).file_name().and_then(|v| v.to_str())
                != Some(entry.file.as_str())
            || Path::new(&entry.file).extension().and_then(|v| v.to_str()) != Some("surql")
            || !database_names.insert(entry.name.clone())
            || !file_names.insert(entry.file.clone())
    }) {
        return Err(Error::project(
            "backup manifest contains an unsafe path or duplicate database entry",
            "each database and each .surql dump filename must appear exactly once",
        ));
    }
    for entry in &manifest.databases {
        let file = directory.join(&entry.file);
        if !file.is_file() {
            return Err(Error::project(
                format!("backup file '{}' is missing", file.display()),
                "restore requires every database dump listed in backup.json",
            ));
        }
        let resolved_file = fs::canonicalize(&file).map_err(|error| {
            Error::project(
                format!(
                    "could not resolve backup file '{}': {error}",
                    file.display()
                ),
                "check that every dump file is readable",
            )
        })?;
        if !resolved_file.starts_with(&backup_absolute) {
            return Err(Error::project(
                format!(
                    "backup file '{}' resolves outside the backup directory",
                    entry.file
                ),
                "backup dump files must not be symlinks to files outside the selected backup",
            ));
        }
    }

    create_new_directory(into, "restore")?;
    let created_absolute = fs::canonicalize(into).map_err(|error| {
        Error::project(
            format!(
                "could not resolve newly created restore destination '{}': {error}",
                into.display()
            ),
            "choose a local writable destination path",
        )
    })?;
    if created_absolute.starts_with(&configured_absolute)
        || created_absolute.starts_with(&backup_absolute)
    {
        let _ = fs::remove_dir(into);
        return Err(Error::project(
            "restore destination resolved inside the active store or backup directory",
            "restore into a separate directory outside both locations",
        ));
    }
    let target = into.to_string_lossy().to_string();
    let database = database::connect(&target)
        .await
        .map_err(|error| Error::internal(format!(
            "could not initialize restore destination '{}': {error}; the new directory may be partially initialized and should be removed before retrying",
            into.display()
        )))?;

    for entry in &manifest.databases {
        let scoped = open_unit_database(&database, &entry.name)
            .await
            .map_err(|error| Error::internal(format!(
                "could not create database scope '{}': {error}; the destination may be partially restored at '{}' and must be removed before retrying",
                entry.name,
                into.display()
            )))?;
        let file = directory.join(&entry.file);
        scoped.import(&file).await.map_err(|error| {
            Error::internal(format!(
                "restore failed while importing database '{}': {error}; the destination is partially restored at '{}' and must be removed before retrying",
                entry.name,
                into.display()
            ))
        })?;
    }
    database.shutdown().await.map_err(|error| {
        Error::internal(format!(
            "could not close restored database cleanly: {error}"
        ))
    })?;

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "restored_to": into,
                "namespace": manifest.namespace,
                "databases": manifest.databases.iter().map(|database| &database.name).collect::<Vec<_>>(),
                "next_step": format!("distime set database {}", into.display()),
            }))
            .unwrap_or_default()
        );
    } else {
        ui::ok(&format!(
            "restored {} database(s) into a new store",
            manifest.databases.len()
        ));
        ui::note(&format!("destination: {}", into.display()));
        ui::note(&format!(
            "current database remains unchanged: {}",
            configured.display()
        ));
        ui::note(&format!(
            "switch after inspection: distime set database {}",
            into.display()
        ));
    }
    Ok(())
}

pub async fn run(action: Option<Action>) -> Result<()> {
    match action {
        None => status(false).await,
        Some(Action::Migrate {
            system,
            apply,
            yes: _,
            json,
        }) => migrate(system.as_deref(), apply, json).await,
        Some(Action::Status { json }) => status(json).await,
        Some(Action::Migrations { system, json }) => migrations(system.as_deref(), json).await,
        Some(Action::Schema { system, json }) => schema(&system, json).await,
        Some(Action::Backup { directory, json }) => backup(&directory, json).await,
        Some(Action::Restore {
            directory,
            into,
            json,
        }) => restore(&directory, &into, json).await,
    }
}

#[cfg(test)]
mod tests {
    use super::system_directory;
    use clap::Parser;

    #[test]
    fn system_directory_rejects_path_traversal_and_platform_specials() {
        assert!(system_directory("economy").is_some());
        assert!(system_directory("economy-v2").is_some());
        assert!(system_directory("../secrets").is_none());
        assert!(system_directory("a/b").is_none());
        assert!(system_directory(r"a\b").is_none());
        assert!(system_directory("C:store").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn database_path_rejects_a_dangling_symlink() {
        use super::store_has_entries;
        use std::{
            os::unix::fs::symlink,
            time::{SystemTime, UNIX_EPOCH},
        };

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("distime-dangling-database-{nonce}"));
        std::fs::create_dir_all(&root).expect("temporary directory should be created");
        let link = root.join("store");
        symlink(root.join("missing-target"), &link).expect("dangling symlink should be created");

        assert!(store_has_entries(&link).is_err());
        let _ = std::fs::remove_file(link);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn applying_migrations_requires_both_explicit_confirmation_flags() {
        assert!(crate::Cli::try_parse_from(["distime", "database", "migrate", "--apply"]).is_err());
        assert!(crate::Cli::try_parse_from(["distime", "database", "migrate", "--yes"]).is_err());
        assert!(
            crate::Cli::try_parse_from(["distime", "database", "migrate", "--apply", "--yes"])
                .is_ok()
        );
        assert!(
            crate::Cli::try_parse_from([
                "distime", "database", "migrate", "economy", "--apply", "--yes", "--json"
            ])
            .is_ok()
        );
    }
}
