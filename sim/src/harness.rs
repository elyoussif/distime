use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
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
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::{Mock, Recorded, client, mock, table_rows};

const SCHEDULER_BARRIER_PREFIX: &str = "__distime_simulator_barrier__";
const MAX_SCRIPT_STEPS: usize = 32;
const TEST_LIBRARY: &str = include_str!("test_library.surql");
static SCHEDULER_BARRIER_SEQUENCE: AtomicU64 = AtomicU64::new(0);

type SchedulerBarriers = Arc<Mutex<BTreeMap<String, oneshot::Sender<()>>>>;

pub struct Harness {
    pub services: Arc<Services>,
    pub application: System,
    pub mock: Mock,
    scheduler_observations: Arc<Mutex<Vec<Value>>>,
    scheduler_barriers: SchedulerBarriers,
    scheduler_task: tokio::task::JoinHandle<()>,
    _lanes: Vec<[mpsc::Receiver<Work>; 4]>,
}

fn spawn_scheduler_collector(
    mut receiver: mpsc::Receiver<ScheduleMsg>,
    observations: Arc<Mutex<Vec<Value>>>,
    barriers: SchedulerBarriers,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(message) = receiver.recv().await {
            match message {
                ScheduleMsg::CompleteOnce { id } if id.starts_with(SCHEDULER_BARRIER_PREFIX) => {
                    if let Some(sender) = barriers.lock().await.remove(&id) {
                        let _ = sender.send(());
                    }
                }
                message => observations
                    .lock()
                    .await
                    .push(schedule_message_value(message)),
            }
        }
    })
}

impl Harness {
    /// Build the single application against one in-memory database, matching
    /// the production loader and its migration/API installation order.
    pub async fn new(root: &Path) -> Result<Self> {
        Self::new_with_responses(root, Vec::new()).await
    }

    /// Build the application with an ordered queue of mocked Discord HTTP
    /// responses. Unconfigured requests receive an empty 204 response.
    pub async fn new_with_responses(root: &Path, responses: Vec<(u16, Value)>) -> Result<Self> {
        let (mut units, mut errors) = manifest::project::inspect(root);
        errors.extend(manifest::project::resolve_apis(&mut units, root).await);
        errors.extend(manifest::project::check_collisions(&units));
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
            .map_err(|error| {
                Error::migration(
                    format!("project migrations failed: {error}"),
                    "fix the migration source and rerun distime test",
                )
            })?;
        let unit = units.into_iter().next().ok_or_else(|| {
            Error::project(
                "the application has no loadable resources",
                "create commands/, views/, events/, jobs/, or migrations/ at the project root",
            )
        })?;
        database::apis::apply_feature_sources(&database, &unit.feature_sources)
            .await
            .map_err(|error| {
                Error::api_source(
                    format!("project feature sources failed: {error}"),
                    "fix the owning .surql feature source and rerun distime test",
                )
            })?;
        database
            .query(TEST_LIBRARY)
            .await
            .map_err(|error| Error::internal(format!("test library transport failed: {error}")))?
            .check()
            .map_err(|error| {
                Error::internal(format!("test library installation failed: {error}"))
            })?;
        let mock = mock(responses).await.map_err(|error| {
            Error::internal(format!("could not start mock Discord HTTP server: {error}"))
        })?;
        let (tx, rx) = mpsc::channel(64);
        let scheduler_observations = Arc::new(Mutex::new(Vec::new()));
        let scheduler_barriers = Arc::new(Mutex::new(BTreeMap::new()));
        let scheduler_task = spawn_scheduler_collector(
            rx,
            scheduler_observations.clone(),
            scheduler_barriers.clone(),
        );
        let services = Arc::new(Services {
            database,
            client: client(&mock),
            scheduler: tx,
            guild_id: "G1".to_owned(),
        });
        let registry: SystemsRegistry = Default::default();
        let env = BuildEnv {
            services: &services,
            registry: &registry,
        };

        let (application, lanes) = build_system(&env, &unit).await?;
        registry
            .write()
            .await
            .insert(unit.name, application.handle.clone());
        runtime::register_recurring(&registry, &services.scheduler).await?;
        runtime::register_pending(&services.database, &registry, &services.scheduler).await?;

        Ok(Self {
            services,
            application,
            mock,
            scheduler_observations,
            scheduler_barriers,
            scheduler_task,
            _lanes: vec![lanes],
        })
    }

    pub fn application(&self) -> &System {
        &self.application
    }

    pub async fn requests(&self) -> Vec<Recorded> {
        self.mock.requests().await
    }

    /// Scheduler registrations and lifecycle messages observed by the
    /// harness. A background collector drains the bounded channel continuously,
    /// so scheduling more than its capacity cannot deadlock a test. No clock
    /// is advanced and no scheduled job is executed.
    pub async fn schedules(&self) -> std::result::Result<Vec<Value>, String> {
        // A barrier sent through the same bounded channel confirms that all
        // preceding scheduler messages have been collected before the snapshot.
        let sequence = SCHEDULER_BARRIER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let id = format!("{SCHEDULER_BARRIER_PREFIX}{sequence}");
        let (sender, receiver) = oneshot::channel();
        self.scheduler_barriers
            .lock()
            .await
            .insert(id.clone(), sender);
        if self
            .services
            .scheduler
            .send(ScheduleMsg::CompleteOnce { id: id.clone() })
            .await
            .is_err()
        {
            self.scheduler_barriers.lock().await.remove(&id);
            return Err("the simulator scheduler collector is no longer available".into());
        }
        receiver.await.map_err(|_| {
            "the simulator scheduler collector stopped before the snapshot barrier".to_owned()
        })?;

        let mut observations = self.scheduler_observations.lock().await;
        let mut out = std::mem::take(&mut *observations);
        out.sort_by_cached_key(|message| serde_json::to_string(message).unwrap_or_default());
        Ok(out)
    }

    pub async fn rows(&self, table: &str) -> std::result::Result<Vec<Value>, String> {
        table_rows(&self.services.database, table).await
    }
}

fn schedule_message_value(message: ScheduleMsg) -> Value {
    match message {
        ScheduleMsg::Add { system, job, spec } => match *spec {
            Spec::Recurring(schedule) => json!({
                "application": system,
                "job": job,
                "kind": "recurring",
                "cron": schedule.to_string(),
            }),
            Spec::Once { params, id, .. } => json!({
                "application": system,
                "job": job,
                "kind": "once",
                "id": id,
                "params": params,
            }),
        },
        ScheduleMsg::RemoveRecurring { system, job } => json!({
            "operation": "remove_recurring",
            "application": system,
            "job": job,
        }),
        ScheduleMsg::CompleteOnce { id } => json!({
            "operation": "complete_once",
            "id": id,
        }),
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.scheduler_task.abort();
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

#[derive(Debug)]
pub struct Case {
    pub kind: Kind,
    /// `admin.close.json` addresses the route `admin/close`.
    pub route: String,
    pub path: PathBuf,
    pub spec: Value,
}

impl Case {
    pub fn label(&self) -> String {
        format!("{} {}", self.kind.as_str(), self.route)
    }
}

fn valid_case_stem(stem: &str, kind: Kind) -> bool {
    if stem.is_empty() {
        return false;
    }
    stem.split('.').all(|segment| {
        !segment.is_empty()
            && segment.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || byte == b'_'
                    || byte == b'-'
                    || (kind == Kind::Function && byte == b':')
            })
    })
}

