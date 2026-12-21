//! One invocation = one transaction. The timeout lives INSIDE the
//! transaction scope so `cancel()` is always awaited — never an unobserved
//! background rollback (transactions.md).

use crate::Services;
use diagnostics::{Error, Result};
use kernel::outcome::{Outcome, Verdict, decode};
use kernel::registry::Lane;
use serde_json::Value;
use std::time::Duration;

/// Inner budget < lane budget, leaving room for commit, effect drain and the
/// Discord response. The inner one is the one that normally fires.
fn inner_budget(lane: Lane) -> Duration {
    match lane {
        Lane::Autocomplete => Duration::from_millis(2_500),
        Lane::Interaction | Lane::Event => Duration::from_secs(12),
        Lane::Job => Duration::from_secs(25),
    }
}

pub async fn run(services: &Services, lane: Lane, path: &str, request: Value) -> Result<Outcome> {
    let tx = services
        .database
        .clone()
        .begin()
        .await
        .map_err(|e| Error::internal(format!("could not begin transaction: {e}")))?;

    let reply = match tokio::time::timeout(
        inner_budget(lane),
        database::apis::invoke(&tx, path, request),
    )
    .await
    {
        Ok(Ok(reply)) => reply,
        Ok(Err(e)) => {
            // Outer Err ⇒ transaction unusable. Cancel and fail.
            let _ = tx.cancel().await;
            return Err(Error::internal(format!("api invocation failed: {e}")));
        }
        Err(_) => {
            let _ = tx.cancel().await;
            return Err(Error::internal(format!(
                "api invocation exceeded {:?}",
                inner_budget(lane)
            )));
        }
    };

    let outcome = decode(reply);
    match outcome.verdict {
        Verdict::Commit => {
            tx.commit()
                .await
                .map_err(|e| Error::internal(format!("commit failed: {e}")))?;
        }
        Verdict::Rollback => {
            tx.cancel()
                .await
                .map_err(|e| Error::internal(format!("cancel failed: {e}")))?;
        }
    }
    Ok(outcome)
}
