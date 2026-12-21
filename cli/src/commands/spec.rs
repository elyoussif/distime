use diagnostics::{Error, Result};
use manifest::spec;

use crate::components::ui;

pub fn run(args: &[String], json: bool) -> Result<()> {
    let topic = args.first().map(String::as_str).unwrap_or("");
    let sub = args.get(1).map(String::as_str);

    match (topic, sub) {
        ("", _) => index(json),
        ("returns", _) => returns(json),
        ("ctx", None) => ctx_index(json),
        ("ctx", Some(kind)) => ctx_one(kind, json)?,
        (t, _) => primitive(t, json)?,
    }
    Ok(())
}

fn index(json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "topics": spec::PRIMITIVES.iter().map(|primitive| serde_json::json!({
                    "topic": primitive.topic,
                    "title": primitive.title,
                    "summary": primitive.blurb,
                    "purpose": primitive.purpose,
                })).collect::<Vec<_>>(),
                "context_kinds": spec::ctx_kinds().collect::<Vec<_>>(),
                "sections": ["ctx", "returns"],
            }))
            .unwrap_or_default()
        );
        return;
    }

    ui::header(
        "language reference",
        "Distime spec",
        "The declarations and execution rules Distime understands. Each topic explains the purpose of a construct, its accepted fields, and how the runtime interprets it.",
    );
    ui::section("manifest topics");
    let items: Vec<(&str, &str, &str)> = spec::topics()
        .map(|topic| {
            let primitive = spec::primitive(topic).expect("topic came from spec");
            (
                topic,
                "manifest",
                primitive.title.split(" — ").next().unwrap_or(primitive.title),
            )
        })
        .collect();
    ui::rows(&items);

    ui::section("execution context");
    ui::row("ctx", "reference", "Fields available to a function, grouped by command, component, modal, event, autocomplete, and job.");
    ui::row("returns", "reference", "How function return values change the pipeline, send responses, render views, and schedule jobs.");

    ui::blank();
    ui::callout("info", "Start with `distime spec command`, then inspect `distime spec ctx command` and `distime spec returns` to understand the complete execution path.");
    ui::note("This reference is generated from the same specification model used by manifest validation and editor diagnostics.");
}

fn primitive(topic: &str, json: bool) -> Result<()> {
    let Some(primitive) = spec::primitive(topic) else {
        let names: Vec<&str> = spec::topics().collect();
        let hint = diagnostics::suggest(topic, &names)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown topic '{topic}'{hint}"),
            "run `distime spec` to browse language topics",
        ));
    };
    if json {
        println!("{}", serde_json::to_string_pretty(primitive).unwrap_or_default());
        return Ok(());
    }

    ui::header("manifest reference", primitive.title, primitive.blurb);
    ui::section("purpose");
    crate::commands::guide::render::markdown(primitive.purpose);
    ui::section("runtime behavior");
    crate::commands::guide::render::markdown(primitive.behavior);
    ui::section("constraints and gotchas");
    crate::commands::guide::render::markdown(primitive.constraints);

    ui::section("accepted fields");
    let mut rows = vec![vec!["Field".into(), "Kind".into(), "Meaning".into()]];
    rows.extend(primitive.keys.iter().map(|key| {
        vec![key.name.to_owned(), key.kind.to_owned(), key.summary.to_owned()]
    }));
    ui::table(&rows);

    ui::section("field conventions");
    ui::callout("info", "sugar is a Distime-specific convenience field: Distime reads it, applies its meaning, and removes it before sending the Discord payload.");
    ui::callout("note", "passthrough means the field is retained for Discord to interpret using Discord's own API rules.");
    ui::callout("note", "A listed field is not automatically required. Follow the type, validation rules, and examples for the construct you're declaring.");

    if !primitive.example.is_empty() {
        ui::section("example");
        ui::code_block_labeled(Some(primitive.example_language), primitive.example);
    }
    if !primitive.related.is_empty() {
        ui::section("related topics");
        ui::prose(&primitive.related.iter().map(|v| format!("`distime spec {v}`")).collect::<Vec<_>>().join("  ·  "));
    }
    Ok(())
}

fn ctx_index(json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(spec::CTX).unwrap_or_default());
        return;
    }
    ui::header(
        "runtime reference",
        "$ctx — execution context",
        "Every local function receives a context object. Common pipeline fields are added to a route-specific base shape, so fields that depend on the Discord event may be absent.",
    );
    ui::section("fields added to every step");
    let mut rows = vec![vec!["Field".into(), "Type".into(), "Meaning".into()]];
    rows.extend(spec::STEP_FIELDS.iter().map(|field| {
        vec![field.name.to_owned(), field.kind.to_owned(), field.note.to_owned()]
    }));
    ui::table(&rows);

    ui::section("route kinds");
    let items: Vec<(&str, &str, &str)> = spec::CTX
        .iter()
        .map(|shape| (shape.kind, "context", shape.blurb))
        .collect();
    ui::rows(&items);
    ui::callout("info", "Inspect a specific shape with `distime spec ctx <kind>`. In particular, treat user_id, guild_id, and channel_id as optional on events and other payloads that may not carry them.");
}

fn ctx_one(kind: &str, json: bool) -> Result<()> {
    let Some(shape) = spec::ctx(kind) else {
        let names: Vec<&str> = spec::ctx_kinds().collect();
        let hint = diagnostics::suggest(kind, &names)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown ctx kind '{kind}'{hint}"),
            "choose a kind listed by `distime spec ctx`",
        ));
    };
    if json {
        println!("{}", serde_json::to_string_pretty(shape).unwrap_or_default());
        return Ok(());
    }

    ui::header("runtime reference", &format!("$ctx for {}", kind), shape.blurb);
    ui::section("route-specific fields");
    let mut rows = vec![vec!["Field".into(), "Type".into(), "Meaning".into()]];
    rows.extend(shape.fields.iter().map(|field| {
        vec![field.name.to_owned(), field.kind.to_owned(), field.note.to_owned()]
    }));
    ui::table(&rows);

    ui::section("fields added per step");
    let mut common = vec![vec!["Field".into(), "Type".into(), "Meaning".into()]];
    common.extend(spec::STEP_FIELDS.iter().map(|field| {
        vec![field.name.to_owned(), field.kind.to_owned(), field.note.to_owned()]
    }));
    ui::table(&common);
    ui::callout("warning", "Optional context fields are not guaranteed to exist. Check the route kind and payload before dereferencing nested values in SurrealQL.");
    Ok(())
}

fn returns(json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "keys": spec::RETURNS,
                "note": spec::RETURNS_NOTE,
            }))
            .unwrap_or_default()
        );
        return;
    }

    ui::header(
        "runtime reference",
        "Function return values",
        "A function can pass data to the next step or return a control value that changes how the pipeline finishes. Distime extracts scheduling requests before interpreting the remaining return object.",
    );
    ui::section("control values");
    let mut rows = vec![vec!["Return key".into(), "Effect".into()]];
    rows.extend(spec::RETURNS.iter().map(|entry| {
        vec![entry.name.to_owned(), entry.effect.to_owned()]
    }));
    ui::table(&rows);

    ui::section("important distinctions");
    ui::callout("info", "Ordinary returned data becomes the next step's $ctx.data and is appended to $ctx.results.");
    ui::callout("warning", "RETURN { error: ... } is a pipeline control result. The function returned normally, so its transaction commits.");
    ui::callout("warning", "THROW aborts the current function and rolls back that function's transaction.");
    ui::prose(spec::RETURNS_NOTE);
}
