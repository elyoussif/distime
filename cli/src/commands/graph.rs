use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use diagnostics::Result;
use manifest::project;

use crate::components::ui;

pub async fn run(json: bool) -> Result<()> {
    let (mut units, mut errors) = project::inspect(Path::new("systems"));
    errors.extend(project::resolve(&mut units).await);
    errors.extend(project::check_all(&units));

    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut called: BTreeSet<String> = BTreeSet::new();
    let mut broken: Vec<String> = Vec::new();

    for unit in &units {
        edges.entry(unit.name.clone()).or_default();
        let mut collect = |steps: &[manifest::types::StepRef]| {
            for step in steps {
                let Some(target) = &step.system else { continue };
                edges
                    .entry(unit.name.clone())
                    .or_default()
                    .insert(format!("{target}::{}", step.name));
                called.insert(format!("{target}::{}", step.name));
                let serves = units
                    .iter()
                    .find(|u| &u.name == target)
                    .and_then(|u| u.functions.get(&step.name))
                    .is_some_and(|h| h.public);
                if !serves {
                    broken.push(format!(
                        "{} → {target}::{} (not served as pub)",
                        unit.name, step.name
                    ));
                }
            }
        };
        for route in unit.routes.commands.values() {
            collect(&route.steps);
        }
        for route in unit
            .routes
            .components
            .values()
            .chain(unit.routes.modals.values())
        {
            collect(&route.steps);
        }
        for route in &unit.routes.events {
            collect(&route.steps);
        }
        for route in unit.routes.jobs.values() {
            collect(&route.steps);
        }
    }

    let mut uncalled: Vec<String> = Vec::new();
    for unit in &units {
        for (name, handler) in &unit.functions {
            let key = format!("{}::{name}", unit.name);
            if handler.public && !called.contains(&key) {
                uncalled.push(key);
            }
        }
    }
    uncalled.sort();

    if json {
        let body = serde_json::json!({
            "edges": edges,
            "broken": broken,
            "uncalled_pub": uncalled,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule("call graph");
    for (system, targets) in &edges {
        if targets.is_empty() {
            ui::fields(&[(system, "—")]);
        } else {
            ui::fields(&[(
                system,
                &targets.iter().cloned().collect::<Vec<_>>().join(" · "),
            )]);
        }
    }

    if !broken.is_empty() {
        ui::section("unresolved");
        for edge in &broken {
            ui::fail(edge);
        }
    }
    if !uncalled.is_empty() {
        ui::section("pub functions nobody calls");
        for key in &uncalled {
            ui::warn(key);
        }
    }
    Ok(())
}
