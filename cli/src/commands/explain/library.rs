use crate::components::ui;
use diagnostics::{Error, Result};

pub struct Topic {
    pub namespace: &'static str,
    pub slug: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub body: &'static str,
}

pub struct Diagnostic {
    pub code: &'static str,
    pub family: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub body: &'static str,
}

pub const TOPICS: &[Topic] = &[
    Topic {
        namespace: "concept",
        slug: "api",
        title: "SurrealDB APIs",
        summary: "Executable request handlers and the boundary between Discord routing and database execution.",
        body: include_str!("pages/api.md"),
    },
    Topic {
        namespace: "concept",
        slug: "function",
        title: "SurrealQL functions",
        summary: "Local, published, and standard-library functions; signatures are the contract.",
        body: include_str!("pages/function.md"),
    },
    Topic {
        namespace: "concept",
        slug: "type",
        title: "Types and contracts",
        summary: "Use SurrealDB types to make persisted data and function boundaries explicit.",
        body: include_str!("pages/type.md"),
    },
    Topic {
        namespace: "concept",
        slug: "migration",
        title: "Migrations",
        summary: "Versioned and repeatable schema evolution, immutability, and the migration ledger.",
        body: include_str!("pages/migration.md"),
    },
    Topic {
        namespace: "concept",
        slug: "execute",
        title: "Execution and transactions",
        summary: "How Distime invokes an API, interprets its response envelope, and commits or rolls back.",
        body: include_str!("pages/execute.md"),
    },
    Topic {
        namespace: "concept",
        slug: "render",
        title: "Rendering views",
        summary: "Turn data into Discord component payloads while keeping interactive state resolvable.",
        body: include_str!("pages/render.md"),
    },
    Topic {
        namespace: "std",
        slug: "core",
        title: "Standard library: response helpers",
        summary: "Tagged reply, render, modal, autocomplete, no-op, deny, and refuse responses.",
        body: include_str!("pages/std-core.md"),
    },
    Topic {
        namespace: "std",
        slug: "data",
        title: "Standard library: data helpers",
        summary: "Offset pagination, atomic counters, and Discord snowflake shape checks.",
        body: include_str!("pages/std-data.md"),
    },
    Topic {
        namespace: "std",
        slug: "audit",
        title: "Standard library: transactional audit",
        summary: "Business audit middleware that commits or rolls back with the API transaction.",
        body: include_str!("pages/std-audit.md"),
    },
    Topic {
        namespace: "std",
        slug: "declare",
        title: "Standard library: declarations",
        summary: "Pure typed command, view, Gateway event, and job declaration constructors.",
        body: include_str!("pages/std-declare.md"),
    },
    Topic {
        namespace: "std",
        slug: "types",
        title: "Standard library: semantic types",
        summary: "Discord ID aliases, effect unions, runtime contracts, and schema evolution.",
        body: include_str!("pages/std-types.md"),
    },
    Topic {
        namespace: "std",
        slug: "pagination",
        title: "Standard library: pagination",
        summary: "Offset pagination with rows, next/previous offsets, and total count.",
        body: include_str!("pages/std-pagination.md"),
    },
    Topic {
        namespace: "std",
        slug: "discord",
        title: "Standard library: Discord actions",
        summary: "Typed helpers that enqueue message, reaction, and moderation effects.",
        body: include_str!("pages/std-discord.md"),
    },
    Topic {
        namespace: "std",
        slug: "effects",
        title: "Standard library: durable effects",
        summary: "Transactional outbox records, idempotency keys, and scheduled jobs.",
        body: include_str!("pages/std-effects.md"),
    },
    Topic {
        namespace: "std",
        slug: "middleware",
        title: "Standard library: operational middleware",
        summary: "Rate shaping and idempotency middleware, separate from Discord authorization.",
        body: include_str!("pages/std-middleware.md"),
    },
    Topic {
        namespace: "std",
        slug: "formatting",
        title: "Standard library: formatting",
        summary: "Discord mentions, timestamps, Markdown escaping, code blocks, and truncation.",
        body: include_str!("pages/std-formatting.md"),
    },
];

