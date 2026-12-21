//! Local management IPC and the project-wide process lock.
//!
//! The runtime owns the embedded database and publishes live state over a
//! private Unix-domain socket. The lock is held for the full runtime lifetime;
//! the operating system releases it automatically after a crash.

use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{self, MissedTickBehavior},
};

const CONTROL_PROTOCOL: u32 = 1;
const CONTROL_SOCKET: &str = ".distime/control.sock";
const CONTROL_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const CONTROL_MAX_FRAME: usize = 8 * 1024;
const CONTROL_MAX_CLIENTS: usize = 32;
const STATUS_EVERY: Duration = Duration::from_secs(5);

fn lock_path() -> PathBuf {
    PathBuf::from(".distime").join("runtime.lock")
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// An advisory OS-level lock shared by the runtime and every database
/// maintenance command. It is the authority for exclusive project ownership.
pub struct RuntimeLock {
    _file: fs::File,
}

impl RuntimeLock {
    fn acquire() -> io::Result<Self> {
        let path = lock_path();
        fs::create_dir_all(path.parent().unwrap_or_else(|| Path::new(".")))?;
        Self::acquire_at(&path)
    }

    fn acquire_at(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        let contended_kind = fs2::lock_contended_error().kind();
        file.try_lock_exclusive().map_err(|error| {
            if error.kind() == contended_kind {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "another Distime process holds the project lock",
                )
            } else {
                error
            }
        })?;
        Ok(Self { _file: file })
    }
}

/// Acquire the project lock for the duration of an offline database operation.
pub fn maintenance_lock() -> io::Result<RuntimeLock> {
    RuntimeLock::acquire()
}

/// Check whether another Distime process currently owns the project lock.
///
/// This intentionally opens only the lock file; status inspection never opens
/// the embedded database. A missing lock file means no process owns the project.
fn lock_is_held_at(path: &Path) -> io::Result<bool> {
    let file = match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };

    let contended_kind = fs2::lock_contended_error().kind();
    match file.try_lock_exclusive() {
        Ok(()) => Ok(false),
        Err(error) if error.kind() == contended_kind => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn project_lock_is_held() -> io::Result<bool> {
    lock_is_held_at(&lock_path())
}

/// Owns both the process lock and the management socket. It is created before
/// the database is opened, so status can observe the boot phase too.
pub struct RuntimeControl {
    _lock: RuntimeLock,
    status: watch::Sender<Value>,
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(unix)]
    stop: watch::Sender<bool>,
    #[cfg(unix)]
    task: Option<JoinHandle<()>>,
    started_at: String,
}

impl RuntimeControl {
    #[cfg(unix)]
    pub fn begin_boot() -> io::Result<Self> {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};

        let directory = PathBuf::from(".distime");
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    ".distime must be a real directory, not a file or symbolic link",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&directory)?;
            }
            Err(error) => return Err(error),
        }

        // The lock is acquired before stale socket cleanup. A live Distime
        // process therefore cannot have its endpoint unlinked by a second one.
        let lock = RuntimeLock::acquire()?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;

        let socket_path = PathBuf::from(CONTROL_SOCKET);
        match fs::symlink_metadata(&socket_path) {
            Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(&socket_path)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    ".distime/control.sock exists but is not a Unix socket; move it aside before starting Distime",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }

        let listener = tokio::net::UnixListener::bind(&socket_path)?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;

        let pid = std::process::id();
        let started_at = now();
        let booting = json!({
            "schema": 2,
            "phase": "booting",
            "pid": pid,
            "started_at": started_at,
            "gateway": "booting",
            "gateway_events_dropped": 0,
            "scheduler": { "running": false },
            "systems": [],
            "queues": {},
        });
        let (status, status_rx) = watch::channel(booting);
        let (stop, stop_rx) = watch::channel(false);
        let task = tokio::spawn(serve(listener, status_rx, stop_rx));

        Ok(Self {
            _lock: lock,
            status,
            socket_path,
            stop,
            task: Some(task),
            started_at,
        })
    }

    #[cfg(not(unix))]
    pub fn begin_boot() -> io::Result<Self> {
        let lock = RuntimeLock::acquire()?;
        let started_at = now();
        let booting = json!({
            "schema": 2,
            "phase": "booting",
            "pid": std::process::id(),
            "started_at": started_at,
            "gateway": "booting",
            "gateway_events_dropped": 0,
            "scheduler": { "running": false },
            "systems": [],
            "queues": {},
        });
        let (status, _) = watch::channel(booting);
        Ok(Self {
            _lock: lock,
            status,
            started_at,
        })
    }

    pub fn status_sender(&self) -> watch::Sender<Value> {
        self.status.clone()
    }

    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    /// Stop accepting management requests before releasing the process lock.
    pub async fn shutdown(mut self) {
        #[cfg(unix)]
        {
            let _ = self.stop.send(true);
            if let Some(task) = self.task.take() {
                let _ = task.await;
            }
        }
    }
}

