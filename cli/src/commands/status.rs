use diagnostics::{Error, Result};
use serde_json::{Value, json};

use crate::components::{runtime_status, ui};

const STALE_AFTER_SECONDS: u64 = 15;

fn absent_status() -> Value {
    json!({
        "schema": 2,
        "status": "not_running",
        "phase": "stopped",
        "active": false,
        "health": "unknown",
        "database": { "state": "unknown" },
        "gateway_ready": false,
        "gateway_events_dropped": 0,
        "worker_events_dropped": 0,
        "message": "No runtime control endpoint was found.",
    })
}

fn locked_status() -> Value {
    json!({
        "schema": 2,
        "status": "control_unavailable",
        "phase": "unknown",
        "active": null,
        "health": "unknown",
        "database": { "state": "unknown" },
        "gateway_ready": false,
        "gateway_events_dropped": 0,
        "worker_events_dropped": 0,
        "message": "The project lock is held, but the management endpoint is unavailable. The runtime may be starting or stopping, or an offline Distime command may be using the project.",
    })
}

fn endpoint_unavailable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
    )
}

fn enrich(mut marker: Value) -> Value {
    let gateway = marker
        .get("gateway")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let gateway_ready = gateway == "ready";
    let database_state = marker["database"]["state"].as_str().unwrap_or("unknown");
    let database_ready = database_state == "ready";
    let gateway_dropped = marker
        .get("gateway_events_dropped")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let queues = marker
        .get("queues")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let worker_dropped = queues
        .values()
        .filter_map(Value::as_object)
        .flat_map(|lanes| lanes.values())
        .filter_map(Value::as_object)
        .filter_map(|counters| counters.get("dropped").and_then(Value::as_u64))
        .fold(0u64, u64::saturating_add);
    let worker_restarts = queues
        .values()
        .filter_map(Value::as_object)
        .flat_map(|lanes| lanes.values())
        .filter_map(Value::as_object)
        .filter_map(|counters| counters.get("worker_restarts").and_then(Value::as_u64))
        .fold(0u64, u64::saturating_add);
    let observer_inbox = marker.get("observer_inbox").unwrap_or(&Value::Null);
    let observer_pending = observer_inbox["pending"].as_u64().unwrap_or_default();
    let observer_running = observer_inbox["running"].as_u64().unwrap_or_default();
    let observer_retrying = observer_inbox["retrying"].as_u64().unwrap_or_default();
    let observer_dead = observer_inbox["dead"].as_u64().unwrap_or_default();
    let scheduler = marker.get("scheduler").unwrap_or(&Value::Null);
    let scheduler_running = scheduler
        .get("running")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let scheduler_heartbeat_age_seconds = scheduler
        .get("heartbeat_age_seconds")
        .and_then(Value::as_u64);
    let scheduler_stale = scheduler_running
        && scheduler_heartbeat_age_seconds.map_or(true, |age| age > STALE_AFTER_SECONDS);
    let snapshot_age_seconds = marker["updated_at"]
        .as_str()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|updated| {
            chrono::Utc::now()
                .signed_duration_since(updated.with_timezone(&chrono::Utc))
                .num_seconds()
                .max(0) as u64
        });
    let snapshot_stale = snapshot_age_seconds.map_or(true, |age| age > STALE_AFTER_SECONDS);

    let health = if snapshot_stale
        || !gateway_ready
        || !database_ready
        || gateway_dropped > 0
        || worker_dropped > 0
        || observer_dead > 0
        || !scheduler_running
        || scheduler_stale
    {
        "degraded"
    } else {
        "healthy"
    };

    let phase = marker
        .get("phase")
        .cloned()
        .unwrap_or(Value::String("unknown".into()));
    if let Some(object) = marker.as_object_mut() {
        object.insert("status".into(), Value::String("running".into()));
        object.insert("active".into(), Value::Bool(true));
        object.insert("health".into(), Value::String(health.into()));
        object.insert("gateway_ready".into(), Value::Bool(gateway_ready));
        object.insert("database_ready".into(), Value::Bool(database_ready));
        object.insert("worker_events_dropped".into(), Value::from(worker_dropped));
        object.insert("worker_restarts".into(), Value::from(worker_restarts));
        object.insert(
            "observer_events_pending".into(),
            Value::from(observer_pending),
        );
        object.insert(
            "observer_events_running".into(),
            Value::from(observer_running),
        );
        object.insert(
            "observer_events_retrying".into(),
            Value::from(observer_retrying),
        );
        object.insert("observer_events_dead".into(), Value::from(observer_dead));
        object.insert(
            "snapshot_age_seconds".into(),
            snapshot_age_seconds.map(Value::from).unwrap_or(Value::Null),
        );
        object.insert("snapshot_stale".into(), Value::Bool(snapshot_stale));
        object.insert("scheduler_stale".into(), Value::Bool(scheduler_stale));
        object.insert(
            "scheduler_heartbeat_age_seconds".into(),
            scheduler_heartbeat_age_seconds
                .map(Value::from)
                .unwrap_or(Value::Null),
        );
        object.insert("phase".into(), phase);
    }
    marker
}

