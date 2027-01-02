use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use database::Connection;
use discord::http::DiscordClient;
use manifest::project::build_unit;
use runtime::Services;
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Mutex,
    time::sleep,
};

pub mod harness;

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

pub struct Mock {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
    responses: Arc<Mutex<VecDeque<(u16, Value)>>>,
    pub task: tokio::task::JoinHandle<()>,
}

impl Mock {
    pub async fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().await.clone()
    }

    /// Append ordered Discord responses for the next requests made by a test step.
    pub async fn enqueue_responses(&self, responses: Vec<(u16, Value)>) {
        self.responses.lock().await.extend(responses);
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const MAX_MOCK_HEADER_BYTES: usize = 64 * 1024;
const MAX_MOCK_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Answers requests with `responses` in arrival order (then 204). Any path
/// containing "slow" is delayed by 400ms. The listener and its connection
/// tasks are cancelled when the returned mock is dropped.
pub async fn mock(responses: Vec<(u16, Value)>) -> std::io::Result<Mock> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
    let response_queue = queue.clone();
    let recorded = requests.clone();

    let task = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        while let Ok((mut stream, _)) = listener.accept().await {
            let recorded = recorded.clone();
            let queue = queue.clone();

            connections.spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];

                loop {
                    let head_end = loop {
                        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                            if at + 4 > MAX_MOCK_HEADER_BYTES {
                                return;
                            }
                            break at + 4;
                        }
                        if buffer.len() > MAX_MOCK_HEADER_BYTES {
                            return;
                        }
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        }
                    };

                    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
                    let mut lines = head.lines();
                    let mut first = lines.next().unwrap_or_default().split_whitespace();
                    let method = first.next().unwrap_or_default().to_owned();
                    let path = first.next().unwrap_or_default().to_owned();
                    if method.is_empty() || path.is_empty() {
                        return;
                    }

                    let headers: BTreeMap<String, String> = lines
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
                        .collect();

                    if headers.contains_key("transfer-encoding") {
                        return;
                    }
                    let length: usize = match headers.get("content-length") {
                        None => 0,
                        Some(value) => match value.parse() {
                            Ok(length) if length <= MAX_MOCK_BODY_BYTES => length,
                            _ => return,
                        },
                    };

                    while buffer.len() < head_end + length {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        }
                    }

                    let body = serde_json::from_slice(&buffer[head_end..head_end + length])
                        .unwrap_or(Value::Null);
                    buffer.drain(..head_end + length);

                    recorded.lock().await.push(Recorded {
                        method,
                        path: path.clone(),
                        headers,
                        body,
                    });
                    // Reserve a response as soon as this request is recorded,
                    // so a delayed request cannot steal a later request's reply.
                    let (status, payload) =
                        queue.lock().await.pop_front().unwrap_or((204, Value::Null));

                    if path.contains("slow") {
                        sleep(Duration::from_millis(400)).await;
                    }
                    let text = if payload.is_null() {
                        String::new()
                    } else {
                        payload.to_string()
                    };

                    let response = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
                        text.len()
                    );

                    if stream.write_all(response.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });

    Ok(Mock {
        base,
        requests,
        responses: response_queue,
        task,
    })
}

/// Read a table named by a test fixture and return rows in stable order.
///
/// A missing table is an error, not an empty result: otherwise a test that
/// expected an empty table could pass even though its migration never ran.
pub async fn table_rows(db: &Connection, table: &str) -> Result<Vec<Value>, String> {
    if table.is_empty()
        || !table
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(format!("invalid table name '{table}' in test expectation"));
    }
    let mut response = db
        .query(format!("SELECT * FROM {table}"))
        .await
        .map_err(|error| format!("reading table '{table}' failed: {error}"))?;
    let mut rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("decoding rows from table '{table}' failed: {error}"))?;
    rows.sort_by_cached_key(|row| serde_json::to_string(row).unwrap_or_default());
    Ok(rows)
}

/// Fresh in-memory SurrealDB per test.
pub async fn test_db() -> Connection {
    use surrealdb::Surreal;
    use surrealdb::engine::local::Mem;
    let db = Surreal::new::<Mem>(()).await.unwrap();
    db.use_ns("test").use_db("test").await.unwrap();
    db
}

pub fn client(mock: &Mock) -> Arc<DiscordClient> {
    Arc::new(DiscordClient::with_base("tok".into(), mock.base.clone()).unwrap())
}

pub fn temp_system_dir(tag: &str) -> std::path::PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "distime_tests_{tag}_{}",
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join("migrations")).unwrap();
    dir
}

pub fn write_function(dir: &std::path::Path, name: &str, body: &str) {
    std::fs::write(
        dir.join("migrations").join(format!("R__{name}.surql")),
        format!("DEFINE FUNCTION OVERWRITE fn::{name}($ctx: object) {{ {body} }};\n"),
    )
    .unwrap();
}

pub fn greeting_function(content: &str) -> String {
    format!("RETURN {{ channel: 'C1', content: '{content}' }};")
}

/// Builds `dir` using the same validation, migration, feature-source, and
/// runtime registration order as production boot.
pub async fn build_in(
    services: &Arc<Services>,
    dir: &std::path::Path,
    name: &str,
) -> diagnostics::Result<(
    runtime::system::System,
    [tokio::sync::mpsc::Receiver<kernel::registry::Work>; 4],
)> {
    database::stdlib::bootstrap(&services.database)
        .await
        .map_err(|error| {
            diagnostics::Error::internal(format!("standard-library bootstrap: {error}"))
        })?;

    let mut units = vec![build_unit(name, dir)?];
    let mut errors = manifest::project::resolve_apis(&mut units, dir).await;
    errors.extend(manifest::project::check_collisions(&units));
    if !errors.is_empty() {
        return Err(diagnostics::Error::batch(errors));
    }

    database::apply_project_schema(&services.database, dir)
        .await
        .map_err(|error| {
            diagnostics::Error::migration(
                format!("project migrations failed: {error}"),
                "fix the migration source and retry the simulation",
            )
        })?;
    let unit = units.remove(0);
    database::apis::apply_feature_sources(&services.database, &unit.feature_sources)
        .await
        .map_err(|error| {
            diagnostics::Error::api_source(
                format!("project feature sources failed: {error}"),
                "fix the owning .surql feature source and retry the simulation",
            )
        })?;

    let registry: kernel::registry::SystemsRegistry = Default::default();
    let env = runtime::system::BuildEnv {
        services,
        registry: &registry,
    };
    let (system, receivers) = runtime::system::build_system(&env, &unit).await?;
    registry
        .write()
        .await
        .insert(name.into(), system.handle.clone());
    runtime::register_recurring(&registry, &services.scheduler).await?;
    runtime::register_pending(&services.database, &registry, &services.scheduler).await?;
    Ok((system, receivers))
}