impl Drop for RuntimeControl {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let _ = self.stop.send(true);
            if let Some(task) = self.task.take() {
                task.abort();
            }
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    protocol: u32,
    request_id: u64,
    command: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Response {
    protocol: u32,
    request_id: u64,
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Ask the runtime for one authoritative status snapshot. No database handle
/// is opened by the CLI.
#[cfg(unix)]
pub async fn request_status() -> io::Result<Value> {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };

    let mut stream = time::timeout(CONTROL_REQUEST_TIMEOUT, UnixStream::connect(CONTROL_SOCKET))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "runtime control connection timed out",
            )
        })??;

    let request = serde_json::to_vec(&Request {
        protocol: CONTROL_PROTOCOL,
        request_id: 1,
        command: "status".into(),
    })
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    stream.write_all(&request).await?;
    stream.write_all(b"\n").await?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    time::timeout(CONTROL_REQUEST_TIMEOUT, reader.read_line(&mut line))
        .await
        .map_err(|_| {
            io::Error::new(io::ErrorKind::TimedOut, "runtime status response timed out")
        })??;
    if line.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "runtime closed the management connection without a response",
        ));
    }

    let response: Response = serde_json::from_str(&line)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if response.protocol != CONTROL_PROTOCOL || response.request_id != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "runtime returned an incompatible management response",
        ));
    }
    if !response.ok {
        return Err(io::Error::other(
            response
                .error
                .unwrap_or_else(|| "runtime rejected the request".into()),
        ));
    }
    response.data.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "runtime status response did not contain a snapshot",
        )
    })
}

#[cfg(not(unix))]
pub async fn request_status() -> io::Result<Value> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "management IPC is not implemented for this operating system yet",
    ))
}

#[cfg(unix)]
async fn serve(
    listener: tokio::net::UnixListener,
    status: watch::Receiver<Value>,
    mut stop: watch::Receiver<bool>,
) {
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    let clients = Arc::new(Semaphore::new(CONTROL_MAX_CLIENTS));
    loop {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let Ok(permit) = clients.clone().try_acquire_owned() else {
                        tracing::debug!("management client limit reached; rejecting connection");
                        drop(stream);
                        continue;
                    };
                    let status = status.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        if let Err(error) = serve_connection(stream, status).await {
                            tracing::debug!(error = %error, "management client disconnected");
                        }
                    });
                }
                Err(error) => {
                    tracing::warn!(error = %error, "management socket accept failed");
                    time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
}

#[cfg(unix)]
async fn serve_connection(
    stream: tokio::net::UnixStream,
    status: watch::Receiver<Value>,
) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};

    let mut stream = BufReader::new(stream);
    let deadline = time::Instant::now() + CONTROL_REQUEST_TIMEOUT;
    let mut frame = Vec::with_capacity(128);

    loop {
        let byte = time::timeout_at(deadline, stream.read_u8())
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "management request timed out")
            })??;
        if byte == b'\n' {
            break;
        }
        if frame.len() >= CONTROL_MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "management request exceeds the frame limit",
            ));
        }
        frame.push(byte);
    }

    let response = match serde_json::from_slice::<Request>(&frame) {
        Ok(request) if request.protocol != CONTROL_PROTOCOL => Response {
            protocol: CONTROL_PROTOCOL,
            request_id: request.request_id,
            ok: false,
            data: None,
            error: Some(format!(
                "unsupported management protocol {}; this runtime supports {}",
                request.protocol, CONTROL_PROTOCOL
            )),
        },
        Ok(request) if request.command == "status" => Response {
            protocol: CONTROL_PROTOCOL,
            request_id: request.request_id,
            ok: true,
            data: Some(status.borrow().clone()),
            error: None,
        },
        Ok(request) => Response {
            protocol: CONTROL_PROTOCOL,
            request_id: request.request_id,
            ok: false,
            data: None,
            error: Some(format!("unknown management command '{}'", request.command)),
        },
        Err(error) => Response {
            protocol: CONTROL_PROTOCOL,
            request_id: 0,
            ok: false,
            data: None,
            error: Some(format!("invalid management request: {error}")),
        },
    };

    let mut body = serde_json::to_vec(&response)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    body.push(b'\n');
    stream.get_mut().write_all(&body).await?;
    stream.get_mut().shutdown().await
}

