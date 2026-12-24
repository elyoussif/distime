use std::{collections::HashSet, sync::Arc, time::Duration};

use crate::{
    registry::{SystemsRegistry, Work, enqueue},
    shutdown::wait,
};
use serde_json::{Map, Value};
use tokio::{
    sync::{RwLock, mpsc},
    time::Instant,
};

/// Re-evaluation ceiling: even with nothing due, the loop wakes at least
/// this often, which keeps suspend/clock-drift self-healing.
const REEVALUATE_EVERY: Duration = Duration::from_secs(60);

const RETRY_EVERY: Duration = Duration::from_secs(5);
const STATUS_HEARTBEAT_EVERY: Duration = Duration::from_secs(5);
const MAX_PUBLISHED_JOB_SUMMARIES: usize = 500;

/// One scheduled thing. Recurring entries re-arm after every fire;
/// one-shots remove themselves.
pub enum Spec {
    Recurring(cron::Schedule),
    Once {
        at: Instant,
        params: Value,
        id: Option<String>,
    },
}

/// Control-plane messages for the scheduler task. Registration is rare
/// (boot, reload, a handler scheduling something), so a small bounded
/// channel is plenty.
pub enum ScheduleMsg {
    Add {
        system: String,
        job: String,
        spec: Box<Spec>,
    },
    /// Removes the system's RECURRING entry for this job. One-shot
    /// instances are promises already made and survive reloads.
    RemoveRecurring { system: String, job: String },
    /// A durable one-shot was retired from the database after successful work.
    CompleteOnce { id: String },
}

struct Entry {
    system: String,
    job: String,
    spec: Spec,
    next: Instant,
}

/// Descriptive scheduler state published to the local management endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledJobSnapshot {
    pub system: String,
    pub job: String,
    pub kind: &'static str,
    pub next_due_in_seconds: u64,
}

/// Small live snapshot for `distime status`; this is descriptive state only.
#[derive(Clone, Debug, Default)]
pub struct SchedulerSnapshot {
    pub running: bool,
    pub scheduled: usize,
    pub recurring: usize,
    pub one_shot: usize,
    pub next_due_in_seconds: Option<u64>,
    pub last_heartbeat: Option<Instant>,
    pub jobs_truncated: bool,
    pub jobs: Vec<ScheduledJobSnapshot>,
}

pub type SchedulerStatus = Arc<RwLock<SchedulerSnapshot>>;

async fn publish_status(status: &SchedulerStatus, entries: &[Entry], running: bool) {
    let recurring = entries
        .iter()
        .filter(|entry| matches!(&entry.spec, Spec::Recurring(_)))
        .count();
    let one_shot = entries.len().saturating_sub(recurring);
    let now = Instant::now();
    let next_due_in_seconds = entries
        .iter()
        .map(|entry| entry.next.saturating_duration_since(now).as_secs())
        .min();
    let mut ordered_entries: Vec<_> = entries.iter().collect();
    ordered_entries.sort_by(|left, right| {
        let left_kind = if matches!(&left.spec, Spec::Recurring(_)) {
            "recurring"
        } else {
            "one_shot"
        };
        let right_kind = if matches!(&right.spec, Spec::Recurring(_)) {
            "recurring"
        } else {
            "one_shot"
        };
        left.system
            .cmp(&right.system)
            .then_with(|| left.job.cmp(&right.job))
            .then_with(|| left_kind.cmp(right_kind))
    });
    let jobs_truncated = ordered_entries.len() > MAX_PUBLISHED_JOB_SUMMARIES;
    let jobs = ordered_entries
        .into_iter()
        .take(MAX_PUBLISHED_JOB_SUMMARIES)
        .map(|entry| ScheduledJobSnapshot {
            system: entry.system.clone(),
            job: entry.job.clone(),
            kind: if matches!(&entry.spec, Spec::Recurring(_)) {
                "recurring"
            } else {
                "one_shot"
            },
            next_due_in_seconds: entry.next.saturating_duration_since(now).as_secs(),
        })
        .collect();
    *status.write().await = SchedulerSnapshot {
        running,
        scheduled: entries.len(),
        recurring,
        one_shot,
        next_due_in_seconds,
        last_heartbeat: Some(now),
        jobs_truncated,
        jobs,
    };
}

/// The next fire of a recurring spec, as a tokio Instant.
fn next_instant(schedule: &cron::Schedule) -> Option<Instant> {
    let next = schedule.upcoming(chrono::Utc).next()?;
    let delta = (next - chrono::Utc::now())
        .to_std()
        .unwrap_or(Duration::ZERO);
    Some(Instant::now() + delta)
}

