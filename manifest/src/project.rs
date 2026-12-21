use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use database::functions::{self, FunctionRef};
use diagnostics::{Error, Result};
use serde_json::Value;

use crate::{build::build_manifest, types::StepRef};

/// One system, fully parsed and finalized. Everything lint needs.
#[derive(Clone)]
pub struct SystemUnit {
    pub name: String,
    pub dir: PathBuf,
    pub routes: crate::types::Routes,
    pub api_routes: crate::resolve::RouteTable,
    pub functions: HashMap<String, FunctionRef>,
    pub commands: Vec<Value>,
    pub assets: HashMap<String, crate::types::Asset>,
}

pub fn build_unit(name: &str, dir: &Path) -> Result<SystemUnit> {
    let manifest = build_manifest(name, dir)?;
    Ok(SystemUnit {
        name: name.to_string(),
        dir: dir.to_path_buf(),
        routes: manifest.routes,
        api_routes: crate::resolve::RouteTable::default(),
        functions: HashMap::new(),
        commands: manifest.commands,
        assets: manifest.assets,
    })
}

/// Parse every system directory, collecting per-system errors instead of
/// stopping at the first.
pub fn inspect(systems_dir: &Path) -> (Vec<SystemUnit>, Vec<Error>) {
    let mut units = Vec::new();
    let mut errors = Vec::new();

    let entries = match fs::read_dir(systems_dir) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(Error::project(
                format!("failed to read systems/ at {}: {e}", systems_dir.display()),
                "run distime from the project root, or create systems/<name>/",
            ));
            return (units, errors);
        }
    };

    let mut dirs: Vec<_> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    if dirs.is_empty() {
        errors.push(Error::project(
            format!("no systems found in {}", systems_dir.display()),
            "create systems/<name>/ with commands/, handlers/, or views/",
        ));
    }

    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            errors.push(Error::project(
                format!("system dir '{}' is not valid UTF-8", dir.display()),
                "rename the directory",
            ));
            continue;
        };
        match build_unit(name, &dir) {
            Ok(unit) => units.push(unit),
            Err(e) => errors.push(e),
        }
    }
    (units, errors)
}

/// Every route needs something that actually runs. A route made only of
/// `finally` steps would never respond, and neither would an empty one.
pub fn check_shapes(units: &[SystemUnit]) -> Vec<Error> {
    let mut out = Vec::new();
    for unit in units {
        let mut routes: Vec<(String, &[StepRef], bool)> = Vec::new();
        for (path, r) in &unit.routes.commands {
            routes.push((format!("command '{path}'"), &r.steps, r.render.is_some()));
        }
        for (id, r) in &unit.routes.components {
            routes.push((format!("component '{id}'"), &r.steps, false));
        }
        for (id, r) in &unit.routes.modals {
            routes.push((format!("modal '{id}'"), &r.steps, false));
        }
        for r in &unit.routes.events {
            routes.push((format!("event '{}'", r.name), &r.steps, false));
        }
        for (name, r) in &unit.routes.jobs {
            routes.push((format!("job '{name}'"), &r.steps, false));
        }
        for (what, steps, has_render) in routes {
            if steps.iter().any(|s| !s.finally) || has_render {
                continue;
            }
            let help = if steps.is_empty() {
                "add \"steps\": [{ \"name\": \"...\" }], or give the command a \"render\""
            } else {
                "every step is marked finally -- add a normal step that produces the response"
            };
            out.push(Error::project(
                format!("{what} in system '{}' has no step that runs", unit.name),
                help,
            ));
        }
    }
    out
}

/// Fill each unit's function inventory from its migrations on a throwaway
/// Mem database. A system whose migrations fail is removed and its error
/// reported: a unit without its functions cannot be validated.
pub async fn resolve(units: &mut Vec<SystemUnit>) -> Vec<Error> {
    let mut errors = Vec::new();
    let mut keep = Vec::with_capacity(units.len());
    for unit in units.iter_mut() {
        match functions::for_system(&unit.dir).await {
            Ok(fns) => {
                unit.functions = fns;
                keep.push(true);
            }
            Err(e) => {
                errors.push(Error::project(
                    format!("system '{}' could not load its functions: {e}", unit.name),
                    "functions live in migrations/*.surql — fix the file named in the error",
                ));
                keep.push(false);
            }
        }
    }
    let mut it = keep.into_iter();
    units.retain(|_| it.next().unwrap_or(false));
    errors
}

