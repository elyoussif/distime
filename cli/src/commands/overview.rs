use manifest::{intents, project};

use crate::components::ui;

pub async fn run(json: bool) -> diagnostics::Result<()> {
    let (mut units, mut errors) = project::inspect(std::path::Path::new("."));
    errors.extend(project::resolve_apis(&mut units, std::path::Path::new(".")).await);
    errors.extend(project::check_collisions(&units));

    let app = units.first();
    let cfg = crate::components::config::read(std::path::Path::new(".")).unwrap_or_default();
    let theme_mode = cfg
        .theme
        .as_ref()
        .and_then(|theme| theme.mode.as_deref())
        .unwrap_or("dark");
    let default_accent = if theme_mode == "light" {
        "violet.9"
    } else {
        "violet.11"
    };
    let theme_accent = cfg
        .theme
        .as_ref()
        .and_then(|theme| theme.accent.as_deref())
        .unwrap_or(default_accent);

    let mut bits = if cfg.message_content == Some(true) {
        intents::MESSAGE_CONTENT
    } else {
        0
    };
    if let Some(app) = app {
        bits |= app.api_routes.intents;
    }
    let privileged: Vec<&str> = intents::PRIVILEGED
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    let recurring = app.map_or(0, |unit| {
        unit.api_routes
            .jobs
            .values()
            .filter(|job| job.cron.is_some())
            .count()
    });
    let one_shot_templates = app.map_or(0, |unit| {
        unit.api_routes
            .jobs
            .values()
            .filter(|job| job.cron.is_none())
            .count()
    });

    let mut component_ids: Vec<(String, String)> = Vec::new();
    if let Some(app) = app {
        component_ids.extend(
            app.routes
                .components
                .keys()
                .cloned()
                .map(|id| (id, "component".to_owned())),
        );
        component_ids.extend(
            app.routes
                .modals
                .keys()
                .cloned()
                .map(|id| (id, "modal".to_owned())),
        );
    }
    component_ids.sort_by(|a, b| a.0.cmp(&b.0));
    let ids_used = component_ids.len();

    if json {
        let application = app.map(|unit| {
            serde_json::json!({
                "commands": unit.commands.len(),
                "command_routes": unit.routes.commands.len(),
                "views": unit.routes.views.len(),
                "api_routes": unit.api_routes.commands.len() + unit.api_routes.components.len()
                    + unit.api_routes.modals.len() + unit.api_routes.autocomplete.len()
                    + unit.api_routes.events.len() + unit.api_routes.jobs.len(),
                "events": unit.api_routes.events.len(),
                "jobs": unit.api_routes.jobs.len(),
                "components": unit.routes.components.len(),
                "modals": unit.routes.modals.len(),
                "autocomplete": unit.api_routes.autocomplete.len(),
                "assets": unit.assets.len(),
            })
        });
        let body = serde_json::json!({
            "application": application,
            "intents": bits,
            "privileged": privileged,
            "ids_used": ids_used,
            "component_ids": component_ids.iter().map(|(id, kind)| serde_json::json!({ "id": id, "kind": kind })).collect::<Vec<_>>(),
            "recurring_jobs": recurring,
            "one_shot_templates": one_shot_templates,
            "configuration": {
                "guild_id": cfg.guild_id,
                "database": cfg.database.as_deref().unwrap_or("data"),
                "message_content": cfg.message_content.unwrap_or(false),
                "presence": cfg.presence,
                "status": cfg.status.as_deref().unwrap_or("online"),
                "color": cfg.color.as_deref().unwrap_or("auto"),
                "log": cfg.log.as_deref().unwrap_or("info"),
                "token_configured": cfg.token.is_some(),
                "theme": { "mode": theme_mode, "accent": theme_accent },
            },
            "errors": errors.iter().map(|error| error.to_string()).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::header(
        "application inspection",
        "Application overview",
        "A structured view of the application's routes, interactive namespace, runtime requirements, and local configuration.",
    );
    if let Some(app) = app {
        ui::section("application");
        ui::table(&[
            vec![
                "Commands".into(),
                "Views".into(),
                "API routes".into(),
                "Events".into(),
                "Jobs".into(),
                "Assets".into(),
                "IDs".into(),
            ],
            vec![
                app.commands.len().to_string(),
                app.routes.views.len().to_string(),
                (app.api_routes.commands.len()
                    + app.api_routes.components.len()
                    + app.api_routes.modals.len()
                    + app.api_routes.autocomplete.len()
                    + app.api_routes.events.len()
                    + app.api_routes.jobs.len())
                .to_string(),
                app.api_routes.events.len().to_string(),
                app.api_routes.jobs.len().to_string(),
                app.assets.len().to_string(),
                (app.routes.components.len() + app.routes.modals.len()).to_string(),
            ],
        ]);
    } else {
        ui::note("No application resources were found at the project root.");
    }

    ui::section("interactive namespace");
    ui::fields(&[("allocation", &format!("{ids_used} allocated"))]);
    if component_ids.is_empty() {
        ui::note("No interactive component or modal IDs are declared.");
    } else {
        let mut rows = vec![vec!["ID".to_owned(), "Route kind".to_owned()]];
        rows.extend(
            component_ids
                .iter()
                .map(|(id, kind)| vec![id.clone(), kind.clone()]),
        );
        ui::table(&rows);
    }
    ui::note(
        "IDs are unique across the application and contain exactly three Unicode scalar values (Rust char values), not three grapheme clusters. Multi-scalar emoji sequences count as multiple values. ':' is reserved by Distime.",
    );

    ui::section("gateway and scheduling");
    ui::fields(&[
        ("intents", &format!("{bits:#x}")),
        ("recurring jobs", &recurring.to_string()),
        ("one-shot templates", &one_shot_templates.to_string()),
    ]);
    for name in &privileged {
        ui::callout(
            "warning",
            &format!(
                "Privileged intent '{name}' must also be enabled in the Discord Developer Portal."
            ),
        );
    }

    ui::section("local configuration");
    ui::fields(&[
        ("Distime", env!("CARGO_PKG_VERSION")),
        ("Guild", cfg.guild_id.as_deref().unwrap_or("not selected")),
        ("Database", cfg.database.as_deref().unwrap_or("data")),
        (
            "Message content",
            if cfg.message_content == Some(true) {
                "enabled"
            } else {
                "disabled"
            },
        ),
        (
            "Presence",
            cfg.presence.as_deref().unwrap_or("not configured"),
        ),
        ("Color output", cfg.color.as_deref().unwrap_or("auto")),
        ("Theme scheme", theme_mode),
        ("Theme accent", theme_accent),
        ("Status", cfg.status.as_deref().unwrap_or("online")),
        ("Log level", cfg.log.as_deref().unwrap_or("info")),
        (
            "Bot token",
            if cfg.token.is_some() {
                "configured"
            } else {
                "not configured"
            },
        ),
    ]);

    ui::section("project health");
    if errors.is_empty() {
        ui::callout("success", "The application passed project validation.");
    } else {
        ui::callout(
            "error",
            &format!(
                "{} issue(s) found. Run distime lint for source spans and suggested fixes.",
                errors.len()
            ),
        );
        for error in &errors {
            ui::note(&error.to_string());
        }
    }
    ui::blank();
    ui::note(
        "Use --json for tooling and AI-assisted workflows. Browse shared colors with distime colors.",
    );
    Ok(())
}
