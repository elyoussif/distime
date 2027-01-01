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
const CONTROL_MAX_RESPONSE: usize = 1024 * 1024;
const CONTROL_MAX_CLIENTS: usize = 32;
const STATUS_EVERY: Duration = Duration::from_secs(5);
const DATABASE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

async fn database_status(db: &database::Connection) -> Value {
    let started = std::time::Instant::now();
    let result = time::timeout(DATABASE_PROBE_TIMEOUT, db.query("RETURN 1")).await;
    let state = match result {
        Ok(Ok(response)) => match response.check() {
            Ok(_) => "ready",
            Err(_) => "unavailable",
        },
        Ok(Err(_)) | Err(_) => "unavailable",
    };
    json!({
        "state": state,
        "probe_latency_ms": started.elapsed().as_millis() as u64,
    })
}

fn control_directory(root: &Path) -> PathBuf {
    root.join(".distime")
}

/// Resolve the project control directory without following symlinks. The
/// optional create path handles the first-start race where two local Distime
/// commands both attempt to create .distime.
fn control_directory_at(root: &Path, create: bool) -> io::Result<Option<PathBuf>> {
    let directory = control_directory(root);
    let resolved = match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_dir() => Some(directory),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                ".distime must be a real directory, not a file or symbolic link",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => None,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match create_private_control_directory(&directory) {
                Ok(()) => Some(directory),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let metadata = fs::symlink_metadata(&directory)?;
                    if metadata.file_type().is_dir() {
                        Some(directory)
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            ".distime must be a real directory, not a file or symbolic link",
                        ));
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    };

    if create && let Some(path) = &resolved {
        set_private_control_directory(path)?;
    }
    Ok(resolved)
}

fn set_private_control_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Create .distime with restrictive permissions from its first filesystem
/// operation, then verify/tighten the mode for pre-existing directories.
fn create_private_control_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}

fn socket_path() -> PathBuf {
    PathBuf::from(CONTROL_SOCKET)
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
    fn acquire_at(path: &Path) -> io::Result<Self> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_file() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the project runtime lock must be a regular file, not a symbolic link",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }

        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        Ok(Self { _file: file })
    }
}

/// Acquire the project lock for the duration of an offline database operation.
pub fn maintenance_lock() -> io::Result<RuntimeLock> {
    maintenance_lock_at(Path::new("."))
}

fn maintenance_lock_at(root: &Path) -> io::Result<RuntimeLock> {
    let directory =
        control_directory_at(root, true)?.expect("create=true always returns a control directory");
    RuntimeLock::acquire_at(&directory.join("runtime.lock"))
}

