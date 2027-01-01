use diagnostics::{Error, Result};
use kernel::{
    registry::SystemsRegistry,
    scheduler::{ScheduleMsg, Spec},
};
use manifest::resolve::RouteTable;
use serde_json::json;
use tokio::sync::mpsc;

pub mod autocomplete;
pub mod context;
pub mod dispatch;
pub mod effects;
pub mod events;
pub mod invoke;
pub mod jobs;
pub mod load;
pub mod outbound;
pub mod reload;
pub mod render;
pub mod router;
pub mod system;
pub mod watch;

pub struct Services {
    pub database: database::Connection,
    pub client: std::sync::Arc<discord::http::DiscordClient>,
    pub scheduler: mpsc::Sender<ScheduleMsg>,
    pub guild_id: String,
}

#[derive(serde::Deserialize, Debug)]
pub struct Config {
    pub token: String,
    pub app_id: String,
    pub guild_id: String,
    #[serde(default)]
    pub message_content: bool,
    pub database_path: String,
    #[serde(default)]
    pub presence: Option<serde_json::Value>,
    #[serde(default)]
    pub status: String,
}

/// Boot-time registration of every recurring job in the registry.
pub async fn register_recurring(
    registry: &SystemsRegistry,
    scheduler: &mpsc::Sender<ScheduleMsg>,
) -> Result<()> {
    let table = registry.read().await;
    for (system, handle) in table.iter() {
        let state = handle.state.read().await;
        for (job, route) in &state.api_routes.jobs {
            let Some(schedule) = &route.cron else {
                continue; // one-shot template: nothing to arm
            };
            scheduler
                .send(ScheduleMsg::Add {
                    system: system.clone(),
                    job: job.clone(),
                    spec: Box::new(Spec::Recurring(schedule.clone())),
                })
                .await
                .map_err(|_| scheduler_gone())?;
        }
    }
    Ok(())
}

/// Hot-reload: drop the system's recurring entries and re-add them from
/// the new routes. Adds, removals, and cron changes in one sweep.
pub async fn resync_recurring(
    system: &str,
    old: &RouteTable,
    new: &RouteTable,
    scheduler: &mpsc::Sender<ScheduleMsg>,
) -> Result<()> {
    for job in old.jobs.keys().chain(new.jobs.keys()) {
        scheduler
            .send(ScheduleMsg::RemoveRecurring {
                system: system.to_string(),
                job: job.clone(),
            })
            .await
            .map_err(|_| scheduler_gone())?;
    }
    for (job, route) in &new.jobs {
        let Some(schedule) = &route.cron else {
            continue;
        };
        scheduler
            .send(ScheduleMsg::Add {
                system: system.to_string(),
                job: job.clone(),
                spec: Box::new(Spec::Recurring(schedule.clone())),
            })
            .await
            .map_err(|_| scheduler_gone())?;
    }
    Ok(())
}

fn scheduler_gone() -> Error {
    Error::job(
        String::new(),
        String::new(),
        "the scheduler task is gone",
        "this is a distime bug, not a manifest problem",
    )
}