const STATUS_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) async fn read_snapshot() -> Result<Value> {
    let snapshot = match runtime_status::request_status().await {
        Ok(snapshot) => enrich(snapshot),
        Err(error) if endpoint_unavailable(&error) => {
            match runtime_status::project_lock_is_held() {
                Ok(true) => locked_status(),
                Ok(false) => absent_status(),
                Err(lock_error) => {
                    return Err(Error::project(
                        format!(
                            "could not query the runtime control endpoint ({error}) or inspect the project lock ({lock_error})"
                        ),
                        "check that .distime is accessible, then restart Distime if its control endpoint is stale",
                    ));
                }
            }
        }
        Err(error) => {
            return Err(Error::project(
                format!("could not query the runtime control endpoint: {error}"),
                "check that .distime/control.sock is accessible, then restart Distime if the endpoint is stale",
            ));
        }
    };
    Ok(snapshot)
}

fn render(snapshot: Value, json_output: bool, watch_output: bool) -> Result<()> {
    if json_output {
        let serialized = if watch_output {
            serde_json::to_string(&snapshot)
        } else {
            serde_json::to_string_pretty(&snapshot)
        }
        .unwrap_or_default();
        println!("{serialized}");
        return Ok(());
    }

    if snapshot["status"] == "control_unavailable" {
        ui::rule("runtime status");
        ui::warn("project is locked but the runtime control endpoint is unavailable");
        ui::note(
            snapshot["message"]
                .as_str()
                .unwrap_or("The project is currently locked by another Distime process."),
        );
        return Ok(());
    }

    let active = snapshot["active"].as_bool().unwrap_or(false);
    let health = snapshot["health"].as_str().unwrap_or("unknown");
    let pid = snapshot["pid"].as_u64().unwrap_or_default();
    let gateway = snapshot["gateway"].as_str().unwrap_or("unknown");
    let database = snapshot["database"]["state"].as_str().unwrap_or("unknown");
    if !active {
        ui::rule("runtime status");
        ui::warn("no active runtime control endpoint found");
        ui::note("Start the bot with distime run.");
        return Ok(());
    }

    ui::rule("runtime status");
    if health == "healthy" {
        ui::ok(&format!("runtime is healthy · Gateway ready · PID {pid}"));
    } else if snapshot["snapshot_stale"] == true {
        ui::warn(&format!(
            "runtime is active but its management snapshot is stale · PID {pid}"
        ));
    } else {
        ui::warn(&format!(
            "runtime is active but degraded · Gateway {gateway} · PID {pid}"
        ));
    }

    let snapshot_age = snapshot["snapshot_age_seconds"]
        .as_u64()
        .map(|age| format!("{age}s ago"))
        .unwrap_or_else(|| "unknown".into());
    let application = snapshot["application"].as_str().unwrap_or("none");
    ui::fields(&[
        ("phase", snapshot["phase"].as_str().unwrap_or("unknown")),
        ("health", health),
        ("gateway", gateway),
        ("database", database),
        ("snapshot age", &snapshot_age),
        ("application", application),
        (
            "gateway events dropped",
            &snapshot["gateway_events_dropped"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
        (
            "worker events dropped",
            &snapshot["worker_events_dropped"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
        (
            "worker restarts",
            &snapshot["worker_restarts"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
    ]);

    let inbox = &snapshot["observer_inbox"];
    let dead_letters = inbox["dead"].as_u64().unwrap_or_default();
    ui::section("observer event inbox");
    if dead_letters > 0 {
        ui::warn(&format!(
            "{dead_letters} observer event delivery/deliveries are dead-lettered; inspect the durable inbox"
        ));
    }
    ui::fields(&[
        (
            "pending",
            &inbox["pending"].as_u64().unwrap_or_default().to_string(),
        ),
        (
            "running",
            &inbox["running"].as_u64().unwrap_or_default().to_string(),
        ),
        (
            "retrying",
            &inbox["retrying"].as_u64().unwrap_or_default().to_string(),
        ),
        ("dead letters", &dead_letters.to_string()),
    ]);

    let scheduler = &snapshot["scheduler"];
    let scheduler_heartbeat = snapshot["scheduler_heartbeat_age_seconds"]
        .as_u64()
        .map(|age| format!("{age}s ago"))
        .unwrap_or_else(|| "unknown".into());
    ui::section("scheduler");
    if snapshot["scheduler_stale"] == true {
        ui::warn("scheduler heartbeat is stale; scheduled work may not be progressing");
    }
    ui::fields(&[
        (
            "state",
            if scheduler["running"].as_bool() == Some(true) {
                "running"
            } else {
                "stopped"
            },
        ),
        ("heartbeat", &scheduler_heartbeat),
        (
            "scheduled",
            &scheduler["scheduled"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
        (
            "recurring",
            &scheduler["recurring"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
        (
            "one-shot",
            &scheduler["one_shot"]
                .as_u64()
                .unwrap_or_default()
                .to_string(),
        ),
        (
            "next due in",
            &scheduler["next_due_in_seconds"]
                .as_u64()
                .map(|v| format!("{v}s"))
                .unwrap_or_else(|| "—".into()),
        ),
    ]);

    if application != "none" {
        ui::section("loaded application");
        ui::note(application);
    }
    if let Some(queues) = snapshot["queues"].as_object() {
        let mut rows = vec![vec![
            "Application".to_string(),
            "Lane".to_string(),
            "Queued".to_string(),
            "Capacity".to_string(),
            "Worker slots".to_string(),
            "Restarts".to_string(),
            "Dropped".to_string(),
        ]];
        for (application, lanes) in queues {
            let Some(lanes) = lanes.as_object() else {
                continue;
            };
            for (lane, counters) in lanes {
                rows.push(vec![
                    application.clone(),
                    lane.clone(),
                    counters["queued"].as_u64().unwrap_or_default().to_string(),
                    counters["capacity"]
                        .as_u64()
                        .unwrap_or_default()
                        .to_string(),
                    counters["worker_slots"]
                        .as_u64()
                        .unwrap_or_default()
                        .to_string(),
                    counters["worker_restarts"]
                        .as_u64()
                        .unwrap_or_default()
                        .to_string(),
                    counters["dropped"].as_u64().unwrap_or_default().to_string(),
                ]);
            }
        }
        if rows.len() > 1 {
            ui::section("worker queues");
            ui::table(&rows);
        }
    }
    Ok(())
}

pub async fn run(json_output: bool, watch: bool) -> Result<()> {
    use std::io::IsTerminal;

    if !watch {
        return render(read_snapshot().await?, json_output, false);
    }

    let clear_screen = !json_output && std::io::stdout().is_terminal();
    let mut interval = tokio::time::interval(STATUS_WATCH_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => return Ok(()),
            _ = interval.tick() => {
                let snapshot = tokio::select! {
                    _ = &mut shutdown => return Ok(()),
                    result = read_snapshot() => result?,
                };
                if clear_screen {
                    use std::io::Write;
                    print!("\x1b[2J\x1b[H");
                    let _ = std::io::stdout().flush();
                }
                render(snapshot, json_output, true)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{absent_status, enrich};

    #[test]
    fn absent_runtime_is_reported_as_stopped_without_claiming_database_state() {
        let value = absent_status();
        assert_eq!(value["status"], "not_running");
        assert_eq!(value["active"], false);
    }

    #[test]
    fn stale_management_snapshot_is_degraded_even_if_runtime_services_look_healthy() {
        let updated_at = (chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339();
        let value = enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "updated_at": updated_at,
            "gateway": "ready",
            "gateway_events_dropped": 0,
            "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
            "application": "app",
            "queues": {}
        }));
        assert_eq!(value["snapshot_stale"], true);
        assert_eq!(value["health"], "degraded");
        assert_eq!(value["snapshot_age_seconds"], 60);
    }

    #[test]
    fn fresh_management_snapshot_can_be_healthy() {
        let value = enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "updated_at": chrono::Utc::now().to_rfc3339(),
            "gateway": "ready",
            "gateway_events_dropped": 0,
            "database": { "state": "ready", "probe_latency_ms": 1 },
            "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
            "application": "app",
            "queues": {}
        }));
        assert_eq!(value["snapshot_stale"], false);
        assert_eq!(value["database_ready"], true);
        assert_eq!(value["health"], "healthy");
    }

    #[test]
    fn missing_or_unavailable_database_probe_never_reports_healthy() {
        for database in [
            serde_json::json!({ "state": "unavailable" }),
            serde_json::json!({ "state": "unknown" }),
            serde_json::Value::Null,
        ] {
            let value = enrich(serde_json::json!({
                "phase": "running",
                "pid": 1,
                "updated_at": chrono::Utc::now().to_rfc3339(),
                "gateway": "ready",
                "gateway_events_dropped": 0,
                "database": database,
                "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
                "application": "app",
                "queues": {}
            }));
            assert_eq!(value["database_ready"], false);
            assert_eq!(value["health"], "degraded");
        }
    }

    #[test]
    fn stale_scheduler_heartbeat_degrades_a_fresh_process_snapshot() {
        let value = enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "updated_at": chrono::Utc::now().to_rfc3339(),
            "gateway": "ready",
            "gateway_events_dropped": 0,
            "scheduler": { "running": true, "heartbeat_age_seconds": 30 },
            "application": "app",
            "queues": {}
        }));
        assert_eq!(value["snapshot_stale"], false);
        assert_eq!(value["scheduler_stale"], true);
        assert_eq!(value["scheduler_heartbeat_age_seconds"], 30);
        assert_eq!(value["health"], "degraded");
    }

    #[test]
    fn observer_dead_letters_degrade_runtime_health() {
        let value = enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "updated_at": chrono::Utc::now().to_rfc3339(),
            "gateway": "ready",
            "gateway_events_dropped": 0,
            "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
            "application": "app",
            "queues": {},
            "observer_inbox": {
                "pending": 3,
                "running": 1,
                "retrying": 2,
                "dead": 1
            }
        }));
        assert_eq!(value["health"], "degraded");
        assert_eq!(value["observer_events_pending"], 3);
        assert_eq!(value["observer_events_running"], 1);
        assert_eq!(value["observer_events_retrying"], 2);
        assert_eq!(value["observer_events_dead"], 1);
    }

    #[test]
    fn live_snapshot_reports_degraded_gateway_or_scheduler() {
        let value = enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "gateway": "reconnecting",
            "gateway_events_dropped": 0,
            "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
            "application": "app",
            "queues": {}
        }));
        assert_eq!(value["active"], true);
        assert_eq!(value["health"], "degraded");
    }
}

#[cfg(test)]
mod worker_restart_status_tests {
    #[test]
    fn status_snapshot_aggregates_worker_restarts() {
        let value = super::enrich(serde_json::json!({
            "phase": "running",
            "pid": 1,
            "updated_at": chrono::Utc::now().to_rfc3339(),
            "gateway": "ready",
            "gateway_events_dropped": 0,
            "scheduler": { "running": true, "heartbeat_age_seconds": 0 },
            "application": "app",
            "queues": {
                "app": {
                    "event": { "worker_restarts": 2, "dropped": 0 },
                    "job": { "worker_restarts": 1, "dropped": 0 }
                }
            }
        }));
        assert_eq!(value["worker_restarts"], 3);
    }
}
