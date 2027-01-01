//! One invocation = one transaction. The timeout lives INSIDE the
//! transaction scope so `cancel()` is always awaited — never an unobserved
//! background rollback (transactions.md).

use crate::Services;
use diagnostics::{Error, Result};
use kernel::outcome::{Outcome, Verdict, decode};
use kernel::registry::Lane;
use serde_json::Value;
use std::time::Duration;

/// Inner budget < lane budget, leaving room for commit, effect drain and the
/// Discord response. The inner one is the one that normally fires.
fn inner_budget(lane: Lane) -> Duration {
    match lane {
        // The outer lane watchdog is two seconds. Keep the transaction budget
        // shorter so cancellation is awaited before the initial choices reply
        // needs to be delivered.
        Lane::Autocomplete => Duration::from_millis(1_500),
        Lane::Interaction | Lane::Event => Duration::from_secs(12),
        Lane::Job => Duration::from_secs(25),
    }
}

pub async fn run(
    services: &Services,
    lane: Lane,
    path: &str,
    body: Value,
    context: Value,
) -> Result<Outcome> {
    run_inner(services, lane, path, body, context, None, None, None).await
}

/// Complete the observer inbox receipt in the same transaction as API writes
/// and effects emitted through the transactional outbox.
pub async fn run_event(
    services: &Services,
    path: &str,
    body: Value,
    context: Value,
    delivery_id: &str,
    claim_generation: u64,
) -> Result<Outcome> {
    run_inner(
        services,
        Lane::Event,
        path,
        body,
        context,
        None,
        Some((delivery_id, claim_generation)),
        None,
    )
    .await
}

/// A durable one-shot's completion marker participates in the same transaction
/// as its API handler. If the handler commits, its writes, emitted outbox rows,
/// and the scheduled row's `done` state commit atomically.
pub async fn run_job(
    services: &Services,
    path: &str,
    body: Value,
    context: Value,
    instance: &str,
    claim_generation: u64,
) -> Result<Outcome> {
    run_inner(
        services,
        Lane::Job,
        path,
        body,
        context,
        Some((instance, claim_generation)),
        None,
        None,
    )
    .await
}

/// Run an API invocation against a deadline shared with its caller's
/// preparation work. Transaction cancellation remains awaited after timeout.
pub(crate) async fn run_until(
    services: &Services,
    lane: Lane,
    path: &str,
    body: Value,
    context: Value,
    deadline: tokio::time::Instant,
) -> Result<Outcome> {
    run_inner(
        services,
        lane,
        path,
        body,
        context,
        None,
        None,
        Some(deadline),
    )
    .await
}

/// Run a claimed one-shot against the same absolute deadline used by the job
/// worker for preparation and required Discord context collection.
pub(crate) async fn run_job_until(
    services: &Services,
    path: &str,
    body: Value,
    context: Value,
    instance: &str,
    claim_generation: u64,
    deadline: tokio::time::Instant,
) -> Result<Outcome> {
    run_inner(
        services,
        Lane::Job,
        path,
        body,
        context,
        Some((instance, claim_generation)),
        None,
        Some(deadline),
    )
    .await
}

const MAX_TRANSACTION_RETRIES: usize = 3;

enum InvocationAttemptError {
    RetryableConflict(String),
    Failure(Error),
}

impl From<Error> for InvocationAttemptError {
    fn from(error: Error) -> Self {
        Self::Failure(error)
    }
}

/// Invoke a stateful component/modal handler with its one-use claim in the
/// same transaction. `None` means the claim limit/expiry rejected the action.
pub(crate) async fn run_click(
    services: &Services,
    path: &str,
    body: Value,
    context: Value,
    system: &str,
    token: &str,
    deadline: Option<tokio::time::Instant>,
) -> Result<Option<Outcome>> {
    run_inner_with_click_claim(
        services,
        Lane::Interaction,
        path,
        body,
        context,
        None,
        None,
        deadline,
        Some((system, token)),
    )
    .await
}

