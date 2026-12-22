use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use diagnostics::{Error, Result};
use kernel::{
    registry::{SystemsRegistry, Work},
    scheduler::{ScheduleMsg, Spec},
};
use runtime::{
    Services,
    system::{BuildEnv, System, build_system},
};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, mpsc};

use crate::{Mock, Recorded, client, mock, table_rows};

pub struct Harness {
    pub services: Arc<Services>,
    pub systems: HashMap<String, System>,
    pub mock: Mock,
    scheduler: Mutex<mpsc::Receiver<ScheduleMsg>>,
    _lanes: Vec<[mpsc::Receiver<Work>; 4]>,
}

impl Harness {
    /// Build the single application against one in-memory database, matching
    /// the production loader and its migration/API installation order.
    pub async fn new(root: &Path) -> Result<Self> {
        let (mut units, mut errors) = manifest::project::inspect(root);
        errors.extend(manifest::project::check_collisions(&units));
        errors.extend(manifest::project::resolve_apis(&mut units, root).await);
        if !errors.is_empty() {
            return Err(Error::batch(errors));
        }

        let database = database::connect_memory()
            .await
            .map_err(|e| Error::internal(format!("memory database: {e}")))?;
        database::stdlib::bootstrap(&database)
            .await
            .map_err(|error| Error::internal(format!("standard-library bootstrap: {error}")))?;
        database::apply_project_schema(&database, root)
            .await
            .map_err(|error| Error::migration(format!("project migrations failed: {error}"), "fix the migration source and rerun distime test"))?;
        database::apis::apply_project_sources(&database, root)
            .await
            .map_err(|error| Error::api_source(format!("project API sources failed: {error}"), "fix the API definitions and rerun distime test"))?;
        let mock = mock(Vec::new()).await;
        let (tx, rx) = mpsc::channel(64);
        let services = Arc::new(Services {
            database,
            client: client(&mock),
            scheduler: tx,
        });
        let registry: SystemsRegistry = Default::default();
        let env = BuildEnv {
            services: &services,
            registry: &registry,
        };

        let mut systems = HashMap::new();
        let mut lanes = Vec::new();
        for unit in &units {
            let (system, rxs) = build_system(&env, unit).await?;
            registry
                .write()
                .await
                .insert(unit.name.clone(), system.handle.clone());
            systems.insert(unit.name.clone(), system);
            lanes.push(rxs);
        }

        Ok(Self {
            services,
            systems,
            mock,
            scheduler: Mutex::new(rx),
            _lanes: lanes,
        })
    }

    pub fn system(&self, name: &str) -> Result<&System> {
        self.systems.get(name).ok_or_else(|| {
            Error::project(
                format!("no system named '{name}'"),
                "the tests folder must live under systems/<system>/tests/",
            )
        })
    }

    pub async fn requests(&self) -> Vec<Recorded> {
        self.mock.requests().await
    }

    /// One-shot schedules enqueued by the application. Nothing fires: a test
    /// observes the scheduling request, not the clock.
    pub async fn schedules(&self) -> Vec<Value> {
        let mut rx = self.scheduler.lock().await;
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let ScheduleMsg::Add { system, job, spec } = msg
                && let Spec::Once { params, .. } = *spec
            {
                out.push(json!({ "system": system, "job": job, "params": params }));
            }
        }
        out
    }

    pub async fn rows(&self, _application: &str, table: &str) -> Vec<Value> {
        table_rows(&self.services.database, table).await
    }
}

// ── Cases ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    Event,
    Job,
    View,
    Function,
}

