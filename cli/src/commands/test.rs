use std::path::Path;

use diagnostics::{Error, Result};
use sim::harness::{self, Case};

use crate::components::ui;

fn selected(case: &Case, target: Option<&str>, filter: Option<&str>) -> bool {
    if let Some(target) = target {
        let target = target.strip_prefix('/').unwrap_or(target);
        let (kind, route) = match target.split_once('/') {
            Some(("commands", route)) => ("command", route),
            Some(("events", route)) => ("event", route),
            Some(("jobs", route)) => ("job", route),
            Some(("views", route)) => ("view", route),
            Some(("functions", route)) => ("function", route),
            Some(_) => return false,
            None => ("command", target),
        };
        if case.kind.as_str() != kind || case.route != route.replace('.', "/") {
            return false;
        }
    }

    filter.is_none_or(|needle| case.label().contains(needle))
}

pub async fn run(target: Option<&str>, filter: Option<&str>, json: bool) -> Result<()> {
    let root = Path::new(".");
    let scripts = harness::discover_scripts(root)?
        .into_iter()
        .filter(|script| {
            target.is_none_or(|target| {
                script.name == target
                    || script.path.file_name().and_then(|name| name.to_str()) == Some(target)
                    || script
                        .path
                        .strip_prefix(root.join("tests"))
                        .ok()
                        .and_then(|path| path.to_str())
                        == Some(target)
            }) && filter.is_none_or(|needle| script.label().contains(needle))
        })
        .collect::<Vec<_>>();
    let cases: Vec<Case> = harness::discover(root)?
        .into_iter()
        .filter(|case| selected(case, target, filter))
        .collect();

    if cases.is_empty() && scripts.is_empty() {
        if target.is_some() || filter.is_some() {
            return Err(Error::project(
                "no test cases matched the requested selection",
                "check the route name or filter, or run 'distime test' to list all discovered cases",
            ));
        }
        if json {
            println!(
                "{}",
                serde_json::json!({ "cases": [], "passed": 0, "failed": 0 })
            );
            return Ok(());
        }
        ui::rule("test");
        ui::note("no tests found — add a top-level tests/<name>.surql script");
        return Ok(());
    }

    let mut outcomes = Vec::new();
    for script in &scripts {
        outcomes.push(harness::run_script(root, script).await);
    }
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
        ui::section("application");
        for outcome in &outcomes {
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

#[cfg(test)]
mod tests {
    use super::selected;
    use sim::harness::{Case, Kind};
    use std::path::PathBuf;

    fn case(kind: Kind, route: &str) -> Case {
        Case {
            kind,
            route: route.to_owned(),
            path: PathBuf::new(),
            spec: serde_json::json!({}),
        }
    }

    #[test]
    fn selects_root_level_routes() {
        assert!(selected(
            &case(Kind::Command, "hello"),
            Some("commands/hello"),
            None
        ));
        assert!(selected(
            &case(Kind::Event, "message_create"),
            Some("events/message_create"),
            None
        ));
        assert!(selected(
            &case(Kind::Job, "daily-report"),
            Some("jobs/daily-report"),
            None
        ));
        assert!(selected(&case(Kind::Command, "hello"), Some("hello"), None));
    }

    #[test]
    fn rejects_legacy_system_prefixed_routes() {
        assert!(!selected(
            &case(Kind::Command, "hello"),
            Some("guild/command/hello"),
            None
        ));
        assert!(!selected(
            &case(Kind::Command, "hello"),
            Some("app/commands/hello"),
            None
        ));
    }
}
