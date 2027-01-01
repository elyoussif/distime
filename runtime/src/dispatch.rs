use std::{
    borrow::Cow,
    collections::{HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use futures_util::FutureExt;
use kernel::registry::{SystemHandle, SystemState, SystemsRegistry, Work, enqueue};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};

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
    rx: mpsc::Receiver<discord::gateway::GatewayEvent>,
    registry: SystemsRegistry,
    database: database::Connection,
    client: Arc<discord::http::DiscordClient>,
    home_guild: String,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    dispatch_loop_shared(
        Arc::new(Mutex::new(rx)),
        registry,
        database,
        client,
        home_guild,
        stop,
    )
    .await;
}

async fn dispatch_loop_shared(
    rx: Arc<Mutex<mpsc::Receiver<discord::gateway::GatewayEvent>>>,
    registry: SystemsRegistry,
    database: database::Connection,
    client: Arc<discord::http::DiscordClient>,
    home_guild: String,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut dedupe = Dedupe::default();

    loop {
        tokio::select! {
            _ = kernel::shutdown::wait(stop.clone()) => {
                let mut receiver = rx.lock().await;
                let left = receiver.len();
                if left > 0 {
                    tracing::warn!(left, "shutdown: gateway events never dispatched");
                }
                receiver.close();
                return;
            }
            event = receive_gateway_event(&rx) => match event {
                Some(event) => {
                    let discord::gateway::GatewayEvent {
                        name,
                        payload,
                        seq,
                        session_id,
                        ack,
                    } = event;
                    let result = std::panic::AssertUnwindSafe(dispatch_event_with_session(
                        &registry,
                        Some(&client),
                        Some(&database),
                        &name,
                        &payload,
                        &home_guild,
                        &mut dedupe,
                        seq,
                        session_id.as_deref(),
                    ))
                    .catch_unwind()
                    .await;
                    let delivered = match result {
                        Ok(delivered) => delivered,
                        Err(_) => {
                            tracing::error!(
                                event = %name,
                                sequence = ?seq,
                                "dispatcher panicked while routing a gateway event; requesting replay"
                            );
                            false
                        }
                    };
                    if let Some(ack) = ack {
                        let _ = ack.send(delivered);
                    }
                }
                None => return,
            },
        }
    }
}

async fn receive_gateway_event(
    receiver: &Arc<Mutex<mpsc::Receiver<discord::gateway::GatewayEvent>>>,
) -> Option<discord::gateway::GatewayEvent> {
    receiver.lock().await.recv().await
}

const DISPATCH_RESTART_BASE: Duration = Duration::from_millis(100);
const DISPATCH_RESTART_MAX: Duration = Duration::from_secs(5);

fn dispatch_restart_delay(failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(6);
    (DISPATCH_RESTART_BASE * 2u32.pow(exponent)).min(DISPATCH_RESTART_MAX)
}

/// Keep the gateway event consumer alive if its task exits unexpectedly.
/// The receiver stays outside the child task so buffered events survive a
/// replacement. An event dequeued before a crash is replayed because its
/// acknowledgement sender is dropped and Discord's sequence is not advanced.
pub fn spawn_dispatcher(
    rx: mpsc::Receiver<discord::gateway::GatewayEvent>,
    registry: SystemsRegistry,
    database: database::Connection,
    client: Arc<discord::http::DiscordClient>,
    home_guild: String,
    stop: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let rx = Arc::new(Mutex::new(rx));
    tokio::spawn(async move {
        let mut failures = 0u32;
        loop {
            if *stop.borrow() {
                return;
            }
            let task = tokio::spawn(dispatch_loop_shared(
                rx.clone(),
                registry.clone(),
                database.clone(),
                client.clone(),
                home_guild.clone(),
                stop.clone(),
            ));
            let result = task.await;

            if *stop.borrow() || rx.lock().await.is_closed() {
                return;
            }

            failures = failures.saturating_add(1);
            match result {
                Ok(()) => tracing::error!(
                    restarts = failures,
                    "gateway dispatcher exited unexpectedly; replacing it"
                ),
                Err(error) => tracing::error!(
                    restarts = failures,
                    %error,
                    "gateway dispatcher task failed; replacing it"
                ),
            }
            let delay = dispatch_restart_delay(failures);
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = kernel::shutdown::wait(stop.clone()) => return,
            }
        }
    })
}