/// Check whether another Distime process currently owns the project lock.
///
/// This intentionally opens only the lock file; status inspection never opens
/// the embedded database. A missing lock file means no process owns the project.
fn lock_is_held_at(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the project runtime lock must be a regular file, not a symbolic link",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }

    let file = OpenOptions::new().read(true).write(true).open(path)?;

    let contended_kind = fs2::lock_contended_error().kind();
    match file.try_lock_exclusive() {
        Ok(()) => Ok(false),
        Err(error) if error.kind() == contended_kind => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn project_lock_is_held() -> io::Result<bool> {
    project_lock_is_held_at(Path::new("."))
}

fn project_lock_is_held_at(root: &Path) -> io::Result<bool> {
    let Some(directory) = control_directory_at(root, false)? else {
        return Ok(false);
    };
    lock_is_held_at(&directory.join("runtime.lock"))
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
        Self::begin_boot_at(Path::new("."))
    }

    #[cfg(unix)]
    fn begin_boot_at(root: &Path) -> io::Result<Self> {
        Self::begin_boot_at_with_logs(root, super::log::LogBuffer::global())
    }

    #[cfg(unix)]
    fn begin_boot_at_with_logs(root: &Path, logs: super::log::LogBuffer) -> io::Result<Self> {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};

        let directory = control_directory_at(root, true)?
            .expect("create=true always returns a control directory");

        // The lock is acquired before stale socket cleanup. A live Distime
        // process therefore cannot have its endpoint unlinked by a second one.
        let lock = RuntimeLock::acquire_at(&directory.join("runtime.lock"))?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;

        let socket_path = root.join(CONTROL_SOCKET);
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
            "schema": 3,
            "phase": "booting",
            "pid": pid,
            "started_at": started_at,
            "updated_at": now(),
            "gateway": "booting",
            "gateway_events_dropped": 0,
            "database": { "state": "starting" },
            "scheduler": { "running": false },
            "application": null,
            "queues": {},
        });
        let (status, status_rx) = watch::channel(booting);
        let (stop, stop_rx) = watch::channel(false);
        let task = tokio::spawn(serve(listener, status_rx, logs, stop_rx));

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
        let lock = maintenance_lock()?;
        let started_at = now();
        let booting = json!({
            "schema": 2,
            "phase": "booting",
            "pid": std::process::id(),
            "started_at": started_at,
            "gateway": "booting",
            "gateway_events_dropped": 0,
            "scheduler": { "running": false },
            "application": null,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lines: Option<usize>,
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

#[derive(Debug)]
pub enum TailEvent {
    Entry(super::log::LogEntry),
    Gap { dropped: u64 },
}

#[cfg(unix)]
pub struct TailStream {
    reader: tokio::io::BufReader<tokio::net::UnixStream>,
    request_id: u64,
}

#[cfg(unix)]
impl TailStream {
    pub async fn next(&mut self) -> io::Result<Option<TailEvent>> {
        use tokio::io::AsyncReadExt;

        let mut frame = Vec::with_capacity(256);
        loop {
            let byte = match self.reader.read_u8().await {
                Ok(byte) => byte,
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof && frame.is_empty() => {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            if byte == b'\n' {
                break;
            }
            if frame.len() >= CONTROL_MAX_RESPONSE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "runtime tail event exceeds the frame limit",
                ));
            }
            frame.push(byte);
        }

        let response: Response = serde_json::from_slice(&frame)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if response.protocol != CONTROL_PROTOCOL || response.request_id != self.request_id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime returned an incompatible tail event",
            ));
        }
        if !response.ok {
            return Err(io::Error::other(
                response
                    .error
                    .unwrap_or_else(|| "runtime rejected the tail request".into()),
            ));
        }
        let data = response.data.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime tail event did not contain data",
            )
        })?;
        match data["kind"].as_str() {
            Some("entry") => serde_json::from_value(data["entry"].clone())
                .map(TailEvent::Entry)
                .map(Some)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Some("gap") => Ok(Some(TailEvent::Gap {
                dropped: data["dropped"].as_u64().unwrap_or_default(),
            })),
            Some(kind) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown runtime tail event '{kind}'"),
            )),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime tail event did not contain a kind",
            )),
        }
    }
}

/// Open the runtime's bounded live log stream and receive its initial history.
#[cfg(unix)]
pub async fn open_tail(lines: usize) -> io::Result<(Vec<super::log::LogEntry>, TailStream)> {
    open_tail_at(&socket_path(), lines).await
}

#[cfg(unix)]
async fn open_tail_at(
    path: &Path,
    lines: usize,
) -> io::Result<(Vec<super::log::LogEntry>, TailStream)> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };

    let request_id = 2;
    let deadline = time::Instant::now() + CONTROL_REQUEST_TIMEOUT;
    let mut stream = time::timeout_at(deadline, UnixStream::connect(path))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "runtime control connection timed out",
            )
        })??;
    let request = serde_json::to_vec(&Request {
        protocol: CONTROL_PROTOCOL,
        request_id,
        command: "tail".into(),
        lines: Some(lines.clamp(1, 500)),
    })
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    time::timeout_at(deadline, async {
        stream.write_all(&request).await?;
        stream.write_all(b"\n").await
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "runtime tail request timed out"))??;

    let mut reader = BufReader::new(stream);
    let mut frame = Vec::with_capacity(512);
    loop {
        let byte = time::timeout_at(deadline, reader.read_u8())
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "runtime tail response timed out")
            })??;
        if byte == b'\n' {
            break;
        }
        if frame.len() >= CONTROL_MAX_RESPONSE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime tail history exceeds the response frame limit",
            ));
        }
        frame.push(byte);
    }

    let response: Response = serde_json::from_slice(&frame)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if response.protocol != CONTROL_PROTOCOL || response.request_id != request_id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "runtime returned an incompatible tail response",
        ));
    }
    if !response.ok {
        return Err(io::Error::other(
            response
                .error
                .unwrap_or_else(|| "runtime rejected the tail request".into()),
        ));
    }
    let data = response.data.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "runtime tail response did not contain history",
        )
    })?;
    if data["kind"] != "history" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "runtime tail response did not contain an initial history frame",
        ));
    }
    let entries = serde_json::from_value(data["entries"].clone())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;

    Ok((entries, TailStream { reader, request_id }))
}