/// Re-arm every durable one-shot. Overdue instances fire immediately: the
/// promise was made, downtime does not cancel it.
pub async fn register_pending(
    db: &database::Connection,
    registry: &SystemsRegistry,
    scheduler: &mpsc::Sender<ScheduleMsg>,
) -> Result<()> {
    let mut response = db
        .query(
            "SELECT *, record::id(id) AS id_key FROM distime_scheduled \
             WHERE (state IS NONE OR state = 'pending' OR \
                    (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \
               AND ((available_at IS NONE OR available_at <= time::now()) OR \
                    ((attempts ?? 0) >= 12 AND \
                     (state IS NONE OR state = 'pending' OR \
                      (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now())))) )",
        )
        .await
        .map_err(|error| Error::internal(format!("failed to read scheduled instances: {error}")))?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        Error::internal(format!("failed to decode scheduled instances: {error}"))
    })?;

    for row in rows {
        let Some(job) = row["job"].as_str() else {
            tracing::warn!("ignoring scheduled row without a job name");
            continue;
        };
        let Some(at_text) = row["at"].as_str() else {
            tracing::warn!(job = %job, "ignoring scheduled row without an RFC3339 at value");
            continue;
        };
        let Ok(at) = chrono::DateTime::parse_from_rfc3339(at_text) else {
            tracing::warn!(job = %job, at = %at_text, "ignoring scheduled row with an invalid at value");
            continue;
        };
        let Some(id) = row["id_key"].as_str().map(str::to_owned) else {
            tracing::warn!(job = %job, "ignoring scheduled row without a record id");
            continue;
        };

        let declared_system = row["system"].as_str().map(str::to_owned);
        let table = registry.read().await;
        let owner = if let Some(system) = declared_system {
            let Some(handle) = table.get(&system) else {
                tracing::warn!(system = %system, job = %job, "scheduled row refers to an unloaded system");
                continue;
            };
            let state = handle.state.read().await;
            if !state.api_routes.jobs.contains_key(job) {
                tracing::warn!(system = %system, job = %job, "scheduled row refers to an undeclared API job");
                continue;
            }
            system
        } else {
            // Rows created by older releases lacked a system field. Recover
            // only when the template name resolves unambiguously.
            let mut owners = Vec::new();
            for (system, handle) in table.iter() {
                let state = handle.state.read().await;
                if state.api_routes.jobs.contains_key(job) {
                    owners.push(system.clone());
                }
            }
            if owners.len() != 1 {
                tracing::warn!(
                    job = %job,
                    matches = owners.len(),
                    "legacy scheduled row has no unambiguous system owner; leaving it untouched"
                );
                continue;
            }
            owners.remove(0)
        };
        let route = {
            let handle = table.get(&owner).expect("owner was resolved from registry");
            let state = handle.state.read().await;
            state.api_routes.jobs.get(job).cloned()
        };
        drop(table);
        let Some(route) = route else {
            continue;
        };

        let route_values = row.get("params").cloned().unwrap_or_else(|| json!({}));
        database::apis::materialize_api_path(&route.api, &route_values).map_err(|error| {
            Error::job(
                owner.clone(),
                job.to_owned(),
                format!("stored job values do not match the API route: {error}"),
                "repair or reschedule the one-shot with values named by its typed API path",
            )
        })?;
        let available_at = row
            .get("available_at")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.to_utc())
            .unwrap_or_else(|| at.to_utc());
        let lease_until = row
            .get("lease_until")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.to_utc())
            .unwrap_or_else(|| at.to_utc());
        let exhausted = row
            .get("attempts")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            >= crate::jobs::MAX_JOB_ATTEMPTS;
        let due_at = if exhausted {
            at.to_utc().max(lease_until)
        } else {
            at.to_utc().max(available_at).max(lease_until)
        };
        let delay = (due_at - chrono::Utc::now())
            .to_std()
            .unwrap_or(std::time::Duration::ZERO);

        scheduler
            .send(ScheduleMsg::Add {
                system: owner.clone(),
                job: job.to_owned(),
                spec: Box::new(Spec::Once {
                    at: tokio::time::Instant::now() + delay,
                    params: route_values,
                    id: Some(id),
                }),
            })
            .await
            .map_err(|_| scheduler_gone())?;
    }
    Ok(())
}

/// Re-arm persisted observer events during startup and for the runtime lifetime.
pub fn spawn_event_reconciler(
    db: database::Connection,
    registry: SystemsRegistry,
    status: events::EventInboxStatus,
    stop: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = kernel::shutdown::wait(stop.clone()) => return,
                _ = interval.tick() => {
                    if let Err(error) = events::register_pending(&db, &registry).await {
                        tracing::warn!(%error, "could not reconcile durable observer events");
                    }
                    if let Err(error) = status.refresh(&db).await {
                        tracing::warn!(%error, "could not refresh observer inbox status");
                    }
                }
            }
        }
    })
}

