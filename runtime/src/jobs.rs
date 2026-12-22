use serde_json::json;

use kernel::registry::Lane;

use crate::{invoke, outbound::dispatch_api_outcome};

/// The worker side of Work::Job. The durable instance is retired only after
/// the API transaction and all declared outbound effects complete successfully.
pub async fn handle_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    let result = run_job(system, job_name, raw_params).await;
    if let Some(id) = instance {
        let release = if result.is_ok() {
            match system
                .services
                .database
                .query(
                    "UPDATE type::record('scheduled', $id) SET state = 'done', completed_at = time::now()",
                )
                .bind(("id", id.to_string()))
                .await
                .and_then(|response| response.check())
            {
                Ok(_) => true,
                Err(error) => {
                    tracing::error!(
                        system = %system.name,
                        job = %job_name,
                        error = %error,
                        "failed to mark scheduled instance complete; keeping it in-flight until restart"
                    );
                    false
                }
            }
        } else {
            // The API transaction rolled back or delivery failed. Keep the
            // durable row pending so the reconciler can retry it.
            true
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

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
) -> diagnostics::Result<()> {
    let Some(route) = system.state.api_routes.jobs.get(job_name) else {
        tracing::warn!(
            system = %system.name,
            job = %job_name,
            "scheduled job template no longer exists; dropping instance"
        );
        return Ok(());
    };

    let params = manifest::params::bind_declared_params(&system.name, &route.params, &raw_params)?;
    let context = json!({
        "kind": "job",
        "job": job_name,
        "params": params,
        "fired_at": chrono::Utc::now().to_rfc3339(),
    });
    // The API transaction is the job's unit of work. It may already be
    // committed when a convenience response is sent, so a Discord HTTP error
    // must never cause the API handler to run a second time. Durable actions
    // belong in fn::distime::discord::* and are retried by the outbox worker.
    let outcome = invoke::run(
        &system.services,
        Lane::Job,
        &route.api,
        json!({ "ctx": context, "params": raw_params }),
    )
    .await?;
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