#[cfg(test)]
mod dispatcher_supervisor_tests {
    use super::{DISPATCH_RESTART_BASE, DISPATCH_RESTART_MAX, dispatch_restart_delay};

    #[test]
    fn dispatcher_restart_backoff_is_bounded() {
        assert_eq!(dispatch_restart_delay(1), DISPATCH_RESTART_BASE);
        assert_eq!(dispatch_restart_delay(2), DISPATCH_RESTART_BASE * 2);
        assert_eq!(dispatch_restart_delay(7), DISPATCH_RESTART_MAX);
        assert_eq!(dispatch_restart_delay(30), DISPATCH_RESTART_MAX);
    }
}

/// Work lands on each system's bounded channel; a saturated system sheds work
/// with a warning instead of spawning unbounded tasks. Routing is read from
/// the registry's LIVE route snapshots, so hot-reloads take effect without a
/// restart.
/// Complete an interaction that cannot be admitted to a worker immediately.
/// Autocomplete has a different callback contract: an empty choice list is a
/// valid response, whereas message-based interactions receive an ephemeral
/// overload/stale-route explanation.
async fn reject_interaction(
    client: Option<&Arc<discord::http::DiscordClient>>,
    payload: &Value,
    interaction_type: i64,
    notice: &str,
) -> bool {
    let Some(client) = client else {
        return false;
    };
    let (Some(id), Some(token)) = (payload["id"].as_str(), payload["token"].as_str()) else {
        tracing::error!(
            interaction_type,
            "cannot acknowledge an interaction with a missing ID or token; dropping malformed dispatch"
        );
        return true;
    };

    let data = if interaction_type == 4 {
        json!({ "choices": [] })
    } else {
        match discord::interaction::message_payload(json!({
            "content": notice,
            "ephemeral": true,
        })) {
            Ok(data) => data,
            Err(error) => {
                tracing::error!(%error, interaction_type, "could not construct an overload response; dropping malformed dispatch");
                return true;
            }
        }
    };
    let response_type = if interaction_type == 4 { 8 } else { 4 };
    let body = json!({ "type": response_type, "data": data });
    let path = format!("/interactions/{id}/{token}/callback");

    match client
        .call(discord::http::Method::Post, &path, Some(&body), false)
        .await
    {
        Ok(_) => true,
        Err(discord::http::DiscordError::Api {
            status,
            code,
            message,
            ..
        }) if (400..500).contains(&status) && status != 429 => {
            // A permanent rejection (most notably Unknown Interaction) cannot
            // be repaired by replaying the Gateway sequence. Report it and
            // checkpoint this dispatch so one expired token cannot wedge the
            // whole session.
            tracing::error!(
                interaction_type,
                status,
                code,
                %message,
                "Discord permanently rejected an overload callback; acknowledging the terminal dispatch"
            );
            true
        }
        Err(error) => {
            // Transport failures, server errors, and rate limits may recover.
            // Leave the Gateway sequence replayable rather than pretending the
            // interaction received a response.
            tracing::error!(%error, interaction_type, "could not acknowledge an interaction rejected by worker admission");
            false
        }
    }
}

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
    let _ = dispatch_event_with_session(
        registry, None, None, event_name, payload, home_guild, dedupe, seq, None,
    )
    .await;
}

fn project_gateway_payload<'a>(
    event_name: &str,
    payload: &'a Value,
    client: Option<&discord::http::DiscordClient>,
    home_guild: &str,
) -> Cow<'a, Value> {
    if !matches!(event_name, "invite_create" | "invite_delete") {
        return Cow::Borrowed(payload);
    }

    let mut projected = payload.clone();
    if let Some(fields) = projected.as_object_mut() {
        // Ignore any source-supplied fingerprint, then remove the raw code
        // before this payload can reach inbox persistence or project code.
        fields.remove("code_fingerprint");
        let guild_id = fields
            .get("guild_id")
            .and_then(Value::as_str)
            .unwrap_or(home_guild)
            .to_owned();
        fields.insert("guild_id".to_owned(), Value::String(guild_id.clone()));
        let code = fields
            .remove("code")
            .and_then(|value| value.as_str().map(str::to_owned));
        if let (Some(code), Some(client)) = (code, client) {
            fields.insert(
                "code_fingerprint".to_owned(),
                Value::String(client.fingerprint_invite_code(Some(&guild_id), &code)),
            );
        }
    }
    Cow::Owned(projected)
}

