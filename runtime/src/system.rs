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
            Work::Interaction(payload, permit) | Work::Autocomplete(payload, permit) => {
                // Keep the admission slot for the entire handler lifetime so
                // the dispatcher never queues more interactions than there
                // are workers capable of starting them immediately.
                let _admission = permit;
                if interaction_age_ms(&payload).is_some_and(|age| age >= 3_000) {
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
            Work::Event {
                name,
                payload,
                delivery_id,
                claim_generation,
            } => {
                let result = tokio::time::timeout(
                    budget,
                    crate::events::handle_event(
                        self,
                        &name,
                        &payload,
                        delivery_id.as_deref(),
                        claim_generation,
                    ),
                )
                .await;
                let failure = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => {
                        tracing::error!(error = ?error, system = %self.name, event = %name, "event failed");
                        Some(error.to_string())
                    }
                    Err(_) => {
                        let message = format!("event timed out after {budget:?}");
                        tracing::error!(system = %self.name, event = %name, "{message}");
                        Some(message)
                    }
                };
                if let (Some(id), Some(generation), Some(error)) =
                    (delivery_id.as_deref(), claim_generation, failure)
                    && let Err(error) = crate::events::record_event_failure(
                        &self.services.database,
                        id,
                        generation,
                        &error,
                    )
                    .await
                {
                    tracing::error!(system = %self.name, event = %name, delivery = %id, %error, "could not persist observer event retry");
                }
                return;
            }
            Work::Job {
                name,
                params,
                instance,
            } => {
                match tokio::time::timeout(
                    budget,
                    crate::jobs::handle_job(self, &name, params, instance.as_deref()),
                )
                .await
                {
                    Ok(Ok(())) => return,
                    Ok(Err(error)) => tracing::error!(
                        error = ?error,
                        system = %self.name,
                        job = %name,
                        "job failed"
                    ),
                    Err(_) => {
                        tracing::error!(
                            system = %self.name,
                            job = %name,
                            "job worker timed out after {budget:?}; the durable claim lease will permit recovery"
                        );
                        if let Some(id) = instance.as_deref() {
                            if let Err(error) = self
                                .services
                                .scheduler
                                .send(kernel::scheduler::ScheduleMsg::CompleteOnce {
                                    id: id.to_owned(),
                                })
                                .await
                            {
                                tracing::warn!(
                                    system = %self.name,
                                    job = %name,
                                    instance = %id,
                                    %error,
                                    "could not release the local scheduler marker after job timeout"
                                );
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
        // The interaction Core in the worker was dropped with the failed route.
        // Reconstructing it starts in Fresh state, so only routes that actually
        // deferred should first attempt to edit @original.
        let edited = if !interaction_has_deferred(&self.state, payload) {
            None
        } else {
            async {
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
            .await
        };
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

    // Preserve the durable one-shot identity so an unexpected panic outside
    // the guarded job pipeline can release local deduplication. Its database
    // lease remains authoritative and will allow safe recovery after expiry.
    let durable_job = match &work {
        Work::Job {
            instance: Some(instance),
            ..
        } => Some(instance.clone()),
        _ => None,
    };
    let durable_event = match &work {
        Work::Event {
            delivery_id: Some(id),
            claim_generation: Some(generation),
            ..
        } => Some((id.clone(), *generation)),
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

        if let Some((id, generation)) = durable_event
            && let Err(error) = crate::events::record_event_failure(
                &system.services.database,
                &id,
                generation,
                "event handler panicked",
            )
            .await
        {
            tracing::error!(system = %system.name, delivery = %id, %error, "could not recover observer event after worker panic");
        }

        if let Some(instance) = durable_job {
            let _ = system
                .services
                .scheduler
                .send(kernel::scheduler::ScheduleMsg::CompleteOnce {
                    id: instance.clone(),
                })
                .await;
            tracing::warn!(
                system = %system.name,
                instance = %instance,
                "job worker panicked outside its guarded execution; the durable claim lease will recover it"
            );
        }
    }
}

const WORKER_RESTART_BASE: Duration = Duration::from_millis(100);
const WORKER_RESTART_MAX: Duration = Duration::from_secs(5);

fn worker_restart_delay(failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(6);
    (WORKER_RESTART_BASE * 2u32.pow(exponent)).min(WORKER_RESTART_MAX)
}

/// Keep one worker slot alive across unexpected returns and panics. The
/// receiver is retained by the supervisor, so a crashed drainer can be
/// replaced without losing the lane queue.
fn supervise_worker<F>(
    name: String,
    lane: kernel::registry::Lane,
    rx: Arc<Mutex<mpsc::Receiver<Work>>>,
    stop: tokio::sync::watch::Receiver<bool>,
    restarts: Arc<std::sync::atomic::AtomicU64>,
    mut spawn_once: F,
) -> task::JoinHandle<()>
where
    F: FnMut() -> task::JoinHandle<()> + Send + 'static,
{
    task::spawn(async move {
        let mut failures = 0u32;
        loop {
            if *stop.borrow() {
                return;
            }

            let result = spawn_once().await;
            if *stop.borrow() || rx.lock().await.is_closed() {
                return;
            }

            failures = failures.saturating_add(1);
            let total = restarts.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            match result {
                Ok(()) => tracing::error!(
                    system = %name,
                    lane = lane.as_str(),
                    restarts = total,
                    "worker exited before shutdown; replacing its slot"
                ),
                Err(error) => tracing::error!(
                    system = %name,
                    lane = lane.as_str(),
                    restarts = total,
                    %error,
                    "worker task failed; replacing its slot"
                ),
            }

            let delay = worker_restart_delay(failures);
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = kernel::shutdown::wait(stop.clone()) => return,
            }
        }
    })
}

pub fn spawn_workers(
    system: System,
    receivers: [mpsc::Receiver<Work>; 4],
    stop: tokio::sync::watch::Receiver<bool>,
) -> Vec<task::JoinHandle<()>> {
    let mut supervisors = Vec::new();
    for (index, receiver) in receivers.into_iter().enumerate() {
        let lane = kernel::registry::Lane::ALL[index];
        let shared = Arc::new(Mutex::new(receiver));
        let restart_counter = system.handle.lanes[index].worker_restarts.clone();
        for _ in 0..lane.concurrency() {
            let worker_system = system.clone();
            let worker_receiver = shared.clone();
            let worker_stop = stop.clone();
            supervisors.push(supervise_worker(
                system.name.clone(),
                lane,
                worker_receiver.clone(),
                worker_stop.clone(),
                restart_counter.clone(),
                move || {
                    spawn_shared_worker(
                        worker_system.clone(),
                        worker_receiver.clone(),
                        lane,
                        worker_stop.clone(),
                    )
                },
            ));
        }
    }
    supervisors
}

/// A lane worker. The receiver lock guards ONLY the receive -- never the
/// handler -- so interaction lanes can run N handlers concurrently while
/// event, autocomplete, and job lanes remain sequential with N = 1.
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

/// Whether the route policy already acknowledged this interaction with a
/// defer. A fresh callback is required for routes that did not defer.
fn interaction_has_deferred(state: &SystemState, payload: &Value) -> bool {
    match payload["type"].as_i64() {
        Some(2) => {
            let (path, _) = crate::router::resolve_command_path(&payload["data"]);
            state
                .api_routes
                .commands
                .get(&path)
                .is_some_and(|route| route.middleware.defer.is_some())
        }
        Some(3) | Some(5) => {
            let custom_id = payload.pointer("/data/custom_id").and_then(Value::as_str);
            let Some(id) = custom_id
                .map(|value| value.split_once(':').map_or(value, |(prefix, _)| prefix))
            else {
                return false;
            };
            let route = if payload["type"].as_i64() == Some(3) {
                state.api_routes.components.get(id)
            } else {
                state.api_routes.modals.get(id)
            };
            route.is_some_and(|route| route.middleware.defer.is_some())
        }
        _ => false,
    }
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

/// Absolute monotonic deadline for a no-defer interaction. Leave 500ms for
/// the initial Discord callback after the database transaction is complete.
pub(crate) fn interaction_handler_deadline(payload: &Value) -> Instant {
    const DISCORD_ACK_MS: u64 = 3_000;
    const RESPONSE_RESERVE: Duration = Duration::from_millis(500);
    let now = Instant::now();
    let remaining = interaction_age_ms(payload)
        .map(|age| Duration::from_millis(DISCORD_ACK_MS.saturating_sub(age)))
        .unwrap_or_else(|| Duration::from_millis(2_000));
    now + remaining.saturating_sub(RESPONSE_RESERVE)
}

#[cfg(test)]
mod interaction_failure_policy_tests {
    use super::{interaction_handler_deadline, interaction_has_deferred};
    use kernel::registry::SystemState;
    use manifest::{
        resolve::{CommandRoute, RouteTable},
        types::{Defer, RouteMiddleware},
    };
    use serde_json::json;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::time::Instant;

    fn route(id: &str, defer: Option<Defer>) -> CommandRoute {
        CommandRoute {
            system: "app".into(),
            id: id.into(),
            api: Some(format!("/{id}")),
            render: None,
            pinned: Default::default(),
            middleware: RouteMiddleware {
                defer,
                ..RouteMiddleware::default()
            },
        }
    }

    fn fresh_interaction_id() -> String {
        const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_millis() as u64;
        ((now.saturating_sub(DISCORD_EPOCH_MS)) << 22).to_string()
    }

    #[test]
    fn no_defer_command_uses_initial_callback_policy() {
        let mut routes = RouteTable::default();
        routes.commands.insert("purchase".into(), route("pur", None));
        routes.commands.insert(
            "admin/reload".into(),
            route("rel", Some(Defer::Ephemeral)),
        );
        let state = SystemState {
            api_routes: routes,
            ..SystemState::default()
        };

        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 2, "data": { "name": "purchase" } })
        ));
        assert!(interaction_has_deferred(
            &state,
            &json!({
                "type": 2,
                "data": {
                    "name": "admin",
                    "options": [{
                        "type": 1,
                        "name": "reload",
                        "options": []
                    }]
                }
            })
        ));
    }

    #[test]
    fn component_and_modal_failure_responses_follow_their_route_defer_policy() {
        let mut routes = RouteTable::default();
        routes.components.insert("btn".into(), route("btn", None));
        routes.modals.insert("mdl".into(), route("mdl", Some(Defer::Public)));
        let state = SystemState {
            api_routes: routes,
            ..SystemState::default()
        };

        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 3, "data": { "custom_id": "btn:token" } })
        ));
        assert!(interaction_has_deferred(
            &state,
            &json!({ "type": 5, "data": { "custom_id": "mdl:token" } })
        ));
        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 4, "data": {} })
        ));
    }

    #[test]
    fn no_defer_execution_deadline_reserves_callback_time() {
        let payload = json!({ "id": fresh_interaction_id() });
        let remaining = interaction_handler_deadline(&payload)
            .saturating_duration_since(Instant::now());
        assert!(
            remaining <= Duration::from_millis(2_500),
            "the database deadline must leave at least 500ms for the callback"
        );
        assert!(
            remaining >= Duration::from_millis(2_300),
            "a fresh interaction should retain most of the three-second budget"
        );
    }
}