/// Discover fixtures without silently dropping unreadable, malformed, or
/// misplaced test files. Case order is stable across filesystems.
pub fn discover(root: &Path) -> Result<Vec<Case>> {
    let tests = root.join("tests");
    let metadata = match fs::symlink_metadata(&tests) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Error::internal(format!(
                "could not inspect tests/: {error}"
            )));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(Error::project(
            "'tests/' must be a regular directory",
            "create tests/ and place fixtures in tests/commands/, events/, jobs/, views/, or functions/",
        ));
    }

    let mut groups = Vec::new();
    for entry in fs::read_dir(&tests)
        .map_err(|error| Error::internal(format!("could not read tests/: {error}")))?
    {
        let entry = entry.map_err(|error| {
            Error::internal(format!("could not read an entry in tests/: {error}"))
        })?;
        let kind = entry.file_type().map_err(|error| {
            Error::internal(format!(
                "could not inspect '{}': {error}",
                entry.path().display()
            ))
        })?;
        if kind.is_file() {
            // A README or other note may live beside the fixture folders.
            continue;
        }
        if kind.is_symlink() || !kind.is_dir() {
            return Err(Error::project(
                format!("unsupported entry '{}' in tests/", entry.path().display()),
                "use regular fixture directories; symbolic links and special files are not followed",
            ));
        }
        let name = entry.file_name();
        let folder = name.to_str().ok_or_else(|| {
            Error::project(
                format!(
                    "test folder '{}' is not valid UTF-8",
                    entry.path().display()
                ),
                "rename the folder using a supported fixture kind",
            )
        })?;
        let kind = Kind::from_dir(folder).ok_or_else(|| {
            Error::project(
                format!("unknown test fixture folder 'tests/{folder}/'"),
                "supported folders are commands/, events/, jobs/, views/, and functions/",
            )
        })?;
        groups.push((kind, entry.path()));
    }
    groups.sort_by(|left, right| left.1.cmp(&right.1));

    let mut cases = Vec::new();
    for (kind, directory) in groups {
        let entries = fs::read_dir(&directory).map_err(|error| {
            Error::internal(format!("could not read '{}': {error}", directory.display()))
        })?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                Error::internal(format!(
                    "could not read an entry in '{}': {error}",
                    directory.display()
                ))
            })?;
            let file_type = entry.file_type().map_err(|error| {
                Error::internal(format!(
                    "could not inspect '{}': {error}",
                    entry.path().display()
                ))
            })?;
            if file_type.is_symlink() || !file_type.is_file() {
                return Err(Error::project(
                    format!(
                        "test fixture '{}' must be a regular file",
                        entry.path().display()
                    ),
                    "fixture folders are flat; encode subcommand paths with dots in the JSON file name",
                ));
            }
            let path = entry.path();
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    Error::project(
                        format!("test fixture '{}' has no valid file name", path.display()),
                        "use UTF-8 fixture file names ending in .json",
                    )
                })?;
            if file_name == ".gitkeep" {
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                return Err(Error::project(
                    format!(
                        "unsupported file '{}' in a fixture directory",
                        path.display()
                    ),
                    "fixture directories contain only .json files; keep documentation at the tests/ root",
                ));
            }
            paths.push(path);
        }
        paths.sort();

        for path in paths {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| {
                    Error::project(
                        format!("test fixture '{}' has no valid file name", path.display()),
                        "name fixtures with the route they exercise, such as admin.close.json",
                    )
                })?;
            if !valid_case_stem(stem, kind) {
                return Err(Error::project(
                    format!(
                        "test fixture '{}' has an invalid route name",
                        path.display()
                    ),
                    "use dot-separated route segments containing letters, numbers, underscores, or hyphens",
                ));
            }
            let source = fs::read_to_string(&path).map_err(|error| {
                Error::internal(format!(
                    "could not read test fixture '{}': {error}",
                    path.display()
                ))
            })?;
            let spec: Value = serde_json::from_str(&source).map_err(|error| {
                Error::project(
                    format!("test fixture '{}' is invalid JSON: {error}", path.display()),
                    "repair the fixture JSON and rerun distime test",
                )
            })?;
            if !spec.is_object() {
                return Err(Error::project(
                    format!(
                        "test fixture '{}' must contain a JSON object",
                        path.display()
                    ),
                    "put invocation inputs and an optional expect object at the top level",
                ));
            }
            cases.push(Case {
                kind,
                route: stem.replace('.', "/"),
                path,
                spec,
            });
        }
    }
    cases.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(cases)
}

#[derive(Clone, Debug)]
pub struct ScriptCase {
    pub name: String,
    pub path: PathBuf,
    pub source: String,
}

impl ScriptCase {
    pub fn label(&self) -> String {
        format!("test {}", self.name)
    }
}

/// Discover preferred top-level tests/*.surql scripts. Existing JSON fixture
/// directories are discovered separately during the migration period.
pub fn discover_scripts(root: &Path) -> Result<Vec<ScriptCase>> {
    let tests = root.join("tests");
    let metadata = match fs::symlink_metadata(&tests) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Error::internal(format!(
                "could not inspect tests/: {error}"
            )));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(Error::project(
            "'tests/' must be a regular directory",
            "create tests/ and place SurrealQL tests directly inside it",
        ));
    }

    let mut paths = Vec::new();
    for entry in fs::read_dir(&tests)
        .map_err(|error| Error::internal(format!("could not read tests/: {error}")))?
    {
        let entry = entry.map_err(|error| {
            Error::internal(format!("could not read an entry in tests/: {error}"))
        })?;
        let file_type = entry.file_type().map_err(|error| {
            Error::internal(format!(
                "could not inspect '{}': {error}",
                entry.path().display()
            ))
        })?;
        if file_type.is_symlink() {
            return Err(Error::project(
                format!("test input '{}' is a symbolic link", entry.path().display()),
                "keep test scripts as regular files inside tests/",
            ));
        }
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("surql") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut scripts = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                Error::project(
                    format!(
                        "test script '{}' has no valid UTF-8 file name",
                        path.display()
                    ),
                    "use a simple name such as challenges.create.surql",
                )
            })?;
        if name.is_empty()
            || !name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'.'
            })
        {
            return Err(Error::project(
                format!("test script '{}' has an invalid file name", path.display()),
                "use letters, numbers, dots, underscores, or hyphens",
            ));
        }
        let source = fs::read_to_string(&path).map_err(|error| {
            Error::internal(format!(
                "could not read test script '{}': {error}",
                path.display()
            ))
        })?;
        if source.trim().is_empty() {
            return Err(Error::project(
                format!("test script '{}' is empty", path.display()),
                "write setup statements and the Distime test hooks in the file",
            ));
        }
        scripts.push(ScriptCase {
            name: name.to_owned(),
            path,
            source,
        });
    }
    Ok(scripts)
}