async fn dispatch_event_with_session(
    registry: &SystemsRegistry,
    client: Option<&Arc<discord::http::DiscordClient>>,
    database: Option<&database::Connection>,
    event_name: &str,
    payload: &Value,
    home_guild: &str,
    dedupe: &mut Dedupe,
    seq: Option<i64>,
    session_id: Option<&str>,
) -> bool {
    let projected_payload =
        project_gateway_payload(event_name, payload, client.map(Arc::as_ref), home_guild);
    let payload = projected_payload.as_ref();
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
    // matching event lane and interactive route have accepted their work.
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
                    let lane = if interaction_type == 4 {
                        kernel::registry::Lane::Autocomplete
                    } else {
                        kernel::registry::Lane::Interaction
                    };
                    if let Some(permit) = handle.try_admit(lane) {
                        let work = if interaction_type == 4 {
                            Work::Autocomplete(payload.clone(), Some(permit))
                        } else {
                            Work::Interaction(payload.clone(), Some(permit))
                        };
                        if !enqueue(system, handle, work) {
                            tracing::warn!(
                                system = %system,
                                interaction_type,
                                command = cmd,
                                "interaction queue is closed; responding without running the handler"
                            );
                            delivered = reject_interaction(
                                client,
                                payload,
                                interaction_type,
                                "Distime could not accept this interaction. Please try again.",
                            )
                            .await;
                        }
                    } else {
                        tracing::warn!(
                            system = %system,
                            interaction_type,
                            command = cmd,
                            "all interaction workers are busy; rejecting before the Discord deadline"
                        );
                        delivered = reject_interaction(
                            client,
                            payload,
                            interaction_type,
                            "Distime is busy right now. Please try again in a moment.",
                        )
                        .await;
                    }
                } else {
                    delivered = reject_interaction(
                        client,
                        payload,
                        interaction_type,
                        "This command is no longer available. Please run it again.",
                    )
                    .await;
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
                    if let Some(permit) = handle.try_admit(kernel::registry::Lane::Interaction) {
                        if !enqueue(
                            system,
                            handle,
                            Work::Interaction(payload.clone(), Some(permit)),
                        ) {
                            tracing::warn!(
                                system = %system,
                                custom_id = base,
                                "component queue is closed; responding without running the handler"
                            );
                            delivered = reject_interaction(
                                client,
                                payload,
                                interaction_type,
                                "Distime could not accept this interaction. Please try again.",
                            )
                            .await;
                        }
                    } else {
                        tracing::warn!(
                            system = %system,
                            custom_id = base,
                            "all interaction workers are busy; rejecting before the Discord deadline"
                        );
                        delivered = reject_interaction(
                            client,
                            payload,
                            interaction_type,
                            "Distime is busy right now. Please try again in a moment.",
                        )
                        .await;
                    }
                } else {
                    delivered = reject_interaction(
                        client,
                        payload,
                        interaction_type,
                        "This interaction is no longer available. Please run the command again.",
                    )
                    .await;
                }
            }
            _ => {}
        }
    }

    let targets: Vec<_> = handles
        .iter()
        .filter(|(_, _, state)| {
            state
                .api_routes
                .events
                .iter()
                .any(|route| route.name == event_name)
        })
        .map(|(system, handle, _)| (system.clone(), handle.clone()))
        .collect();

    if let Some(database) = database {
        let (Some(session_id), Some(sequence)) = (session_id, seq) else {
            tracing::error!(
                event = event_name,
                "cannot persist a gateway event without its session ID and sequence"
            );
            return false;
        };
        let mut persisted = Vec::new();
        for (system, handle) in &targets {
            match crate::events::persist_delivery(
                database, session_id, sequence, system, event_name, payload,
            )
            .await
            {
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
                if let Err(error) =
                    crate::events::queue_delivery(database, &handle, &id, event_name, payload).await
                {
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
                    tracing::error!(
                        system,
                        event = event_name,
                        "event worker queue closed before delivery"
                    );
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
                    claim_generation: None,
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
    use super::{Dedupe, dispatch_event_with_session, project_gateway_payload, reject_interaction};
    use kernel::registry::{Lane, SystemHandle, SystemState, SystemsRegistry};
    use manifest::{
        resolve::{CommandRoute, RouteTable},
        types::RouteMiddleware,
    };
    use serde_json::{Map, Value, json};
    use std::{collections::HashMap, sync::Arc};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::RwLock,
        task::JoinHandle,
    };

    fn route() -> CommandRoute {
        CommandRoute {
            system: "app".into(),
            id: "tst".into(),
            api: None,
            render: None,
            pinned: Map::new(),
            middleware: RouteMiddleware::default(),
        }
    }

    async fn callback_server(
        expected: usize,
        response_status: u16,
        response_body: &'static str,
    ) -> (Arc<discord::http::DiscordClient>, JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock callback server should bind");
        let address = listener
            .local_addr()
            .expect("mock callback server should have an address");

        let task = tokio::spawn(async move {
            let mut callbacks = Vec::with_capacity(expected);
            for _ in 0..expected {
                let (mut stream, _) = listener
                    .accept()
                    .await
                    .expect("Discord client should connect to the mock server");
                let mut request = Vec::new();
                let (body_start, body_length) = loop {
                    let mut buffer = [0u8; 4096];
                    let read = stream
                        .read(&mut buffer)
                        .await
                        .expect("mock server should read the callback request");
                    assert_ne!(read, 0, "callback request ended before its body arrived");
                    request.extend_from_slice(&buffer[..read]);

                    if let Some(header_end) =
                        request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&request[..header_end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .expect("callback request should include Content-Length");
                        let body_start = header_end + 4;
                        if request.len() >= body_start + length {
                            break (body_start, length);
                        }
                    }
                };

                callbacks.push(
                    serde_json::from_slice(&request[body_start..body_start + body_length])
                        .expect("callback request should contain valid JSON"),
                );
                let reason = match response_status {
                    204 => "No Content",
                    404 => "Not Found",
                    500 => "Internal Server Error",
                    _ => "Test Response",
                };
                let response = format!(
                    "HTTP/1.1 {response_status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len()
                );
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("mock server should finish the callback response");
            }
            callbacks
        });

        let client = Arc::new(
            discord::http::DiscordClient::with_base(
                "test-token".into(),
                format!("http://{address}"),
            )
            .expect("mock Discord client should be constructed"),
        );
        (client, task)
    }

    fn interaction_payload(interaction_type: i64) -> Value {
        let data = match interaction_type {
            3 | 5 => json!({ "custom_id": "panel:state-token" }),
            _ => json!({ "name": "inspect" }),
        };
        json!({
            "id": "123456789012345678",
            "application_id": "123456789012345678",
            "token": "interaction-token",
            "guild_id": "guild-1",
            "type": interaction_type,
            "data": data
        })
    }

    async fn dispatch_with_full_lane(
        routes: RouteTable,
        lane: Lane,
        payload: Value,
        client: &Arc<discord::http::DiscordClient>,
    ) -> bool {
        let state = Arc::new(SystemState {
            api_routes: routes,
            ..SystemState::default()
        });
        let (handle, receivers) = SystemHandle::channel(state);
        let _admissions: Vec<_> = (0..lane.concurrency())
            .map(|_| {
                handle
                    .try_admit(lane)
                    .expect("test should occupy every worker admission slot")
            })
            .collect();

        // Keep receivers alive while all worker slots are held by the test.
        let _receivers = receivers;
        let registry: SystemsRegistry =
            Arc::new(RwLock::new(HashMap::from([("app".to_owned(), handle)])));
        let mut dedupe = Dedupe::default();

        dispatch_event_with_session(
            &registry,
            Some(client),
            None,
            "interaction_create",
            &payload,
            "guild-1",
            &mut dedupe,
            Some(7),
            Some("session-1"),
        )
        .await
    }

    #[tokio::test]
    async fn saturated_interaction_lanes_use_protocol_correct_rejection_callbacks() {
        let (client, callbacks) = callback_server(3, 204, "").await;

        let mut commands = RouteTable::default();
        commands.commands.insert("inspect".into(), route());
        assert!(
            dispatch_with_full_lane(
                commands.clone(),
                Lane::Interaction,
                interaction_payload(2),
                &client,
            )
            .await,
            "a command rejected for overload is delivered once Discord accepts its response"
        );

        assert!(
            dispatch_with_full_lane(
                commands,
                Lane::Autocomplete,
                interaction_payload(4),
                &client,
            )
            .await,
            "an autocomplete rejected for overload is delivered once Discord accepts its response"
        );

        let mut components = RouteTable::default();
        components.components.insert("panel".into(), route());
        assert!(
            dispatch_with_full_lane(
                components,
                Lane::Interaction,
                interaction_payload(3),
                &client,
            )
            .await,
            "a component rejected for overload is delivered once Discord accepts its response"
        );

        let callbacks = callbacks
            .await
            .expect("mock Discord callback server should finish");
        assert_eq!(callbacks.len(), 3);
        assert_eq!(callbacks[0]["type"], 4);
        assert_eq!(
            callbacks[0]["data"]["content"],
            "Distime is busy right now. Please try again in a moment."
        );
        assert_eq!(
            callbacks[0]["data"]["flags"].as_u64().unwrap() & (1 << 6),
            1 << 6,
            "command overload responses should be ephemeral"
        );
        assert_eq!(callbacks[1]["type"], 8);
        assert_eq!(callbacks[1]["data"]["choices"], json!([]));
        assert_eq!(callbacks[2]["type"], 4);
        assert_eq!(
            callbacks[2]["data"]["content"],
            "Distime is busy right now. Please try again in a moment."
        );
    }

    #[tokio::test]
    async fn permanent_discord_rejection_does_not_replay_an_expired_interaction() {
        let (client, callbacks) = callback_server(
            1,
            404,
            r#"{ "code": 10062, "message": "Unknown interaction" }"#,
        )
        .await;

        assert!(
            reject_interaction(
                Some(&client),
                &interaction_payload(2),
                2,
                "Distime is busy right now. Please try again in a moment.",
            )
            .await,
            "a terminal Discord 4xx response must not wedge the Gateway session"
        );

        let callbacks = callbacks
            .await
            .expect("mock Discord callback server should finish");
        assert_eq!(callbacks.len(), 1);
        assert_eq!(callbacks[0]["type"], 4);
    }

    #[tokio::test]
    async fn transient_discord_server_error_keeps_the_dispatch_replayable() {
        let (client, callbacks) =
            callback_server(1, 500, r#"{ "message": "temporary server failure" }"#).await;

        assert!(
            !reject_interaction(
                Some(&client),
                &interaction_payload(2),
                2,
                "Distime is busy right now. Please try again in a moment.",
            )
            .await,
            "a server error may recover and should keep the Gateway sequence replayable"
        );

        let callbacks = callbacks
            .await
            .expect("mock Discord callback server should finish");
        assert_eq!(callbacks.len(), 1);
        assert_eq!(callbacks[0]["type"], 4);
    }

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

    #[test]
    fn invite_event_payloads_drop_raw_codes_before_any_durable_dispatch() {
        let client = discord::http::DiscordClient::with_base(
            "test-bot-token".to_owned(),
            "https://discord.invalid/api/v10".to_owned(),
        )
        .expect("test client should construct");
        let create = json!({
            "guild_id": "10000000000000001",
            "channel_id": "10000000000000002",
            "code": "raw-invite-code"
        });
        let projected_create =
            project_gateway_payload("invite_create", &create, Some(&client), "10000000000000001");
        assert!(projected_create.get("code").is_none());
        let fingerprint = projected_create["code_fingerprint"]
            .as_str()
            .expect("a keyed fingerprint should be attached");

        let delete = json!({
            "guild_id": "10000000000000001",
            "channel_id": "10000000000000002",
            "code": "raw-invite-code"
        });
        let projected_delete =
            project_gateway_payload("invite_delete", &delete, Some(&client), "10000000000000001");
        assert!(projected_delete.get("code").is_none());
        assert_eq!(
            projected_delete["code_fingerprint"].as_str(),
            Some(fingerprint)
        );

        let without_secret =
            project_gateway_payload("invite_create", &create, None, "10000000000000001");
        assert!(without_secret.get("code").is_none());
        assert!(without_secret.get("code_fingerprint").is_none());
        assert_eq!(without_secret["guild_id"], "10000000000000001");

        let ordinary = project_gateway_payload(
            "message_create",
            &create,
            Some(&client),
            "10000000000000001",
        );
        assert_eq!(ordinary.as_ref(), &create);
    }
}
