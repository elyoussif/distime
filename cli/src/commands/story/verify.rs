use std::path::{Component, Path};

use diagnostics::{Error, Result};
use manifest::project;
use serde_json::Value;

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

fn normalized_schema_kind(kind: &str) -> String {
    kind.chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn schema_kind_matches(actual: &str, expected: &str) -> bool {
    let actual = normalized_schema_kind(actual);
    let expected = normalized_schema_kind(expected);
    if actual == expected {
        return true;
    }

    // SurrealDB's schema introspection expands OPTION<T> into its canonical
    // union representation (NONE | T). Treat those forms as equivalent.
    let Some(inner) = expected
        .strip_prefix("option<")
        .and_then(|kind| kind.strip_suffix('>'))
    else {
        return false;
    };
    actual == format!("none|{inner}") || actual == format!("{inner}|none")
}

fn require_schema_field_kind(
    table_name: &str,
    table: &database::schema::Table,
    field_name: &str,
    expected_kind: &str,
) -> Result<()> {
    let field = table
        .fields
        .iter()
        .find(|field| field.name == field_name)
        .ok_or_else(|| {
            Error::project(
                format!("table '{table_name}' is missing required field '{field_name}'"),
                format!("define '{field_name}' on '{table_name}' as TYPE {expected_kind}"),
            )
        })?;
    if !field
        .kind
        .as_deref()
        .is_some_and(|actual| schema_kind_matches(actual, expected_kind))
    {
        return Err(Error::project(
            format!(
                "field '{field_name}' on table '{table_name}' has type '{}' instead of '{expected_kind}'",
                field.kind.as_deref().unwrap_or("<unknown>")
            ),
            format!("define '{field_name}' on '{table_name}' as TYPE {expected_kind}"),
        ));
    }
    Ok(())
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
/// Verify that the Incident Ledger is a strict reference index over existing
/// observer records. It must not become another raw-event or member archive.
async fn verify_incident_ledger_schema(root: &Path, objective: &Objective) -> Result<()> {
    let migration = required_config_string(objective, "migration")?;
    let case_table = required_config_string(objective, "case_table")?;
    let evidence_table = required_config_string(objective, "evidence_table")?;
    let case_index = required_config_string(objective, "case_index")?;
    let evidence_index = required_config_string(objective, "evidence_index")?;

    let relative = Path::new(migration);
    if relative.as_os_str().is_empty()
        || relative
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("surql")
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(Error::project(
            format!(
                "objective '{}' has an invalid Incident Ledger migration path '{migration}'",
                objective.id
            ),
            "set config.migration to a relative .surql file inside migrations/",
        ));
    }
    if !root.join("migrations").join(relative).is_file() {
        return Err(Error::project(
            format!("the Incident Ledger migration 'migrations/{migration}' does not exist"),
            format!("create migrations/{migration} before verifying the Incident Ledger"),
        ));
    }

    for (label, value) in [
        ("case table", case_table),
        ("evidence table", evidence_table),
        ("case index", case_index),
        ("evidence index", evidence_index),
    ] {
        if !valid_sql_identifier(value) {
            return Err(Error::project(
                format!(
                    "objective '{}' has an invalid {label} identifier '{value}'",
                    objective.id
                ),
                "use a plain SurrealQL identifier containing ASCII letters, digits, and underscores",
            ));
        }
    }

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated Incident Ledger verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install Incident Ledger verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during Incident Ledger verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;

    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!("could not inspect Incident Ledger schema: {error}"))
    })?;
    let cases = schema.table(case_table).ok_or_else(|| {
        Error::project(
            format!("the migration did not create case table '{case_table}'"),
            format!("define '{case_table}' as a SCHEMAFULL case table in migrations/{migration}"),
        )
    })?;
    let evidence = schema.table(evidence_table).ok_or_else(|| Error::project(
        format!("the migration did not create evidence table '{evidence_table}'"),
        format!("define '{evidence_table}' as a SCHEMAFULL source-reference table in migrations/{migration}"),
    ))?;

    for field in [
        "case_id",
        "guild_id",
        "title",
        "status",
        "created_at",
        "updated_at",
    ] {
        if !cases.fields.iter().any(|candidate| candidate.name == field) {
            return Err(Error::project(
                format!("Incident Ledger case table '{case_table}' is missing field '{field}'"),
                "store a stable case ID, human-readable title, status, and creation/update timestamps",
            ));
        }
    }
    for field in [
        "case_id",
        "source_kind",
        "source_record_id",
        "relationship",
        "confidence",
        "note",
        "source_observed_at",
        "linked_at",
    ] {
        if !evidence
            .fields
            .iter()
            .any(|candidate| candidate.name == field)
        {
            return Err(Error::project(
                format!(
                    "Incident Ledger evidence table '{evidence_table}' is missing field '{field}'"
                ),
                "store a source reference, its relationship/confidence, a note, source time, and link time",
            ));
        }
    }
    for (table_name, table, field_name, expected_kind) in [
        (case_table, cases, "case_id", "string"),
        (case_table, cases, "guild_id", "distime_snowflake"),
        (case_table, cases, "title", "string"),
        (case_table, cases, "status", "string"),
        (case_table, cases, "created_at", "datetime"),
        (case_table, cases, "updated_at", "datetime"),
        (evidence_table, evidence, "case_id", "string"),
        (evidence_table, evidence, "source_kind", "string"),
        (evidence_table, evidence, "source_record_id", "string"),
        (evidence_table, evidence, "relationship", "string"),
        (evidence_table, evidence, "confidence", "string"),
        (evidence_table, evidence, "note", "string"),
        (evidence_table, evidence, "source_observed_at", "datetime"),
        (evidence_table, evidence, "linked_at", "datetime"),
    ] {
        require_schema_field_kind(table_name, table, field_name, expected_kind)?;
    }
    if !cases.indexes.iter().any(|name| name == case_index) {
        return Err(Error::project(
            format!(
                "Incident Ledger case table '{case_table}' is missing unique index '{case_index}'"
            ),
            format!("define {case_index} as a UNIQUE index on case_id"),
        ));
    }
    if !evidence.indexes.iter().any(|name| name == evidence_index) {
        return Err(Error::project(
            format!(
                "Incident Ledger evidence table '{evidence_table}' is missing unique index '{evidence_index}'"
            ),
            format!(
                "define {evidence_index} as a UNIQUE index on case_id, source_kind, and source_record_id"
            ),
        ));
    }

    const FORBIDDEN_FIELDS: &[&str] = &[
        "payload",
        "raw_payload",
        "raw_event",
        "member",
        "user",
        "user_id",
        "username",
        "code",
        "url",
        "invite_url",
        "message_content",
        "matched_content",
    ];
    for (table_name, table) in [(case_table, cases), (evidence_table, evidence)] {
        if let Some(field) = table
            .fields
            .iter()
            .find(|field| FORBIDDEN_FIELDS.contains(&field.name.as_str()))
        {
            return Err(Error::project(
                format!(
                    "Incident Ledger table '{table_name}' stores forbidden source or identity field '{}'",
                    field.name
                ),
                "store source table/record references only; never copy raw payloads, member identity, message content, or redeemable invitation data",
            ));
        }
    }

    let valid_case = format!(
        "CREATE {case_table} SET case_id = 'incident-verifier-case', guild_id = '10000000000000001', title = 'Bellharbor timeline', status = 'open'"
    );
    db.query(&valid_case)
        .await
        .map_err(|error| Error::internal(format!("could not seed Incident Ledger case: {error}")))?
        .check()
        .map_err(|error| {
            Error::project(
                format!("Incident Ledger rejected a valid open case: {error}"),
                "use a string case_id/title/status and datetime defaults",
            )
        })?;

    let mut case_response = db.query(format!(
        "SELECT created_at, updated_at FROM {case_table} WHERE case_id = 'incident-verifier-case'"
    )).await.map_err(|error| {
        Error::internal(format!("could not read Incident Ledger case defaults: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not inspect Incident Ledger case defaults: {error}"))
    })?;
    let case_rows: Vec<serde_json::Value> = case_response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode Incident Ledger case defaults: {error}"
        ))
    })?;
    if case_rows.len() != 1
        || case_rows[0]
            .get("created_at")
            .is_none_or(serde_json::Value::is_null)
        || case_rows[0]
            .get("updated_at")
            .is_none_or(serde_json::Value::is_null)
    {
        return Err(Error::project(
            "Incident Ledger case timestamps do not receive defaults",
            "define created_at and updated_at as datetime fields with DEFAULT time::now()",
        ));
    }

    let duplicate_case = format!(
        "CREATE {case_table} SET case_id = 'incident-verifier-case', guild_id = '10000000000000001', title = 'Duplicate case', status = 'open', created_at = time::now(), updated_at = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_case, "unused").await? {
        return Err(Error::project(
            format!("Incident Ledger case table '{case_table}' allows duplicate case IDs"),
            format!("make {case_index} a UNIQUE index on case_id"),
        ));
    }

    let invalid_status = format!(
        "CREATE {case_table} SET case_id = 'incident-verifier-invalid-status', guild_id = '10000000000000001', title = 'Invalid status', status = 'guilty', created_at = time::now(), updated_at = time::now()"
    );
    if !insert_is_rejected(&db, &invalid_status, "unused").await? {
        return Err(Error::project(
            "Incident Ledger accepts a case status outside open/review/closed",
            "constrain status to open, review, or closed; a case status is not a verdict about a person",
        ));
    }

    let valid_evidence = format!(
        "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'audit', source_record_id = 'audit-entry-1', relationship = 'context', confidence = 'unassessed', note = 'The source is included for chronology.', source_observed_at = time::now()"
    );
    db.query(&valid_evidence).await
        .map_err(|error| Error::internal(format!("could not seed Incident Ledger evidence: {error}")))?
        .check()
        .map_err(|error| Error::project(
            format!("Incident Ledger rejected a valid source reference: {error}"),
            "keep the source kind, record identity, relationship, confidence, note, and timestamps as separate fields",
        ))?;

    let mut evidence_response = db.query(format!(
        "SELECT linked_at FROM {evidence_table} WHERE case_id = 'incident-verifier-case' AND source_kind = 'audit' AND source_record_id = 'audit-entry-1'"
    )).await.map_err(|error| {
        Error::internal(format!("could not read Incident Ledger evidence defaults: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not inspect Incident Ledger evidence defaults: {error}"))
    })?;
    let evidence_rows: Vec<serde_json::Value> = evidence_response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode Incident Ledger evidence defaults: {error}"
        ))
    })?;
    if evidence_rows.len() != 1
        || evidence_rows[0]
            .get("linked_at")
            .is_none_or(serde_json::Value::is_null)
    {
        return Err(Error::project(
            "Incident Ledger evidence links do not receive a linked_at timestamp",
            "define linked_at as datetime with DEFAULT time::now()",
        ));
    }

    let duplicate_evidence = format!(
        "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'audit', source_record_id = 'audit-entry-1', relationship = 'corroborates', confidence = 'medium', note = 'A second link to the same source.', source_observed_at = time::now(), linked_at = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_evidence, "unused").await? {
        return Err(Error::project(
            format!(
                "Incident Ledger evidence table '{evidence_table}' allows the same source to be linked twice to one case"
            ),
            format!(
                "make {evidence_index} a UNIQUE index across case_id, source_kind, and source_record_id"
            ),
        ));
    }

    let second_case = format!(
        "CREATE {case_table} SET case_id = 'incident-verifier-second-case', guild_id = '10000000000000001', title = 'Second investigation', status = 'open'"
    );
    db.query(&second_case).await
        .map_err(|error| Error::internal(format!("could not create a second Incident Ledger case: {error}")))?
        .check()
        .map_err(|error| Error::project(
            format!("Incident Ledger rejected a second valid case: {error}"),
            "allow separate cases to investigate the same source without duplicating it within a case",
        ))?;
    let shared_source = format!(
        "CREATE {evidence_table} SET case_id = 'incident-verifier-second-case', source_kind = 'audit', source_record_id = 'audit-entry-1', relationship = 'context', confidence = 'unassessed', note = 'The same source supports another investigation.', source_observed_at = time::now()"
    );
    db.query(&shared_source).await
        .map_err(|error| Error::internal(format!("could not link a source into a second case: {error}")))?
        .check()
        .map_err(|error| Error::project(
            format!("Incident Ledger incorrectly forbids a source from being referenced by a second case: {error}"),
            "make the source-reference index unique on case_id, source_kind, and source_record_id—not on source identity alone",
        ))?;

    let invalid_timestamp = format!(
        "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'invite', source_record_id = 'bad-timestamp', relationship = 'hypothesis', confidence = 'low', note = 'invalid timestamp', source_observed_at = 'not-a-timestamp'"
    );
    if !insert_is_rejected(&db, &invalid_timestamp, "unused").await? {
        return Err(Error::project(
            "Incident Ledger accepts a non-datetime source observation time",
            "store source_observed_at as a datetime copied from the observer's received_at timestamp",
        ));
    }

    for (label, query) in [
        (
            "source kind",
            format!(
                "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'members', source_record_id = 'record-2', relationship = 'context', confidence = 'low', note = 'invalid source kind', source_observed_at = time::now(), linked_at = time::now()"
            ),
        ),
        (
            "relationship",
            format!(
                "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'audit', source_record_id = 'record-3', relationship = 'proves-guilt', confidence = 'high', note = 'invalid relationship', source_observed_at = time::now(), linked_at = time::now()"
            ),
        ),
        (
            "confidence",
            format!(
                "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'invite', source_record_id = 'record-4', relationship = 'hypothesis', confidence = 'certain', note = 'invalid confidence', source_observed_at = time::now(), linked_at = time::now()"
            ),
        ),
    ] {
        if !insert_is_rejected(&db, &query, "unused").await? {
            return Err(Error::project(
                format!("Incident Ledger accepts an invalid {label} label"),
                "constrain source_kind, relationship, and confidence to the values described in the story objective",
            ));
        }
    }

    for (table_name, query) in [
        (
            case_table,
            format!(
                "CREATE {case_table} SET case_id = 'strict-case-probe', title = 'Strict', status = 'open', created_at = time::now(), updated_at = time::now(), unexpected_story_field = true"
            ),
        ),
        (
            evidence_table,
            format!(
                "CREATE {evidence_table} SET case_id = 'incident-verifier-case', source_kind = 'automod', source_record_id = 'strict-probe', relationship = 'hypothesis', confidence = 'low', note = 'Strict', source_observed_at = time::now(), linked_at = time::now(), unexpected_story_field = true"
            ),
        ),
    ] {
        if !insert_is_rejected(&db, &query, "unused").await? {
            return Err(Error::project(
                format!("Incident Ledger table '{table_name}' accepts undeclared fields"),
                "define both Incident Ledger tables as SCHEMAFULL",
            ));
        }
    }
    Ok(())
}

async fn invoke_incident_api(
    db: &database::Connection,
    api_template: &str,
    values: serde_json::Value,
    guild_id: Option<&str>,
) -> Result<kernel::outcome::Outcome> {
    let path = database::apis::materialize_api_path(api_template, &values).map_err(|error| {
        Error::project(
            format!("could not materialize Incident Ledger route '{api_template}': {error}"),
            "make each command option match its typed API route segment",
        )
    })?;
    let interaction = serde_json::json!({
        "type": 2,
        "data": { "name": "incident", "options": [] },
        "id": "10000000000000001",
        "guild_id": guild_id,
        "channel_id": "10000000000000002",
        "member": {
            "user": { "id": "10000000000000003" },
            "roles": [],
            "permissions": "32"
        }
    });
    let context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        "app",
        &path,
        &interaction,
    );
    let tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Incident Ledger API verification: {error}"
        ))
    })?;
    let reply = match database::apis::invoke(
        &tx,
        &path,
        serde_json::json!({ "interaction": interaction }),
        context,
    )
    .await
    {
        Ok(reply) => reply,
        Err(error) => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                format!("Incident Ledger API '{path}' failed during verification: {error}"),
                "check the case handler, guild scoping, and source-table lookup",
            ));
        }
    };
    let outcome = kernel::outcome::decode(reply).map_err(|error| {
        Error::internal(format!(
            "Incident Ledger API returned an invalid Distime response: {error}"
        ))
    })?;
    match outcome.verdict {
        kernel::outcome::Verdict::Commit => {
            tx.commit().await.map_err(|error| {
                Error::internal(format!(
                    "could not commit Incident Ledger API '{path}': {error}"
                ))
            })?;
        }
        kernel::outcome::Verdict::Rollback => {
            tx.cancel().await.map_err(|error| {
                Error::internal(format!(
                    "could not roll back Incident Ledger API '{path}': {error}"
                ))
            })?;
        }
    }
    Ok(outcome)
}

fn incident_ledger_reply_is_ephemeral(outcome: &kernel::outcome::Outcome) -> bool {
    matches!(
        &outcome.response,
        kernel::outcome::Response::Reply(payload)
            if payload.get("ephemeral").and_then(Value::as_bool) == Some(true)
    )
}

async fn verify_incident_ledger_view(
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let name = required_config_string(objective, "name")?;
    let view = application
        .routes
        .views
        .values()
        .find(|view| view.name == name)
        .ok_or_else(|| {
            Error::project(
                format!("the Incident Ledger view '{name}' is not registered"),
                "create views/incident_ledger.surql as a typed container view",
            )
        })?;
    if view.is_modal {
        return Err(Error::project(
            "the Incident Ledger timeline must be a message view, not a modal",
            "declare incident_ledger as a container view",
        ));
    }
    let rows = vec![
        serde_json::json!({
            "case_title": "Bellharbor evening review",
            "case_status": "review",
            "source_kind": "case overview",
            "source_record_id": "case-identifier-sentinel",
            "relationship": "investigation",
            "confidence": "unassessed",
            "note": "Original observer records remain authoritative.",
            "source_observed_at": "2026-12-30T08:00:00Z",
            "linked_at": "2026-12-30T08:00:00Z",
            "code_fingerprint": "fingerprint-secret-sentinel",
            "user_id": "member-id-secret-sentinel",
            "payload": { "raw_payload_secret": true }
        }),
        serde_json::json!({
            "case_title": "Bellharbor evening review",
            "case_status": "review",
            "source_kind": "audit",
            "source_record_id": "audit-entry-001",
            "relationship": "corroborates",
            "confidence": "medium",
            "note": "The setting change fixes the timeline.",
            "source_observed_at": "2026-12-30T08:10:00Z",
            "linked_at": "2026-12-30T08:20:00Z",
            "code_fingerprint": "fingerprint-secret-sentinel",
            "user_id": "member-id-secret-sentinel",
            "payload": { "private": true }
        }),
    ];
    let (rendered, _) =
        runtime::render::render_message(&application.name, view, &rows, &application.api_routes)
            .await
            .map_err(|error| {
                Error::project(
                    format!(
                        "the Incident Ledger view could not render its case references: {error}"
                    ),
                    "render case title/status and source references using the supplied rows",
                )
            })?;
    let rendered = serde_json::to_string(&rendered).map_err(|error| {
        Error::internal(format!(
            "could not inspect rendered Incident Ledger view: {error}"
        ))
    })?;
    for private in [
        "fingerprint-secret-sentinel",
        "member-id-secret-sentinel",
        "raw_payload_secret",
    ] {
        if rendered.contains(private) {
            return Err(Error::project(
                "the Incident Ledger view exposes an observer payload or member identity",
                "render only case metadata and curated source references; do not interpolate raw source fields",
            ));
        }
    }
    for required in [
        "Bellharbor evening review",
        "review",
        "audit",
        "audit-entry-001",
        "corroborates",
        "medium",
        "The setting change fixes the timeline.",
        "2026-12-30T08:10:00Z",
    ] {
        if !rendered.contains(required) {
            let preview = rendered.chars().take(1_200).collect::<String>();
            return Err(Error::project(
                format!(
                    "the Incident Ledger view does not display '{required}'; rendered payload: {preview}"
                ),
                "render the case heading and provenance-backed source-link fields",
            ));
        }
    }
    Ok(())
}

