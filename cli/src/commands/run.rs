use database::connect;
use diagnostics::Error;
use discord::{gateway, http::DiscordClient};
use kernel::{scheduler, shutdown};
use runtime::{Services, load::load_systems};
use std::sync::Arc;

use crate::components;

pub async fn run() -> diagnostics::Result<()> {
    let config = components::config::load()?;
    let status_marker = components::runtime_status::RuntimeMarker::begin_boot()
        .map_err(|error| Error::internal(format!("could not acquire the runtime status marker: {error}")))?;

    if !sim::harness::receipt_is_fresh(std::path::Path::new(".")) {
        tracing::warn!("no fresh test receipt -- run `distime test` before deploying");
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
    });

    let boot_started = std::time::Instant::now();
    let (systems, receivers, intents, registry) = load_systems(services.clone(), &config).await?;
    components::boot::panel(&config, intents, &registry, boot_started.elapsed()).await;

    let shutdown = shutdown::Shutdown::new();
    tokio::task::spawn(shutdown::listen(shutdown.clone()));

    let (sink, gateway_rx) = gateway::EventSink::channel(256);
    tokio::task::spawn(runtime::dispatch::dispatch_loop(
        gateway_rx,
        registry.clone(),
        config.guild_id.clone(),
        shutdown.receiver(),
    ));
    let scheduler_status = std::sync::Arc::new(tokio::sync::RwLock::new(
        scheduler::SchedulerSnapshot::default(),
    ));
    tokio::task::spawn(scheduler::scheduler_task(
        scheduler_rx,
        registry.clone(),
        shutdown.receiver(),
        scheduler_status.clone(),
    ));

    // The boot marker was acquired before opening the database. Start refreshing
    // it before any further fallible registration so maintenance stays guarded
    // throughout the entire runtime startup sequence.
    let (status_stop, status_stop_rx) = tokio::sync::watch::channel(false);
    let status_task = components::runtime_status::spawn(
        registry.clone(),
        sink.clone(),
        scheduler_status.clone(),
        &status_marker,
        status_stop_rx,
    )
    .await
    .map_err(|error| Error::internal(format!("could not start runtime status heartbeat: {error}")))?;

    runtime::register_recurring(&registry, &services.scheduler).await?;
    runtime::register_pending(&services.database, &registry, &services.scheduler).await?;

    let mut workers = Vec::new();
    for (system, rxs) in systems.into_iter().zip(receivers) {
        workers.extend(runtime::system::spawn_workers(
            system,
            rxs,
            shutdown.receiver(),
        ));
    }
    tokio::task::spawn(runtime::watch::watch_systems(
        services.clone(),
        registry.clone(),
        shutdown.receiver(),
    ));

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
            if dropped > 0 {
                tracing::warn!(system = %name, lane = lane.as_str(), dropped, "work dropped over this run");
            }
        }
    }

    let front = sink.dropped();
    if front > 0 {
        tracing::warn!(front, "gateway events dropped over this run");
    }

    tracing::info!("distime stopped");
    let _ = status_stop.send(true);
    let _ = status_task.await;
    outcome?;
    done();
}

/// Immediate successful exit used after the long-running runtime has drained
/// its workers. Short-lived database commands use `Surreal::shutdown()` and
/// return normally, so machine-readable output and destructors remain intact.
pub fn done() -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    std::process::exit(0)
}