/// Poll the durable scheduled table so API-created one-shots are armed without
/// requiring a Rust-side scheduling effect. IDs are deduplicated by the kernel
/// scheduler while queued/running and cleared only after the worker retires
/// the durable row.
pub fn spawn_pending_reconciler(
    db: database::Connection,
    registry: SystemsRegistry,
    scheduler: mpsc::Sender<ScheduleMsg>,
    stop: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = kernel::shutdown::wait(stop.clone()) => break,
                _ = interval.tick() => {
                    if let Err(error) = register_pending(&db, &registry, &scheduler).await {
                        tracing::warn!(error = %error, "could not reconcile durable one-shot jobs");
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod scheduled_reconciliation_tests {
    use super::register_pending;
    use kernel::{
        registry::{SystemHandle, SystemState, SystemsRegistry},
        scheduler::{ScheduleMsg, Spec},
    };
    use manifest::resolve::{JobRoute, RouteTable};
    use std::{collections::HashMap, sync::Arc};
    use tokio::sync::{RwLock, mpsc};

    #[tokio::test]
    async fn pending_one_shot_is_rearmed_when_its_system_returns() {
        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");
        database
            .query(
                "CREATE type::record('distime_scheduled', 'recover-one') \
                 SET system = 'app', job = 'reminder', at = time::now() - 1s, \
                     params = { user: '42' }, state = 'pending', available_at = time::now() - 1s",
            )
            .await
            .expect("pending scheduled row should be created")
            .check()
            .expect("pending scheduled row should persist");

        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        let (scheduler, mut scheduled) = mpsc::channel(8);

        // The first reconciliation sees the durable row but cannot resolve
        // its owner. It must leave the row untouched and queue no work.
        register_pending(&database, &registry, &scheduler)
            .await
            .expect("an unloaded owner should not break reconciliation");
        assert!(
            matches!(scheduled.try_recv(), Err(mpsc::error::TryRecvError::Empty)),
            "a job must not be queued before its owning system is loaded"
        );

        let state = Arc::new(SystemState {
            api_routes: RouteTable {
                jobs: HashMap::from([(
                    "reminder".to_owned(),
                    JobRoute {
                        system: "app".to_owned(),
                        name: "reminder".to_owned(),
                        api: "/job/:user<string>".to_owned(),
                        cron: None,
                        capabilities: Vec::new(),
                    },
                )]),
                ..RouteTable::default()
            },
            ..SystemState::default()
        });
        let (handle, _receivers) = SystemHandle::channel(state);
        registry.write().await.insert("app".to_owned(), handle);

        register_pending(&database, &registry, &scheduler)
            .await
            .expect("the pending job should be re-armed once its owner returns");

        match scheduled
            .try_recv()
            .expect("the scheduler should receive the recovered one-shot")
        {
            ScheduleMsg::Add { system, job, spec } => {
                assert_eq!(system, "app");
                assert_eq!(job, "reminder");
                assert!(matches!(
                    *spec,
                    Spec::Once {
                        id: Some(ref id),
                        params,
                        ..
                    } if id == "recover-one" && params["user"] == "42"
                ));
            }
            _ => panic!("expected a recovered one-shot Add message"),
        }
    }

    #[tokio::test]
    async fn future_one_shot_is_armed_before_its_due_time() {
        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");
        database
            .query(
                r#"CREATE type::record('distime_scheduled', 'future-one')
                 SET system = 'app', job = 'reminder', at = time::now() + 10m,
                     params = { user: '42' }, state = 'pending', available_at = time::now() - 1s"#,
            )
            .await
            .expect("future scheduled row should be created")
            .check()
            .expect("future scheduled row should persist");

        let state = Arc::new(SystemState {
            api_routes: RouteTable {
                jobs: HashMap::from([(
                    "reminder".to_owned(),
                    JobRoute {
                        system: "app".to_owned(),
                        name: "reminder".to_owned(),
                        api: "/job/:user<string>".to_owned(),
                        cron: None,
                        capabilities: Vec::new(),
                    },
                )]),
                ..RouteTable::default()
            },
            ..SystemState::default()
        });
        let (handle, _receivers) = SystemHandle::channel(state);
        let registry: SystemsRegistry =
            Arc::new(RwLock::new(HashMap::from([("app".to_owned(), handle)])));
        let (scheduler, mut scheduled) = mpsc::channel(8);

        register_pending(&database, &registry, &scheduler)
            .await
            .expect("reconciliation should arm a future one-shot");

        match scheduled
            .try_recv()
            .expect("future one-shot should be queued before its due time")
        {
            ScheduleMsg::Add { spec, .. } => match *spec {
                Spec::Once {
                    at,
                    id: Some(id),
                    params,
                    ..
                } => {
                    assert_eq!(id, "future-one");
                    assert_eq!(params["user"], "42");
                    assert!(
                        at > tokio::time::Instant::now() + std::time::Duration::from_secs(9 * 60),
                        "the scheduler should retain the future due time"
                    );
                }
                _ => panic!("expected a future durable one-shot"),
            },
            _ => panic!("expected a future one-shot Add message"),
        }
    }
}