/// Execute the actual /incident subcommands against the source observer tables.
/// The case file may reference those records, but may neither rewrite nor copy
/// their payloads. Every route is guild-scoped and uses Discord-native access.
async fn verify_incident_ledger_command(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let command_name = required_config_string(objective, "command_name")?;
    let view_name = required_config_string(objective, "view")?;
    let case_table = required_config_string(objective, "case_table")?;
    let evidence_table = required_config_string(objective, "evidence_table")?;
    for (label, identifier) in [
        ("case table", case_table),
        ("evidence table", evidence_table),
    ] {
        if !valid_sql_identifier(identifier) {
            return Err(Error::project(
                format!("Incident Ledger has an invalid {label} identifier '{identifier}'"),
                "use a plain SurrealQL identifier for each Incident Ledger table",
            ));
        }
    }
    let command_payload = application.commands.iter().find(|payload| {
        payload.get("name").and_then(Value::as_str) == Some(command_name)
    }).ok_or_else(|| Error::project(
        format!("the Incident Ledger command '{command_name}' is not registered"),
        "create commands/incident.surql with the open, link, review, and status subcommands",
    ))?;
    if command_payload
        .get("default_member_permissions")
        .and_then(Value::as_str)
        != Some("32")
    {
        return Err(Error::project(
            "the Incident Ledger command is not restricted by Discord's Manage Server permission",
            "set default_member_permissions to \"32\" (Manage Server); command privacy is not authorization",
        ));
    }

    let route_specs = [
        ("incident/open", "ino"),
        ("incident/link", "inl"),
        ("incident/review", "inr"),
        ("incident/status", "ins"),
    ];
    let mut route_apis = std::collections::HashMap::new();
    for (route_name, expected_id) in route_specs {
        let route = application
            .api_routes
            .commands
            .get(route_name)
            .ok_or_else(|| {
                Error::project(
                    format!("Incident Ledger subcommand '{route_name}' is not executable"),
                    "define all four typed API routes next to the incident command declaration",
                )
            })?;
        if route.id != expected_id {
            return Err(Error::project(
                format!(
                    "Incident Ledger subcommand '{route_name}' uses ID '{}', expected '{expected_id}'",
                    route.id
                ),
                "keep the four execution IDs stable so the story and feature remain compatible",
            ));
        }
        if !matches!(
            route.middleware.defer,
            Some(manifest::types::Defer::Ephemeral)
        ) {
            return Err(Error::project(
                format!("Incident Ledger subcommand '{route_name}' does not defer ephemerally"),
                "apply fn::distime::build::middleware({ defer: 'ephemeral' }) to every executable subcommand",
            ));
        }
        route_apis.insert(
            route_name,
            route.api.clone().ok_or_else(|| {
                Error::project(
                    format!("Incident Ledger subcommand '{route_name}' has no API handler"),
                    "define the matching typed DEFINE API in commands/incident.surql",
                )
            })?,
        );
    }

    let view = application
        .routes
        .views
        .values()
        .find(|view| view.name == view_name)
        .ok_or_else(|| {
            Error::project(
                format!("the Incident Ledger view '{view_name}' is not registered"),
                "create views/incident_ledger.surql as a typed container view",
            )
        })?;
    if view.is_modal {
        return Err(Error::project(
            "the Incident Ledger timeline must be a message view, not a modal",
            "declare incident_ledger as a container view",
        ));
    }

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated Incident Ledger workflow verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install Incident Ledger verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root).await.map_err(|error| {
        Error::migration(
            format!("project migrations failed during Incident Ledger workflow verification: {error}"),
            "fix the project migrations and rerun distime story verify",
        )
    })?;
    database::apis::apply_feature_sources(&db, &application.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!("Incident Ledger feature sources failed to install: {error}"),
                "check the incident command APIs and the incident_ledger view declaration",
            )
        })?;

    const GUILD: &str = "10000000000000001";
    const OTHER_GUILD: &str = "10000000000000004";
    let seed = format!(
        "CREATE type::record('guild_audit_entry', 'audit-seed') SET discord_id = '10000000000000011', guild_id = '{GUILD}', action_type = 1, payload = {{}}, source_event = 'guild_audit_log_entry_create', received_at = time::now() - 20m; \
         CREATE type::record('automod_execution', 'automod-seed') SET delivery_id = 'automod-seed', guild_id = '{GUILD}', user_id = '10000000000000012', rule_id = '10000000000000013', rule_trigger_type = 1, action_type = 1, source_event = 'auto_moderation_action_execution', received_at = time::now() - 15m; \
         CREATE type::record('invite_observation', 'invite-seed') SET delivery_id = 'invite-seed', guild_id = '{GUILD}', channel_id = '10000000000000014', code_fingerprint = 'private-fingerprint-sentinel', source_event = 'invite_create', received_at = time::now() - 10m; \
         CREATE type::record('invite_observation', 'foreign-invite-seed') SET delivery_id = 'foreign-invite-seed', guild_id = '{OTHER_GUILD}', channel_id = '10000000000000014', code_fingerprint = 'foreign-private-fingerprint', source_event = 'invite_create', received_at = time::now() - 5m"
    );
    db.query(&seed)
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not seed observer sources for Incident Ledger: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not seed observer sources for Incident Ledger: {error}"
            ))
        })?;

    let open_api = &route_apis["incident/open"];
    let no_guild_open = invoke_incident_api(
        &db,
        open_api,
        serde_json::json!({ "title": "Must not open outside a server" }),
        None,
    )
    .await?;
    if no_guild_open.verdict != kernel::outcome::Verdict::Rollback
        || !matches!(
            no_guild_open.response,
            kernel::outcome::Response::Deny { .. }
        )
    {
        return Err(Error::project(
            "the Incident Ledger permits case creation without a Discord guild context",
            "reject missing/null $request.context.guild_id before creating a case",
        ));
    }

    let opened = invoke_incident_api(
        &db,
        open_api,
        serde_json::json!({ "title": "Bellharbor evening review" }),
        Some(GUILD),
    )
    .await?;
    if !incident_ledger_reply_is_ephemeral(&opened)
        || opened.verdict != kernel::outcome::Verdict::Commit
    {
        return Err(Error::project(
            "the Incident Ledger open command did not create a case and return a private acknowledgement",
            "create a guild-scoped watch_incident record and acknowledge it with fn::distime::reply",
        ));
    }
    let mut case_response = db
        .query(format!(
            "SELECT * FROM {case_table} WHERE guild_id = '{GUILD}' ORDER BY created_at DESC LIMIT 1"
        ))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not read the new Incident Ledger case: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not read the new Incident Ledger case: {error}"
            ))
        })?;
    let cases: Vec<Value> = case_response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode the new Incident Ledger case: {error}"
        ))
    })?;
    let case = cases.first().ok_or_else(|| {
        Error::project(
            "the Incident Ledger did not persist a case for the current guild",
            "store case_id, guild_id, title, and status before acknowledging the new case",
        )
    })?;
    let case_id = case
        .get("case_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            Error::project(
                "the Incident Ledger did not persist the case identity",
                "store a non-empty case_id alongside the guild, title, and status",
            )
        })?
        .to_owned();
    if case.get("title").and_then(Value::as_str) != Some("Bellharbor evening review") {
        return Err(Error::project(
            format!(
                "the Incident Ledger stored an unexpected case title: '{}'",
                case.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("<missing>")
            ),
            "decode typed string route parameters before storing the user-authored case title",
        ));
    }

    let link_api = &route_apis["incident/link"];
    for (kind, source_id, relationship, confidence, note) in [
        (
            "audit",
            "10000000000000011",
            "context",
            "unassessed",
            "The audit entry fixes the administrative timeline.",
        ),
        (
            "automod",
            "automod-seed",
            "corroborates",
            "medium",
            "The AutoMod execution occurred during the same watch.",
        ),
        (
            "invite",
            "invite-seed",
            "hypothesis",
            "low",
            "The invite deletion may be relevant, but does not identify who used it.",
        ),
    ] {
        let linked = invoke_incident_api(
            &db,
            link_api,
            serde_json::json!({
                "case_id": case_id.clone(),
                "source_kind": kind,
                "source_record_id": source_id,
                "relationship": relationship,
                "confidence": confidence,
                "note": note
            }),
            Some(GUILD),
        )
        .await?;
        if linked.verdict != kernel::outcome::Verdict::Commit
            || !incident_ledger_reply_is_ephemeral(&linked)
        {
            return Err(Error::project(
                format!("Incident Ledger could not attach the existing {kind} observer record"),
                "look up the source in its owning observer table, check its guild_id, and store only its source reference and received_at",
            ));
        }
    }

    let duplicate = invoke_incident_api(
        &db,
        link_api,
        serde_json::json!({
            "case_id": case_id.clone(),
            "source_kind": "audit",
            "source_record_id": "10000000000000011",
            "relationship": "contradicts",
            "confidence": "high",
            "note": "A second link must not overwrite the original assessment."
        }),
        Some(GUILD),
    )
    .await?;
    if duplicate.verdict != kernel::outcome::Verdict::Commit
        || !incident_ledger_reply_is_ephemeral(&duplicate)
    {
        return Err(Error::project(
            "a duplicate Incident Ledger source link is not handled safely",
            "detect an existing case/source link and leave its first relationship, confidence, and note unchanged",
        ));
    }

    let foreign = invoke_incident_api(
        &db,
        link_api,
        serde_json::json!({
            "case_id": case_id.clone(),
            "source_kind": "invite",
            "source_record_id": "foreign-invite-seed",
            "relationship": "hypothesis",
            "confidence": "low",
            "note": "This cross-server record must not be attached."
        }),
        Some(GUILD),
    )
    .await?;
    if foreign.verdict != kernel::outcome::Verdict::Rollback
        || !matches!(foreign.response, kernel::outcome::Response::Deny { .. })
    {
        return Err(Error::project(
            "the Incident Ledger accepts a source record from another guild",
            "verify source.guild_id equals $request.context.guild_id before linking evidence",
        ));
    }

    let other_guild_case = invoke_incident_api(
        &db,
        open_api,
        serde_json::json!({ "title": "Other server case" }),
        Some(OTHER_GUILD),
    )
    .await?;
    if other_guild_case.verdict != kernel::outcome::Verdict::Commit {
        return Err(Error::internal(
            "could not create cross-guild Incident Ledger test case",
        ));
    }
    let foreign_case = invoke_incident_api(
        &db,
        &route_apis["incident/review"],
        serde_json::json!({ "case_id": case_id.clone() }),
        Some(OTHER_GUILD),
    )
    .await?;
    if foreign_case.verdict != kernel::outcome::Verdict::Rollback
        || !matches!(
            foreign_case.response,
            kernel::outcome::Response::Deny { .. }
        )
    {
        return Err(Error::project(
            "the Incident Ledger allows another guild to review a case",
            "scope every case lookup by both case_id and $request.context.guild_id",
        ));
    }

    let review = invoke_incident_api(
        &db,
        &route_apis["incident/review"],
        serde_json::json!({ "case_id": case_id.clone() }),
        Some(GUILD),
    )
    .await?;
    let rows = match review.response {
        kernel::outcome::Response::Render {
            view: returned,
            rows,
            ..
        } if returned == view_name => rows,
        _ => {
            return Err(Error::project(
                "the Incident Ledger review command does not render the requested case timeline",
                "return fn::distime::render('incident_ledger', $rows) after looking up the case in the current guild",
            ));
        }
    };
    if review.verdict != kernel::outcome::Verdict::Commit {
        return Err(Error::project(
            "the Incident Ledger review query does not complete as a read-only report",
            "return the rendered case timeline without mutating the original observer records",
        ));
    }
    let rows = rows.as_array().ok_or_else(|| {
        Error::project(
            "the Incident Ledger review response does not contain a row array",
            "render the case summary and source references as one array",
        )
    })?;
    if rows.len() != 4 {
        return Err(Error::project(
            format!(
                "the Incident Ledger timeline returned {} rows; expected one case header and three source references",
                rows.len()
            ),
            "include one case summary row followed by all attached evidence rows",
        ));
    }
    if rows[0].get("case_title").and_then(Value::as_str) != Some("Bellharbor evening review")
        || rows[0].get("case_status").and_then(Value::as_str) != Some("open")
        || rows
            .iter()
            .filter(|row| row.get("source_kind").is_some())
            .count()
            != 4
    {
        return Err(Error::project(
            "the Incident Ledger timeline is missing its case header or linked evidence",
            "render the case title/status and the original source-kind/source-record references",
        ));
    }
    let expected_links = [
        (
            "audit",
            "10000000000000011",
            "context",
            "unassessed",
            "The audit entry fixes the administrative timeline.",
        ),
        (
            "automod",
            "automod-seed",
            "corroborates",
            "medium",
            "The AutoMod execution occurred during the same watch.",
        ),
        (
            "invite",
            "invite-seed",
            "hypothesis",
            "low",
            "The invite deletion may be relevant, but does not identify who used it.",
        ),
    ];
    for (kind, source_id, relation, confidence, note) in expected_links {
        if !rows.iter().any(|row| {
            row.get("source_kind").and_then(Value::as_str) == Some(kind)
                && row.get("source_record_id").and_then(Value::as_str) == Some(source_id)
                && row.get("relationship").and_then(Value::as_str) == Some(relation)
                && row.get("confidence").and_then(Value::as_str) == Some(confidence)
                && row.get("note").and_then(Value::as_str) == Some(note)
                && row
                    .get("source_observed_at")
                    .is_some_and(|value| !value.is_null())
                && row.get("linked_at").is_some_and(|value| !value.is_null())
        }) {
            return Err(Error::project(
                format!(
                    "the Incident Ledger timeline lost the {kind} source reference or its human assessment"
                ),
                "keep source kind, source record ID, relationship, and confidence as separate values",
            ));
        }
    }

    let (rendered, _) = runtime::render::render_message(
        &application.name,
        view,
        rows,
        &application.api_routes,
    ).await.map_err(|error| Error::project(
        format!("the Incident Ledger case could not render: {error}"),
        "render the case header and source-reference timeline using the actual component renderer",
    ))?;
    let rendered = serde_json::to_string(&rendered).map_err(|error| {
        Error::internal(format!(
            "could not inspect rendered Incident Ledger timeline: {error}"
        ))
    })?;
    for private in [
        "fingerprint-secret-sentinel",
        "foreign-fingerprint-secret-sentinel",
        "member-id-secret-sentinel",
    ] {
        if rendered.contains(private) {
            return Err(Error::project(
                "the Incident Ledger rendered a copied invite fingerprint or member identity",
                "render source references and human notes only; never surface observer payload fields",
            ));
        }
    }
    for required in [
        "Bellharbor evening review",
        "audit",
        "automod",
        "invite",
        "corroborates",
        "hypothesis",
    ] {
        if !rendered.contains(required) {
            return Err(Error::project(
                format!("the Incident Ledger view does not display '{required}'"),
                "render the case title, source labels, relationships, and confidence from the rows",
            ));
        }
    }

    let invalid_status = invoke_incident_api(
        &db,
        &route_apis["incident/status"],
        serde_json::json!({ "case_id": case_id.clone(), "status": "guilty" }),
        Some(GUILD),
    )
    .await?;
    if invalid_status.verdict != kernel::outcome::Verdict::Rollback
        || !matches!(
            invalid_status.response,
            kernel::outcome::Response::Deny { .. }
        )
    {
        return Err(Error::project(
            "the Incident Ledger accepts a case status outside open/review/closed",
            "validate the status in the handler as well as the database schema",
        ));
    }

    let status = invoke_incident_api(
        &db,
        &route_apis["incident/status"],
        serde_json::json!({ "case_id": case_id.clone(), "status": "review" }),
        Some(GUILD),
    )
    .await?;
    if status.verdict != kernel::outcome::Verdict::Commit
        || !incident_ledger_reply_is_ephemeral(&status)
    {
        return Err(Error::project(
            "the Incident Ledger cannot move a case into review",
            "update only the case status and updated_at timestamp, scoped to the current guild",
        ));
    }
    let mut status_response = db.query(format!(
        "SELECT VALUE status FROM {case_table} WHERE case_id = $case_id AND guild_id = '{GUILD}'"
    )).bind(("case_id", case_id.clone())).await.map_err(|error| {
        Error::internal(format!("could not read Incident Ledger case status: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not inspect Incident Ledger case status: {error}"))
    })?;
    let statuses: Vec<Value> = status_response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode Incident Ledger case status: {error}"
        ))
    })?;
    if statuses.first().and_then(Value::as_str) != Some("review") {
        return Err(Error::project(
            "the Incident Ledger status command did not persist the requested review state",
            "write open, review, or closed to the case status and update updated_at",
        ));
    }

    let before_count: i64 =
        {
            let mut result = db.query(format!(
            "SELECT count() AS total FROM {evidence_table} WHERE case_id = $case_id GROUP ALL"
        )).bind(("case_id", case_id.clone())).await.map_err(|error| {
            Error::internal(format!("could not count Incident Ledger evidence: {error}"))
        })?.check().map_err(|error| {
            Error::internal(format!("could not inspect Incident Ledger evidence count: {error}"))
        })?;
            let values: Vec<Value> = result.take(0).map_err(|error| {
                Error::internal(format!(
                    "could not decode Incident Ledger evidence count: {error}"
                ))
            })?;
            values
                .first()
                .and_then(|value| value.get("total"))
                .and_then(Value::as_i64)
                .unwrap_or_default()
        };
    if before_count != 3 {
        return Err(Error::project(
            format!("the Incident Ledger contains {before_count} source links; expected three"),
            "preserve exactly one link per case/source pair, including when a command is retried",
        ));
    }

    let mut invite_source = db.query(
        "SELECT VALUE code_fingerprint FROM invite_observation WHERE delivery_id = 'invite-seed'"
    ).await.map_err(|error| {
        Error::internal(format!("could not re-read original Invitation Watch source: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not inspect original Invitation Watch source: {error}"))
    })?;
    let invite_fingerprints: Vec<Value> = invite_source.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode original Invitation Watch source: {error}"
        ))
    })?;
    if invite_fingerprints.first().and_then(Value::as_str) != Some("private-fingerprint-sentinel") {
        return Err(Error::project(
            "the Incident Ledger changed the original Invitation Watch source record",
            "the case workflow must read observer evidence but never rewrite the source table",
        ));
    }

    let mut automod_source = db
        .query("SELECT VALUE user_id FROM automod_execution WHERE delivery_id = 'automod-seed'")
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not re-read original AutoMod source: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not inspect original AutoMod source: {error}"
            ))
        })?;
    let automod_users: Vec<Value> = automod_source.take(0).map_err(|error| {
        Error::internal(format!("could not decode original AutoMod source: {error}"))
    })?;
    if automod_users.first().and_then(Value::as_str) != Some("10000000000000012") {
        return Err(Error::project(
            "the Incident Ledger changed the original AutoMod observer record",
            "keep original observer rows authoritative and attach source references only",
        ));
    }
    Ok(())
}

async fn verify_watchtower_operational_view(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let migration = required_config_string(objective, "migration")?;
    let table_name = required_config_string(objective, "table")?;
    let job_name = required_config_string(objective, "job")?;
    let job_id = required_config_string(objective, "job_id")?;
    let command_name = required_config_string(objective, "command")?;
    let command_id = required_config_string(objective, "command_id")?;
    let view_name = required_config_string(objective, "view")?;

    let relative = Path::new(migration);
    if relative.as_os_str().is_empty()
        || relative
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("surql")
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(Error::project(
            format!(
                "objective '{}' has an invalid Watchtower migration path '{migration}'",
                objective.id
            ),
            "set config.migration to a relative .surql file inside migrations/",
        ));
    }
    if !root.join("migrations").join(relative).is_file() {
        return Err(Error::project(
            format!("the Watchtower migration 'migrations/{migration}' does not exist"),
            format!("create migrations/{migration} before verifying the Watchtower"),
        ));
    }
    if !valid_sql_identifier(table_name) {
        return Err(Error::project(
            format!("the Watchtower table identifier '{table_name}' is invalid"),
            "use a plain SurrealQL table identifier",
        ));
    }

    let command_payload = application
        .commands
        .iter()
        .find(|payload| payload.get("name").and_then(Value::as_str) == Some(command_name))
        .ok_or_else(|| {
            Error::project(
                format!("the Watchtower command '{command_name}' is not registered"),
                "create commands/watchtower.surql with a typed command declaration",
            )
        })?;
    if command_payload
        .get("default_member_permissions")
        .and_then(Value::as_str)
        != Some("32")
    {
        return Err(Error::project(
            "the Watchtower command is not restricted by Discord's Manage Server permission",
            "set default_member_permissions to \"32\"; private delivery is not authorization",
        ));
    }

    let command = application
        .api_routes
        .commands
        .get(command_name)
        .ok_or_else(|| {
            Error::project(
                format!("Watchtower command '{command_name}' is not executable"),
                "define API POST /wtr and a matching command declaration",
            )
        })?;
    if command.id != command_id
        || !matches!(
            command.middleware.defer,
            Some(manifest::types::Defer::Ephemeral)
        )
    {
        return Err(Error::project(
            "the Watchtower command has the wrong execution ID or does not defer ephemerally",
            "use ID wtr and fn::distime::build::middleware({ defer: 'ephemeral' })",
        ));
    }
    let command_api = command.api.as_deref().ok_or_else(|| {
        Error::project(
            "the Watchtower command has no API handler",
            "define API OVERWRITE '/wtr' FOR post PERMISSIONS NONE",
        )
    })?;

    let job = application
        .api_routes
        .jobs
        .values()
        .find(|route| route.name == job_name)
        .ok_or_else(|| {
            Error::project(
                format!("the Watchtower snapshot job '{job_name}' is not registered"),
                "create jobs/watchtower_snapshot.surql with a typed five-minute job declaration",
            )
        })?;
    if job.api != format!("/{job_id}") || job.cron.is_none() {
        return Err(Error::project(
            "the Watchtower snapshot job is missing its stable ID or recurring cron schedule",
            "use ID wts and a five-minute cron schedule",
        ));
    }
    let job_api = job.api.as_str();

    let view = application
        .routes
        .views
        .values()
        .find(|view| view.name == view_name)
        .ok_or_else(|| {
            Error::project(
                format!("the Watchtower view '{view_name}' is not registered"),
                "create views/watchtower.surql as a typed container view",
            )
        })?;
    if view.is_modal {
        return Err(Error::project(
            "the Watchtower report must be a message view, not a modal",
            "declare watchtower as a container view",
        ));
    }

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated Watchtower verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install Watchtower verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during Watchtower verification: {error}"),
                "fix the Watchtower migration and rerun distime story verify",
            )
        })?;
    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect Watchtower snapshot schema: {error}"
        ))
    })?;
    let table = schema.table(table_name).ok_or_else(|| {
        Error::project(
            format!("Watchtower migration did not create table '{table_name}'"),
            format!("define '{table_name}' in migrations/{migration}"),
        )
    })?;
    for (field, kind) in [
        ("sample_id", "string"),
        ("guild_id", "distime_snowflake"),
        ("sampled_at", "datetime"),
        ("inbox_pending", "int"),
        ("inbox_running", "int"),
        ("inbox_retrying", "int"),
        ("inbox_dead", "int"),
        ("inbox_last_received_at", "option<datetime>"),
        ("outbox_pending", "int"),
        ("outbox_running", "int"),
        ("outbox_retrying", "int"),
        ("outbox_dead", "int"),
        ("outbox_last_delivered_at", "option<datetime>"),
        ("scheduled_pending", "int"),
        ("scheduled_retrying", "int"),
        ("scheduled_dead", "int"),
        ("scheduled_last_completed_at", "option<datetime>"),
    ] {
        require_schema_field_kind(table_name, table, field, kind)?;
    }
    if !table
        .indexes
        .iter()
        .any(|index| index == "watchtower_sample_id")
    {
        return Err(Error::project(
            "Watchtower sample table is missing its unique sample ID index",
            "define watchtower_sample_id as a UNIQUE index on sample_id",
        ));
    }
    for forbidden in [
        "payload",
        "event_payload",
        "effect_payload",
        "last_error",
        "error",
        "member",
        "user_id",
        "username",
        "code",
        "code_fingerprint",
        "invite_url",
    ] {
        if table.fields.iter().any(|field| field.name == forbidden) {
            return Err(Error::project(
                format!("Watchtower snapshot table stores forbidden field '{forbidden}'"),
                "store aggregate counts and timestamps only; never persist queue payloads, errors, member identities, or invitation secrets",
            ));
        }
    }

    database::apis::apply_feature_sources(&db, &application.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!("Watchtower feature sources failed to install: {error}"),
                "check the snapshot job, report command, and Watchtower view",
            )
        })?;

    const GUILD: &str = "10000000000000001";
    const OTHER_GUILD: &str = "10000000000000004";
    let seed = r#"CREATE type::record('distime_event_deliveries', 'watchtower-event-pending')
        SET system = $system, event = 'invite_create', payload = { secret: 'raw-event-private-sentinel' },
            session_id = 'watchtower-session', sequence = 1, state = 'pending', created_at = time::now() - 4m;
