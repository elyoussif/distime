use std::{sync::Arc, time::Duration};

use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};

use crate::{invoke, outbound::dispatch_api_outcome};
use kernel::registry::{Lane, SystemHandle, SystemsRegistry, Work};
use tokio::sync::RwLock;

#[derive(Clone, Copy, Debug, Default)]
pub struct EventInboxCounts {
    pub pending: u64,
    pub running: u64,
    pub retrying: u64,
    pub dead: u64,
}

/// Cached projection of the durable event inbox. Status commands read this
/// snapshot instead of querying the embedded database on every refresh.
#[derive(Clone, Default)]
pub struct EventInboxStatus {
    counts: Arc<RwLock<EventInboxCounts>>,
}

impl EventInboxStatus {
    pub async fn snapshot(&self) -> EventInboxCounts {
        *self.counts.read().await
    }

    pub async fn refresh(&self, db: &database::Connection) -> Result<(), String> {
        let mut response = db
            .query(
                "SELECT state, count() AS total FROM distime_event_deliveries \
                 WHERE state IN ['pending', 'running', 'retry_wait', 'dead'] \
                 GROUP BY state",
            )
            .await
            .map_err(|error| format!("could not count observer event deliveries: {error}"))?
            .check()
            .map_err(|error| format!("could not count observer event deliveries: {error}"))?;
        let rows: Vec<Value> = response
            .take(0)
            .map_err(|error| format!("could not decode observer event counts: {error}"))?;

        let mut counts = EventInboxCounts::default();
        for row in rows {
            let total = row["total"].as_u64().unwrap_or_default();
            match row["state"].as_str() {
                Some("pending") => counts.pending = total,
                Some("running") => counts.running = total,
                Some("retry_wait") => counts.retrying = total,
                Some("dead") => counts.dead = total,
                _ => {}
            }
        }
        *self.counts.write().await = counts;
        Ok(())
    }
}

const MAX_EVENT_ATTEMPTS: u64 = 12;
const MAX_EVENT_ERROR_CHARS: usize = 2048;

/// Stable per-system key for one Discord dispatch. Hex encoding keeps session
/// IDs and system names out of the SurrealQL record-ID grammar.
pub fn delivery_id(session_id: &str, sequence: i64, system: &str) -> String {
    fn hex(value: &str) -> String {
        let mut encoded = String::with_capacity(value.len() * 2);
        for byte in value.bytes() {
            use std::fmt::Write as _;
            let _ = write!(&mut encoded, "{byte:02x}");
        }
        encoded
    }
    format!("s{}_q{sequence}_a{}", hex(session_id), hex(system))
}

/// Persist before acknowledging the gateway. INSERT IGNORE makes a replay
/// idempotent without resetting the state of a delivery already completed.
pub async fn persist_delivery(
    db: &database::Connection,
    session_id: &str,
    sequence: i64,
    system: &str,
    event_name: &str,
    payload: &Value,
) -> Result<String, String> {
    let id = delivery_id(session_id, sequence, system);
    db.query(
        "INSERT IGNORE INTO distime_event_deliveries {              id: type::record('distime_event_deliveries', $id),              system: $system, event: $event, payload: $payload,              session_id: $session_id, sequence: $sequence, state: 'pending',              attempts: 0, claim_generation: 0          }",
    )
    .bind(("id", id.clone()))
    .bind(("system", system.to_owned()))
    .bind(("event", event_name.to_owned()))
    .bind(("payload", payload.clone()))
    .bind(("session_id", session_id.to_owned()))
    .bind(("sequence", sequence))
    .await
    .map_err(|error| format!("could not persist observer event: {error}"))?
    .check()
    .map_err(|error| format!("could not persist observer event: {error}"))?;
    Ok(id)
}