/// The whole scheduler: sleep until the earliest deadline, fire whatever
/// is due, re-arm recurring entries, and wake early on registrations.
pub async fn scheduler_task(
    mut rx: mpsc::Receiver<ScheduleMsg>,
    registry: SystemsRegistry,
    stop: tokio::sync::watch::Receiver<bool>,
    status: SchedulerStatus,
) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut in_flight_once = HashSet::new();
    publish_status(&status, &entries, true).await;
    loop {
        let now = Instant::now();
        let deadline = entries
            .iter()
            .map(|e| e.next)
            .min()
            .unwrap_or(now + REEVALUATE_EVERY)
            .min(now + REEVALUATE_EVERY)
            .min(now + STATUS_HEARTBEAT_EVERY);

        tokio::select! {
        _ = wait(stop.clone()) => {
            report_pending(&entries);
            publish_status(&status, &entries, false).await;
            return;
        }
        msg = rx.recv() => match msg {
            Some(msg) => {
                apply_msg(msg, &mut entries, &mut in_flight_once);
                publish_status(&status, &entries, true).await;
            }
            None => {
                publish_status(&status, &entries, false).await;
                return;
            }
        },
        _ = tokio::time::sleep_until(deadline) => {
            let now = Instant::now();
            let mut i = 0;
            while i < entries.len() {
                if entries[i].next > now { i += 1; continue; }
                let entry = entries.swap_remove(i);
                if fire(&registry, &entry).await {
                    if let Spec::Once { id: Some(id), .. } = &entry.spec {
                        in_flight_once.insert(id.clone());
                    }
                    let next = match &entry.spec {
                        Spec::Recurring(schedule) => next_instant(schedule),
                        Spec::Once { .. } => None,
                    };
                    if let Some(next) = next { entries.push(Entry { next, ..entry }); }
                } else {
                    entries.push(Entry { next: Instant::now() + RETRY_EVERY, ..entry });
                }
            }
            // Monotonic time does not advance through a suspend; wall time does.
            // Re-anchor the survivors, but only ever PULL a deadline earlier --
            // pushing one out would silently skip a fire.
            for entry in entries.iter_mut() {
                if let Spec::Recurring(schedule) = &entry.spec
                    && let Some(next) = next_instant(schedule)
                    && next < entry.next
                {
                    entry.next = next;
                }
            }
            publish_status(&status, &entries, true).await;
        }        }
    }
}

/// The promise made when one-shots went in-memory: they may be lost, but
/// never silently. This is the receipt.
fn report_pending(entries: &[Entry]) {
    let once = entries
        .iter()
        .filter(|e| matches!(e.spec, Spec::Once { .. }))
        .count();
    tracing::info!(
        once,
        recurring = entries.len() - once,
        "scheduler stopped -- persisted one-shots re-arm at boot"
    );
}

fn apply_msg(msg: ScheduleMsg, entries: &mut Vec<Entry>, in_flight_once: &mut HashSet<String>) {
    match msg {
        ScheduleMsg::Add { system, job, spec } => {
            let duplicate_once = match &*spec {
                Spec::Once { id: Some(id), .. } => {
                    in_flight_once.contains(id)
                        || entries.iter().any(|entry| {
                            matches!(&entry.spec, Spec::Once { id: Some(existing), .. } if existing == id)
                        })
                }
                _ => false,
            };
            if duplicate_once {
                return;
            }
            let next = match &*spec {
                Spec::Recurring(schedule) => next_instant(schedule),
                Spec::Once { at, .. } => Some(*at),
            };
            if let Some(next) = next {
                entries.push(Entry {
                    system,
                    job,
                    spec: *spec,
                    next,
                });
            }
        }
        ScheduleMsg::RemoveRecurring { system, job } => {
            entries.retain(|entry| {
                !(entry.system == system
                    && entry.job == job
                    && matches!(entry.spec, Spec::Recurring(_)))
            });
        }
        ScheduleMsg::CompleteOnce { id } => {
            in_flight_once.remove(&id);
        }
    }
}