CREATE type::record('distime_event_deliveries', 'watchtower-event-running')
        SET system = $system, event = 'invite_delete', payload = {}, session_id = 'watchtower-session',
            sequence = 2, state = 'running', created_at = time::now() - 3m;
CREATE type::record('distime_event_deliveries', 'watchtower-event-retrying')
        SET system = $system, event = 'guild_member_add', payload = {}, session_id = 'watchtower-session',
            sequence = 3, state = 'retry_wait', attempts = 2, created_at = time::now() - 2m;
CREATE type::record('distime_event_deliveries', 'watchtower-event-dead')
        SET system = $system, event = 'guild_audit_log_entry_create', payload = {},
            session_id = 'watchtower-session', sequence = 4, state = 'dead', attempts = 12,
            last_error = 'private-error-string-sentinel', created_at = time::now() - 1m;
CREATE type::record('distime_event_deliveries', 'watchtower-event-done')
        SET system = $system, event = 'auto_moderation_action_execution', payload = {},
            session_id = 'watchtower-session', sequence = 5, state = 'done', attempts = 1,
            completed_at = time::now(), created_at = time::now() - 30s;

CREATE type::record('distime_outbox', 'watchtower-outbox-pending')
        SET kind = 'discord.message.create', key = 'watchtower-outbox-pending',
            payload = { content: 'outbox-payload-private-sentinel' }, state = 'pending';
CREATE type::record('distime_outbox', 'watchtower-outbox-running')
        SET kind = 'discord.message.create', key = 'watchtower-outbox-running',
            payload = {}, state = 'running', attempts = 1;
CREATE type::record('distime_outbox', 'watchtower-outbox-retrying')
        SET kind = 'discord.message.create', key = 'watchtower-outbox-retrying',
            payload = {}, state = 'retry_wait', attempts = 2;
CREATE type::record('distime_outbox', 'watchtower-outbox-dead')
        SET kind = 'discord.message.create', key = 'watchtower-outbox-dead',
            payload = {}, state = 'dead', attempts = 12,
            last_error = 'private-outbox-error-sentinel';
CREATE type::record('distime_outbox', 'watchtower-outbox-done')
        SET kind = 'discord.message.create', key = 'watchtower-outbox-done',
            payload = {}, state = 'done', attempts = 1, delivered_at = time::now();

CREATE type::record('distime_scheduled', 'watchtower-scheduled-pending')
        SET system = $system, job = 'daily_report', at = time::now() + 1h, params = {},
            state = 'pending', attempts = 0;
CREATE type::record('distime_scheduled', 'watchtower-scheduled-retrying')
        SET system = $system, job = 'daily_report', at = time::now() + 1h, params = {},
            state = 'pending', attempts = 3, last_error = 'private-scheduled-error-sentinel';
CREATE type::record('distime_scheduled', 'watchtower-scheduled-dead')
        SET system = $system, job = 'daily_report', at = time::now() + 1h, params = {},
            state = 'dead', attempts = 12, last_error = 'private-scheduled-error-sentinel';
CREATE type::record('distime_scheduled', 'watchtower-scheduled-done')
        SET system = $system, job = 'daily_report', at = time::now() - 1h, params = {},
            state = 'done', attempts = 1, completed_at = time::now() - 30m;

"#;
    db.query(seed)
        .bind(("system", application.name.clone()))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not seed durable Watchtower work states: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not seed durable Watchtower work states: {error}"
            ))
        })?;

    // The report must tell the operator that no measurement is not the same as zero.
    let interaction = serde_json::json!({
        "type": 2,
        "data": { "name": command_name, "options": [] },
        "id": "10000000000000001",
        "guild_id": GUILD,
        "channel_id": "10000000000000002",
        "member": {
            "user": { "id": "10000000000000003" },
            "roles": [],
            "permissions": "32"
        }
    });
    let context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        command_api,
        &interaction,
    );
    let tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Watchtower pre-sample verification: {error}"
        ))
    })?;
    let reply = database::apis::invoke(
        &tx,
        command_api,
        serde_json::json!({ "interaction": interaction }),
        context,
    )
    .await
    .map_err(|error| {
        Error::project(
            format!("Watchtower command failed before its first snapshot: {error}"),
            "return an explicit 'Not sampled yet' report rather than displaying zero measurements",
        )
    })?;
    let outcome = kernel::outcome::decode(reply).map_err(|error| {
        Error::internal(format!(
            "Watchtower command returned an invalid response: {error}"
        ))
    })?;
    let no_sample_rows = match outcome.response {
        kernel::outcome::Response::Render {
            view: name, rows, ..
        } if name == view_name => rows,
        _ => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                "Watchtower does not provide a clear response before the first successful sample",
                "render one 'Not sampled yet' row and state that counts are unknown, not zero",
            ));
        }
    };
    tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish Watchtower pre-sample verification: {error}"
        ))
    })?;
    if outcome.verdict != kernel::outcome::Verdict::Commit
        || !no_sample_rows.as_array().is_some_and(|rows| {
            rows.len() == 1
                && rows[0].get("snapshot_status").and_then(Value::as_str) == Some("Not sampled yet")
                && rows[0]
                    .get("summary")
                    .and_then(Value::as_str)
                    .is_some_and(|summary| summary.contains("unknown, not zero"))
        })
    {
        let preview = serde_json::to_string(&no_sample_rows).unwrap_or_default();
        return Err(Error::project(
            format!(
                "Watchtower does not distinguish an unmeasured queue from a measured zero (verdict: {:?}, rows: {preview})",
                outcome.verdict
            ),
            "show 'Not sampled yet' before displaying any queue counts",
        ));
    }

    // Seed an expired current-guild sample only after proving the report is
    // initially honest about having no sample. The snapshot job must prune it.
    db.query(
        "CREATE type::record('watchtower_sample', 'watchtower-old-sample') SET sample_id = 'watchtower-old-sample', guild_id = '10000000000000001', sampled_at = time::now() - 10d"
    )
    .await
    .map_err(|error| {
        Error::internal(format!("could not seed expired Watchtower sample: {error}"))
    })?
    .check()
    .map_err(|error| {
        Error::internal(format!("could not seed expired Watchtower sample: {error}"))
    })?;

    let job_context = runtime::context::job(
        serde_json::json!({ "kind": "job", "job": job_name }),
        &job.system,
        job_api,
        GUILD,
    );
    let job_tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Watchtower snapshot verification: {error}"
        ))
    })?;
    let job_reply = database::apis::invoke(&job_tx, job_api, serde_json::json!({}), job_context)
        .await
        .map_err(|error| {
            Error::project(
                format!("Watchtower snapshot job failed: {error}"),
                "count durable inbox, outbox, and one-shot states and persist one aggregate sample",
            )
        })?;
    let job_outcome = kernel::outcome::decode(job_reply).map_err(|error| {
        Error::internal(format!(
            "Watchtower snapshot job returned an invalid response: {error}"
        ))
    })?;
    if job_outcome.verdict != kernel::outcome::Verdict::Commit
        || !matches!(job_outcome.response, kernel::outcome::Response::None)
    {
        let _ = job_tx.cancel().await;
        return Err(Error::project(
            "Watchtower snapshot job does not complete as a committing no-response job",
            "write one sample and return fn::distime::none()",
        ));
    }
    job_tx
        .commit()
        .await
        .map_err(|error| Error::internal(format!("could not commit Watchtower sample: {error}")))?;

    let mut retained_response = db.query(format!(
        "SELECT VALUE sample_id FROM {table_name} WHERE sample_id = 'watchtower-old-sample' LIMIT 1"
    )).await.map_err(|error| {
        Error::internal(format!("could not inspect Watchtower sample retention: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not query Watchtower sample retention: {error}"))
    })?;
    let retained: Vec<Value> = retained_response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode Watchtower sample retention: {error}"
        ))
    })?;
    if !retained.is_empty() {
        return Err(Error::project(
            "Watchtower retains samples older than seven days",
            "prune this table's own historical samples older than seven days inside the snapshot transaction",
        ));
    }

    let mut sample_response = db
        .query(format!(
            "SELECT * FROM {table_name} WHERE guild_id = '{GUILD}' ORDER BY sampled_at DESC LIMIT 1"
        ))
        .await
        .map_err(|error| {
            Error::internal(format!("could not read the Watchtower snapshot: {error}"))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not inspect the Watchtower snapshot: {error}"
            ))
        })?;
    let samples: Vec<Value> = sample_response.take(0).map_err(|error| {
        Error::internal(format!("could not decode the Watchtower snapshot: {error}"))
    })?;
    let Some(sample) = samples.first() else {
        return Err(Error::project(
            "Watchtower snapshot job did not persist a sample",
            "create a watchtower_sample record with the current guild and aggregate queue counts",
        ));
    };
    for (field, expected) in [
        ("inbox_pending", 1_i64),
        ("inbox_running", 1),
        ("inbox_retrying", 1),
        ("inbox_dead", 1),
        ("outbox_pending", 1),
        ("outbox_running", 1),
        ("outbox_retrying", 1),
        ("outbox_dead", 1),
        ("scheduled_pending", 1),
        ("scheduled_retrying", 1),
        ("scheduled_dead", 1),
    ] {
        if sample.get(field).and_then(Value::as_i64) != Some(expected) {
            return Err(Error::project(
                format!(
                    "Watchtower snapshot field '{field}' does not equal the seeded state count"
                ),
                "count pending, running, retrying, and dead records in their own durable work table",
            ));
        }
    }
    if sample
        .get("inbox_last_received_at")
        .is_none_or(Value::is_null)
        || sample
            .get("outbox_last_delivered_at")
            .is_none_or(Value::is_null)
        || sample
            .get("scheduled_last_completed_at")
            .is_none_or(Value::is_null)
    {
        return Err(Error::project(
            "Watchtower snapshot is missing one of the latest successful/observed timestamps",
            "store the latest inbox receipt, outbox delivery, and completed one-shot timestamps when they exist",
        ));
    }

    db.query(format!(
        "CREATE type::record('{table_name}', 'watchtower-foreign-guild-sample') SET sample_id = 'watchtower-foreign-guild-sample', guild_id = '{OTHER_GUILD}', sampled_at = time::now(), inbox_pending = 99"
    )).await.map_err(|error| {
        Error::internal(format!("could not seed a foreign-guild Watchtower sample: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not seed a foreign-guild Watchtower sample: {error}"))
    })?;

    let second_interaction = serde_json::json!({
        "type": 2,
        "data": { "name": command_name, "options": [] },
        "id": "10000000000000004",
        "guild_id": GUILD,
        "channel_id": "10000000000000002",
        "member": {
            "user": { "id": "10000000000000003" },
            "roles": [],
            "permissions": "32"
        }
    });
    let second_context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        command_api,
        &second_interaction,
    );
    let second_tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Watchtower report verification: {error}"
        ))
    })?;
    let second_reply = database::apis::invoke(
        &second_tx,
        command_api,
        serde_json::json!({ "interaction": second_interaction }),
        second_context,
    )
    .await
    .map_err(|error| {
        Error::project(
            format!("Watchtower command failed after a successful sample: {error}"),
            "render the most recent snapshot for the current guild",
        )
    })?;
    let second_outcome = kernel::outcome::decode(second_reply).map_err(|error| {
        Error::internal(format!(
            "Watchtower report returned an invalid response: {error}"
        ))
    })?;
    let rows = match second_outcome.response {
        kernel::outcome::Response::Render {
            view: name, rows, ..
        } if name == view_name => rows,
        _ => {
            let _ = second_tx.cancel().await;
            return Err(Error::project(
                "Watchtower command does not render the most recent operational summary",
                "return fn::distime::render('watchtower', $rows) from the private command API",
            ));
        }
    };
    second_tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish Watchtower report verification: {error}"
        ))
    })?;
    if second_outcome.verdict != kernel::outcome::Verdict::Commit {
        return Err(Error::project(
            "Watchtower report does not commit its read-only summary",
            "return the sampled report without mutating the queue or scheduler tables",
        ));
    }
    let rows = rows.as_array().ok_or_else(|| {
        Error::project(
            "Watchtower report did not return an array of sections",
            "render the event inbox, outbox, one-shot schedule, and coverage-gap sections",
        )
    })?;
    if rows.len() != 4 || rows[0].get("snapshot_status").and_then(Value::as_str) != Some("Recent") {
        return Err(Error::project(
            "Watchtower report has the wrong sections or does not identify a recent snapshot",
            "render four operational sections and mark a sample younger than fifteen minutes as Recent",
        ));
    }
    let report_json = serde_json::to_string(rows).unwrap_or_default();
    if report_json.contains("Pending 99") {
        return Err(Error::project(
            "Watchtower returned a snapshot belonging to a different guild",
            "always select the latest sample with guild_id = $request.context.guild_id",
        ));
    }
    for required in [
        "Event inbox",
        "Transactional outbox",
        "Durable one-shot schedules",
        "Known coverage gaps",
        "Pending 1",
        "Running 1",
        "Retrying 1",
        "Dead 1",
        "Recurring scheduler runtime state",
        "live Gateway connectivity",
        "Discord intents and guild permissions",
        "application-wide",
    ] {
        let report = serde_json::to_string(rows).unwrap_or_default();
        if !report.contains(required) {
            return Err(Error::project(
                format!("Watchtower report does not contain expected status '{required}'"),
                "render the live sample counts and explain the limits of the observable runtime state",
            ));
        }
    }

    db.query(format!(
        "UPDATE {table_name} SET sampled_at = time::now() - 20m WHERE guild_id = '{GUILD}'"
    ))
    .await
    .map_err(|error| {
        Error::internal(format!(
            "could not age Watchtower sample for stale-state test: {error}"
        ))
    })?
    .check()
    .map_err(|error| {
        Error::internal(format!(
            "could not update Watchtower sample freshness: {error}"
        ))
    })?;
    let stale_context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        command_api,
        &second_interaction,
    );
    let stale_tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Watchtower stale-report test: {error}"
        ))
    })?;
    let stale_reply = database::apis::invoke(
        &stale_tx,
        command_api,
        serde_json::json!({ "interaction": second_interaction.clone() }),
        stale_context,
    )
    .await
    .map_err(|error| {
        Error::project(
            format!("Watchtower could not read its aged sample: {error}"),
            "mark snapshots older than fifteen minutes as Stale",
        )
    })?;
    let stale_outcome = kernel::outcome::decode(stale_reply).map_err(|error| {
        Error::internal(format!(
            "Watchtower stale report returned an invalid response: {error}"
        ))
    })?;
    let stale_rows = match stale_outcome.response {
        kernel::outcome::Response::Render {
            view: name, rows, ..
        } if name == view_name => rows,
        _ => {
            let _ = stale_tx.cancel().await;
            return Err(Error::project(
                "Watchtower does not render an aged snapshot",
                "return the last sample with a Stale freshness label when older than fifteen minutes",
            ));
        }
    };
    stale_tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish Watchtower stale-report test: {error}"
        ))
    })?;
    if stale_outcome.verdict != kernel::outcome::Verdict::Commit
        || stale_rows
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("snapshot_status"))
            .and_then(Value::as_str)
            != Some("Stale")
    {
        return Err(Error::project(
            "Watchtower does not label a sample older than fifteen minutes as stale",
            "compare sampled_at to time::now() - 15m and show the Stale status",
        ));
    }

    let (rendered, _) = runtime::render::render_message(
        &application.name,
        view,
        rows,
        &application.api_routes,
    ).await.map_err(|error| Error::project(
        format!("Watchtower report could not be rendered: {error}"),
        "render the snapshot header and four operational sections with the real component renderer",
    ))?;
    let rendered = serde_json::to_string(&rendered).map_err(|error| {
        Error::internal(format!(
            "could not inspect rendered Watchtower output: {error}"
        ))
    })?;
    for private in [
        "raw-event-private-sentinel",
        "outbox-payload-private-sentinel",
        "private-error-string-sentinel",
        "private-outbox-error-sentinel",
        "private-scheduled-error-sentinel",
        "last_error",
    ] {
        if rendered.contains(private) {
            return Err(Error::project(
                "Watchtower renders an internal payload or error detail",
                "show aggregate states and timestamps only; do not expose payload or last_error fields",
            ));
        }
    }
    Ok(())
}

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
/// Verify privacy-safe invite lifecycle observations and aggregate member joins.
/// Synthetic events exercise the project handler and never establish live Discord
/// permissions or claim which invitation caused a particular join.
async fn verify_invitation_observer_contract(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let create_event = required_config_string(objective, "create_event")?;
    let delete_event = required_config_string(objective, "delete_event")?;
    let join_event = required_config_string(objective, "join_event")?;
    let migration = required_config_string(objective, "migration")?;
    let invite_table = required_config_string(objective, "invite_table")?;
    let join_table = required_config_string(objective, "join_table")?;
    let delivery = required_config_string(objective, "delivery_field")?;
    let guild = required_config_string(objective, "guild_field")?;
    let channel = required_config_string(objective, "channel_field")?;
    let fingerprint = required_config_string(objective, "fingerprint_field")?;
    let source = required_config_string(objective, "source_field")?;
    let created = required_config_string(objective, "created_field")?;
    let expires = required_config_string(objective, "expires_field")?;
    let max_age = required_config_string(objective, "max_age_field")?;
    let max_uses = required_config_string(objective, "max_uses_field")?;
    let temporary = required_config_string(objective, "temporary_field")?;
    let received = required_config_string(objective, "received_field")?;
    let joined = required_config_string(objective, "joined_field")?;
    let invite_index = required_config_string(objective, "invite_unique_index")?;
    let join_index = required_config_string(objective, "join_unique_index")?;

    let relative = Path::new(migration);
    if relative.as_os_str().is_empty()
        || relative
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("surql")
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(Error::project(
            format!(
                "objective '{}' has an invalid Invitation Watch migration path '{migration}'",
                objective.id
            ),
            "set config.migration to a relative .surql file inside migrations/",
        ));
    }
    if !root.join("migrations").join(relative).is_file() {
        return Err(Error::project(
            format!("the Invitation Watch migration 'migrations/{migration}' does not exist"),
            format!("create migrations/{migration} before verifying Invitation Watch"),
        ));
    }

    for (label, value) in [
        ("invite table", invite_table),
        ("join table", join_table),
        ("delivery field", delivery),
        ("guild field", guild),
        ("channel field", channel),
        ("fingerprint field", fingerprint),
        ("source field", source),
        ("created field", created),
        ("expiry field", expires),
        ("maximum-age field", max_age),
        ("maximum-uses field", max_uses),
        ("temporary field", temporary),
        ("received field", received),
        ("joined field", joined),
        ("invite unique index", invite_index),
        ("join unique index", join_index),
    ] {
        if !valid_sql_identifier(value) {
            return Err(Error::project(
                format!(
                    "objective '{}' has an invalid {label} identifier '{value}'",
                    objective.id
                ),
                "use plain SurrealQL identifiers containing ASCII letters, digits, and underscores",
            ));
        }
    }

    let create_route = application
        .api_routes
        .events
        .iter()
        .find(|route| route.name == create_event)
        .ok_or_else(|| {
            Error::project(
                format!("the Gateway event route '{create_event}' is not registered"),
                format!("create events/{create_event}.surql with a typed event declaration"),
            )
        })?;
    let delete_route = application
        .api_routes
        .events
        .iter()
        .find(|route| route.name == delete_event)
        .ok_or_else(|| {
            Error::project(
                format!("the Gateway event route '{delete_event}' is not registered"),
                format!("create events/{delete_event}.surql with a typed event declaration"),
            )
        })?;
    let join_route = application
        .api_routes
        .events
        .iter()
        .find(|route| route.name == join_event)
        .ok_or_else(|| {
            Error::project(
                format!("the Gateway event route '{join_event}' is not registered"),
                format!("create events/{join_event}.surql with a typed event declaration"),
            )
        })?;

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start isolated Invitation Watch verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install Invitation Watch verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("project migrations failed during Invitation Watch verification: {error}"),
                "fix the migration error and rerun distime story verify",
            )
        })?;
    database::apis::apply_feature_sources(&db, &application.feature_sources).await.map_err(|error| {
        Error::api_source(
            format!("project feature installation failed during Invitation Watch verification: {error}"),
            "fix the Invitation Watch event features and rerun distime story verify",
        )
    })?;

    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect the Invitation Watch schema: {error}"
        ))
    })?;
    let invite = schema.table(invite_table).ok_or_else(|| {
        Error::project(
            format!("the migration did not create invite table '{invite_table}'"),
            format!("define '{invite_table}' in migrations/{migration}"),
        )
    })?;
    let joins = schema.table(join_table).ok_or_else(|| {
        Error::project(
            format!("the migration did not create join table '{join_table}'"),
            format!("define '{join_table}' in migrations/{migration}"),
        )
    })?;

    for field in [
        delivery,
        guild,
        channel,
        fingerprint,
        source,
        created,
        expires,
        max_age,
        max_uses,
        temporary,
        received,
    ] {
        if !invite
            .fields
            .iter()
            .any(|candidate| candidate.name == field)
        {
            return Err(Error::project(
                format!("invite observation table '{invite_table}' is missing field '{field}'"),
                "preserve receipt, guild/channel, keyed fingerprint, source, lifecycle metadata, and received time",
            ));
        }
    }
    for field in [delivery, guild, source, joined, received] {
        if !joins.fields.iter().any(|candidate| candidate.name == field) {
            return Err(Error::project(
                format!("aggregate join table '{join_table}' is missing field '{field}'"),
                "preserve receipt, guild, source event, optional joined time, and received time",
            ));
        }
    }
    if !invite.indexes.iter().any(|name| name == invite_index) {
        return Err(Error::project(
            format!("invite table '{invite_table}' is missing unique index '{invite_index}'"),
            format!("define {invite_index} as a UNIQUE index on {delivery}"),
        ));
    }
    if !joins.indexes.iter().any(|name| name == join_index) {
        return Err(Error::project(
            format!("join table '{join_table}' is missing unique index '{join_index}'"),
            format!("define {join_index} as a UNIQUE index on {delivery}"),
        ));
    }
    for field in ["code", "url", "payload", "inviter_id", "inviter"] {
        if invite
            .fields
            .iter()
            .any(|candidate| candidate.name == field)
        {
            return Err(Error::project(
                format!("invite table '{invite_table}' stores forbidden field '{field}'"),
                "never persist a redeemable invite code/URL, inviter identity, or raw event payload",
            ));
        }
    }
    for field in ["user_id", "member", "user", "username", "payload"] {
        if joins.fields.iter().any(|candidate| candidate.name == field) {
            return Err(Error::project(
                format!("aggregate join table '{join_table}' stores member data field '{field}'"),
                "count joins without retaining member identity or the raw Gateway payload",
            ));
        }
    }

    let guild_id = "10000000000000001";
    let channel_id = "10000000000000002";
    let code_fingerprint = "hmac-sha256-v1:0123456789abcdef";
    let create_id = "invite-create-receipt";
    let create_payload = serde_json::json!({
        "guild_id": guild_id, "channel_id": channel_id, "code_fingerprint": code_fingerprint,
        "created_at": "2026-12-01T10:00:00Z", "expires_at": "2026-12-01T11:00:00Z",
        "max_age": 3600, "max_uses": 25, "temporary": false
    });
    invoke_observer_event(
        &db,
        create_route,
        create_event,
        create_payload.clone(),
        Some(create_id),
    )
    .await?;
    let mut create_replay = create_payload.clone();
    create_replay[fingerprint] = serde_json::json!("hmac-sha256-v1:replayed");
    create_replay[max_uses] = serde_json::json!(99);
    invoke_observer_event(
        &db,
        create_route,
        create_event,
        create_replay,
        Some(create_id),
    )
    .await?;

    let delete_id = "invite-delete-receipt";
    let delete_payload = serde_json::json!({
        "guild_id": guild_id, "channel_id": channel_id, "code_fingerprint": code_fingerprint
    });
    invoke_observer_event(
        &db,
        delete_route,
        delete_event,
        delete_payload.clone(),
        Some(delete_id),
    )
    .await?;
    let mut delete_replay = delete_payload;
    delete_replay[fingerprint] = serde_json::json!("hmac-sha256-v1:replayed");
    invoke_observer_event(
        &db,
        delete_route,
        delete_event,
        delete_replay,
        Some(delete_id),
    )
    .await?;

    let join_id = "aggregate-join-receipt";
    let join_payload = serde_json::json!({
        "guild_id": guild_id, "joined_at": "2026-12-01T10:15:00Z",
        "user": { "id": "10000000000000003", "username": "must-not-be-stored" }
    });
    invoke_observer_event(
        &db,
        join_route,
        join_event,
        join_payload.clone(),
        Some(join_id),
    )
    .await?;
    let mut join_replay = join_payload;
    join_replay["joined_at"] = serde_json::json!("2026-12-01T10:16:00Z");
    join_replay["user"]["id"] = serde_json::json!("10000000000000004");
    invoke_observer_event(&db, join_route, join_event, join_replay, Some(join_id)).await?;

    let invite_query =
        format!("SELECT * FROM {invite_table} WHERE {delivery} = $delivery_id LIMIT 2");
    for (receipt, expected_source) in [(create_id, create_event), (delete_id, delete_event)] {
        let mut response = db
            .query(&invite_query)
            .bind(("delivery_id", receipt.to_owned()))
            .await
            .map_err(|error| Error::internal(format!("could not query invite evidence: {error}")))?
            .check()
            .map_err(|error| Error::internal(format!("could not read invite evidence: {error}")))?;
        let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
            Error::internal(format!("could not decode invite evidence: {error}"))
        })?;
        if rows.len() != 1 {
            return Err(Error::project(
                format!(
                    "Invitation Watch persisted {} rows for invite receipt '{receipt}'",
                    rows.len()
                ),
                "use $request.context.delivery_id as the stable record identity and INSERT IGNORE on replay",
            ));
        }
        let row = &rows[0];
        let provenance_ok = row.get(delivery).and_then(serde_json::Value::as_str) == Some(receipt)
            && row.get(guild).and_then(serde_json::Value::as_str) == Some(guild_id)
            && row.get(channel).and_then(serde_json::Value::as_str) == Some(channel_id)
            && row.get(source).and_then(serde_json::Value::as_str) == Some(expected_source)
            && row.get(received).is_some_and(|value| !value.is_null());
        if !provenance_ok
            || row.get(fingerprint).and_then(serde_json::Value::as_str) != Some(code_fingerprint)
        {
            return Err(Error::project(
                format!(
                    "invite observation '{receipt}' did not preserve its source and fingerprint"
                ),
                "store the runtime-provided code_fingerprint with guild/channel, receipt, source, and received time",
            ));
        }
        if receipt == create_id
            && (row.get(max_uses).and_then(serde_json::Value::as_i64) != Some(25)
                || row.get(max_age).and_then(serde_json::Value::as_i64) != Some(3600)
                || row.get(temporary).and_then(serde_json::Value::as_bool) != Some(false)
                || !row.get(created).is_some_and(|value| !value.is_null())
                || !row.get(expires).is_some_and(|value| !value.is_null()))
        {
            return Err(Error::project(
                "invite-create observation did not preserve lifecycle metadata",
                "store created_at, expires_at, max_age, max_uses, and temporary on invite creation",
            ));
        }
    }

    let join_query = format!("SELECT * FROM {join_table} WHERE {delivery} = $delivery_id LIMIT 2");
    let mut response = db
        .query(&join_query)
        .bind(("delivery_id", join_id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!("could not query aggregate join evidence: {error}"))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!("could not read aggregate join evidence: {error}"))
        })?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        Error::internal(format!("could not decode aggregate join evidence: {error}"))
    })?;
    if rows.len() != 1 {
        return Err(Error::project(
            format!(
                "Invitation Watch persisted {} rows for one member-join receipt",
                rows.len()
            ),
            "use $request.context.delivery_id as the stable record identity and INSERT IGNORE on replay",
        ));
    }
    let row = &rows[0];
    if row.get(delivery).and_then(serde_json::Value::as_str) != Some(join_id)
        || row.get(guild).and_then(serde_json::Value::as_str) != Some(guild_id)
        || row.get(source).and_then(serde_json::Value::as_str) != Some(join_event)
        || !row.get(received).is_some_and(|value| !value.is_null())
        || !row.get(joined).is_some_and(|value| !value.is_null())
    {
        return Err(Error::project(
            "member-join observation is missing its receipt, guild, source, or timestamp",
            "store aggregate join timing only; do not persist the member object or user ID",
        ));
    }

    let duplicate_invite = format!(
        "CREATE {invite_table} SET {delivery} = $id, {guild} = '10000000000000009', {channel} = '10000000000000010', {fingerprint} = '{code_fingerprint}', {source} = '{create_event}', {received} = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_invite, create_id).await? {
        return Err(Error::project(
            format!("invite table '{invite_table}' allows duplicate delivery receipts"),
            format!("make {invite_index} a UNIQUE index on {delivery}"),
        ));
    }
    let duplicate_join = format!(
        "CREATE {join_table} SET {delivery} = $id, {guild} = '10000000000000009', {source} = '{join_event}', {received} = time::now()"
    );
    if !insert_is_rejected(&db, &duplicate_join, join_id).await? {
        return Err(Error::project(
            format!("join table '{join_table}' allows duplicate delivery receipts"),
            format!("make {join_index} a UNIQUE index on {delivery}"),
        ));
    }

    let strict_invite = format!(
        "CREATE {invite_table} SET {delivery} = 'strict-invite-probe', {guild} = '{guild_id}', {channel} = '{channel_id}', {source} = '{create_event}', {received} = time::now(), unexpected_story_field = true"
    );
    if !insert_is_rejected(&db, &strict_invite, "unused").await? {
        return Err(Error::project(
            format!("invite table '{invite_table}' accepts undeclared fields"),
            "define the invite observation table as SCHEMAFULL",
        ));
    }
    let strict_join = format!(
        "CREATE {join_table} SET {delivery} = 'strict-join-probe', {guild} = '{guild_id}', {source} = '{join_event}', {received} = time::now(), unexpected_story_field = true"
    );
    if !insert_is_rejected(&db, &strict_join, "unused").await? {
        return Err(Error::project(
            format!("join table '{join_table}' accepts undeclared fields"),
            "define the aggregate join table as SCHEMAFULL",
        ));
    }
    Ok(())
}

