use std::{fs, path::Path};

use diagnostics::{Error, Result};
use serde_json::Value;

use crate::components::ui;

const FRESH_FOR_SECONDS: i64 = 15;

fn read_marker() -> Result<Option<Value>> {
    let path = Path::new(".distime/runtime.json");
    let src = match fs::read_to_string(path) {
        Ok(src) => src,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Error::project(
                format!("could not read runtime status: {error}"),
                "check that `.distime/` is readable",
            ));
        }
    };
    let value: Value = serde_json::from_str(&src).map_err(|error| {
        Error::project(
            format!("runtime status marker is invalid: {error}"),
            "the marker is rewritten while Distime runs; remove `.distime/runtime.json` only after confirming no Distime process is using this project",
        )
    })?;
    if !value.is_object() {
        return Err(Error::project(
            "runtime status marker has an invalid shape",
            "remove `.distime/runtime.json` only after confirming no Distime process is using this project",
        ));
    }
    if value.get("schema").and_then(Value::as_u64).is_some_and(|schema| schema > 1) {
        return Err(Error::project(
            "runtime status marker was written by a newer Distime version",
            "upgrade the `distime` executable used to inspect this project",
        ));
    }
    Ok(Some(value))
}

fn classify_heartbeat(age: Option<i64>) -> (&'static str, bool) {
    match age {
        Some(seconds) if (0..=FRESH_FOR_SECONDS).contains(&seconds) => ("running", true),
        Some(seconds) if seconds < 0 => ("clock_skew", false),
        Some(_) => ("stale", false),
        None => ("unknown", false),
    }
}

fn classify_health(
    active: bool,
    gateway_ready: bool,
    gateway_dropped: u64,
    worker_dropped: u64,
    scheduler_state: &str,
) -> &'static str {
    if !active {
        "unknown"
    } else if !gateway_ready
        || gateway_dropped > 0
        || worker_dropped > 0
        || scheduler_state != "running"
    {
        "degraded"
    } else {
        "healthy"
    }
}

fn seconds_since(value: &Value, key: &str) -> Result<Option<i64>> {
    let Some(timestamp) = value.get(key).and_then(Value::as_str) else {
        return Ok(None);
    };
    let parsed = chrono::DateTime::parse_from_rfc3339(timestamp).map_err(|error| {
        Error::project(
            format!("runtime status marker has an invalid `{key}` timestamp: {error}"),
            "remove `.distime/runtime.json` only after confirming no Distime process is using this project",
        )
    })?;
    Ok(Some(
        chrono::Utc::now()
            .signed_duration_since(parsed.with_timezone(&chrono::Utc))
            .num_seconds(),
    ))
}

