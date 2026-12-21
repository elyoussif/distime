//! The API resolver: declarations + database inventory → one route table.
//! This is the symbol table every other subsystem reads.

use crate::types::{Defer, ParamSchema};
use database::{Connection, apis::ApiRef};
use diagnostics::{Error, Result};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub defer: Option<Defer>,
    pub owner_only: bool,
    pub limit: Option<u64>,
    pub ttl_secs: Option<i64>,
    pub params: HashMap<String, ParamSchema>,
}

#[derive(Clone, Debug)]
pub struct CommandRoute {
    /// None = render-only: no API, no transaction, no DB round-trip.
    pub api: Option<String>,
    pub render: Option<String>,
    pub pinned: Map<String, Value>,
    pub policy: Policy,
}

#[derive(Clone, Debug)]
pub struct EventRoute {
    pub name: String,
    pub api: String,
    pub ignore_bots: bool,
    pub channels: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct JobRoute {
    pub name: String,
    pub api: String,
    pub cron: Option<cron::Schedule>,
    pub params: HashMap<String, ParamSchema>,
}

#[derive(Clone, Debug, Default)]
pub struct RouteTable {
    pub commands: HashMap<String, CommandRoute>,
    pub components: HashMap<String, CommandRoute>,
    pub modals: HashMap<String, CommandRoute>,
    pub autocomplete: HashMap<String, String>,
    pub events: Vec<EventRoute>,
    pub jobs: HashMap<String, JobRoute>,
    pub intents: u64,
}

/// `systems/economy/commands/buy.json` → `/economy/commands/buy`
pub fn convention(system: &str, kind: &str, route: &str) -> String {
    format!("/{system}/{kind}/{route}")
}

/// Split an API path into (system, kind, rest). Reserved paths return None.
fn parse_path(path: &str) -> Option<(&str, &str, &str)> {
    let mut it = path.trim_start_matches('/').splitn(3, '/');
    let system = it.next()?;
    let kind = it.next()?;
    let rest = it.next()?;
    if system == "distime" || rest.is_empty() {
        return None;
    }
    Some((system, kind, rest))
}

struct Sources {
    /// API path → where it was defined, for spans.
    loc: HashMap<String, (PathBuf, usize, usize)>,
    errors: Vec<Error>,
}

fn scan_sources(root: &Path) -> Sources {
    let mut src = Sources {
        loc: HashMap::new(),
        errors: Vec::new(),
    };
    let Ok(systems) = std::fs::read_dir(root.join("systems")) else {
        return src;
    };
    for system in systems.filter_map(|e| e.ok()) {
        let dir = system.path().join("api");
        let mut files = Vec::new();
        walk_surql(&dir, &mut files);
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for def in database::surql_scan::api_definitions(&text) {
                if let Some((prev, _, _)) = src.loc.get(&def.path) {
                    src.errors.push(Error::project(
                        format!(
                            "API '{}' is defined twice: {} and {}",
                            def.path,
                            prev.display(),
                            file.display()
                        ),
                        "one path, one definition — remove or rename one",
                    ));
                }
                src.loc
                    .insert(def.path, (file.clone(), def.span.0, def.span.1));
            }
        }
    }
    src
}

fn walk_surql(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk_surql(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("surql") {
            out.push(p);
        }
    }
}

/// COMMENT carries runtime policy as a JSON object. Prose comments are ignored.
fn policy_of(api: &ApiRef, file: &Path, span: (usize, usize)) -> Result<(Policy, Value)> {
    let raw = match api.comment.as_deref().map(str::trim) {
        Some(s) if s.starts_with('{') => s,
        _ => return Ok((Policy::default(), Value::Null)),
    };
    let meta: Value = serde_json::from_str(raw).map_err(|e| {
        Error::source(
            file,
            &std::fs::read_to_string(file).unwrap_or_default(),
            span,
            format!("COMMENT is not valid JSON: {e}"),
            "COMMENT is either prose or a JSON policy object",
        )
    })?;
    // defer / owner_only / limit / ttl / params parsed here, reusing
    // parsers::parse_param_schema for the params block.
    Ok((policy_from_meta(&meta)?, meta))
}