/// Render the view through the same component renderer used by live commands.
/// Synthetic rows deliberately contain private sentinels so accidental
/// interpolation of internal data is caught before the objective is awarded.
async fn verify_invitation_snapshot_job(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let migration = required_config_string(objective, "migration")?;
    let snapshot_table = required_config_string(objective, "snapshot_table")?;
    let entry_table = required_config_string(objective, "entry_table")?;
    let job_name = required_config_string(objective, "job")?;
    let capability_name = required_config_string(objective, "capability")?;
    for (label, value) in [
        ("snapshot table", snapshot_table),
        ("entry table", entry_table),
    ] {
        if !valid_sql_identifier(value) {
            return Err(Error::project(
                format!("Invitation Watch has an invalid {label} identifier '{value}'"),
                "use a plain SurrealQL identifier",
            ));
        }
    }
    if capability_name != "discord.guild_invites.read" {
        return Err(Error::project(
            "Invitation Watch requests an unknown invite snapshot capability",
            "use only the explicit discord.guild_invites.read job capability",
        ));
    }
    let relative = Path::new(migration);
    if relative.as_os_str().is_empty()
        || relative
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("surql")
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        || !root.join("migrations").join(relative).is_file()
    {
        return Err(Error::project(
            format!("Invitation Watch snapshot migration '{migration}' is missing or unsafe"),
            "create a relative .surql migration inside migrations/",
        ));
    }

    let job = application.api_routes.jobs.get(job_name).ok_or_else(|| {
        Error::project(
            format!("Invitation Watch snapshot job '{job_name}' is not registered"),
            "create jobs/invitation_watch_snapshot.surql with the explicit invite-read capability",
        )
    })?;
    if !job
        .capabilities
        .contains(&manifest::types::JobCapability::DiscordGuildInvitesRead)
        || job.capabilities.len() != 1
    {
        return Err(Error::project(
            "Invitation Watch snapshot job does not declare exactly the supported guild-invite read capability",
            "declare capabilities: ['discord.guild_invites.read']; do not add generic HTTP capabilities",
        ));
    }
    let schedule = job.cron.as_ref().ok_or_else(|| {
        Error::project(
            "Invitation Watch snapshot job must run periodically",
            "use a 15-minute cron schedule so point-in-time invite metadata is refreshed regularly",
        )
    })?;
    let mut upcoming = schedule.upcoming(chrono::Utc);
    let first = upcoming.next().ok_or_else(|| {
        Error::project(
            "Invitation Watch snapshot schedule never fires",
            "use cron: '*/15 * * * *'",
        )
    })?;
    let second = upcoming.next().ok_or_else(|| {
        Error::project(
            "Invitation Watch snapshot schedule has no next occurrence",
            "use cron: '*/15 * * * *'",
        )
    })?;
    if (second - first).num_seconds() != 900 {
        return Err(Error::project(
            "Invitation Watch snapshot job is not scheduled every fifteen minutes",
            "use cron: '*/15 * * * *'",
        ));
    }

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start the Invitation Watch snapshot verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install the snapshot verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root)
        .await
        .map_err(|error| {
            Error::migration(
                format!("Invitation Watch snapshot migrations failed: {error}"),
                "fix the snapshot migration and rerun distime story verify",
            )
        })?;
    let schema = database::schema::introspect(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not inspect Invitation Watch snapshot schema: {error}"
        ))
    })?;
    for (table_name, required_fields, unique_index) in [
        (
            snapshot_table,
            vec![
                ("snapshot_id", "string"),
                ("guild_id", "distime_snowflake"),
                ("observed_at", "datetime"),
                ("access_state", "string"),
                ("invite_count", "option<int>"),
                ("metadata_complete", "option<bool>"),
            ],
            "invite_snapshot_id",
        ),
        (
            entry_table,
            vec![
                ("snapshot_id", "string"),
                ("guild_id", "distime_snowflake"),
                ("code_fingerprint", "string"),
                ("channel_id", "option<distime_snowflake>"),
                ("uses", "option<int>"),
                ("max_uses", "option<int>"),
                ("max_age", "option<int>"),
                ("temporary", "option<bool>"),
                ("created_at", "option<datetime>"),
                ("expires_at", "option<datetime>"),
                ("observed_at", "datetime"),
            ],
            "invite_use_snapshot_unique",
        ),
    ] {
        let table = schema.table(table_name).ok_or_else(|| {
            Error::project(
                format!("Invitation Watch snapshot migration did not create '{table_name}'"),
                format!("define the SCHEMAFULL table '{table_name}' in migrations/{migration}"),
            )
        })?;
        for (field, kind) in required_fields {
            require_schema_field_kind(table_name, table, field, kind)?;
        }
        if !table.indexes.iter().any(|index| index == unique_index) {
            return Err(Error::project(
                format!(
                    "Invitation Watch snapshot table '{table_name}' is missing index '{unique_index}'"
                ),
                "use unique indexes for snapshot identity and per-snapshot invite fingerprints",
            ));
        }
    }
    for forbidden in [
        "code",
        "invite_code",
        "invite_url",
        "url",
        "inviter_id",
        "user_id",
        "username",
        "payload",
    ] {
        if schema
            .table(snapshot_table)
            .is_some_and(|table| table.fields.iter().any(|field| field.name == forbidden))
            || schema
                .table(entry_table)
                .is_some_and(|table| table.fields.iter().any(|field| field.name == forbidden))
        {
            return Err(Error::project(
                format!("Invitation Watch snapshot schema stores forbidden field '{forbidden}'"),
                "store only HMAC fingerprints, invite metadata, guild/channel IDs, and observation times",
            ));
        }
    }

    database::apis::apply_feature_sources(&db, &application.feature_sources)
        .await
        .map_err(|error| {
            Error::api_source(
                format!("Invitation Watch snapshot feature installation failed: {error}"),
                "check jobs/invitation_watch_snapshot.surql and its matching API route",
            )
        })?;
    let route = application.api_routes.jobs.get(job_name).ok_or_else(|| {
        Error::internal("Invitation Watch snapshot job disappeared after feature installation")
    })?;

    const GUILD: &str = "10000000000000001";
    db.query(format!(
        "CREATE type::record('{snapshot_table}', 'expired-invite-snapshot') SET snapshot_id = 'expired-invite-snapshot', guild_id = '{GUILD}', observed_at = time::now() - 31d, access_state = 'available', invite_count = 1, metadata_complete = true; CREATE type::record('{entry_table}', 'expired-invite-entry') SET snapshot_id = 'expired-invite-snapshot', guild_id = '{GUILD}', code_fingerprint = 'hmac-sha256-v1:expired', observed_at = time::now() - 31d"
    )).await.map_err(|error| {
        Error::internal(format!("could not seed an expired Invitation Watch snapshot: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not seed an expired Invitation Watch snapshot: {error}"))
    })?;

    let scenarios = [
        (
            "available",
            serde_json::json!({
                "access_state": "available",
                "invite_count": 2,
                "metadata_complete": true,
                "invites": [
                    {
                        "code_fingerprint": "hmac-sha256-v1:invite-a",
                        "channel_id": "10000000000000011",
                        "uses": 7,
                        "max_uses": 25,
                        "max_age": 3600,
                        "temporary": false,
                        "created_at": "2026-12-30T00:00:00Z",
                        "expires_at": "2026-12-30T01:00:00Z"
                    },
                    {
                        "code_fingerprint": "hmac-sha256-v1:invite-b",
                        "channel_id": "10000000000000012",
                        "uses": 0,
                        "max_uses": 0,
                        "max_age": 0,
                        "temporary": false,
                        "created_at": "2026-12-30T00:10:00Z",
                        "expires_at": "2026-12-30T00:10:00Z"
                    }
                ]
            }),
        ),
        (
            "permission_missing",
            serde_json::json!({
                "access_state": "permission_missing",
                "invite_count": null,
                "metadata_complete": false,
                "invites": []
            }),
        ),
        (
            "empty",
            serde_json::json!({
                "access_state": "empty",
                "invite_count": 0,
                "metadata_complete": null,
                "invites": []
            }),
        ),
        (
            "guild_unavailable",
            serde_json::json!({
                "access_state": "guild_unavailable",
                "invite_count": null,
                "metadata_complete": false,
                "invites": []
            }),
        ),
        (
            "metadata_partial",
            serde_json::json!({
                "access_state": "metadata_partial",
                "invite_count": 1,
                "metadata_complete": false,
                "invites": [{
                    "code_fingerprint": "hmac-sha256-v1:partial",
                    "channel_id": "10000000000000013"
                }]
            }),
        ),
    ];

    for (expected_state, snapshot) in scenarios {
        let mut context = runtime::context::job(
            serde_json::json!({
                "kind": "job",
                "job": job_name,
                "discord": { "guild_invites": snapshot }
            }),
            &route.system,
            &route.api,
            GUILD,
        );
        // Make the invocation path explicit: the snapshot comes from the
        // host capability, not from project-supplied request body data.
        if context
            .pointer("/discord/guild_invites/access_state")
            .and_then(Value::as_str)
            != Some(expected_state)
        {
            return Err(Error::internal(
                "Invitation Watch verifier lost the host snapshot context",
            ));
        }
        let tx = db.clone().begin().await.map_err(|error| {
            Error::internal(format!(
                "could not begin Invitation Watch snapshot transaction: {error}"
            ))
        })?;
        let reply = match database::apis::invoke(&tx, &route.api, serde_json::json!({}), context)
            .await
        {
            Ok(reply) => reply,
            Err(error) => {
                let _ = tx.cancel().await;
                return Err(Error::project(
                    format!(
                        "Invitation Watch snapshot job failed for state '{expected_state}': {error}"
                    ),
                    "read only the sanitized $request.context.discord.guild_invites snapshot and persist its metadata",
                ));
            }
        };
        let outcome = kernel::outcome::decode(reply).map_err(|error| {
            Error::internal(format!(
                "Invitation Watch snapshot job returned an invalid response: {error}"
            ))
        })?;
        if outcome.verdict != kernel::outcome::Verdict::Commit
            || !matches!(outcome.response, kernel::outcome::Response::None)
        {
            let _ = tx.cancel().await;
            return Err(Error::project(
                format!(
                    "Invitation Watch snapshot job did not commit a no-response result (verdict: {:?}, response: {:?})",
                    outcome.verdict, outcome.response
                ),
                "store the snapshot and return fn::distime::none()",
            ));
        }
        tx.commit().await.map_err(|error| {
            Error::internal(format!(
                "could not commit Invitation Watch snapshot: {error}"
            ))
        })?;
    }

    let mut headers = db
        .query(format!(
            "SELECT * FROM {snapshot_table} WHERE guild_id = '{GUILD}' ORDER BY observed_at ASC"
        ))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not read Invitation Watch snapshot headers: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not inspect Invitation Watch snapshot headers: {error}"
            ))
        })?;
    let headers: Vec<Value> = headers.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode Invitation Watch snapshot headers: {error}"
        ))
    })?;
    if headers.len() != 5 {
        return Err(Error::project(
            format!(
                "Invitation Watch stored {} snapshot headers; expected five coverage states",
                headers.len()
            ),
            "persist one header for available, permission_missing, guild_unavailable, empty, and metadata_partial responses",
        ));
    }
    for state in [
        "available",
        "permission_missing",
        "guild_unavailable",
        "empty",
        "metadata_partial",
    ] {
        if !headers
            .iter()
            .any(|row| row.get("access_state").and_then(Value::as_str) == Some(state))
        {
            return Err(Error::project(
                format!("Invitation Watch did not preserve snapshot access state '{state}'"),
                "keep permission and metadata coverage states visible instead of collapsing them into zero invite counts",
            ));
        }
    }

    for (state, expected_count, expected_complete) in [
        ("available", Some(2_i64), Some(true)),
        ("permission_missing", None, Some(false)),
        ("guild_unavailable", None, Some(false)),
        ("empty", Some(0), None),
        ("metadata_partial", Some(1), Some(false)),
    ] {
        let header = headers
            .iter()
            .find(|row| row.get("access_state").and_then(Value::as_str) == Some(state))
            .expect("all five state labels were checked above");
        let actual_count = header.get("invite_count").and_then(Value::as_i64);
        if actual_count != expected_count
            || header.get("metadata_complete").and_then(Value::as_bool) != expected_complete
        {
            return Err(Error::project(
                format!(
                    "Invitation Watch state '{state}' lost the difference between unknown and measured invite counts"
                ),
                "permission and unavailable responses must store NONE, a successful empty list stores zero, and partial metadata remains false",
            ));
        }
    }

    let mut expired_headers = db.query(format!(
        "SELECT VALUE snapshot_id FROM {snapshot_table} WHERE snapshot_id = 'expired-invite-snapshot' LIMIT 1"
    )).await.map_err(|error| {
        Error::internal(format!("could not inspect expired Invitation Watch headers: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not query expired Invitation Watch headers: {error}"))
    })?;
    let expired_headers: Vec<Value> = expired_headers.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode expired Invitation Watch headers: {error}"
        ))
    })?;
    let mut expired_entries = db.query(format!(
        "SELECT VALUE snapshot_id FROM {entry_table} WHERE snapshot_id = 'expired-invite-snapshot' LIMIT 1"
    )).await.map_err(|error| {
        Error::internal(format!("could not inspect expired Invitation Watch entries: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not query expired Invitation Watch entries: {error}"))
    })?;
    let expired_entries: Vec<Value> = expired_entries.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode expired Invitation Watch entries: {error}"
        ))
    })?;
    if !expired_headers.is_empty() || !expired_entries.is_empty() {
        return Err(Error::project(
            "Invitation Watch retained a snapshot or entry older than thirty days",
            "prune invite snapshot headers and entries older than thirty days in the snapshot job",
        ));
    }

    let mut entries = db
        .query(format!(
            "SELECT * FROM {entry_table} WHERE guild_id = '{GUILD}' ORDER BY uses DESC"
        ))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not read sanitized Invitation Watch snapshot entries: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not inspect sanitized Invitation Watch snapshot entries: {error}"
            ))
        })?;
    let entries: Vec<Value> = entries.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode sanitized Invitation Watch snapshot entries: {error}"
        ))
    })?;
    if entries.len() != 3
        || !entries
            .iter()
            .any(|row| row.get("uses").and_then(Value::as_i64) == Some(7))
        || !entries
            .iter()
            .any(|row| row.get("uses").and_then(Value::as_i64) == Some(0))
        || !entries
            .iter()
            .any(|row| row.get("uses").is_none_or(Value::is_null))
    {
        return Err(Error::project(
            "Invitation Watch snapshot entries do not preserve known zero uses separately from missing usage metadata",
            "keep absent usage counters as NONE; zero is a measured value, not a permission fallback",
        ));
    }
    for row in &entries {
        let serialized = serde_json::to_string(row).unwrap_or_default();
        for forbidden in [
            "raw-invite-code",
            "discord.gg/",
            "inviter_id",
            "username",
            "user_id",
        ] {
            if serialized.contains(forbidden) {
                return Err(Error::project(
                    "Invitation Watch snapshot storage contains raw invite or user information",
                    "the host capability must strip raw codes and identities before project SQL receives the snapshot",
                ));
            }
        }
    }
    Ok(())
}

