use std::{collections::HashMap, sync::Arc, time::Duration};

use diagnostics::Result;
use kernel::registry::{SystemHandle, SystemState, SystemsRegistry, Work};
use manifest::project::SystemUnit;
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, mpsc},
    task,
    time::Instant,
};

use crate::Services;

#[derive(Clone)]
pub struct System {
    pub name: String,
    pub services: Arc<Services>,
    pub db: database::Connection,
    pub handle: SystemHandle,
    pub state: Arc<SystemState>,
    pub cooldowns: Arc<Mutex<HashMap<String, (Instant, Duration)>>>,
    pub registry: SystemsRegistry,
    pub last_component_cleanup: Arc<Mutex<Instant>>,
}

impl System {
    async fn do_work(&mut self, work: Work) {
        self.state = self.handle.state.read().await.clone();
        let lane = work.lane();
        let budget = lane.budget();

        let outcome = match work {
            Work::Interaction(payload) | Work::Autocomplete(payload) => {
                if interaction_age_ms(&payload).is_some_and(|age| age > 3_000) {
                    tracing::warn!(
                        system = %self.name,
                        lane = lane.as_str(),
                        "interaction waited past Discord's 3s deadline -- dropping it"
                    );
                    return;
                }

                match tokio::time::timeout(budget, crate::router::route(self, &payload)).await {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => {
                        tracing::error!(error = ?e, system = %self.name, "interaction failed");
                        (
                            "Something went wrong running that. The error was logged.",
                            Some(payload),
                        )
                    }
                    Err(_) => {
                        tracing::error!(system = %self.name, "interaction timed out after {budget:?}");
                        (
                            "This took longer than expected. The bug was logged.",
                            Some(payload),
                        )
                    }
                }
            }
            Work::Event { name, payload } => {
                match tokio::time::timeout(
                    budget,
                    crate::events::handle_event(self, &name, &payload),
                )
                .await
                {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => {
                        tracing::error!(error = ?e, system = %self.name, event = %name, "event failed")
                    }
                    Err(_) => {
                        tracing::error!(system = %self.name, event = %name, "event timed out after {budget:?}")
                    }
                }
                return;
            }
            Work::Job {
                name,
                params,
                instance,
            } => {
                let retry_instance = instance.clone();
                match tokio::time::timeout(
                    budget,
                    crate::jobs::handle_job(self, &name, params, instance.as_deref()),
                )
                .await
                {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => {
                        tracing::error!(error = ?e, system = %self.name, job = %name, "job failed")
                    }
                    Err(_) => {
                        tracing::error!(system = %self.name, job = %name, "job timed out after {budget:?}");
                        if let Some(id) = retry_instance.as_deref() {
                            let error = diagnostics::Error::job(
                                self.name.clone(),
                                name.clone(),
                                format!("job timed out after {budget:?}"),
                                "the durable one-shot will be retried with backoff unless its transaction already committed",
                            );
                            match crate::jobs::record_job_failure(self, &name, id, &error).await {
                                Ok(()) => {
                                    let _ = self
                                        .services
                                        .scheduler
                                        .send(kernel::scheduler::ScheduleMsg::CompleteOnce {
                                            id: id.to_owned(),
                                        })
                                        .await;
                                }
                                Err(error) => tracing::error!(
                                    system = %self.name,
                                    job = %name,
                                    instance = %id,
                                    %error,
                                    "could not recover timed-out durable job; keeping its in-flight marker"
                                ),
                            }
                        }
                    }
                }
                return;
            }
        };

        if let (notice, Some(payload)) = outcome {
            self.report_interaction_failure(&payload, notice).await;
        }
    }

    async fn report_interaction_failure(&self, payload: &Value, notice: &str) {
        // A fresh Core doesn't know whether the interaction was already deferred.
        // Try editing @original first; if that fails, fall back to a callback.
        let edited = async {
            let app_id = payload["application_id"].as_str()?;
            let token = payload["token"].as_str()?;
            let path = format!("/webhooks/{app_id}/{token}/messages/@original");
            self.services
                .client
                .call(
                    discord::http::Method::Patch,
                    &path,
                    Some(&json!({ "content": notice })),
                    false,
                )
                .await
                .ok()
        }
        .await;
        if edited.is_some() {
            return;
        }

        match discord::interaction::Core::new(self.services.client.clone(), payload) {
            Ok(core) => core.report_error(notice).await,
            Err(e) => tracing::error!(
                error = %e,
                system = %self.name,
                "cannot report the failure: interaction payload is unusable"
            ),
        }
    }
}

/// How long a worker may spend finishing QUEUED work after a stop request.
/// The item already running finishes first (up to its own watchdog: 15s
/// interactions, 30s jobs), so the worst case is watchdog + this -- comfortably
/// inside systemd's default TimeoutStopSec of 90s.
const DRAIN_BUDGET: Duration = Duration::from_secs(10);

async fn run_one(system: &mut System, work: Work) {
    use futures_util::FutureExt;

    // Preserve the durable one-shot identity before moving the work into the
    // handler. A panic must not strand its scheduler in-flight key forever.
    let durable_job = match &work {
        Work::Job {
            name,
            instance: Some(instance),
            ..
        } => Some((name.clone(), instance.clone())),
        _ => None,
    };

    if std::panic::AssertUnwindSafe(system.do_work(work))
        .catch_unwind()
        .await
        .is_err()
    {
        tracing::error!(
            system = %system.name,
            "worker survived a panic while handling a work item -- this is an engine bug"
        );

        if let Some((job, instance)) = durable_job {
            let error = diagnostics::Error::job(
                system.name.clone(),
                job.clone(),
                "job handler panicked",
                "the runtime will retry the durable one-shot unless its API transaction already committed",
            );
            match crate::jobs::record_job_failure(system, &job, &instance, &error).await {
                Ok(()) => {
                    let _ = system
                        .services
                        .scheduler
                        .send(kernel::scheduler::ScheduleMsg::CompleteOnce { id: instance })
                        .await;
                }
                Err(error) => tracing::error!(
                    system = %system.name,
                    job = %job,
                    instance = %instance,
                    %error,
                    "could not recover durable job after worker panic; leaving it in-flight until restart"
                ),
            }
        }
    }
}