pub fn signature(f: &FunctionRef) -> String {
    f.args
        .iter()
        .map(|a| format!("${}: {}", a.name, a.kind))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn check_all(units: &[SystemUnit]) -> Vec<Error> {
    let mut out = check_collisions(units);
    out.extend(check_shapes(units));
    out.extend(check_local_functions(units));
    out.extend(check_remote_contracts(units));
    out
}

/// The load-time guarantee, reborn: every local step and autocomplete must
/// resolve to a PRIVATE, ctx-shaped function. File existence became
/// signature checking.
pub fn check_local_functions(units: &[SystemUnit]) -> Vec<Error> {
    let mut out = Vec::new();
    for unit in units {
        let mut refs: Vec<(String, String)> = Vec::new();
        for (path, r) in &unit.routes.commands {
            for s in r.steps.iter().filter(|s| s.system.is_none()) {
                refs.push((format!("command '{path}'"), s.name.clone()));
            }
        }
        for (id, r) in unit
            .routes
            .components
            .iter()
            .chain(unit.routes.modals.iter())
        {
            for s in r.steps.iter().filter(|s| s.system.is_none()) {
                refs.push((format!("component '{id}'"), s.name.clone()));
            }
        }
        for r in &unit.routes.events {
            for s in r.steps.iter().filter(|s| s.system.is_none()) {
                refs.push((format!("event '{}'", r.name), s.name.clone()));
            }
        }
        for (name, r) in &unit.routes.jobs {
            for s in r.steps.iter().filter(|s| s.system.is_none()) {
                refs.push((format!("job '{name}'"), s.name.clone()));
            }
        }
        for (path, a) in &unit.routes.autocomplete {
            refs.push((format!("autocomplete '{path}'"), a.handler.clone()));
        }
        for (what, name) in refs {
            match unit.functions.get(&name) {
                None => out.push(Error::project(
                    format!("{what} in system '{}' calls fn::{name}, which no migration defines", unit.name),
                    format!("define it in systems/{}/migrations/: DEFINE FUNCTION fn::{name}($ctx: object) {{ ... }}", unit.name),
                )),
                Some(f) if f.public => out.push(Error::project(
                    format!("{what} in system '{}' calls pub function fn::{name}", unit.name),
                    "pub functions are typed endpoints, not pipeline steps — call it with a \"system\" key, or wrap it in a private fn",
                )),
                Some(f) if !f.is_step_shaped() => out.push(Error::project(
                    format!("{what} in system '{}' calls fn::{name}, which is not step-shaped ({})", unit.name, signature(f)),
                    "a pipeline step takes exactly one argument: ($ctx: object)",
                )),
                Some(_) => {}
            }
        }
    }
    out
}

/// Remote steps must resolve to a pub handler on a system that exists.
/// Sync -- no registry, no awaits.
pub fn check_remote_contracts(units: &[SystemUnit]) -> Vec<Error> {
    let by_name: HashMap<&str, &SystemUnit> = units.iter().map(|u| (u.name.as_str(), u)).collect();
    let mut out = Vec::new();
    for unit in units {
        let mut routes: Vec<(String, &[StepRef])> = Vec::new();
        for (path, r) in &unit.routes.commands {
            routes.push((format!("command '{path}'"), &r.steps));
        }
        for (id, r) in &unit.routes.components {
            routes.push((format!("component '{id}'"), &r.steps));
        }
        for (id, r) in &unit.routes.modals {
            routes.push((format!("modal '{id}'"), &r.steps));
        }
        for r in &unit.routes.events {
            routes.push((format!("event '{}'", r.name), &r.steps));
        }
        for (name, r) in &unit.routes.jobs {
            routes.push((format!("job '{name}'"), &r.steps));
        }
        for (what, steps) in routes {
            for step in steps.iter().filter(|s| s.system.is_some()) {
                let target = step.system.as_deref().unwrap_or_default();
                match by_name.get(target).and_then(|t| t.functions.get(&step.name)) {
                    None => out.push(Error::project(
                        format!("{what} in system '{}' calls {target}::{}, but that system defines no fn::pub::{}", unit.name, step.name, step.name),
                        format!("define DEFINE FUNCTION fn::pub::{}(...) in {target}'s migrations", step.name),
                    )),
                    Some(f) if !f.public => out.push(Error::project(
                        format!("{what} in system '{}' calls {target}::{}, but fn::{} is private", unit.name, step.name, step.name),
                        format!("rename it to fn::pub::{} to publish it", step.name),
                    )),
                    Some(_) => {}
                }
            }
        }
    }
    out
}

/// Component ids, command names, and job names are global: a collision means
/// two systems would fight over the same click, or the same registration.
pub fn check_collisions(units: &[SystemUnit]) -> Vec<Error> {
    let (mut ids, mut cmds, mut jobs): (
        HashMap<String, String>,
        HashMap<String, String>,
        HashMap<String, String>,
    ) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut out = Vec::new();
    for unit in units {
        for (view_name, view) in &unit.routes.views {
            let mut entries = Vec::new();
            if let Some((id, _)) = &view.modal_route {
                entries.push((id.clone(), format!("modal view '{view_name}'")));
            }
            for id in view.component_routes.keys() {
                entries.push((id.clone(), format!("view '{view_name}' component")));
            }
            for (id, what) in entries {
                match ids.get(&id) {
                    Some(other) => out.push(Error::project(
                        format!(
                            "component id '{id}' collides: {other} and system '{}' {what}",
                            unit.name
                        ),
                        "rename one of them",
                    )),
                    None => {
                        ids.insert(id, format!("system '{}' {what}", unit.name));
                    }
                };
            }
        }
        for payload in &unit.commands {
            let cmd = payload["name"].as_str().unwrap_or_default().to_string();
            match cmds.get(&cmd) {
                Some(other) => out.push(Error::project(
                    format!(
                        "command '{cmd}' is declared by both {other} and system '{}'",
                        unit.name
                    ),
                    "rename one of them",
                )),
                None => {
                    cmds.insert(cmd, format!("system '{}'", unit.name));
                }
            };
        }
        for job in unit.routes.jobs.keys() {
            match jobs.get(job) {
                Some(other) => out.push(Error::project(
                    format!(
                        "job '{job}' is declared by both {other} and system '{}'",
                        unit.name
                    ),
                    "rename one of them",
                )),
                None => {
                    jobs.insert(job.clone(), format!("system '{}'", unit.name));
                }
            };
        }
    }
    out
}

/// Advisory: a handler nobody runs and nobody calls. Pub handlers are API,
/// so they never warn.
pub fn unused_functions(units: &[SystemUnit]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for unit in units {
        for (name, function) in &unit.functions {
            if function.public {
                continue;
            }
            let local =
                |steps: &[StepRef]| steps.iter().any(|s| s.system.is_none() && &s.name == name);
            let referenced = unit.routes.commands.values().any(|r| local(&r.steps))
                || unit
                    .routes
                    .components
                    .values()
                    .chain(unit.routes.modals.values())
                    .any(|r| local(&r.steps))
                || unit.routes.events.iter().any(|r| local(&r.steps))
                || unit.routes.jobs.values().any(|r| local(&r.steps))
                || unit
                    .routes
                    .autocomplete
                    .values()
                    .any(|a| &a.handler == name);
            if !referenced {
                out.push((unit.name.clone(), name.clone()));
            }
        }
    }
    out
}

/// Advisory: a function live in the database that no migration currently
/// defines. Deleting one from an R-file does not REMOVE it -- the old body
/// keeps serving until a versioned migration removes it.
pub fn ghost_functions(units: &[SystemUnit]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for unit in units {
        for (name, f) in &unit.functions {
            if f.source.is_none() {
                out.push((unit.name.clone(), name.clone()));
            }
        }
    }
    out.sort();
    out
}

/// Advisory: an R-file that DEFINEs without OVERWRITE. On re-run the plain
/// form errors out, and IF NOT EXISTS silently keeps the old body.
pub fn repeatable_without_overwrite(units: &[SystemUnit]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for unit in units {
        let Ok(entries) = fs::read_dir(unit.dir.join("migrations")) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("R__")
                || path.extension().and_then(|e| e.to_str()) != Some("surql")
            {
                continue;
            }
            let Ok(sql) = fs::read_to_string(&path) else {
                continue;
            };
            let up = sql.to_ascii_uppercase();
            let mut rest = up.as_str();
            while let Some(at) = rest.find("DEFINE FUNCTION") {
                let after = &rest[at + "DEFINE FUNCTION".len()..];
                if !after
                    .split("FN::")
                    .next()
                    .unwrap_or("")
                    .contains("OVERWRITE")
                {
                    out.push((unit.name.clone(), name.to_string()));
                    break;
                }
                rest = after;
            }
        }
    }
    out
}
