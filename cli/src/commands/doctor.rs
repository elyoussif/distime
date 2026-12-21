use std::{env, path::Path};

use diagnostics::Result;
use manifest::{intents, project};

use crate::components::ui;

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

pub async fn run(json: bool) -> Result<()> {
    let mut findings: Vec<(Level, String, String)> = Vec::new();
    let mut push = |level: Level, message: String, hint: &str| {
        findings.push((level, message, hint.to_string()));
    };

    // 1. project root
    match std::fs::read_dir("systems") {
        Ok(_) => push(Level::Ok, "systems/ is readable".into(), ""),
        Err(e) => push(
            Level::Fail,
            format!("cannot read systems/: {e}"),
            "run distime from the project root",
        ),
    }

    // 2. config
    let cfg = match crate::components::config::read(Path::new(".")) {
        Ok(cfg) => {
            if Path::new(crate::components::config::FILE).exists() {
                push(
                    Level::Ok,
                    format!("{} parses", crate::components::config::FILE),
                    "",
                );
            } else {
                push(
                    Level::Warn,
                    format!("no {}", crate::components::config::FILE),
                    "run `distime login` to create it",
                );
            }
            cfg
        }
        Err(e) => {
            push(
                Level::Fail,
                format!("{} is invalid: {e}", crate::components::config::FILE),
                "repair it with `distime set` or `distime login`",
            );
            Default::default()
        }
    };

    // 3. credentials
    match env::var("TOKEN").ok().or(cfg.token.clone()) {
        Some(t) if !crate::components::config::placeholder(&t) => {
            push(Level::Ok, "token is set".into(), "")
        }
        Some(_) => push(
            Level::Fail,
            "token is a placeholder".into(),
            "run `distime login`",
        ),
        None => push(Level::Fail, "no bot token".into(), "run `distime login`"),
    }
    for (key, fallback, label) in [
        ("APP_ID", cfg.app_id.clone(), "app_id"),
        ("GUILD_ID", cfg.guild_id.clone(), "guild_id"),
    ] {
        if env::var(key).ok().or(fallback).is_some() {
            push(Level::Ok, format!("{label} is set"), "");
        } else {
            push(
                Level::Fail,
                format!("{label} is missing"),
                "run `distime login`",
            );
        }
    }

    // 4. database path
    let db_path = env::var("DATABASE")
        .ok()
        .or(cfg.database.clone())
        .unwrap_or_else(|| "data".to_string());

    let path = Path::new(&db_path);
    if path.exists() && !path.is_dir() {
        push(
            Level::Fail,
            format!("database path '{db_path}' is not a directory"),
            "point `database` at a folder",
        );
    } else if path.exists() {
        push(Level::Ok, format!("database path '{db_path}' exists"), "");
    } else {
        push(
            Level::Warn,
            format!("database path '{db_path}' does not exist yet"),
            "SurrealKV creates it on first run",
        );
    }

    // 5. manifests
    let (mut units, mut errors) = project::inspect(Path::new("systems"));
    errors.extend(project::resolve(&mut units).await);
    errors.extend(project::check_all(&units));
    if errors.is_empty() {
        push(
            Level::Ok,
            format!("{} system(s) parse clean", units.len()),
            "",
        );
    } else {
        push(
            Level::Fail,
            format!("{} manifest problem(s)", errors.len()),
            "run `distime lint` for spans",
        );
    }
    for (system, handler) in project::unused_functions(&units) {
        push(
            Level::Warn,
            format!("fn::{handler} in '{system}' is never run and not pub"),
            "delete it, wire it into a step, or mark it pub",
        );
    }

    for (system, name) in project::ghost_functions(&units) {
        push(
            Level::Warn,
            format!("warning: fn::{name} in '{system}' is live but no migration defines it"),
            "REMOVE it in a versioned migration",
        );
    }
    for (system, file) in project::repeatable_without_overwrite(&units) {
        push(
            Level::Warn,
            format!("warning: {file} in '{system}' defines without OVERWRITE"),
            "a re-run will fail or silently keep the old body",
        );
    }

    let message_content = env::var("MESSAGE_CONTENT")
        .ok()
        .and_then(|v| v.parse::<bool>().ok())
        .or(cfg.message_content)
        .unwrap_or(false);

    // 6. intents
    let mut bits = if message_content {
        intents::MESSAGE_CONTENT
    } else {
        0
    };

    let mut listens_messages = false;
    for unit in &units {
        for route in &unit.routes.events {
            bits |= intents::event_intents(&route.name).unwrap_or(0);
            listens_messages |= route.name == "message_create" || route.name == "message_update";
        }
    }
    for (bit, name) in intents::PRIVILEGED {
        if bits & bit != 0 {
            push(
                Level::Warn,
                format!("privileged intent '{name}' is required"),
                "enable it in the developer portal or the gateway closes with 4014",
            );
        }
    }
    if listens_messages && !message_content {
        push(
            Level::Warn,
            "message events declared but message_content is off".into(),
            "$ctx.payload.content will be empty",
        );
    }

    let fails = findings
        .iter()
        .filter(|(l, _, _)| *l == Level::Fail)
        .count();
    let warns = findings
        .iter()
        .filter(|(l, _, _)| *l == Level::Warn)
        .count();

    if json {
        let body = serde_json::json!({
            "findings": findings.iter().map(|(level, message, hint)| serde_json::json!({
                "level": match level { Level::Ok => "ok", Level::Warn => "warn", Level::Fail => "fail" },
                "message": message,
                "hint": hint,
            })).collect::<Vec<_>>(),
            "failures": fails,
            "warnings": warns,
            "config": crate::components::config::redacted(&cfg),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
    } else {
        ui::rule("doctor");
        for (level, message, hint) in &findings {
            match level {
                Level::Ok => ui::ok(message),
                Level::Warn => ui::warn(message),
                Level::Fail => ui::fail(message),
            }
            if !hint.is_empty() {
                ui::note(hint);
            }
        }
        ui::blank();
        if fails == 0 {
            ui::ok(&format!("ready to run · {warns} warning(s)"));
        } else {
            ui::fail(&format!(
                "{fails} problem(s) must be fixed before `distime run`"
            ));
        }
    }

    if fails == 0 { Ok(()) } else { crate::failed() }
}