// ── Invocation synthesis ────────────────────────────────────────────

fn text(spec: &Value, key: &str, fallback: &str) -> std::result::Result<String, String> {
    match spec.get(key) {
        None => Ok(fallback.to_owned()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(format!("'{key}' must be a string")),
    }
}

fn object_field(spec: &Value, key: &str) -> std::result::Result<Map<String, Value>, String> {
    match spec.get(key) {
        None => Ok(Map::new()),
        Some(Value::Object(value)) => Ok(value.clone()),
        Some(_) => Err(format!("'{key}' must be a JSON object")),
    }
}

fn array_field(spec: &Value, key: &str) -> std::result::Result<Vec<Value>, String> {
    match spec.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(value)) => Ok(value.clone()),
        Some(_) => Err(format!("'{key}' must be a JSON array")),
    }
}

fn command_payload(case: &Case) -> std::result::Result<Value, String> {
    let spec = &case.spec;
    let options = object_field(spec, "options")?;
    let resolved = object_field(spec, "resolved")?;
    let mut parts: Vec<&str> = case.route.split('/').collect();
    let name = parts.remove(0);
    if parts.len() > 2 {
        return Err(format!(
            "command route '{}' is deeper than Discord's supported command/group/subcommand shape",
            case.route
        ));
    }
    let nested_depth = parts.len();
    let mut leaf: Vec<Value> = options
        .iter()
        .map(|(key, value)| json!({ "name": key, "value": value }))
        .collect();
    while let Some(subcommand) = parts.pop() {
        // Discord uses type 2 for a subcommand group and type 1 for the
        // executable subcommand nested inside that group.
        let option_type = if nested_depth == 2 && parts.is_empty() {
            2
        } else {
            1
        };
        leaf = vec![json!({
            "type": option_type,
            "name": subcommand,
            "options": leaf
        })];
    }
    Ok(json!({
        "id": "test-interaction",
        "token": "test-token",
        "application_id": "test-app",
        "type": 2,
        "guild_id": text(spec, "guild_id", "G1")?,
        "channel_id": text(spec, "channel_id", "C1")?,
        "member": { "user": { "id": text(spec, "user_id", "U1")? } },
        "data": { "name": name, "options": leaf, "resolved": Value::Object(resolved) },
    }))
}

fn event_payload(case: &Case) -> std::result::Result<Value, String> {
    let mut payload = object_field(&case.spec, "payload")?;
    for key in ["guild_id", "channel_id"] {
        if let Some(value) = case.spec.get(key) {
            let Some(value) = value.as_str() else {
                return Err(format!("'{key}' must be a string"));
            };
            if payload.contains_key(key) {
                return Err(format!(
                    "set '{key}' either at the top level or inside 'payload', not both"
                ));
            }
            payload.insert(key.to_owned(), json!(value));
        }
    }
    Ok(Value::Object(payload))
}

