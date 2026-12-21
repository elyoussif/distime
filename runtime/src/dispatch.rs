use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use kernel::registry::{SystemHandle, SystemState, SystemsRegistry, Work, enqueue};
use serde_json::Value;

/// Resume replays dispatches. Discord's `s` is unique per session and
/// monotonic, so it identifies a *dispatch*, not an entity: two edits to the
/// same message are two sequences. `ready` means a fresh identify, where the
/// counter restarts -- clear the window there.
#[derive(Default)]
pub struct Dedupe {
    seen: HashSet<i64>,
    order: VecDeque<i64>,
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
}

/// The only consumer of the gateway's inbox. ONE task, so Discord's dispatch
/// order survives all the way to each system's queue. If this stalls on a
/// reload write lock, the gateway keeps heartbeating and the inbox buffers.
pub async fn dispatch_loop(
    mut rx: tokio::sync::mpsc::Receiver<discord::gateway::GatewayEvent>,
    registry: SystemsRegistry,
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
                    dispatch_event(&registry, &event.name, &event.payload, &home_guild, &mut dedupe, event.seq).await;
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
pub async fn dispatch_event(
    registry: &SystemsRegistry,
    event_name: &str,
    payload: &Value,
    home_guild: &str,
    dedupe: &mut Dedupe,
    seq: Option<i64>,
) {
    let guild = if matches!(event_name, "guild_create" | "guild_update" | "guild_delete") {
        payload["id"].as_str()
    } else {
        payload["guild_id"].as_str()
    };
    if let Some(g) = guild {
        if g != home_guild {
            tracing::debug!("dropping {event_name} from foreign guild {g}");
            return;
        }
    } else if event_name == "interaction_create" {
        tracing::debug!("dropping DM interaction -- distime is single-guild-scoped");
        return;
    } else if !matches!(event_name, "ready" | "resumed") {
        tracing::debug!("dropping {event_name} without guild_id -- single-guild scope");
        return;
    }

    if event_name == "ready" {
        dedupe.reset();
    }
    if let Some(seq) = seq
        && dedupe.seen(seq)
    {
        tracing::debug!("dropping replayed dispatch {seq} ({event_name})");
        return;
    }

    let table = registry.read().await;
    let mut handles: Vec<(String, SystemHandle, Arc<SystemState>)> = Vec::new();
    for (name, h) in table.iter() {
        let state = h.state.read().await.clone();
        handles.push((name.clone(), h.clone(), state));
    }
    drop(table);

    // The gateway advances session.sequence BEFORE emit, so a shed dispatch is
    // never replayed on resume -- it is lost. Remembering only fully-delivered
    // sequences keeps the window honest about what actually ran; the drop
    // counters are the receipt for the rest.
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
                    delivered &= enqueue(system, handle, work);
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
                    delivered &= enqueue(system, handle, Work::Interaction(payload.clone()));
                }
            }
            _ => {}
        }
    }

    for (system, handle, state) in &handles {
        if state.api_routes.events.iter().any(|route| route.name == event_name) {
            delivered &= enqueue(
                system,
                handle,
                Work::Event {
                    name: event_name.to_owned(),
                    payload: payload.clone(),
                },
            );
        }
    }

    if let Some(seq) = seq
        && delivered
    {
        dedupe.remember(seq);
    }
}
