use database::connect;
use diagnostics::Error;
use discord::{gateway, http::DiscordClient};
use kernel::{scheduler, shutdown};
use runtime::{Services, load::load_systems};
use std::sync::Arc;

use crate::components;

pub async fn run() -> diagnostics::Result<()> {
    // Publish the control socket and acquire exclusive project ownership
    // before touching the embedded database.
    let runtime_control =
        components::runtime_status::RuntimeControl::begin_boot().map_err(|error| {
            Error::internal(format!(
                "could not start the runtime control plane: {error}"
            ))
        })?;
    let config = components::config::load()?;

    if !sim::harness::receipt_is_fresh(std::path::Path::new(".")) {
        tracing::warn!("no fresh test receipt -- run distime test before deploying");
    }

    let database = connect(&config.database_path)
        .await
        .map_err(|e| Error::internal(format!("failed to connect to the database: {e}")))?;

    let client = Arc::new(
        DiscordClient::new(config.token.clone())
            .map_err(|e| Error::internal(format!("failed to set up the HTTP client: {e}")))?,
    );

    let (scheduler_tx, scheduler_rx) = tokio::sync::mpsc::channel(64);
    let services = Arc::new(Services {
        database,
        client,
        scheduler: scheduler_tx,
        guild_id: config.guild_id.clone(),
    });

    let boot_started = std::time::Instant::now();
    let (systems, receivers, intents, registry) = load_systems(services.clone(), &config).await?;
    components::boot::panel(&config, intents, &registry, boot_started.elapsed()).await;

    let shutdown = shutdown::Shutdown::new();
    tokio::task::spawn(shutdown::listen(shutdown.clone()));

    let (sink, gateway_rx) = gateway::EventSink::channel(256);
    let mut dispatcher = runtime::dispatch::spawn_dispatcher(
        gateway_rx,
        registry.clone(),
        services.database.clone(),
        services.client.clone(),
        config.guild_id.clone(),
        shutdown.receiver(),
    );
    let scheduler_status = std::sync::Arc::new(tokio::sync::RwLock::new(
        scheduler::SchedulerSnapshot::default(),
    ));
    tokio::task::spawn(scheduler::scheduler_task(
        scheduler_rx,
        registry.clone(),
        shutdown.receiver(),
        scheduler_status.clone(),
    ));

    runtime::register_recurring(&registry, &services.scheduler).await?;
    runtime::register_pending(&services.database, &registry, &services.scheduler).await?;
    let pending_reconciler = runtime::spawn_pending_reconciler(
        services.database.clone(),
        registry.clone(),
        services.scheduler.clone(),
        shutdown.receiver(),
    );
    let effects_worker = tokio::task::spawn(runtime::effects::run(
        services.clone(),
        registry.clone(),
        shutdown.receiver(),
    ));

    let mut workers = Vec::new();
    for (system, rxs) in systems.into_iter().zip(receivers) {
        workers.extend(runtime::system::spawn_workers(
            system,
            rxs,
            shutdown.receiver(),
        ));
    }
    runtime::events::register_pending(&services.database, &registry)
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not restore observer event deliveries: {error}"
            ))
        })?;
    let event_inbox_status = runtime::events::EventInboxStatus::default();
    event_inbox_status
        .refresh(&services.database)
        .await
        .map_err(|error| {
            Error::internal(format!("could not read observer inbox status: {error}"))
        })?;
    let event_reconciler = runtime::spawn_event_reconciler(
        services.database.clone(),
        registry.clone(),
        event_inbox_status.clone(),
        shutdown.receiver(),
    );
    tokio::task::spawn(runtime::watch::watch_application(
        services.clone(),
        registry.clone(),
        shutdown.receiver(),
    ));

    // The scheduler, recurring jobs, and workers are registered. The status
    // snapshot now reports the actual runtime phase and full process uptime.
    let (status_stop, status_stop_rx) = tokio::sync::watch::channel(false);
    let status_task = components::runtime_status::spawn(
        registry.clone(),
        sink.clone(),
        scheduler_status.clone(),
        components::runtime_status::RuntimeStatusData {
            database: services.database.clone(),
            event_inbox: event_inbox_status.clone(),
        },
        runtime_control.started_at(),
        runtime_control.status_sender(),
        status_stop_rx,
    )
    .await;

    let mut session = gateway::SessionInfo::default();
    let mut consecutive_failures: u32 = 0;
    let outcome = loop {
        sink.set_state(gateway::GatewayState::Connecting);
        let end = gateway::run_session(
            &config.token,
            intents,
            config.presence.as_ref(),
            &config.status,
            &mut session,
            &sink,
            shutdown.receiver(),
        )
        .await;
        match end {
            gateway::SessionEnd::Fatal(reason) => {
                sink.set_state(gateway::GatewayState::Failed);
                shutdown.trigger();
                break Err(Error::internal(format!(
                    "{reason}\nnot reconnecting: fix this and restart"
                )));
            }
            gateway::SessionEnd::Shutdown => {
                sink.set_state(gateway::GatewayState::Stopping);
                break Ok(());
            }
            gateway::SessionEnd::Reconnect { reached_ready } => {
                sink.set_state(gateway::GatewayState::Reconnecting);
                consecutive_failures = if reached_ready {
                    0
                } else {
                    consecutive_failures + 1
                };
                let delay = gateway::backoff_delay(consecutive_failures);
                tracing::warn!("Disconnected from the gateway -- reconnecting in {delay:?}...");
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = shutdown::wait(shutdown.receiver()) => break Ok(()),
                }
            }
        }
    };

    // Stop the dispatcher before workers drain. Its receiver is shared
    // across replacements, and shutdown closes it after the stop flag.
    match tokio::time::timeout(std::time::Duration::from_secs(5), &mut dispatcher).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(%error, "gateway dispatcher supervisor failed"),
        Err(_) => {
            tracing::warn!("gateway dispatcher did not stop within its budget");
            dispatcher.abort();
            let _ = dispatcher.await;
        }
    }

    // Workers already stopped accepting; give them their bounded drain.
    tracing::info!("draining workers");
    let drain = async {
        for h in workers {
            let _ = h.await;
        }
    };
    if tokio::time::timeout(std::time::Duration::from_secs(45), drain)
        .await
        .is_err()
    {
        tracing::warn!("workers did not finish within the stop budget");
    }

    for (name, handle) in registry.read().await.iter() {
        for lane in kernel::registry::Lane::ALL {
            let dropped = handle.lanes[lane.idx()]
                .dropped
                .load(std::sync::atomic::Ordering::Relaxed);
            let restarts = handle.lanes[lane.idx()]
                .worker_restarts
                .load(std::sync::atomic::Ordering::Relaxed);
            if dropped > 0 {
                tracing::warn!(system = %name, lane = lane.as_str(), dropped, "work dropped over this run");
            }
            if restarts > 0 {
                tracing::warn!(system = %name, lane = lane.as_str(), restarts, "worker slots recovered during this run");
            }
        }
    }

    let front = sink.dropped();
    if front > 0 {
        tracing::warn!(front, "gateway events dropped over this run");
    }

    tracing::info!("distime stopped");
    pending_reconciler.abort();
    let _ = pending_reconciler.await;
    event_reconciler.abort();
    let _ = event_reconciler.await;
    if tokio::time::timeout(std::time::Duration::from_secs(35), effects_worker)
        .await
        .is_err()
    {
        tracing::warn!("outbox dispatcher did not stop within its drain budget");
    }
    let _ = status_stop.send(true);
    let _ = status_task.await;
    runtime_control.shutdown().await;
    outcome?;
    done();
}

/// Immediate successful exit used after the long-running runtime has drained
/// its workers. Short-lived database commands use Surreal::shutdown() and
/// return normally, so machine-readable output and destructors remain intact.
pub fn done() -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    std::process::exit(0)
}