fn http_responses(spec: &Value) -> std::result::Result<Vec<(u16, Value)>, String> {
    let Some(value) = spec.get("http_responses") else {
        return Ok(Vec::new());
    };
    let Some(responses) = value.as_array() else {
        return Err("'http_responses' must be an array".into());
    };
    responses
        .iter()
        .enumerate()
        .map(|(index, response)| {
            let Some(response) = response.as_object() else {
                return Err(format!("'http_responses[{index}]' must be an object"));
            };
            for key in response.keys() {
                if !["status", "body"].contains(&key.as_str()) {
                    return Err(format!("unknown field 'http_responses[{index}].{key}'"));
                }
            }
            let status = response
                .get("status")
                .and_then(Value::as_u64)
                .filter(|status| (100..=599).contains(status))
                .ok_or_else(|| {
                    format!(
                        "'http_responses[{index}].status' must be an HTTP status from 100 to 599"
                    )
                })?;
            Ok((
                status as u16,
                response.get("body").cloned().unwrap_or(Value::Null),
            ))
        })
        .collect()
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

fn validate_case(case: &Case) -> std::result::Result<(), String> {
    let spec = case
        .spec
        .as_object()
        .ok_or_else(|| "the test file must be a JSON object".to_owned())?;
    let allowed_inputs: &[&str] = match case.kind {
        Kind::Command => &[
            "guild_id",
            "channel_id",
            "user_id",
            "options",
            "resolved",
            "http_responses",
            "expect",
        ],
        Kind::Event => &[
            "guild_id",
            "channel_id",
            "payload",
            "http_responses",
            "expect",
        ],
        Kind::Job => &["params", "http_responses", "expect"],
        Kind::View => &["rows", "http_responses", "expect"],
        Kind::Function => &["ctx", "http_responses", "expect"],
    };
    for key in spec.keys() {
        if !allowed_inputs.contains(&key.as_str()) {
            return Err(format!(
                "unknown input field '{key}' for {} fixture",
                case.kind.as_str()
            ));
        }
    }

    match case.kind {
        Kind::Command => {
            command_payload(case)?;
        }
        Kind::Event => {
            event_payload(case)?;
        }
        Kind::Job => {
            object_field(&case.spec, "params")?;
        }
        Kind::View => {
            array_field(&case.spec, "rows")?;
        }
        Kind::Function => {
            object_field(&case.spec, "ctx")?;
        }
    }
    http_responses(&case.spec)?;

    let expect = spec.get("expect").cloned().unwrap_or_else(|| json!({}));
    let Some(expect) = expect.as_object() else {
        return Err("'expect' must be a JSON object".into());
    };
    let allowed_expectations = [
        "reply",
        "outbound",
        "schedules",
        "requests",
        "http_requests",
        "db",
        "render",
        "return",
        "error",
        "load_error",
    ];
    for key in expect.keys() {
        if !allowed_expectations.contains(&key.as_str()) {
            return Err(format!("unknown expectation field '{key}'"));
        }
    }
    if expect.contains_key("error") && expect.contains_key("load_error") {
        return Err("a fixture cannot expect both an invocation error and a load error".into());
    }
    for key in ["error", "load_error"] {
        if let Some(value) = expect.get(key) {
            if !value.is_string() {
                return Err(format!("'expect.{key}' must be a string"));
            }
            if expect.len() != 1 {
                return Err(format!(
                    "'expect.{key}' must be the only expectation in a negative case"
                ));
            }
        }
    }
    if let Some(tables) = expect.get("db") {
        let Some(tables) = tables.as_object() else {
            return Err("'expect.db' must map table names to row arrays".into());
        };
        for (table, expected_rows) in tables {
            if table.is_empty()
                || !table
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                return Err(format!("invalid table name '{table}' in 'expect.db'"));
            }
            if !expected_rows.is_array() {
                return Err(format!("'expect.db.{table}' must be an array"));
            }
        }
    }
    Ok(())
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
    if let Err(error) = validate_case(case) {
        return bad(case, error);
    }
    let expect = case
        .spec
        .get("expect")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // Negative case: the manifest itself must fail to load.
    if let Some(want) = expect.get("load_error").and_then(Value::as_str) {
        let outcome = async {
            let (mut units, mut errs) = manifest::project::inspect(root);
            errs.extend(manifest::project::resolve_apis(&mut units, root).await);
            errs.extend(manifest::project::check_collisions(&units));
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

    let responses = match http_responses(&case.spec) {
        Ok(responses) => responses,
        Err(error) => return bad(case, error),
    };
    let harness = match Harness::new_with_responses(root, responses).await {
        Ok(h) => h,
        Err(e) => return bad(case, format!("project did not load: {e}")),
    };
    let application = harness.application();

    let mut actual = Map::new();
    let run: Result<()> = async {
        match case.kind {
            Kind::Command => {
                let payload = command_payload(case).map_err(|error| {
                    Error::project(
                        error,
                        "fix the command invocation fields in the test fixture",
                    )
                })?;
                runtime::router::route(application, &payload).await?;
            }
            Kind::Event => {
                let payload = event_payload(case).map_err(|error| {
                    Error::project(error, "fix the event payload fields in the test fixture")
                })?;
                runtime::events::handle_event(application, &case.route, &payload, None, None)
                    .await?;
            }
            Kind::Job => {
                let params =
                    Value::Object(object_field(&case.spec, "params").map_err(|error| {
                        Error::project(error, "fix the job params in the test fixture")
                    })?);
                runtime::jobs::handle_job(application, &case.route, params, None).await?;
            }
            Kind::View => {
                let view = application
                    .state
                    .routes
                    .views
                    .get(&case.route)
                    .ok_or_else(|| {
                        Error::project(
                            format!("no view named '{}'", case.route),
                            "the file name addresses the view",
                        )
                    })?;
                let rows = array_field(&case.spec, "rows").map_err(|error| {
                    Error::project(error, "fix the view rows in the test fixture")
                })?;
                let (payload, _) = runtime::render::render_message(
                    &application.name,
                    view,
                    &rows,
                    &application.state.api_routes,
                )
                .await?;
                actual.insert("render".into(), payload);
            }
            Kind::Function => {
                let ctx = Value::Object(object_field(&case.spec, "ctx").map_err(|error| {
                    Error::project(error, "fix the function context in the test fixture")
                })?);
                let value = database::call_function(
                    &application.db,
                    manifest::project::APPLICATION_NAME,
                    &case.route,
                    ctx,
                )
                .await?;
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
    let schedules = match harness.schedules().await {
        Ok(schedules) => schedules,
        Err(error) => return bad(case, error),
    };
    actual.insert("schedules".into(), Value::Array(schedules));
    actual.insert(
        "requests".into(),
        json!(
            requests
                .iter()
                .map(|request| &request.path)
                .collect::<Vec<_>>()
        ),
    );
    actual.insert(
        "http_requests".into(),
        Value::Array(
            requests
                .iter()
                .map(|request| {
                    json!({
                        "method": &request.method,
                        "path": &request.path,
                        "headers": &request.headers,
                        "body": &request.body,
                    })
                })
                .collect(),
        ),
    );

    if let Some(tables) = expect.get("db").and_then(Value::as_object) {
        let mut db = Map::new();
        for table in tables.keys() {
            let rows = match harness.rows(table).await {
                Ok(rows) => rows,
                Err(error) => return bad(case, error),
            };
            db.insert(table.clone(), Value::Array(rows));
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

pub async fn run_script(root: &Path, script: &ScriptCase) -> Outcome {
    let harness = match Harness::new(root).await {
        Ok(harness) => harness,
        Err(error) => {
            return script_bad(
                script,
                format!("project did not load: {}", error_chain(&error)),
            );
        }
    };

    if let Err(error) = harness
        .services
        .database
        .query(&script.source)
        .await
        .map_err(|error| error.to_string())
        .and_then(|response| response.check().map_err(|error| error.to_string()))
    {
        return script_bad(script, format!("test script failed to load: {error}"));
    }

    let mut steps = Vec::<Value>::new();
    let mut next_context = json!({
        "name": script.name, "index": 0, "previous": Value::Null, "steps": steps,
    });
    let mut finished = false;

    // Reserve one final hook call for the NONE sentinel, so exactly the
    // configured number of runtime actions is allowed.
    for index in 0..=MAX_SCRIPT_STEPS {
        next_context["index"] = json!(index);
        next_context["steps"] = json!(steps);
        let action = match database::call_function(
            &harness.application.db,
            &harness.application.name,
            "distime::test::next",
            next_context.clone(),
        )
        .await
        {
            Ok(action) => action,
            Err(error) => {
                return script_bad(
                    script,
                    format!(
                        "test hook fn::distime::test::next failed (define it in the script): {}",
                        error_chain(&error)
                    ),
                );
            }
        };
        if action.is_null() {
            finished = true;
            break;
        }
        if index == MAX_SCRIPT_STEPS {
            return script_bad(
                script,
                format!("test exceeded the {MAX_SCRIPT_STEPS}-step limit"),
            );
        }
        let result = execute_script_invocation(&harness, &action).await;
        steps.push(result.clone());
        next_context["previous"] = result;
    }

    if !finished {
        return script_bad(
            script,
            format!(
                "test exceeded the {MAX_SCRIPT_STEPS}-step limit; make fn::distime::test::next return NONE"
            ),
        );
    }

    let context = json!({ "name": script.name, "steps": steps });
    match database::call_function(
        &harness.application.db,
        &harness.application.name,
        "distime::test::assert",
        context,
    )
    .await
    {
        Ok(Value::Bool(true)) => script_ok(script),
        Ok(value) => script_bad(
            script,
            format!(
                "fn::distime::test::assert must return true after all assertions; returned {value}"
            ),
        ),
        Err(error) => script_bad(script, format!("assertion failed: {}", error_chain(&error))),
    }
}

fn script_ok(script: &ScriptCase) -> Outcome {
    Outcome {
        label: script.label(),
        path: script.path.clone(),
        passed: true,
        detail: None,
    }
}

fn script_bad(script: &ScriptCase, detail: impl Into<String>) -> Outcome {
    Outcome {
        label: script.label(),
        path: script.path.clone(),
        passed: false,
        detail: Some(detail.into()),
    }
}

/// Render the full error source chain so a failed assertion keeps the
/// original SurrealDB error instead of only reporting its wrapper handler.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = Vec::new();
    let mut current = Some(error);
    while let Some(error) = current {
        parts.push(error.to_string());
        current = error.source();
    }
    parts.join(": ")
}

async fn execute_script_invocation(harness: &Harness, action: &Value) -> Value {
    let requests_before = harness.requests().await.len();
    let kind = action
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let outcome: std::result::Result<Value, String> = async {
        let responses = http_responses(action)?;
        harness.mock.enqueue_responses(responses).await;
        match kind {
            "interaction" => {
                let payload = action.get("payload").cloned()
                    .ok_or_else(|| "interaction invocation requires a complete Discord payload".to_owned())?;
                if !payload.is_object() { return Err("interaction payload must be an object".to_owned()); }
                runtime::router::route(&harness.application, &payload)
                    .await.map_err(|error| error_chain(&error))?;
                Ok(Value::Null)
            }
            "event" => {
                let name = action.get("name").and_then(Value::as_str)
                    .ok_or_else(|| "event invocation requires a route name".to_owned())?;
                let payload = action.get("payload").cloned().unwrap_or_else(|| json!({}));
                runtime::events::handle_event(&harness.application, name, &payload, None, None)
                    .await.map_err(|error| error_chain(&error))?;
                Ok(Value::Null)
            }
            "job" => {
                let name = action.get("name").and_then(Value::as_str)
                    .ok_or_else(|| "job invocation requires a route name".to_owned())?;
                let params = Value::Object(object_field(action, "params")?);
                runtime::jobs::handle_job(&harness.application, name, params, None)
                    .await.map_err(|error| error_chain(&error))?;
                Ok(Value::Null)
            }
            "function" => {
                let name = action.get("name").and_then(Value::as_str)
                    .ok_or_else(|| "function invocation requires a function name".to_owned())?;
                let ctx = Value::Object(object_field(action, "ctx")?);
                database::call_function(&harness.application.db, &harness.application.name, name, ctx)
                    .await.map_err(|error| error_chain(&error))
            }
            "view" => {
                let name = action.get("name").and_then(Value::as_str)
                    .ok_or_else(|| "view invocation requires a view name".to_owned())?;
                let view = harness.application.state.routes.views.get(name)
                    .ok_or_else(|| format!("no view named '{name}'"))?;
                let rows = array_field(action, "rows")?;
                let (rendered, pending) = runtime::render::render_message(
                    &harness.application.name, view, &rows, &harness.application.state.api_routes
                ).await.map_err(|error| error_chain(&error))?;
                runtime::render::commit_states(&harness.application.db, &pending, None)
                    .await.map_err(|error| error_chain(&error))?;
                Ok(json!({ "render": rendered }))
            }
            other => Err(format!(
                "unknown test invocation kind '{other}'; expected interaction, event, job, function, or view"
            )),
        }
    }.await;

    let all_requests = harness.requests().await;
    let requests: Vec<Recorded> = all_requests.into_iter().skip(requests_before).collect();
    let schedules = harness.schedules().await;
    let mut result = Map::new();
    result.insert("kind".into(), Value::String(kind.to_owned()));
    match outcome {
        Ok(value) => {
            result.insert("result".into(), value);
        }
        Err(error) => {
            result.insert("error".into(), Value::String(error));
        }
    }
    result.insert("reply".into(), reply_of(&requests));
    result.insert("outbound".into(), outbound_of(&requests));
    result.insert(
        "http_requests".into(),
        Value::Array(
            requests
                .iter()
                .map(|request| {
                    json!({
                        "method": request.method, "path": request.path,
                        "headers": request.headers, "body": request.body,
                    })
                })
                .collect(),
        ),
    );
    result.insert(
        "requests".into(),
        json!(
            requests
                .iter()
                .map(|request| &request.path)
                .collect::<Vec<_>>()
        ),
    );
    match schedules {
        Ok(schedules) => {
            result.insert("schedules".into(), Value::Array(schedules));
        }
        Err(error) => {
            result.insert("schedule_error".into(), Value::String(error));
        }
    }
    Value::Object(result)
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100000001b3);
    }
}

fn hash_part(hash: &mut u64, tag: u8, bytes: &[u8]) {
    hash_bytes(hash, &[tag]);
    hash_bytes(hash, &(bytes.len() as u64).to_le_bytes());
    hash_bytes(hash, bytes);
}

fn relative_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn hash_file(hash: &mut u64, path: &Path, root: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        Error::internal(format!(
            "could not inspect project input '{}': {error}",
            path.display()
        ))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(Error::project(
            format!("project input '{}' is not a regular file", path.display()),
            "remove symbolic links and special files from application source directories",
        ));
    }
    let bytes = fs::read(path).map_err(|error| {
        Error::internal(format!(
            "could not read project input '{}': {error}",
            path.display()
        ))
    })?;
    hash_part(hash, b'F', relative_path(path, root).as_bytes());
    hash_part(hash, b'C', &bytes);
    Ok(())
}

fn walk(hash: &mut u64, dir: &Path, root: &Path) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(Error::internal(format!(
                "could not read project input directory '{}': {error}",
                dir.display()
            )));
        }
    };
    let mut paths = entries
        .map(|entry| {
            entry.map(|entry| entry.path()).map_err(|error| {
                Error::internal(format!(
                    "could not read an entry in '{}': {error}",
                    dir.display()
                ))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    paths.sort();

    for path in paths {
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            Error::internal(format!(
                "could not inspect project input '{}': {error}",
                path.display()
            ))
        })?;
        if metadata.file_type().is_symlink() {
            return Err(Error::project(
                format!("project input '{}' is a symbolic link", path.display()),
                "keep application sources inside the project and use regular files",
            ));
        }
        if metadata.is_dir() {
            hash_part(hash, b'D', relative_path(&path, root).as_bytes());
            walk(hash, &path, root)?;
        } else if metadata.is_file() {
            hash_file(hash, &path, root)?;
        } else {
            return Err(Error::project(
                format!(
                    "project input '{}' is not a regular file or directory",
                    path.display()
                ),
                "remove sockets, device files, and other special entries from project source directories",
            ));
        }
    }
    Ok(())
}

/// Fingerprint every source directory that can affect application loading,
/// execution, and fixture expectations. Missing optional directories are fine.
pub fn fingerprint(root: &Path) -> Result<String> {
    let mut hash: u64 = 0xcbf29ce484222325;
    for directory in [
        "commands",
        "views",
        "events",
        "jobs",
        "migrations",
        "assets",
        "tests",
        // Include the retired path so adding it also invalidates an old receipt.
        "api",
    ] {
        let path = root.join(directory);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(Error::internal(format!(
                    "could not inspect project directory '{}': {error}",
                    path.display()
                )));
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(Error::project(
                format!(
                    "project resource path '{}' must be a regular directory",
                    path.display()
                ),
                "restore the expected project layout and remove symbolic links",
            ));
        }
        hash_part(&mut hash, b'D', directory.as_bytes());
        walk(&mut hash, &path, root)?;
    }
    Ok(format!("{hash:016x}"))
}

static RECEIPT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn write_receipt(root: &Path, passed: usize) -> Result<()> {
    let fingerprint = fingerprint(root)?;
    let dir = root.join(".distime");
    match fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(Error::project(
                "'.distime/' must be a regular directory to write the test receipt",
                "replace the path with a normal directory and retry",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&dir)
                .map_err(|error| Error::internal(format!("failed to create .distime/: {error}")))?;
        }
        Err(error) => {
            return Err(Error::internal(format!(
                "could not inspect .distime/: {error}"
            )));
        }
    }

    let destination = dir.join("receipt.json");
    match fs::symlink_metadata(&destination) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(Error::project(
                "'.distime/receipt.json' must be a regular file",
                "remove the symbolic link or special file before running distime test",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(Error::internal(format!(
                "could not inspect test receipt: {error}"
            )));
        }
    }

    let body = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "fingerprint": fingerprint,
        "passed": passed,
        "at": chrono::Utc::now().to_rfc3339(),
    });
    let bytes = serde_json::to_vec_pretty(&body)
        .map_err(|error| Error::internal(format!("could not encode the test receipt: {error}")))?;
    let (temporary, mut file) = loop {
        let sequence = RECEIPT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = dir.join(format!(".receipt-{}-{sequence}.tmp", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(Error::internal(format!(
                    "could not create temporary test receipt: {error}"
                )));
            }
        }
    };
    let result = (|| {
        file.write_all(&bytes).map_err(|error| {
            Error::internal(format!("could not write temporary test receipt: {error}"))
        })?;
        file.sync_all().map_err(|error| {
            Error::internal(format!("could not sync temporary test receipt: {error}"))
        })?;
        drop(file);
        fs::rename(&temporary, &destination).map_err(|error| {
            Error::internal(format!(
                "could not atomically replace test receipt: {error}"
            ))
        })?;
        if let Ok(directory) = fs::File::open(&dir) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn receipt_is_fresh(root: &Path) -> bool {
    let dir = root.join(".distime");
    let Ok(dir_metadata) = fs::symlink_metadata(&dir) else {
        return false;
    };
    if dir_metadata.file_type().is_symlink() || !dir_metadata.is_dir() {
        return false;
    }

    let path = dir.join("receipt.json");
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return false;
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return false;
    }
    let Ok(source) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&source) else {
        return false;
    };
    let Ok(current_fingerprint) = fingerprint(root) else {
        return false;
    };
    value["fingerprint"].as_str() == Some(current_fingerprint.as_str())
        && value["version"].as_str() == Some(env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::{
        Case, Kind, SCHEDULER_BARRIER_PREFIX, command_payload, discover, error_chain,
        event_payload, fingerprint, http_responses, receipt_is_fresh, schedule_message_value,
        spawn_scheduler_collector, validate_case, write_receipt,
    };
    use kernel::scheduler::{ScheduleMsg, Spec};
    use serde_json::json;
    use std::{
        collections::BTreeMap,
        fs,
        path::{Path, PathBuf},
        sync::Arc,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tokio::{
        sync::{Mutex, mpsc, oneshot},
        time::Instant,
    };

    fn temporary_root(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("distime-sim-{tag}-{nonce}"));
        fs::create_dir_all(&root).expect("temporary project directory should be created");
        root
    }

    fn write(root: &Path, path: &str, source: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("test fixture should have a parent"))
            .expect("fixture directory should be created");
        fs::write(path, source).expect("fixture file should be written");
    }

    #[test]
    fn script_error_details_include_the_underlying_handler_cause() {
        let error = diagnostics::Error::handler(
            "app",
            "distime::test::assert",
            Box::new(std::io::Error::other("selected value did not match")),
            "inspect the test assertion",
        );

        let detail = error_chain(&error);
        assert!(detail.contains("handler 'distime::test::assert' failed"));
        assert!(detail.contains("selected value did not match"));
    }

    #[test]
    fn discovery_is_sorted_and_maps_dot_separated_routes() {
        let root = temporary_root("discovery-order");
        write(
            &root,
            "tests/events/message_update.json",
            r#"{"payload":{},"expect":{}}"#,
        );
        write(
            &root,
            "tests/commands/admin.close.json",
            r#"{"options":{},"expect":{}}"#,
        );
        write(
            &root,
            "tests/commands/hello.json",
            r#"{"options":{},"expect":{}}"#,
        );

        let cases = discover(&root).expect("valid fixtures should be discovered");
        let labels: Vec<_> = cases.iter().map(Case::label).collect();
        assert_eq!(
            labels,
            vec![
                "command admin/close".to_owned(),
                "command hello".to_owned(),
                "event message_update".to_owned(),
            ]
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn top_level_surql_scripts_are_discovered_in_lexical_order() {
        let root = temporary_root("script-order");
        write(&root, "tests/020_second.surql", "RETURN NONE;");
        write(&root, "tests/010_first.surql", "RETURN NONE;");
        write(&root, "tests/README.md", "Test notes.");

        let scripts = super::discover_scripts(&root)
            .expect("top-level SurrealQL scripts should be discovered");
        let names: Vec<_> = scripts.iter().map(|script| script.name.as_str()).collect();
        assert_eq!(names, vec!["010_first", "020_second"]);
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn surrealql_script_runs_a_real_component_interaction() {
        let root = temporary_root("surql-component-interaction");
        write(
            &root,
            "commands/hello.surql",
            r#"
                DEFINE FUNCTION OVERWRITE fn::app::greet($name: string) -> string {
                    RETURN "Hello, " + $name + "!";
                };

                DEFINE API OVERWRITE "/h3y"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        fn::distime::reply({
                            content: fn::app::greet("tester"),
                            ephemeral: true
                        });
                    };

                RETURN fn::distime::declare::command({
                    id: "h3y",
                    description: "Say hello",
                    options: []
                });
            "#,
        );
        write(
            &root,
            "views/test.surql",
            r#"
                DEFINE API OVERWRITE "/btn" FOR post PERMISSIONS NONE THEN {
                    CREATE click_log SET
                        user_id = $request.context.user_id,
                        selected = $request.context.values[0];
                    RETURN fn::distime::reply({
                        content: "Button invoked.",
                        ephemeral: true
                    });
                };

                RETURN fn::distime::build::view({
                    id: "v01",
                    type: "container",
                    components: [
                        { type: "row", components: [
                            {
                                type: "string_select",
                                id: "btn",
                                placeholder: "Choose a vehicle",
                                min_values: 1,
                                max_values: 1,
                                options: [{ label: "Vehicle", value: "vehicle-1" }]
                            }
                        ]}
                    ]
                });
            "#,
        );

        let script_source = r#"
            DEFINE TABLE click_log SCHEMALESS;

            DEFINE FUNCTION OVERWRITE fn::distime::test::next($ctx: object) {
                IF $ctx.index = 0 {
                    RETURN {
                        kind: "view",
                        name: "test",
                        rows: [{}]
                    };
                };
                IF $ctx.index = 1 {
                    RETURN {
                        kind: "interaction",
                        payload: {
                            id: "component-interaction-1",
                            application_id: "test-app",
                            token: "test-token",
                            type: 3,
                            guild_id: "G1",
                            channel_id: "C1",
                            member: { user: { id: "U1" } },
                            data: {
                                component_type: 3,
                                values: ["vehicle-1"],
                                custom_id: $ctx.previous.result.render.components[0]
                                    .components[0].components[0].custom_id
                            }
                        }
                    };
                };
                RETURN NONE;
            };

            DEFINE FUNCTION OVERWRITE fn::distime::test::assert($ctx: object) {
                LET $clicks = SELECT * FROM click_log;
                fn::distime::assert::count(
                    $clicks,
                    1,
                    "the component route should execute exactly once"
                );
                fn::distime::assert::equal(
                    $clicks[0].user_id,
                    "U1",
                    "the real interaction user should reach the API context"
                );
                fn::distime::assert::equal(
                    $clicks[0].selected,
                    "vehicle-1",
                    "the selected value should reach request.context.values"
                );
                fn::distime::assert::contains(
                    ["vehicle-1", "vehicle-2"],
                    $clicks[0].selected,
                    "the contains helper should recognize a selected value"
                );
                RETURN true;
            };
        "#;
        write(
            &root,
            "tests/010_component.interaction.surql",
            script_source,
        );

        let scripts =
            super::discover_scripts(&root).expect("the SurrealQL test script should be discovered");
        assert_eq!(scripts.len(), 1);

        let outcome = super::run_script(&root, &scripts[0]).await;
        assert!(
            outcome.passed,
            "component interaction script should pass: {:?}",
            outcome.detail
        );

        fs::remove_dir_all(&root).expect("temporary project should be removed");
    }

    #[test]
    fn malformed_fixture_json_is_not_silently_skipped() {
        let root = temporary_root("bad-json");
        write(&root, "tests/commands/hello.json", r#"{"expect": "#);

        let error = discover(&root).expect_err("malformed JSON must stop discovery");
        assert!(error.to_string().contains("tests/commands/hello.json"));
        assert!(error.to_string().contains("invalid JSON"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn unknown_fixture_folders_are_reported() {
        let root = temporary_root("unknown-folder");
        fs::create_dir_all(root.join("tests/legacy")).expect("fixture folder should be created");

        let error = discover(&root).expect_err("unsupported folders must not disappear silently");
        assert!(error.to_string().contains("unknown test fixture folder"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn absent_tests_directory_is_a_valid_empty_discovery() {
        let root = temporary_root("no-tests");
        assert!(
            discover(&root)
                .expect("missing tests folder is allowed")
                .is_empty()
        );
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn command_payload_uses_discord_subcommand_group_option_types() {
        let mut fixture = case(Kind::Command, json!({"options": {"target": "U1"}}));
        fixture.route = "admin/moderation/timeout".to_owned();

        let payload =
            command_payload(&fixture).expect("a command group and its subcommand should build");
        assert_eq!(payload["data"]["options"][0]["type"], 2);
        assert_eq!(payload["data"]["options"][0]["name"], "moderation");
        assert_eq!(payload["data"]["options"][0]["options"][0]["type"], 1);
        assert_eq!(
            payload["data"]["options"][0]["options"][0]["name"],
            "timeout"
        );
        assert_eq!(
            payload["data"]["options"][0]["options"][0]["options"][0]["value"],
            "U1"
        );
    }

    #[test]
    fn command_payload_rejects_routes_deeper_than_discord_supports() {
        let mut fixture = case(Kind::Command, json!({"options": {}}));
        fixture.route = "admin/group/subcommand/extra".to_owned();

        let error = command_payload(&fixture)
            .expect_err("Discord command payloads cannot have another nested level");
        assert!(error.contains("deeper than Discord's supported"));
    }

    #[test]
    fn fixture_discovery_rejects_non_json_files_inside_kind_directories() {
        let root = temporary_root("unexpected-fixture-extension");
        write(&root, "tests/commands/hello.yaml", "name: hello");

        let error =
            discover(&root).expect_err("unsupported fixture files must not be silently ignored");
        assert!(error.to_string().contains("unsupported file"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn http_response_fixtures_reject_unknown_nested_fields() {
        let error = http_responses(&json!({
            "http_responses": [{"status": 200, "boddy": {"ok": true}}]
        }))
        .expect_err("unknown HTTP response fields must be reported");
        assert!(error.contains("unknown field 'http_responses[0].boddy'"));
    }

    #[test]
    fn event_fixtures_do_not_gain_synthetic_channel_or_guild_fields() {
        let case = Case {
            kind: Kind::Event,
            route: "message_create".to_owned(),
            path: PathBuf::from("tests/events/message_create.json"),
            spec: json!({"payload": {"id": "message-1"}}),
        };
        assert_eq!(
            event_payload(&case).expect("valid event fixture should parse"),
            json!({"id": "message-1"})
        );
    }

    #[test]
    fn event_fixture_rejects_conflicting_top_level_and_payload_fields() {
        let case = Case {
            kind: Kind::Event,
            route: "message_create".to_owned(),
            path: PathBuf::from("tests/events/message_create.json"),
            spec: json!({
                "guild_id": "G1",
                "payload": {"guild_id": "G2"}
            }),
        };
        let error = event_payload(&case).expect_err("duplicate fields must be explicit");
        assert!(error.contains("either at the top level or inside"));
    }

    #[test]
    fn http_response_fixtures_validate_status_codes() {
        assert_eq!(
            http_responses(&json!({
                "http_responses": [
                    {"status": 201, "body": {"id": "message-1"}},
                    {"status": 204}
                ]
            }))
            .expect("valid mock responses should parse"),
            vec![
                (201, json!({"id": "message-1"})),
                (204, serde_json::Value::Null)
            ]
        );
        assert!(
            http_responses(&json!({
                "http_responses": [{"status": 99}]
            }))
            .is_err()
        );
    }

    #[test]
    fn fingerprint_changes_when_event_or_job_sources_change() {
        let root = temporary_root("fingerprint-triggers");
        write(&root, "events/message_create.surql", "RETURN 1;");
        write(&root, "jobs/daily-report.surql", "RETURN 2;");
        let initial = fingerprint(&root).expect("project input should fingerprint");

        write(&root, "events/message_create.surql", "RETURN 3;");
        let after_event = fingerprint(&root).expect("event source should fingerprint");
        assert_ne!(initial, after_event);

        write(&root, "jobs/daily-report.surql", "RETURN 4;");
        let after_job = fingerprint(&root).expect("job source should fingerprint");
        assert_ne!(after_event, after_job);
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[test]
    fn test_receipt_becomes_stale_after_event_or_job_changes() {
        let root = temporary_root("receipt-staleness");
        write(&root, "events/message_create.surql", "RETURN 1;");
        write(&root, "jobs/daily-report.surql", "RETURN 2;");
        write_receipt(&root, 2).expect("a complete test run should write its receipt");
        assert!(receipt_is_fresh(&root));

        write(&root, "events/message_create.surql", "RETURN 3;");
        assert!(!receipt_is_fresh(&root));
        write_receipt(&root, 2).expect("the updated project can be receipted");
        assert!(receipt_is_fresh(&root));

        write(&root, "jobs/daily-report.surql", "RETURN 4;");
        assert!(!receipt_is_fresh(&root));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn fingerprint_rejects_symbolic_links_in_project_inputs() {
        use std::os::unix::fs::symlink;

        let root = temporary_root("fingerprint-symlink");
        let outside = root.join("outside.surql");
        write(&root, "outside.surql", "RETURN 1;");
        fs::create_dir_all(root.join("events")).expect("event folder should be created");
        symlink(&outside, root.join("events/message_create.surql"))
            .expect("test symlink should be created");

        let error = fingerprint(&root).expect_err("symlinked input must be rejected");
        assert!(error.to_string().contains("symbolic link"));
        fs::remove_dir_all(root).expect("temporary project should be removed");
    }

    #[tokio::test]
    async fn missing_expected_database_table_is_an_error_not_an_empty_table() {
        let database = crate::test_db().await;
        let error = crate::table_rows(&database, "missing_table")
            .await
            .expect_err("a missing expected table must fail the simulator case");
        assert!(error.contains("missing_table"));
    }

    fn case(kind: Kind, spec: serde_json::Value) -> Case {
        Case {
            kind,
            route: "sample".to_owned(),
            path: PathBuf::from(format!(
                "tests/{}/sample.json",
                match kind {
                    Kind::Command => "commands",
                    Kind::Event => "events",
                    Kind::Job => "jobs",
                    Kind::View => "views",
                    Kind::Function => "functions",
                }
            )),
            spec,
        }
    }

    #[test]
    fn fixture_validation_rejects_unknown_input_fields() {
        let error = validate_case(&case(
            Kind::Job,
            json!({
                "paramz": {"limit": 2},
                "expect": {}
            }),
        ))
        .expect_err("unknown fixture input fields must be diagnosed");
        assert!(error.contains("unknown input field 'paramz'"));
    }

    #[test]
    fn fixture_validation_rejects_unknown_expectations_and_mixed_negative_cases() {
        let unknown = validate_case(&case(
            Kind::Command,
            json!({
                "expect": {"replly": {"content": "hello"}}
            }),
        ))
        .expect_err("unknown expectation keys must not be ignored");
        assert!(unknown.contains("unknown expectation field 'replly'"));

        let mixed = validate_case(&case(
            Kind::Command,
            json!({
                "expect": {"error": "bad route", "reply": {"content": "not possible"}}
            }),
        ))
        .expect_err("negative expectations must be exclusive");
        assert!(mixed.contains("must be the only expectation"));
    }

    #[test]
    fn fixture_validation_requires_db_expectations_to_be_arrays() {
        let error = validate_case(&case(
            Kind::Command,
            json!({
                "expect": {"db": {"orders": {}}}
            }),
        ))
        .expect_err("database row expectations must be arrays");
        assert!(error.contains("'expect.db.orders' must be an array"));
    }

    #[test]
    fn scheduler_observations_cover_recurring_one_shot_and_lifecycle_messages() {
        let schedule: cron::Schedule = "0 */5 * * * *".parse().expect("cron schedule should parse");
        let cron_text = schedule.to_string();
        let recurring = schedule_message_value(ScheduleMsg::Add {
            system: "app".into(),
            job: "daily-report".into(),
            spec: Box::new(Spec::Recurring(schedule)),
        });
        assert_eq!(recurring["kind"], "recurring");
        assert_eq!(recurring["cron"], cron_text);

        let once = schedule_message_value(ScheduleMsg::Add {
            system: "app".into(),
            job: "daily-report".into(),
            spec: Box::new(Spec::Once {
                at: Instant::now(),
                params: json!({"period": "today"}),
                id: Some("scheduled-1".into()),
            }),
        });
        assert_eq!(once["kind"], "once");
        assert_eq!(once["id"], "scheduled-1");
        assert_eq!(once["params"]["period"], "today");

        let remove = schedule_message_value(ScheduleMsg::RemoveRecurring {
            system: "app".into(),
            job: "daily-report".into(),
        });
        assert_eq!(remove["operation"], "remove_recurring");

        let complete = schedule_message_value(ScheduleMsg::CompleteOnce {
            id: "scheduled-1".into(),
        });
        assert_eq!(complete["operation"], "complete_once");
    }

    #[tokio::test]
    async fn scheduler_collector_drains_more_than_the_channel_capacity() {
        let (sender, receiver) = mpsc::channel(1);
        let observed = Arc::new(Mutex::new(Vec::new()));
        let barriers = Arc::new(Mutex::new(BTreeMap::new()));
        let collector = spawn_scheduler_collector(receiver, observed.clone(), barriers.clone());
        for index in 0..128 {
            sender
                .send(ScheduleMsg::CompleteOnce {
                    id: format!("scheduled-{index}"),
                })
                .await
                .expect("collector should continuously drain the bounded channel");
        }
        let barrier_id = format!("{SCHEDULER_BARRIER_PREFIX}test");
        let (barrier_sender, barrier_receiver) = oneshot::channel();
        barriers
            .lock()
            .await
            .insert(barrier_id.clone(), barrier_sender);
        sender
            .send(ScheduleMsg::CompleteOnce { id: barrier_id })
            .await
            .expect("collector should accept the final barrier");
        barrier_receiver
            .await
            .expect("collector should acknowledge the barrier");
        assert_eq!(observed.lock().await.len(), 128);
        drop(sender);
        collector
            .await
            .expect("scheduler collector should finish after close");
    }

    #[tokio::test]
    async fn mock_http_server_returns_ordered_response_and_records_request() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mock = crate::mock(vec![(201, json!({"created": true}))])
            .await
            .expect("mock HTTP listener should bind");
        let address = mock
            .base
            .strip_prefix("http://")
            .expect("mock URL should use HTTP");
        let mut stream = tokio::net::TcpStream::connect(address)
            .await
            .expect("mock HTTP listener should accept connections");
        let body = json!({"message": "hello"}).to_string();
        let request = format!(
            "POST /messages HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("request should be written");
        stream
            .shutdown()
            .await
            .expect("request write side should close cleanly");
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .expect("response should be readable");
        let response = String::from_utf8(response).expect("mock response should be UTF-8");
        assert!(response.starts_with("HTTP/1.1 201"));
        assert!(response.contains("{\"created\":true}"));

        let requests = mock.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/messages");
        assert_eq!(requests[0].headers["content-type"], "application/json");
        assert_eq!(requests[0].body, json!({"message": "hello"}));
    }
}