async fn claim_delivery(db: &database::Connection, id: &str) -> Result<Option<u64>, String> {
    let mut response = db
        .query(
            "UPDATE type::record('distime_event_deliveries', $id) \
             SET state = 'running', \
                 claim_generation = (claim_generation ?? 0) + 1, \
                 lease_until = time::now() + 60s, last_error = NONE \
             WHERE ((state IN ['pending', 'retry_wait'] \
                     AND (available_at IS NONE OR available_at <= time::now())) \
                OR (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now()))) \
             RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| format!("could not claim observer event '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not claim observer event '{id}': {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode observer event claim '{id}': {error}"))?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let generation = row["claim_generation"]
        .as_u64()
        .ok_or_else(|| format!("observer event '{id}' returned an invalid claim generation"))?;
    Ok(Some(generation))
}

/// Claim a delivery before queueing it. Full queues release the lease, leaving
/// the durable row available to the next reconciler scan.
pub async fn queue_delivery(
    db: &database::Connection,
    handle: &SystemHandle,
    id: &str,
    event_name: &str,
    payload: &Value,
) -> Result<bool, String> {
    let Some(claim_generation) = claim_delivery(db, id).await? else {
        return Ok(false);
    };
    let work = Work::Event {
        name: event_name.to_owned(),
        payload: payload.clone(),
        delivery_id: Some(id.to_owned()),
        claim_generation: Some(claim_generation),
    };
    match handle.lanes[Lane::Event.idx()].tx.try_send(work) {
        Ok(()) => Ok(true),
        Err(tokio::sync::mpsc::error::TrySendError::Full(_))
        | Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
            db.query(
                "UPDATE type::record('distime_event_deliveries', $id) \
                 SET state = 'pending', lease_until = NONE \
                 WHERE state = 'running' AND claim_generation = $claim_generation",
            )
            .bind(("id", id.to_owned()))
            .bind(("claim_generation", claim_generation))
            .await
            .map_err(|error| format!("could not release unqueued observer event '{id}': {error}"))?
            .check()
            .map_err(|error| {
                format!("could not release unqueued observer event '{id}': {error}")
            })?;
            Ok(false)
        }
    }
}

