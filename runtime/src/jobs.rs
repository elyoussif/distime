use serde_json::json;

use futures_util::FutureExt;
use kernel::registry::Lane;

use crate::{invoke, outbound::dispatch_api_outcome};

const MAX_JOB_ATTEMPTS: u64 = 12;
const MAX_JOB_ERROR_CHARS: usize = 2048;
const JOB_CLAIM_LEASE_SECONDS: u64 = 60;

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
        .query(
            "UPDATE type::record('distime_scheduled', $id) \\
             SET state = 'running', \\
                 attempts = (attempts ?? 0) + 1, \\
                 claim_generation = (claim_generation ?? 0) + 1, \\
                 lease_until = time::now() + 60s \\
             WHERE (state IS NONE OR state = 'pending' OR \\
                    (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \\
               AND (at IS NONE OR at <= time::now()) \\
               AND (available_at IS NONE OR available_at <= time::now()) \\
               AND (attempts IS NONE OR attempts < $max_attempts) \\
             RETURN AFTER",
        )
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
            "UPDATE type::record('distime_scheduled', $id) \\
             SET state = 'dead', completed_at = time::now(), lease_until = NONE, \\
                 last_error = (last_error ?? 'scheduled job exhausted its attempt limit') \\
             WHERE (state IS NONE OR state = 'pending' OR \\
                    (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \\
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
            "SELECT state, attempts, claim_generation FROM distime_scheduled \\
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
            "UPDATE type::record('distime_scheduled', $id) \\
             SET state = $state, lease_until = NONE, \\
                 available_at = type::datetime($available_at), last_error = $last_error \\
             WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER",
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
) -> diagnostics::Result<()> {
    let execution = std::panic::AssertUnwindSafe(tokio::time::timeout(
        Lane::Job.budget(),
        run_job(system, job_name, raw_params, claim),
    ))
    .catch_unwind()
    .await;

    match execution {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(diagnostics::Error::job(
            system.name.clone(),
            job_name.to_owned(),
            format!("job timed out after {:?}", Lane::Job.budget()),
            "the durable one-shot will be retried after its claim lease expires unless its API transaction already committed",
        )),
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
    let generation = if let Some(id) = instance {
        match claim_job_attempt(system, job_name, id).await {
            Ok(Some(generation)) => Some(generation),
            Ok(None) => {
                release_job(system, id).await;
                return Ok(());
            }
            Err(error) => {
                release_job(system, id).await;
                return Err(error);
            }
        }
    } else {
        None
    };

    let claim = instance.zip(generation);
    let result = execute_job(system, job_name, raw_params, claim).await;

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

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    claim: Option<(&str, u64)>,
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
        if let Some((instance, generation)) = claim {
            let mut response = system
                .services
                .database
                .query(
                    "UPDATE type::record('distime_scheduled', $id) \\
                     SET state = 'done', completed_at = time::now(), lease_until = NONE \\
                     WHERE state = 'running' AND claim_generation = $generation RETURN AFTER",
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
    let outcome = if let Some((instance, generation)) = claim {
        invoke::run_job(&system.services, &api, body, context, instance, generation).await?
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