pub async fn resolve(root: &Path, db: &Connection) -> (RouteTable, Vec<Error>) {
    let mut table = RouteTable::default();
    let mut errors = Vec::new();

    let apis = match database::apis::inventory(db).await {
        Ok(a) => a,
        Err(e) => {
            return (
                table,
                vec![Error::internal(format!(
                    "could not read API inventory: {e}"
                ))],
            );
        }
    };
    let sources = scan_sources(root);
    errors.extend(sources.errors);

    // 1. Reserved namespace.
    for path in apis.keys() {
        if path.starts_with("/distime/") && sources.loc.contains_key(path) {
            errors.push(Error::project(
                format!("'{path}' is in the reserved /distime/ namespace"),
                "the standard library owns /distime/*; pick another prefix",
            ));
        }
    }

    // 2. Declared kinds: commands, components, modals, autocomplete.
    //    `declared` comes from the existing JSON transforms, minus route harvesting.
    for (system, kind, route, span_file) in declared_routes(root, &mut errors) {
        let expected = convention(&system, kind, &route);
        let Some(api) = apis.get(&expected) else {
            errors.push(Error::project(
                format!("no API defined at '{expected}'"),
                format!("create systems/{system}/api/{kind}/{route}.surql with DEFINE API \"{expected}\" FOR post"),
            ));
            continue;
        };
        if !api.accepts_post() {
            errors.push(Error::project(
                format!(
                    "'{expected}' does not accept POST (defines: {})",
                    api.methods.join(", ")
                ),
                "distime invokes every route with POST",
            ));
            continue;
        }
        if !api.permissions_none {
            errors.push(Error::project(
                format!("'{expected}' is reachable without PERMISSIONS NONE"),
                "add PERMISSIONS NONE so only the in-process runtime can call it",
            ));
        }
        let loc = sources.loc.get(&expected);
        let (file, span) = loc
            .map(|(f, o, l)| (f.clone(), (*o, *l)))
            .unwrap_or((span_file.clone(), (0, 0)));
        match policy_of(api, &file, span) {
            Ok((policy, _)) => insert_declared(
                &mut table,
                kind,
                route,
                CommandRoute {
                    api: Some(expected),
                    render: None,
                    pinned: Map::new(),
                    policy,
                },
            ),
            Err(e) => errors.push(e),
        }
    }

    // 3. Discovered kinds: events and jobs come from the database, not JSON.
    for (path, api) in &apis {
        let Some((system, kind, rest)) = parse_path(path) else {
            continue;
        };
        if !sources.loc.contains_key(path) {
            continue;
        } // std or external
        let (file, off, len) = &sources.loc[path];
        let span = (*off, *len);
        match kind {
            "events" => {
                let Some(bits) = crate::intents::event_intents(rest) else {
                    errors.push(Error::source(
                        file,
                        &read(file),
                        span,
                        format!("unknown gateway event '{rest}'"),
                        "the path segment must be a Discord event name, e.g. message_create",
                    ));
                    continue;
                };
                table.intents |= bits;
                let (_, meta) = policy_of(api, file, span).unwrap_or_default();
                table.events.push(EventRoute {
                    name: rest.to_owned(),
                    api: path.clone(),
                    ignore_bots: meta["ignore_bots"].as_bool().unwrap_or(false),
                    channels: meta["channels"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                });
            }
            "jobs" => {
                let (_, meta) = match policy_of(api, file, span) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };
                match crate::parsers::parse_job_meta(rest, &meta, file, &read(file), span) {
                    Ok(job) => {
                        table.jobs.insert(
                            format!("{system}/{rest}"),
                            JobRoute {
                                name: rest.to_owned(),
                                api: path.clone(),
                                cron: job.0,
                                params: job.1,
                            },
                        );
                    }
                    Err(e) => errors.push(e),
                }
            }
            _ => {}
        }
    }

    (table, errors)
}