/// The work is queued; the promise is retired by the WORKER after the
/// pipeline finishes. A crash anywhere before that leaves the row intact,
/// so the instance re-fires at boot. Handlers should be idempotent.
async fn fire(registry: &SystemsRegistry, entry: &Entry) -> bool {
    tracing::info!(system = %entry.system, job = %entry.job, "job firing");
    let (params, instance) = match &entry.spec {
        Spec::Recurring(_) => (Value::Object(Map::new()), None),
        Spec::Once { params, id, .. } => (params.clone(), id.clone()),
    };
    let table = registry.read().await;
    match table.get(&entry.system) {
        Some(handle) => enqueue(
            &entry.system,
            handle,
            Work::Job {
                name: entry.job.clone(),
                params,
                instance,
            },
        ),
        None => {
            tracing::warn!(system = %entry.system, job = %entry.job,
                "job fired but its system is gone");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, ScheduleMsg, SchedulerSnapshot, Spec, apply_msg, publish_status};
    use std::collections::HashSet;
    use std::sync::Arc;
    use tokio::{sync::RwLock, time::Instant};

    #[test]
    fn persisted_once_instances_are_deduplicated_until_completion() {
        let now = Instant::now();
        let mut entries = Vec::new();
        let mut in_flight = HashSet::new();
        let message = || ScheduleMsg::Add {
            system: "economy".into(),
            job: "settle".into(),
            spec: Box::new(Spec::Once {
                at: now,
                params: serde_json::json!({"account": "a"}),
                id: Some("scheduled-1".into()),
            }),
        };

        apply_msg(message(), &mut entries, &mut in_flight);
        apply_msg(message(), &mut entries, &mut in_flight);
        assert_eq!(entries.len(), 1);

        let entry = entries.pop().expect("one-shot should be present");
        if let Spec::Once { id: Some(id), .. } = entry.spec {
            in_flight.insert(id);
        }
        apply_msg(message(), &mut entries, &mut in_flight);
        assert!(entries.is_empty());

        apply_msg(
            ScheduleMsg::CompleteOnce {
                id: "scheduled-1".into(),
            },
            &mut entries,
            &mut in_flight,
        );
        apply_msg(message(), &mut entries, &mut in_flight);
        assert_eq!(entries.len(), 1);
    }

    #[tokio::test]
    async fn published_job_summaries_are_bounded_with_an_explicit_total() {
        let now = Instant::now();
        let entries: Vec<_> = (0..510)
            .map(|index| Entry {
                system: "economy".into(),
                job: format!("job-{index:04}"),
                spec: Spec::Once {
                    at: now,
                    params: serde_json::json!({"private": "not published"}),
                    id: Some(format!("instance-{index}")),
                },
                next: now,
            })
            .collect();
        let status = Arc::new(RwLock::new(SchedulerSnapshot::default()));

        publish_status(&status, &entries, true).await;

        let snapshot = status.read().await;
        assert_eq!(snapshot.scheduled, 510);
        assert!(snapshot.jobs_truncated);
        assert_eq!(snapshot.jobs.len(), 500);
        assert_eq!(
            snapshot.jobs.first().map(|job| job.job.as_str()),
            Some("job-0000")
        );
        assert_eq!(
            snapshot.jobs.last().map(|job| job.job.as_str()),
            Some("job-0499")
        );
        assert!(snapshot.jobs.iter().all(|job| job.kind == "one_shot"));
    }

    #[tokio::test]
    async fn published_jobs_are_sorted_and_omit_one_shot_payloads() {
        let now = Instant::now();
        let schedule: cron::Schedule = "0 0 0 * * * *"
            .parse()
            .expect("cron expression should be valid");
        let entries = vec![
            Entry {
                system: "zeta".into(),
                job: "remind".into(),
                spec: Spec::Recurring(schedule),
                next: now,
            },
            Entry {
                system: "alpha".into(),
                job: "cleanup".into(),
                spec: Spec::Once {
                    at: now,
                    params: serde_json::json!({"private": "not part of the snapshot"}),
                    id: Some("internal-instance".into()),
                },
                next: now,
            },
            Entry {
                system: "alpha".into(),
                job: "archive".into(),
                spec: Spec::Recurring(
                    "0 0 0 * * * *"
                        .parse()
                        .expect("cron expression should be valid"),
                ),
                next: now,
            },
        ];
        let status = Arc::new(RwLock::new(SchedulerSnapshot::default()));

        publish_status(&status, &entries, true).await;

        let snapshot = status.read().await;
        assert_eq!(snapshot.jobs.len(), 3);
        assert_eq!(
            (
                snapshot.jobs[0].system.as_str(),
                snapshot.jobs[0].job.as_str(),
                snapshot.jobs[0].kind
            ),
            ("alpha", "archive", "recurring")
        );
        assert_eq!(
            (
                snapshot.jobs[1].system.as_str(),
                snapshot.jobs[1].job.as_str(),
                snapshot.jobs[1].kind
            ),
            ("alpha", "cleanup", "one_shot")
        );
        assert_eq!(snapshot.jobs[2].system, "zeta");
        assert_eq!(snapshot.jobs[0].next_due_in_seconds, 0);
    }
}