async fn verify_invitation_watch_view(
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let name = required_config_string(objective, "name")?;
    let view = application
        .routes
        .views
        .values()
        .find(|view| view.name == name)
        .ok_or_else(|| {
            Error::project(
                format!("the Invitation Watch view '{name}' is not registered"),
                format!("create views/{name}.surql with a typed view declaration"),
            )
        })?;
    if view.is_modal {
        return Err(Error::project(
            "the Invitation Watch evidence display must be a message view, not a modal",
            "declare a container view that can render the bounded observation list",
        ));
    }

    let rows = vec![
        serde_json::json!({
            "source_event": "24-hour join summary",
            "channel_id": "",
            "received_at": "",
            "joins_24h": 7,
            "snapshot_access_state": "metadata_partial",
            "snapshot_invite_count": "2",
            "snapshot_metadata_status": "partial — MANAGE_GUILD includes Invite Metadata",
            "snapshot_freshness": "recent",
            "snapshot_observed_at": "2026-12-30T00:20:00Z",
            "code_fingerprint": "sentinel-private-fingerprint",
            "code": "sentinel-redeemable-code",
            "url": "https://discord.gg/sentinel",
            "user_id": "10000000000000091",
            "username": "sentinel-private-username"
        }),
        serde_json::json!({
            "source_event": "invite_create",
            "channel_id": "10000000000000092",
            "received_at": "2026-12-30T00:00:00Z",
            "joins_24h": 7,
            "snapshot_access_state": "metadata_partial",
            "snapshot_invite_count": "2",
            "snapshot_metadata_status": "partial — MANAGE_GUILD includes Invite Metadata",
            "snapshot_observed_at": "2026-12-30T00:20:00Z",
            "code_fingerprint": "sentinel-private-fingerprint",
            "code": "sentinel-redeemable-code",
            "url": "https://discord.gg/sentinel",
            "user_id": "10000000000000091",
            "username": "sentinel-private-username"
        }),
    ];
    let (rendered, _) = runtime::render::render_message(
        &application.name, view, &rows, &application.api_routes,
    ).await.map_err(|error| Error::project(
        format!("the Invitation Watch view could not render its evidence rows: {error}"),
        "render the case-safe snapshot access status, listed count, metadata completeness, observed time, and lifecycle rows",
    ))?;
    let rendered = serde_json::to_string(&rendered).map_err(|error| {
        Error::internal(format!(
            "could not inspect rendered Invitation Watch view: {error}"
        ))
    })?;

    for private in [
        "sentinel-private-fingerprint",
        "sentinel-redeemable-code",
        "https://discord.gg/sentinel",
        "10000000000000091",
        "sentinel-private-username",
    ] {
        if rendered.contains(private) {
            return Err(Error::project(
                "the Invitation Watch view exposes a private invite or member value",
                "never render code_fingerprint, code, invite URLs, member IDs, or usernames",
            ));
        }
    }
    for required in [
        "24-hour join summary",
        "invite_create",
        "10000000000000092",
        "2026-12-30T00:00:00Z",
        "7 joins in 24 hours",
        "metadata_partial",
        "2",
        "partial — MANAGE_GUILD includes Invite Metadata",
        "recent",
        "2026-12-30T00:20:00Z",
    ] {
        if !rendered.contains(required) {
            let preview = rendered.chars().take(1_200).collect::<String>();
            return Err(Error::project(
                format!(
                    "the Invitation Watch view does not display required evidence value '{required}'; rendered payload: {preview}"
                ),
                "render the summary row and the lifecycle source, channel, and received timestamp",
            ));
        }
    }
    Ok(())
}

