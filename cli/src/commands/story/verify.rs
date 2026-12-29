use std::path::{Component, Path};

use diagnostics::{Error, Result};
use manifest::project;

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
/// Verify an objective against the project's real declaration and API pipeline.
///
/// This deliberately checks the resolved event route, not the behavior of the
/// handler or Discord-side visibility permissions. Those require live runtime
/// conditions and are not implied by a successful project build.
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
            if root.join("migrations").join(relative).is_file() {
                Ok(())
            } else {
                Err(Error::project(
                    format!("the required migration 'migrations/{migration}' does not exist"),
                    format!("create migrations/{migration}, then run 'distime story verify' again"),
                ))
            }
        }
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
mod tests {
    use super::check;
    use crate::commands::story::engine::{Objective, ObjectiveCheck, SourceLocation};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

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
    fn project_objective(id: &str, kind: &str, config: serde_json::Value) -> Objective {
        Objective {
            id: id.into(),
            title: format!("Verify {id}"),
            instructions: format!("Complete {id}."),
            check: ObjectiveCheck {
                kind: kind.into(),
                config,
            },
            source: SourceLocation::new("<objective verifier>", 1),
        }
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
        LET $member = (SELECT gold FROM guild_member WHERE user_id = $request.body.ctx.user_id)[0];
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

RETURN fn::distime::declare::job({ id: "job", cron: "0 9 * * *", params: {} });"#,
        )
        .expect("job source should be written");

        let objectives = [
            project_objective("project", "project_valid", serde_json::json!({})),
            project_objective(
                "migration",
                "migration_file",
                serde_json::json!({"path":"V1__guild_ledger.surql"}),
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
                panic!("objective '{}' should resolve: {error}", objective.id)
            });
        }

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
