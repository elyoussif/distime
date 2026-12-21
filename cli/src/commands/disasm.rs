use std::path::Path;

use diagnostics::{Error, Result};
use manifest::project::{self};
use manifest::types::{ComponentRoute, StepRef};

use crate::components::ui;

fn step_line(step: &StepRef) -> String {
    let mut out = String::new();
    if let Some(target) = &step.system {
        out.push_str(target);
        out.push_str("::");
    }
    out.push_str(&step.name);
    if step.finally {
        out.push_str(" (finally)");
    }
    if !step.params.is_empty() {
        out.push_str(&format!(" [{} pinned]", step.params.len()));
    }
    out
}

fn defer_name(defer: Option<manifest::types::Defer>) -> &'static str {
    use manifest::types::Defer;
    match defer {
        None => "—",
        Some(Defer::Ephemeral) => "ephemeral",
        Some(Defer::Public) => "public",
        Some(Defer::Update) => "update",
    }
}

fn policy(route: &ComponentRoute) -> String {
    let mut parts = Vec::new();
    if route.owner_only {
        parts.push("owner_only".to_string());
    }
    if let Some(limit) = route.limit {
        parts.push(format!("limit {limit}"));
    }
    if let Some(ttl) = route.ttl_secs {
        parts.push(format!("ttl {ttl}s"));
    }
    if parts.is_empty() {
        "—".into()
    } else {
        parts.join(" · ")
    }
}

pub async fn run(target: Option<&str>, json: bool) -> Result<()> {
    let (mut units, mut errors) = project::inspect(Path::new("systems"));
    errors.extend(project::resolve(&mut units).await);
    errors.extend(project::check_all(&units));

    if !errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "errors": errors.iter().map(ToString::to_string).collect::<Vec<_>>(),
                }))
                .unwrap_or_default()
            );
            crate::failed();
        }
        return Err(Error::batch(errors));
    }

    let (system_name, route_path) = match target {
        None => (None, None),
        Some(text) => match text.split_once('/') {
            Some((system, route)) => (Some(system), Some(route)),
            None => (Some(text), None),
        },
    };

    let shown: Vec<&project::SystemUnit> = match system_name {
        Some(name) => units.iter().filter(|u| u.name == name).collect(),
        None => units.iter().collect(),
    };
    if let Some(name) = system_name
        && shown.is_empty()
    {
        return Err(Error::project(
            format!("no system named '{name}'"),
            "run `distime overview` to inspect the project or check the name under `systems/`",
        ));
    }

    // One specific route: payload + the compiled route entry.
    if let Some(route_path) = route_path {
        let unit = shown.first().copied().unwrap();
        let Some(route) = unit.routes.commands.get(route_path) else {
            return Err(Error::project(
                format!("no command route '{route_path}' in '{}'", unit.name),
                "run `distime disasm <system>` to list its routes",
            ));
        };
        let root = route_path.split('/').next().unwrap_or(route_path);
        let payload = unit
            .commands
            .iter()
            .find(|c| c["name"].as_str() == Some(root));

        if json {
            let body = serde_json::json!({
                "system": unit.name,
                "route": route_path,
                "payload": payload,
                "defer": defer_name(route.defer),
                "render": route.render,
                "steps": route.steps.iter().map(step_line).collect::<Vec<_>>(),
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&body).unwrap_or_default()
            );
            return Ok(());
        }

        ui::rule(&format!("{} · {route_path}", unit.name));
        if let Some(payload) = payload {
            ui::section("registration payload");
            ui::code_block(&serde_json::to_string_pretty(payload).unwrap_or_default());
        }
        ui::section("compiled route");
        ui::fields(&[
            ("defer", defer_name(route.defer)),
            ("render", route.render.as_deref().unwrap_or("—")),
            (
                "cooldown",
                &route
                    .cooldown
                    .map(|c| format!("{:?} {}s", c.mode, c.time))
                    .unwrap_or_else(|| "—".into()),
            ),
        ]);
        ui::section("steps");
        for step in &route.steps {
            ui::item(&step_line(step));
        }
        return Ok(());
    }

    if json {
        let body = serde_json::json!({
            "systems": shown.iter().map(|u| serde_json::json!({
                "name": u.name,
                "commands": u.commands,
                "command_routes": u.routes.commands.keys().collect::<Vec<_>>(),
                "components": u.routes.components.keys().collect::<Vec<_>>(),
                "modals": u.routes.modals.keys().collect::<Vec<_>>(),
                "autocomplete": u.routes.autocomplete.keys().collect::<Vec<_>>(),
                "events": u.routes.events.iter().map(|e| &e.name).collect::<Vec<_>>(),
                "jobs": u.routes.jobs.keys().collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    for unit in shown {
        ui::rule(&unit.name);

        if !unit.routes.commands.is_empty() {
            ui::section("commands");
            let mut paths: Vec<&String> = unit.routes.commands.keys().collect();
            paths.sort();
            let lines: Vec<(String, String, String)> = paths
                .iter()
                .map(|path| {
                    let route = &unit.routes.commands[path.as_str()];
                    (
                        (*path).clone(),
                        defer_name(route.defer).to_string(),
                        route
                            .steps
                            .iter()
                            .map(step_line)
                            .collect::<Vec<_>>()
                            .join(" → "),
                    )
                })
                .collect();
            let rows: Vec<(&str, &str, &str)> = lines
                .iter()
                .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
                .collect();
            ui::rows(&rows);
        }

        if !unit.routes.components.is_empty() || !unit.routes.modals.is_empty() {
            ui::section("components");
            let mut entries: Vec<(&String, &ComponentRoute)> =
                unit.routes.components.iter().collect();
            entries.extend(unit.routes.modals.iter());
            entries.sort_by_key(|(id, _)| (*id).clone());
            let lines: Vec<(String, String, String)> = entries
                .iter()
                .map(|(id, route)| {
                    (
                        (*id).clone(),
                        policy(route),
                        route
                            .steps
                            .iter()
                            .map(step_line)
                            .collect::<Vec<_>>()
                            .join(" → "),
                    )
                })
                .collect();
            let rows: Vec<(&str, &str, &str)> = lines
                .iter()
                .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
                .collect();
            ui::rows(&rows);
        }

        if !unit.routes.jobs.is_empty() {
            ui::section("jobs");
            let mut names: Vec<&String> = unit.routes.jobs.keys().collect();
            names.sort();
            let lines: Vec<(String, String, String)> = names
                .iter()
                .map(|name| {
                    let job = &unit.routes.jobs[name.as_str()];
                    (
                        (*name).clone(),
                        if job.schedule.is_some() {
                            "cron"
                        } else {
                            "template"
                        }
                        .to_string(),
                        job.steps
                            .iter()
                            .map(step_line)
                            .collect::<Vec<_>>()
                            .join(" → "),
                    )
                })
                .collect();
            let rows: Vec<(&str, &str, &str)> = lines
                .iter()
                .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
                .collect();
            ui::rows(&rows);
        }
        ui::blank();
    }
    Ok(())
}
