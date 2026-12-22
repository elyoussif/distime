//! `distime trace` — dry-run a pipeline and watch the thread evolve.
//! Runs the ENGINE, not the router gates: no cooldown, no defer, no Discord
//! traffic. Component/modal routes need a live token, so trace those by
//! rendering first; command/event/job cover the authoring loop.

use std::path::Path;

use diagnostics::{Error, Result};
use kernel::outcome::{Trace, run_pipeline_traced};
use serde_json::{Map, Value, json};
use sim::harness::Harness;

use crate::components::ui;

fn brief(value: &Value) -> String {
    let text = match value {
        Value::Null => "—".to_string(),
        other => other.to_string(),
    };
    if text.chars().count() > 56 {
        let cut: String = text.chars().take(53).collect();
        format!("{cut}…")
    } else {
        text
    }
}

pub async fn run(
    target: &str,
    input: Option<&str>,
    options: Option<&str>,
    json: bool,
) -> Result<()> {
    let parts: Vec<&str> = target.split('/').collect();
    let (kind, display_kind, route) = match parts.as_slice() {
        ["commands", route] if !route.is_empty() => ("command", "commands", (*route).to_owned()),
        ["events", route] if !route.is_empty() => ("event", "events", (*route).to_owned()),
        ["jobs", route] if !route.is_empty() => ("job", "jobs", (*route).to_owned()),
        _ => {
            return Err(Error::project(
                "trace needs <kind>/<route>",
                "use commands/<name>, events/<name>, or jobs/<name>",
            ));
        }
    };
    let application_name = manifest::project::APPLICATION_NAME;

    let mut fixture: Value = match input {
        Some(path) => {
            let src = std::fs::read_to_string(path).map_err(|e| {
                Error::project(
                    format!("failed to read {path}: {e}"),
                    "check the fixture path",
                )
            })?;
            serde_json::from_str(&src).map_err(|e| {
                Error::manifest(path, &src)
                    .at(&[])
                    .message(e.to_string())
                    .label("invalid JSON")
                    .build()
            })?
        }
        None => json!({}),
    };
    if let Some(raw) = options {
        let parsed: Value = serde_json::from_str(raw).map_err(|e| {
            Error::project(
                format!("--options is not JSON: {e}"),
                "pass an object of option values",
            )
        })?;
        fixture["options"] = parsed;
    }

    let harness = Harness::new(Path::new(".")).await?;
    let system = harness.system(application_name)?;

    let user = fixture
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("U1");
    let guild = fixture
        .get("guild_id")
        .and_then(Value::as_str)
        .unwrap_or("G1");
    let channel = fixture
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("C1");

    let (steps, render, base_ctx, options_map, interaction) = match kind {
        "command" => {
            let r = system.state.routes.commands.get(&route).ok_or_else(|| {
                Error::project(
                    format!("no command route '{route}' in the application"),
                    "run `distime disasm` to list routes",
                )
            })?;
            let opts = fixture
                .get("options")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let interaction = json!({
                "id": "trace", "token": "trace", "application_id": "trace", "type": 2,
                "guild_id": guild, "channel_id": channel,
                "member": { "user": { "id": user } },
            });
            (
                r.steps.clone(),
                r.render.clone(),
                json!({
                    "kind": "command", "user_id": user, "guild_id": guild, "channel_id": channel,
                    "options": Value::Object(opts.clone()), "resolved": json!({}),
                }),
                opts,
                interaction,
            )
        }
        "event" => {
            let r = system
                .state
                .routes
                .events
                .iter()
                .find(|e| e.name == route)
                .ok_or_else(|| {
                    Error::project(
                        format!("no event route '{route}' in the application"),
                        "check api/events/<name>.surql",
                    )
                })?;
            let payload = fixture.get("payload").cloned().unwrap_or(json!({}));
            (
                r.steps.clone(),
                None,
                json!({
                    "kind": "event", "event": route, "payload": payload,
                    "user_id": user, "guild_id": guild, "channel_id": channel,
                }),
                Map::new(),
                json!({ "guild_id": guild, "channel_id": channel, "member": { "user": { "id": user } } }),
            )
        }
        "job" => {
            let r = system.state.routes.jobs.get(&route).ok_or_else(|| {
                Error::project(
                    format!("no job '{route}' in the application"),
                    "check api/jobs/<name>.surql",
                )
            })?;
            let raw = fixture.get("params").cloned().unwrap_or(json!({}));
            let params = manifest::params::bind_declared_params(application_name, &r.params, &raw)?;
            (
                r.steps.clone(),
                None,
                json!({
                    "kind": "job", "job": route, "params": params,
                    "fired_at": chrono::Utc::now().to_rfc3339(),
                }),
                Map::new(),
                json!({}),
            )
        }
        other => {
            return Err(Error::project(
                format!("trace does not run '{other}' routes yet"),
                "command, event and job are supported; components need a rendered token",
            ));
        }
    };

    let trace = Trace::new();
    let outcome = run_pipeline_traced(
        application_name,
        kind,
        &steps,
        &base_ctx,
        &interaction,
        &options_map,
        &system.db,
        &system.registry,
        Some(&trace),
    )
    .await;

    let events = trace.events();

    if json {
        let body = serde_json::json!({
            "application": application_name, "kind": display_kind, "route": route,
            "events": events.iter().map(|e| serde_json::json!({
                "step": e.step, "target": e.target, "finally": e.finally,
                "control": e.control, "data": e.data,
                "candidate": e.candidate, "note": e.note,
            })).collect::<Vec<_>>(),
            "outcome": match &outcome {
                Ok(o) => serde_json::json!({
                    "result": o.result, "data": o.data,
                    "error": o.error, "schedules": o.schedules.len(),
                }),
                Err(e) => serde_json::json!({ "failed": e.to_string() }),
            },
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule(&format!("trace · {display_kind}/{route}"));
    if events.is_empty() {
        ui::note("no steps ran");
    }
    let lines: Vec<(String, String, String)> = events
        .iter()
        .map(|e| {
            let name = match &e.target {
                Some(t) => format!("{}::{t}", e.step),
                None => e.step.clone(),
            };
            let mut summary = match e.control {
                "finally" => "return ignored".to_string(),
                "skip" => "thread unchanged".to_string(),
                "reply" | "done" | "error" | "failed" => brief(&e.candidate),
                _ => brief(&e.data),
            };
            if let Some(note) = &e.note {
                summary.push_str(&format!("  ({note})"));
            }
            let control = if e.finally {
                "finally".to_string()
            } else {
                e.control.to_string()
            };
            (name, control, summary)
        })
        .collect();
    let rows: Vec<(&str, &str, &str)> = lines
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    ui::rows(&rows);

    ui::blank();
    match outcome {
        Ok(o) => {
            if let Some(err) = &o.error {
                ui::fail(&format!("halted: {err}"));
            } else if o.result.is_null() {
                ui::warn("no response candidate — nothing would be sent");
            } else {
                ui::ok(&format!("candidate {}", brief(&o.result)));
            }
            if let Some(view) = render {
                ui::note(&format!("render → {view}"));
            }
            if !o.schedules.is_empty() {
                ui::note(&format!("{} schedule request(s)", o.schedules.len()));
            }
        }
        Err(e) => ui::fail(&format!("pipeline failed: {e}")),
    }
    Ok(())
}
