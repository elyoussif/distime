use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use kernel::registry::{SystemHandle, SystemState, SystemsRegistry, Work, enqueue};
use serde_json::Value;

/// Resume replays dispatches. Discord's `s` is unique per session and
/// monotonic, so it identifies a *dispatch*, not an entity: two edits to the
/// same message are two sequences. A session identity also lets us reset the
/// window when a fresh Identify begins, even if its READY event was dropped.
#[derive(Default)]
pub struct Dedupe {
    seen: HashSet<i64>,
    order: VecDeque<i64>,
    session_id: Option<String>,
}

impl Dedupe {
    const CAP: usize = 4096;

    fn seen(&self, seq: i64) -> bool {
        self.seen.contains(&seq)
    }

    fn remember(&mut self, seq: i64) {
        if self.order.len() >= Self::CAP
            && let Some(old) = self.order.pop_front()
        {
            self.seen.remove(&old);
        }
        if self.seen.insert(seq) {
            self.order.push_back(seq);
        }
    }

    fn reset(&mut self) {
        self.seen.clear();
        self.order.clear();
    }

    fn observe_session(&mut self, session_id: Option<&str>) {
        let Some(session_id) = session_id else {
            return;
        };
        if self.session_id.as_deref() != Some(session_id) {
            self.reset();
            self.session_id = Some(session_id.to_owned());
        }
    }
}

/// The only consumer of the gateway's inbox. ONE task, so Discord's dispatch
/// order survives all the way to each system's queue. If this stalls on a
/// reload write lock, the gateway keeps heartbeating and the inbox buffers.
pub async fn dispatch_loop(
    mut rx: tokio::sync::mpsc::Receiver<discord::gateway::GatewayEvent>,
    registry: SystemsRegistry,
    database: database::Connection,
    home_guild: String,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut dedupe = Dedupe::default();

    loop {
        tokio::select! {
            _ = kernel::shutdown::wait(stop.clone()) => {
                let left = rx.len();
                if left > 0 {
                    tracing::warn!(left, "shutdown: gateway events never dispatched");
                }
                rx.close();
                return;
            }
            event = rx.recv() => match event {
                Some(event) => {
                    let discord::gateway::GatewayEvent {
                        name,
                        payload,
                        seq,
                        session_id,
                        ack,
                    } = event;
                    let delivered = dispatch_event_with_session(
                        &registry,
                        Some(&database),
                        &name,
                        &payload,
                        &home_guild,
                        &mut dedupe,
                        seq,
                        session_id.as_deref(),
                    )
                    .await;
                    if let Some(ack) = ack {
                        let _ = ack.send(delivered);
                    }
                }
                None => return,
            },
        }
    }
}

/// Work lands on each system's bounded channel; a saturated system sheds work
/// with a warning instead of spawning unbounded tasks. Routing is read from
/// the registry's LIVE route snapshots, so hot-reloads take effect without a
/// restart.
/// Dispatch one event without an explicit gateway session identity.
/// Kept as a stable helper for tests and external callers.
pub async fn dispatch_event(
    registry: &SystemsRegistry,
    event_name: &str,
    payload: &Value,
    home_guild: &str,
    dedupe: &mut Dedupe,
    seq: Option<i64>,
) {
    let _ = dispatch_event_with_session(registry, None, event_name, payload, home_guild, dedupe, seq, None).await;
}

