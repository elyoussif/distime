use crate::components::{config, theme, ui};
use diagnostics::{Error, Result};

const KEYS: &[&str] = &[
    "app_id",
    "guild_id",
    "database",
    "message_content",
    "color",
    "log",
    "presence",
    "status",
    "theme.mode",
    "theme.accent",
    "theme.name",
    "theme.value",
    "theme.muted",
    "theme.ok",
    "theme.warn",
    "theme.fail",
    "theme.path",
];

fn bad(key: &str, why: &str, hint: impl Into<String>) -> diagnostics::Error {
    Error::project(format!("{key}: {why}"), hint)
}

pub fn run(key: &str, value: &str) -> Result<()> {
    let root = std::path::Path::new(".");
    let mut cfg = config::read(root)?;

    if key == "theme.mode" {
        let mode = value.trim().to_ascii_lowercase();
        if !matches!(mode.as_str(), "dark" | "light") {
            return Err(bad(key, "must be dark or light", "distime set theme.mode dark"));
        }
        cfg.theme.get_or_insert_with(Default::default).mode = Some(mode);
        config::write(root, &cfg)?;
        ui::ok(&format!("{key} = {value}"));
        return Ok(());
    }

    if let Some(role) = key.strip_prefix("theme.") {
        let color_token = value.trim();
        if !theme::ROLES.contains(&role) {
            return Err(bad(
                key,
                "unknown theme role",
                format!("roles: {}", theme::ROLES.join(" ")),
            ));
        }
        if theme::named(color_token, colors::Scheme::Dark).is_none()
            && theme::named(color_token, colors::Scheme::Light).is_none()
        {
            let families = colors::palette_names().collect::<Vec<_>>().join(" ");
            return Err(bad(
                key,
                &format!("'{value}' is not a color name"),
                format!(
                    "families: {families}; use family.1 through family.12, family.dark.11, family.light.11, or #RRGGBB; browse with `distime colors`"
                ),
            ));
        }
        // Red is reserved for failure. Everything else wearing it is a lie.
        let family = color_token.split('.').next().unwrap_or(color_token).to_ascii_lowercase();
        if role != "fail" && matches!(family.as_str(), "red" | "tomato" | "ruby" | "crimson") {
            return Err(bad(
                key,
                "red is reserved for the fail role",
                "pick another color — a reader must be able to trust red",
            ));
        }
        let t = cfg.theme.get_or_insert_with(Default::default);
        let slot = match role {
            "accent" => &mut t.accent,
            "name" => &mut t.name,
            "value" => &mut t.value,
            "muted" => &mut t.muted,
            "ok" => &mut t.ok,
            "warn" => &mut t.warn,
            "fail" => &mut t.fail,
            _ => &mut t.path,
        };
        *slot = Some(color_token.to_ascii_lowercase());
        config::write(root, &cfg)?;
        ui::ok(&format!("{key} = {value}"));
        return Ok(());
    }

    match key {
        "app_id" => cfg.app_id = Some(value.into()),
        "guild_id" => cfg.guild_id = Some(value.into()),
        "database" => cfg.database = Some(value.into()),
        "message_content" => {
            cfg.message_content = Some(value.parse().map_err(|_| {
                bad(
                    key,
                    "must be true or false",
                    "distime set message_content true",
                )
            })?)
        }
        "color" => {
            if !config::COLORS.contains(&value) {
                return Err(bad(
                    key,
                    "unknown color mode",
                    format!("one of: {}", config::COLORS.join(" ")),
                ));
            }
            cfg.color = Some(value.into());
        }
        "log" => {
            if !config::LOGS.contains(&value) {
                return Err(bad(
                    key,
                    "unknown log level",
                    format!("one of: {}", config::LOGS.join(" ")),
                ));
            }
            cfg.log = Some(value.into());
        }
        "presence" => {
            if config::parse_presence(value).is_none() {
                return Err(bad(
                    key,
                    "expected \"<verb> <text>\"",
                    "verbs: playing, streaming, listening, watching, competing — e.g. \"watching gothamchess\"",
                ));
            }
            cfg.presence = Some(value.into());
            config::write(root, &cfg)?;
            ui::ok(&format!("{key} = {value}"));
            ui::note("applied at identify — restart distime to show it");
            return Ok(());
        }
        "status" => {
            if !config::STATUSES.contains(&value) {
                return Err(bad(
                    key,
                    "unknown status",
                    format!("one of: {}", config::STATUSES.join(" ")),
                ));
            }
            cfg.status = Some(value.into());
            config::write(root, &cfg)?;
            ui::ok(&format!("{key} = {value}"));
            ui::note("applied at identify — restart distime to show it");
            return Ok(());
        }
        "token" => {
            return Err(Error::project(
                "the token is set by `distime login`",
                "login validates it against Discord before saving — a typo here becomes a 4004 at boot",
            ));
        }
        other => {
            let hint = diagnostics::suggest(other, KEYS)
                .map(|s| format!(" — did you mean '{s}'?"))
                .unwrap_or_default();
            return Err(Error::project(
                format!("unknown setting '{other}'{hint}"),
                "distime explain set lists every key",
            ));
        }
    }
    config::write(root, &cfg)?;
    ui::ok(&format!("{key} = {value}"));
    Ok(())
}