async fn run_inner(
    services: &Services,
    lane: Lane,
    path: &str,
    body: Value,
    context: Value,
    job_instance: Option<(&str, u64)>,
    event_delivery: Option<(&str, u64)>,
    deadline: Option<tokio::time::Instant>,
) -> Result<Outcome> {
    run_inner_with_click_claim(
        services,
        lane,
        path,
        body,
        context,
        job_instance,
        event_delivery,
        deadline,
        None,
    )
    .await?
    .ok_or_else(|| Error::internal("an unclaimed API invocation returned no outcome"))
}

async fn run_inner_with_click_claim(
    services: &Services,
    lane: Lane,
    path: &str,
    body: Value,
    context: Value,
    job_instance: Option<(&str, u64)>,
    event_delivery: Option<(&str, u64)>,
    deadline: Option<tokio::time::Instant>,
    click_claim: Option<(&str, &str)>,
) -> Result<Option<Outcome>> {
    let deadline = deadline.unwrap_or_else(|| tokio::time::Instant::now() + inner_budget(lane));
    for attempt in 0..=MAX_TRANSACTION_RETRIES {
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::internal(format!(
                "API invocation exceeded {:?} including transaction retries",
                inner_budget(lane)
            )));
        }
        match run_inner_attempt(
            services,
            lane,
            path,
            body.clone(),
            context.clone(),
            job_instance,
            event_delivery,
            deadline,
            click_claim,
        )
        .await
        {
            Ok(outcome) => return Ok(outcome),
            Err(InvocationAttemptError::Failure(error)) => return Err(error),
            Err(InvocationAttemptError::RetryableConflict(error))
                if attempt < MAX_TRANSACTION_RETRIES =>
            {
                let delay = Duration::from_millis(5 * (attempt as u64 + 1));
                tracing::debug!(
                    attempt = attempt + 1,
                    retry_after_ms = delay.as_millis(),
                    %error,
                    "retrying API invocation after a SurrealDB transaction conflict"
                );
                tokio::time::sleep(delay).await;
            }
            Err(InvocationAttemptError::RetryableConflict(error)) => {
                return Err(Error::internal(format!(
                    "API transaction still conflicted after {} attempts: {error}",
                    MAX_TRANSACTION_RETRIES + 1
                )));
            }
        }
    }
    unreachable!("the bounded transaction retry loop always returns")
}