async fn dispatch_event_with_session(
    registry: &SystemsRegistry,
    database: Option<&database::Connection>,
    event_name: &str,
    payload: &Value,
    home_guild: &str,
    dedupe: &mut Dedupe,
    seq: Option<i64>,
    session_id: Option<&str>,
) -> bool {
    dedupe.observe_session(session_id);

    let guild = if matches!(event_name, "guild_create" | "guild_update" | "guild_delete") {
        payload["id"].as_str()
    } else {
        payload["guild_id"].as_str()
    };
    if let Some(g) = guild {
        if g != home_guild {
            tracing::debug!("dropping {event_name} from foreign guild {g}");
            return true;
        }
    } else if event_name == "interaction_create" {
        tracing::debug!("dropping DM interaction -- distime is single-guild-scoped");
        return true;
    } else if !matches!(event_name, "ready" | "resumed") {
        tracing::debug!("dropping {event_name} without guild_id -- single-guild scope");
        return true;
    }

    if event_name == "ready" {
        dedupe.reset();
    }
    if let Some(seq) = seq
        && dedupe.seen(seq)
    {
        tracing::debug!("dropping replayed dispatch {seq} ({event_name})");
        return true;
    }

    let table = registry.read().await;
    let mut handles: Vec<(String, SystemHandle, Arc<SystemState>)> = Vec::new();
    for (name, h) in table.iter() {
        let state = h.state.read().await.clone();
        handles.push((name.clone(), h.clone(), state));
    }
    drop(table);

    // This function is the resume-checkpoint boundary. The gateway advances
    // session.sequence only after this returns true, so failed reservations
    // remain replayable. Remember only dispatches fully fanned out to every
    // matching event lane.
    let mut delivered = true;

    if event_name == "interaction_create" {
        let interaction_type = payload["type"].as_i64().unwrap_or(0);
        let data = &payload["data"];
        match interaction_type {
            2 | 4 => {
                let cmd = data["name"].as_str().unwrap_or_default();
                let owning = handles.iter().find(|(_, _, state)| {
                    state.api_routes.commands.contains_key(cmd)
                        || state
                            .api_routes
                            .commands
                            .keys()
                            .any(|key| key.starts_with(&format!("{cmd}/")))
                });
                if let Some((system, handle, _)) = owning {
                    let work = if interaction_type == 4 {
                        Work::Autocomplete(payload.clone())
                    } else {
                        Work::Interaction(payload.clone())
                    };
                    let _ = enqueue(system, handle, work);
                }
            }
            3 | 5 => {
                let custom_id = data["custom_id"].as_str().unwrap_or_default();
                let base = custom_id
                    .split_once(':')
                    .map(|(b, _)| b)
                    .unwrap_or(custom_id);
                let owning = handles
                    .iter()
                    .find(|(_, _, state)| {
                        state.api_routes.components.contains_key(base)
                            || state.api_routes.modals.contains_key(base)
                    })
                    .map(|(system, handle, _)| (system.clone(), handle.clone()));
                if let Some((system, handle)) = &owning {
                    let _ = enqueue(system, handle, Work::Interaction(payload.clone()));
                }
            }
            _ => {}
        }
    }

    let targets: Vec<_> = handles
        .iter()
        .filter(|(_, _, state)| state.api_routes.events.iter().any(|route| route.name == event_name))
        .map(|(system, handle, _)| (system.clone(), handle.clone()))
        .collect();

    if let Some(database) = database {
        let (Some(session_id), Some(sequence)) = (session_id, seq) else {
            tracing::error!(event = event_name, "cannot persist a gateway event without its session ID and sequence");
            return false;
        };
        let mut persisted = Vec::new();
        for (system, handle) in &targets {
            match crate::events::persist_delivery(database, session_id, sequence, system, event_name, payload).await {
                Ok(id) => persisted.push((handle.clone(), id)),
                Err(error) => {
                    tracing::error!(%system, event = event_name, %error, "could not persist observer event");
                    delivered = false;
                    break;
                }
            }
        }
        if delivered {
            for (handle, id) in persisted {
                if let Err(error) = crate::events::queue_delivery(database, &handle, &id, event_name, payload).await {
                    tracing::warn!(event = event_name, %id, %error, "durable observer event remains available to the reconciler");
                }
            }
        }
    } else {
        let mut permits = Vec::new();
        for (system, handle) in targets {
            match handle.lanes[kernel::registry::Lane::Event.idx()]
                .tx
                .clone()
                .reserve_owned()
                .await
            {
                Ok(permit) => permits.push((system, permit)),
                Err(_) => {
                    tracing::error!(system, event = event_name, "event worker queue closed before delivery");
                    delivered = false;
                    break;
                }
            }
        }
        if delivered {
            for (_system, permit) in permits {
                permit.send(Work::Event {
                    name: event_name.to_owned(),
                    payload: payload.clone(),
                    delivery_id: None,
                });
            }
        }
    }

    if let Some(seq) = seq
        && delivered
    {
        dedupe.remember(seq);
    }
    delivered
}

#[cfg(test)]
mod tests {
    use super::Dedupe;

    #[test]
    fn a_new_session_resets_seen_sequences_even_when_ready_was_dropped() {
        let mut dedupe = Dedupe::default();
        dedupe.observe_session(Some("session-a"));
        dedupe.remember(1);
        dedupe.remember(2);
        assert!(dedupe.seen(2));

        // The gateway's READY event is not required to reach dispatch_loop.
        dedupe.observe_session(Some("session-b"));
        assert!(!dedupe.seen(1));
        dedupe.remember(1);
        assert!(dedupe.seen(1));
    }

    #[test]
    fn a_resumed_session_keeps_its_dedupe_window() {
        let mut dedupe = Dedupe::default();
        dedupe.observe_session(Some("session-a"));
        dedupe.remember(7);
        dedupe.observe_session(Some("session-a"));
        assert!(dedupe.seen(7));
    }
}
