use std::{fs, path::Path};

use diagnostics::{Error, Result};

pub fn run(root: &Path, name: &str) -> Result<()> {
    validate_name(name)?;
    let dir = root.join(name);
    if dir.exists() {
        return Err(Error::project(
            format!("directory '{}' already exists", dir.display()),
            "either delete this directory or use a different name",
        ));
    }

    for directory in [
        "migrations",
        "commands",
        "views",
        "events",
        "jobs",
        "assets",
        "tests",
    ] {
        io(
            fs::create_dir_all(dir.join(directory)),
            &format!("create {directory} directory"),
        )?;
    }

    write_file(
        &dir.join("commands/hello.surql"),
        r#"DEFINE FUNCTION OVERWRITE fn::app::greet($name: string) -> string {
    RETURN "Hello from Distime, " + $name + "!";
};

DEFINE API OVERWRITE "/h3y"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: fn::app::greet("adventurer"),
            ephemeral: true
        });
    };

RETURN fn::distime::declare::command({
    id: "h3y",
    description: "Say hello",
    options: []
});
"#,
        "write the self-contained hello command",
    )?;

    crate::components::config::write(
        &dir,
        &crate::components::config::ConfigFile {
            database: Some("data".into()),
            ..Default::default()
        },
    )?;
    write_file(
        &dir.join(".gitignore"),
        ".distime/\ndata/\n",
        "write .gitignore",
    )?;

    crate::components::ui::ok(&format!("created {name}"));
    crate::components::ui::note(&format!(
        "cd {name} && distime login && distime lint && distime doctor && distime run"
    ));
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !ok {
        return Err(Error::project(
            format!("name '{name}' must be 1-32 lowercase letters, numbers, '_' or '-'"),
            "pick a different name that fits these rules",
        ));
    }
    Ok(())
}

fn io(result: std::io::Result<()>, what: &str) -> Result<()> {
    result.map_err(|error| Error::internal(format!("failed to {what}: {error}")))
}

fn write_file(path: &Path, content: &str, what: &str) -> Result<()> {
    io(fs::write(path, content), what)
}

#[cfg(test)]
mod tests {
    use super::run;
    use std::{fs, time::SystemTime};

    #[tokio::test]
    async fn scaffold_creates_a_feature_source_application_that_passes_the_resolver() {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("distime-scaffold-{}-{nonce}", std::process::id()));

        run(&root, "lantern").expect("scaffolding should succeed");

        let project = root.join("lantern");
        let command = fs::read_to_string(project.join("commands/hello.surql"))
            .expect("the self-contained command should exist");

        assert!(command.contains("fn::app::greet"));
        assert!(command.contains("/h3y"));
        assert!(command.contains("fn::distime::reply"));
        assert!(command.contains("fn::distime::declare::command"));
        assert!(!project.join("api").exists());
        assert!(!project.join("commands/hello.json").exists());
        assert!(project.join("tests").is_dir());
        assert!(!project.join("tests/commands").exists());

        let (mut units, errors) = manifest::project::inspect(&project);
        assert!(errors.is_empty(), "scaffold manifest errors: {errors:#?}");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].feature_sources.len(), 1);
        let errors = manifest::project::resolve_apis(&mut units, &project).await;
        assert!(
            errors.is_empty(),
            "scaffold feature-source resolution errors: {errors:#?}"
        );
        assert_eq!(units[0].name, manifest::project::APPLICATION_NAME);
        assert_eq!(
            units[0]
                .api_routes
                .commands
                .get("hello")
                .and_then(|route| route.api.as_deref()),
            Some("/h3y")
        );

        fs::remove_dir_all(&root).expect("temporary scaffold directory should be removed");
    }
}
