use tokio::sync::watch;

#[derive(Clone, Default)]
pub struct Shutdown {
    tx: watch::Sender<bool>,
}

impl Shutdown {
    pub fn new() -> Self {
        let (tx, _) = watch::channel(false);
        Self { tx }
    }

    pub fn receiver(&self) -> watch::Receiver<bool> {
        self.tx.subscribe()
    }

    pub fn trigger(&self) {
        let _ = self.tx.send(true);
    }
}

/// Resolves as soon as the flag is set. A receiver created AFTER the flag was
/// set returns immediately, so there is no lost-wakeup race at startup.
pub async fn wait(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn next_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut term), Ok(mut int)) => {
                tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The first signal asks nicely. The second is the operator saying "now".
pub async fn listen(shutdown: Shutdown) {
    next_signal().await;
    tracing::info!("shutdown requested -- draining; signal again to exit immediately");
    shutdown.trigger();
    next_signal().await;
    tracing::warn!("second shutdown signal -- exiting immediately");
    std::process::exit(130);
}
