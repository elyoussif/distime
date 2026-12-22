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

async fn installed(db: &Connection) -> Result<String, String> {
    let mut r = db
        .query("SELECT version FROM distime_meta:std")
        .await
        .map_err(|e| e.to_string())?;
    let v: Vec<serde_json::Value> = r.take(0).map_err(|e| e.to_string())?;
    Ok(v.first()
        .and_then(|r| r["version"].as_str())
        .unwrap_or("")
        .to_owned())
}

/// Idempotent. Release builds skip when the installed version matches the
/// binary; debug builds always re-apply so std edits take effect immediately.
pub async fn bootstrap(db: &Connection) -> Result<(), String> {
    if !cfg!(debug_assertions) && installed(db).await? == VERSION {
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
