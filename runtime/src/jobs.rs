use serde_json::json;

/// The worker side of Work::Job: mirrors handle_event.
pub async fn handle_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
    instance: Option<&str>,
) -> diagnostics::Result<()> {
    let outcome = run_job(system, job_name, raw_params).await;
    // A completed run retires the promise. A hard failure does not: the row
    // survives and the instance re-arms at boot.
    if outcome.is_ok()
        && let Some(id) = instance
        && let Err(e) = system
            .db
            .query("DELETE FROM scheduled WHERE id = type::record('scheduled', $id)")
            .bind(("id", id.to_string()))
            .await
    {
        tracing::error!(system = %system.name, job = %job_name, error = %e,
            "failed to retire the scheduled row -- it will fire again after a restart");
    }
    outcome
}

async fn run_job(
    system: &crate::system::System,
    job_name: &str,
    raw_params: serde_json::Value,
) -> diagnostics::Result<()> {
    let Some(route) = system.state.routes.jobs.get(job_name) else {
        // Deleted by a reload while an instance was pending: a promise
        // whose recipient no longer exists gets dropped with a warning.
        tracing::warn!(
            system = %&system.name,
            job = %job_name,
            "job template no longer exists -- dropping instance"
        );
        return Ok(());
    };
    tracing::info!(system = %&system.name, job = %job_name, "job pipeline starting");
    let params = manifest::params::bind_declared_params(&system.name, &route.params, &raw_params)?;
    let base_ctx = json!({
        "kind": "job",
        "job": job_name,
        "params": params,
        "fired_at": chrono::Utc::now().to_rfc3339(),
    });
    // Jobs have no interaction; remote steps that ask for context bindings
    // get honest emptiness.
    let synthesized = json!({});
    let empty = serde_json::Map::new();
    let mut outcome = kernel::outcome::run_pipeline_traced(
        &system.name,
        "job",
        &route.steps,
        &base_ctx,
        &synthesized,
        &empty,
        &system.db,
        &system.registry,
        None,
    )
    .await?;
    if let Some(e) = &outcome.error {
        tracing::error!(system = %&system.name, job = %job_name, error = %e, "job pipeline halted with error");
        return Ok(());
    }
    let schedules = std::mem::take(&mut outcome.schedules);
    if !schedules.is_empty()
        && let Err(e) = crate::register_instances(
            &system.registry,
            &system.services.scheduler,
            &system.services.database,
            schedules,
        )
        .await
    {
        tracing::error!(system = %&system.name, job = %job_name, error = %e, "job failed to register scheduled instances");
    }
    if !outcome.result.is_null() {
        crate::outbound::send_outbound(system, outcome.result, &outcome.data).await?;
    }
    Ok(())
}
