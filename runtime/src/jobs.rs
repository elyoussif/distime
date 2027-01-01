use serde_json::json;

use kernel::registry::Lane;

use crate::{invoke, outbound::dispatch_api_outcome};

const MAX_JOB_ATTEMPTS: u64 = 12;
const MAX_JOB_ERROR_CHARS: usize = 2048;

fn retry_delay(attempt: u64) -> u64 {
    let exponent = attempt.saturating_sub(1).min(10) as u32;
    5_u64.saturating_mul(1_u64 << exponent).min(3_600)
}

/// A queued one-shot is only a hint to inspect durable state. Reconciliation can
/// race completion and deliver an old Add after CompleteOnce has been handled.
/// Check the row again at the worker boundary so that stale messages cannot
/// replay terminal work or bypass a persisted retry deadline.
async fn scheduled_instance_is_due(
    system: &crate::system::System,
    job: &str,
    id: &str,
) -> diagnostics::Result<bool> {
    let mut response = system
        .services
        .database
        .query(
            "SELECT state, available_at FROM distime_scheduled \
             WHERE id = type::record('distime_scheduled', $id) LIMIT 1",
        )
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not inspect scheduled instance '{id}' before execution: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not inspect scheduled instance '{id}' before execution: {error}"
            ))
        })?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        diagnostics::Error::internal(format!(
            "could not decode scheduled instance '{id}' before execution: {error}"
        ))
    })?;
    let Some(row) = rows.first() else {
        return Err(diagnostics::Error::job(
            system.name.clone(),
            job.to_owned(),
            format!("scheduled instance '{id}' no longer exists"),
            "restore or reschedule the durable one-shot instead of executing an orphaned queue message",
        ));
    };

    let state = row.get("state").and_then(serde_json::Value::as_str);
    if !matches!(state, None | Some("pending")) {
        return Ok(false);
    }

    if let Some(available_at) = row
        .get("available_at")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        && available_at.to_utc() > chrono::Utc::now()
    {
        // A reconciliation Add may have been produced before a failure
        // persisted its retry deadline. Do not let that stale message skip it.
        return Ok(false);
    }

    Ok(true)
}

pub(crate) async fn record_job_failure(
    system: &crate::system::System,
    job: &str,
    id: &str,
    error: &diagnostics::Error,
) -> Result<(), String> {
    let mut response = system
        .services
        .database
        .query("SELECT state, attempts, available_at FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id) LIMIT 1")
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| format!("could not read scheduled attempt count: {error}"))?;
    let rows: Vec<serde_json::Value> = response
        .take(0)
        .map_err(|error| format!("could not decode scheduled attempt count: {error}"))?;
    let Some(row) = rows.first() else {
        return Err(format!("scheduled instance '{id}' no longer exists"));
    };
    let state = row.get("state").and_then(serde_json::Value::as_str);
    if matches!(state, Some("done" | "dead")) {
        // A commit may have succeeded even if its acknowledgement was lost.
        // Never turn a terminal record back into a retry.
        return Ok(());
    }
    if let Some(available_at) = row
        .get("available_at")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        && available_at.to_utc() > chrono::Utc::now()
    {
        // Another failure handler already persisted this retry deadline.
        // Avoid counting the same timed-out work twice.
        return Ok(());
    }
    let previous = row
        .get("attempts")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let attempt = previous.saturating_add(1);
    let dead = attempt >= MAX_JOB_ATTEMPTS;
    let state = if dead { "dead" } else { "pending" };
    let available_at = (chrono::Utc::now()
        + chrono::Duration::seconds(retry_delay(attempt) as i64))
    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let message: String = error
        .to_string()
        .chars()
        .take(MAX_JOB_ERROR_CHARS)
        .collect();

    let mut response = system
        .services
        .database
        .query(
            "UPDATE type::record('distime_scheduled', $id) \
             SET attempts = $attempts, state = $state, \
                 available_at = type::datetime($available_at), last_error = $last_error \
             WHERE (state IS NONE OR state = 'pending') \
               AND (available_at IS NONE OR available_at <= time::now()) RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("attempts", attempt))
        .bind(("state", state))
        .bind(("available_at", available_at))
        .bind(("last_error", message.clone()))
        .await
        .map_err(|error| format!("could not persist scheduled retry: {error}"))?
        .check()
        .map_err(|error| format!("could not persist scheduled retry: {error}"))?;
    let updated: Vec<serde_json::Value> = response
        .take(0)
        .map_err(|error| format!("could not decode scheduled retry update: {error}"))?;
    if updated.is_empty() {
        // Another completion or failure handler may have won between the
        // initial read and this conditional update. Preserve that decision.
        let mut current = system
            .services
            .database
            .query("SELECT state, available_at FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id) LIMIT 1")
            .bind(("id", id.to_owned()))
            .await
            .map_err(|error| format!("could not recheck scheduled instance '{id}': {error}"))?;
        let rows: Vec<serde_json::Value> = current
            .take(0)
            .map_err(|error| format!("could not decode scheduled instance '{id}': {error}"))?;
        let Some(current) = rows.first() else {
            return Err(format!("scheduled instance '{id}' no longer exists"));
        };
        let current_state = current.get("state").and_then(serde_json::Value::as_str);
        if matches!(current_state, Some("done" | "dead")) {
            return Ok(());
        }
        if let Some(available_at) = current
            .get("available_at")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            && available_at.to_utc() > chrono::Utc::now()
        {
            return Ok(());
        }
        return Err(format!(
            "scheduled instance '{id}' changed before retry metadata could be persisted"
        ));
    }

    if dead {
        tracing::error!(
            system = %system.name,
            job,
            effect_id = %id,
            attempts = attempt,
            error = %message,
            "scheduled job moved to dead state"
        );
    } else {
        tracing::warn!(
            system = %system.name,
            job,
            effect_id = %id,
            attempts = attempt,
            retry_after_secs = retry_delay(attempt),
            error = %message,
            "scheduled job will be retried"
        );
    }
    Ok(())
}

