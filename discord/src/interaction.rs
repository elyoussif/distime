use std::sync::Arc;

use crate::http::{DiscordClient, Method, Upload};
use diagnostics::{self, Error};

use manifest::types::Defer;
use serde_json::{Value, json};
use tokio::sync::RwLock;

const EPHEMERAL: u64 = 1 << 6;
const COMPONENTS_V2: u64 = 1 << 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Command,
    Component,
    Autocomplete,
    Modal,
}

impl Kind {
    pub fn from_type(interaction_type: i64) -> Option<Self> {
        match interaction_type {
            2 => Some(Kind::Command),
            3 => Some(Kind::Component),
            4 => Some(Kind::Autocomplete),
            5 => Some(Kind::Modal),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Fresh,
    Deferred,
    DeferredUpdate,
    Responded,
    Shown,
}

/// Everything one interaction needs to talk back to Discord, plus the
/// response state machine. Constructed straight from the interaction JSON.
pub struct Core {
    client: Arc<DiscordClient>,
    id: String,
    token: String,
    app_id: String,
    kind: Kind,
    state: RwLock<State>,
}

impl Core {
    /// Builds the responder straight from the interaction JSON. No VM.
    pub fn new(client: Arc<DiscordClient>, raw: &Value) -> Result<Core, String> {
        let kind = Kind::from_type(raw["type"].as_i64().unwrap_or(0))
            .ok_or_else(|| "unsupported interaction type".to_string())?;
        let field = |key: &str| {
            raw[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("interaction is missing '{key}'"))
        };
        Ok(Core {
            client,
            id: field("id")?,
            token: field("token")?,
            app_id: field("application_id")?,
            kind,
            state: RwLock::new(State::Fresh),
        })
    }

    async fn callback(
        &self,
        response_type: u8,
        data: Option<Value>,
        files: &[Upload],
    ) -> Result<(), String> {
        let mut body = json!({ "type": response_type });
        if let Some(data) = data {
            body["data"] = data;
        }
        let path = format!("/interactions/{}/{}/callback", self.id, self.token);
        if files.is_empty() {
            self.client
                .call(Method::Post, &path, Some(&body), false)
                .await
        } else {
            self.client
                .call_multipart(Method::Post, &path, &body, files, false)
                .await
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn webhook(&self, suffix: &str) -> String {
        format!("/webhooks/{}/{}{suffix}", self.app_id, self.token)
    }

    async fn edit_original(&self, body: &Value, files: &[Upload]) -> Result<(), String> {
        let path = self.webhook("/messages/@original");
        if files.is_empty() {
            self.client
                .call(Method::Patch, &path, Some(body), false)
                .await
        } else {
            self.client
                .call_multipart(Method::Patch, &path, body, files, false)
                .await
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn post_followup(&self, body: &Value, files: &[Upload]) -> Result<(), String> {
        let path = self.webhook("");

        if files.is_empty() {
            self.client
                .call(Method::Post, &path, Some(body), false)
                .await
        } else {
            self.client
                .call_multipart(Method::Post, &path, body, files, false)
                .await
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn reply(&self, body: Value) -> Result<(), String> {
        self.reply_with_files(body, &[]).await
    }

    pub async fn reply_with_files(&self, body: Value, files: &[Upload]) -> Result<(), String> {
        let body = message_payload(body)?;

        let state = *self.state.read().await;
        match state {
            State::Fresh => {
                *self.state.write().await = State::Responded;
                if let Err(e) = self.callback(4, Some(body), files).await {
                    *self.state.write().await = State::Fresh;
                    return Err(e);
                }
            }
            State::Deferred | State::DeferredUpdate => {
                // Keep the acknowledged state until Discord confirms the edit.
                // On a transient failure, report_error can retry this same
                // original response instead of treating it as already delivered.
                self.edit_original(&body, files).await?;
                *self.state.write().await = State::Responded;
            }
            State::Responded => self.post_followup(&body, files).await?,
            State::Shown => {
                return Err("reply() has no message to reply to: this interaction was answered with a modal or autocomplete choices".into());
            }
        }
        Ok(())
    }

    async fn defer(&self, ephemeral: bool) -> Result<(), String> {
        if *self.state.read().await != State::Fresh {
            return Err("defer() must be the first response".into());
        }
        *self.state.write().await = State::Deferred;
        let data = ephemeral.then(|| json!({ "flags": EPHEMERAL }));
        if let Err(e) = self.callback(5, data, &[]).await {
            *self.state.write().await = State::Fresh;
            return Err(e);
        }
        Ok(())
    }

    async fn defer_update(&self) -> Result<(), String> {
        if *self.state.read().await != State::Fresh {
            return Err("defer_update() must be the first response".into());
        }
        *self.state.write().await = State::DeferredUpdate;
        if let Err(e) = self.callback(6, None, &[]).await {
            *self.state.write().await = State::Fresh;
            return Err(e);
        }
        Ok(())
    }

    /// Complete an invocation whose API response intentionally contains no
    /// Discord payload. A deferred command must end its loading state; a
    /// deferred component update is already acknowledged without a new message.
    pub async fn complete_deferred(&self) -> Result<(), String> {
        let state = *self.state.read().await;
        match state {
            State::Fresh => match self.kind {
                Kind::Autocomplete => {
                    *self.state.write().await = State::Shown;
                    if let Err(error) = self.callback(8, Some(json!({ "choices": [] })), &[]).await
                    {
                        *self.state.write().await = State::Fresh;
                        return Err(error);
                    }
                }
                Kind::Component => {
                    *self.state.write().await = State::Responded;
                    if let Err(error) = self.callback(6, None, &[]).await {
                        *self.state.write().await = State::Fresh;
                        return Err(error);
                    }
                }
                Kind::Command | Kind::Modal => {
                    *self.state.write().await = State::Deferred;
                    if let Err(error) = self.callback(5, None, &[]).await {
                        *self.state.write().await = State::Fresh;
                        return Err(error);
                    }
                    self.edit_original(&json!({ "content": "" }), &[]).await?;
                    *self.state.write().await = State::Responded;
                }
            },
            State::Deferred => {
                self.edit_original(&json!({ "content": "" }), &[]).await?;
                *self.state.write().await = State::Responded;
            }
            State::DeferredUpdate | State::Responded | State::Shown => {
                *self.state.write().await = State::Responded;
            }
        }
        Ok(())
    }

    pub async fn autocomplete(&self, choices: Vec<Value>) -> Result<(), String> {
        if *self.state.read().await != State::Fresh {
            return Err("autocomplete() must be the first response".into());
        }
        if choices.len() > 25 {
            return Err("autocomplete responses cannot contain more than 25 choices".into());
        }
        *self.state.write().await = State::Shown;
        if let Err(e) = self
            .callback(8, Some(json!({ "choices": choices })), &[])
            .await
        {
            *self.state.write().await = State::Fresh;
            return Err(e);
        }
        Ok(())
    }

    /// Shows a form. Like autocomplete, this creates no message, so the
    /// state machine moves to Shown and reply/edit/followup stop existing.
    pub async fn modal(&self, definition: Value) -> Result<(), String> {
        if *self.state.read().await != State::Fresh {
            return Err("modal() must be the first response".into());
        }
        for field in ["custom_id", "title", "components"] {
            if definition.get(field).is_none() {
                return Err(format!("modal is missing '{field}'"));
            }
        }
        *self.state.write().await = State::Shown;
        if let Err(e) = self.callback(9, Some(definition), &[]).await {
            *self.state.write().await = State::Fresh;
            return Err(e);
        }
        Ok(())
    }

    /// Called when a handler failed or timed out. The user gets `notice`;
    /// the real error stays in the log (the caller already logged it with
    /// system context, so we do not log it twice here).
    pub async fn report_error(&self, notice: &str) {
        let state = *self.state.read().await;
        let result = match (self.kind, state) {
            (Kind::Autocomplete, State::Fresh) => {
                self.callback(8, Some(json!({ "choices": [] })), &[]).await
            }
            (_, State::Fresh) => {
                self.callback(
                    4,
                    Some(json!({ "content": notice, "flags": EPHEMERAL })),
                    &[],
                )
                .await
            }
            (_, State::Deferred | State::DeferredUpdate) => {
                self.edit_original(&json!({ "content": notice }), &[]).await
            }
            (_, State::Responded | State::Shown) => Ok(()),
        };
        if let Err(e) = result {
            tracing::error!(error = ?e, "could not report the failure to the user");
        }
    }

    pub async fn apply_defer(&self, system: &str, defer: Option<Defer>) -> diagnostics::Result<()> {
        let result = match defer {
            None => return Ok(()),
            Some(Defer::Ephemeral) => self.defer(true).await,
            Some(Defer::Public) => self.defer(false).await,
            Some(Defer::Update) => self.defer_update().await,
        };
        result.map_err(|e| Error::outbound(system, "defer", e))?;
        Ok(())
    }
}

/// Accepts a string (→ content) or an object. Folds `ephemeral` /
/// `components_v2` / `flags` into Discord's flags bitfield. Pure JSON.
pub fn message_payload(mut payload: Value) -> Result<Value, String> {
    if payload.is_string() {
        let s = payload.as_str().unwrap_or_default().to_string();
        payload = json!({ "content": s });
    }
    if !payload.is_object() {
        return Err("a message must be a string or an object".into());
    }
    if let Some(object) = payload.as_object_mut() {
        let mut bits = match object.remove("flags") {
            Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
            Some(Value::Array(names)) => names
                .iter()
                .filter_map(Value::as_str)
                .fold(0, |bits, name| bits | flag_bit(name)),
            _ => 0,
        };
        if object.remove("ephemeral").and_then(|v| v.as_bool()) == Some(true) {
            bits |= EPHEMERAL;
        }
        if object.remove("components_v2").and_then(|v| v.as_bool()) == Some(true) {
            bits |= COMPONENTS_V2;
        }
        if bits != 0 {
            object.insert("flags".into(), json!(bits));
        }
        if !object.contains_key("allowed_mentions") {
            object.insert("allowed_mentions".into(), json!({ "parse": [] }));
        }

        if let Some(Value::String(content)) = object.get("content")
            && content.chars().count() > 2000
        {
            return Err(format!(
                "content is {} characters — Discord's limit is 2000",
                content.chars().count()
            ));
        }
    }
    Ok(payload)
}

fn flag_bit(name: &str) -> u64 {
    match name {
        "ephemeral" => EPHEMERAL,
        "components_v2" => COMPONENTS_V2,
        _ => 0,
    }
}

#[cfg(test)]
mod response_state_tests {
    use super::Core;
    use crate::http::DiscordClient;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };

    async fn callback_server(
        statuses: Vec<u16>,
    ) -> (Arc<DiscordClient>, JoinHandle<Vec<(String, String, Value)>>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock Discord server should bind");
        let address = listener
            .local_addr()
            .expect("mock Discord server should have an address");
        let server = tokio::spawn(async move {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let mut requests = Vec::with_capacity(statuses.len());
                for status in statuses {
                    let (mut stream, _) = listener
                        .accept()
                        .await
                        .expect("mock Discord should accept the request");
                    let mut request = Vec::new();
                    let (header_end, content_length) = loop {
                        let mut chunk = [0_u8; 2048];
                        let read = stream
                            .read(&mut chunk)
                            .await
                            .expect("mock Discord should read the request");
                        assert_ne!(read, 0, "request ended before its body arrived");
                        request.extend_from_slice(&chunk[..read]);
                        if let Some(header_end) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let headers = String::from_utf8_lossy(&request[..header_end]);
                            let content_length = headers
                                .lines()
                                .find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .expect("request should have Content-Length");
                            if request.len() >= header_end + 4 + content_length {
                                break (header_end, content_length);
                            }
                        }
                    };
                    let headers = String::from_utf8_lossy(&request[..header_end]);
                    let mut first_line = headers.lines().next().unwrap_or_default().split_whitespace();
                    let method = first_line.next().unwrap_or_default().to_owned();
                    let path = first_line.next().unwrap_or_default().to_owned();
                    let body: Value = serde_json::from_slice(
                        &request[header_end + 4..header_end + 4 + content_length],
                    )
                    .expect("request body should be JSON");
                    requests.push((method, path, body));

                    let (reason, response_body) = match status {
                        204 => ("No Content", ""),
                        500 => (
                            "Internal Server Error",
                            r#"{"message":"temporary response failure"}"#,
                        ),
                        _ => ("Mock Response", ""),
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{response_body}",
                        response_body.len()
                    );
                    stream
                        .write_all(response.as_bytes())
                        .await
                        .expect("mock Discord should send its response");
                }
                requests
            })
            .await
            .expect("Discord interactions should reach the mock server")
        });
        let client = Arc::new(
            DiscordClient::with_base("test-token".into(), format!("http://{address}"))
                .expect("mock Discord client should construct"),
        );
        (client, server)
    }

    fn interaction_payload() -> Value {
        json!({
            "id": "111111111111111111",
            "application_id": "222222222222222222",
            "token": "interaction-token",
            "type": 2
        })
    }

    #[tokio::test]
    async fn failed_edit_of_a_deferred_reply_keeps_error_reporting_recoverable() {
        let (client, server) = callback_server(vec![204, 500, 204]).await;
        let core = Core::new(client, &interaction_payload())
            .expect("command interaction should construct");

        core.defer(true)
            .await
            .expect("the initial defer callback should succeed");
        assert!(
            core.reply(json!({ "content": "the action completed" }))
                .await
                .is_err(),
            "the first edit of the deferred reply should fail"
        );
        core.report_error("The reply could not be delivered.")
            .await;

        let requests = server.await.expect("mock Discord requests should finish");
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].0, "POST");
        assert_eq!(requests[0].2["type"], 5);
        assert_eq!(requests[1].0, "PATCH");
        assert_eq!(
            requests[1].1,
            "/webhooks/222222222222222222/interaction-token/messages/@original"
        );
        assert_eq!(requests[2].0, "PATCH");
        assert_eq!(
            requests[2].1,
            "/webhooks/222222222222222222/interaction-token/messages/@original"
        );
        assert_eq!(
            requests[2].2["content"],
            "The reply could not be delivered."
        );
    }
}