#[cfg(not(unix))]
pub async fn open_tail(
    _lines: usize,
) -> io::Result<(Vec<super::log::LogEntry>, UnsupportedTailStream)> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "management log streaming is not implemented for this operating system yet",
    ))
}

#[cfg(not(unix))]
pub struct UnsupportedTailStream;

/// Ask the runtime for one authoritative status snapshot. No database handle
/// is opened by the CLI.
#[cfg(unix)]
pub async fn request_status() -> io::Result<Value> {
    request_status_at(&socket_path()).await
}

#[cfg(unix)]
async fn request_status_at(path: &Path) -> io::Result<Value> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };

    let deadline = time::Instant::now() + CONTROL_REQUEST_TIMEOUT;
    let mut stream = time::timeout_at(deadline, UnixStream::connect(path))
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
        lines: None,
    })
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    time::timeout_at(deadline, async {
        stream.write_all(&request).await?;
        stream.write_all(b"\n").await
    })
    .await
    .map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "runtime management request timed out",
        )
    })??;

    let mut reader = BufReader::new(stream);
    let mut frame = Vec::with_capacity(512);
    loop {
        let byte = time::timeout_at(deadline, reader.read_u8())
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "runtime status response timed out")
            })??;
        if byte == b'\n' {
            break;
        }
        if frame.len() >= CONTROL_MAX_RESPONSE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "runtime status response exceeds the frame limit",
            ));
        }
        frame.push(byte);
    }
    if frame.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "runtime closed the management connection without a response",
        ));
    }

    let response: Response = serde_json::from_slice(&frame)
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
    logs: super::log::LogBuffer,
    mut stop: watch::Receiver<bool>,
) {
    use std::sync::Arc;
    use tokio::{sync::Semaphore, task::JoinSet};

    let clients = Arc::new(Semaphore::new(CONTROL_MAX_CLIENTS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            joined = connections.join_next(), if !connections.is_empty() => {
                if let Some(Err(error)) = joined {
                    tracing::debug!(error = %error, "management client task failed");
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
                    let logs = logs.clone();
                    let client_stop = stop.clone();
                    connections.spawn(async move {
                        let _permit = permit;
                        if let Err(error) =
                            serve_connection(stream, status, logs, client_stop).await
                        {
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

    // Tail subscriptions are long-lived. Stop them and drain every accepted
    // connection before the runtime releases its project lock.
    while let Some(result) = connections.join_next().await {
        if let Err(error) = result {
            tracing::debug!(error = %error, "management client task failed during shutdown");
        }
    }
}

#[cfg(unix)]
async fn serve_connection(
    stream: tokio::net::UnixStream,
    status: watch::Receiver<Value>,
    logs: super::log::LogBuffer,
    stop: watch::Receiver<bool>,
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

    let parsed_request = serde_json::from_slice::<Request>(&frame);
    if let Ok(request) = &parsed_request
        && request.protocol == CONTROL_PROTOCOL
        && request.command == "tail"
    {
        return serve_tail(
            stream.get_mut(),
            logs,
            request.request_id,
            request.lines.unwrap_or(50),
            stop,
        )
        .await;
    }

    let response = match parsed_request {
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

    let response_request_id = response.request_id;
    let mut body = serde_json::to_vec(&response)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if body.len() > CONTROL_MAX_RESPONSE {
        let oversized = Response {
            protocol: CONTROL_PROTOCOL,
            request_id: response_request_id,
            ok: false,
            data: None,
            error: Some("runtime status snapshot exceeds the response frame limit".into()),
        };
        body = serde_json::to_vec(&oversized)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    }
    body.push(b'\n');
    time::timeout(CONTROL_REQUEST_TIMEOUT, stream.get_mut().write_all(&body))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "management response write timed out",
            )
        })??;
    stream.get_mut().shutdown().await
}

#[cfg(unix)]
async fn send_tail_frame(
    stream: &mut tokio::net::UnixStream,
    request_id: u64,
    data: Value,
) -> io::Result<()> {
    use tokio::io::AsyncWriteExt;

    let response = Response {
        protocol: CONTROL_PROTOCOL,
        request_id,
        ok: true,
        data: Some(data),
        error: None,
    };
    let mut body = serde_json::to_vec(&response)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if body.len() > CONTROL_MAX_RESPONSE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "tail event exceeds the management response frame limit",
        ));
    }
    body.push(b'\n');
    time::timeout(CONTROL_REQUEST_TIMEOUT, stream.write_all(&body))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "management tail client is too slow",
            )
        })??;
    Ok(())
}