async fn complete_skipped(
    db: &database::Connection,
    id: &str,
    claim_generation: u64,
) -> Result<(), String> {
    let mut response = db
        .query(
            "UPDATE type::record('distime_event_deliveries', $id) \
             SET state = 'done', completed_at = time::now(), lease_until = NONE, last_error = NONE, payload = {} \
             WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| format!("could not complete skipped observer event '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not complete skipped observer event '{id}': {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode skipped observer event '{id}': {error}"))?;
    if rows.is_empty() {
        return Err(format!("observer event '{id}' lost its running lease"));
    }
    Ok(())
}

/// Retry failures with bounded exponential backoff; the final failed attempt
/// becomes a dead letter that stays visible in the database.
pub async fn record_event_failure(
    db: &database::Connection,
    id: &str,
    claim_generation: u64,
    error: &str,
) -> Result<(), String> {
    let mut response = db
        .query("SELECT state, attempts, claim_generation FROM type::record('distime_event_deliveries', $id) LIMIT 1")
        .bind(("id", id.to_owned()))
        .await
        .map_err(|error| format!("could not read observer event '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not read observer event '{id}': {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode observer event '{id}': {error}"))?;
    let Some(row) = rows.first() else {
        return Err(format!("observer event '{id}' does not exist"));
    };
    if row["state"].as_str() != Some("running")
        || row["claim_generation"].as_u64() != Some(claim_generation)
    {
        return Ok(());
    }
    let attempt = row["attempts"].as_u64().unwrap_or(1);
    let dead = attempt >= MAX_EVENT_ATTEMPTS;
    let state = if dead { "dead" } else { "retry_wait" };
    let exponent = attempt.saturating_sub(1).min(10) as u32;
    let delay = Duration::from_secs(5_u64.saturating_mul(1_u64 << exponent).min(3_600));
    let available_at = (Utc::now()
        + chrono::Duration::from_std(delay).unwrap_or(chrono::Duration::MAX))
    .to_rfc3339_opts(SecondsFormat::Millis, true);
    let message: String = error.chars().take(MAX_EVENT_ERROR_CHARS).collect();

    let query = if dead {
        "UPDATE type::record('distime_event_deliveries', $id)              SET state = $state, available_at = type::datetime($available_at),                  lease_until = NONE, last_error = $error, payload = {}              WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER"
    } else {
        "UPDATE type::record('distime_event_deliveries', $id)              SET state = $state, available_at = type::datetime($available_at),                  lease_until = NONE, last_error = $error              WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER"
    };
    let mut response = db
        .query(query)
        .bind(("id", id.to_owned()))
        .bind(("state", state))
        .bind(("available_at", available_at))
        .bind(("error", message.clone()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| format!("could not persist observer event retry '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not persist observer event retry '{id}': {error}"))?;
    let updated: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode observer event retry '{id}': {error}"))?;
    if updated.is_empty() {
        return Ok(());
    }
    if dead {
        tracing::error!(delivery = %id, attempts = attempt, error = %message, "observer event moved to dead state");
    } else {
        tracing::warn!(delivery = %id, attempts = attempt, retry_after_secs = delay.as_secs(), error = %message, "observer event will be retried");
    }
    Ok(())
}

/// Re-arm due records and expired leases at boot and periodically.
pub async fn register_pending(
    db: &database::Connection,
    registry: &SystemsRegistry,
) -> Result<usize, String> {
    let mut response = db
        .query(
            "SELECT * FROM distime_event_deliveries              WHERE ((state IN ['pending', 'retry_wait'] AND (available_at IS NONE OR available_at <= time::now()))                 OR (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now())))              ORDER BY created_at",
        )
        .await
        .map_err(|error| format!("could not read pending observer events: {error}"))?
        .check()
        .map_err(|error| format!("could not read pending observer events: {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode pending observer events: {error}"))?;
    let handles: std::collections::HashMap<_, _> = {
        let table = registry.read().await;
        table
            .iter()
            .map(|(name, handle)| (name.clone(), handle.clone()))
            .collect()
    };
    let mut queued = 0usize;
    for row in rows {
        let Some(id) = row["id"]
            .as_str()
            .and_then(|value| value.split_once(':').map(|(_, id)| id.to_owned()))
        else {
            continue;
        };
        let Some(system) = row["system"].as_str() else {
            continue;
        };
        let Some(event_name) = row["event"].as_str() else {
            continue;
        };
        let Some(handle) = handles.get(system) else {
            tracing::warn!(delivery = %id, system, "observer event belongs to an unloaded system; keeping it durable");
            continue;
        };
        if queue_delivery(db, handle, &id, event_name, &row["payload"]).await? {
            queued += 1;
        }
    }
    Ok(queued)
}

pub fn spawn_reconciler(
    db: database::Connection,
    registry: SystemsRegistry,
    stop: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = kernel::shutdown::wait(stop.clone()) => return,
                _ = interval.tick() => {
                    match register_pending(&db, &registry).await {
                        Ok(queued) if queued > 0 => tracing::debug!(queued, "reconciled durable observer events"),
                        Ok(_) => {}
                        Err(error) => tracing::warn!(%error, "could not reconcile durable observer events"),
                    }
                }
            }
        }
    })
}