#[cfg(test)]
mod interaction_failure_policy_tests {
    use super::{interaction_handler_deadline, interaction_has_deferred};
    use kernel::registry::SystemState;
    use manifest::{
        resolve::{CommandRoute, RouteTable},
        types::{Defer, RouteMiddleware},
    };
    use serde_json::json;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::time::Instant;

    fn route(id: &str, defer: Option<Defer>) -> CommandRoute {
        CommandRoute {
            system: "app".into(),
            id: id.into(),
            api: Some(format!("/{id}")),
            render: None,
            pinned: Default::default(),
            middleware: RouteMiddleware {
                defer,
                ..RouteMiddleware::default()
            },
        }
    }

    fn fresh_interaction_id() -> String {
        const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_millis() as u64;
        ((now.saturating_sub(DISCORD_EPOCH_MS)) << 22).to_string()
    }

    #[test]
    fn no_defer_command_uses_initial_callback_policy() {
        let mut routes = RouteTable::default();
        routes.commands.insert("purchase".into(), route("pur", None));
        routes.commands.insert(
            "admin/reload".into(),
            route("rel", Some(Defer::Ephemeral)),
        );
        let state = SystemState {
            api_routes: routes,
            ..SystemState::default()
        };

        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 2, "data": { "name": "purchase" } })
        ));
        assert!(interaction_has_deferred(
            &state,
            &json!({
                "type": 2,
                "data": {
                    "name": "admin",
                    "options": [{
                        "type": 1,
                        "name": "reload",
                        "options": []
                    }]
                }
            })
        ));
    }

    #[test]
    fn component_and_modal_failure_responses_follow_their_route_defer_policy() {
        let mut routes = RouteTable::default();
        routes.components.insert("btn".into(), route("btn", None));
        routes.modals.insert("mdl".into(), route("mdl", Some(Defer::Public)));
        let state = SystemState {
            api_routes: routes,
            ..SystemState::default()
        };

        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 3, "data": { "custom_id": "btn:token" } })
        ));
        assert!(interaction_has_deferred(
            &state,
            &json!({ "type": 5, "data": { "custom_id": "mdl:token" } })
        ));
        assert!(!interaction_has_deferred(
            &state,
            &json!({ "type": 4, "data": {} })
        ));
    }

    #[test]
    fn no_defer_execution_deadline_reserves_callback_time() {
        let payload = json!({ "id": fresh_interaction_id() });
        let remaining = interaction_handler_deadline(&payload)
            .saturating_duration_since(Instant::now());
        assert!(
            remaining <= Duration::from_millis(2_500),
            "the database deadline must leave at least 500ms for the callback"
        );
        assert!(
            remaining >= Duration::from_millis(2_300),
            "a fresh interaction should retain most of the three-second budget"
        );
    }
}