/// Execute the command against an isolated project DB. This checks the actual
/// API response rather than trusting a route declaration or source-code shape.
async fn verify_invitation_watch_command(
    root: &Path,
    application: &project::SystemUnit,
    objective: &Objective,
) -> Result<()> {
    let id = required_config_string(objective, "id")?;
    let command_name = required_config_string(objective, "command_name")?;
    let view_name = required_config_string(objective, "view")?;
    let invite_table = required_config_string(objective, "invite_table")?;
    let join_table = required_config_string(objective, "join_table")?;
    let snapshot_table = required_config_string(objective, "snapshot_table")?;
    if !valid_sql_identifier(snapshot_table) {
        return Err(Error::project(
            format!("Invitation Watch has an invalid snapshot table identifier '{snapshot_table}'"),
            "use a plain SurrealQL table identifier",
        ));
    }
    for (label, value) in [
        ("invite table", invite_table),
        ("join table", join_table),
        ("snapshot table", snapshot_table),
    ] {
        if !valid_sql_identifier(value) {
            return Err(Error::project(
                format!("Invitation Watch has an invalid {label} identifier '{value}'"),
                "use a plain SurrealQL table identifier",
            ));
        }
    }

    let command_payload = application
        .commands
        .iter()
        .find(|payload| payload.get("name").and_then(Value::as_str) == Some(command_name))
        .ok_or_else(|| {
            Error::project(
                format!("the Discord command '{command_name}' is not registered"),
                format!("declare the '{command_name}' command in commands/{command_name}.surql"),
            )
        })?;
    let permission_mask = command_payload
        .get("default_member_permissions")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|permissions| *permissions != 0);
    if permission_mask.is_none() {
        return Err(Error::project(
            "the Invitation Watch command has no explicit Discord operator permission restriction",
            "set a nonzero default_member_permissions mask so Discord controls who can invoke the operator report",
        ));
    }

    let command = application
        .api_routes
        .commands
        .values()
        .find(|route| route.id == id)
        .ok_or_else(|| {
            Error::project(
                format!("the Invitation Watch command with ID '{id}' is not registered"),
                "declare commands/invitation_watch.surql with ID 'ivw'",
            )
        })?;
    if !matches!(
        command.middleware.defer,
        Some(manifest::types::Defer::Ephemeral)
    ) {
        return Err(Error::project(
            "the Invitation Watch command does not defer ephemerally",
            "use fn::distime::build::middleware({ defer: 'ephemeral' }); ephemeral delivery is not an authorization policy",
        ));
    }
    let api = command.api.as_deref().ok_or_else(|| {
        Error::project(
            "the Invitation Watch command has no executable API handler",
            "define API OVERWRITE '/ivw' FOR post PERMISSIONS NONE in commands/invitation_watch.surql",
        )
    })?;
    let view = application
        .routes
        .views
        .values()
        .find(|view| view.name == view_name)
        .ok_or_else(|| {
            Error::project(
                format!("the Invitation Watch command targets missing view '{view_name}'"),
                format!("create views/{view_name}.surql before verifying the command"),
            )
        })?;

    let db = database::connect_memory().await.map_err(|error| {
        Error::internal(format!(
            "could not start the Invitation Watch command verifier: {error}"
        ))
    })?;
    database::stdlib::bootstrap(&db).await.map_err(|error| {
        Error::internal(format!(
            "could not install the Invitation Watch verifier standard library: {error}"
        ))
    })?;
    database::apply_project_schema(&db, root).await.map_err(|error| {
        Error::migration(
            format!("project migrations failed during Invitation Watch command verification: {error}"),
            "fix the migration error and rerun distime story verify",
        )
    })?;
    database::apis::apply_feature_sources(&db, &application.feature_sources).await.map_err(|error| {
        Error::api_source(
            format!("project feature installation failed during Invitation Watch command verification: {error}"),
            "fix the command and view feature sources, then rerun distime story verify",
        )
    })?;

    const GUILD_ID: &str = "10000000000000001";
    // Twelve observations make the ten-row bound and newest-first ordering observable.
    for index in 1..=12_u64 {
        let age_seconds = (13 - index) * 60;
        let channel_id = (10000000000000020_u64 + index).to_string();
        let delivery_id = format!("invitation-watch-command-invite-{index}");
        let query = format!(
            "CREATE type::record('{invite_table}', $id) SET \
             delivery_id = $id, guild_id = $guild, channel_id = $channel, \
             code_fingerprint = $fingerprint, source_event = $source, \
             received_at = time::now() - {age_seconds}s"
        );
        db.query(&query)
            .bind(("id", delivery_id))
            .bind(("guild", GUILD_ID.to_owned()))
            .bind(("channel", channel_id))
            .bind(("fingerprint", format!("never-render-{index}")))
            .bind((
                "source",
                if index % 2 == 0 {
                    "invite_create"
                } else {
                    "invite_delete"
                },
            ))
            .await
            .map_err(|error| {
                Error::project(
                    format!("could not seed Invitation Watch lifecycle evidence: {error}"),
                    "check the invite table fields and their Discord Snowflake types",
                )
            })?
            .check()
            .map_err(|error| {
                Error::project(
                    format!("could not seed Invitation Watch lifecycle evidence: {error}"),
                    "check the invite table fields and their Discord Snowflake types",
                )
            })?;
    }
    // Three joins fall inside the window; two deliberately fall outside it.
    for (index, age_seconds) in [10_i64, 20, 30, 90_000, 93_600].into_iter().enumerate() {
        let delivery_id = format!("invitation-watch-command-join-{index}");
        let query = format!(
            "CREATE type::record('{join_table}', $id) SET \
             delivery_id = $id, guild_id = $guild, source_event = 'guild_member_add', \
             received_at = time::now() - {age_seconds}s"
        );
        db.query(&query)
            .bind(("id", delivery_id))
            .bind(("guild", GUILD_ID.to_owned()))
            .await
            .map_err(|error| {
                Error::project(
                    format!("could not seed aggregate join observations: {error}"),
                    "check the join observation table fields and types",
                )
            })?
            .check()
            .map_err(|error| {
                Error::project(
                    format!("could not seed aggregate join observations: {error}"),
                    "check the join observation table fields and types",
                )
            })?;
    }

    // Before the first completed snapshot, the report must say unknown rather
    // than incorrectly claiming the guild has zero invites.
    let unsampled_interaction = serde_json::json!({
        "type": 2,
        "data": { "name": "invitation_watch", "options": [] },
        "guild_id": GUILD_ID,
        "channel_id": "10000000000000002",
        "member": { "user": { "id": "10000000000000093" }, "roles": [], "permissions": "0" }
    });
    let unsampled_context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        api,
        &unsampled_interaction,
    );
    let unsampled_tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin unsampled Invitation Watch report: {error}"
        ))
    })?;
    let unsampled_reply = match database::apis::invoke(
        &unsampled_tx,
        api,
        serde_json::json!({ "interaction": unsampled_interaction }),
        unsampled_context,
    )
    .await
    {
        Ok(reply) => reply,
        Err(error) => {
            let _ = unsampled_tx.cancel().await;
            return Err(Error::project(
                format!("Invitation Watch failed before the first invite snapshot: {error}"),
                "render explicit not-sampled-yet/unknown values before a snapshot exists",
            ));
        }
    };
    let unsampled_outcome = kernel::outcome::decode(unsampled_reply).map_err(|error| {
        Error::internal(format!(
            "unsampled Invitation Watch report returned an invalid response: {error}"
        ))
    })?;
    let unsampled_rows = match unsampled_outcome.response {
        kernel::outcome::Response::Render {
            view: returned_view,
            rows,
            ..
        } if returned_view == view_name => rows,
        _ => {
            let _ = unsampled_tx.cancel().await;
            return Err(Error::project(
                "Invitation Watch does not render a missing-snapshot state",
                "show not sampled yet and unknown counts instead of displaying zero",
            ));
        }
    };
    unsampled_tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish the unsampled Invitation Watch report: {error}"
        ))
    })?;
    let unsampled_summary = unsampled_rows.as_array().and_then(|rows| rows.first());
    if unsampled_outcome.verdict != kernel::outcome::Verdict::Commit
        || unsampled_summary
            .and_then(|row| row.get("snapshot_access_state"))
            .and_then(Value::as_str)
            != Some("not sampled yet")
        || unsampled_summary
            .and_then(|row| row.get("snapshot_freshness"))
            .and_then(Value::as_str)
            != Some("not sampled yet")
        || unsampled_summary
            .and_then(|row| row.get("snapshot_invite_count"))
            .and_then(Value::as_str)
            != Some("unknown")
        || unsampled_summary
            .and_then(|row| row.get("snapshot_metadata_status"))
            .and_then(Value::as_str)
            != Some("unknown")
    {
        return Err(Error::project(
            "Invitation Watch treats a missing snapshot as a measured empty list",
            "before the first snapshot, display not sampled yet, unknown freshness, and an unknown invite count",
        ));
    }

    db.query(format!(
        "CREATE type::record('{snapshot_table}', 'invitation-watch-latest') SET snapshot_id = 'invitation-watch-latest', guild_id = '{GUILD_ID}', observed_at = time::now() - 2m, access_state = 'metadata_partial', invite_count = 2, metadata_complete = false"
    )).await.map_err(|error| {
        Error::internal(format!("could not seed the latest Invitation Watch snapshot: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not seed the latest Invitation Watch snapshot: {error}"))
    })?;

    db.query(format!(
        "CREATE type::record('{snapshot_table}', 'foreign-invitation-watch-latest') SET snapshot_id = 'foreign-invitation-watch-latest', guild_id = '10000000000000004', observed_at = time::now(), access_state = 'available', invite_count = 99, metadata_complete = true"
    )).await.map_err(|error| {
        Error::internal(format!("could not seed a foreign-guild Invitation Watch snapshot: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not seed a foreign-guild Invitation Watch snapshot: {error}"))
    })?;

    let interaction = serde_json::json!({
        "type": 2,
        "data": { "name": "invitation_watch", "options": [] },
        "guild_id": GUILD_ID,
        "channel_id": "10000000000000002",
        "member": { "user": { "id": "10000000000000093" }, "roles": [], "permissions": "0" }
    });
    let context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        api,
        &interaction,
    );
    let tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin Invitation Watch command verification: {error}"
        ))
    })?;
    let reply = database::apis::invoke(
        &tx,
        api,
        serde_json::json!({ "interaction": interaction }),
        context,
    )
    .await
    .map_err(|error| {
        Error::project(
            format!("the Invitation Watch command handler failed: {error}"),
            "query the bounded invite list and 24-hour join count, then render invitation_watch",
        )
    })?;
    let outcome = kernel::outcome::decode(reply).map_err(|error| {
        Error::project(
            format!("the Invitation Watch command returned an invalid Distime response: {error}"),
            "return fn::distime::render('invitation_watch', $rows) from the command API",
        )
    })?;
    if outcome.verdict != kernel::outcome::Verdict::Commit {
        let _ = tx.cancel().await;
        return Err(Error::project(
            "the Invitation Watch command did not commit its read-only report",
            "return the rendered report with a commit verdict",
        ));
    }
    let rows = match outcome.response {
        kernel::outcome::Response::Render {
            view: returned_view,
            rows,
            ..
        } if returned_view == view_name => rows,
        kernel::outcome::Response::Render {
            view: returned_view,
            ..
        } => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                format!(
                    "the Invitation Watch command renders '{returned_view}' instead of '{view_name}'"
                ),
                format!("return fn::distime::render('{view_name}', $rows)"),
            ));
        }
        _ => {
            let _ = tx.cancel().await;
            return Err(Error::project(
                "the Invitation Watch command does not return a view render response",
                format!("return fn::distime::render('{view_name}', $rows)"),
            ));
        }
    };
    tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish Invitation Watch command verification: {error}"
        ))
    })?;

    let rows = rows.as_array().ok_or_else(|| {
        Error::project(
            "the Invitation Watch command returned a non-array row set",
            "return the summary row and lifecycle rows as one array",
        )
    })?;
    if rows.len() != 11 {
        return Err(Error::project(
            format!(
                "the Invitation Watch command returned {} rows; expected one summary plus ten lifecycle observations",
                rows.len()
            ),
            "keep the lifecycle list bounded to ten rows and always prepend one aggregate summary row",
        ));
    }
    if rows[0].get("source_event").and_then(Value::as_str) != Some("24-hour join summary")
        || rows[0].get("joins_24h").and_then(Value::as_i64) != Some(3)
        || rows[0].get("snapshot_access_state").and_then(Value::as_str) != Some("metadata_partial")
        || rows[0].get("snapshot_invite_count").and_then(Value::as_str) != Some("2")
        || rows[0]
            .get("snapshot_metadata_status")
            .and_then(Value::as_str)
            != Some("partial — MANAGE_GUILD includes Invite Metadata")
        || rows[0].get("snapshot_freshness").and_then(Value::as_str) != Some("recent")
        || rows[0]
            .get("snapshot_observed_at")
            .and_then(Value::as_str)
            .is_none()
    {
        return Err(Error::project(
            "the Invitation Watch summary row does not report the correct 24-hour join count",
            "count join_observation.received_at within the last 24 hours and prepend the '24-hour join summary' row",
        ));
    }
    let allowed_fields = [
        "source_event",
        "channel_id",
        "received_at",
        "joins_24h",
        "snapshot_access_state",
        "snapshot_invite_count",
        "snapshot_metadata_status",
        "snapshot_freshness",
        "snapshot_observed_at",
    ];
    for (index, row) in rows.iter().enumerate() {
        let Some(object) = row.as_object() else {
            return Err(Error::project(
                format!("Invitation Watch result row {} is not an object", index + 1),
                "project the summary snapshot status plus source_event, channel_id, received_at, and joins_24h",
            ));
        };
        if object
            .keys()
            .any(|field| !allowed_fields.contains(&field.as_str()))
        {
            return Err(Error::project(
                "the Invitation Watch command returns internal or private fields",
                "project only summary snapshot status and the bounded lifecycle fields; never expose fingerprints, receipt IDs, guild IDs, or member identity",
            ));
        }
    }
    if rows[1].get("channel_id").and_then(Value::as_str) != Some("10000000000000032")
        || rows[10].get("channel_id").and_then(Value::as_str) != Some("10000000000000023")
    {
        return Err(Error::project(
            "the Invitation Watch lifecycle list is not the latest ten observations in newest-first order",
            "order invite_observation by received_at DESC and limit the result to ten",
        ));
    }
    if rows[1..]
        .iter()
        .any(|row| row.get("joins_24h").and_then(Value::as_i64) != Some(3))
    {
        return Err(Error::project(
            "the Invitation Watch lifecycle rows do not carry the 24-hour aggregate",
            "include joins_24h in the safe projection used by the view",
        ));
    }

    let (rendered, _) = runtime::render::render_message(
        &application.name,
        view,
        rows,
        &application.api_routes,
    )
    .await
    .map_err(|error| {
        Error::project(
            format!("the Invitation Watch command rows could not render: {error}"),
            "make the invitation_watch view render the command's summary and lifecycle rows",
        )
    })?;
    let rendered = serde_json::to_string(&rendered).map_err(|error| {
        Error::internal(format!(
            "could not inspect rendered Invitation Watch command: {error}"
        ))
    })?;
    if rendered.contains("never-render-")
        || rendered.contains("10000000000000093")
        || rendered.contains("code_fingerprint")
    {
        return Err(Error::project(
            "the rendered Invitation Watch command exposes private invite or member data",
            "keep fingerprints, redeemable codes, receipt metadata, and member identity out of the command projection and view",
        ));
    }

    db.query(format!(
        "UPDATE {snapshot_table} SET observed_at = time::now() - 31m WHERE snapshot_id = 'invitation-watch-latest'"
    )).await.map_err(|error| {
        Error::internal(format!("could not age Invitation Watch snapshot for freshness test: {error}"))
    })?.check().map_err(|error| {
        Error::internal(format!("could not update Invitation Watch snapshot freshness: {error}"))
    })?;
    let stale_interaction = serde_json::json!({
        "type": 2,
        "data": { "name": "invitation_watch", "options": [] },
        "guild_id": GUILD_ID,
        "channel_id": "10000000000000002",
        "member": { "user": { "id": "10000000000000093" }, "roles": [], "permissions": "0" }
    });
    let stale_context = runtime::context::interaction(
        serde_json::json!({ "kind": "command" }),
        &command.system,
        api,
        &stale_interaction,
    );
    let stale_tx = db.clone().begin().await.map_err(|error| {
        Error::internal(format!(
            "could not begin stale Invitation Watch report verification: {error}"
        ))
    })?;
    let stale_reply = match database::apis::invoke(
        &stale_tx,
        api,
        serde_json::json!({ "interaction": stale_interaction }),
        stale_context,
    )
    .await
    {
        Ok(reply) => reply,
        Err(error) => {
            let _ = stale_tx.cancel().await;
            return Err(Error::project(
                format!("Invitation Watch failed to read an aged snapshot: {error}"),
                "mark snapshots older than thirty minutes as stale without discarding lifecycle evidence",
            ));
        }
    };
    let stale_outcome = kernel::outcome::decode(stale_reply).map_err(|error| {
        Error::internal(format!(
            "stale Invitation Watch report returned an invalid response: {error}"
        ))
    })?;
    let stale_rows = match stale_outcome.response {
        kernel::outcome::Response::Render {
            view: returned_view,
            rows,
            ..
        } if returned_view == view_name => rows,
        _ => {
            let _ = stale_tx.cancel().await;
            return Err(Error::project(
                "Invitation Watch does not render its stale snapshot state",
                "show snapshot_freshness as stale when observed_at is older than thirty minutes",
            ));
        }
    };
    stale_tx.commit().await.map_err(|error| {
        Error::internal(format!(
            "could not finish stale Invitation Watch report: {error}"
        ))
    })?;
    if stale_outcome.verdict != kernel::outcome::Verdict::Commit
        || stale_rows
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("snapshot_freshness"))
            .and_then(Value::as_str)
            != Some("stale")
    {
        return Err(Error::project(
            "Invitation Watch does not mark a snapshot older than thirty minutes as stale",
            "display recent, stale, and not-sampled-yet as separate snapshot freshness states",
        ));
    }
    Ok(())
}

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
        "incident_ledger_schema" => verify_incident_ledger_schema(root, objective).await,
        "incident_ledger_view" => verify_incident_ledger_view(application, objective).await,
        "incident_ledger_command" => {
            verify_incident_ledger_command(root, application, objective).await
        }
        "watchtower_operational_view" => {
            verify_watchtower_operational_view(root, application, objective).await
        }
        "observer_event" => verify_observer_event_contract(root, application, objective).await,
        "observer_automod" => verify_automod_observer_contract(root, application, objective).await,
        "observer_invites" => {
            verify_invitation_observer_contract(root, application, objective).await
        }
        "invitation_snapshot_job" => {
            verify_invitation_snapshot_job(root, application, objective).await
        }
        "invitation_watch_command" => {
            verify_invitation_watch_command(root, application, objective).await
        }
        "invitation_watch_view" => verify_invitation_watch_view(application, objective).await,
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
pub(super) mod tests {
    use super::{Error, ObjectiveOutcome, check, classify};
    use crate::commands::story::engine::{Objective, ObjectiveCheck, SourceLocation, Story};
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn objective_outcomes_distinguish_project_work_from_blocked_verification() {
        assert!(matches!(classify(Ok(())), ObjectiveOutcome::Verified));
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

    fn invitation_objective() -> Objective {
        Objective {
            id: "persist-invitation-signals".into(),
            title: "Preserve invitation evidence without tracking members".into(),
            instructions: "Store invite lifecycle and aggregate join signals.".into(),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: "observer_invites".into(),
                config: serde_json::json!({
                    "create_event": "invite_create",
                    "delete_event": "invite_delete",
                    "join_event": "guild_member_add",
                    "migration": "V4__invitation_watch.surql",
                    "invite_table": "invite_observation",
                    "join_table": "join_observation",
                    "delivery_field": "delivery_id",
                    "guild_field": "guild_id",
                    "channel_field": "channel_id",
                    "fingerprint_field": "code_fingerprint",
                    "source_field": "source_event",
                    "created_field": "created_at",
                    "expires_field": "expires_at",
                    "max_age_field": "max_age",
                    "max_uses_field": "max_uses",
                    "temporary_field": "temporary",
                    "received_field": "received_at",
                    "joined_field": "joined_at",
                    "invite_unique_index": "invite_observation_delivery",
                    "join_unique_index": "join_observation_delivery"
                }),
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    fn invitation_migration() -> &'static str {
        r#"DEFINE TABLE OVERWRITE invite_observation SCHEMAFULL;
DEFINE FIELD OVERWRITE delivery_id ON invite_observation TYPE string;
DEFINE FIELD OVERWRITE guild_id ON invite_observation TYPE distime_snowflake;
DEFINE FIELD OVERWRITE channel_id ON invite_observation TYPE distime_snowflake;
DEFINE FIELD OVERWRITE code_fingerprint ON invite_observation TYPE option<string>;
DEFINE FIELD OVERWRITE source_event ON invite_observation TYPE string;
DEFINE FIELD OVERWRITE created_at ON invite_observation TYPE option<datetime>;
DEFINE FIELD OVERWRITE expires_at ON invite_observation TYPE option<datetime>;
DEFINE FIELD OVERWRITE max_age ON invite_observation TYPE option<int>;
DEFINE FIELD OVERWRITE max_uses ON invite_observation TYPE option<int>;
DEFINE FIELD OVERWRITE temporary ON invite_observation TYPE option<bool>;
DEFINE FIELD OVERWRITE received_at ON invite_observation TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE invite_observation_delivery ON invite_observation FIELDS delivery_id UNIQUE;

DEFINE TABLE OVERWRITE join_observation SCHEMAFULL;
DEFINE FIELD OVERWRITE delivery_id ON join_observation TYPE string;
DEFINE FIELD OVERWRITE guild_id ON join_observation TYPE distime_snowflake;
DEFINE FIELD OVERWRITE source_event ON join_observation TYPE string;
DEFINE FIELD OVERWRITE joined_at ON join_observation TYPE option<datetime>;
DEFINE FIELD OVERWRITE received_at ON join_observation TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE join_observation_delivery ON join_observation FIELDS delivery_id UNIQUE;"#
    }

    fn invitation_snapshot_migration_source() -> &'static str {
        r#"DEFINE TABLE OVERWRITE invite_snapshot SCHEMAFULL;
DEFINE FIELD OVERWRITE snapshot_id ON invite_snapshot TYPE string;
DEFINE FIELD OVERWRITE guild_id ON invite_snapshot TYPE distime_snowflake;
DEFINE FIELD OVERWRITE observed_at ON invite_snapshot TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE access_state ON invite_snapshot TYPE string ASSERT $value IN ["available", "metadata_partial", "empty", "permission_missing", "guild_unavailable"];
DEFINE FIELD OVERWRITE invite_count ON invite_snapshot TYPE option<int>;
DEFINE FIELD OVERWRITE metadata_complete ON invite_snapshot TYPE option<bool>;
DEFINE INDEX OVERWRITE invite_snapshot_id ON invite_snapshot FIELDS snapshot_id UNIQUE;
DEFINE INDEX OVERWRITE invite_snapshot_recent ON invite_snapshot FIELDS guild_id, observed_at;

DEFINE TABLE OVERWRITE invite_use_snapshot SCHEMAFULL;
DEFINE FIELD OVERWRITE snapshot_id ON invite_use_snapshot TYPE string;
DEFINE FIELD OVERWRITE guild_id ON invite_use_snapshot TYPE distime_snowflake;
DEFINE FIELD OVERWRITE code_fingerprint ON invite_use_snapshot TYPE string;
DEFINE FIELD OVERWRITE channel_id ON invite_use_snapshot TYPE option<distime_snowflake>;
DEFINE FIELD OVERWRITE uses ON invite_use_snapshot TYPE option<int>;
DEFINE FIELD OVERWRITE max_uses ON invite_use_snapshot TYPE option<int>;
DEFINE FIELD OVERWRITE max_age ON invite_use_snapshot TYPE option<int>;
DEFINE FIELD OVERWRITE temporary ON invite_use_snapshot TYPE option<bool>;
DEFINE FIELD OVERWRITE created_at ON invite_use_snapshot TYPE option<datetime>;
DEFINE FIELD OVERWRITE expires_at ON invite_use_snapshot TYPE option<datetime>;
DEFINE FIELD OVERWRITE observed_at ON invite_use_snapshot TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE invite_use_snapshot_unique ON invite_use_snapshot FIELDS snapshot_id, code_fingerprint UNIQUE;
DEFINE INDEX OVERWRITE invite_use_snapshot_recent ON invite_use_snapshot FIELDS guild_id, code_fingerprint, observed_at;"#
    }

    fn invitation_snapshot_job_source() -> &'static str {
        r#"DEFINE API OVERWRITE "/ivs" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Invitation snapshots require a guild context.");
    END;
    IF !$request.context.discord.guild_invites THEN
        RETURN fn::distime::deny(503, "The invite snapshot capability was not supplied.");
    END;
    LET $snapshot = $request.context.discord.guild_invites;
    LET $snapshot_id = <string>rand::uuid::v4();
    LET $guild_id = $request.context.guild_id;
    LET $observed_at = time::now();
    CREATE type::record("invite_snapshot", $snapshot_id) SET
        snapshot_id = $snapshot_id,
        guild_id = $guild_id,
        observed_at = $observed_at,
        access_state = $snapshot.access_state,
        invite_count = $snapshot.invite_count ?? NONE,
        metadata_complete = $snapshot.metadata_complete ?? NONE;
    FOR $invite IN $snapshot.invites {
        LET $entry_id = crypto::sha256($snapshot_id + ":" + $invite.code_fingerprint);
        INSERT IGNORE INTO invite_use_snapshot {
            id: type::record("invite_use_snapshot", $entry_id),
            snapshot_id: $snapshot_id,
            guild_id: $guild_id,
            code_fingerprint: $invite.code_fingerprint,
            channel_id: $invite.channel_id ?? NONE,
            uses: $invite.uses ?? NONE,
            max_uses: $invite.max_uses ?? NONE,
            max_age: $invite.max_age ?? NONE,
            temporary: $invite.temporary ?? NONE,
            created_at: IF $invite.created_at THEN type::datetime($invite.created_at) ELSE NONE END,
            expires_at: IF $invite.expires_at THEN type::datetime($invite.expires_at) ELSE NONE END,
            observed_at: $observed_at
        };
    };
    DELETE invite_use_snapshot WHERE observed_at < time::now() - 30d;
    DELETE invite_snapshot WHERE observed_at < time::now() - 30d;
    RETURN fn::distime::none();
};

RETURN fn::distime::declare::job({
    id: "ivs",
    cron: "*/15 * * * *",
    capabilities: ["discord.guild_invites.read"]
});"#
    }

    fn invitation_event_source(
        event_name: &str,
        api_path: &str,
        id: &str,
        persist: bool,
    ) -> String {
        let handler = if !persist {
            "RETURN fn::distime::none();"
        } else {
            match event_name {
                "invite_create" => {
                    r#"LET $invite = $request.body.event;
LET $delivery = $request.context.delivery_id;
INSERT IGNORE INTO invite_observation {
    id: type::record('invite_observation', $delivery),
    delivery_id: $delivery,
    guild_id: $invite.guild_id,
    channel_id: $invite.channel_id,
    code_fingerprint: $invite.code_fingerprint,
    source_event: 'invite_create',
    created_at: type::datetime($invite.created_at),
    expires_at: type::datetime($invite.expires_at),
    max_age: $invite.max_age,
    max_uses: $invite.max_uses,
    temporary: $invite.temporary,
    received_at: time::now()
};
RETURN fn::distime::none();"#
                }
                "invite_delete" => {
                    r#"LET $invite = $request.body.event;
LET $delivery = $request.context.delivery_id;
INSERT IGNORE INTO invite_observation {
    id: type::record('invite_observation', $delivery),
    delivery_id: $delivery,
    guild_id: $invite.guild_id,
    channel_id: $invite.channel_id,
    code_fingerprint: $invite.code_fingerprint,
    source_event: 'invite_delete',
    received_at: time::now()
};
RETURN fn::distime::none();"#
                }
                "guild_member_add" => {
                    r#"LET $member = $request.body.event;
LET $delivery = $request.context.delivery_id;
INSERT IGNORE INTO join_observation {
    id: type::record('join_observation', $delivery),
    delivery_id: $delivery,
    guild_id: $member.guild_id,
    source_event: 'guild_member_add',
    joined_at: type::datetime($member.joined_at),
    received_at: time::now()
};
RETURN fn::distime::none();"#
                }
                _ => panic!("unexpected Invitation Watch fixture event"),
            }
        };
        format!(
            r#"DEFINE API OVERWRITE "{api_path}" FOR post PERMISSIONS NONE THEN {{
{handler}
}};
RETURN fn::distime::declare::event({{ id: "{id}", ignore_bots: false, channels: [] }});"#
        )
    }

    #[tokio::test]
    async fn invitation_watch_verifies_lifecycle_join_privacy_and_replay_boundaries() {
        let root = temporary_root();
        let migrations = root.join("migrations");
        let events = root.join("events");
        fs::create_dir_all(&migrations).expect("migration directory should be created");
        fs::create_dir_all(&events).expect("event directory should be created");
        fs::write(
            migrations.join("V4__invitation_watch.surql"),
            invitation_migration(),
        )
        .expect("Invitation Watch migration should be written");
        for (event, api, id) in [
            ("invite_create", "/ivc", "ivc"),
            ("invite_delete", "/ind", "ind"),
            ("guild_member_add", "/joi", "joi"),
        ] {
            fs::write(
                events.join(format!("{event}.surql")),
                invitation_event_source(event, api, id, true),
            )
            .expect("Invitation Watch feature should be written");
        }

        let objective = invitation_objective();
        check(&root, &objective)
            .await
            .expect("the three minimal observer streams should satisfy the objective");

        fs::write(
            events.join("guild_member_add.surql"),
            invitation_event_source("guild_member_add", "/joi", "joi", false),
        )
        .expect("empty join observer should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("a join handler that discards observations must not satisfy the objective");
        assert!(
            error.to_string().contains("persisted 0 rows"),
            "unexpected empty join observer error: {error}"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn invitation_watch_view_source() -> &'static str {
        r###"RETURN fn::distime::declare::view({
    id: "iv1",
    type: "container",
    components: [
        { type: "text_display", content: "## Invitation Watch\n**24-hour join summary:** {joins_24h} joins in 24 hours\n**Latest invite snapshot:** {snapshot_access_state} · **Freshness:** {snapshot_freshness}\n**Listed:** {snapshot_invite_count} · **Use metadata:** {snapshot_metadata_status}\n**Observed:** {snapshot_observed_at}" },
        { type: "text_display", content: "{source_event} · {channel_id} · {received_at}", each: true }
    ],
    empty: "No invite lifecycle observations have been recorded yet."
});"###
    }

    fn invitation_watch_command_source(
        defer: &str,
        expose_fingerprint: bool,
        permission_restricted: bool,
    ) -> String {
        let projection = if expose_fingerprint {
            "{ source_event: source_event, channel_id: channel_id, received_at: received_at, joins_24h: $join_count, snapshot_access_state: $snapshot_access_state, snapshot_invite_count: $snapshot_invite_count, snapshot_metadata_status: $snapshot_metadata_status, snapshot_observed_at: $snapshot_observed_at, code_fingerprint: code_fingerprint }"
        } else {
            "{ source_event: source_event, channel_id: channel_id, received_at: received_at, joins_24h: $join_count }"
        };
        let permissions = if permission_restricted {
            "\"32\""
        } else {
            "null"
        };
        format!(
            r#"DEFINE API OVERWRITE "/ivw" FOR post PERMISSIONS NONE THEN {{
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Invitation Watch is available only inside its Discord server.");
    END;
    LET $guild_id = $request.context.guild_id;
    LET $counts = SELECT count() AS count FROM join_observation
        WHERE guild_id = $guild_id AND received_at >= time::now() - 24h GROUP ALL;
    LET $join_count = $counts[0].count ?? 0;
    LET $snapshots = SELECT * FROM invite_snapshot
        WHERE guild_id = $guild_id ORDER BY observed_at DESC LIMIT 1;
    LET $latest = $snapshots[0] ?? NONE;
    LET $snapshot_access_state = IF !$latest {{
        "not sampled yet"
    }} ELSE {{
        $latest.access_state
    }};
    LET $snapshot_invite_count = IF !$latest OR $latest.invite_count = NONE {{
        "unknown"
    }} ELSE {{
        <string>$latest.invite_count
    }};
    LET $snapshot_metadata_status = IF !$latest {{
        "unknown"
    }} ELSE IF $latest.access_state = "permission_missing" {{
        "permission missing — grant MANAGE_GUILD or VIEW_AUDIT_LOG"
    }} ELSE IF $latest.access_state = "guild_unavailable" {{
        "guild unavailable — check the configured guild"
    }} ELSE IF $latest.access_state = "metadata_partial" {{
        "partial — MANAGE_GUILD includes Invite Metadata"
    }} ELSE IF $latest.access_state = "empty" {{
        "empty list — permission tier unknown"
    }} ELSE IF $latest.metadata_complete = true {{
        "complete"
    }} ELSE {{
        "partial — MANAGE_GUILD includes Invite Metadata"
    }};
    LET $snapshot_freshness = IF !$latest {{
        "not sampled yet"
    }} ELSE IF $latest.observed_at < time::now() - 30m {{
        "stale"
    }} ELSE {{
        "recent"
    }};
    LET $snapshot_observed_at = IF !$latest {{
        "not observed"
    }} ELSE {{
        <string>$latest.observed_at
    }};
    LET $events = SELECT VALUE {projection} FROM invite_observation
        WHERE guild_id = $guild_id ORDER BY received_at DESC LIMIT 10;
    LET $summary = [{{
        source_event: "24-hour join summary",
        channel_id: "",
        received_at: "",
        joins_24h: $join_count,
        snapshot_access_state: $snapshot_access_state,
        snapshot_invite_count: $snapshot_invite_count,
        snapshot_metadata_status: $snapshot_metadata_status,
        snapshot_freshness: $snapshot_freshness,
        snapshot_observed_at: $snapshot_observed_at
    }}];
    LET $rows = array::concat($summary, $events);
    RETURN fn::distime::render("invitation_watch", $rows);
}};
RETURN fn::distime::declare::command({{
    id: "ivw",
    description: "Inspect invitation signals and the latest invite snapshot",
    options: [],
    default_member_permissions: {permissions},
    middleware: fn::distime::build::middleware({{ defer: "{defer}" }})
}});"#
        )
    }

    fn write_invitation_watch_project(
        root: &Path,
        defer: &str,
        expose_fingerprint: bool,
        permission_restricted: bool,
    ) {
        for directory in ["migrations", "events", "views", "commands", "jobs"] {
            fs::create_dir_all(root.join(directory))
                .expect("Invitation Watch feature directory should be created");
        }
        fs::write(
            root.join("migrations/V4__invitation_watch.surql"),
            invitation_migration(),
        )
        .expect("Invitation Watch migration should be written");
        fs::write(
            root.join("migrations/V7__invitation_snapshots.surql"),
            invitation_snapshot_migration_source(),
        )
        .expect("Invitation Watch snapshot migration should be written");
        fs::write(
            root.join("jobs/invitation_watch_snapshot.surql"),
            invitation_snapshot_job_source(),
        )
        .expect("Invitation Watch snapshot job should be written");
        for (event, api, id) in [
            ("invite_create", "/ivc", "ivc"),
            ("invite_delete", "/ind", "ind"),
            ("guild_member_add", "/joi", "joi"),
        ] {
            fs::write(
                root.join(format!("events/{event}.surql")),
                invitation_event_source(event, api, id, true),
            )
            .expect("Invitation Watch event should be written");
        }
        fs::write(
            root.join("views/invitation_watch.surql"),
            invitation_watch_view_source(),
        )
        .expect("Invitation Watch view should be written");
        fs::write(
            root.join("commands/invitation_watch.surql"),
            invitation_watch_command_source(defer, expose_fingerprint, permission_restricted),
        )
        .expect("Invitation Watch command should be written");
    }

    #[tokio::test]
    async fn invitation_watch_view_renders_only_safe_fields_and_a_distinct_summary() {
        let root = temporary_root();
        fs::create_dir_all(root.join("views")).expect("views directory should be created");
        fs::write(
            root.join("views/invitation_watch.surql"),
            invitation_watch_view_source(),
        )
        .expect("Invitation Watch view should be written");
        let objective = project_objective(
            "invitation-watch-view",
            "invitation_watch_view",
            serde_json::json!({ "name": "invitation_watch" }),
        );
        check(&root, &objective)
            .await
            .expect("the view should render its evidence without private values");

        fs::write(
            root.join("views/invitation_watch.surql"),
            r#"RETURN fn::distime::declare::view({
    id: "iv1",
    type: "container",
    components: [
        { type: "text_display", content: "{code_fingerprint}", each: true }
    ]
});"#,
        )
        .expect("unsafe Invitation Watch view should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("the view must not interpolate a private fingerprint");
        assert!(
            error.to_string().contains("private invite or member value"),
            "unexpected unsafe-view error: {error}"
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn invitation_watch_command_executes_aggregate_bounded_projection_and_ephemeral_contract()
    {
        let root = temporary_root();
        write_invitation_watch_project(&root, "ephemeral", false, true);
        let objective = project_objective(
            "invitation-watch-command",
            "invitation_watch_command",
            serde_json::json!({
                "id": "ivw",
                "command_name": "invitation_watch",
                "view": "invitation_watch",
                "invite_table": "invite_observation",
                "join_table": "join_observation",
                "snapshot_table": "invite_snapshot"
            }),
        );
        check(&root, &objective)
            .await
            .expect("a correct private, bounded Invitation Watch command should verify");

        write_invitation_watch_project(&root, "public", false, true);
        let error = check(&root, &objective)
            .await
            .expect_err("a public Invitation Watch command must not verify");
        assert!(
            error.to_string().contains("does not defer ephemerally"),
            "unexpected public-command error: {error}"
        );

        write_invitation_watch_project(&root, "ephemeral", false, false);
        let error = check(&root, &objective)
            .await
            .expect_err("an unrestricted operator command must not verify");
        assert!(
            error
                .to_string()
                .contains("no explicit Discord operator permission restriction"),
            "unexpected unrestricted-command error: {error}"
        );

        write_invitation_watch_project(&root, "ephemeral", true, true);
        let error = check(&root, &objective)
            .await
            .expect_err("a command that projects fingerprints must not verify");
        assert!(
            error.to_string().contains("internal or private fields"),
            "unexpected unsafe-command error: {error}"
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn invitation_snapshot_objective() -> Objective {
        project_objective(
            "build-invitation-snapshot-job",
            "invitation_snapshot_job",
            serde_json::json!({
                "migration": "V7__invitation_snapshots.surql",
                "snapshot_table": "invite_snapshot",
                "entry_table": "invite_use_snapshot",
                "job": "invitation_watch_snapshot",
                "capability": "discord.guild_invites.read"
            }),
        )
    }

    #[tokio::test]
    async fn invitation_snapshot_job_preserves_permission_and_metadata_coverage_states() {
        let root = temporary_root();
        write_invitation_watch_project(&root, "ephemeral", false, true);
        check(&root, &invitation_snapshot_objective())
            .await
            .expect("the real snapshot job should preserve available, permission, and partial metadata states");
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn incident_ledger_objective() -> Objective {
        Objective {
            id: "create-incident-ledger-schema".into(),
            title: "Give investigations a place to preserve provenance".into(),
            instructions: "Create strict case and source-reference tables.".into(),
            hints: Vec::new(),
            check: ObjectiveCheck {
                kind: "incident_ledger_schema".into(),
                config: serde_json::json!({
                    "migration": "V5__incident_ledger.surql",
                    "case_table": "watch_incident",
                    "evidence_table": "incident_evidence",
                    "case_index": "watch_incident_case_id",
                    "evidence_index": "incident_evidence_source_unique"
                }),
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
    }

    fn incident_ledger_migration() -> &'static str {
        r#"DEFINE TABLE OVERWRITE watch_incident SCHEMAFULL;
DEFINE FIELD OVERWRITE case_id ON watch_incident TYPE string;
DEFINE FIELD OVERWRITE guild_id ON watch_incident TYPE distime_snowflake;
DEFINE FIELD OVERWRITE title ON watch_incident TYPE string;
DEFINE FIELD OVERWRITE status ON watch_incident TYPE string ASSERT $value = 'open' OR $value = 'review' OR $value = 'closed';
DEFINE FIELD OVERWRITE created_at ON watch_incident TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE updated_at ON watch_incident TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE watch_incident_case_id ON watch_incident FIELDS case_id UNIQUE;

DEFINE TABLE OVERWRITE incident_evidence SCHEMAFULL;
DEFINE FIELD OVERWRITE case_id ON incident_evidence TYPE string;
DEFINE FIELD OVERWRITE source_kind ON incident_evidence TYPE string ASSERT $value = 'audit' OR $value = 'automod' OR $value = 'invite';
DEFINE FIELD OVERWRITE source_record_id ON incident_evidence TYPE string;
DEFINE FIELD OVERWRITE relationship ON incident_evidence TYPE string ASSERT $value = 'context' OR $value = 'corroborates' OR $value = 'contradicts' OR $value = 'hypothesis';
DEFINE FIELD OVERWRITE confidence ON incident_evidence TYPE string ASSERT $value = 'unassessed' OR $value = 'low' OR $value = 'medium' OR $value = 'high';
DEFINE FIELD OVERWRITE note ON incident_evidence TYPE string;
DEFINE FIELD OVERWRITE source_observed_at ON incident_evidence TYPE datetime;
DEFINE FIELD OVERWRITE linked_at ON incident_evidence TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE incident_evidence_source_unique ON incident_evidence FIELDS case_id, source_kind, source_record_id UNIQUE;"#
    }

    #[tokio::test]
    async fn incident_ledger_schema_preserves_references_without_copying_source_data() {
        let root = temporary_root();
        let migrations = root.join("migrations");
        let commands = root.join("commands");
        fs::create_dir_all(&migrations).expect("migration directory should be created");
        fs::create_dir_all(&commands).expect("command directory should be created");
        fs::write(
            commands.join("probe.surql"),
            r#"DEFINE API OVERWRITE "/prb" FOR post PERMISSIONS NONE THEN {
    RETURN fn::distime::none();
};
RETURN fn::distime::declare::command({
    id: "prb",
    description: "Verify the project",
    options: []
});"#,
        )
        .expect("project probe command should be written");
        let migration_path = migrations.join("V5__incident_ledger.surql");
        fs::write(&migration_path, incident_ledger_migration())
            .expect("Incident Ledger migration should be written");

        let objective = incident_ledger_objective();
        check(&root, &objective)
            .await
            .expect("strict Incident Ledger schema should satisfy the objective");

        let missing_unique_index = incident_ledger_migration().replace(
            "DEFINE INDEX OVERWRITE incident_evidence_source_unique ON incident_evidence FIELDS case_id, source_kind, source_record_id UNIQUE;",
            "",
        );
        fs::write(&migration_path, missing_unique_index)
            .expect("migration without evidence uniqueness should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("duplicate source links must not be allowed");
        assert!(
            error
                .to_string()
                .contains("missing unique index 'incident_evidence_source_unique'"),
            "unexpected missing-index error: {error}"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn incident_ledger_view_renders_case_links_without_source_payloads() {
        let root = temporary_root();
        for directory in ["commands", "views"] {
            fs::create_dir_all(root.join(directory))
                .expect("project feature directory should be created");
        }
        fs::write(
            root.join("commands/probe.surql"),
            r#"DEFINE API OVERWRITE "/prb" FOR post PERMISSIONS NONE THEN {
    RETURN fn::distime::none();
};
RETURN fn::distime::declare::command({
    id: "prb",
    description: "Verify the project",
    options: []
});"#,
        )
        .expect("project probe command should be written");
        fs::write(
            root.join("views/incident_ledger.surql"),
            incident_ledger_feature_view_source(),
        )
        .expect("Incident Ledger view should be written");

        let objective = project_objective(
            "incident-ledger-view",
            "incident_ledger_view",
            serde_json::json!({ "name": "incident_ledger" }),
        );
        check(&root, &objective)
            .await
            .expect("the Incident Ledger view should render safe case and source-link fields");

        fs::write(
            root.join("views/incident_ledger.surql"),
            r#"RETURN fn::distime::declare::view({
    id: "ilv",
    type: "container",
    components: [
        { type: "text_display", content: "{code_fingerprint}", each: true }
    ]
});"#,
        )
        .expect("unsafe Incident Ledger view should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("the Incident Ledger view must not render fingerprints");
        assert!(
            error
                .to_string()
                .contains("observer payload or member identity"),
            "unexpected unsafe view error: {error}"
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn incident_ledger_feature_command_source() -> &'static str {
        r##"DEFINE API OVERWRITE "/ino/:title<string>" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Incident cases can only be opened inside a Discord server.");
    END;
    LET $case_id = <string>rand::uuid::v4();
    CREATE type::record("watch_incident", $case_id) SET
        case_id = $case_id,
        guild_id = $request.context.guild_id,
        title = $request.params.title,
        status = "open";
    RETURN fn::distime::reply({
        content: "Opened incident " + $case_id + ": " + $request.params.title,
        ephemeral: true
    });
};

DEFINE API OVERWRITE "/inl/:case_id<string>/:source_kind<string>/:source_record_id<string>/:relationship<string>/:confidence<string>/:note<string>" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Incident cases can only be changed inside a Discord server.");
    END;

    LET $case = (SELECT VALUE case_id FROM watch_incident
        WHERE case_id = $request.params.case_id
          AND guild_id = $request.context.guild_id
        LIMIT 1)[0];
    IF $case IS NONE THEN
        RETURN fn::distime::deny(404, "That case does not exist in this server.");
    END;

    LET $audit = SELECT VALUE {
        source_kind: "audit",
        guild_id: guild_id,
        source_observed_at: received_at
    } FROM guild_audit_entry
      WHERE <string>discord_id = $request.params.source_record_id
        AND $request.params.source_kind = "audit";
    LET $automod = SELECT VALUE {
        source_kind: "automod",
        guild_id: guild_id,
        source_observed_at: received_at
    } FROM automod_execution
      WHERE delivery_id = $request.params.source_record_id
        AND $request.params.source_kind = "automod";
    LET $invites = SELECT VALUE {
        source_kind: "invite",
        guild_id: guild_id,
        source_observed_at: received_at
    } FROM invite_observation
      WHERE delivery_id = $request.params.source_record_id
        AND $request.params.source_kind = "invite";
    LET $sources = array::concat($audit, $automod, $invites);
    LET $source = $sources[0];
    IF $source IS NONE THEN
        RETURN fn::distime::deny(404, "That source record is not available in this server.");
    END;
    IF $source.guild_id != $request.context.guild_id THEN
        RETURN fn::distime::deny(404, "That source record is not available in this server.");
    END;

    LET $existing = (SELECT VALUE id FROM incident_evidence
        WHERE case_id = $request.params.case_id
          AND source_kind = $request.params.source_kind
          AND source_record_id = $request.params.source_record_id
        LIMIT 1)[0];
    IF $existing IS NOT NONE THEN
        RETURN fn::distime::reply({
            content: "That source is already attached to this case.",
            ephemeral: true
        });
    END;

    LET $evidence_id = crypto::sha256(
        $request.params.case_id + ":" +
        $request.params.source_kind + ":" +
        $request.params.source_record_id
    );
    INSERT IGNORE INTO incident_evidence {
        id: type::record("incident_evidence", $evidence_id),
        case_id: $request.params.case_id,
        source_kind: $request.params.source_kind,
        source_record_id: $request.params.source_record_id,
        relationship: $request.params.relationship,
        confidence: $request.params.confidence,
        note: $request.params.note,
        source_observed_at: $source.source_observed_at,
        linked_at: time::now()
    };
    RETURN fn::distime::reply({
        content: "Attached " + $request.params.source_kind + " evidence to case " + $request.params.case_id + ".",
        ephemeral: true
    });
};

DEFINE API OVERWRITE "/inr/:case_id<string>" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Incident cases can only be reviewed inside a Discord server.");
    END;
    LET $case = (SELECT * FROM watch_incident
        WHERE case_id = $request.params.case_id
          AND guild_id = $request.context.guild_id
        LIMIT 1)[0];
    IF $case IS NONE THEN
        RETURN fn::distime::deny(404, "That case does not exist in this server.");
    END;

    LET $evidence = SELECT VALUE {
        case_title: $case.title,
        case_status: $case.status,
        source_kind: source_kind,
        source_record_id: source_record_id,
        relationship: relationship,
        confidence: confidence,
        note: note,
        source_observed_at: source_observed_at,
        linked_at: linked_at
    } FROM incident_evidence
      WHERE case_id = $case.case_id
      ORDER BY source_observed_at ASC, linked_at ASC;
    LET $summary = [{
        case_title: $case.title,
        case_status: $case.status,
        source_kind: "case overview",
        source_record_id: $case.case_id,
        relationship: "investigation",
        confidence: "unassessed",
        note: "Original evidence remains in its observer table. This file records the investigation's links, not a verdict.",
        source_observed_at: $case.created_at,
        linked_at: $case.created_at
    }];
    LET $rows = array::concat($summary, $evidence);
    RETURN fn::distime::render("incident_ledger", $rows);
};

DEFINE API OVERWRITE "/ins/:case_id<string>/:status<string>" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "Incident cases can only be changed inside a Discord server.");
    END;
    IF $request.params.status NOT IN ["open", "review", "closed"] THEN
        RETURN fn::distime::deny(400, "Choose open, review, or closed.");
    END;
    LET $updated = UPDATE watch_incident
        SET status = $request.params.status, updated_at = time::now()
        WHERE case_id = $request.params.case_id
          AND guild_id = $request.context.guild_id
        RETURN AFTER;
    IF array::len($updated) = 0 THEN
        RETURN fn::distime::deny(404, "That case does not exist in this server.");
    END;
    RETURN fn::distime::reply({
        content: "Case " + $request.params.case_id + " is now " + $request.params.status + ".",
        ephemeral: true
    });
};

RETURN fn::distime::declare::command({
    id: "inc",
    description: "Open and review evidence-backed incident cases",
    default_member_permissions: "32",
    options: [
        {
            name: "open",
            type: "subcommand",
            description: "Open a new case",
            id: "ino",
            middleware: fn::distime::build::middleware({ defer: "ephemeral" }),
            options: [
                { name: "title", description: "A short, neutral case title", type: "string", required: true, max_length: 100 }
            ]
        },
        {
            name: "link",
            type: "subcommand",
            description: "Attach an existing observer record",
            id: "inl",
            middleware: fn::distime::build::middleware({ defer: "ephemeral" }),
            options: [
                { name: "case_id", description: "The case to update", type: "string", required: true },
                { name: "source_kind", description: "Which observer owns the source", type: "string", required: true, choices: [
                    { name: "Audit Chronicle", value: "audit" },
                    { name: "AutoMod Observatory", value: "automod" },
                    { name: "Invitation Watch", value: "invite" }
                ] },
                { name: "source_record_id", description: "The source's existing record ID", type: "string", required: true },
                { name: "relationship", description: "Why this source is attached", type: "string", required: true, choices: [
                    { name: "Context", value: "context" },
                    { name: "Corroborates", value: "corroborates" },
                    { name: "Contradicts", value: "contradicts" },
                    { name: "Hypothesis", value: "hypothesis" }
                ] },
                { name: "confidence", description: "How strongly the link is supported", type: "string", required: true, choices: [
                    { name: "Unassessed", value: "unassessed" },
                    { name: "Low", value: "low" },
                    { name: "Medium", value: "medium" },
                    { name: "High", value: "high" }
                ] },
                { name: "note", description: "Why this record matters (not a verdict)", type: "string", required: true, max_length: 500 }
            ]
        },
        {
            name: "review",
            type: "subcommand",
            description: "Read a case and its source timeline",
            id: "inr",
            middleware: fn::distime::build::middleware({ defer: "ephemeral" }),
            options: [
                { name: "case_id", description: "The case to review", type: "string", required: true }
            ]
        },
        {
            name: "status",
            type: "subcommand",
            description: "Change a case's review status",
            id: "ins",
            middleware: fn::distime::build::middleware({ defer: "ephemeral" }),
            options: [
                { name: "case_id", description: "The case to update", type: "string", required: true },
                { name: "status", description: "The new case status", type: "string", required: true, choices: [
                    { name: "Open", value: "open" },
                    { name: "Review", value: "review" },
                    { name: "Closed", value: "closed" }
                ] }
            ]
        }
    ]
});"##
    }

    fn incident_ledger_feature_view_source() -> &'static str {
        r###"RETURN fn::distime::declare::view({
    id: "ilv",
    type: "container",
    components: [
        { type: "text_display", content: "## Incident — {case_title}\n**Status:** {case_status}" },
        { type: "text_display", content: "**{source_kind}** · {source_record_id}\n**Relationship:** {relationship} · **Confidence:** {confidence}\n{note}\nObserved: {source_observed_at} · Linked: {linked_at}", each: true }
    ],
    empty: "No incident cases are available in this server."
});"###
    }

    fn incident_ledger_source_fixture_migration() -> &'static str {
        r##"DEFINE TABLE OVERWRITE guild_audit_entry SCHEMAFULL;