async fn start_delivery(
    db: &database::Connection,
    id: &str,
    claim_generation: u64,
) -> Result<bool, String> {
    let mut response = db
        .query(
            "UPDATE type::record('distime_event_deliveries', $id) \
             SET attempts += 1, lease_until = time::now() + 60s \
             WHERE state = 'running' AND claim_generation = $claim_generation RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("claim_generation", claim_generation))
        .await
        .map_err(|error| format!("could not start observer event '{id}': {error}"))?
        .check()
        .map_err(|error| format!("could not start observer event '{id}': {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode observer event '{id}': {error}"))?;
    Ok(!rows.is_empty())
}

pub async fn handle_event(
    system: &crate::system::System,
    event_name: &str,
    payload: &Value,
    delivery_id: Option<&str>,
    claim_generation: Option<u64>,
) -> diagnostics::Result<()> {
    let delivery_claim = match (delivery_id, claim_generation) {
        (Some(id), Some(generation)) => {
            if !start_delivery(&system.services.database, id, generation)
                .await
                .map_err(diagnostics::Error::internal)?
            {
                return Ok(());
            }
            Some((id, generation))
        }
        (None, None) => None,
        _ => {
            return Err(diagnostics::Error::internal(
                "durable observer event is missing its claim generation",
            ));
        }
    };

    let Some(route) = system
        .state
        .api_routes
        .events
        .iter()
        .find(|route| route.name == event_name)
    else {
        if let Some((id, generation)) = delivery_claim {
            complete_skipped(&system.services.database, id, generation)
                .await
                .map_err(diagnostics::Error::internal)?;
        }
        return Ok(());
    };

    if route.ignore_bots {
        let is_bot = payload
            .pointer("/author/bot")
            .or_else(|| payload.pointer("/user/bot"))
            .or_else(|| payload.pointer("/member/user/bot"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if is_bot {
            if let Some((id, generation)) = delivery_claim {
                complete_skipped(&system.services.database, id, generation)
                    .await
                    .map_err(diagnostics::Error::internal)?;
            }
            return Ok(());
        }
    }
    if !route.channels.is_empty() {
        let channel = payload["channel_id"].as_str().unwrap_or_default();
        if !route.channels.iter().any(|allowed| allowed == channel) {
            if let Some((id, generation)) = delivery_claim {
                complete_skipped(&system.services.database, id, generation)
                    .await
                    .map_err(diagnostics::Error::internal)?;
            }
            return Ok(());
        }
    }

    let mut event_context = json!({
        "kind": "event",
        "event": event_name,
        "payload": payload,
    });
    if let Some((id, _)) = delivery_claim {
        event_context["delivery_id"] = json!(id);
    }
    let context = crate::context::event(event_context, &system.name, &route.api, payload);
    let body = json!({ "event": payload });
    let outcome = match delivery_claim {
        Some((id, generation)) => {
            invoke::run_event(&system.services, &route.api, body, context, id, generation).await?
        }
        None => invoke::run(&system.services, Lane::Event, &route.api, body, context).await?,
    };
    dispatch_api_outcome(system, outcome).await
}

#[cfg(test)]
mod durable_event_tests {
    #[test]
    fn durable_event_context_exposes_delivery_id_without_faking_request_id() {
        use serde_json::json;

        let payload = json!({
            "guild_id": "10000000000000001",
            "user_id": "10000000000000002",
            "rule_id": "10000000000000003",
        });
        let mut metadata = json!({
            "kind": "event",
            "event": "auto_moderation_action_execution",
            "payload": payload,
        });
        metadata["delivery_id"] = json!("session-a-sequence-42-system-watch");
        let context = crate::context::event(
            metadata,
            "watch",
            "/watch/events/auto_moderation_action_execution",
            &payload,
        );

        assert_eq!(context["delivery_id"], "session-a-sequence-42-system-watch");
        assert_eq!(context["request_id"], serde_json::Value::Null);
    }

    #[tokio::test]
    async fn a_full_event_lane_releases_the_lease_without_spending_an_attempt() {
        use super::queue_delivery;
        use kernel::registry::{Lane, SystemHandle, SystemState, Work};
        use std::sync::Arc;

        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");

        let id = super::persist_delivery(
            &db,
            "session-a",
            88,
            "audit",
            "message_create",
            &json!({ "content": "overflow" }),
        )
        .await
        .expect("durable event receipt should persist");

        let (handle, mut receivers) = SystemHandle::channel(Arc::new(SystemState::default()));
        let event_lane = &handle.lanes[Lane::Event.idx()];
        for index in 0..Lane::Event.capacity() {
            assert!(
                event_lane
                    .tx
                    .try_send(Work::Event {
                        name: "message_create".into(),
                        payload: json!({ "index": index }),
                        delivery_id: None,
                        claim_generation: None,
                    })
                    .is_ok(),
                "test event lane should be filled to capacity"
            );
        }

        assert!(
            !queue_delivery(
                &db,
                &handle,
                &id,
                "message_create",
                &json!({ "content": "overflow" })
            )
            .await
            .expect("queue attempt should be handled"),
            "a full bounded lane should leave the receipt for reconciliation"
        );

        let mut response = db
            .query("SELECT state, attempts FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id.clone()))
            .await
            .expect("delivery should be queryable")
            .check()
            .expect("delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("delivery row should decode");
        assert_eq!(rows[0]["state"], "pending");
        assert_eq!(rows[0]["attempts"], 0);

        for _ in 0..Lane::Event.capacity() {
            let _ = receivers[Lane::Event.idx()].recv().await;
        }
        assert!(
            queue_delivery(
                &db,
                &handle,
                &id,
                "message_create",
                &json!({ "content": "overflow" })
            )
            .await
            .expect("queue attempt should recover after capacity frees"),
            "the reconciler should queue the durable receipt once capacity is available"
        );
        let queued = receivers[Lane::Event.idx()]
            .recv()
            .await
            .expect("durable event should be queued");
        assert!(matches!(
            queued,
            Work::Event {
                delivery_id: Some(_),
                ..
            }
        ));
    }

    use super::{delivery_id, persist_delivery};
    use serde_json::{Value, json};

    #[test]
    fn delivery_id_is_stable_and_scoped_to_system_and_session() {
        assert_eq!(
            delivery_id("session-a", 12, "audit"),
            delivery_id("session-a", 12, "audit")
        );
        assert_ne!(
            delivery_id("session-a", 12, "audit"),
            delivery_id("session-a", 12, "invites")
        );
        assert_ne!(
            delivery_id("session-a", 12, "audit"),
            delivery_id("session-b", 12, "audit")
        );
    }

    #[tokio::test]
    async fn stale_claim_generation_cannot_start_or_settle_a_delivery() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");
        let id = persist_delivery(
            &db,
            "session-fence",
            91,
            "audit",
            "message_create",
            &json!({ "content": "fenced" }),
        )
        .await
        .expect("delivery should persist");

        let first = super::claim_delivery(&db, &id)
            .await
            .expect("first claim should execute")
            .expect("first claim should win");
        assert_eq!(first, 1);

        db.query(
            "UPDATE type::record('distime_event_deliveries', $id) SET lease_until = time::now()",
        )
        .bind(("id", id.clone()))
        .await
        .expect("lease should expire")
        .check()
        .expect("lease should update");

        let second = super::claim_delivery(&db, &id)
            .await
            .expect("second claim should execute")
            .expect("expired delivery should be reclaimed");
        assert_eq!(second, 2);

        assert!(
            !super::start_delivery(&db, &id, first)
                .await
                .expect("stale start should be checked"),
            "an old queued work item must not start after a newer claim wins"
        );
        assert!(
            super::start_delivery(&db, &id, second)
                .await
                .expect("current start should be checked"),
            "the current owner should start the delivery"
        );

        super::record_event_failure(&db, &id, first, "late failure")
            .await
            .expect("stale failure should be ignored");
        assert!(
            super::complete_skipped(&db, &id, first).await.is_err(),
            "a stale owner must not complete the newer claim"
        );

        let mut response = db
            .query("SELECT state, attempts, claim_generation FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id))
            .await
            .expect("delivery should remain queryable")
            .check()
            .expect("delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("delivery row should decode");
        assert_eq!(rows[0]["state"], "running");
        assert_eq!(rows[0]["attempts"], 1);
        assert_eq!(rows[0]["claim_generation"], 2);
    }

    #[tokio::test]
    async fn concurrent_reconcilers_cannot_claim_the_same_delivery_generation() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");
        let id = persist_delivery(
            &db,
            "session-race",
            92,
            "audit",
            "message_create",
            &json!({ "content": "claim race" }),
        )
        .await
        .expect("delivery should persist");

        let (first, second) = tokio::join!(
            super::claim_delivery(&db, &id),
            super::claim_delivery(&db, &id),
        );
        let first = first.expect("first claim query should succeed");
        let second = second.expect("second claim query should succeed");
        assert!(
            matches!((first, second), (Some(1), None) | (None, Some(1))),
            "exactly one concurrent claimant should own generation one"
        );
    }

    #[tokio::test]
    async fn inbox_status_counts_each_durable_delivery_state() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");

        for (index, state) in ["pending", "running", "retry_wait", "dead", "done"]
            .into_iter()
            .enumerate()
        {
            db.query(
                "CREATE type::record('distime_event_deliveries', $id) \
                 SET system = 'audit', event = 'message_create', payload = {}, \
                     session_id = 'session-a', sequence = $sequence, state = $state",
            )
            .bind(("id", format!("status-{index}")))
            .bind(("sequence", index as i64))
            .bind(("state", state))
            .await
            .expect("event delivery should be created")
            .check()
            .expect("event delivery should satisfy the standard schema");
        }

        let status = super::EventInboxStatus::default();
        status
            .refresh(&db)
            .await
            .expect("inbox status should refresh");
        let counts = status.snapshot().await;
        assert_eq!(counts.pending, 1);
        assert_eq!(counts.running, 1);
        assert_eq!(counts.retrying, 1);
        assert_eq!(counts.dead, 1);
    }

    #[tokio::test]
    async fn replay_does_not_reset_a_completed_event_delivery() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");
        let id = persist_delivery(
            &db,
            "session-a",
            12,
            "audit",
            "message_create",
            &json!({"content":"hi"}),
        )
        .await
        .expect("first event should persist");
        db.query("UPDATE type::record('distime_event_deliveries', $id) SET state = 'done'")
            .bind(("id", id.clone()))
            .await
            .expect("delivery update should execute")
            .check()
            .expect("delivery should complete");
        let replay = persist_delivery(
            &db,
            "session-a",
            12,
            "audit",
            "message_create",
            &json!({"content":"hi"}),
        )
        .await
        .expect("replayed event should be ignored");
        assert_eq!(id, replay);
        let mut response = db
            .query("SELECT state FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id))
            .await
            .expect("delivery should be queryable")
            .check()
            .expect("delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("delivery result should decode");
        assert_eq!(
            rows.first().map(|row| row["state"].as_str()),
            Some(Some("done"))
        );
    }

    #[tokio::test]
    async fn completed_skipped_deliveries_discard_the_original_gateway_payload() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");
        let id = persist_delivery(
            &db,
            "session-scrub",
            901,
            "invites",
            "guild_member_add",
            &json!({ "guild_id": "10000000000000001", "user": { "id": "10000000000000002" } }),
        )
        .await
        .expect("event should persist");
        db.query("UPDATE type::record('distime_event_deliveries', $id) SET state = 'running', claim_generation = 1")
            .bind(("id", id.clone()))
            .await
            .expect("delivery should enter running state")
            .check()
            .expect("running state should persist");

        super::complete_skipped(&db, &id, 1)
            .await
            .expect("skipped event should complete");

        let mut response = db
            .query("SELECT state, payload FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id))
            .await
            .expect("delivery should be queryable")
            .check()
            .expect("delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("delivery row should decode");
        assert_eq!(rows[0]["state"], "done");
        assert_eq!(rows[0]["payload"], json!({}));
    }

    #[tokio::test]
    async fn dead_letter_deliveries_discard_the_original_gateway_payload() {
        let db = database::connect_memory()
            .await
            .expect("memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard schema should install");
        let id = persist_delivery(
            &db,
            "session-dead",
            902,
            "invites",
            "guild_member_add",
            &json!({ "guild_id": "10000000000000001", "user": { "id": "10000000000000002" } }),
        )
        .await
        .expect("event should persist");
        db.query(
            "UPDATE type::record('distime_event_deliveries', $id) SET state = 'running', attempts = 12, claim_generation = 1",
        )
        .bind(("id", id.clone()))
        .await
        .expect("delivery should enter final-attempt state")
        .check()
        .expect("final-attempt state should persist");

        super::record_event_failure(&db, &id, 1, "terminal failure")
            .await
            .expect("terminal failure should be recorded");

        let mut response = db
            .query("SELECT state, payload FROM type::record('distime_event_deliveries', $id)")
            .bind(("id", id))
            .await
            .expect("delivery should be queryable")
            .check()
            .expect("delivery query should succeed");
        let rows: Vec<Value> = response.take(0).expect("delivery row should decode");
        assert_eq!(rows[0]["state"], "dead");
        assert_eq!(rows[0]["payload"], json!({}));
    }
}