pub const DIAGNOSTICS: &[Diagnostic] = &[
    Diagnostic {
        code: "DTM-1000",
        family: "DTM-1xxx · Project and source structure",
        title: "Several project problems were found",
        summary: "An aggregate report containing one or more individual diagnostics.",
        body: "Distime reports independent problems together so one validation pass can reveal more than the first failure. Read the related diagnostics beneath the aggregate report; each child has its own stable code and remediation. Fix the individual causes, then rerun the command that produced the report.",
    },
    Diagnostic {
        code: "DTM-1024",
        family: "DTM-1xxx · Project and source structure",
        title: "Project validation failed",
        summary: "A project-level path, ownership, naming, or configuration check failed.",
        body: "This is the general project-validation diagnostic emitted by Error::project. The message describes the failed invariant and the help text gives the expected correction. It commonly points to a missing or conflicting project resource, an invalid identifier, an unknown view, or a project-wide collision. Read the message rather than assuming every DTM-1024 has the same root cause.",
    },
    Diagnostic {
        code: "DTM-2001",
        family: "DTM-2xxx · API and function resolution",
        title: "An API endpoint invocation failed",
        summary: "The in-process runtime could not invoke the resolved database API.",
        body: "Distime invokes its resolved API endpoint inside the caller's SurrealDB transaction. This diagnostic means that invocation itself failed, before Distime could interpret a successful response envelope. Check that the API definition exists in the selected database, that its path matches the compiled route, and that its handler is valid for POST. The underlying database error and endpoint name are included in the report.",
    },
    Diagnostic {
        code: "DTM-2024",
        family: "DTM-2xxx · API and function resolution",
        title: "A route has no matching API handler",
        summary: "A Discord declaration or project API source resolved to a path without an executable API definition.",
        body: "Distime derives conventional paths such as /commands/balance, /components/abc, /events/message_create, and /jobs/daily-report. Each route's DEFINE API OVERWRITE belongs in its owning self-contained feature source: commands/<name>.surql, views/<name>.surql, events/<name>.surql, or jobs/<name>.surql. Keep the final typed declare::<kind>() return beside the API definition, use the exact conventional path, and declare FOR post plus PERMISSIONS NONE. Run distime lint again. Invalid or un-installable feature source is reported separately as DTM-2025.",
    },
    Diagnostic {
        code: "DTM-2025",
        family: "DTM-2xxx · API and function resolution",
        title: "API definitions could not be installed",
        summary: "A project API source contains an invalid definition or violates source installation rules.",
        body: "Distime validates each self-contained feature source before it is installed into the project's database. Check SurrealQL syntax, the DEFINE API OVERWRITE modifier, the conventional API path, the feature folder, and the final typed declaration return. Each API definition must belong to its owning command, view, event, or job declaration. Run distime lint to validate against an isolated in-memory database before changing the live project.",
    },
    Diagnostic {
        code: "DTM-3001",
        family: "DTM-3xxx · Types and contracts",
        title: "An API invocation contract is invalid",
        summary: "A route API does not satisfy the runtime's method and permission requirements.",
        body: "Every Distime executable API route must accept POST and declare PERMISSIONS NONE. The runtime invokes APIs internally within its transaction; the route is not a public HTTP endpoint. The source span points at the API definition. Change its method to FOR post and add PERMISSIONS NONE, then rerun distime lint.",
    },
    Diagnostic {
        code: "DTM-4001",
        family: "DTM-4xxx · Discord declarations",
        title: "A source declaration is invalid",
        summary: "A typed SurrealQL feature declaration failed parsing or validation.",
        body: "The diagnostic includes a source span, a message describing the invalid field or declaration, and a help hint. Check required fields, field types, accepted Discord values, route names, and Distime-specific declaration rules. Use the LSP for SurrealQL completion, hover information, and route-context diagnostics; use distime lint for full project validation.",
    },
    Diagnostic {
        code: "DTM-4002",
        family: "DTM-4xxx · Discord declarations",
        title: "A view could not be rendered",
        summary: "A named view is missing, has the wrong kind, or could not be transformed into a Discord response.",
        body: "The report identifies the application and view and explains the rendering failure. Check that the view exists under views/, that a modal is only used as an interaction response, that component IDs are valid and unique, and that referenced assets exist. Use distime explain render and distime overview to inspect the relevant behavior and resolved application.",
    },
    Diagnostic {
        code: "DTM-5001",
        family: "DTM-5xxx · Migrations and database",
        title: "A migration could not be applied",
        summary: "A migration or migration-ledger operation failed.",
        body: "The migration error retains the file name and database failure. Check SurrealQL syntax, named types and fields, indexes, and dependencies on earlier migrations. Versioned migrations run once and are immutable after application. Repeatable migrations beginning with R__ run again when their source changes. Validate changes with distime lint before starting the runtime.",
    },
    Diagnostic {
        code: "DTM-5012",
        family: "DTM-5xxx · Migrations and database",
        title: "An applied versioned migration was edited",
        summary: "The stored migration source differs from the local versioned migration that already ran.",
        body: "Versioned migrations are immutable. Distime stores the applied SQL in its migration ledger and refuses to silently rerun a changed versioned file. Restore the original file or create a new versioned migration containing the intended change. For intentionally replaceable definitions such as functions, use a repeatable R__ migration with DEFINE FUNCTION OVERWRITE. Do not edit an applied versioned migration to repair production data.",
    },
    Diagnostic {
        code: "DTM-7001",
        family: "DTM-7xxx · Deployment and runtime",
        title: "A function handler failed",
        summary: "A local SurrealQL function did not complete successfully.",
        body: "The function call is executed by the database and its body is transactional. A thrown error or a failed query rolls it back. Check the migration defining the function, its argument contract, the fields available in the route context, and any records or types it accesses. The diagnostic includes the system, handler name, underlying cause, and a source-oriented help hint.",
    },
    Diagnostic {
        code: "DTM-7002",
        family: "DTM-7xxx · Deployment and runtime",
        title: "A scheduled job failed",
        summary: "A job handler did not complete successfully.",
        body: "The report identifies the application and job. Inspect the matching jobs/<name>.surql feature source, its typed cron and parameter metadata, and its database operations. Jobs may be retried, so design externally visible work to be idempotent. Use distime jobs list, distime status, and distime tail to inspect the live scheduler and runtime logs.",
    },
    Diagnostic {
        code: "DTM-7003",
        family: "DTM-7xxx · Deployment and runtime",
        title: "A Discord outbound operation failed",
        summary: "Distime could not send or perform the requested Discord operation.",
        body: "Check the target channel or member ID, the bot's guild membership and permissions, message limits, asset names, and Discord's returned error. Durable outbox effects are retried according to their delivery policy; a failed direct interaction reply cannot be made durable after the interaction token expires. Outgoing messages suppress mentions by default unless the payload explicitly supplies allowed_mentions.",
    },
    Diagnostic {
        code: "DTM-7099",
        family: "DTM-7xxx · Deployment and runtime",
        title: "An internal runtime operation failed",
        summary: "Distime could not complete an operation outside a more specific diagnostic category.",
        body: "This code marks an internal Distime failure. Preserve the full report, including nested database or I/O details, and report it as a framework issue if the message does not identify a project correction. Check the current runtime logs with distime tail and attach the smallest reproducible project that demonstrates the failure.",
    },
];

