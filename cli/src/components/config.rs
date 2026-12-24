//! One hidden, distime-written file. The operator never hand-edits it:
//! `distime login` and `distime set` own it. Env still overrides, for CI.

use diagnostics::{Error, Result};
use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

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

fn config_file_for_read(root: &Path) -> std::io::Result<Option<PathBuf>> {
    let directory = root.join(DIR);
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{DIR}/ must be a real directory, not a symbolic link or file"),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }

    let path = directory.join("config.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(Some(path)),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{FILE} must be a regular file, not a symbolic link or special file"),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn read(root: &Path) -> Result<ConfigFile> {
    let Some(path) = config_file_for_read(root).map_err(|error| {
        Error::project(
            format!("refusing to read {FILE}: {error}"),
            "replace symbolic links with a regular .distime directory and config.json file",
        )
    })?
    else {
        return Ok(ConfigFile::default());
    };

    let src = fs::read_to_string(path).map_err(|error| {
        Error::project(
            format!("failed to read {FILE}: {error}"),
            "check the file is readable",
        )
    })?;
    parse(&src)
}

fn ensure_config_directory(root: &Path) -> std::io::Result<PathBuf> {
    let directory = root.join(DIR);
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{DIR}/ must be a real directory, not a symbolic link or file"),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    }

    // Re-check after creation in case another process raced the directory setup.
    let metadata = fs::symlink_metadata(&directory)?;
    if !metadata.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{DIR}/ must be a real directory, not a symbolic link or file"),
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

pub fn write(root: &Path, cfg: &ConfigFile) -> Result<()> {
    let directory = ensure_config_directory(root)
        .map_err(|error| Error::internal(format!("failed to prepare {DIR}/: {error}")))?;
    let body = serde_json::to_string_pretty(cfg)
        .map_err(|error| Error::internal(format!("failed to serialize {FILE}: {error}")))?;
    let contents = format!("{body}\n");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = directory.join(format!(".config.json.{}.{}.tmp", std::process::id(), nonce));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|error| {
        Error::internal(format!(
            "failed to create a private temporary config file: {error}"
        ))
    })?;

    if let Err(error) = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(Error::internal(format!("failed to write {FILE}: {error}")));
    }
    drop(file);

    if let Err(error) = fs::rename(&temporary, root.join(FILE)) {
        let _ = fs::remove_file(&temporary);
        return Err(Error::internal(format!(
            "failed to replace {FILE}: {error}"
        )));
    }

    #[cfg(unix)]
    fs::File::open(&directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            Error::internal(format!(
                "failed to sync {DIR}/ after writing {FILE}: {error}"
            ))
        })?;

    Ok(())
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

#[cfg(test)]
mod write_tests {
    use super::{ConfigFile, write};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_root() -> PathBuf {
        static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let sequence = NEXT_ROOT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "distime-config-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("temporary project should be created");
        path
    }

    #[test]
    fn config_replacement_leaves_one_complete_file() {
        let root = temp_root();
        let config = ConfigFile {
            token: Some("secret-token".into()),
            guild_id: Some("guild".into()),
            ..Default::default()
        };

        write(
            &root,
            &ConfigFile {
                token: Some("old-token".into()),
                ..Default::default()
            },
        )
        .expect("initial config should be written");
        write(&root, &config).expect("updated config should replace the old file");
        let contents = fs::read_to_string(root.join(super::FILE))
            .expect("replacement config should be readable");
        let parsed: ConfigFile =
            serde_json::from_str(&contents).expect("replacement should contain valid JSON");
        assert_eq!(parsed.token.as_deref(), Some("secret-token"));
        assert_eq!(parsed.guild_id.as_deref(), Some("guild"));

        let entries = fs::read_dir(root.join(super::DIR))
            .expect("config directory should be readable")
            .collect::<std::io::Result<Vec<_>>>()
            .expect("directory entries should be readable");
        assert_eq!(entries.len(), 1, "temporary files should be removed");

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn config_directory_and_secret_file_use_private_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root();
        write(
            &root,
            &ConfigFile {
                token: Some("secret-token".into()),
                ..Default::default()
            },
        )
        .expect("config should be written");

        let directory_mode = fs::metadata(root.join(super::DIR))
            .expect("config directory should exist")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::metadata(root.join(super::FILE))
            .expect("config file should exist")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(directory_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn config_read_rejects_a_symlinked_state_directory() {
        use std::os::unix::fs::symlink;

        let root = temp_root();
        let target = temp_root();
        fs::write(target.join("config.json"), r#"{"token":"external-secret"}"#)
            .expect("external config should be written");
        symlink(&target, root.join(super::DIR)).expect("state directory symlink should be created");

        assert!(
            super::read(&root).is_err(),
            "config must not be read through a .distime symlink"
        );

        fs::remove_file(root.join(super::DIR)).expect("symlink should be removed");
        fs::remove_dir_all(root).expect("temporary project should be removed");
        fs::remove_dir_all(target).expect("temporary target should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn config_read_rejects_a_symlinked_secret_file() {
        use std::os::unix::fs::symlink;

        let root = temp_root();
        let target = temp_root();
        fs::create_dir(root.join(super::DIR)).expect("state directory should be created");
        fs::write(target.join("secret.json"), r#"{"token":"external-secret"}"#)
            .expect("external secret should be written");
        symlink(target.join("secret.json"), root.join(super::FILE))
            .expect("config file symlink should be created");

        assert!(
            super::read(&root).is_err(),
            "config must not be read through a config.json symlink"
        );

        fs::remove_dir_all(root).expect("temporary project should be removed");
        fs::remove_dir_all(target).expect("temporary target should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn config_write_rejects_a_symlinked_state_directory() {
        use std::os::unix::fs::symlink;

        let root = temp_root();
        let target = temp_root();
        symlink(&target, root.join(super::DIR)).expect("state directory symlink should be created");

        assert!(
            write(&root, &ConfigFile::default()).is_err(),
            "config must not be written through a .distime symlink"
        );
        assert!(
            !target.join("config.json").exists(),
            "the symlink target must remain untouched"
        );

        fs::remove_file(root.join(super::DIR)).expect("symlink should be removed");
        fs::remove_dir_all(root).expect("temporary project should be removed");
        fs::remove_dir_all(target).expect("temporary target should be removed");
    }
}
