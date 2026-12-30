use serde_json::json;

use kernel::registry::Lane;

use crate::{invoke, outbound::dispatch_api_outcome};

const MAX_JOB_ATTEMPTS: u64 = 12;
const MAX_JOB_ERROR_CHARS: usize = 2048;

fn retry_delay(attempt: u64) -> u64 {
    let exponent = attempt.saturating_sub(1).min(10) as u32;
    5_u64.saturating_mul(1_u64 << exponent).min(3_600)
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
                 available_at = type::datetime($available_at), last_error = $last_error RETURN AFTER",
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
        return Err(format!("scheduled instance '{id}' no longer exists"));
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

/// The worker side of Work::Job. A durable one-shot is completed atomically
/// with the API transaction in invoke::run_job; failed invocations get a
/// persisted retry deadline before the scheduler releases its in-flight key.
pub async fn handle_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    let result = run_job(system, job_name, raw_params, instance).await;
    if let Some(id) = instance {
        let release = if result.is_ok() {
            true
        } else {
            match record_job_failure(system, job_name, id, result.as_ref().unwrap_err()).await {
                Ok(()) => true,
                Err(error) => {
                    tracing::error!(
                        system = %system.name,
                        job = %job_name,
                        instance = %id,
                        error = %error,
                        "could not persist scheduled job retry metadata; leaving it in-flight until restart"
                    );
                    false
                }
            }
        };

        if release {
            let _ = system
                .services
                .scheduler
                .send(kernel::scheduler::ScheduleMsg::CompleteOnce { id: id.to_string() })
                .await;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{MAX_JOB_ATTEMPTS, retry_delay};

    #[test]
    fn job_retry_backoff_is_exponential_and_capped() {
        assert_eq!(retry_delay(1), 5);
        assert_eq!(retry_delay(2), 10);
        assert_eq!(retry_delay(12), 3_600);
        assert_eq!(MAX_JOB_ATTEMPTS, 12);
    }
}

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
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
    if route.capabilities.contains(&manifest::types::JobCapability::DiscordGuildInvitesRead) {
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
    let context = crate::context::job(
        job_metadata,
        &system.name,
        &api,
        &system.services.guild_id,
    );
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
