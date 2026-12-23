use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use database::Connection;
use discord::http::DiscordClient;
use manifest::{build::build_manifest, project::build_unit};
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
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Value,
}

pub struct Mock {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
    pub task: tokio::task::JoinHandle<()>,
}

impl Mock {
    pub async fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().await.clone()
    }
}

/// Answers requests with `responses` in order (then 204). Any path
/// containing "slow" is delayed by 400ms.
/// Answers requests with `responses` in order (then 204). Any path
/// containing "slow" is delayed by 400ms.
pub async fn mock(responses: Vec<(u16, Value)>) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
    let recorded = requests.clone();

    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let recorded = recorded.clone();
            let queue = queue.clone();

            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];

                loop {
                    let head_end = loop {
                        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        }
                    };

                    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
                    let mut lines = head.lines();
                    let mut first = lines.next().unwrap().split(' ');
                    first.next().unwrap();
                    let path = first.next().unwrap().to_owned();

                    let headers: HashMap<String, String> = lines
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
                        .collect();

                    let length: usize = headers
                        .get("content-length")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);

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
                        path: path.clone(),
                        headers,
                        body,
                    });

                    if path.contains("slow") {
                        sleep(Duration::from_millis(400)).await;
                    }

                    let (status, payload) =
                        queue.lock().await.pop_front().unwrap_or((204, Value::Null));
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

    Mock {
        base,
        requests,
        task,
    }
}

/// Rows of `table`, or none if it was never defined.
pub async fn table_rows(db: &Connection, table: &str) -> Vec<Value> {
    match db
        .query(format!("SELECT * FROM {table}"))
        .await
        .and_then(|mut response| response.take::<Vec<Value>>(0))
    {
        Ok(rows) => rows,
        Err(e) if e.to_string().contains("does not exist") => Vec::new(),
        Err(e) => panic!("reading '{table}' failed: {e}"),
    }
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

pub fn write_command(dir: &std::path::Path, name: &str, json: Value) {
    let commands = dir.join("commands");
    std::fs::create_dir_all(&commands).unwrap();
    std::fs::write(commands.join(format!("{name}.json")), json.to_string()).unwrap();
}

pub fn write_event(dir: &std::path::Path, json: Value) {
    std::fs::write(dir.join("events.json"), json.to_string()).unwrap();
}

pub fn write_job(dir: &std::path::Path, json: Value) {
    std::fs::write(dir.join("jobs.json"), json.to_string()).unwrap();
}

pub fn write_view(dir: &std::path::Path, name: &str, json: Value) {
    let views = dir.join("views");
    std::fs::create_dir_all(&views).unwrap();
    std::fs::write(views.join(format!("{name}.json")), json.to_string()).unwrap();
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

/// Builds `dir` as system `name` through the real boot pipeline.
pub async fn build_in(
    services: &Arc<Services>,
    dir: &std::path::Path,
    name: &str,
) -> diagnostics::Result<(
    runtime::system::System,
    [tokio::sync::mpsc::Receiver<kernel::registry::Work>; 4],
)> {
    let registry: kernel::registry::SystemsRegistry = Default::default();
    let env = runtime::system::BuildEnv {
        services,
        registry: &registry,
    };

    let mut units = vec![build_unit(name, dir)?];

    let errs = manifest::project::resolve_apis(&mut units, dir).await;
    if !errs.is_empty() {
        return Err(diagnostics::Error::batch(errs));
    }

    let unit = units.remove(0);

    let (system, rxs) = runtime::system::build_system(&env, &unit).await?;
    registry
        .write()
        .await
        .insert(name.into(), system.handle.clone());
    Ok((system, rxs))
}

/// Quick route builder for structure-level tests.
pub fn probe_routes(system_name: &str, dir: &PathBuf) -> manifest::types::Routes {
    build_manifest(system_name, dir).unwrap().routes
}

pub fn probe_err(system_name: &str, dir: &PathBuf) -> diagnostics::Error {
    build_manifest(system_name, dir).unwrap_err()
}
