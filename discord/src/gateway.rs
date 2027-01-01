use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use futures_util::{Sink, SinkExt, StreamExt, stream::SplitStream};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    select,
    sync::{mpsc, oneshot},
    time::{Duration, Instant},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message},
};

/// Close codes after which reconnecting can never succeed (bad token,
/// invalid or disallowed intents, ...). Retrying would just hammer Discord.
const FATAL_CLOSE_CODES: [u16; 6] = [4004, 4010, 4011, 4012, 4013, 4014];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);

/// Discord says these sessions are gone: resuming them can only fail again.
const INVALID_SESSION_CODES: [u16; 3] = [4006, 4007, 4009];
const DEFAULT_GATEWAY: &str = "wss://gateway.discord.gg";

#[derive(Default)]
pub struct SessionInfo {
    pub session_id: Option<String>,
    pub resume_gateway_url: Option<String>,
    pub sequence: Option<i64>,
}

impl SessionInfo {
    pub fn can_resume(&self) -> bool {
        self.session_id.is_some() && self.sequence.is_some()
    }

    /// Resumable sessions reconnect to `resume_gateway_url`; anything else
    /// starts over on the default gateway and identifies.
    pub fn connect_url(&self) -> String {
        let base = match (&self.resume_gateway_url, self.can_resume()) {
            (Some(url), true) => url.as_str(),
            _ => DEFAULT_GATEWAY,
        };
        format!("{base}/?v=10&encoding=json")
    }

    /// Discord said the session is gone: forget all of it, URL included.
    pub fn invalidate(&mut self) {
        *self = SessionInfo::default();
    }

    /// READY always starts a fresh session. Clear the previous sequence before
    /// installing its new resume metadata so a failed READY acknowledgement
    /// cannot resume this session with the previous session's sequence.
    pub fn begin_ready(&mut self, session_id: Option<String>, resume_gateway_url: Option<String>) {
        self.invalidate();
        self.session_id = session_id;
        self.resume_gateway_url = resume_gateway_url;
    }
}

pub enum SessionEnd {
    Reconnect { reached_ready: bool },
    Fatal(String),
    Shutdown,
}

enum Wake {
    Frame(Option<Result<Message, WsError>>),
    Tick,
    Stop,
}

/// One dispatch (opcode 0) exactly as the gateway saw it: lowercase event
/// name plus payload. The gateway does not interpret it.
pub struct GatewayEvent {
    pub name: String,
    pub payload: Value,
    pub seq: Option<i64>,
    pub session_id: Option<String>,
    pub ack: Option<oneshot::Sender<bool>>,
}

/// The gateway's ONLY knowledge of the outside world. `emit` never awaits:
/// the wire protocol must not stall because a consumer is busy reloading.
/// A full inbox sheds events (counted) instead of blocking the socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GatewayState {
    Connecting = 0,
    Ready = 1,
    Reconnecting = 2,
    Stopping = 3,
    Failed = 4,
}

impl GatewayState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Ready => "ready",
            Self::Reconnecting => "reconnecting",
            Self::Stopping => "stopping",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone)]
pub struct EventSink {
    tx: mpsc::Sender<GatewayEvent>,
    dropped: Arc<AtomicU64>,
    state: Arc<std::sync::atomic::AtomicU8>,
}

impl EventSink {
    pub fn channel(capacity: usize) -> (Self, mpsc::Receiver<GatewayEvent>) {
        let (tx, rx) = mpsc::channel(capacity);
        (
            Self {
                tx,
                dropped: Arc::new(AtomicU64::new(0)),
                state: Arc::new(std::sync::atomic::AtomicU8::new(
                    GatewayState::Connecting as u8,
                )),
            },
            rx,
        )
    }

