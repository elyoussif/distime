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
    let sys = dir.join("systems").join("example");
    io(
        fs::create_dir_all(sys.join("migrations")),
        "create migrations directory",
    )?;
    io(
        fs::create_dir_all(sys.join("commands")),
        "create commands directory",
    )?;
    io(
        fs::create_dir_all(sys.join("api").join("commands")),
        "create API commands directory",
    )?;

    write_file(
        &sys.join("migrations").join("R__functions.surql"),
        "DEFINE FUNCTION OVERWRITE fn::example::greet($name: string) -> string {\n    \
             RETURN \"Hello from Distime, \" + $name + \"!\";\n};\n",
        "write the example function",
    )?;
    write_file(
        &sys.join("commands").join("example.json"),
        "{\n  \"description\": \"Say hello\"\n}\n",
        "write the command file",
    )?;
    write_file(
        &sys.join("api").join("commands").join("example.surql"),
        "DEFINE API OVERWRITE \"/example/commands/example\"\n    \
             FOR post\n    PERMISSIONS NONE\n    THEN {\n        \
             fn::distime::reply({\n            \
             content: fn::example::greet(\"adventurer\"),\n            \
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
        "cd {name} && distime login && distime doctor && distime run"
    ));
    Ok(())
}

/// Name rules shared by scaffold commands: a valid system/bot name is a
/// lowercase identifier.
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

fn io(res: std::io::Result<()>, what: &str) -> Result<()> {
    res.map_err(|e| Error::internal(format!("failed to {what}: {e}")))
}

fn write_file(path: &Path, content: &str, what: &str) -> Result<()> {
    io(fs::write(path, content), what)
}
