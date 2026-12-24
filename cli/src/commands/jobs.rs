use diagnostics::Result;
use serde_json::json;

use crate::{commands::status, components::ui};

#[derive(clap::Subcommand)]
pub enum Action {
    /// List jobs currently registered with the live scheduler
    List {
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(action: Option<Action>) -> Result<()> {
    match action.unwrap_or(Action::List { json: false }) {
        Action::List { json } => list(json).await,
    }
}

async fn list(json_output: bool) -> Result<()> {
    let snapshot = status::read_snapshot().await?;
    let runtime_status = snapshot["status"].as_str().unwrap_or("unknown");
    let jobs = snapshot["scheduler"]["jobs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let scheduler_running = snapshot["scheduler"]["running"].as_bool().unwrap_or(false);
    let jobs_total = snapshot["scheduler"]["jobs_total"]
        .as_u64()
        .unwrap_or(jobs.len() as u64);
    let jobs_truncated = snapshot["scheduler"]["jobs_truncated"]
        .as_bool()
        .unwrap_or(false);

    let report = json!({
        "status": runtime_status,
        "scheduler_running": scheduler_running,
        "snapshot_stale": snapshot["snapshot_stale"].as_bool(),
        "scheduler_stale": snapshot["scheduler_stale"].as_bool(),
        "scheduler_heartbeat_age_seconds": snapshot["scheduler_heartbeat_age_seconds"].as_u64(),
        "jobs_total": jobs_total,
        "jobs_truncated": jobs_truncated,
        "jobs": jobs,
    });
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule("scheduled jobs");
    if runtime_status == "not_running" {
        ui::warn("runtime is not running");
        ui::note("Start the bot with distime run to inspect its scheduled jobs.");
        return Ok(());
    }
    if runtime_status == "control_unavailable" {
        ui::warn("the runtime management endpoint is unavailable");
        ui::note(snapshot["message"].as_str().unwrap_or(
            "The runtime is starting, stopping, or its control endpoint is unavailable.",
        ));
        return Ok(());
    }
    if snapshot["snapshot_stale"] == true {
        ui::warn("the process snapshot is stale; showing the last published registrations");
    }
    if snapshot["scheduler_stale"] == true {
        ui::warn("the scheduler heartbeat is stale; the listed registrations may not be advancing");
    }
    let heartbeat_age = snapshot["scheduler_heartbeat_age_seconds"]
        .as_u64()
        .map(|age| format!("{age}s ago"))
        .unwrap_or_else(|| "unknown".into());
    if jobs_truncated {
        ui::warn(&format!(
            "showing {} of {jobs_total} registered jobs; the status snapshot is capped at 500 summaries",
            jobs.len()
        ));
    }
    ui::fields(&[
        (
            "scheduler",
            if scheduler_running {
                "running"
            } else {
                "stopped"
            },
        ),
        ("heartbeat", heartbeat_age.as_str()),
        ("registered jobs", &jobs_total.to_string()),
        ("summaries shown", &jobs.len().to_string()),
    ]);

    if jobs.is_empty() {
        ui::note("No scheduled jobs are currently registered.");
        return Ok(());
    }

    let mut rows = vec![vec![
        "System".to_string(),
        "Job".to_string(),
        "Kind".to_string(),
        "Next due".to_string(),
    ]];
    for job in &jobs {
        let next_due = job["next_due_in_seconds"]
            .as_u64()
            .map(|seconds| {
                if seconds == 0 {
                    "due".to_string()
                } else {
                    format!("{seconds}s")
                }
            })
            .unwrap_or_else(|| "unknown".into());
        rows.push(vec![
            job["system"].as_str().unwrap_or("unknown").to_string(),
            job["job"].as_str().unwrap_or("unknown").to_string(),
            job["kind"].as_str().unwrap_or("unknown").to_string(),
            next_due,
        ]);
    }
    ui::table(&rows);
    Ok(())
}
