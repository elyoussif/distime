use diagnostics::{Error, Result};
use kernel::{
    registry::SystemsRegistry,
    scheduler::{ScheduleMsg, Spec},
};
use manifest::types::Routes;
use tokio::sync::mpsc;

pub mod autocomplete;
pub mod dispatch;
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
        for (job, route) in &state.routes.jobs {
            let Some(schedule) = &route.schedule else {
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
    old: &Routes,
    new: &Routes,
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
        let Some(schedule) = &route.schedule else {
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

/// Validate and register the one-shot instances a pipeline emitted.
/// This is the runtime boundary: template existence (load-time uniqueness
/// guarantees the name resolves), the timestamp, and the params are all
/// checked here, so the scheduler itself can stay dumb.
pub async fn register_instances(
    registry: &SystemsRegistry,
    scheduler: &mpsc::Sender<ScheduleMsg>,
    db: &database::Connection,
    requests: Vec<manifest::types::ScheduleRequest>,
) -> Result<()> {
    let mut prepared = Vec::with_capacity(requests.len());

    for request in requests {
        // Job names are globally unique (load-time), so the first hit is the owner.
        let mut owner: Option<(String, manifest::types::JobRoute)> = None;
        {
            let table = registry.read().await;
            for (system, handle) in table.iter() {
                let state = handle.state.read().await;
                if let Some(route) = state.routes.jobs.get(&request.job) {
                    owner = Some((system.clone(), route.clone()));
                    break;
                }
            }
        }
        let Some((system, route)) = owner else {
            return Err(Error::job(
                String::new(),
                request.job.clone(),
                format!("no job template named '{}'", request.job),
                "declare it in a system's jobs.json -- a job without \"cron\" is a template",
            ));
        };
        if route.schedule.is_some() {
            return Err(Error::job(
                system.clone(),
                request.job.clone(),
                format!("job '{}' is recurring", request.job),
                "only templates (jobs without \"cron\") accept scheduled instances",
            ));
        }
        let at = chrono::DateTime::parse_from_rfc3339(&request.at).map_err(|e| {
            Error::job(
                system.clone(),
                request.job.clone(),
                format!("'at' is not an RFC3339 timestamp: {e}"),
                "return a SurrealQL datetime, e.g. time::now() + 2h",
            )
        })?;
        let now = chrono::Utc::now();
        if at <= now {
            return Err(Error::job(
                system.clone(),
                request.job.clone(),
                format!("'at' ({}) is in the past", request.at),
                "a past instant can never fire -- use a future time",
            ));
        }
        let delay = (at.to_utc() - now)
            .to_std()
            .unwrap_or(std::time::Duration::ZERO);

        // Schema-checked now (fast feedback to whoever scheduled it), and
        // re-bound at fire time (the template may hot-reload in between).
        let params =
            manifest::params::bind_declared_params(&system, &route.params, &request.params)?;

        prepared.push((
            system,
            request.job.clone(),
            request.at.clone(),
            params,
            delay,
        ));
    }

    for (system, job, at, params, delay) in prepared {
        let id = crate::render::mint_token();
        let scoped = database::scoped(db, &system).await.map_err(|e| {
            Error::job(
                system.clone(),
                job.clone(),
                format!("failed to open database: {e}"),
                "check the database path",
            )
        })?;

        scoped
            .query(
                "CREATE type::record('scheduled', $id) \
                 SET job = $job, at = <datetime>$at, params = $params, created_at = time::now()",
            )
            .bind(("id", id.clone()))
            .bind(("job", job.clone()))
            .bind(("at", at.clone()))
            .bind(("params", params.clone()))
            .await
            .map_err(|e| {
                Error::job(
                    system.clone(),
                    job.clone(),
                    format!("failed to persist the schedule: {e}"),
                    "check the database logs",
                )
            })?
            .check()
            .map_err(|e| {
                Error::job(
                    system.clone(),
                    job.clone(),
                    format!("failed to persist the schedule: {e}"),
                    "check the database logs",
                )
            })?;

        scheduler
            .send(ScheduleMsg::Add {
                system,
                job: job.clone(),
                spec: Box::new(Spec::Once {
                    at: tokio::time::Instant::now() + delay,
                    params,
                    id: Some(id),
                }),
            })
            .await
            .map_err(|_| scheduler_gone())?;

        tracing::info!(job = %job, at = %at, "one-shot instance registered");
    }
    Ok(())
}

/// Re-arm every durable one-shot. Overdue instances fire immediately: the
/// promise was made, downtime does not cancel it.
pub async fn register_pending(
    db: &database::Connection,
    registry: &SystemsRegistry,
    scheduler: &mpsc::Sender<ScheduleMsg>,
) -> Result<()> {
    let table = registry.read().await;
    for (system, _) in table.iter() {
        let scoped = database::scoped(db, system)
            .await
            .map_err(|e| Error::internal(format!("failed to open database for '{system}': {e}")))?;
        scoped
            .query("DEFINE TABLE IF NOT EXISTS scheduled SCHEMALESS")
            .await
            .map_err(|e| Error::internal(format!("failed to prepare scheduled: {e}")))?
            .check()
            .map_err(|e| Error::internal(format!("failed to prepare scheduled: {e}")))?;

        let mut res = scoped
            .query("SELECT * FROM scheduled")
            .await
            .map_err(|e| Error::internal(format!("failed to read scheduled: {e}")))?;
        let rows: Vec<serde_json::Value> = res
            .take(0)
            .map_err(|e| Error::internal(format!("failed to read scheduled: {e}")))?;

        for row in rows {
            let Some(job) = row["job"].as_str() else {
                continue;
            };
            let Some(at) = row["at"].as_str() else {
                continue;
            };
            let Ok(at) = chrono::DateTime::parse_from_rfc3339(at) else {
                continue;
            };
            let id = row["id"]
                .as_str()
                .and_then(|s| s.split_once(':').map(|(_, t)| t.to_string()));
            let delay = (at.to_utc() - chrono::Utc::now())
                .to_std()
                .unwrap_or(std::time::Duration::ZERO);

            scheduler
                .send(ScheduleMsg::Add {
                    system: system.clone(),
                    job: job.to_string(),
                    spec: Box::new(Spec::Once {
                        at: tokio::time::Instant::now() + delay,
                        params: row["params"].clone(),
                        id,
                    }),
                })
                .await
                .map_err(|_| scheduler_gone())?;
            tracing::info!(system = %system, job, "re-armed persisted one-shot");
        }
    }
    Ok(())
}