pub fn run(args: &[String], json: bool) -> Result<()> {
    match args {
        [] => index(json),
        [only] if only.eq_ignore_ascii_case("std") => std_index(json),
        [namespace, slug] if namespace.eq_ignore_ascii_case("std") => topic("std", slug, json),
        [only] if normalize_code(only).is_some() => diagnostic(only, json),
        [only] if only.eq_ignore_ascii_case("dtm") => diagnostic_index(json),
        [only] => topic("concept", only, json),
        _ => Err(Error::project(
            format!("unknown explanation path '{}'", args.join(" ")),
            "Use distime explain <concept>, distime explain std <topic>, or distime explain DTM-xxxx.",
        )),
    }
}

pub fn normalize_code(value: &str) -> Option<String> {
    let upper = value.trim().to_ascii_uppercase();
    let code = upper
        .rsplit_once("::")
        .map_or(upper.as_str(), |(_, suffix)| suffix);
    let digits: String = code
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    if !code.starts_with("DTM")
        || digits.len() != 4
        || code
            .chars()
            .any(|character| !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_')))
    {
        return None;
    }
    Some(format!("DTM-{digits}"))
}

fn index(json: bool) -> Result<()> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "concepts": TOPICS.iter().filter(|t| t.namespace == "concept").map(|t| serde_json::json!({"topic":t.slug,"title":t.title,"summary":t.summary})).collect::<Vec<_>>(),
                "standard_library": TOPICS.iter().filter(|t| t.namespace == "std").map(|t| serde_json::json!({"topic":t.slug,"title":t.title,"summary":t.summary})).collect::<Vec<_>>(),
                "diagnostic_families": diagnostic_families(),
                "diagnostics": DIAGNOSTICS.iter().map(|d| serde_json::json!({"code":d.code,"title":d.title,"family":d.family,"summary":d.summary})).collect::<Vec<_>>()
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }

    ui::header(
        "knowledge library",
        "Distime explain",
        "A reference for concepts, standard-library functions, and stable diagnostic codes.",
    );
    ui::section("Concepts");
    let concepts: Vec<(&str, &str, &str)> = TOPICS
        .iter()
        .filter(|t| t.namespace == "concept")
        .map(|t| (t.slug, "concept", t.summary))
        .collect();
    ui::rows(&concepts);
    ui::section("Standard library");
    ui::note("Run distime explain std for the complete built-in function index.");
    let stds: Vec<(&str, &str, &str)> = TOPICS
        .iter()
        .filter(|t| t.namespace == "std")
        .map(|t| (t.slug, "std", t.summary))
        .collect();
    ui::rows(&stds);
    ui::section("Diagnostic families");
    let families = diagnostic_families();
    let rows: Vec<(&str, &str, &str)> = families
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    ui::rows(&rows);
    ui::section("Published codes");
    let codes: Vec<(&str, &str, &str)> = DIAGNOSTICS
        .iter()
        .map(|d| (d.code, d.title, d.summary))
        .collect();
    ui::rows(&codes);
    ui::blank();
    ui::note(
        "Examples: distime explain api · distime explain std effects · distime explain DTM-5012",
    );
    Ok(())
}

