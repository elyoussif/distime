use manifest::{intents, project};

use crate::components::ui;

pub async fn run(system: Option<&str>, json: bool) -> diagnostics::Result<()> {
    let (mut units, mut errors) = project::inspect(std::path::Path::new("."));
    errors.extend(project::resolve_apis(&mut units, std::path::Path::new(".")).await);
    errors.extend(project::check_collisions(&units));
    let shown: Vec<&project::SystemUnit> = match system {
        Some(name) => units.iter().filter(|u| u.name == name).collect(),
        None => units.iter().collect(),
    };

    if let Some(name) = system
        && shown.is_empty()
    {
        return Err(diagnostics::Error::project(
            format!("no system named '{name}'"),
            "run `distime overview` to inspect the whole project, or check the name under `systems/`",
        ));
    }

    let cfg = crate::components::config::read(std::path::Path::new(".")).unwrap_or_default();
    let theme_mode = cfg
        .theme
        .as_ref()
        .and_then(|theme| theme.mode.as_deref())
        .unwrap_or("dark");
    let default_accent = if theme_mode == "light" { "violet.9" } else { "violet.11" };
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
    for unit in &shown {
        bits |= unit.api_routes.intents;
    }
    let privileged: Vec<&str> = intents::PRIVILEGED
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect();

    let recurring: usize = shown
        .iter()
        .map(|unit| unit.api_routes.jobs.values().filter(|job| job.cron.is_some()).count())
        .sum();
    let one_shot_templates: usize = shown
        .iter()
        .map(|unit| unit.api_routes.jobs.values().filter(|job| job.cron.is_none()).count())
        .sum();

    // Identifiers are a project-wide routing namespace. Overview is the
    // canonical inspection surface; there is no separate suggestion command.
    let mut component_ids: Vec<(String, String, String)> = Vec::new();
    for unit in &shown {
        for id in unit.routes.components.keys() {
            component_ids.push((id.clone(), unit.name.clone(), "component".into()));
        }
        for id in unit.routes.modals.keys() {
            component_ids.push((id.clone(), unit.name.clone(), "modal".into()));
        }
    }
    component_ids.sort_by(|a, b| a.0.cmp(&b.0));
    let ids_used = component_ids.len();

    if json {
        let body = serde_json::json!({
            "application": shown.first().map(|u| serde_json::json!({
                "name": u.name,
                "commands": u.commands.len(),
                "command_routes": u.routes.commands.len(),
                "views": u.routes.views.len(),
                "api_routes": u.api_routes.commands.len()
                    + u.api_routes.components.len()
                    + u.api_routes.modals.len()
                    + u.api_routes.autocomplete.len()
                    + u.api_routes.events.len()
                    + u.api_routes.jobs.len(),
                "events": u.api_routes.events.len(),
                "jobs": u.api_routes.jobs.len(),
                "components": u.routes.components.len(),
                "modals": u.routes.modals.len(),
                "autocomplete": u.api_routes.autocomplete.len(),
                "assets": u.assets.len(),
            })).collect::<Vec<_>>(),
            "intents": bits,
            "privileged": privileged,
            "ids_used": ids_used,
            "component_ids": component_ids.iter().map(|(id, owner, kind)| serde_json::json!({
                "id": id, "system": owner, "kind": kind,
            })).collect::<Vec<_>>(),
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
                "theme": {
                    "mode": theme_mode,
                    "accent": theme_accent,
                },
            },
            "errors": errors.iter().map(|e| e.to_string()).collect::<Vec<_>>(),

        });
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
        return Ok(());
    }

    ui::header(
        "project inspection",
        if let Some(name) = system { name } else { "Project overview" },
        "A structured view of the application routes and interactive namespace, runtime requirements, and local configuration Distime discovered.",
    );

    ui::section("application");
    let mut system_rows = vec![vec![
        "Application".to_owned(),
        "Commands".to_owned(),
        "Views".to_owned(),
        "API routes".to_owned(),
        "Events".to_owned(),
        "Jobs".to_owned(),
        "Assets".to_owned(),
        "IDs".to_owned(),
    ]];
    for unit in &shown {
        system_rows.push(vec![
            unit.name.clone(),
            unit.commands.len().to_string(),
            unit.routes.views.len().to_string(),
            (unit.api_routes.commands.len()
                + unit.api_routes.components.len()
                + unit.api_routes.modals.len()
                + unit.api_routes.autocomplete.len()
                + unit.api_routes.events.len()
                + unit.api_routes.jobs.len())
                .to_string(),
            unit.api_routes.events.len().to_string(),
            unit.api_routes.jobs.len().to_string(),
            unit.assets.len().to_string(),
            (unit.routes.components.len() + unit.routes.modals.len()).to_string(),
        ]);
    }
    if system_rows.len() == 1 {
        ui::note("No application resources were found at the project root.");
    } else {
        ui::table(&system_rows);
    }

    ui::section("interactive namespace");
    ui::fields(&[("allocation", &format!("{ids_used} allocated"))]);
    if component_ids.is_empty() {
        ui::note("No interactive component or modal IDs are declared.");
    } else {
        let mut id_rows = vec![vec!["ID".to_owned(), "Application".to_owned(), "Route kind".to_owned()]];
        id_rows.extend(component_ids.iter().map(|(id, owner, kind)| {
            vec![id.clone(), owner.clone(), kind.clone()]
        }));
        ui::table(&id_rows);
    }
    ui::note("IDs are unique across every system and contain exactly three user-perceived characters (Unicode grapheme clusters). ':' is reserved by Distime; emoji sequences count as one character.");

    ui::section("gateway and scheduling");
    ui::fields(&[
        ("intents", &format!("{bits:#x}")),
        ("recurring jobs", &recurring.to_string()),
        ("one-shot templates", &one_shot_templates.to_string()),
    ]);
    for name in &privileged {
        ui::callout(
            "warning",
            &format!("Privileged intent '{name}' must also be enabled in the Discord Developer Portal."),
        );
    }

    ui::section("local configuration");
    ui::fields(&[
        ("Distime", env!("CARGO_PKG_VERSION")),
        ("Guild", cfg.guild_id.as_deref().unwrap_or("not selected")),
        ("Database", cfg.database.as_deref().unwrap_or("data")),
        (
            "Message content",
            if cfg.message_content == Some(true) { "enabled" } else { "disabled" },
        ),
        ("Presence", cfg.presence.as_deref().unwrap_or("not configured")),
        ("Color output", cfg.color.as_deref().unwrap_or("auto")),
        ("Theme scheme", theme_mode),
        ("Theme accent", theme_accent),
        ("Status", cfg.status.as_deref().unwrap_or("online")),
        ("Log level", cfg.log.as_deref().unwrap_or("info")),
        ("Bot token", if cfg.token.is_some() { "configured" } else { "not configured" }),
    ]);

    ui::section("project health");
    if errors.is_empty() {
        ui::callout("success", &format!("{} application resource set(s) passed project validation.", shown.len()));
    } else {
        ui::callout("error", &format!("{} issue(s) found. Run `distime lint` for source spans and suggested fixes.", errors.len()));
        for error in &errors {
            ui::note(&error.to_string());
        }
    }

    ui::blank();
    ui::note("Tip: `distime overview <system>` narrows this report. Use `--json` for tooling and AI-assisted workflows. Browse shared colors with `distime colors`.");
    Ok(())
}