#[cfg(unix)]
async fn serve_tail(
    stream: &mut tokio::net::UnixStream,
    logs: super::log::LogBuffer,
    request_id: u64,
    lines: usize,
    mut stop: watch::Receiver<bool>,
) -> io::Result<()> {
    let mut receiver = logs.subscribe();
    let history = logs.snapshot(lines.clamp(1, 500));
    let mut last_sequence = history
        .last()
        .map(|entry| entry.sequence)
        .unwrap_or_default();

    send_tail_frame(
        stream,
        request_id,
        json!({
            "kind": "history",
            "entries": history,
            "last_sequence": last_sequence,
        }),
    )
    .await?;

    if *stop.borrow() {
        return Ok(());
    }

    loop {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    return Ok(());
                }
            }
            readable = stream.readable() => {
                readable?;
                let mut byte = [0u8; 1];
                match stream.try_read(&mut byte) {
                    Ok(0) => return Ok(()),
                    Ok(_) => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "tail client sent unexpected data after its request",
                        ));
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
            received = receiver.recv() => match received {
            Ok(entry) => {
                if entry.sequence <= last_sequence {
                    continue;
                }
                if entry.sequence > last_sequence.saturating_add(1) {
                    send_tail_frame(
                        stream,
                        request_id,
                        json!({
                            "kind": "gap",
                            "dropped": entry.sequence - last_sequence - 1,
                        }),
                    )
                    .await?;
                }
                last_sequence = entry.sequence;
                send_tail_frame(
                    stream,
                    request_id,
                    json!({ "kind": "entry", "entry": entry }),
                )
                .await?;
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                // Recover from the bounded history ring, but be explicit about
                // any prefix that has already been evicted from that ring.
                let history = logs.snapshot(500);
                if let Some(first) = history.first()
                    && first.sequence > last_sequence.saturating_add(1)
                {
                    send_tail_frame(
                        stream,
                        request_id,
                        json!({
                            "kind": "gap",
                            "dropped": first.sequence - last_sequence - 1,
                        }),
                    )
                    .await?;
                    last_sequence = first.sequence - 1;
                }

                let previous_sequence = last_sequence;
                for entry in history
                    .into_iter()
                    .filter(|entry| entry.sequence > previous_sequence)
                {
                    if entry.sequence > last_sequence.saturating_add(1) {
                        send_tail_frame(
                            stream,
                            request_id,
                            json!({
                                "kind": "gap",
                                "dropped": entry.sequence - last_sequence - 1,
                            }),
                        )
                        .await?;
                    }
                    last_sequence = entry.sequence;
                    send_tail_frame(
                        stream,
                        request_id,
                        json!({ "kind": "entry", "entry": entry }),
                    )
                    .await?;
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    }
}

/// Build the live status view from runtime-owned state.
async fn snapshot(
    pid: u32,
    started_at: &str,
    registry: &kernel::registry::SystemsRegistry,
    gateway: &discord::gateway::EventSink,
    scheduler: &kernel::scheduler::SchedulerStatus,
    event_inbox: &runtime::events::EventInboxStatus,
    database: &database::Connection,
) -> Value {
    use kernel::registry::Lane;

    let table = registry.read().await;
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    let mut queues = Map::new();
    let mut application = None;
    for (name, handle) in entries {
        application = Some(name.clone());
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
                    "worker_restarts": slot.worker_restarts.load(std::sync::atomic::Ordering::Relaxed),
                    "dropped": slot.dropped.load(std::sync::atomic::Ordering::Relaxed),
                }),
            );
        }
        queues.insert(name.clone(), Value::Object(lanes));
    }

    drop(table);
    let scheduler = scheduler.read().await;
    let scheduled_jobs: Vec<_> = scheduler
        .jobs
        .iter()
        .map(|job| {
            json!({
                "system": job.system,
                "job": job.job,
                "kind": job.kind,
                "next_due_in_seconds": job.next_due_in_seconds,
            })
        })
        .collect();

    let inbox = event_inbox.snapshot().await;
    let database = database_status(database).await;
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
        "updated_at": now(),
        "uptime_seconds": uptime_seconds,
        "gateway": gateway.state().as_str(),
        "gateway_events_dropped": gateway.dropped(),
        "database": database,
        "scheduler": {
            "running": scheduler.running,
            "scheduled": scheduler.scheduled,
            "recurring": scheduler.recurring,
            "one_shot": scheduler.one_shot,
            "next_due_in_seconds": scheduler.next_due_in_seconds,
            "heartbeat_age_seconds": scheduler.last_heartbeat.map(|beat| beat.elapsed().as_secs()),
            "jobs_total": scheduler.scheduled,
            "jobs_truncated": scheduler.jobs_truncated,
            "jobs": scheduled_jobs,
        },
        "application": application,
        "queues": queues,
        "observer_inbox": {
            "pending": inbox.pending,
            "running": inbox.running,
            "retrying": inbox.retrying,
            "dead": inbox.dead,
        },
    })
}

