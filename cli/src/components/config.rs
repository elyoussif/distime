//! One hidden, distime-written file. The operator never hand-edits it:
//! `distime login` and `distime set` own it. Env still overrides, for CI.

use diagnostics::{Error, Result};
use std::{env, fs, path::Path};

pub const DIR: &str = ".distime";
pub const FILE: &str = ".distime/config.json";

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_content: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeFile>,
}

pub fn parse(src: &str) -> Result<ConfigFile> {
    serde_json::from_str(src).map_err(|e| {
        Error::manifest(FILE, src)
            .at(&[])
            .message(format!("{FILE} is invalid: {e}"))
            .label("invalid config")
            .help("distime writes this file — repair it with `distime set` or `distime login`")
            .build()
    })
}

pub fn read(root: &Path) -> Result<ConfigFile> {
    match fs::read_to_string(root.join(FILE)) {
        Ok(src) => parse(&src),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ConfigFile::default()),
        Err(e) => Err(Error::project(
            format!("failed to read {FILE}: {e}"),
            "check the file is readable",
        )),
    }
}

pub fn write(root: &Path, cfg: &ConfigFile) -> Result<()> {
    fs::create_dir_all(root.join(DIR))
        .map_err(|e| Error::internal(format!("failed to create {DIR}/: {e}")))?;
    let body = serde_json::to_string_pretty(cfg).unwrap_or_default();
    fs::write(root.join(FILE), format!("{body}\n"))
        .map_err(|e| Error::internal(format!("failed to write {FILE}: {e}")))
}

/// For overview and bug reports: everything except the secret.
pub fn redacted(cfg: &ConfigFile) -> serde_json::Value {
    let mut v = serde_json::to_value(cfg).unwrap_or_default();
    if v.get("token").is_some() {
        v["token"] = serde_json::json!("<set>");
    }
    v
}

pub fn placeholder(token: &str) -> bool {
    let t = token.trim();
    t.is_empty() || t.eq_ignore_ascii_case("your_bot_token_here") || t.contains("YOUR_BOT_TOKEN")
}

/// "watching gothamchess" → Discord's activity object.
pub fn parse_presence(s: &str) -> Option<serde_json::Value> {
    let (verb, rest) = s.trim().split_once(' ')?;
    let kind = match verb.to_ascii_lowercase().as_str() {
        "playing" => 0,
        "streaming" => 1,
        "listening" => 2,
        "watching" => 3,
        "competing" => 5,
        _ => return None,
    };
    let name = rest.trim();
    if name.is_empty() {
        return None;
    }
    Some(serde_json::json!({ "type": kind, "name": name }))
}

pub const STATUSES: &[&str] = &["online", "idle", "dnd", "invisible"];
pub const COLORS: &[&str] = &["auto", "always", "never"];
pub const LOGS: &[&str] = &["error", "warn", "info", "debug"];

/// One-time move from the old project.json + .env layout.
fn migrate(root: &Path) -> Result<ConfigFile> {
    let src = fs::read_to_string(root.join("project.json")).unwrap_or_default();
    let old: ConfigFile = serde_json::from_str(&src).unwrap_or_default();
    let cfg = ConfigFile {
        token: env::var("TOKEN").ok().or(old.token),
        ..old
    };
    write(root, &cfg)?;
    crate::components::ui::note(&format!(
        "migrated project.json → {FILE}; you can delete project.json and .env"
    ));
    Ok(cfg)
}

pub fn load() -> Result<runtime::Config> {
    let root = Path::new(".");
    let cfg = if root.join(FILE).exists() {
        read(root)?
    } else if root.join("project.json").exists() {
        migrate(root)?
    } else {
        ConfigFile::default()
    };
    let pick = |key: &str, fallback: Option<String>| env::var(key).ok().or(fallback);

    let token = pick("TOKEN", cfg.token)
        .filter(|t| !placeholder(t))
        .ok_or_else(|| Error::project("no bot token", "run `distime login`"))?;
    let app_id = pick("APP_ID", cfg.app_id)
        .ok_or_else(|| Error::project("app_id is missing", "run `distime login`"))?;
    let guild_id = pick("GUILD_ID", cfg.guild_id)
        .ok_or_else(|| Error::project("guild_id is missing", "run `distime login`"))?;
    let message_content = match env::var("MESSAGE_CONTENT") {
        Ok(v) => v
            .parse()
            .map_err(|_| Error::project("MESSAGE_CONTENT is not a boolean", "use true or false"))?,
        Err(_) => cfg.message_content.unwrap_or(false),
    };
    let database_path = pick("DATABASE", cfg.database).unwrap_or_else(|| "data".into());
    let presence = cfg.presence.as_deref().and_then(parse_presence);
    let status = cfg
        .status
        .filter(|s| STATUSES.contains(&s.as_str()))
        .unwrap_or_else(|| "online".into());

    Ok(runtime::Config {
        token,
        app_id,
        guild_id,
        message_content,
        database_path,
        presence,
        status,
    })
}