DEFINE FIELD OVERWRITE discord_id ON guild_audit_entry TYPE distime_snowflake;
DEFINE FIELD OVERWRITE guild_id ON guild_audit_entry TYPE distime_snowflake;
DEFINE FIELD OVERWRITE action_type ON guild_audit_entry TYPE int;
DEFINE FIELD OVERWRITE source_event ON guild_audit_entry TYPE string;
DEFINE FIELD OVERWRITE payload ON guild_audit_entry TYPE object FLEXIBLE;
DEFINE FIELD OVERWRITE received_at ON guild_audit_entry TYPE datetime;

DEFINE TABLE OVERWRITE automod_execution SCHEMAFULL;
DEFINE FIELD OVERWRITE delivery_id ON automod_execution TYPE string;
DEFINE FIELD OVERWRITE guild_id ON automod_execution TYPE distime_snowflake;
DEFINE FIELD OVERWRITE user_id ON automod_execution TYPE distime_user_id;
DEFINE FIELD OVERWRITE rule_id ON automod_execution TYPE distime_snowflake;
DEFINE FIELD OVERWRITE rule_trigger_type ON automod_execution TYPE int;
DEFINE FIELD OVERWRITE action_type ON automod_execution TYPE int;
DEFINE FIELD OVERWRITE source_event ON automod_execution TYPE string;
DEFINE FIELD OVERWRITE received_at ON automod_execution TYPE datetime;
DEFINE INDEX OVERWRITE automod_execution_delivery ON automod_execution FIELDS delivery_id UNIQUE;

