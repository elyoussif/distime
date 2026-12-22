use std::{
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

fn ensure_application_project() -> Result<()> {
    if manifest::project::has_root_layout(Path::new(".")) {
        Ok(())
    } else {
        Err(Error::project(
            "no Distime application was found in the current directory",
            "run this command from the project root containing commands/, api/, or migrations/",
        ))
    }
}

#[derive(clap::Subcommand)]
pub enum Action {
    /// Plan application migrations, or explicitly apply them to the configured store
    Migrate {
        #[arg(long, requires = "yes")]
        apply: bool,
        #[arg(long, requires = "apply")]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Inspect the application database
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Compare application migration files with the recorded ledger
    Migrations {
        #[arg(long)]
        json: bool,
    },
    /// Inspect tables, fields, and indexes in the application database
    Schema {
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
    ensure_application_project()?;
    let path = database_path()?;
    let database = connect_optional(&path).await?;

    let (initialized, schema, migrations) = if let Some(database) = database.as_ref() {
        let schema = database::schema::introspect(database)
            .await
            .map_err(Error::internal)?;
        let migrations = database::inspect_migrations(database, Path::new("."), "app")
            .await
            .map_err(Error::internal)?;
        (true, Some(schema), migrations)
    } else {
        (false, None, pending_migrations()?)
    };

    let report = json!({
        "path": path,
        "namespace": "distime",
        "initialized": initialized,
        "application": {
            "name": "app",
            "database": if initialized { "present" } else { "not_created" },
            "table_count": schema.as_ref().map_or(0, |schema| schema.tables.len()),
            "tables": schema.as_ref().map(|schema| schema.tables.iter().map(|table| json!({
                "name": table.name,
                "fields": table.fields.len(),
                "indexes": table.indexes.len(),
            })).collect::<Vec<_>>()).unwrap_or_default(),
            "migration_counts": state_counts(&migrations),
            "migrations": migrations,
        },
    });

    if let Some(database) = database {
        database.shutdown().await.map_err(|error| {
            Error::internal(format!("could not close database cleanly: {error}"))
        })?;
    }

    if json_output {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return Ok(());
    }

    ui::rule("database status");
    ui::fields(&[
        ("path", &path),
        ("namespace", "distime"),
        ("application", "app"),
        ("database", if initialized { "present" } else { "not created" }),
        (
            "tables",
            &schema.as_ref().map_or(0, |schema| schema.tables.len()).to_string(),
        ),
        (
            "pending migrations",
            &migrations.iter().filter(|migration| migration.state == "pending").count().to_string(),
        ),
    ]);
    if !initialized {
        ui::warn("application database has not been initialized");
    }
    if migrations.is_empty() {
        ui::note("No migration files or ledger entries.");
    } else {
        ui::section("application migrations");
        let mut rows = vec![vec![
            "File".to_string(),
            "State".to_string(),
            "Applied at".to_string(),
        ]];
        for migration in migrations {
            rows.push(vec![
                migration.file,
                migration.state,
                migration.applied_at.unwrap_or_else(|| "—".into()),
            ]);
        }
        ui::table(&rows);
    }
    if !initialized {
        ui::note("Run distime database migrate to review the plan, then distime database migrate --apply --yes to apply it.");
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

fn migration_file_names() -> Result<Vec<String>> {
    let directory = Path::new("migrations");
    if !directory.is_dir() {
        return Ok(Vec::new());
    }

    let mut files = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| {
        Error::project(
            format!("could not read {}: {error}", directory.display()),
            "check that the migrations directory is readable",
        )
    })? {
        let path = entry
            .map_err(|error| Error::internal(format!("could not read migration entry: {error}")))?
            .path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("surql") {
            let name = path.file_name().and_then(|name| name.to_str()).ok_or_else(|| {
                Error::project(
                    format!("migration filename in '{}' is not valid UTF-8", directory.display()),
                    "rename the migration file using a UTF-8 filename",
                )
            })?;
            files.push(name.to_owned());
        }
    }
    files.sort();
    Ok(files)
}

fn pending_migrations() -> Result<Vec<database::MigrationStatus>> {
    Ok(migration_file_names()?
        .into_iter()
        .map(|file| database::MigrationStatus {
            file,
            state: "pending".into(),
            applied_at: None,
        })
        .collect())
}

async fn migration_status_for(
    database: Option<&database::Connection>,
) -> Result<Vec<database::MigrationStatus>> {
    match database {
        Some(database) => database::inspect_migrations(database, Path::new("."), "app")
            .await
            .map_err(Error::internal),
        None => pending_migrations(),
    }
}

async fn migrations(json_output: bool) -> Result<()> {
    let _runtime_lock = ensure_runtime_stopped()?;
    ensure_application_project()?;
    let path = database_path()?;
    let database = connect_optional(&path).await?;
    let initialized = database.is_some();
    let migrations = migration_status_for(database.as_ref()).await?;

    if let Some(database) = database {
        database.shutdown().await.map_err(|error| {
            Error::internal(format!("could not close database cleanly: {error}"))
        })?;
    }

    let report = json!({
        "path": path,
        "application": "app",
        "database": if initialized { "present" } else { "not_created" },
        "migrations": migrations,
    });
    if json_output {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return Ok(());
    }

    ui::rule("migration status");
    ui::note(&format!("database: {path}"));
    ui::section("app");
    if !initialized {
        ui::warn("application database has not been created; local migration files are pending");
    }
    if migrations.is_empty() {
        ui::note("No migration files or ledger entries.");
        return Ok(());
    }

    let mut rows = vec![vec![
        "File".to_string(),
        "State".to_string(),
        "Applied at".to_string(),
    ]];
    for migration in migrations {
        rows.push(vec![
            migration.file,
            migration.state,
            migration.applied_at.unwrap_or_else(|| "—".into()),
        ]);
    }
    ui::table(&rows);
    Ok(())
}

fn render_migration_report(
    path: &str,
    mode: &str,
    application: &Value,
    json_output: bool,
) {
    let migrations = application["migrations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "path": path,
                "namespace": "distime",
                "mode": mode,
                "application": application,
                "migration_count": migrations.len(),
            }))
            .unwrap_or_default()
        );
        return;
    }

    ui::rule(if mode == "applied" {
        "database migrations applied"
    } else {
        "database migration plan"
    });
    ui::note(&format!("database: {path}"));
    ui::section("app");
    ui::note(&format!(
        "application database: {}",
        application["database"].as_str().unwrap_or("unknown")
    ));

    let mut rows = vec![vec![
        "File".to_string(),
        "State".to_string(),
        "Applied at".to_string(),
    ]];
    let mut pending = 0usize;
    let mut drifted = 0usize;
    for migration in migrations {
        match migration["state"].as_str().unwrap_or("?") {
            "pending" => pending += 1,
            "drifted" => drifted += 1,
            _ => {}
        }
        rows.push(vec![
            migration["file"].as_str().unwrap_or("?").to_string(),
            migration["state"].as_str().unwrap_or("?").to_string(),
            migration["applied_at"].as_str().unwrap_or("—").to_string(),
        ]);
    }
    if rows.len() > 1 {
        ui::table(&rows);
    } else {
        ui::note("No migration files or ledger entries.");
    }

    match mode {
        "noop" => ui::ok("no migration files need applying; the database store was left unchanged"),
        "applied" => ui::ok(&format!("migration pass finished · {} file(s) verified", rows.len() - 1)),
        _ if drifted > 0 => {
            ui::warn(&format!("{drifted} applied versioned migration(s) have changed on disk"));
            ui::note("Do not edit an applied versioned migration. Add a new migration instead.");
        }
        _ if pending == 0 => ui::ok("all local migrations are current"),
        _ => {
            ui::note(&format!("{pending} migration file(s) need applying or re-applying"));
            ui::note("Review the plan, then run distime database migrate --apply --yes.");
        }
    }
}