    /// Front-door drops, counted separately from per-system saturation.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn set_state(&self, state: GatewayState) {
        self.state.store(state as u8, Ordering::Relaxed);
    }

    pub fn state(&self) -> GatewayState {
        match self.state.load(Ordering::Relaxed) {
            1 => GatewayState::Ready,
            2 => GatewayState::Reconnecting,
            3 => GatewayState::Stopping,
            4 => GatewayState::Failed,
            _ => GatewayState::Connecting,
        }
    }

    /// Queue a gateway dispatch and wait for downstream confirmation. The
    /// bounded inbox deliberately applies backpressure instead of dropping.
    pub async fn emit_for_session(
        &self,
        session_id: Option<&str>,
        name: &str,
        payload: Value,
        seq: Option<i64>,
    ) -> Result<(), &'static str> {
        if matches!(name, "ready" | "resumed") {
            self.set_state(GatewayState::Ready);
        }
        let (ack_tx, ack_rx) = oneshot::channel();
        let event = GatewayEvent {
            name: name.to_owned(),
            payload,
            seq,
            session_id: session_id.map(str::to_owned),
            ack: Some(ack_tx),
        };
        if self.tx.send(event).await.is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return Err("gateway dispatch inbox has closed");
        }
        match ack_rx.await {
            Ok(true) => Ok(()),
            Ok(false) => Err("a destination worker queue has closed"),
            Err(_) => Err("gateway dispatcher stopped before acknowledging an event"),
        }
    }
}

/// Sub-second wall-clock noise, for jitter without pulling in a RNG.
fn subsec_fraction() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as f64 / 1_000_000_000.0)
        .unwrap_or(0.0)
}

async fn send<W>(writer: &mut W, payload: Value) -> Result<(), WsError>
where
    W: Sink<Message, Error = WsError> + Unpin,
{
    writer.send(Message::Text(payload.to_string().into())).await
}

pub fn backoff_delay(failures: u32) -> Duration {
    let base = Duration::from_secs(2);
    let exp = (base * 2u32.pow(failures.min(6))).min(Duration::from_secs(120));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    exp + Duration::from_millis((nanos % 1000) as u64)
}

type GatewaySocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Connect and complete the WebSocket upgrade within a bounded window.
/// Shutdown remains responsive even while DNS, TCP, TLS, or the HTTP upgrade
/// is stalled.
async fn connect_gateway(
    url: &str,
    timeout: Duration,
    stop: tokio::sync::watch::Receiver<bool>,
) -> Result<GatewaySocket, SessionEnd> {
    tokio::select! {
        _ = kernel::shutdown::wait(stop) => Err(SessionEnd::Shutdown),
        result = tokio::time::timeout(timeout, connect_async(url)) => match result {
            Ok(Ok((socket, _))) => Ok(socket),
            Ok(Err(error)) => {
                tracing::error!(error = ?error, "failed to connect to the gateway");
                Err(SessionEnd::Reconnect { reached_ready: false })
            }
            Err(_) => {
                tracing::warn!(timeout = ?timeout, "gateway connection timed out");
                Err(SessionEnd::Reconnect { reached_ready: false })
            }
        }
    }
}