/// Persist retry metadata for a failed durable one-shot, then release its
/// process-local scheduler key regardless of whether the database write worked.
/// Once the handler has ended, durable reconciliation is responsible for
/// re-arming pending work when the database becomes available again.
pub(crate) async fn finish_failed_job(
    system: &crate::system::System,
    job: &str,
    id: &str,
    error: &diagnostics::Error,
) -> Result<(), String> {
    let persisted = record_job_failure(system, job, id, error).await;
    let released = system
        .services
        .scheduler
        .send(kernel::scheduler::ScheduleMsg::CompleteOnce { id: id.to_owned() })
        .await
        .map_err(|_| format!("scheduler is unavailable while releasing durable job '{id}'"));

    match (persisted, released) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Err(persist), Err(release)) => Err(format!("{persist}; {release}")),
    }
}

/// The worker side of Work::Job. A durable one-shot is completed atomically
/// with the API transaction in invoke::run_job. Failed invocations persist a
/// retry deadline when possible, then always release the process-local key so
/// durable reconciliation can recover the row without requiring a restart.
pub async fn handle_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    let result = run_job(system, job_name, raw_params, instance).await;
    if let Some(id) = instance {
        if let Err(job_error) = &result {
            if let Err(error) = finish_failed_job(system, job_name, id, job_error).await {
                tracing::error!(
                    system = %system.name,
                    job = %job_name,
                    instance = %id,
                    error = %error,
                    "durable job failed and recovery metadata could not be fully recorded; scheduler release was attempted"
                );
            }
        } else {
            let _ = system
                .services
                .scheduler
                .send(kernel::scheduler::ScheduleMsg::CompleteOnce { id: id.to_owned() })
                .await;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_JOB_ATTEMPTS, MAX_JOB_ERROR_CHARS, finish_failed_job, handle_job, record_job_failure,
        retry_delay,
    };
    use crate::{Services, system::System};
    use kernel::{
        registry::{SystemHandle, SystemState, SystemsRegistry},
        scheduler::ScheduleMsg,
    };
    use manifest::resolve::{JobRoute, RouteTable};
    use serde_json::Value;
    use std::{collections::HashMap, sync::Arc};
    use tokio::sync::{Mutex, RwLock, mpsc};

    async fn test_system() -> (System, mpsc::Receiver<ScheduleMsg>) {
        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");
        database
            .query(
                r#"
                DEFINE TABLE job_handler_runs SCHEMALESS;
                DEFINE API "/run"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        CREATE job_handler_runs SET marker = "ran";
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("job API should be defined")
            .check()
            .expect("job API definition should succeed");

        let (scheduler, scheduled) = mpsc::channel(16);
        let services = Arc::new(Services {
            database: database.clone(),
            client: Arc::new(
                discord::http::DiscordClient::with_base(
                    "test-token".into(),
                    "http://127.0.0.1:1".into(),
                )
                .expect("test Discord client should be constructed"),
            ),
            scheduler,
            guild_id: "12345678901234567".into(),
        });
        let state = Arc::new(SystemState {
            api_routes: RouteTable {
                jobs: HashMap::from([(
                    "run".to_owned(),
                    JobRoute {
                        system: "test".to_owned(),
                        name: "run".to_owned(),
                        api: "/run".to_owned(),
                        cron: None,
                        capabilities: Vec::new(),
                    },
                )]),
                ..RouteTable::default()
            },
            ..SystemState::default()
        });
        let (handle, _receivers) = SystemHandle::channel(state.clone());
        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        (
            System {
                name: "test".to_owned(),
                services,
                db: database,
                handle,
                state,
                cooldowns: Arc::new(Mutex::new(HashMap::new())),
                registry,
                last_component_cleanup: Arc::new(Mutex::new(tokio::time::Instant::now())),
            },
            scheduled,
        )
    }

    async fn create_scheduled(system: &System, id: &str, attempts: u64) {
        system
            .services
            .database
            .query(
                "CREATE type::record('distime_scheduled', $id) \
                 SET system = 'test', job = 'run', at = time::now() - 1s, \
                     state = 'pending', attempts = $attempts, available_at = time::now()",
            )
            .bind(("id", id.to_owned()))
            .bind(("attempts", attempts))
            .await
            .expect("scheduled row should be created")
            .check()
            .expect("scheduled row should persist");
    }

    async fn scheduled_row(system: &System, id: &str) -> Value {
        let mut response = system
            .services
            .database
            .query(
                "SELECT state, attempts, available_at, last_error FROM distime_scheduled \
                 WHERE id = type::record('distime_scheduled', $id) LIMIT 1",
            )
            .bind(("id", id.to_owned()))
            .await
            .expect("scheduled row should be queryable")
            .check()
            .expect("scheduled row query should succeed");
        let rows: Vec<Value> = response.take(0).expect("scheduled row should decode");
        rows.into_iter().next().expect("scheduled row should exist")
    }

    async fn invocation_count(system: &System) -> usize {
        let mut response = system
            .services
            .database
            .query("SELECT * FROM job_handler_runs")
            .await
            .expect("job invocation rows should be queryable")
            .check()
            .expect("job invocation query should succeed");
        let rows: Vec<Value> = response.take(0).expect("job invocation rows should decode");
        rows.len()
    }

    #[test]
    fn job_retry_backoff_is_exponential_and_capped() {
        assert_eq!(retry_delay(1), 5);
        assert_eq!(retry_delay(2), 10);
        assert_eq!(retry_delay(12), 3_600);
        assert_eq!(MAX_JOB_ATTEMPTS, 12);
    }

    #[tokio::test]
    async fn handler_failure_persists_retry_and_releases_scheduler_key() {
        let (system, mut scheduled) = test_system().await;
        create_scheduled(&system, "job-invalid-params", 0).await;

        let result = handle_job(
            &system,
            "run",
            serde_json::json!({ "unexpected": "value" }),
            Some("job-invalid-params"),
        )
        .await;
        assert!(
            result.is_err(),
            "unexpected typed route values should fail before handler invocation"
        );
        let row = scheduled_row(&system, "job-invalid-params").await;
        assert_eq!(row["state"], "pending");
        assert_eq!(row["attempts"], 1);
        assert!(
            chrono::DateTime::parse_from_rfc3339(
                row["available_at"]
                    .as_str()
                    .expect("retry deadline should be persisted")
            )
            .expect("retry deadline should be valid")
            .to_utc()
                > chrono::Utc::now(),
            "failed work should not be eligible before its backoff expires"
        );
        assert!(matches!(
            scheduled.try_recv().expect("failed work must release the in-flight key"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-invalid-params"
        ));
    }

    #[tokio::test]
    async fn failed_job_releases_scheduler_key_even_when_retry_metadata_cannot_be_saved() {
        let (system, mut scheduled) = test_system().await;

        let result = handle_job(
            &system,
            "run",
            serde_json::json!({}),
            Some("missing-instance"),
        )
        .await;
        assert!(
            result.is_err(),
            "a queue message without a durable row should fail safely"
        );
        assert!(matches!(
            scheduled.try_recv().expect("failed work must release the in-flight key"),
            ScheduleMsg::CompleteOnce { ref id } if id == "missing-instance"
        ));
    }

    #[tokio::test]
    async fn late_scheduler_message_does_not_replay_a_completed_one_shot() {
        let (system, mut scheduled) = test_system().await;
        create_scheduled(&system, "job-one", 0).await;

        handle_job(&system, "run", serde_json::json!({}), Some("job-one"))
            .await
            .expect("the first one-shot invocation should commit");
        assert_eq!(scheduled_row(&system, "job-one").await["state"], "done");
        assert!(matches!(
            scheduled.try_recv().expect("completion should release the in-flight key"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-one"
        ));

        // Model an Add that a periodic database scan queued before the commit
        // but delivered after CompleteOnce cleared the scheduler's in-flight ID.
        handle_job(&system, "run", serde_json::json!({}), Some("job-one"))
            .await
            .expect("a stale scheduler message should be ignored");
        assert_eq!(
            invocation_count(&system).await,
            1,
            "a completed durable one-shot must never execute its handler twice"
        );
        assert_eq!(scheduled_row(&system, "job-one").await["state"], "done");
    }

    #[tokio::test]
    async fn stale_scheduler_message_cannot_bypass_a_persisted_retry_deadline() {
        let (system, _scheduled) = test_system().await;
        create_scheduled(&system, "job-retry", 1).await;
        system
            .services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', 'job-retry') \
                 SET available_at = time::now() + 1h",
            )
            .await
            .expect("retry deadline should be moved into the future")
            .check()
            .expect("retry deadline should update");

        handle_job(&system, "run", serde_json::json!({}), Some("job-retry"))
            .await
            .expect("a stale message should be ignored until its retry deadline");
        assert_eq!(invocation_count(&system).await, 0);

        system
            .services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', 'job-retry') \
                 SET available_at = time::now() - 1s",
            )
            .await
            .expect("retry deadline should become due")
            .check()
            .expect("retry deadline should update");
        handle_job(&system, "run", serde_json::json!({}), Some("job-retry"))
            .await
            .expect("the due retry should run");
        assert_eq!(invocation_count(&system).await, 1);
    }

    #[tokio::test]
    async fn failure_metadata_never_reopens_a_terminal_one_shot() {
        let (system, _scheduled) = test_system().await;
        create_scheduled(&system, "job-complete", 0).await;
        system
            .services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', 'job-complete') SET state = 'done'",
            )
            .await
            .expect("one-shot should become terminal")
            .check()
            .expect("terminal state should persist");

        let error = diagnostics::Error::internal("late failure notification");
        record_job_failure(&system, "run", "job-complete", &error)
            .await
            .expect("a late failure notification should not reopen completed work");
        let row = scheduled_row(&system, "job-complete").await;
        assert_eq!(row["state"], "done");
        assert_eq!(row["attempts"], 0);
    }

    #[tokio::test]
    async fn job_failures_persist_backoff_once_and_dead_letter_at_the_limit() {
        let (system, _scheduled) = test_system().await;
        create_scheduled(&system, "job-retry", 0).await;
        let long_error = diagnostics::Error::internal("x".repeat(MAX_JOB_ERROR_CHARS + 500));

        record_job_failure(&system, "run", "job-retry", &long_error)
            .await
            .expect("first failure should persist retry metadata");
        let first = scheduled_row(&system, "job-retry").await;
        assert_eq!(first["state"], "pending");
        assert_eq!(first["attempts"], 1);
        assert!(
            first["last_error"]
                .as_str()
                .is_some_and(|message| message.chars().count() <= MAX_JOB_ERROR_CHARS),
            "stored job diagnostics should be bounded"
        );
        let first_deadline = first["available_at"]
            .as_str()
            .expect("retry deadline should be persisted")
            .to_owned();

        record_job_failure(&system, "run", "job-retry", &long_error)
            .await
            .expect("a duplicate failure notification should be harmless");
        let duplicate = scheduled_row(&system, "job-retry").await;
        assert_eq!(duplicate["attempts"], 1);
        assert_eq!(duplicate["available_at"], first_deadline);

        create_scheduled(&system, "job-last-attempt", MAX_JOB_ATTEMPTS - 1).await;
        record_job_failure(&system, "run", "job-last-attempt", &long_error)
            .await
            .expect("the final failure should be persisted as a dead letter");
        let dead = scheduled_row(&system, "job-last-attempt").await;
        assert_eq!(dead["state"], "dead");
        assert_eq!(dead["attempts"], MAX_JOB_ATTEMPTS);
    }
}

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    if let Some(instance) = instance
        && !scheduled_instance_is_due(system, job_name, instance).await?
    {
        tracing::debug!(
            system = %system.name,
            job = %job_name,
            instance,
            "skipping a stale, terminal, or not-yet-due scheduled message"
        );
        return Ok(());
    }

    let Some(route) = system.state.api_routes.jobs.get(job_name) else {
        tracing::warn!(
            system = %system.name,
            job = %job_name,
            "scheduled job template no longer exists; dropping instance"
        );
        if let Some(instance) = instance {
            system
                .services
                .database
                .query(
                    "UPDATE type::record('distime_scheduled', $id) SET state = 'done', completed_at = time::now()",
                )
                .bind(("id", instance.to_owned()))
                .await
                .map_err(|error| diagnostics::Error::internal(format!(
                    "could not retire scheduled instance '{instance}' with a missing template: {error}"
                )))?
                .check()
                .map_err(|error| diagnostics::Error::internal(format!(
                    "could not retire scheduled instance '{instance}' with a missing template: {error}"
                )))?;
        }
        return Ok(());
    };

    let api = database::apis::materialize_api_path(&route.api, &raw_params).map_err(|error| {
        diagnostics::Error::job(
            system.name.clone(),
            job_name.to_owned(),
            format!("scheduled values do not match the job API route: {error}"),
            "supply the concrete values named by the job's typed API path when scheduling it",
        )
    })?;
    let mut job_metadata = json!({
        "kind": "job",
        "job": job_name,
        "fired_at": chrono::Utc::now().to_rfc3339(),
    });
    if route
        .capabilities
        .contains(&manifest::types::JobCapability::DiscordGuildInvitesRead)
    {
        let snapshot = system
            .services
            .client
            .guild_invites_snapshot(&system.services.guild_id)
            .await
            .map_err(|error| diagnostics::Error::internal(format!(
                "could not read the permission-aware guild invite snapshot for job '{job_name}': {error}"
            )))?;
        job_metadata["discord"] = json!({
            "guild_invites": snapshot
        });
    }
    let context = crate::context::job(job_metadata, &system.name, &api, &system.services.guild_id);
    // The API transaction is the job's unit of work. It may already be
    // committed when a convenience response is sent, so a Discord HTTP error
    // must never cause the API handler to run a second time. Durable actions
    // belong in fn::distime::discord::* and are retried by the outbox worker.
    let body = json!({});
    let outcome = if let Some(instance) = instance {
        invoke::run_job(&system.services, &api, body, context, instance).await?
    } else {
        invoke::run(&system.services, Lane::Job, &api, body, context).await?
    };
    if let Err(error) = dispatch_api_outcome(system, outcome).await {
        tracing::error!(
            system = %system.name,
            job = %job_name,
            error = %error,
            "job transaction completed, but its immediate Discord response failed; use the transactional outbox for durable effects"
        );
    }
    Ok(())
}