async fn migrate(apply: bool, json_output: bool) -> Result<()> {
    let _runtime_lock = ensure_runtime_stopped()?;
    ensure_application_project()?;
    let path = database_path()?;
    let mut existing_database = connect_optional(&path).await?;
    let migrations = migration_status_for(existing_database.as_ref()).await?;
    let plan = json!({
        "application": "app",
        "database": if existing_database.is_some() { "present" } else { "not_created" },
        "migrations": migrations,
    });

    if !apply {
        if let Some(database) = existing_database.take() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        render_migration_report(&path, "plan", &plan, json_output);
        return Ok(());
    }

    let drifted: Vec<&str> = migrations
        .iter()
        .filter(|migration| migration.state == "drifted")
        .map(|migration| migration.file.as_str())
        .collect();
    if !drifted.is_empty() {
        if let Some(database) = existing_database.take() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        return Err(Error::project(
            format!("refusing to apply migrations because versioned files have drifted: {}", drifted.join(", ")),
            "never edit an applied versioned migration; add a new versioned file, or update a repeatable R__ migration",
        ));
    }

    if migration_file_names()?.is_empty() {
        if let Some(database) = existing_database.take() {
            database.shutdown().await.map_err(|error| {
                Error::internal(format!("could not close database cleanly: {error}"))
            })?;
        }
        render_migration_report(&path, "noop", &plan, json_output);
        return Ok(());
    }

    let database = match existing_database.take() {
        Some(database) => database,
        None => {
            if let Some(parent) = Path::new(&path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent).map_err(|error| {
                    Error::project(
                        format!("could not create database parent '{}': {error}", parent.display()),
                        "choose a writable database path with distime set database",
                    )
                })?;
            }
            database::connect(&path).await.map_err(|error| {
                Error::internal(format!("could not initialize database '{path}': {error}"))
            })?
        }
    };

    if let Err(error) = database::apply_schema(&database, Path::new("."), "app").await {
        let _ = database.shutdown().await;
        return Err(Error::internal(format!(
            "migration application failed: {error}. The database may contain partial changes if a migration manages its own transactions; inspect distime database migrations before retrying."
        )));
    }

    let refreshed = database::inspect_migrations(&database, Path::new("."), "app")
        .await
        .map_err(Error::internal)?;
    database.shutdown().await.map_err(|error| {
        Error::internal(format!("could not close database cleanly after migration: {error}"))
    })?;

    let unresolved: Vec<&str> = refreshed
        .iter()
        .filter(|migration| matches!(migration.state.as_str(), "pending" | "drifted"))
        .map(|migration| migration.file.as_str())
        .collect();
    if !unresolved.is_empty() {
        return Err(Error::internal(format!(
            "migration pass finished but some files are still pending or drifted: {}. Inspect distime database migrations before retrying.",
            unresolved.join(", ")
        )));
    }

    let report = json!({
        "application": "app",
        "database": "present",
        "migrations": refreshed,
    });
    render_migration_report(&path, "applied", &report, json_output);
    Ok(())
}