pub fn run(json: bool) -> Result<()> {
    let Some(marker) = read_marker()? else {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "schema": 1,
                    "status": "not_running",
                    "phase": "stopped",
                    "active": false,
                    "health": "unknown",
                    "gateway_ready": false,
                    "gateway_events_dropped": 0,
                    "worker_events_dropped": 0,
                    "message": "No runtime heartbeat was found.",
                }))
                .unwrap_or_default()
            );
        } else {
            ui::rule("runtime status");
            ui::warn("no active runtime heartbeat found");
            ui::note("Start the bot with `distime run`. A boot marker is written before the database is opened.");
        }
        return Ok(());
    };

    let age = seconds_since(&marker, "updated_at")?;
    let (status, active) = classify_heartbeat(age);
    let uptime = seconds_since(&marker, "started_at")?.filter(|seconds| *seconds >= 0);
    let systems = marker
        .get("systems")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let system_names: Vec<String> = systems
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let queues = marker
        .get("queues")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let scheduler = marker.get("scheduler").unwrap_or(&Value::Null);
    let scheduler_age_at_snapshot = scheduler
        .get("heartbeat_age_seconds")
        .and_then(Value::as_u64);
    let scheduler_age = scheduler_age_at_snapshot.and_then(|scheduler_age| {
        age.filter(|marker_age| *marker_age >= 0)
            .map(|marker_age| scheduler_age.saturating_add(marker_age as u64))
    });
    let scheduler_running = scheduler
        .get("running")
        .and_then(Value::as_bool);
    let scheduler_state = if scheduler_running == Some(false) {
        "stopped"
    } else if scheduler_running.is_none() {
        "unknown"
    } else if age.is_some_and(|seconds| seconds < 0) {
        "unknown (clock skew)"
    } else if scheduler_age.is_some_and(|seconds| seconds <= FRESH_FOR_SECONDS as u64) {
        "running"
    } else {
        "stale"
    };
    let gateway_state = marker
        .get("gateway")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let gateway_ready = gateway_state == "ready";
    let gateway_dropped = marker
        .get("gateway_events_dropped")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let worker_dropped = queues
        .values()
        .filter_map(Value::as_object)
        .flat_map(|lanes| lanes.values())
        .filter_map(Value::as_object)
        .filter_map(|counters| counters.get("dropped").and_then(Value::as_u64))
        .fold(0u64, u64::saturating_add);
    let health = classify_health(
        active,
        gateway_ready,
        gateway_dropped,
        worker_dropped,
        scheduler_state,
    );

    if json {
        let mut output = marker.clone();
        if let Some(object) = output.as_object_mut() {
            object.insert("status".into(), Value::String(status.into()));
            object.insert("active".into(), Value::Bool(active));
            object.insert("health".into(), Value::String(health.into()));
            object.insert("phase".into(), marker.get("phase").cloned().unwrap_or(Value::String("unknown".into())));
            object.insert("gateway_ready".into(), Value::Bool(gateway_ready));
            object.insert("worker_events_dropped".into(), Value::from(worker_dropped));
            object.insert("heartbeat_age_seconds".into(), age.map(Value::from).unwrap_or(Value::Null));
            object.insert("uptime_seconds".into(), uptime.map(Value::from).unwrap_or(Value::Null));
            if let Some(scheduler_object) = object.get_mut("scheduler").and_then(Value::as_object_mut) {
                scheduler_object.insert(
                    "observed_heartbeat_age_seconds".into(),
                    scheduler_age.map(Value::from).unwrap_or(Value::Null),
                );
            }
        }
        println!("{}", serde_json::to_string_pretty(&output).unwrap_or_default());
        return Ok(());
    }

    ui::rule("runtime status");
    if active && health == "healthy" {
        ui::ok(&format!(
            "runtime is healthy · Gateway ready · PID {}",
            marker.get("pid").and_then(Value::as_u64).unwrap_or_default()
        ));
    } else if active {
        ui::warn(&format!(
            "runtime is active but degraded · Gateway {gateway_state} · PID {}",
            marker.get("pid").and_then(Value::as_u64).unwrap_or_default()
        ));
    } else if age.is_some_and(|seconds| seconds < 0) {
        ui::warn("runtime heartbeat timestamp is in the future");
        ui::note("Check the system clock before trusting heartbeat freshness.");
    } else {
        ui::warn(&format!(
            "runtime heartbeat is stale · last update {}",
            age.map(|seconds| format!("{seconds}s ago"))
                .unwrap_or_else(|| "unknown".into())
        ));
        ui::note("The process may have exited unexpectedly. A stale marker is not proof that the process is still alive.");
    }
    ui::fields(&[
        ("phase", marker.get("phase").and_then(Value::as_str).unwrap_or("unknown")),
        ("health", health),
        ("gateway", gateway_state),
        ("uptime", &uptime.map(|seconds| format!("{seconds}s")).unwrap_or_else(|| "unknown".into())),
        ("systems", &system_names.len().to_string()),
        ("gateway events dropped", &gateway_dropped.to_string()),
        ("worker events dropped", &worker_dropped.to_string()),
    ]);

    ui::section("scheduler");
    let next_due = scheduler
        .get("next_due_in_seconds")
        .and_then(Value::as_u64)
        .map(|seconds| format!("{seconds}s"))
        .unwrap_or_else(|| "—".into());
    ui::fields(&[
        ("state", scheduler_state),
        (
            "scheduled",
            &scheduler.get("scheduled").and_then(Value::as_u64).unwrap_or_default().to_string(),
        ),
        (
            "recurring",
            &scheduler.get("recurring").and_then(Value::as_u64).unwrap_or_default().to_string(),
        ),
        (
            "one-shot",
            &scheduler.get("one_shot").and_then(Value::as_u64).unwrap_or_default().to_string(),
        ),
        ("next due in", &next_due),
    ]);

    if system_names.is_empty() {
        ui::note("No systems were recorded in the runtime snapshot.");
    } else {
        ui::section("loaded systems");
        ui::note(&system_names.join(" · "));
    }

    if !queues.is_empty() {
        ui::section("worker queues");
        let mut rows = vec![vec![
            "System".to_string(),
            "Lane".to_string(),
            "Queued".to_string(),
            "Capacity".to_string(),
            "Worker slots".to_string(),
            "Dropped".to_string(),
        ]];
        for (system, lanes) in queues {
            let Some(lanes) = lanes.as_object() else {
                continue;
            };
            for (lane, counters) in lanes {
                rows.push(vec![
                    system.clone(),
                    lane.clone(),
                    counters.get("queued").and_then(Value::as_u64).unwrap_or_default().to_string(),
                    counters.get("capacity").and_then(Value::as_u64).unwrap_or_default().to_string(),
                    counters.get("worker_slots").and_then(Value::as_u64).unwrap_or_default().to_string(),
                    counters.get("dropped").and_then(Value::as_u64).unwrap_or_default().to_string(),
                ]);
            }
        }
        ui::table(&rows);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{FRESH_FOR_SECONDS, classify_health, classify_heartbeat};

    #[test]
    fn heartbeat_freshness_boundaries_are_explicit() {
        assert_eq!(classify_heartbeat(None), ("unknown", false));
        assert_eq!(classify_heartbeat(Some(-1)), ("clock_skew", false));
        assert_eq!(classify_heartbeat(Some(0)), ("running", true));
        assert_eq!(
            classify_heartbeat(Some(FRESH_FOR_SECONDS)),
            ("running", true)
        );
        assert_eq!(
            classify_heartbeat(Some(FRESH_FOR_SECONDS + 1)),
            ("stale", false)
        );
    }

    #[test]
    fn runtime_health_requires_a_ready_gateway_and_fresh_scheduler() {
        assert_eq!(classify_health(false, true, 0, 0, "running"), "unknown");
        assert_eq!(classify_health(true, true, 0, 0, "running"), "healthy");
        assert_eq!(classify_health(true, false, 0, 0, "running"), "degraded");
        assert_eq!(classify_health(true, true, 1, 0, "running"), "degraded");
        assert_eq!(classify_health(true, true, 0, 1, "running"), "degraded");
        assert_eq!(classify_health(true, true, 0, 0, "unknown"), "degraded");
        assert_eq!(classify_health(true, true, 0, 0, "stale"), "degraded");
    }
}