impl Kind {
    fn from_dir(name: &str) -> Option<Self> {
        Some(match name {
            "commands" => Kind::Command,
            "events" => Kind::Event,
            "jobs" => Kind::Job,
            "views" => Kind::View,
            "functions" => Kind::Function,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::Event => "event",
            Kind::Job => "job",
            Kind::View => "view",
            Kind::Function => "function",
        }
    }
}

pub struct Case {
    pub system: String,
    pub kind: Kind,
    /// `admin.close.json` addresses the route `admin/close`.
    pub route: String,
    pub path: PathBuf,
    pub spec: Value,
}

impl Case {
    pub fn label(&self) -> String {
        if self.system == "app" {
            format!("{} {}", self.kind.as_str(), self.route)
        } else {
            format!("{} · {} {}", self.system, self.kind.as_str(), self.route)
        }
    }
}

fn discover_directory(tests: &Path, application: &str, out: &mut Vec<Case>) {
    let Ok(kinds) = fs::read_dir(tests) else {
        return;
    };
    for kind in kinds.filter_map(|entry| entry.ok()) {
        let Some(kind_enum) = kind.file_name().to_str().and_then(Kind::from_dir) else {
            continue;
        };
        let Ok(files) = fs::read_dir(kind.path()) else {
            continue;
        };
        let mut files: Vec<PathBuf> = files
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        files.sort();
        for path in files {
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            let spec = serde_json::from_str(&source).unwrap_or(Value::Null);
            out.push(Case {
                system: application.to_owned(),
                kind: kind_enum,
                route: stem.replace('.', "/"),
                path,
                spec,
            });
        }
    }
}

pub fn discover(root: &Path) -> Vec<Case> {
    let mut out = Vec::new();
    if root.join("tests").is_dir() {
        discover_directory(
            &root.join("tests"),
            manifest::project::APPLICATION_NAME,
            &mut out,
        );
        return out;
    }

    // Compatibility for older projects whose fixtures remain nested.
    let Ok(applications) = fs::read_dir(root.join("systems")) else {
        return out;
    };
    for application in applications.filter_map(|entry| entry.ok()) {
        let Some(name) = application.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        discover_directory(&application.path().join("tests"), &name, &mut out);
    }
    out
}

// ── Invocation synthesis ────────────────────────────────────────────

fn text(spec: &Value, key: &str, fallback: &str) -> String {
    spec.get(key)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_owned()
}

fn command_payload(case: &Case) -> Value {
    let spec = &case.spec;
    let options = spec
        .get("options")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut parts: Vec<&str> = case.route.split('/').collect();
    let name = parts.remove(0);
    let mut leaf: Vec<Value> = options
        .iter()
        .map(|(k, v)| json!({ "name": k, "value": v }))
        .collect();
    while let Some(sub) = parts.pop() {
        leaf = vec![json!({ "type": 1, "name": sub, "options": leaf })];
    }
    json!({
        "id": "test-interaction",
        "token": "test-token",
        "application_id": "test-app",
        "type": 2,
        "guild_id": text(spec, "guild_id", "G1"),
        "channel_id": text(spec, "channel_id", "C1"),
        "member": { "user": { "id": text(spec, "user_id", "U1") } },
        "data": { "name": name, "options": leaf, "resolved": spec.get("resolved").cloned().unwrap_or(json!({})) },
    })
}

fn event_payload(case: &Case) -> Value {
    let spec = &case.spec;
    let mut payload = spec
        .get("payload")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    payload
        .entry("guild_id".to_string())
        .or_insert_with(|| json!(text(spec, "guild_id", "G1")));
    payload
        .entry("channel_id".to_string())
        .or_insert_with(|| json!(text(spec, "channel_id", "C1")));
    Value::Object(payload)
}

// ── Normalization + comparison ──────────────────────────────────────

/// Tokens and timestamps are generated per run; a test asserts shape, not
/// noise. Anything that looks generated becomes a stable placeholder.
pub fn normalize(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            for (key, v) in obj.iter_mut() {
                if key == "custom_id"
                    && let Some(s) = v.as_str()
                {
                    let base = s.split_once(':').map(|(b, _)| b).unwrap_or(s);
                    *v = json!(format!("{base}:<token>"));
                    continue;
                }
                normalize(v);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        Value::String(s) => {
            if s.len() >= 20
                && s.as_bytes().get(4) == Some(&b'-')
                && s.chars().take(4).all(|c| c.is_ascii_digit())
            {
                *s = "<time>".to_owned();
            }
        }
        _ => {}
    }
}

/// Partial match: every key the expectation names must be present and
/// agree. `"<any>"` accepts whatever is there.
fn subset(expected: &Value, actual: &Value, at: &str) -> Option<String> {
    if let Some(s) = expected.as_str()
        && s == "<any>"
    {
        return None;
    }
    match (expected, actual) {
        (Value::Object(want), Value::Object(got)) => {
            for (key, w) in want {
                let path = if at.is_empty() {
                    key.clone()
                } else {
                    format!("{at}.{key}")
                };
                match got.get(key) {
                    None => return Some(format!("{path}: missing")),
                    Some(g) => {
                        if let Some(diff) = subset(w, g, &path) {
                            return Some(diff);
                        }
                    }
                }
            }
            None
        }
        (Value::Array(want), Value::Array(got)) => {
            if want.len() != got.len() {
                return Some(format!(
                    "{at}: expected {} item(s), got {}",
                    want.len(),
                    got.len()
                ));
            }
            for (i, (w, g)) in want.iter().zip(got).enumerate() {
                if let Some(diff) = subset(w, g, &format!("{at}[{i}]")) {
                    return Some(diff);
                }
            }
            None
        }
        (w, g) if w == g => None,
        (w, g) => Some(format!("{at}: expected {w}, got {g}")),
    }
}

/// The message the user would actually see: an edit after a defer wins
/// over the original callback.
fn reply_of(requests: &[Recorded]) -> Value {
    let mut reply = Value::Null;
    for r in requests {
        if r.path.contains("/messages/@original") {
            reply = r.body.clone();
        } else if r.path.contains("/callback") && r.body["type"].as_u64() == Some(4) {
            reply = r.body["data"].clone();
        }
    }
    reply
}

fn outbound_of(requests: &[Recorded]) -> Value {
    Value::Array(
        requests
            .iter()
            .filter(|r| r.path.starts_with("/channels/") && r.path.ends_with("/messages"))
            .map(|r| r.body.clone())
            .collect(),
    )
}

// ── Running ─────────────────────────────────────────────────────────

pub struct Outcome {
    pub label: String,
    pub path: PathBuf,
    pub passed: bool,
    pub detail: Option<String>,
}

fn ok(case: &Case) -> Outcome {
    Outcome {
        label: case.label(),
        path: case.path.clone(),
        passed: true,
        detail: None,
    }
}

fn bad(case: &Case, detail: impl Into<String>) -> Outcome {
    Outcome {
        label: case.label(),
        path: case.path.clone(),
        passed: false,
        detail: Some(detail.into()),
    }
}

pub async fn run_case(root: &Path, case: &Case) -> Outcome {
    if !case.spec.is_object() {
        return bad(case, "the test file must be a JSON object");
    }
    let expect = case
        .spec
        .get("expect")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // Negative case: the manifest itself must fail to load.
    if let Some(want) = expect.get("load_error").and_then(Value::as_str) {
        let outcome = async {
            let (mut units, mut errs) = if case.system == manifest::project::APPLICATION_NAME {
                manifest::project::inspect(root)
            } else {
                let dir = root.join("systems").join(&case.system);
                match manifest::project::build_unit(&case.system, &dir) {
                    Ok(unit) => (vec![unit], Vec::new()),
                    Err(error) => (Vec::new(), vec![error]),
                }
            };
            if case.system == manifest::project::APPLICATION_NAME {
                errs.extend(manifest::project::resolve_apis(&mut units, root).await);
                errs.extend(manifest::project::check_collisions(&units));
            }
            if errs.is_empty() {
                Ok(())
            } else {
                Err(diagnostics::Error::batch(errs))
            }
        }
        .await;

        return match outcome {
            Ok(()) => bad(
                case,
                format!("expected a load error containing {want:?}, but it loaded"),
            ),
            Err(e) => {
                let got = e.to_string();
                if got.contains(want) {
                    ok(case)
                } else {
                    bad(
                        case,
                        format!("expected load error containing {want:?}, got: {got}"),
                    )
                }
            }
        };
    }

    let harness = match Harness::new(root).await {
        Ok(h) => h,
        Err(e) => return bad(case, format!("project did not load: {e}")),
    };
    let system = match harness.system(&case.system) {
        Ok(s) => s,
        Err(e) => return bad(case, e.to_string()),
    };

    let mut actual = Map::new();
    let run: Result<()> = async {
        match case.kind {
            Kind::Command => {
                runtime::router::route(system, &command_payload(case)).await?;
            }
            Kind::Event => {
                runtime::events::handle_event(system, &case.route, &event_payload(case)).await?;
            }
            Kind::Job => {
                let params = case.spec.get("params").cloned().unwrap_or(json!({}));
                runtime::jobs::handle_job(system, &case.route, params, None).await?;
            }
            Kind::View => {
                let view = system.state.routes.views.get(&case.route).ok_or_else(|| {
                    Error::project(
                        format!("no view named '{}'", case.route),
                        "the file name addresses the view",
                    )
                })?;
                let rows = case
                    .spec
                    .get("rows")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let (payload, _) = runtime::render::render_message(view, &rows).await?;
                actual.insert("render".into(), payload);
            }
            Kind::Function => {
                if !system.state.functions.contains_key(&case.route) {
                    return Err(Error::project(
                        format!("no function named '{}'", case.route),
                        "the file name addresses fn::<name>",
                    ));
                }
                let ctx = case.spec.get("ctx").cloned().unwrap_or(json!({}));
                let value =
                    database::call_function(&system.db, &case.system, &case.route, ctx).await?;
                actual.insert("return".into(), value);
            }
        }
        Ok(())
    }
    .await;

    if let Err(e) = run {
        let got = e.to_string();
        return match expect.get("error").and_then(Value::as_str) {
            Some(want) if got.contains(want) => ok(case),
            Some(want) => bad(
                case,
                format!("expected error containing {want:?}, got: {got}"),
            ),
            None => bad(case, format!("route failed: {got}")),
        };
    }

    let requests = harness.requests().await;
    actual.insert("reply".into(), reply_of(&requests));
    actual.insert("outbound".into(), outbound_of(&requests));
    actual.insert("schedules".into(), Value::Array(harness.schedules().await));
    actual.insert(
        "requests".into(),
        json!(requests.iter().map(|r| &r.path).collect::<Vec<_>>()),
    );

    if let Some(tables) = expect.get("db").and_then(Value::as_object) {
        let mut db = Map::new();
        for table in tables.keys() {
            db.insert(
                table.clone(),
                Value::Array(harness.rows(&case.system, table).await),
            );
        }
        actual.insert("db".into(), Value::Object(db));
    }

    let mut actual = Value::Object(actual);
    normalize(&mut actual);
    let mut expect = expect.clone();
    normalize(&mut expect);

    match subset(&expect, &actual, "") {
        None => ok(case),
        Some(diff) => bad(case, diff),
    }
}

fn hash_file(hash: &mut u64, path: &Path, root: &Path) {
    let rel = path.strip_prefix(root).unwrap_or(path);
    for byte in rel.to_string_lossy().bytes() {
        *hash ^= byte as u64;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
    if let Ok(bytes) = fs::read(path) {
        for byte in bytes {
            *hash ^= byte as u64;
            *hash = hash.wrapping_mul(0x100000001b3);
        }
    }
}

fn walk(hash: &mut u64, dir: &Path, root: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            walk(hash, &path, root);
        } else {
            hash_file(hash, &path, root);
        }
    }
}