async fn run_inner_attempt(
    services: &Services,
    lane: Lane,
    path: &str,
    body: Value,
    context: Value,
    job_instance: Option<(&str, u64)>,
    event_delivery: Option<(&str, u64)>,
    deadline: tokio::time::Instant,
    click_claim: Option<(&str, &str)>,
) -> std::result::Result<Option<Outcome>, InvocationAttemptError> {
    let tx = services
        .database
        .clone()
        .begin()
        .await
        .map_err(|e| Error::internal(format!("could not begin transaction: {e}")))?;

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        let _ = tx.cancel().await;
        return Err(Error::internal(format!(
            "API invocation exceeded {:?} including transaction retries",
            inner_budget(lane)
        ))
        .into());
    }

    // The optional stateful click claim and handler API execute under one
    // transaction and one deadline. If the claim is denied, or the deadline
    // expires after it increments clicks, cancelling this transaction leaves
    // neither a consumed click nor application side effects behind.
    let invocation = async {
        if let Some((system, token)) = click_claim {
            let mut response = tx
                .query(
                    "UPDATE component_state SET clicks += 1
                     WHERE id = type::record('component_state', $tk) AND system = $system
                       AND expires_at > time::now() AND (limit IS NONE OR clicks < limit)
                     RETURN AFTER",
                )
                .bind(("tk", token.to_owned()))
                .bind(("system", system.to_owned()))
                .await
                .map_err(|error| format!("could not claim component state: {error}"))?
                .check()
                .map_err(|error| format!("could not claim component state: {error}"))?;
            let rows: Vec<Value> = response
                .take(0)
                .map_err(|error| format!("could not read component claim: {error}"))?;
            if rows.is_empty() {
                return Ok::<Option<database::apis::Reply>, String>(None);
            }
        }

        database::apis::invoke(&tx, path, body, context)
            .await
            .map(Some)
    };

    let reply = match tokio::time::timeout(remaining, invocation).await {
        Ok(Ok(Some(reply))) => reply,
        Ok(Ok(None)) => {
            tx.cancel().await.map_err(|error| {
                Error::internal(format!(
                    "could not cancel rejected component claim: {error}"
                ))
            })?;
            return Ok(None);
        }
        Ok(Err(error)) => {
            if let Err(cancel_error) = tx.cancel().await {
                return Err(Error::internal(format!(
                    "api invocation failed: {error}; transaction cancellation also failed: {cancel_error}"
                ))
                .into());
            }
            return Err(Error::internal(format!("api invocation failed: {error}")).into());
        }
        Err(_) => {
            if let Err(cancel_error) = tx.cancel().await {
                return Err(Error::internal(format!(
                    "api invocation timed out and transaction cancellation failed: {cancel_error}"
                ))
                .into());
            }
            return Err(Error::internal(format!(
                "api invocation exceeded {:?}",
                inner_budget(lane)
            ))
            .into());
        }
    };

    let outcome = match decode(reply) {
        Ok(outcome) => outcome,
        Err(error) => {
            if let Err(cancel_error) = tx.cancel().await {
                return Err(Error::internal(format!(
                    "invalid API response: {error}; transaction cancellation also failed: {cancel_error}"
                )).into());
            }
            return Err(Error::internal(format!("invalid API response: {error}")).into());
        }
    };
    match outcome.verdict {
        Verdict::Commit => {
            if let Some((instance, claim_generation)) = job_instance {
                let completion = async {
                    let mut response = tx
                        .query(
                            "UPDATE type::record('distime_scheduled', $id) \
                             SET state = 'done', completed_at = time::now(), \
                                 lease_until = NONE, last_error = NONE \
                             WHERE state = 'running' AND claim_generation = $claim_generation \
                               AND lease_until > time::now() RETURN AFTER",
                        )
                        .bind(("id", instance.to_owned()))
                        .bind(("claim_generation", claim_generation))
                        .await
                        .map_err(|error| error.to_string())?
                        .check()
                        .map_err(|error| error.to_string())?;
                    let rows: Vec<Value> = response.take(0).map_err(|error| error.to_string())?;
                    if rows.is_empty() {
                        return Err(
                            "the scheduled instance is no longer owned by this claim".to_owned()
                        );
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(error) = completion {
                    if let Err(cancel_error) = tx.cancel().await {
                        return Err(Error::internal(format!(
                            "could not atomically complete scheduled job '{instance}': {error}; transaction cancellation also failed: {cancel_error}"
                        )).into());
                    }
                    return Err(Error::internal(format!(
                        "could not atomically complete scheduled job '{instance}': {error}"
                    ))
                    .into());
                }
            }
            if let Some((delivery_id, claim_generation)) = event_delivery {
                let completion = async {
                    let mut response = tx
                        .query(
                            "UPDATE type::record('distime_event_deliveries', $id) \
                             SET state = 'done', completed_at = time::now(), \
                                 lease_until = NONE, last_error = NONE, payload = {} \
                             WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER",
                        )
                        .bind(("id", delivery_id.to_owned()))
                        .bind(("claim_generation", claim_generation))
                        .await
                        .map_err(|error| error.to_string())?
                        .check()
                        .map_err(|error| error.to_string())?;
                    let rows: Vec<Value> = response.take(0).map_err(|error| error.to_string())?;
                    if rows.is_empty() {
                        return Err("event delivery is not running".to_owned());
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(error) = completion {
                    if let Err(cancel_error) = tx.cancel().await {
                        return Err(Error::internal(format!(
                            "could not atomically complete observer event '{delivery_id}': {error}; transaction cancellation also failed: {cancel_error}"
                        )).into());
                    }
                    return Err(Error::internal(format!(
                        "could not atomically complete observer event '{delivery_id}': {error}"
                    ))
                    .into());
                }
            }
            // Do not begin a commit after the caller's response deadline. The
            // application transaction and click claim are still cancellable here.
            if tokio::time::Instant::now() >= deadline {
                tx.cancel().await.map_err(|error| {
                    Error::internal(format!("could not cancel expired API transaction: {error}"))
                })?;
                return Err(
                    Error::internal("API invocation deadline expired before commit").into(),
                );
            }
            if let Err(error) = tx.commit().await {
                if database::is_transaction_conflict(&error) {
                    return Err(InvocationAttemptError::RetryableConflict(error.to_string()));
                }
                return Err(
                    Error::commit_outcome_unknown(format!("commit failed: {error}")).into(),
                );
            }
        }
        Verdict::Rollback => {
            tx.cancel()
                .await
                .map_err(|e| Error::internal(format!("cancel failed: {e}")))?;
            // A deliberate rollback is still a completed invocation. There
            // are no handler writes to pair with this marker, so record it
            // after cancelling the handler transaction.
            if let Some((instance, claim_generation)) = job_instance {
                complete_job_after_rollback(&services.database, instance, claim_generation).await?;
            }
            if let Some((delivery_id, claim_generation)) = event_delivery {
                complete_event_after_rollback(&services.database, delivery_id, claim_generation)
                    .await?;
            }
        }
    }
    Ok(Some(outcome))
}

async fn complete_event_after_rollback(
    db: &database::Connection,
    delivery_id: &str,
    claim_generation: u64,
) -> Result<()> {
    let mut response = db
        .query(
            "UPDATE type::record('distime_event_deliveries', $id) \
             SET state = 'done', completed_at = time::now(), lease_until = NONE, last_error = NONE, payload = {} \
             WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER",
        )
        .bind(("id", delivery_id.to_owned()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not complete rolled-back observer event '{delivery_id}': {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not complete rolled-back observer event '{delivery_id}': {error}"
            ))
        })?;
    let rows: Vec<Value> = response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not read rolled-back observer event '{delivery_id}': {error}"
        ))
    })?;
    if rows.is_empty() {
        return Err(Error::internal(format!(
            "observer event '{delivery_id}' is not running"
        )));
    }
    Ok(())
}