pub async fn run_session(
    token: &str,
    intents: u64,
    presence: Option<&Value>,
    status: &str,
    session: &mut SessionInfo,
    out: &EventSink,
    stop: tokio::sync::watch::Receiver<bool>,
) -> SessionEnd {
    let url = session.connect_url();
    let socket = match connect_gateway(&url, CONNECT_TIMEOUT, stop.clone()).await {
        Ok(socket) => socket,
        Err(end) => return end,
    };
    let (mut write, mut read) = socket.split();
    tracing::info!("WebSocket handshake successful!");

    let started = Instant::now();
    let mut heartbeat_interval: Option<Duration> = None;
    // Before Hello this is the handshake deadline; after Hello it is the next
    // heartbeat. One variable, one meaning: "when must I act next".
    let mut next_heartbeat = started + HELLO_TIMEOUT;
    let mut heartbeat_acked = true;
    let mut reached_ready = false;
    let end = |reached_ready| SessionEnd::Reconnect { reached_ready };

    loop {
        async fn first(read: &mut SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>) -> Wake {
            Wake::Frame(read.next().await)
        }
        let deadline = next_heartbeat;
        let second = || async {
            tokio::time::sleep_until(deadline).await;
            Wake::Tick
        };
        let wake = select! {
            a = first(&mut read) => a,
            b = second() => b,
            _ = kernel::shutdown::wait(stop.clone()) => Wake::Stop,
        };

        let message = match wake {
            Wake::Stop => {
                // A normal close frame lets Discord release the session now
                // instead of waiting for a heartbeat timeout -- which matters
                // when the next process wants to identify immediately.
                tracing::info!("shutdown requested -- closing the gateway");
                let _ = tokio::time::timeout(Duration::from_millis(500), write.close()).await;
                return SessionEnd::Shutdown;
            }

            Wake::Tick => {
                let Some(interval) = heartbeat_interval else {
                    tracing::error!("gateway never sent Hello");
                    return end(reached_ready);
                };
                if !heartbeat_acked {
                    tracing::error!(
                        "missed heartbeat ACK -- connection appears dead, reconnecting"
                    );
                    return end(reached_ready);
                }
                if let Err(e) = send(&mut write, json!({ "op": 1, "d": session.sequence })).await {
                    tracing::error!(error = ?e, "failed to send heartbeat");
                    return end(reached_ready);
                }
                next_heartbeat = Instant::now() + interval;
                heartbeat_acked = false;
                continue;
            }
            Wake::Frame(None) => {
                tracing::error!("gateway closed the connection");
                return end(reached_ready);
            }
            Wake::Frame(Some(Err(e))) => {
                tracing::error!(error = ?e, "gateway read error");
                return end(reached_ready);
            }
            Wake::Frame(Some(Ok(message))) => message,
        };

        let text = match message {
            Message::Text(text) => text,
            Message::Close(frame) => {
                if let Some(frame) = frame {
                    let code = u16::from(frame.code);
                    if INVALID_SESSION_CODES.contains(&code) {
                        tracing::warn!(
                            "gateway closed with {code} -- session is gone, identifying fresh"
                        );
                        session.invalidate();
                    }

                    if FATAL_CLOSE_CODES.contains(&code) {
                        return SessionEnd::Fatal(format!(
                            "gateway closed with code {code}: {}",
                            frame.reason
                        ));
                    }
                    tracing::error!("gateway closed with code {code}: {}", frame.reason);
                }
                return end(reached_ready);
            }
            _ => continue,
        };

        let parsed: Value = match serde_json::from_str(&text) {
            Ok(payload) => payload,
            Err(e) => {
                tracing::error!(error = ?e, "received malformed gateway payload");
                return end(reached_ready);
            }
        };

        match parsed["op"].as_i64().unwrap_or(-1) {
            10 => {
                let Some(interval_ms) = parsed["d"]["heartbeat_interval"].as_u64() else {
                    tracing::error!("gateway Hello payload is missing heartbeat_interval");
                    return end(reached_ready);
                };
                let interval = Duration::from_millis(interval_ms);
                heartbeat_interval = Some(interval);
                // Discord asks for the FIRST heartbeat at interval * jitter so
                // a fleet of bots reconnecting together does not synchronize.
                next_heartbeat = Instant::now() + interval.mul_f64(subsec_fraction());

                let payload = if session.session_id.is_some() && session.sequence.is_some() {
                    json!({ "op": 6, "d": {
                        "token": token,
                        "session_id": session.session_id,
                        "seq": session.sequence,
                    }})
                } else {
                    json!({ "op": 2, "d": {
                        "token": token,
                        "intents": intents,
                        "properties": { "os": "linux", "browser": "distime", "device": "distime" },
                        "presence": {
                            "activities": presence.map(|p| vec![p.clone()]).unwrap_or_default(),
                            "status": status,
                            "since": Value::Null,
                            "afk": false,
                        },
                    }})
                };
                if let Err(e) = send(&mut write, payload).await {
                    tracing::error!(error = ?e, "failed to send Identify/Resume");
                    return end(reached_ready);
                }
            }
            // Discord asked for a heartbeat right now.
            1 => {
                if let Err(e) = send(&mut write, json!({ "op": 1, "d": session.sequence })).await {
                    tracing::error!(error = ?e, "failed to send heartbeat");
                    return end(reached_ready);
                }
                // Re-arm the clock: without this the regular tick fires right
                // after and double-sends.
                if let Some(interval) = heartbeat_interval {
                    next_heartbeat = Instant::now() + interval;
                    heartbeat_acked = false;
                }
            }
            11 => heartbeat_acked = true,
            7 => {
                tracing::error!("gateway requested a reconnect");
                return end(reached_ready);
            }
            9 => {
                let resumable = parsed["d"].as_bool().unwrap_or(false);
                tracing::error!("invalid session (resumable: {resumable})");
                if !resumable {
                    session.invalidate();
                }
                return end(reached_ready);
            }
            0 => {
                let dispatch_sequence = parsed["s"].as_i64();
                if let Some(event) = parsed["t"].as_str() {
                    match event {
                        "READY" => {
                            reached_ready = true;
                            session.begin_ready(
                                parsed["d"]["session_id"].as_str().map(String::from),
                                parsed["d"]["resume_gateway_url"].as_str().map(String::from),
                            );
                        }
                        "RESUMED" => reached_ready = true,
                        _ => {}
                    }

                    // Never checkpoint a dispatch before all matching system
                    // queues accept it. If backpressure lasts until the next
                    // heartbeat, reconnect from the previous sequence so this
                    // event can be replayed rather than silently skipped.
                    match tokio::time::timeout_at(
                        next_heartbeat,
                        out.emit_for_session(
                            session.session_id.as_deref(),
                            &event.to_lowercase(),
                            parsed["d"].clone(),
                            dispatch_sequence,
                        ),
                    )
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            tracing::error!(%error, "gateway dispatch was not acknowledged; reconnecting without advancing the resume sequence");
                            return end(reached_ready);
                        }
                        Err(_) => {
                            tracing::warn!(
                                "gateway dispatch backpressure reached the next heartbeat deadline; reconnecting to replay the unacknowledged dispatch"
                            );
                            return end(reached_ready);
                        }
                    }
                }
                if let Some(seq) = dispatch_sequence {
                    session.sequence = Some(seq);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn fresh_ready_session_discards_the_previous_resume_sequence() {
        let mut session = SessionInfo {
            session_id: Some("old-session".into()),
            resume_gateway_url: Some("wss://old-gateway.example".into()),
            sequence: Some(91),
        };

        session.begin_ready(
            Some("new-session".into()),
            Some("wss://new-gateway.example".into()),
        );

        assert_eq!(session.session_id.as_deref(), Some("new-session"));
        assert_eq!(
            session.resume_gateway_url.as_deref(),
            Some("wss://new-gateway.example")
        );
        assert_eq!(session.sequence, None);
        assert!(!session.can_resume());
    }

    #[tokio::test]
    async fn invalid_non_resumable_session_clears_resume_metadata() {
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_async;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local gateway listener should bind");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let server = tokio::spawn(async move {
            let (stream, _) = listener
                .accept()
                .await
                .expect("gateway client should connect");
            let mut socket = accept_async(stream)
                .await
                .expect("gateway WebSocket upgrade should succeed");
            socket
                .send(Message::Text(
                    json!({ "op": 10, "d": { "heartbeat_interval": 60_000 } })
                        .to_string()
                        .into(),
                ))
                .await
                .expect("gateway Hello should be sent");

            let identify = socket
                .next()
                .await
                .expect("client should send Resume")
                .expect("Resume frame should be valid");
            let Message::Text(identify) = identify else {
                panic!("client should send a JSON Resume frame");
            };
            let identify: Value =
                serde_json::from_str(identify.as_str()).expect("Resume payload should be JSON");
            assert_eq!(identify["op"], 6);
            assert_eq!(identify["d"]["token"], "test-token");
            assert_eq!(identify["d"]["session_id"], "session-before-invalid");
            assert_eq!(identify["d"]["seq"], 41);

            socket
                .send(Message::Text(
                    json!({ "op": 9, "d": false }).to_string().into(),
                ))
                .await
                .expect("non-resumable Invalid Session should be sent");
        });

        let mut session = SessionInfo {
            session_id: Some("session-before-invalid".into()),
            resume_gateway_url: Some(format!("ws://{address}")),
            sequence: Some(41),
        };
        let (sink, _receiver) = EventSink::channel(1);
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);
        let result = run_session(
            "test-token",
            0,
            None,
            "online",
            &mut session,
            &sink,
            stop_rx,
        )
        .await;
        server.await.expect("mock gateway should finish");

        assert!(matches!(
            result,
            SessionEnd::Reconnect {
                reached_ready: false
            }
        ));
        assert!(!session.can_resume());
        assert_eq!(session.session_id, None);
        assert_eq!(session.resume_gateway_url, None);
        assert_eq!(session.sequence, None);
    }

    #[tokio::test]
    async fn unacknowledged_dispatch_does_not_advance_the_resume_sequence() {
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_async;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local gateway listener should bind");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let (send_dispatch, receive_dispatch) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener
                .accept()
                .await
                .expect("gateway client should connect");
            let mut socket = accept_async(stream)
                .await
                .expect("gateway WebSocket upgrade should succeed");
            socket
                .send(Message::Text(
                    json!({ "op": 10, "d": { "heartbeat_interval": 2_000 } })
                        .to_string()
                        .into(),
                ))
                .await
                .expect("gateway Hello should be sent");

            let resume = socket
                .next()
                .await
                .expect("client should send Resume")
                .expect("Resume frame should be valid");
            let Message::Text(resume) = resume else {
                panic!("client should send a JSON Resume frame");
            };
            let resume: Value =
                serde_json::from_str(resume.as_str()).expect("Resume payload should be JSON");
            assert_eq!(resume["op"], 6);
            assert_eq!(resume["d"]["session_id"], "replay-session");
            assert_eq!(resume["d"]["seq"], 0);

            // Reset the heartbeat deadline so the test has a full interval
            // after the RESUMED event is acknowledged.
            socket
                .send(Message::Text(
                    json!({ "op": 1, "d": null }).to_string().into(),
                ))
                .await
                .expect("server heartbeat request should be sent");
            let heartbeat = socket
                .next()
                .await
                .expect("client should answer the heartbeat request")
                .expect("heartbeat frame should be valid");
            let Message::Text(heartbeat) = heartbeat else {
                panic!("client heartbeat should be a JSON frame");
            };
            let heartbeat: Value =
                serde_json::from_str(heartbeat.as_str()).expect("heartbeat payload should be JSON");
            assert_eq!(heartbeat["op"], 1);

            socket
                .send(Message::Text(
                    json!({ "op": 0, "s": 1, "t": "RESUMED", "d": {} })
                        .to_string()
                        .into(),
                ))
                .await
                .expect("RESUMED dispatch should be sent");
            receive_dispatch
                .await
                .expect("test should authorize the unacknowledged dispatch");
            socket
                .send(Message::Text(
                    json!({
                        "op": 0,
                        "s": 2,
                        "t": "MESSAGE_CREATE",
                        "d": { "id": "message-2" }
                    })
                    .to_string()
                    .into(),
                ))
                .await
                .expect("second dispatch should be sent");
        });

        let mut session = SessionInfo {
            session_id: Some("replay-session".into()),
            resume_gateway_url: Some(format!("ws://{address}")),
            sequence: Some(0),
        };
        let (sink, mut receiver) = EventSink::channel(2);
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);
        let gateway = tokio::spawn(async move {
            let result = run_session(
                "test-token",
                0,
                None,
                "online",
                &mut session,
                &sink,
                stop_rx,
            )
            .await;
            (result, session)
        });

        let resumed = receiver
            .recv()
            .await
            .expect("RESUMED should be dispatched to the application");
        assert_eq!(resumed.name, "resumed");
        assert_eq!(resumed.seq, Some(1));
        resumed
            .ack
            .expect("RESUMED dispatch should require acknowledgement")
            .send(true)
            .expect("RESUMED dispatch should be acknowledged");
        send_dispatch
            .send(())
            .expect("mock gateway should still be waiting for the next dispatch");

        let unacknowledged = receiver
            .recv()
            .await
            .expect("second dispatch should reach the application");
        assert_eq!(unacknowledged.name, "message_create");
        assert_eq!(unacknowledged.seq, Some(2));
        let _hold_ack = unacknowledged
            .ack
            .expect("second dispatch should require acknowledgement");

        let (result, session) = tokio::time::timeout(Duration::from_secs(4), gateway)
            .await
            .expect("gateway should reconnect when dispatch acknowledgement misses heartbeat")
            .expect("gateway task should not panic");
        assert!(matches!(
            result,
            SessionEnd::Reconnect {
                reached_ready: true
            }
        ));
        assert_eq!(
            session.sequence,
            Some(1),
            "an unacknowledged dispatch must not be checkpointed for Resume"
        );
        server.await.expect("mock gateway should finish");
    }

    #[tokio::test]
    async fn websocket_upgrade_timeout_releases_a_stalled_connection() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local test listener should bind");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("client should connect");
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(stream);
        });
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);

        let result = connect_gateway(
            &format!("ws://{address}"),
            Duration::from_millis(20),
            stop_rx,
        )
        .await;

        assert!(matches!(
            result,
            Err(SessionEnd::Reconnect {
                reached_ready: false
            })
        ));
        server.abort();
    }

    #[tokio::test]
    async fn shutdown_cancels_a_stalled_websocket_upgrade() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local test listener should bind");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let connecting = tokio::spawn(async move {
            connect_gateway(&format!("ws://{address}"), Duration::from_secs(30), stop_rx).await
        });
        let (_stream, _) = listener.accept().await.expect("client should connect");
        stop.send(true).expect("shutdown receiver should be alive");

        let result = connecting
            .await
            .expect("connector task should finish after shutdown");
        assert!(matches!(result, Err(SessionEnd::Shutdown)));
    }

    #[tokio::test]
    async fn ready_dispatch_updates_shared_gateway_state_after_acknowledgement() {
        let (sink, mut receiver) = EventSink::channel(1);
        assert_eq!(sink.state(), GatewayState::Connecting);
        let state = sink.clone();

        let sending = tokio::spawn(async move {
            sink.emit_for_session(Some("session-a"), "ready", serde_json::json!({}), Some(1))
                .await
        });
        let event = receiver.recv().await.unwrap();
        assert_eq!(event.name, "ready");
        assert_eq!(event.session_id.as_deref(), Some("session-a"));
        assert_eq!(event.seq, Some(1));
        event.ack.unwrap().send(true).unwrap();
        assert_eq!(sending.await.unwrap(), Ok(()));
        assert_eq!(state.state(), GatewayState::Ready);
    }

    #[tokio::test]
    async fn rejected_dispatch_is_not_reported_as_accepted() {
        let (sink, mut receiver) = EventSink::channel(1);
        let sending = tokio::spawn(async move {
            sink.emit_for_session(
                Some("session-a"),
                "message_create",
                serde_json::json!({}),
                Some(3),
            )
            .await
        });
        let event = receiver.recv().await.unwrap();
        event.ack.unwrap().send(false).unwrap();
        assert_eq!(
            sending.await.unwrap(),
            Err("a destination worker queue has closed")
        );
    }
}
