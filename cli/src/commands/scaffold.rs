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
        "api/commands",
        "views",
        "assets",
        "tests/commands",
    ] {
        io(
            fs::create_dir_all(dir.join(directory)),
            &format!("create {directory} directory"),
        )?;
    }

    write_file(
        &dir.join("migrations/R__functions.surql"),
        "DEFINE FUNCTION OVERWRITE fn::app::greet($name: string) -> string {\n    \
             RETURN \"Hello from Distime, \" + $name + \"!\";\n};\n",
        "write the application function",
    )?;
    write_file(
        &dir.join("commands/hello.json"),
        "{\n  \"description\": \"Say hello\"\n}\n",
        "write the command declaration",
    )?;
    write_file(
        &dir.join("api/commands/hello.surql"),
        "DEFINE API OVERWRITE \"/commands/hello\"\n    \
             FOR post\n    PERMISSIONS NONE\n    THEN {\n        \
             fn::distime::reply({\n            \
             content: fn::app::greet(\"adventurer\"),\n            \
             ephemeral: true\n        })\n    };\n",
        "write the example API route",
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
    async fn scaffold_creates_a_root_application_that_passes_the_api_resolver() {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("distime-scaffold-{}-{nonce}", std::process::id()));

        run(&root, "lantern").expect("scaffolding should succeed");

        let project = root.join("lantern");
        let command = fs::read_to_string(project.join("commands/hello.json"))
            .expect("the starter command should exist");
        let migration = fs::read_to_string(project.join("migrations/R__functions.surql"))
            .expect("the starter migration should exist");
        let api = fs::read_to_string(project.join("api/commands/hello.surql"))
            .expect("the starter API should exist");

        assert!(
            !command.contains("steps"),
            "retired pipeline syntax must not be scaffolded"
        );
        assert!(migration.contains("fn::app::greet"));
        assert!(api.contains("/commands/hello"));
        assert!(api.contains("fn::distime::reply"));

        let (mut units, errors) = manifest::project::inspect(&project);
        assert!(errors.is_empty(), "scaffold manifest errors: {errors:#?}");
        let errors = manifest::project::resolve_apis(&mut units, &project).await;
        assert!(
            errors.is_empty(),
            "scaffold API resolution errors: {errors:#?}"
        );
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].name, manifest::project::APPLICATION_NAME);
        assert_eq!(
            units[0]
                .api_routes
                .commands
                .get("hello")
                .and_then(|route| route.api.as_deref()),
            Some("/commands/hello")
        );

        fs::remove_dir_all(&root).expect("temporary scaffold directory should be removed");
    }
}