/// Database and inbox state are grouped because they describe durable runtime services.
pub struct RuntimeStatusData {
    pub database: database::Connection,
    pub event_inbox: runtime::events::EventInboxStatus,
}

/// Refresh the management snapshot while the runtime is alive. The socket
/// serves the latest in-memory value and includes a bounded embedded-database probe.
pub async fn spawn(
    registry: kernel::registry::SystemsRegistry,
    gateway: discord::gateway::EventSink,
    scheduler: kernel::scheduler::SchedulerStatus,
    data: RuntimeStatusData,
    started_at: &str,
    status: watch::Sender<Value>,
    mut stop: watch::Receiver<bool>,
) -> JoinHandle<()> {
    let RuntimeStatusData {
        database,
        event_inbox,
    } = data;
    let pid = std::process::id();
    let started_at = started_at.to_owned();
    let first = snapshot(
        pid,
        &started_at,
        &registry,
        &gateway,
        &scheduler,
        &event_inbox,
        &database,
    )
    .await;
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
                    let value = snapshot(pid, &started_at, &registry, &gateway, &scheduler, &event_inbox, &database).await;
                    status.send_replace(value);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{RuntimeLock, database_status};
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[tokio::test]
    async fn database_probe_reports_a_responsive_embedded_database() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        let status = database_status(&db).await;
        assert_eq!(status["state"], "ready");
        assert!(status["probe_latency_ms"].as_u64().is_some());
    }

    #[tokio::test]
    async fn database_probe_reports_unavailable_after_shutdown() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        db.shutdown()
            .await
            .expect("embedded database should close cleanly");

        let status = database_status(&db).await;
        assert_eq!(status["state"], "unavailable");
    }

    #[cfg(unix)]
    fn temp_project() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("distime-control-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).expect("temporary project directory should be created");
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn control_endpoint_reports_boot_state_and_releases_resources_on_shutdown() {
        let root = temp_project();
        let directory = root.join(".distime");
        let socket = directory.join("control.sock");
        let lock = directory.join("runtime.lock");

        let control = super::RuntimeControl::begin_boot_at(&root)
            .expect("runtime control should bind in a fresh project");
        assert!(super::lock_is_held_at(&lock).expect("runtime lock should be inspectable"));

        let snapshot = super::request_status_at(&socket)
            .await
            .expect("boot snapshot should be served");
        assert_eq!(snapshot["phase"], "booting");
        assert_eq!(snapshot["pid"], std::process::id());

        control.shutdown().await;

        assert!(!socket.exists(), "shutdown should remove the socket path");
        assert!(
            !super::lock_is_held_at(&lock).expect("released lock should be inspectable"),
            "shutdown should release project ownership"
        );
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_second_runtime_cannot_unlink_the_live_control_socket() {
        let root = temp_project();
        let socket = root.join(".distime/control.sock");

        let control =
            super::RuntimeControl::begin_boot_at(&root).expect("first runtime should start");
        let second = super::RuntimeControl::begin_boot_at(&root);
        assert_eq!(
            second.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::AlreadyExists)
        );

        let snapshot = super::request_status_at(&socket)
            .await
            .expect("first runtime socket should remain available");
        assert_eq!(snapshot["phase"], "booting");

        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_reclaims_a_stale_socket_after_locking_the_project() {
        use tokio::net::UnixListener;

        let root = temp_project();
        let directory = root.join(".distime");
        fs::create_dir(&directory).expect("control directory should be created");
        let socket = directory.join("control.sock");

        let stale_listener = UnixListener::bind(&socket).expect("stale socket should be created");
        drop(stale_listener);
        assert!(socket.exists());

        let control = super::RuntimeControl::begin_boot_at(&root)
            .expect("startup should reclaim a stale socket");
        let snapshot = super::request_status_at(&socket)
            .await
            .expect("new control socket should respond");
        assert_eq!(snapshot["phase"], "booting");

        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[test]
    fn control_directory_symlinks_are_rejected() {
        use std::os::unix::fs::symlink;

        let root = temp_project();
        let target = temp_project();
        symlink(&target, root.join(".distime"))
            .expect("control directory symlink should be created");

        let result = super::RuntimeControl::begin_boot_at(&root);
        assert_eq!(
            result.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
        let maintenance = super::maintenance_lock_at(&root);
        assert_eq!(
            maintenance.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
        let inspection = super::project_lock_is_held_at(&root);
        assert_eq!(
            inspection.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
        assert!(
            !target.join("runtime.lock").exists(),
            "a symlink target must not receive the project lock"
        );

        fs::remove_file(root.join(".distime")).expect("symlink should be removed");
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
        fs::remove_dir_all(target).expect("temporary target should be cleaned up");
    }

    #[cfg(unix)]
    #[test]
    fn maintenance_lock_creates_private_control_directory_and_lock_file() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_project();
        let lock = super::maintenance_lock_at(&root)
            .expect("maintenance should create a private control directory and lock");
        let directory_mode = fs::metadata(root.join(".distime"))
            .expect("control directory should exist")
            .permissions()
            .mode()
            & 0o777;
        let lock_mode = fs::metadata(root.join(".distime/runtime.lock"))
            .expect("runtime lock should exist")
            .permissions()
            .mode()
            & 0o777;

        assert_eq!(directory_mode, 0o700);
        assert_eq!(lock_mode, 0o600);

        drop(lock);
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[test]
    fn runtime_lock_symlinks_are_rejected_for_acquisition_and_inspection() {
        use std::os::unix::fs::symlink;

        let root = temp_project();
        let directory = root.join(".distime");
        fs::create_dir(&directory).expect("control directory should be created");
        let external_lock = root.join("external.lock");
        fs::File::create(&external_lock).expect("external file should be created");
        let lock = directory.join("runtime.lock");
        symlink(&external_lock, &lock).expect("runtime lock symlink should be created");

        assert_eq!(
            RuntimeLock::acquire_at(&lock)
                .err()
                .map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
        assert_eq!(
            super::lock_is_held_at(&lock)
                .err()
                .map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );

        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn control_server_rejects_malformed_and_oversized_requests() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::UnixStream,
        };

        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let control =
            super::RuntimeControl::begin_boot_at(&root).expect("runtime control should start");

        let mut malformed = UnixStream::connect(&socket)
            .await
            .expect("client should connect");
        malformed
            .write_all(b"{invalid json}\n")
            .await
            .expect("malformed request should be sent");
        let mut response = Vec::new();
        malformed
            .read_to_end(&mut response)
            .await
            .expect("malformed response should be readable");
        let response: super::Response =
            serde_json::from_slice(&response).expect("error response should be valid JSON");
        assert!(!response.ok);
        assert!(
            response
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("invalid management request")
        );

        let mut oversized = UnixStream::connect(&socket)
            .await
            .expect("second client should connect");
        let frame = vec![b'x'; super::CONTROL_MAX_FRAME + 1];
        oversized
            .write_all(&frame)
            .await
            .expect("oversized request should be sent");
        let mut response = Vec::new();
        oversized
            .read_to_end(&mut response)
            .await
            .expect("oversized connection should close cleanly");
        assert!(
            response.is_empty(),
            "oversized requests should be dropped without allocating a response"
        );

        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn control_server_rejects_unknown_commands_and_protocol_versions() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::UnixStream,
        };

        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let control =
            super::RuntimeControl::begin_boot_at(&root).expect("runtime control should start");

        for (protocol, command, request_id, expected_error) in [
            (
                super::CONTROL_PROTOCOL,
                "restart",
                41,
                "unknown management command",
            ),
            (
                super::CONTROL_PROTOCOL + 1,
                "status",
                42,
                "unsupported management protocol",
            ),
        ] {
            let mut stream = UnixStream::connect(&socket)
                .await
                .expect("client should connect");
            let request = serde_json::json!({
                "protocol": protocol,
                "request_id": request_id,
                "command": command
            });
            let mut frame = serde_json::to_vec(&request).expect("request should serialize");
            frame.push(b'\n');
            stream
                .write_all(&frame)
                .await
                .expect("request should be sent");
            let mut response = Vec::new();
            stream
                .read_to_end(&mut response)
                .await
                .expect("response should be readable");
            let response: super::Response =
                serde_json::from_slice(&response).expect("response should be valid JSON");
            assert_eq!(response.request_id, request_id);
            assert!(!response.ok);
            assert!(
                response
                    .error
                    .as_deref()
                    .unwrap_or_default()
                    .contains(expected_error)
            );
        }

        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[test]
    fn worst_case_json_escaped_log_history_fits_the_ipc_response_limit() {
        use super::super::log::LogBuffer;

        let logs = LogBuffer::new();
        let control_character = "\u{1}".repeat(1024);
        for _ in 0..128 {
            logs.push_line(control_character.clone());
        }

        let response = super::Response {
            protocol: super::CONTROL_PROTOCOL,
            request_id: 2,
            ok: true,
            data: Some(serde_json::json!({
                "kind": "history",
                "entries": logs.snapshot(500),
                "last_sequence": 128,
            })),
            error: None,
        };
        let frame = serde_json::to_vec(&response).expect("worst-case log history should serialize");
        assert!(
            frame.len() <= super::CONTROL_MAX_RESPONSE,
            "encoded history frame is {} bytes",
            frame.len()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tail_stream_replays_history_and_delivers_live_entries() {
        use super::super::log::LogBuffer;

        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let logs = LogBuffer::new();
        logs.push_line("runtime booted".into());

        let control = super::RuntimeControl::begin_boot_at_with_logs(&root, logs.clone())
            .expect("runtime control should start with an isolated log buffer");
        let (history, mut tail) = super::open_tail_at(&socket, 10)
            .await
            .expect("tail should return initial history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].line, "runtime booted");

        logs.push_line("gateway connected".into());
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), tail.next())
            .await
            .expect("live log event should arrive")
            .expect("tail event should be valid");
        match event {
            Some(super::TailEvent::Entry(entry)) => {
                assert_eq!(entry.line, "gateway connected");
            }
            Some(super::TailEvent::Gap { dropped }) => {
                panic!("unexpected log gap of {dropped} entries");
            }
            None => panic!("tail stream closed before the live entry arrived"),
        }

        drop(tail);
        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tail_stream_reports_eviction_and_replays_retained_history_after_lag() {
        use super::super::log::LogBuffer;

        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let logs = LogBuffer::new();
        let control = super::RuntimeControl::begin_boot_at_with_logs(&root, logs.clone())
            .expect("runtime control should start with an isolated log buffer");
        let (_history, mut tail) = super::open_tail_at(&socket, 10)
            .await
            .expect("tail connection should open");

        // Overflow both the 256-entry broadcast channel and the 500-entry
        // retained ring so the server must report an unrecoverable prefix.
        for index in 0..600 {
            logs.push_line(format!("burst {index}"));
        }

        let gap = tokio::time::timeout(std::time::Duration::from_secs(5), tail.next())
            .await
            .expect("eviction gap should arrive")
            .expect("gap event should be valid");
        assert!(matches!(gap, Some(super::TailEvent::Gap { dropped: 100 })));

        let mut sequences = Vec::with_capacity(500);
        for _ in 0..500 {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), tail.next())
                .await
                .expect("buffered log event should arrive")
                .expect("tail event should be valid");
            match event {
                Some(super::TailEvent::Entry(entry)) => sequences.push(entry.sequence),
                Some(super::TailEvent::Gap { dropped }) => {
                    panic!("unexpected second log gap of {dropped} entries");
                }
                None => panic!("tail stream closed before retained history was replayed"),
            }
        }

        assert_eq!(sequences.len(), 500);
        assert_eq!(sequences.first(), Some(&101));
        assert_eq!(sequences.last(), Some(&600));
        drop(tail);
        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tail_reports_prefix_evicted_from_the_byte_bounded_history_ring() {
        use super::super::log::LogBuffer;

        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let logs = LogBuffer::new();
        let control = super::RuntimeControl::begin_boot_at_with_logs(&root, logs.clone())
            .expect("runtime control should start with an isolated log buffer");
        let (history, mut tail) = super::open_tail_at(&socket, 50)
            .await
            .expect("tail connection should open");
        assert!(history.is_empty());

        // The log byte budget retains only the newest few 32 KiB entries.
        // 300 writes also overflow the independent broadcast channel.
        let body = "x".repeat(32 * 1024 - 5);
        for index in 0..300 {
            logs.push_line(format!("{index:03}: {body}"));
        }

        match tokio::time::timeout(std::time::Duration::from_secs(5), tail.next())
            .await
            .expect("eviction gap should arrive")
            .expect("gap frame should be valid")
        {
            Some(super::TailEvent::Gap { dropped }) => assert_eq!(dropped, 296),
            other => panic!("expected a 296-entry eviction gap, got {other:?}"),
        }

        for expected in 296..300 {
            match tokio::time::timeout(std::time::Duration::from_secs(5), tail.next())
                .await
                .expect("retained log entry should arrive")
                .expect("tail entry should be valid")
            {
                Some(super::TailEvent::Entry(entry)) => {
                    assert!(entry.line.starts_with(&format!("{expected:03}:")));
                    assert_eq!(entry.sequence, expected + 1);
                }
                other => panic!("expected retained entry {expected}, got {other:?}"),
            }
        }

        drop(tail);
        control.shutdown().await;
        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runtime_shutdown_closes_tail_subscribers_before_releasing_the_lock() {
        let root = temp_project();
        let socket = root.join(".distime/control.sock");
        let control =
            super::RuntimeControl::begin_boot_at(&root).expect("runtime control should start");
        let (_history, mut tail) = super::open_tail_at(&socket, 10)
            .await
            .expect("tail connection should open");

        control.shutdown().await;

        let closed = tokio::time::timeout(std::time::Duration::from_secs(1), tail.next())
            .await
            .expect("tail stream should close during shutdown")
            .expect("stream closure should not be a protocol error");
        assert!(closed.is_none());

        fs::remove_dir_all(root).expect("temporary project should be cleaned up");
    }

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