fn diagnostic_families() -> Vec<(String, String, String)> {
    vec![
        (
            "DTM-1xxx".into(),
            "Project and source structure".into(),
            "Project discovery, layout, identifiers, and aggregate validation.".into(),
        ),
        (
            "DTM-2xxx".into(),
            "API and function resolution".into(),
            "API routes, executable handlers, and function lookup.".into(),
        ),
        (
            "DTM-3xxx".into(),
            "Types and contracts".into(),
            "Type boundaries and invocation contracts.".into(),
        ),
        (
            "DTM-4xxx".into(),
            "Discord declarations".into(),
            "Commands, views, components, and other Discord-facing declarations.".into(),
        ),
        (
            "DTM-5xxx".into(),
            "Migrations and database".into(),
            "Schema evolution, migration integrity, and database operations.".into(),
        ),
        (
            "DTM-6xxx".into(),
            "Compilation and artifacts".into(),
            "Reserved for compilation and artifact diagnostics; none are emitted yet.".into(),
        ),
        (
            "DTM-7xxx".into(),
            "Deployment and runtime".into(),
            "Execution, scheduling, delivery, and internal runtime failures.".into(),
        ),
    ]
}

fn std_index(json: bool) -> Result<()> {
    let topics: Vec<&Topic> = TOPICS.iter().filter(|t| t.namespace == "std").collect();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "namespace": "std",
                "topics": topics.iter().map(|t| serde_json::json!({"topic": t.slug, "title": t.title, "summary": t.summary})).collect::<Vec<_>>()
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }
    ui::header(
        "standard library",
        "fn::distime::*",
        "Built-in SurrealQL helpers installed before project migrations.",
    );
    let rows: Vec<(&str, &str, &str)> = topics
        .iter()
        .map(|t| (t.slug, "standard library", t.summary))
        .collect();
    ui::rows(&rows);
    ui::blank();
    ui::note(
        "Read a topic with distime explain std <topic>. The installed binary version is the source of truth.",
    );
    Ok(())
}