DEFINE TABLE OVERWRITE invite_observation SCHEMAFULL;
DEFINE FIELD OVERWRITE delivery_id ON invite_observation TYPE string;
DEFINE FIELD OVERWRITE guild_id ON invite_observation TYPE distime_snowflake;
DEFINE FIELD OVERWRITE channel_id ON invite_observation TYPE distime_snowflake;
DEFINE FIELD OVERWRITE code_fingerprint ON invite_observation TYPE option<string>;
DEFINE FIELD OVERWRITE source_event ON invite_observation TYPE string;
DEFINE FIELD OVERWRITE received_at ON invite_observation TYPE datetime;
DEFINE INDEX OVERWRITE invite_observation_delivery ON invite_observation FIELDS delivery_id UNIQUE;"##
    }

    #[tokio::test]
    async fn incident_ledger_operator_workflow_is_private_guild_scoped_and_provenance_preserving() {
        let root = temporary_root();
        for directory in ["migrations", "commands", "views"] {
            fs::create_dir_all(root.join(directory))
                .expect("Incident Ledger workflow directory should be created");
        }
        fs::write(
            root.join("migrations/V1__observer_source_fixtures.surql"),
            incident_ledger_source_fixture_migration(),
        )
        .expect("observer fixture migration should be written");
        fs::write(
            root.join("migrations/V5__incident_ledger.surql"),
            incident_ledger_migration(),
        )
        .expect("Incident Ledger migration should be written");
        fs::write(
            root.join("commands/incident.surql"),
            incident_ledger_feature_command_source(),
        )
        .expect("Incident Ledger command feature should be written");
        fs::write(
            root.join("views/incident_ledger.surql"),
            incident_ledger_feature_view_source(),
        )
        .expect("Incident Ledger view feature should be written");

        let objective = project_objective(
            "incident-ledger-operator-workflow",
            "incident_ledger_command",
            serde_json::json!({
                "command_name": "incident",
                "view": "incident_ledger",
                "case_table": "watch_incident",
                "evidence_table": "incident_evidence"
            }),
        );
        check(&root, &objective)
            .await
            .expect("the full Incident Ledger operator workflow should satisfy its contract");
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    fn watchtower_migration_source() -> &'static str {
        r##"DEFINE TABLE OVERWRITE watchtower_sample SCHEMAFULL;
DEFINE FIELD OVERWRITE sample_id ON watchtower_sample TYPE string;
DEFINE FIELD OVERWRITE guild_id ON watchtower_sample TYPE distime_snowflake;
DEFINE FIELD OVERWRITE sampled_at ON watchtower_sample TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE inbox_pending ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE inbox_running ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE inbox_retrying ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE inbox_dead ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE inbox_last_received_at ON watchtower_sample TYPE option<datetime>;
DEFINE FIELD OVERWRITE outbox_pending ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE outbox_running ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE outbox_retrying ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE outbox_dead ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE outbox_last_delivered_at ON watchtower_sample TYPE option<datetime>;
DEFINE FIELD OVERWRITE scheduled_pending ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE scheduled_retrying ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE scheduled_dead ON watchtower_sample TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE scheduled_last_completed_at ON watchtower_sample TYPE option<datetime>;
DEFINE INDEX OVERWRITE watchtower_sample_id ON watchtower_sample FIELDS sample_id UNIQUE;
DEFINE INDEX OVERWRITE watchtower_sample_recent ON watchtower_sample FIELDS guild_id, sampled_at;"##
    }

    fn watchtower_job_source() -> &'static str {
        r##"DEFINE API OVERWRITE "/wts" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "The Watchtower needs a Discord guild context.");
    END;
    LET $system = $request.context.system;
    LET $inbox_pending = (SELECT count() AS total FROM distime_event_deliveries WHERE system = $system AND state = "pending" GROUP ALL)[0].total ?? 0;
    LET $inbox_running = (SELECT count() AS total FROM distime_event_deliveries WHERE system = $system AND state = "running" GROUP ALL)[0].total ?? 0;
    LET $inbox_retrying = (SELECT count() AS total FROM distime_event_deliveries WHERE system = $system AND state = "retry_wait" GROUP ALL)[0].total ?? 0;
    LET $inbox_dead = (SELECT count() AS total FROM distime_event_deliveries WHERE system = $system AND state = "dead" GROUP ALL)[0].total ?? 0;
    LET $inbox_last = (SELECT VALUE created_at FROM distime_event_deliveries WHERE system = $system ORDER BY created_at DESC LIMIT 1)[0] ?? NONE;

    LET $outbox_pending = (SELECT count() AS total FROM distime_outbox WHERE state = "pending" GROUP ALL)[0].total ?? 0;
    LET $outbox_running = (SELECT count() AS total FROM distime_outbox WHERE state = "running" GROUP ALL)[0].total ?? 0;
    LET $outbox_retrying = (SELECT count() AS total FROM distime_outbox WHERE state = "retry_wait" GROUP ALL)[0].total ?? 0;
    LET $outbox_dead = (SELECT count() AS total FROM distime_outbox WHERE state = "dead" GROUP ALL)[0].total ?? 0;
    LET $outbox_last = (SELECT VALUE delivered_at FROM distime_outbox WHERE state = "done" AND delivered_at IS NOT NONE ORDER BY delivered_at DESC LIMIT 1)[0] ?? NONE;

    LET $scheduled_pending = (SELECT count() AS total FROM distime_scheduled WHERE system = $system AND state = "pending" AND attempts = 0 GROUP ALL)[0].total ?? 0;
    LET $scheduled_retrying = (SELECT count() AS total FROM distime_scheduled WHERE system = $system AND state = "pending" AND attempts > 0 GROUP ALL)[0].total ?? 0;
    LET $scheduled_dead = (SELECT count() AS total FROM distime_scheduled WHERE system = $system AND state = "dead" GROUP ALL)[0].total ?? 0;
    LET $scheduled_last = (SELECT VALUE completed_at FROM distime_scheduled WHERE system = $system AND state = "done" AND completed_at IS NOT NONE ORDER BY completed_at DESC LIMIT 1)[0] ?? NONE;

    LET $sample_id = <string>rand::uuid::v4();
    CREATE type::record("watchtower_sample", $sample_id) SET
        sample_id = $sample_id,
        guild_id = $request.context.guild_id,
        sampled_at = time::now(),
        inbox_pending = $inbox_pending,
        inbox_running = $inbox_running,
        inbox_retrying = $inbox_retrying,
        inbox_dead = $inbox_dead,
        inbox_last_received_at = $inbox_last,
        outbox_pending = $outbox_pending,
        outbox_running = $outbox_running,
        outbox_retrying = $outbox_retrying,
        outbox_dead = $outbox_dead,
        outbox_last_delivered_at = $outbox_last,
        scheduled_pending = $scheduled_pending,
        scheduled_retrying = $scheduled_retrying,
        scheduled_dead = $scheduled_dead,
        scheduled_last_completed_at = $scheduled_last;
    DELETE watchtower_sample
        WHERE guild_id = $request.context.guild_id
          AND sampled_at < time::now() - 7d;
    RETURN fn::distime::none();
};

RETURN fn::distime::declare::job({ id: "wts", cron: "*/5 * * * *" });"##
    }

    fn watchtower_view_source() -> &'static str {
        r###"RETURN fn::distime::declare::view({
    id: "wtv",
    type: "container",
    components: [
        { type: "text_display", content: "## Lantern Watchtower\n**Snapshot:** {snapshot_status} · **Sampled:** {sampled_at}" },
        { type: "text_display", content: "**{report_label}**\n{summary}\nLast activity: {last_activity}\n{note}", each: true }
    ],
    empty: "No Watchtower sample is available yet."
});"###
    }

    fn watchtower_command_source() -> &'static str {
        r##"DEFINE API OVERWRITE "/wtr" FOR post PERMISSIONS NONE THEN {
    IF !$request.context.guild_id THEN
        RETURN fn::distime::deny(403, "The Watchtower is available only inside its Discord server.");
    END;
    LET $latest = (SELECT * FROM watchtower_sample
        WHERE guild_id = $request.context.guild_id
        ORDER BY sampled_at DESC
        LIMIT 1)[0];
    IF $latest IS NONE THEN
        RETURN fn::distime::render("watchtower", [{
            snapshot_status: "Not sampled yet",
            sampled_at: "Not available",
            report_label: "Snapshot unavailable",
            summary: "No successful five-minute snapshot has been recorded. The queue counts are unknown, not zero.",
            last_activity: "Not observed",
            note: "Wait for the scheduled snapshot job; the panel will remain explicit about this coverage gap."
        }]);
    END;

    LET $snapshot_status = IF $latest.sampled_at < time::now() - 15m THEN "Stale" ELSE "Recent" END;
    LET $sampled_at = <string>$latest.sampled_at;
    LET $last_event = IF $latest.inbox_last_received_at IS NONE THEN "Not yet observed" ELSE <string>$latest.inbox_last_received_at END;
    LET $last_outbox = IF $latest.outbox_last_delivered_at IS NONE THEN "No successful delivery recorded" ELSE <string>$latest.outbox_last_delivered_at END;
    LET $last_scheduled = IF $latest.scheduled_last_completed_at IS NONE THEN "No completed one-shot recorded" ELSE <string>$latest.scheduled_last_completed_at END;
    LET $rows = [
        {
            snapshot_status: $snapshot_status,
            sampled_at: $sampled_at,
            report_label: "Event inbox",
            summary: "Pending " + <string>$latest.inbox_pending + " · Running " + <string>$latest.inbox_running + " · Retrying " + <string>$latest.inbox_retrying + " · Dead " + <string>$latest.inbox_dead,
            last_activity: $last_event,
            note: "Dead letters are durable failed receipts. Completed receipts discard their original event payload."
        },
        {
            snapshot_status: $snapshot_status,
            sampled_at: $sampled_at,
            report_label: "Transactional outbox",
            summary: "Pending " + <string>$latest.outbox_pending + " · Running " + <string>$latest.outbox_running + " · Retrying " + <string>$latest.outbox_retrying + " · Dead " + <string>$latest.outbox_dead,
            last_activity: $last_outbox,
            note: "The outbox is application-wide for this one-guild application; payloads and internal error strings are intentionally excluded."
        },
        {
            snapshot_status: $snapshot_status,
            sampled_at: $sampled_at,
            report_label: "Durable one-shot schedules",
            summary: "Pending " + <string>$latest.scheduled_pending + " · Retrying " + <string>$latest.scheduled_retrying + " · Dead " + <string>$latest.scheduled_dead,
            last_activity: $last_scheduled,
            note: "The durable one-shot table does not persist a running state."
        },
        {
            snapshot_status: $snapshot_status,
            sampled_at: $sampled_at,
            report_label: "Known coverage gaps",
            summary: "Recurring scheduler runtime state and live Gateway connectivity are not measured here.",
            last_activity: "Not observable from project SQL",
            note: "Discord intents and guild permissions must be checked in Discord; missing event receipts do not prove that no event occurred."
        }
    ];
    RETURN fn::distime::render("watchtower", $rows);
};

RETURN fn::distime::declare::command({
    id: "wtr",
    description: "Inspect the Lantern Watchtower",
    default_member_permissions: "32",
    options: [],
    middleware: fn::distime::build::middleware({ defer: "ephemeral" })
});"##
    }

    /// Materialise the complete first-party Watch fixture used by the assembly
    /// acceptance test. These are the same feature sources exercised by the
    /// individual behavioral objective tests above.
    pub(crate) fn write_complete_watch_project(root: &Path) {
        for directory in ["migrations", "events", "commands", "views", "jobs"] {
            fs::create_dir_all(root.join(directory))
                .expect("Watch fixture directories should be created");
        }

        fs::write(
            root.join("migrations/V2__audit_chronicle.surql"),
            audit_migration(),
        )
        .expect("Audit Chronicle migration should be written");
        fs::write(
            root.join("migrations/V3__automod_observatory.surql"),
            automod_migration(),
        )
        .expect("AutoMod Observatory migration should be written");
        fs::write(
            root.join("migrations/V4__invitation_watch.surql"),
            invitation_migration(),
        )
        .expect("Invitation Watch migration should be written");
        fs::write(
            root.join("migrations/V5__incident_ledger.surql"),
            incident_ledger_migration(),
        )
        .expect("Incident Ledger migration should be written");
        fs::write(
            root.join("migrations/V6__watchtower.surql"),
            watchtower_migration_source(),
        )
        .expect("Watchtower migration should be written");
        fs::write(
            root.join("migrations/V7__invitation_snapshots.surql"),
            invitation_snapshot_migration_source(),
        )
        .expect("Invitation Watch snapshot migration should be written");

        fs::write(
            root.join("events/guild_audit_log_entry_create.surql"),
            audit_event_source(true),
        )
        .expect("Audit Chronicle event should be written");
        fs::write(
            root.join("events/auto_moderation_action_execution.surql"),
            automod_event_source(true),
        )
        .expect("AutoMod event should be written");
        for (event, api, id) in [
            ("invite_create", "/ivc", "ivc"),
            ("invite_delete", "/ind", "ind"),
            ("guild_member_add", "/joi", "joi"),
        ] {
            fs::write(
                root.join(format!("events/{event}.surql")),
                invitation_event_source(event, api, id, true),
            )
            .expect("Invitation Watch event should be written");
        }

        fs::write(
            root.join("commands/audit.surql"),
            r#"DEFINE API OVERWRITE "/ach" FOR post PERMISSIONS NONE THEN {
    LET $rows = SELECT
        action_type,
        actor_id,
        target_id,
        reason,
        source_event,
        received_at
    FROM guild_audit_entry
    ORDER BY received_at DESC
    LIMIT 10;
    RETURN fn::distime::render("audit_chronicle", $rows);
};
RETURN fn::distime::declare::command({
    id: "ach",
    description: "Inspect the Audit Chronicle",
    default_member_permissions: "32",
    options: [],
    middleware: fn::distime::build::middleware({ defer: "ephemeral" })
});"#,
        )
        .expect("Audit Chronicle command should be written");
        fs::write(
            root.join("commands/automod.surql"),
            r#"DEFINE API OVERWRITE "/amc" FOR post PERMISSIONS NONE THEN {
    LET $rows = SELECT
        rule_id,
        user_id,
        rule_trigger_type,
        action_type,
        channel_id,
        message_id,
        alert_system_message_id,
        source_event,
        received_at
    FROM automod_execution
    ORDER BY received_at DESC
    LIMIT 10;
    RETURN fn::distime::render("automod_observatory", $rows);
};
RETURN fn::distime::declare::command({
    id: "amc",
    description: "Inspect the AutoMod Observatory",
    default_member_permissions: "32",
    options: [],
    middleware: fn::distime::build::middleware({ defer: "ephemeral" })
});"#,
        )
        .expect("AutoMod Observatory command should be written");
        fs::write(
            root.join("commands/invitation_watch.surql"),
            invitation_watch_command_source("ephemeral", false, true),
        )
        .expect("Invitation Watch command should be written");
        fs::write(
            root.join("commands/incident.surql"),
            incident_ledger_feature_command_source(),
        )
        .expect("Incident Ledger command should be written");
        fs::write(
            root.join("commands/watchtower.surql"),
            watchtower_command_source(),
        )
        .expect("Watchtower command should be written");

        fs::write(
            root.join("views/audit_chronicle.surql"),
            r###"RETURN fn::distime::declare::view({
    id: "acv",
    type: "container",
    components: [
        { type: "text_display", content: "## Audit Chronicle" },
        { type: "text_display", content: "**Action {action_type}** · {source_event}\nActor: {actor_id} · Target: {target_id}\n{reason}\nObserved: {received_at}", each: true }
    ],
    empty: "No audit entries have been observed yet."
});"###,
        ).expect("Audit Chronicle view should be written");
        fs::write(
            root.join("views/automod_observatory.surql"),
            r###"RETURN fn::distime::declare::view({
    id: "amv",
    type: "container",
    components: [
        { type: "text_display", content: "## AutoMod Observatory" },
        { type: "text_display", content: "**Rule {rule_id}** · trigger {rule_trigger_type} · action {action_type}\nMember: {user_id} · Channel: {channel_id}\nSource: {source_event} · Observed: {received_at}", each: true }
    ],
    empty: "No AutoMod executions have been observed yet."
});"###,
        ).expect("AutoMod Observatory view should be written");
        fs::write(
            root.join("views/invitation_watch.surql"),
            invitation_watch_view_source(),
        )
        .expect("Invitation Watch view should be written");
        fs::write(
            root.join("views/incident_ledger.surql"),
            incident_ledger_feature_view_source(),
        )
        .expect("Incident Ledger view should be written");
        fs::write(
            root.join("views/watchtower.surql"),
            watchtower_view_source(),
        )
        .expect("Watchtower view should be written");
        fs::write(
            root.join("jobs/watchtower_snapshot.surql"),
            watchtower_job_source(),
        )
        .expect("Watchtower snapshot job should be written");
        fs::write(
            root.join("jobs/invitation_watch_snapshot.surql"),
            invitation_snapshot_job_source(),
        )
        .expect("Invitation Watch snapshot job should be written");
    }

    #[tokio::test]
    async fn watchtower_samples_durable_work_without_exposing_payloads_or_unknown_health() {
        let root = temporary_root();
        for directory in ["migrations", "commands", "views", "jobs"] {
            fs::create_dir_all(root.join(directory))
                .expect("Watchtower feature directory should be created");
        }
        fs::write(
            root.join("migrations/V6__watchtower.surql"),
            watchtower_migration_source(),
        )
        .expect("Watchtower migration should be written");
        fs::write(
            root.join("jobs/watchtower_snapshot.surql"),
            watchtower_job_source(),
        )
        .expect("Watchtower snapshot job should be written");
        fs::write(
            root.join("views/watchtower.surql"),
            watchtower_view_source(),
        )
        .expect("Watchtower view should be written");
        fs::write(
            root.join("commands/watchtower.surql"),
            watchtower_command_source(),
        )
        .expect("Watchtower command should be written");

        let objective = project_objective(
            "build-watchtower",
            "watchtower_operational_view",
            serde_json::json!({
                "migration": "V6__watchtower.surql",
                "table": "watchtower_sample",
                "job": "watchtower_snapshot",
                "job_id": "wts",
                "command": "watchtower",
                "command_id": "wtr",
                "view": "watchtower"
            }),
        );
        check(&root, &objective)
            .await
            .expect("the Watchtower should report durable queue state and explicit coverage gaps");

        let unsafe_migration = format!(
            "{}\nDEFINE FIELD OVERWRITE last_error ON watchtower_sample TYPE option<string>;",
            watchtower_migration_source()
        );
        fs::write(
            root.join("migrations/V6__watchtower.surql"),
            unsafe_migration,
        )
        .expect("unsafe Watchtower migration should be written");
        let error = check(&root, &objective)
            .await
            .expect_err("the Watchtower schema must not store error strings");
        assert!(
            error
                .to_string()
                .contains("stores forbidden field 'last_error'"),
            "unexpected unsafe Watchtower schema error: {error}"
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

    /// Build one complete reference project that satisfies every bundled story
    /// objective, combining the early Guild features with the finished Watch.
    pub(crate) fn write_complete_story_project(root: &Path) {
        write_complete_watch_project(root);

        fs::write(
            root.join("migrations/V1__guild_ledger.surql"),
            "DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;\nDEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;\nDEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;\nDEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();\nDEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;",
        )
        .expect("Guild ledger migration should be written");
        fs::write(
            root.join("migrations/R__functions.surql"),
            r#"DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};"#,
        )
        .expect("shared balance function migration should be written");
        fs::write(
            root.join("commands/balance.surql"),
            r#"DEFINE API OVERWRITE "/bal" FOR post PERMISSIONS NONE THEN {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $request.context.user_id)[0];
    LET $gold = $member.gold ?? 0;
    RETURN fn::distime::reply({
        content: "Your guild balance is " + <string>$gold + " gold.",
        ephemeral: true
    });
};
RETURN fn::distime::declare::command({
    id: "bal",
    description: "Show the invoking member's guild balance",
    options: []
});"#,
        )
        .expect("member balance command should be written");
        fs::write(
            root.join("views/marketplace.surql"),
            r#"RETURN fn::distime::declare::view({
    id: "mkt",
    type: "container",
    components: [
        { type: "text_display", content: "## The Lantern Guild Marketplace" },
        { type: "text_display", content: "**{name}** — {price} gold", each: true }
    ],
    empty: "The stalls are quiet today."
});"#,
        )
        .expect("marketplace view should be written");
        fs::write(
            root.join("jobs/daily-report.surql"),
            r#"DEFINE API OVERWRITE "/job" FOR post PERMISSIONS NONE THEN {
    RETURN fn::distime::none();
};
RETURN fn::distime::declare::job({ id: "job", cron: "0 9 * * *" });"#,
        )
        .expect("quartermaster report job should be written");
    }

    #[tokio::test]
    async fn every_bundled_story_objective_verifies_against_one_complete_reference_project() {
        let root = temporary_root();
        write_complete_story_project(&root);

        let (story, _) =
            Story::bundled_with_simulation().expect("the bundled story should compile");
        assert_eq!(
            story.objectives.len(),
            20,
            "the reference project must account for every bundled objective"
        );

        for objective in &story.objectives {
            check(&root, objective).await.unwrap_or_else(|error| {
                panic!(
                    "bundled objective '{}' ({}) should verify against the complete reference project: {error:#?}",
                    objective.id, objective.check.kind
                )
            });
        }

        fs::remove_dir_all(root).expect("complete reference project should be removed");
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
