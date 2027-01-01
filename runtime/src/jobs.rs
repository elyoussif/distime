use serde_json::json;

use futures_util::FutureExt;
use kernel::registry::Lane;

use crate::{invoke, outbound::dispatch_api_outcome};

pub(crate) const MAX_JOB_ATTEMPTS: u64 = 12;
const MAX_JOB_ERROR_CHARS: usize = 2048;
const JOB_CLAIM_LEASE_SECONDS: u64 = 60;
const JOB_EXECUTION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

fn retry_delay(attempt: u64) -> u64 {
    let exponent = attempt.saturating_sub(1).min(10) as u32;
    5_u64.saturating_mul(1_u64 << exponent).min(3_600)
}

/// Atomically take ownership of a durable one-shot and count this handler
/// start. Expired claims are recoverable; a live claim cannot be duplicated.
async fn claim_job_attempt(
    system: &crate::system::System,
    job: &str,
    id: &str,
) -> diagnostics::Result<Option<u64>> {
    let mut response = system
        .services
        .database
        .query(format!(
            "UPDATE type::record('distime_scheduled', $id) \
             SET state = 'running', \
                 attempts = (attempts ?? 0) + 1, \
                 claim_generation = (claim_generation ?? 0) + 1, \
                 lease_until = time::now() + {JOB_CLAIM_LEASE_SECONDS}s \
             WHERE (state IS NONE OR state = 'pending' OR \
                    (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \
               AND (at IS NONE OR at <= time::now()) \
               AND (available_at IS NONE OR available_at <= time::now()) \
               AND (attempts IS NONE OR attempts < $max_attempts) \
             RETURN AFTER"
        ))
        .bind(("id", id.to_owned()))
        .bind(("max_attempts", MAX_JOB_ATTEMPTS))
        .await
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not claim scheduled job '{id}' before execution: {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not claim scheduled job '{id}' before execution: {error}"
            ))
        })?;
    let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        diagnostics::Error::internal(format!(
            "could not decode scheduled job claim '{id}': {error}"
        ))
    })?;

    if let Some(row) = rows.first() {
        let generation = row
            .get("claim_generation")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                diagnostics::Error::internal(format!(
                    "scheduled job claim '{id}' did not return a claim generation"
                ))
            })?;
        tracing::debug!(
            system = %system.name,
            job,
            instance = %id,
            generation,
            attempts = row.get("attempts").and_then(serde_json::Value::as_u64).unwrap_or(0),
            "claimed durable one-shot"
        );
        return Ok(Some(generation));
    }

    // A previous failure may have reached the attempt limit but failed to
    // persist its dead-letter marker. Do not start attempt 13 after recovery.
    let mut response = system
        .services
        .database
        .query(
            "UPDATE type::record('distime_scheduled', $id) \
             SET state = 'dead', completed_at = time::now(), lease_until = NONE \
             WHERE (state IS NONE OR state = 'pending' OR \
                    (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \
               AND (at IS NONE OR at <= time::now()) \
               AND (attempts ?? 0) >= $max_attempts RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("max_attempts", MAX_JOB_ATTEMPTS))
        .await
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not dead-letter exhausted scheduled job '{id}': {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            diagnostics::Error::internal(format!(
                "could not dead-letter exhausted scheduled job '{id}': {error}"
            ))
        })?;
    let exhausted: Vec<serde_json::Value> = response.take(0).map_err(|error| {
        diagnostics::Error::internal(format!(
            "could not decode exhausted scheduled job '{id}': {error}"
        ))
    })?;
    if !exhausted.is_empty() {
        tracing::error!(
            system = %system.name,
            job,
            instance = %id,
            attempts = MAX_JOB_ATTEMPTS,
            "scheduled job moved to dead state after lease recovery"
        );
    }
    Ok(None)
}