#[cfg(test)]
mod worker_supervisor_tests {
    use super::{WORKER_RESTART_BASE, WORKER_RESTART_MAX, supervise_worker, worker_restart_delay};
    use kernel::registry::Lane;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    };
    use tokio::sync::{Mutex, mpsc, watch};

    #[test]
    fn worker_restart_backoff_is_bounded() {
        assert_eq!(worker_restart_delay(1), WORKER_RESTART_BASE);
        assert_eq!(worker_restart_delay(2), WORKER_RESTART_BASE * 2);
        assert_eq!(worker_restart_delay(7), WORKER_RESTART_MAX);
        assert_eq!(worker_restart_delay(30), WORKER_RESTART_MAX);
    }

    #[tokio::test]
    async fn queued_work_survives_a_panicked_worker_and_runs_after_replacement() {
        use kernel::registry::Work;
        use serde_json::json;
        use tokio::sync::oneshot;

        let (stop_tx, stop_rx) = watch::channel(false);
        let (queue_tx, receiver) = mpsc::channel(1);
        let receiver = Arc::new(Mutex::new(receiver));
        let restart_count = Arc::new(AtomicU64::new(0));
        let spawn_count = Arc::new(AtomicUsize::new(0));
        let (handled_tx, handled_rx) = oneshot::channel();

        queue_tx
            .send(Work::Job {
                name: "durable-reminder".into(),
                params: json!({ "user": "42" }),
                instance: Some("scheduled-1".into()),
            })
            .await
            .expect("work should be accepted into the bounded lane before the worker starts");

        let spawn_counter = spawn_count.clone();
        let receiver_for_workers = receiver.clone();
        let stop_for_workers = stop_tx.clone();
        let mut handled_tx = Some(handled_tx);
        let supervisor = supervise_worker(
            "test-app".to_owned(),
            Lane::Job,
            receiver,
            stop_rx,
            restart_count.clone(),
            move || {
                let attempt = spawn_counter.fetch_add(1, Ordering::Relaxed);
                let worker_receiver = receiver_for_workers.clone();
                let worker_stop = stop_for_workers.subscribe();
                let handled = if attempt == 0 {
                    None
                } else {
                    handled_tx.take()
                };
                tokio::spawn(async move {
                    if attempt == 0 {
                        panic!("simulated worker panic before receiving queued work");
                    }

                    let work = worker_receiver
                        .lock()
                        .await
                        .recv()
                        .await
                        .expect("replacement worker should receive retained work");
                    let Work::Job {
                        name,
                        params,
                        instance,
                    } = work
                    else {
                        panic!("replacement worker should receive the queued job");
                    };
                    assert_eq!(params["user"], "42");
                    assert_eq!(instance.as_deref(), Some("scheduled-1"));
                    handled
                        .expect("replacement worker should own the completion sender")
                        .send(name)
                        .expect("test should still be awaiting handled work");
                    kernel::shutdown::wait(worker_stop).await;
                })
            },
        );

        let handled = tokio::time::timeout(std::time::Duration::from_secs(2), handled_rx)
            .await
            .expect("replacement worker should handle queued work after backoff")
            .expect("replacement worker should report the received job");
        assert_eq!(handled, "durable-reminder");
        assert_eq!(spawn_count.load(Ordering::Relaxed), 2);
        assert_eq!(restart_count.load(Ordering::Relaxed), 1);

        stop_tx
            .send(true)
            .expect("supervisor should still be alive");
        tokio::time::timeout(std::time::Duration::from_secs(2), supervisor)
            .await
            .expect("supervisor should stop promptly")
            .expect("supervisor task should not panic");
        drop(queue_tx);
    }

    #[tokio::test]
    async fn supervisor_replaces_a_panicked_worker_and_stops_cleanly() {
        let (stop_tx, stop_rx) = watch::channel(false);
        let (queue_tx, receiver) = mpsc::channel(1);
        let receiver = Arc::new(Mutex::new(receiver));
        let restart_count = Arc::new(AtomicU64::new(0));
        let spawn_count = Arc::new(AtomicUsize::new(0));

        let spawn_counter = spawn_count.clone();
        let stop_for_workers = stop_tx.clone();
        let supervisor = supervise_worker(
            "test-app".to_owned(),
            Lane::Event,
            receiver,
            stop_rx,
            restart_count.clone(),
            move || {
                let attempt = spawn_counter.fetch_add(1, Ordering::Relaxed);
                let worker_stop = stop_for_workers.subscribe();
                tokio::spawn(async move {
                    if attempt == 0 {
                        panic!("simulated worker panic");
                    }
                    kernel::shutdown::wait(worker_stop).await;
                })
            },
        );

        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while spawn_count.load(Ordering::Relaxed) < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the supervisor should notice and count the worker panic");

        assert_eq!(spawn_count.load(Ordering::Relaxed), 2);
        stop_tx
            .send(true)
            .expect("supervisor should still be alive");
        tokio::time::timeout(std::time::Duration::from_secs(2), supervisor)
            .await
            .expect("supervisor should stop promptly")
            .expect("supervisor task should not panic");
        assert_eq!(restart_count.load(Ordering::Relaxed), 1);
        drop(queue_tx);
    }
}