fn topic(namespace: &str, slug: &str, json: bool) -> Result<()> {
    let Some(entry) = TOPICS
        .iter()
        .find(|e| e.namespace == namespace && e.slug == slug)
    else {
        let names: Vec<&str> = TOPICS
            .iter()
            .filter(|e| e.namespace == namespace)
            .map(|e| e.slug)
            .collect();
        let hint = diagnostics::suggest(slug, &names)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown explanation '{slug}'{hint}"),
            if namespace == "std" {
                "Run distime explain std to browse the standard library."
            } else {
                "Run distime explain to browse concepts and diagnostic codes."
            },
        ));
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "namespace": entry.namespace,
                "topic": entry.slug,
                "title": entry.title,
                "summary": entry.summary,
                "body": entry.body
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }
    ui::header(
        if namespace == "std" {
            "standard library"
        } else {
            "concept reference"
        },
        entry.title,
        entry.summary,
    );
    crate::commands::guide::render::markdown(entry.body);
    ui::blank();
    ui::note("Related: distime guide · distime spec · distime search explain <phrase>");
    Ok(())
}

fn diagnostic_index(json: bool) -> Result<()> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "diagnostics": DIAGNOSTICS.iter().map(|d| serde_json::json!({"code": d.code, "title": d.title, "summary": d.summary, "family": d.family})).collect::<Vec<_>>()
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }
    ui::header(
        "diagnostics",
        "DTM diagnostic catalogue",
        "Stable identifiers for Distime's project, API, database, and runtime failures.",
    );
    let rows: Vec<(&str, &str, &str)> = DIAGNOSTICS
        .iter()
        .map(|d| (d.code, d.title, d.summary))
        .collect();
    ui::rows(&rows);
    ui::note("Read one with distime explain DTM-xxxx.");
    Ok(())
}

fn diagnostic(value: &str, json: bool) -> Result<()> {
    let Some(code) = normalize_code(value) else {
        return Err(Error::project(
            "invalid DTM diagnostic code",
            "Use distime explain DTM-xxxx.",
        ));
    };
    let Some(entry) = DIAGNOSTICS.iter().find(|e| e.code == code) else {
        let codes: Vec<&str> = DIAGNOSTICS.iter().map(|e| e.code).collect();
        let hint = diagnostics::suggest(&code, &codes)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("diagnostic '{code}' is not in this Distime version{hint}"),
            "Run distime explain DTM to browse codes published by this version.",
        ));
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "code": entry.code,
                "title": entry.title,
                "family": entry.family,
                "summary": entry.summary,
                "explanation": entry.body
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }
    ui::header("diagnostic reference", entry.code, entry.title);
    ui::section(entry.family);
    ui::prose(entry.summary);
    crate::commands::guide::render::markdown(entry.body);
    ui::blank();
    ui::note(
        "The code catalogue is versioned with Distime. Use the original message and source span for the specific instance details.",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DIAGNOSTICS, TOPICS, normalize_code};

    #[test]
    fn explanation_topics_and_diagnostic_codes_are_unique() {
        for (i, topic) in TOPICS.iter().enumerate() {
            assert!(!topic.body.trim().is_empty());
            assert!(
                !TOPICS[..i]
                    .iter()
                    .any(|other| other.namespace == topic.namespace && other.slug == topic.slug)
            );
        }
        for (i, diagnostic) in DIAGNOSTICS.iter().enumerate() {
            assert!(
                !DIAGNOSTICS[..i]
                    .iter()
                    .any(|other| other.code == diagnostic.code)
            );
            assert!(diagnostic.code.starts_with("DTM-"));
            assert!(!diagnostic.body.trim().is_empty());
        }
    }

    #[test]
    fn code_input_accepts_public_and_miette_spellings() {
        assert_eq!(normalize_code("DTM-1024").as_deref(), Some("DTM-1024"));
        assert_eq!(normalize_code("dtm_5012").as_deref(), Some("DTM-5012"));
        assert_eq!(
            normalize_code("distime::DTM_2024").as_deref(),
            Some("DTM-2024")
        );
    }
}
