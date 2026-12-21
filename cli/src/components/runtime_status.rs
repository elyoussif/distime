//! A small, project-local runtime heartbeat for `distime status`.
//!
//! It deliberately reports only facts the running process can publish. A
//! heartbeat that stops is marked stale by the reader; it is never presented
//! as proof that a crashed process shut down cleanly.

use std::{
    fs,
    fs::OpenOptions,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use fs2::FileExt;

use kernel::registry::{Lane, SystemsRegistry};
use serde_json::{Map, Value, json};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{self, MissedTickBehavior},
};

const HEARTBEAT_EVERY: Duration = Duration::from_secs(5);

fn marker_path() -> PathBuf {
    PathBuf::from(".distime").join("runtime.json")
}

fn lock_path() -> PathBuf {
    PathBuf::from(".distime").join("runtime.lock")
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

async fn snapshot(
    pid: u32,
    started_at: &str,
    registry: &SystemsRegistry,
    gateway: &discord::gateway::EventSink,
    scheduler: &kernel::scheduler::SchedulerStatus,
) -> Value {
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

    json!({
        "schema": 1,
        "phase": "running",
        "pid": pid,
        "started_at": started_at,
        "updated_at": now(),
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

fn write_snapshot(path: &Path, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, body)?;
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            // Windows does not replace an existing destination with rename.
            if path.exists() {
                fs::remove_file(path)?;
                fs::rename(&temp, path)
            } else {
                let _ = fs::remove_file(&temp);
                Err(first)
            }
        }
    }
}

fn remove_if_owned(path: &Path, pid: u32) {
    let owned = fs::read_to_string(path)
        .ok()
        .and_then(|src| serde_json::from_str::<Value>(&src).ok())
        .and_then(|value| value.get("pid").and_then(Value::as_u64))
        == Some(pid as u64);
    if owned {
        let _ = fs::remove_file(path);
    }
}

/// An advisory OS-level lock shared by the runtime and every Distime
/// database-maintenance command. The operating system releases it on exit or
/// crash, unlike a lock-file-exists convention that can leave stale locks.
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
                    "another Distime process holds the project runtime lock",
                )
            } else {
                error
            }
        })?;
        Ok(Self { _file: file })
    }
}

/// Acquire the same exclusive lock used by `distime run` for the duration of a
/// database maintenance operation.
pub fn maintenance_lock() -> io::Result<RuntimeLock> {
    let lock = RuntimeLock::acquire()?;
    ensure_no_fresh_legacy_marker()?;
    Ok(lock)
}

fn ensure_no_fresh_legacy_marker() -> io::Result<()> {
    let path = marker_path();
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let marker: Value = serde_json::from_str(&source).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("existing runtime marker is invalid: {error}"),
        )
    })?;
    let timestamp = marker
        .get("updated_at")
        .and_then(Value::as_str)
        .ok_or_else(|| io::Error::new(
            io::ErrorKind::InvalidData,
            "existing runtime marker has no update timestamp",
        ))?;
    let timestamp = chrono::DateTime::parse_from_rfc3339(timestamp).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("existing runtime marker timestamp is invalid: {error}"),
        )
    })?;
    let age = chrono::Utc::now()
        .signed_duration_since(timestamp.with_timezone(&chrono::Utc))
        .num_seconds();
    if age <= 15 {
        let owner = marker
            .get("pid")
            .and_then(Value::as_u64)
            .map(|pid| format!("PID {pid}"))
            .unwrap_or_else(|| "an unknown process".into());
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("a fresh runtime heartbeat is already owned by {owner}"),
        ));
    }
    Ok(())
}

/// Holds the OS lock and heartbeat identity from the start of boot. The lock
/// stays in the `run` future for the full lifetime of the bot process.
pub struct RuntimeMarker {
    path: PathBuf,
    pid: u32,
    started_at: String,
    _lock: RuntimeLock,
}

impl RuntimeMarker {
    pub fn begin_boot() -> io::Result<Self> {
        let lock = RuntimeLock::acquire()?;
        ensure_no_fresh_legacy_marker()?;
        let path = marker_path();
        fs::create_dir_all(path.parent().unwrap_or_else(|| Path::new(".")))?;

        let marker = Self {
            path,
            pid: std::process::id(),
            started_at: now(),
            _lock: lock,
        };
        let booting = json!({
            "schema": 1,
            "pid": marker.pid,
            "started_at": marker.started_at,
            "updated_at": marker.started_at,
            "phase": "booting",
            "gateway": "booting",
            "gateway_events_dropped": 0,
            "scheduler": { "running": false },
            "systems": [],
            "queues": {},
        });
        write_snapshot(&marker.path, &booting)?;
        Ok(marker)
    }
}

impl Drop for RuntimeMarker {
    fn drop(&mut self) {
        remove_if_owned(&self.path, self.pid);
    }
}

/// Start refreshing the marker acquired at the beginning of boot.
pub async fn spawn(
    registry: SystemsRegistry,
    gateway: discord::gateway::EventSink,
    scheduler: kernel::scheduler::SchedulerStatus,
    marker: &RuntimeMarker,
    mut stop: watch::Receiver<bool>,
) -> io::Result<JoinHandle<()>> {
    let path = marker.path.clone();
    let pid = marker.pid;
    let started_at = marker.started_at.clone();
    let first = snapshot(pid, &started_at, &registry, &gateway, &scheduler).await;
    write_snapshot(&path, &first)?;

    Ok(tokio::spawn(async move {
        let mut interval = time::interval(HEARTBEAT_EVERY);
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
                    if let Err(error) = write_snapshot(&path, &value) {
                        tracing::warn!(error = %error, "could not update runtime status marker");
                    }
                }
            }
        }
        remove_if_owned(&path, pid);
    }))
}

#[cfg(test)]
mod tests {
    use super::RuntimeLock;
    use std::{fs, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    #[test]
    fn runtime_lock_excludes_a_second_owner_and_releases_on_drop() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let path: PathBuf = std::env::temp_dir()
            .join(format!("distime-runtime-lock-{}-{nonce}", std::process::id()));

        let first = RuntimeLock::acquire_at(&path).expect("first lock should succeed");
        let second = RuntimeLock::acquire_at(&path);
        assert_eq!(second.err().map(|error| error.kind()), Some(std::io::ErrorKind::AlreadyExists));

        drop(first);
        let after_release = RuntimeLock::acquire_at(&path);
        assert!(after_release.is_ok(), "lock should be released when its owner drops");
        drop(after_release);
        let _ = fs::remove_file(path);
    }
}