pub fn fingerprint(root: &Path) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for directory in ["commands", "views", "api", "migrations", "assets", "tests"] {
        walk(&mut hash, &root.join(directory), root);
    }
    // Include legacy fixtures in the receipt while old projects are migrated.
    walk(&mut hash, &root.join("systems"), root);
    format!("{hash:016x}")
}

pub fn write_receipt(root: &Path, passed: usize) -> Result<()> {
    let dir = root.join(".distime");
    fs::create_dir_all(&dir)
        .map_err(|e| Error::internal(format!("failed to create .distime/: {e}")))?;
    let body = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "fingerprint": fingerprint(root),
        "passed": passed,
        "at": chrono::Utc::now().to_rfc3339(),
    });
    fs::write(
        dir.join("receipt.json"),
        serde_json::to_string_pretty(&body).unwrap_or_default(),
    )
    .map_err(|e| Error::internal(format!("failed to write the receipt: {e}")))?;
    Ok(())
}

pub fn receipt_is_fresh(root: &Path) -> bool {
    let Ok(src) = fs::read_to_string(root.join(".distime").join("receipt.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&src) else {
        return false;
    };
    value["fingerprint"].as_str() == Some(fingerprint(root).as_str())
        && value["version"].as_str() == Some(env!("CARGO_PKG_VERSION"))
}