/// Build the live status view from runtime-owned state.
async fn snapshot(
    pid: u32,
    started_at: &str,
    registry: &kernel::registry::SystemsRegistry,
    gateway: &discord::gateway::EventSink,
    scheduler: &kernel::scheduler::SchedulerStatus,
) -> Value {
    use kernel::registry::Lane;

    let table = registry.read().await;
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    let mut queues = Map::new();
    let mut systems = Vec::with_capacity(entries.len());
    for (name, handle) in entries {
        systems.push(name.clone());
        let mut lanes = Map::new();
        for lane in Lane::ALL {
            let slot = &handle.lanes[lane.idx()];
            let capacity = lane.capacity();
            lanes.insert(
                lane.as_str().to_string(),
                json!({
                    "queued": capacity.saturating_sub(slot.tx.capacity()),
                    "capacity": capacity,
                    "worker_slots": lane.concurrency(),
                    "dropped": slot.dropped.load(std::sync::atomic::Ordering::Relaxed),
                }),
            );
        }
        queues.insert(name.clone(), Value::Object(lanes));
    }

    drop(table);
    let scheduler = scheduler.read().await;

    let gateway_state = gateway.state();
    let phase = match gateway_state {
        discord::gateway::GatewayState::Ready => "running",
        discord::gateway::GatewayState::Reconnecting => "reconnecting",
        discord::gateway::GatewayState::Stopping => "stopping",
        discord::gateway::GatewayState::Failed => "failed",
        discord::gateway::GatewayState::Connecting => "starting",
    };
    let uptime_seconds = chrono::DateTime::parse_from_rfc3339(started_at)
        .ok()
        .map(|started| {
            chrono::Utc::now()
                .signed_duration_since(started.with_timezone(&chrono::Utc))
                .num_seconds()
                .max(0) as u64
        });

    json!({
        "schema": 2,
        "phase": phase,
        "pid": pid,
        "started_at": started_at,
        "uptime_seconds": uptime_seconds,
        "gateway": gateway.state().as_str(),
        "gateway_events_dropped": gateway.dropped(),
        "scheduler": {
            "running": scheduler.running,
            "scheduled": scheduler.scheduled,
            "recurring": scheduler.recurring,
            "one_shot": scheduler.one_shot,
            "next_due_in_seconds": scheduler.next_due_in_seconds,
            "heartbeat_age_seconds": scheduler.last_heartbeat.map(|beat| beat.elapsed().as_secs()),
        },
        "systems": systems,
        "queues": queues,
    })
}

/// Refresh the management snapshot while the runtime is alive. The socket
/// serves the latest in-memory value; it never reads a marker file or database.
pub async fn spawn(
    registry: kernel::registry::SystemsRegistry,
    gateway: discord::gateway::EventSink,
    scheduler: kernel::scheduler::SchedulerStatus,
    started_at: &str,
    status: watch::Sender<Value>,
    mut stop: watch::Receiver<bool>,
) -> JoinHandle<()> {
    let pid = std::process::id();
    let started_at = started_at.to_owned();
    let first = snapshot(pid, &started_at, &registry, &gateway, &scheduler).await;
    status.send_replace(first);

    tokio::spawn(async move {
        let mut interval = time::interval(STATUS_EVERY);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() {
                        break;
                    }
                }
                _ = interval.tick() => {
                    let value = snapshot(pid, &started_at, &registry, &gateway, &scheduler).await;
                    status.send_replace(value);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::RuntimeLock;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn runtime_lock_excludes_a_second_owner_and_releases_on_drop() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let path: PathBuf = std::env::temp_dir().join(format!(
            "distime-runtime-lock-{}-{nonce}",
            std::process::id()
        ));

        assert!(!super::lock_is_held_at(&path).expect("missing lock should be free"));

        let first = RuntimeLock::acquire_at(&path).expect("first lock should succeed");
        assert!(super::lock_is_held_at(&path).expect("held lock should be detectable"));
        let second = RuntimeLock::acquire_at(&path);
        assert_eq!(
            second.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::AlreadyExists)
        );

        drop(first);
        let after_release = RuntimeLock::acquire_at(&path);
        assert!(
            after_release.is_ok(),
            "lock should be released when its owner drops"
        );
        drop(after_release);
        assert!(!super::lock_is_held_at(&path).expect("released lock should be free"));
        let _ = fs::remove_file(path);
    }
}