pub fn spawn_workers(
    system: System,
    receivers: [mpsc::Receiver<Work>; 4],
    stop: tokio::sync::watch::Receiver<bool>,
) -> Vec<task::JoinHandle<()>> {
    let mut out = Vec::new();
    for (i, rx) in receivers.into_iter().enumerate() {
        let lane = kernel::registry::Lane::ALL[i];
        let n = lane.concurrency();
        if n == 1 {
            out.push(spawn_lane_worker(system.clone(), rx, lane, stop.clone()));
        } else {
            // One queue, N drainers. The channel stays the backpressure;
            // concurrency is bounded by the worker count, never by spawn.
            let shared = Arc::new(Mutex::new(rx));
            for _ in 0..n {
                out.push(spawn_shared_worker(
                    system.clone(),
                    shared.clone(),
                    lane,
                    stop.clone(),
                ));
            }
        }
    }
    out
}

/// A concurrent lane worker. The lock guards ONLY the receive -- never the
/// handler -- so N workers genuinely run N handlers. At most one worker
/// waits on recv at a time; the rest are executing.
fn spawn_shared_worker(
    mut system: System,
    rx: Arc<Mutex<mpsc::Receiver<Work>>>,
    lane: kernel::registry::Lane,
    stop: tokio::sync::watch::Receiver<bool>,
) -> task::JoinHandle<()> {
    let name = system.name.clone();
    task::spawn(async move {
        loop {
            let work = {
                let mut guard = rx.lock().await;
                tokio::select! {
                    _ = kernel::shutdown::wait(stop.clone()) => None,
                    work = guard.recv() => work,
                }
            };
            let Some(work) = work else {
                let deadline = Instant::now() + DRAIN_BUDGET;
                let mut drained = 0usize;
                while Instant::now() < deadline {
                    let next = rx.lock().await.try_recv();
                    match next {
                        Ok(work) => {
                            run_one(&mut system, work).await;
                            drained += 1;
                        }
                        Err(_) => break,
                    }
                }
                let abandoned = {
                    let mut guard = rx.lock().await;
                    let left = guard.len();
                    guard.close();
                    left
                };
                if abandoned > 0 {
                    tracing::warn!(system = %name, lane = lane.as_str(), abandoned,
                        "queued work dropped");
                }
                tracing::info!(system = %name, lane = lane.as_str(), drained,
                    "lane worker stopped");
                break;
            };
            run_one(&mut system, work).await;
        }
    })
}

/// The sequential lane worker: events, jobs, autocomplete. Order survives
/// because exactly one task drains this queue.
fn spawn_lane_worker(
    mut system: System,
    mut rx: mpsc::Receiver<Work>,
    lane: kernel::registry::Lane,
    stop: tokio::sync::watch::Receiver<bool>,
) -> task::JoinHandle<()> {
    let name = system.name.clone();
    task::spawn(async move {
        loop {
            tokio::select! {
                work = rx.recv() => match work {
                    Some(work) => run_one(&mut system, work).await,
                    None => break,
                },
                _ = kernel::shutdown::wait(stop.clone()) => {
                    let deadline = Instant::now() + DRAIN_BUDGET;
                    let mut drained = 0usize;
                    while Instant::now() < deadline {
                        match rx.try_recv() {
                            Ok(work) => { run_one(&mut system, work).await; drained += 1; }
                            Err(_) => break,
                        }
                    }
                    let abandoned = rx.len();
                    rx.close();
                    if abandoned > 0 {
                        tracing::warn!(system = %name, lane = lane.as_str(), abandoned, "queued work dropped");
                    }
                    tracing::info!(system = %name, lane = lane.as_str(), drained, "lane stopped");
                    break;
                }
            }
        }
    })
}

pub struct BuildEnv<'a> {
    pub services: &'a Arc<Services>,
    pub registry: &'a SystemsRegistry,
}

pub async fn build_system(
    env: &BuildEnv<'_>,
    unit: &SystemUnit,
) -> Result<(System, [mpsc::Receiver<Work>; 4])> {
    // All systems execute against the same selected project database.
    let system_db = env.services.database.clone();

    let state = Arc::new(SystemState {
        routes: unit.routes.clone(),
        api_routes: unit.api_routes.clone(),
        commands: unit.commands.clone(),
        assets: unit.assets.clone(),
    });
    let (handle, receivers) = SystemHandle::channel(state.clone());

    Ok((
        System {
            name: unit.name.clone(),
            services: env.services.clone(),
            db: system_db,
            handle,
            state,
            cooldowns: Arc::new(Mutex::new(HashMap::new())),
            registry: env.registry.clone(),
            last_component_cleanup: Arc::new(Mutex::new(Instant::now())),
        },
        receivers,
    ))
}

/// A Discord snowflake carries its creation time. Past three seconds the
/// initial response is gone, so running the handler only burns a lane slot
/// and risks side effects the user will retry.
fn interaction_age_ms(payload: &Value) -> Option<u64> {
    let id: u64 = payload["id"].as_str()?.parse().ok()?;
    let created = (id >> 22) + 1_420_070_400_000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some(now.saturating_sub(created))
}