/// Record failure only for the exact claim that started the work. Attempts
/// already count starts, so a failure does not increment them a second time.
pub(crate) async fn record_job_failure(
    system: &crate::system::System,
    job: &str,
    id: &str,
    claim_generation: u64,
    error: &diagnostics::Error,
) -> Result<(), String> {
    let mut response = system
        .services
        .database
        .query(
            "SELECT state, attempts, claim_generation FROM distime_scheduled \
             WHERE id = type::record('distime_scheduled', $id) LIMIT 1",
        )
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| format!("could not read scheduled attempt '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not read scheduled attempt '{id}': {error}"))?;
    let rows: Vec<serde_json::Value> = response
        .take(0)
        .map_err(|error| format!("could not decode scheduled attempt '{id}': {error}"))?;
    let Some(row) = rows.first() else {
        return Err(format!("scheduled instance '{id}' no longer exists"));
    };

    let state = row.get("state").and_then(serde_json::Value::as_str);
    let current_generation = row
        .get("claim_generation")
        .and_then(serde_json::Value::as_u64);
    if matches!(state, Some("done" | "dead"))
        || state != Some("running")
        || current_generation != Some(claim_generation)
    {
        // Completion, dead-lettering, or a newer owner won the race.
        return Ok(());
    }

    let attempt = row
        .get("attempts")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let dead = attempt >= MAX_JOB_ATTEMPTS;
    let next_state = if dead { "dead" } else { "pending" };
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
             SET state = $state, lease_until = NONE, \
                 available_at = type::datetime($available_at), last_error = $last_error \
             WHERE state = 'running' AND claim_generation = $claim_generation \
               AND lease_until > time::now() RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("state", next_state))
        .bind(("available_at", available_at))
        .bind(("last_error", message.clone()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| format!("could not persist scheduled retry: {error}"))?
        .check()
        .map_err(|error| format!("could not persist scheduled retry: {error}"))?;
    let updated: Vec<serde_json::Value> = response
        .take(0)
        .map_err(|error| format!("could not decode scheduled retry update: {error}"))?;
    if updated.is_empty() {
        // The claim was completed or replaced between the read and update.
        return Ok(());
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

async fn release_job(system: &crate::system::System, id: &str) {
    if let Err(error) = system
        .services
        .scheduler
        .send(kernel::scheduler::ScheduleMsg::CompleteOnce { id: id.to_owned() })
        .await
    {
        tracing::warn!(
            system = %system.name,
            instance = %id,
            %error,
            "could not release scheduler's in-flight one-shot marker"
        );
    }
}

async fn execute_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    claim: Option<(&str, u64)>,
    deadline: tokio::time::Instant,
) -> diagnostics::Result<()> {
    let execution =
        std::panic::AssertUnwindSafe(run_job(system, job_name, raw_params, claim, deadline))
            .catch_unwind()
            .await;

    match execution {
        Ok(result) => result,
        Err(_) => Err(diagnostics::Error::job(
            system.name.clone(),
            job_name.to_owned(),
            "job handler panicked",
            "the durable one-shot will be retried after its claim lease expires unless its API transaction already committed",
        )),
    }
}

/// The worker side of Work::Job. Durable one-shots acquire a database claim
/// before the handler starts; the claim generation fences completion/failure,
/// and the lease makes a process crash recoverable without restarting Distime.
pub async fn handle_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    let deadline = tokio::time::Instant::now() + JOB_EXECUTION_TIMEOUT;
    let generation = if let Some(id) = instance {
        match tokio::time::timeout_at(deadline, claim_job_attempt(system, job_name, id)).await {
            Ok(Ok(Some(generation))) => Some(generation),
            Ok(Ok(None)) => {
                release_job(system, id).await;
                return Ok(());
            }
            Ok(Err(error)) => {
                release_job(system, id).await;
                return Err(error);
            }
            Err(_) => {
                release_job(system, id).await;
                return Err(diagnostics::Error::job(
                    system.name.clone(),
                    job_name.to_owned(),
                    "job execution deadline expired while claiming the scheduled instance",
                    "any claim acquired before an ambiguous database acknowledgement remains protected by its lease and can be recovered after expiry",
                ));
            }
        }
    } else {
        None
    };

    let claim = instance.zip(generation);
    let result = execute_job(system, job_name, raw_params, claim, deadline).await;

    if let (Some(id), Some(generation)) = (instance, generation) {
        if let Err(error) = &result
            && let Err(persist_error) =
                record_job_failure(system, job_name, id, generation, error).await
        {
            tracing::error!(
                system = %system.name,
                job = %job_name,
                instance = %id,
                generation,
                error = %persist_error,
                "could not persist scheduled job retry metadata; the claim lease will permit recovery"
            );
        }
        // Release the process-local dedupe marker even when retry metadata
        // could not be written. register_pending will re-arm the expired lease.
        release_job(system, id).await;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::{
        JOB_CLAIM_LEASE_SECONDS, MAX_JOB_ATTEMPTS, MAX_JOB_ERROR_CHARS, claim_job_attempt,
        handle_job, record_job_failure, retry_delay,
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

    async fn test_system(route_api: &str) -> (System, mpsc::Receiver<ScheduleMsg>) {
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
                DEFINE API "/mis"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        {
                            status: 200,
                            body: { "$distime": "invalid", "tx": "commit" }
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
                        api: route_api.to_owned(),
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
                     state = 'pending', attempts = $attempts, claim_generation = 0, \
                     available_at = time::now()",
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
                "SELECT state, attempts, available_at, last_error, claim_generation, lease_until \
                 FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id) LIMIT 1",
            )
            .bind(("id", id.to_owned()))
            .await
            .expect("scheduled row should be queryable")
            .check()
            .expect("scheduled row query should succeed");
        let rows: Vec<Value> = response.take(0).expect("scheduled row should decode");
        rows.into_iter().next().expect("scheduled row should exist")
    }

    async fn scheduled_row_without_last_error(system: &System, id: &str) -> Value {
        let mut response = system
            .services
            .database
            .query(
                r#"SELECT state, attempts, available_at, claim_generation, lease_until
                 FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id) LIMIT 1"#,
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

    async fn expire_claim(system: &System, id: &str) {
        system
            .services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', $id) \
                 SET lease_until = time::now() - 1s",
            )
            .bind(("id", id.to_owned()))
            .await
            .expect("claim lease should expire")
            .check()
            .expect("claim lease should update");
    }

    #[test]
    fn job_retry_backoff_is_exponential_and_capped() {
        assert_eq!(retry_delay(1), 5);
        assert_eq!(retry_delay(2), 10);
        assert_eq!(retry_delay(12), 3_600);
        assert_eq!(MAX_JOB_ATTEMPTS, 12);
        assert_eq!(JOB_CLAIM_LEASE_SECONDS, 60);
    }

    #[tokio::test]
    async fn late_scheduler_message_does_not_replay_a_completed_one_shot() {
        let (system, mut scheduled) = test_system("/run").await;
        create_scheduled(&system, "job-one", 0).await;

        handle_job(&system, "run", serde_json::json!({}), Some("job-one"))
            .await
            .expect("the first one-shot invocation should commit");
        let done = scheduled_row(&system, "job-one").await;
        assert_eq!(done["state"], "done");
        assert_eq!(done["attempts"], 1, "attempts count handler starts");
        assert_eq!(done["claim_generation"], 1);
        assert!(matches!(
            scheduled.try_recv().expect("completion should release the in-flight key"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-one"
        ));

        handle_job(&system, "run", serde_json::json!({}), Some("job-one"))
            .await
            .expect("a stale scheduler message should be ignored");
        assert_eq!(
            invocation_count(&system).await,
            1,
            "a completed durable one-shot must never execute its handler twice"
        );
        assert_eq!(scheduled_row(&system, "job-one").await["state"], "done");
        assert!(matches!(
            scheduled.try_recv().expect("stale work should release its local marker"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-one"
        ));
    }

    #[tokio::test]
    async fn stale_scheduler_message_cannot_bypass_a_persisted_retry_deadline() {
        let (system, _scheduled) = test_system("/run").await;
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
        assert_eq!(scheduled_row(&system, "job-retry").await["attempts"], 2);
    }

    #[tokio::test]
    async fn one_shot_claim_counts_starts_and_fences_stale_failure_updates() {
        let (system, _scheduled) = test_system("/run").await;
        create_scheduled(&system, "job-claim", 0).await;

        let first = claim_job_attempt(&system, "run", "job-claim")
            .await
            .expect("first claim should query the database")
            .expect("first claim should take ownership");
        assert_eq!(first, 1);
        assert!(
            claim_job_attempt(&system, "run", "job-claim")
                .await
                .expect("duplicate claim should query the database")
                .is_none(),
            "a live lease must prevent a second handler start"
        );

        expire_claim(&system, "job-claim").await;
        let second = claim_job_attempt(&system, "run", "job-claim")
            .await
            .expect("expired lease should be claimable")
            .expect("a new worker should take over the expired lease");
        assert_eq!(second, 2);

        let error = diagnostics::Error::internal("late failure from generation one");
        record_job_failure(&system, "run", "job-claim", first, &error)
            .await
            .expect("stale owner failure should be ignored");
        let row = scheduled_row(&system, "job-claim").await;
        assert_eq!(row["state"], "running");
        assert_eq!(row["claim_generation"], 2);
        assert_eq!(row["attempts"], 2);

        record_job_failure(&system, "run", "job-claim", second, &error)
            .await
            .expect("current owner failure should persist");
        let failed = scheduled_row(&system, "job-claim").await;
        assert_eq!(failed["state"], "pending");
        assert_eq!(
            failed["attempts"], 2,
            "failure must not double-count a start"
        );
        assert!(
            failed["last_error"]
                .as_str()
                .is_some_and(|message| message.contains("late failure")),
            "current owner should persist its diagnostic"
        );
    }

    #[tokio::test]
    async fn job_failures_persist_backoff_once_and_dead_letter_at_the_limit() {
        let (system, _scheduled) = test_system("/run").await;
        create_scheduled(&system, "job-retry", 0).await;
        let generation = claim_job_attempt(&system, "run", "job-retry")
            .await
            .expect("job should be claimable")
            .expect("claim should start the handler");
        let long_error = diagnostics::Error::internal("x".repeat(MAX_JOB_ERROR_CHARS + 500));

        record_job_failure(&system, "run", "job-retry", generation, &long_error)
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

        record_job_failure(&system, "run", "job-retry", generation, &long_error)
            .await
            .expect("a duplicate failure notification should be harmless");
        let duplicate = scheduled_row(&system, "job-retry").await;
        assert_eq!(duplicate["attempts"], 1);
        assert_eq!(duplicate["available_at"], first_deadline);

        create_scheduled(&system, "job-last-attempt", MAX_JOB_ATTEMPTS - 1).await;
        let last_generation = claim_job_attempt(&system, "run", "job-last-attempt")
            .await
            .expect("final attempt should be claimable")
            .expect("twelfth handler start should be allowed");
        record_job_failure(
            &system,
            "run",
            "job-last-attempt",
            last_generation,
            &long_error,
        )
        .await
        .expect("the final failure should be persisted as a dead letter");
        let dead = scheduled_row(&system, "job-last-attempt").await;
        assert_eq!(dead["state"], "dead");
        assert_eq!(dead["attempts"], MAX_JOB_ATTEMPTS);
    }

    #[tokio::test]
    async fn failed_retry_metadata_recovers_after_lease_expiry_and_never_starts_attempt_thirteen() {
        let (system, mut scheduled) = test_system("/mis").await;
        // Install the deliberately incompatible field before creating rows.
        // SurrealDB 4 requires a migration for tightening a SCHEMAFULL field
        // after records already exist.
        system
            .services
            .database
            .query("DEFINE FIELD OVERWRITE last_error ON TABLE distime_scheduled TYPE option<int>")
            .await
            .expect("test schema should reject string retry diagnostics")
            .check()
            .expect("test last_error constraint should be installed");
        create_scheduled(&system, "job-retry-persist-failure", 0).await;

        let result = handle_job(
            &system,
            "run",
            serde_json::json!({}),
            Some("job-retry-persist-failure"),
        )
        .await;
        assert!(
            result.is_err(),
            "the invalid API response should fail before commit"
        );
        let failed = scheduled_row_without_last_error(&system, "job-retry-persist-failure").await;
        assert_eq!(failed["state"], "running");
        assert_eq!(failed["attempts"], 1);
        assert_eq!(failed["claim_generation"], 1);
        assert!(
            failed["lease_until"].as_str().is_some(),
            "failed retry metadata must leave the claim lease in place"
        );
        assert!(matches!(
            scheduled.try_recv().expect("failed work should release its local marker"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-retry-persist-failure"
        ));

        system
            .registry
            .write()
            .await
            .insert("test".to_owned(), system.handle.clone());
        expire_claim(&system, "job-retry-persist-failure").await;
        crate::register_pending(
            &system.services.database,
            &system.registry,
            &system.services.scheduler,
        )
        .await
        .expect("pending reconciliation should re-arm an expired running claim");
        match scheduled
            .try_recv()
            .expect("reconciler should schedule the expired running claim")
        {
            ScheduleMsg::Add {
                system: owner,
                job,
                spec,
            } => {
                assert_eq!(owner, "test");
                assert_eq!(job, "run");
                assert!(matches!(
                    *spec,
                    kernel::scheduler::Spec::Once {
                        id: Some(ref id),
                        ..
                    } if id == "job-retry-persist-failure"
                ));
            }
            _ => panic!("expected the reconciler to add the expired one-shot"),
        }
        let recovered_result = handle_job(
            &system,
            "run",
            serde_json::json!({}),
            Some("job-retry-persist-failure"),
        )
        .await;
        assert!(
            recovered_result.is_err(),
            "the recovered retry should still exercise the deliberately invalid diagnostic schema"
        );
        let recovered =
            scheduled_row_without_last_error(&system, "job-retry-persist-failure").await;
        assert_eq!(recovered["state"], "running");
        assert_eq!(recovered["attempts"], 2);
        assert_eq!(recovered["claim_generation"], 2);
        assert!(matches!(
            scheduled.try_recv().expect("recovered work should release its local marker"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-retry-persist-failure"
        ));

        create_scheduled(&system, "job-exhausted", MAX_JOB_ATTEMPTS - 1).await;
        let exhausted_result =
            handle_job(&system, "run", serde_json::json!({}), Some("job-exhausted")).await;
        assert!(exhausted_result.is_err());
        let exhausted = scheduled_row_without_last_error(&system, "job-exhausted").await;
        assert_eq!(exhausted["state"], "running");
        assert_eq!(exhausted["attempts"], MAX_JOB_ATTEMPTS);
        assert!(matches!(
            scheduled
                .try_recv()
                .expect("the twelfth failed attempt should release its local marker"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-exhausted"
        ));
        expire_claim(&system, "job-exhausted").await;
        crate::register_pending(
            &system.services.database,
            &system.registry,
            &system.services.scheduler,
        )
        .await
        .expect("reconciler should recover an exhausted expired claim");
        match scheduled
            .try_recv()
            .expect("reconciler should schedule the exhausted claim for retirement")
        {
            ScheduleMsg::Add { spec, .. } => assert!(matches!(
                *spec,
                kernel::scheduler::Spec::Once {
                    id: Some(ref id),
                    ..
                } if id == "job-exhausted"
            )),
            _ => panic!("expected an exhausted durable one-shot"),
        }
        handle_job(&system, "run", serde_json::json!({}), Some("job-exhausted"))
            .await
            .expect("exhausted lease recovery should mark the row dead without a handler start");
        let dead = scheduled_row_without_last_error(&system, "job-exhausted").await;
        assert_eq!(dead["state"], "dead");
        assert_eq!(dead["attempts"], MAX_JOB_ATTEMPTS);
        assert!(matches!(
            scheduled.try_recv().expect("dead-lettering should release the local marker"),
            ScheduleMsg::CompleteOnce { ref id } if id == "job-exhausted"
        ));
    }
}

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    claim: Option<(&str, u64)>,
    deadline: tokio::time::Instant,
) -> diagnostics::Result<()> {
    let Some(route) = system.state.api_routes.jobs.get(job_name) else {
        tracing::warn!(
            system = %system.name,
            job = %job_name,
            "scheduled job template no longer exists; dropping instance"
        );
        if let Some((instance, generation)) = claim {
            let mut response = system
                .services
                .database
                .query(
                    "UPDATE type::record('distime_scheduled', $id) \
                     SET state = 'done', completed_at = time::now(), lease_until = NONE \
                     WHERE state = 'running' AND claim_generation = $generation \
                       AND lease_until > time::now() RETURN AFTER",
                )
                .bind(("id", instance.to_owned()))
                .bind(("generation", generation))
                .await
                .map_err(|error| diagnostics::Error::internal(format!(
                    "could not retire scheduled instance '{instance}' with a missing template: {error}"
                )))?
                .check()
                .map_err(|error| diagnostics::Error::internal(format!(
                    "could not retire scheduled instance '{instance}' with a missing template: {error}"
                )))?;
            let rows: Vec<serde_json::Value> = response.take(0).map_err(|error| {
                diagnostics::Error::internal(format!(
                    "could not verify retirement of scheduled instance '{instance}': {error}"
                ))
            })?;
            if rows.is_empty() {
                return Err(diagnostics::Error::internal(format!(
                    "scheduled instance '{instance}' is no longer owned by this worker"
                )));
            }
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
        let snapshot = tokio::time::timeout_at(
            deadline,
            system
                .services
                .client
                .guild_invites_snapshot(&system.services.guild_id),
        )
        .await
        .map_err(|_| diagnostics::Error::job(
            system.name.clone(),
            job_name.to_owned(),
            "job execution deadline expired while reading required Discord context",
            "reduce preparation work or move durable external effects into the transactional outbox",
        ))?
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
    let outcome = if let Some((instance, generation)) = claim {
        invoke::run_job_until(
            &system.services,
            &api,
            body,
            context,
            instance,
            generation,
            deadline,
        )
        .await?
    } else {
        invoke::run_until(&system.services, Lane::Job, &api, body, context, deadline).await?
    };
    match tokio::time::timeout_at(deadline, dispatch_api_outcome(system, outcome)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(
            system = %system.name,
            job = %job_name,
            error = %error,
            "job transaction completed, but its immediate Discord response failed; use the transactional outbox for durable effects"
        ),
        Err(_) => tracing::error!(
            system = %system.name,
            job = %job_name,
            "job transaction completed, but its immediate Discord response exceeded the execution deadline; use the transactional outbox for durable effects"
        ),
    }
    Ok(())
}