async fn complete_job_after_rollback(
    db: &database::Connection,
    instance: &str,
    claim_generation: u64,
) -> Result<()> {
    let mut response = db
        .query(
            "UPDATE type::record('distime_scheduled', $id) \
             SET state = 'done', completed_at = time::now(), lease_until = NONE, last_error = NONE \
             WHERE state = 'running' AND claim_generation = $claim_generation \
               AND lease_until > time::now() RETURN AFTER",
        )
        .bind(("id", instance.to_owned()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not complete rolled-back scheduled job '{instance}': {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not complete rolled-back scheduled job '{instance}': {error}"
            ))
        })?;
    let rows: Vec<Value> = response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not read rolled-back scheduled job '{instance}': {error}"
        ))
    })?;
    if rows.is_empty() {
        return Err(Error::internal(format!(
            "scheduled job '{instance}' is no longer owned by this claim"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{inner_budget, run_event, run_job};
    use kernel::registry::Lane;

    #[test]
    fn every_transaction_budget_finishes_inside_its_lane_watchdog() {
        for lane in Lane::ALL {
            assert!(
                inner_budget(lane) < lane.budget(),
                "{} transaction budget {:?} must be shorter than its outer watchdog {:?}",
                lane.as_str(),
                inner_budget(lane),
                lane.budget()
            );
        }
    }

    #[test]
    fn autocomplete_reserves_time_for_the_initial_choices_callback() {
        assert_eq!(
            inner_budget(Lane::Autocomplete),
            std::time::Duration::from_millis(1_500)
        );
        assert_eq!(
            Lane::Autocomplete.budget(),
            std::time::Duration::from_secs(2)
        );
    }

    use crate::Services;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    async fn services() -> (Services, String) {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("Distime's standard schema should install");
        db.query(
            "CREATE type::record('distime_scheduled', 'job-one') \
             SET system = 'test', job = 'run', at = time::now(), state = 'running', \
                 attempts = 1, claim_generation = 1, lease_until = time::now() + 60s",
        )
        .await
        .expect("test job row should be created")
        .check()
        .expect("test job row should exist");

        let client = Arc::new(
            discord::http::DiscordClient::with_base(
                "test-token".into(),
                "http://127.0.0.1:1".into(),
            )
            .expect("test HTTP client should be constructed"),
        );
        let (scheduler, _receiver) = mpsc::channel(8);
        (
            Services {
                database: db,
                client,
                scheduler,
                guild_id: "12345678901234567".into(),
            },
            "job-one".into(),
        )
    }

    async fn create_event_delivery(services: &Services, id: &str) {
        services
            .database
            .query(
                "CREATE type::record('distime_event_deliveries', $id) \
                 SET system = 'audit', event = 'message_create', payload = {}, \
                     session_id = 'session-a', sequence = 12, state = 'running', claim_generation = 1",
            )
            .bind(("id", id.to_owned()))
            .await
            .expect("observer delivery should be created")
            .check()
            .expect("observer delivery should be valid");
    }

    async fn event_state(services: &Services, id: &str) -> String {
        let mut response = services
            .database
            .query("SELECT state FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id.to_owned()))
            .await
            .expect("observer delivery should be queryable")
            .check()
            .expect("observer delivery query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("observer delivery rows should decode");
        rows.first()
            .and_then(|row| row.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("missing")
            .to_owned()
    }

    async fn scheduled_state(services: &Services, id: &str) -> String {
        let mut response = services
            .database
            .query("SELECT state FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id)")
            .bind(("id", id.to_owned()))
            .await
            .expect("scheduled row should be queryable")
            .check()
            .expect("scheduled row query should succeed");
        let rows: Vec<Value> = response.take(0).expect("scheduled rows should decode");
        rows.first()
            .and_then(|row| row.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("missing")
            .to_owned()
    }

    #[tokio::test]
    async fn concurrent_stable_outbox_emissions_retry_and_resolve_to_one_effect() {
        use super::run;
        use kernel::registry::Lane;

        let (services, _job_id) = services().await;
        services
            .database
            .query(
                r#"
                DEFINE API "/idd"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        fn::distime::emit(
                            'discord.message.create',
                            { channel: '12345678901234567', content: 'same effect' },
                            'concurrent-stable-key'
                        );
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("stable-key test API should be defined")
            .check()
            .expect("stable-key test API definition should succeed");

        let services = Arc::new(services);
        let first_services = services.clone();
        let second_services = services.clone();
        let (first, second) = tokio::join!(
            async move {
                run(
                    &first_services,
                    Lane::Interaction,
                    "/idd",
                    json!({}),
                    json!({}),
                )
                .await
            },
            async move {
                run(
                    &second_services,
                    Lane::Interaction,
                    "/idd",
                    json!({}),
                    json!({}),
                )
                .await
            }
        );
        assert!(
            first.is_ok(),
            "first concurrent invocation should commit: {first:?}"
        );
        assert!(
            second.is_ok(),
            "second concurrent invocation should resolve idempotently: {second:?}"
        );

        let mut response = services
            .database
            .query(
                "SELECT kind, payload, key FROM distime_outbox WHERE key = 'concurrent-stable-key'",
            )
            .await
            .expect("concurrent outbox row should be queryable")
            .check()
            .expect("concurrent outbox query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("concurrent outbox rows should decode");
        assert_eq!(
            rows.len(),
            1,
            "concurrent matching keys must create one effect"
        );
        assert_eq!(rows[0]["payload"]["content"], "same effect");
    }

    #[tokio::test]
    async fn committed_job_and_completion_marker_are_atomic() {
        let (services, id) = services().await;
        services
            .database
            .query(
                r#"
                DEFINE API "/test/job"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("test API should be defined")
            .check()
            .expect("test API definition should succeed");

        let outcome = run_job(&services, "/test/job", json!({}), json!({}), &id, 1)
            .await
            .expect("test job API should run");
        assert_eq!(outcome.verdict, kernel::outcome::Verdict::Commit);
        assert_eq!(scheduled_state(&services, &id).await, "done");
    }

    #[tokio::test]
    async fn stale_job_claim_cannot_commit_handler_writes_or_complete_new_claim() {
        let (services, id) = services().await;
        services
            .database
            .query("DEFINE TABLE stale_job_runs SCHEMALESS")
            .await
            .expect("stale-job test table should be defined")
            .check()
            .expect("stale-job test table should exist");
        services
            .database
            .query(
                r#"
                DEFINE API "/test/job-stale"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        CREATE stale_job_runs SET marker = "must-rollback";
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("stale job API should be defined")
            .check()
            .expect("stale job API definition should succeed");
        services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', $id) \
                 SET claim_generation = 2, lease_until = time::now() + 60s",
            )
            .bind(("id", id.clone()))
            .await
            .expect("new worker claim should supersede generation 1")
            .check()
            .expect("new worker claim should persist");

        let result = run_job(&services, "/test/job-stale", json!({}), json!({}), &id, 1).await;
        assert!(
            result.is_err(),
            "a superseded worker must not commit under an older claim generation"
        );

        let mut response = services
            .database
            .query("SELECT * FROM stale_job_runs")
            .await
            .expect("stale side-effect table should be queryable")
            .check()
            .expect("stale side-effect query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("stale side-effect rows should decode");
        assert!(
            rows.is_empty(),
            "the stale handler's application writes must roll back with its rejected completion marker"
        );

        let mut response = services
            .database
            .query("SELECT state, claim_generation FROM type::record('distime_scheduled', $id)")
            .bind(("id", id))
            .await
            .expect("scheduled claim should be queryable")
            .check()
            .expect("scheduled claim query should succeed");
        let rows: Vec<Value> = response.take(0).expect("scheduled claim should decode");
        assert_eq!(rows[0]["state"], "running");
        assert_eq!(rows[0]["claim_generation"], 2);
    }

    #[tokio::test]
    async fn expired_job_claim_cannot_commit_even_before_a_successor_claims_it() {
        let (services, id) = services().await;
        services
            .database
            .query("DEFINE TABLE expired_job_runs SCHEMALESS")
            .await
            .expect("expired-job table should be defined")
            .check()
            .expect("expired-job table should exist");
        services
            .database
            .query(
                r#"
                DEFINE API "/test/job-expired"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        CREATE expired_job_runs SET marker = "must-rollback";
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("expired job API should be defined")
            .check()
            .expect("expired job API definition should succeed");
        services
            .database
            .query(
                "UPDATE type::record('distime_scheduled', $id) \
                 SET lease_until = time::now() - 1s",
            )
            .bind(("id", id.clone()))
            .await
            .expect("current claim lease should expire")
            .check()
            .expect("current claim lease should update");

        let result = run_job(&services, "/test/job-expired", json!({}), json!({}), &id, 1).await;
        assert!(
            result.is_err(),
            "a worker whose lease expired cannot commit even before a successor claim arrives"
        );

        let mut response = services
            .database
            .query("SELECT * FROM expired_job_runs")
            .await
            .expect("expired-job side effects should be queryable")
            .check()
            .expect("expired-job side-effect query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("expired-job side effects should decode");
        assert!(rows.is_empty(), "expired worker writes must roll back");

        let mut response = services
            .database
            .query("SELECT state, claim_generation FROM type::record('distime_scheduled', $id)")
            .bind(("id", id))
            .await
            .expect("scheduled claim should be queryable")
            .check()
            .expect("scheduled claim query should succeed");
        let rows: Vec<Value> = response.take(0).expect("scheduled claim should decode");
        assert_eq!(rows[0]["state"], "running");
        assert_eq!(rows[0]["claim_generation"], 1);
    }

    #[tokio::test]
    async fn committed_event_and_delivery_marker_are_atomic() {
        let (services, _job_id) = services().await;
        let delivery = "event-commit";
        create_event_delivery(&services, delivery).await;
        services
            .database
            .query(
                r#"
                DEFINE API "/test/event"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("test event API should be defined")
            .check()
            .expect("test event API definition should succeed");

        let outcome = run_event(&services, "/test/event", json!({}), json!({}), delivery, 1)
            .await
            .expect("observer event API should run");
        assert_eq!(outcome.verdict, kernel::outcome::Verdict::Commit);
        assert_eq!(event_state(&services, delivery).await, "done");
    }

    #[tokio::test]
    async fn stale_event_claim_cannot_commit_or_mark_the_new_claim_done() {
        let (services, _job_id) = services().await;
        let delivery = "event-stale-owner";
        create_event_delivery(&services, delivery).await;
        services
            .database
            .query("UPDATE type::record('distime_event_deliveries', $id) SET claim_generation = 2")
            .bind(("id", delivery.to_owned()))
            .await
            .expect("newer claim should be written")
            .check()
            .expect("newer claim should persist");
        services
            .database
            .query("DEFINE TABLE IF NOT EXISTS stale_event_fence SCHEMALESS")
            .await
            .expect("stale-event side-effect table should be defined")
            .check()
            .expect("stale-event side-effect table should exist");
        services
            .database
            .query(
                r#"
                DEFINE API "/test/event"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        CREATE stale_event_fence SET marker = "handler-ran";
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("test event API should be defined")
            .check()
            .expect("test event API definition should succeed");

        assert!(
            run_event(&services, "/test/event", json!({}), json!({}), delivery, 1)
                .await
                .is_err(),
            "the stale owner's completion fence must abort its transaction"
        );
        assert_eq!(event_state(&services, delivery).await, "running");

        let mut response = services
            .database
            .query("SELECT * FROM stale_event_fence")
            .await
            .expect("stale handler side effects should be queryable")
            .check()
            .expect("stale handler side-effect query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("stale handler side-effect rows should decode");
        assert!(
            rows.is_empty(),
            "a stale transaction must not commit handler side effects"
        );
    }

    #[tokio::test]
    async fn rolled_back_event_is_completed_after_handler_transaction_is_cancelled() {
        let (services, _job_id) = services().await;
        let delivery = "event-rollback";
        create_event_delivery(&services, delivery).await;
        services
            .database
            .query(
                r#"
                DEFINE API "/test/event"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        {
                            status: 409,
                            body: { "$distime": "deny", "tx": "rollback", message: "not applicable" }
                        }
                    };
                "#,
            )
            .await
            .expect("rollback event API should be defined")
            .check()
            .expect("rollback event API definition should succeed");

        let outcome = run_event(&services, "/test/event", json!({}), json!({}), delivery, 1)
            .await
            .expect("rollback is a completed observer event outcome");
        assert_eq!(outcome.verdict, kernel::outcome::Verdict::Rollback);
        assert_eq!(event_state(&services, delivery).await, "done");
    }

    #[tokio::test]
    async fn rollback_job_is_completed_without_committing_handler_writes() {
        let (services, id) = services().await;
        services
            .database
            .query(
                r#"
                DEFINE API "/test/job"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        {
                            status: 409,
                            body: { "$distime": "deny", "tx": "rollback", message: "not applicable" }
                        }
                    };
                "#,
            )
            .await
            .expect("test API should be defined")
            .check()
            .expect("test API definition should succeed");

        let outcome = run_job(&services, "/test/job", json!({}), json!({}), &id, 1)
            .await
            .expect("rollback is a completed job outcome");
        assert_eq!(outcome.verdict, kernel::outcome::Verdict::Rollback);
        assert_eq!(scheduled_state(&services, &id).await, "done");
    }
}
