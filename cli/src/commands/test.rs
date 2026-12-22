use std::path::Path;

use diagnostics::Result;
use sim::harness::{self, Case};

use crate::components::ui;

fn selected(case: &Case, target: Option<&str>, filter: Option<&str>) -> bool {
    if let Some(target) = target {
        let target = target.trim_start_matches('/');
        let (kind, route) = if let Some((first, rest)) = target.split_once('/') {
            if matches!(first, "commands" | "events" | "jobs" | "views" | "functions") {
                (first.trim_end_matches('s'), rest)
            } else {
                let Some((legacy_kind, legacy_route)) = rest.split_once('/') else { return false };
                if first != case.system { return false; }
                (legacy_kind.trim_end_matches('s'), legacy_route)
            }
        } else {
            ("command", target)
        };
        if case.kind.as_str() != kind || case.route != route.replace('.', "/") {
            return false;
        }
    }
    match filter {
        Some(needle) => case.label().contains(needle),
        None => true,
    }
}

pub async fn run(target: Option<&str>, filter: Option<&str>, json: bool) -> Result<()> {
    let root = Path::new(".");
    let cases: Vec<Case> = harness::discover(root)
        .into_iter()
        .filter(|c| selected(c, target, filter))
        .collect();

    if cases.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({ "cases": [], "passed": 0, "failed": 0 })
            );
            return Ok(());
        }
        ui::rule("test");
        ui::note("no test cases found — add tests/commands/<name>.json at the project root");
        return Ok(());
    }

    let mut outcomes = Vec::new();
    for case in &cases {
        outcomes.push(harness::run_case(root, case).await);
    }
    let failed = outcomes.iter().filter(|o| !o.passed).count();
    let passed = outcomes.len() - failed;

    if json {
        let body = serde_json::json!({
            "passed": passed,
            "failed": failed,
            "cases": outcomes.iter().map(|o| serde_json::json!({
                "case": o.label,
                "file": o.path.display().to_string(),
                "passed": o.passed,
                "detail": o.detail,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
    } else {
        ui::rule("test");
        let mut current = String::new();
        for outcome in &outcomes {
            let system = outcome.label.split(' ').next().unwrap_or("").to_owned();
            if system != current {
                ui::section(&system);
                current = system;
            }
            match &outcome.detail {
                None => ui::ok(&outcome.label),
                Some(detail) => {
                    ui::fail(&outcome.label);
                    ui::note(detail);
                    ui::note(&ui::path(&outcome.path.display().to_string()));
                }
            }
        }
        ui::blank();
        if failed == 0 {
            ui::ok(&format!("{passed} passed"));
        } else {
            ui::fail(&format!("{failed} failed · {passed} passed"));
        }
    }

    if failed == 0 {
        if target.is_none() && filter.is_none() {
            harness::write_receipt(root, passed)?;
        } else {
            ui::note("partial run — no test receipt written");
        }
        Ok(())
    } else {
        crate::failed()
    }
}