async fn schema(json_output: bool) -> Result<()> {
    ensure_application_project()?;
    let (database, path, _runtime_lock) = connect_existing().await?;
    let schema = database::schema::introspect(&database)
        .await
        .map_err(Error::internal)?;
    database.shutdown().await.map_err(|error| {
        Error::internal(format!("could not close database cleanly: {error}"))
    })?;

    let tables: Vec<Value> = schema.tables.iter().map(|table| json!({
        "name": table.name,
        "fields": table.fields.iter().map(|field| json!({
            "name": field.name,
            "type": field.kind,
            "default": field.default,
            "readonly": field.readonly,
        })).collect::<Vec<_>>(),
        "indexes": table.indexes,
    })).collect();
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "path": path,
                "application": "app",
                "tables": tables,
            }))
            .unwrap_or_default()
        );
    } else {
        ui::rule("database schema · app");
        ui::note(&format!("store: {path}"));
        if schema.tables.is_empty() {
            ui::note("No tables are defined in this application database.");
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
    application: BackupDatabase,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupDatabase {
    name: String,
    file: String,
}

async fn backup(directory: &Path, json_output: bool) -> Result<()> {
    ensure_application_project()?;
    let (database, source_path, _runtime_lock) = connect_existing().await?;
    if path_entry_exists(directory) {
        return Err(Error::project(
            format!("backup destination '{}' already exists", directory.display()),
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
            format!("could not resolve backup destination '{}': {error}", directory.display()),
            "choose a destination beneath a directory that exists and is writable",
        )
    })?;
    if destination_absolute.starts_with(&source_absolute) {
        return Err(Error::project(
            "backup destination is inside the active database directory",
            "write backups outside the configured database directory so exports cannot interfere with the store",
        ));
    }

    create_new_directory(directory, "backup")?;
    let created_absolute = fs::canonicalize(directory).map_err(|error| {
        let _ = fs::remove_dir_all(directory);
        Error::project(
            format!("could not resolve newly created backup directory '{}': {error}", directory.display()),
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

    let file = "application.surql".to_owned();
    let destination = directory.join(&file);
    if let Err(error) = database.export(&destination).await {
        let _ = fs::remove_dir_all(directory);
        return Err(Error::internal(format!("failed to export application database: {error}")));
    }

    let manifest = BackupManifest {
        format: "distime-surreal-backup-v2".into(),
        namespace: "distime".into(),
        created_at: chrono::Utc::now().to_rfc3339(),
        application: BackupDatabase {
            name: "app".into(),
            file,
        },
    };
    database.shutdown().await.map_err(|error| {
        let _ = fs::remove_dir_all(directory);
        Error::internal(format!("could not close database cleanly after backup: {error}"))
    })?;

    let body = serde_json::to_vec_pretty(&manifest).map_err(|error| {
        let _ = fs::remove_dir_all(directory);
        Error::internal(format!("could not encode backup manifest: {error}"))
    })?;
    if let Err(error) = fs::write(directory.join("backup.json"), body) {
        let _ = fs::remove_dir_all(directory);
        return Err(Error::internal(format!("could not write backup manifest: {error}")));
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "backup": directory,
                "source": source_path,
                "namespace": manifest.namespace,
                "created_at": manifest.created_at,
                "application": manifest.application.name,
                "dump": manifest.application.file,
            }))
            .unwrap_or_default()
        );
    } else {
        ui::ok("backed up the application database");
        ui::note(&format!("source: {source_path}"));
        ui::note(&format!("backup: {}", directory.display()));
        ui::note("Keep this directory somewhere safe; it contains your project data.");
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
    let names = application_database_names(&database)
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
        let application_db = match open_application_database(&database, name).await {
            Ok(application_db) => application_db,
            Err(error) => {
                let _ = fs::remove_dir_all(directory);
                return Err(Error::internal(format!(
                    "could not open application database '{name}': {error}"
                )));
            }
        };
        let file = format!("database-{index:04}.surql");
        let destination = directory.join(&file);
        if let Err(error) = application_db.export(&destination).await {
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
            format!("could not read backup manifest '{}': {error}", manifest_path.display()),
            "choose a Distime backup directory containing backup.json",
        )
    })?;
    let manifest: BackupManifest = serde_json::from_str(&source).map_err(|error| {
        Error::project(
            format!("backup manifest is invalid: {error}"),
            "use a backup created by distime database backup",
        )
    })?;
    if manifest.format != "distime-surreal-backup-v2"
        || manifest.namespace != "distime"
        || manifest.application.name != "app"
    {
        return Err(Error::project(
            "backup format or application is not supported",
            "create a fresh backup with this version of Distime",
        ));
    }
    if manifest.application.file.is_empty()
        || Path::new(&manifest.application.file)
            .file_name()
            .and_then(|name| name.to_str())
            != Some(manifest.application.file.as_str())
        || Path::new(&manifest.application.file)
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("surql")
    {
        return Err(Error::project(
            "backup manifest contains an unsafe dump path",
            "the application dump must be a single .surql file in the backup directory",
        ));
    }

    let configured = PathBuf::from(database_path()?);
    let restore_absolute = resolved_path(into).map_err(|error| {
        Error::project(
            format!("could not resolve restore destination '{}': {error}", into.display()),
            "choose a destination beneath a directory that exists and is writable",
        )
    })?;
    let configured_absolute = resolved_path(&configured).map_err(|error| {
        Error::project(
            format!("could not resolve configured database path '{}': {error}", configured.display()),
            "check the configured database path before restoring",
        )
    })?;
    if restore_absolute.starts_with(&configured_absolute) {
        return Err(Error::project(
            "restore destination is inside the currently configured database directory",
            "restore outside the active store, inspect the result, then switch with distime set database",
        ));
    }

    let backup_absolute = fs::canonicalize(directory).map_err(|error| {
        Error::project(
            format!("could not resolve backup directory '{}': {error}", directory.display()),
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

    let dump = directory.join(&manifest.application.file);
    if !dump.is_file() {
        return Err(Error::project(
            format!("backup file '{}' is missing", dump.display()),
            "restore requires the application dump listed in backup.json",
        ));
    }
    let resolved_dump = fs::canonicalize(&dump).map_err(|error| {
        Error::project(
            format!("could not resolve backup file '{}': {error}", dump.display()),
            "check that the application dump is readable",
        )
    })?;
    if !resolved_dump.starts_with(&backup_absolute) {
        return Err(Error::project(
            "backup dump resolves outside the backup directory",
            "the application dump must not be a symlink to a file outside the selected backup",
        ));
    }

    create_new_directory(into, "restore")?;
    let created_absolute = fs::canonicalize(into).map_err(|error| {
        Error::project(
            format!("could not resolve newly created restore destination '{}': {error}", into.display()),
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
    let database = database::connect(&target).await.map_err(|error| {
        Error::internal(format!(
            "could not initialize restore destination '{}': {error}; the new directory may be partially initialized and should be removed before retrying",
            into.display()
        ))
    })?;
    if let Err(error) = database.import(&dump).await {
        let _ = database.shutdown().await;
        return Err(Error::internal(format!(
            "restore failed while importing the application database: {error}; the destination is partially restored at '{}' and must be removed before retrying",
            into.display()
        )));
    }
    database.shutdown().await.map_err(|error| {
        Error::internal(format!("could not close restored database cleanly: {error}"))
    })?;

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "restored_to": into,
                "namespace": manifest.namespace,
                "application": manifest.application.name,
                "next_step": format!("distime set database {}", into.display()),
            }))
            .unwrap_or_default()
        );
    } else {
        ui::ok("restored the application database into a new store");
        ui::note(&format!("destination: {}", into.display()));
        ui::note(&format!("current database remains unchanged: {}", configured.display()));
        ui::note(&format!("switch after inspection: distime set database {}", into.display()));
    }
    Ok(())
}

pub async fn run(action: Option<Action>) -> Result<()> {
    match action {
        None => status(false).await,
        Some(Action::Migrate {
            apply,
            yes: _,
            json,
        }) => migrate(apply, json).await,
        Some(Action::Status { json }) => status(json).await,
        Some(Action::Migrations { json }) => migrations(json).await,
        Some(Action::Schema { json }) => schema(json).await,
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
    use clap::Parser;

    #[test]
    fn database_commands_no_longer_accept_application_selectors() {
        assert!(
            crate::Cli::try_parse_from(["distime", "database", "migrate", "--apply", "--yes"])
                .is_ok()
        );
        assert!(
            crate::Cli::try_parse_from([
                "distime", "database", "migrate", "economy", "--apply", "--yes"
            ])
            .is_err()
        );
        assert!(crate::Cli::try_parse_from(["distime", "database", "schema"]).is_ok());
        assert!(crate::Cli::try_parse_from(["distime", "database", "schema", "economy"]).is_err());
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
                "distime", "database", "migrate", "--apply", "--yes", "--json"
            ])
            .is_ok()
        );
    }
}
