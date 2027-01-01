use std::collections::HashMap;

use crate::{
    render::{self, commit_states},
    router::user_id_of,
};
use diagnostics::{Error, Result};
use discord::{
    http::{Method, Upload},
    interaction::{Core, message_payload},
};
use kernel::outcome::{Outcome, Response};
use manifest::{MAX_MESSAGE_BYTES, types::Asset};
use serde_json::{Value, json};

enum Rendered {
    Message { payload: Value, assets: Vec<String> },
    Modal { definition: Value },
}

/// Suppress user, role, and everyone mentions unless the application explicitly
/// supplies an allowed_mentions policy in its message payload.
pub(crate) fn ensure_safe_allowed_mentions(payload: &mut Value) {
    if let Some(object) = payload.as_object_mut() {
        object
            .entry("allowed_mentions")
            .or_insert_with(|| json!({ "parse": [] }));
    }
}

/// Renders a view and commits its state BEFORE anything goes out: a button
/// whose token was never stored is a dead button.
async fn render_view(
    system: &crate::system::System,
    view_name: &str,
    rows: &[Value],
    params: &Value,
    owner: Option<&str>,
) -> Result<Rendered> {
    let view = system.state.routes.views.get(view_name).ok_or_else(|| {
        Error::render(
            system.name.clone(),
            view_name,
            format!("view '{view_name}' is missing"),
            format!("create views/{view_name}.json or fix the name"),
        )
    })?;
    if view.is_modal {
        let (id, _legacy_route) = view.modal_route.as_ref().ok_or_else(|| {
            Error::render(
                system.name.clone(),
                view_name,
                "not a modal",
                "add \"type\": \"modal\" and an \"id\"",
            )
        })?;
        let route = system.state.api_routes.modals.get(id).ok_or_else(|| {
            Error::render(
                system.name.clone(),
                view_name,
                format!("modal id '{id}' has no resolved API route"),
                format!("define its API under api/modals/{id}.surql"),
            )
        })?;
        let route_values = if params.is_null() {
            json!({})
        } else {
            params.clone()
        };
        let api = route.api.as_deref().ok_or_else(|| {
            Error::render(
                system.name.clone(),
                view_name,
                format!("modal id '{id}' has no API path"),
                "define the modal's API route with any typed inputs it needs",
            )
        })?;
        database::apis::materialize_api_path(api, &route_values).map_err(|error| {
            Error::render(
                system.name.clone(),
                view_name,
                format!("modal values do not match its typed API route: {error}"),
                "supply values matching the modal API path's parameter names and types",
            )
        })?;
        let token = render::mint_token();
        commit_states(
            &system.db,
            &[render::PendingState {
                system: system.name.clone(),
                token: token.clone(),
                route_values,
                limit: route.middleware.limit,
                ttl_secs: route.middleware.ttl_secs,
            }],
            owner,
        )
        .await?;
        let definition = render::render_modal(view, &format!("{id}:{token}"))?;
        return Ok(Rendered::Modal { definition });
    }
    let (payload, pending) =
        render::render_message(&system.name, view, rows, &system.state.api_routes).await?;
    commit_states(&system.db, &pending, owner).await?;
    Ok(Rendered::Message {
        payload,
        assets: view.required_assets.clone(),
    })
}

/// Explicit `rows` win; otherwise the pipeline thread becomes the rows.
fn rows_for(directive: &Value, thread: &Value) -> Result<Vec<Value>> {
    let rows = directive.get("rows").unwrap_or(thread);
    match rows {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => Ok(items.clone()),
        value => Ok(vec![value.clone()]),
    }
}

/// Message sugar the author wrote on the directive, carried onto the payload.
fn apply_sugar(dst: &mut Value, src: &Value) {
    let Some(obj) = src.as_object() else { return };
    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "ephemeral" | "components_v2" | "flags" | "allowed_mentions"
        ) {
            dst[k] = v.clone();
        }
    }
}

pub async fn send_result(
    core: &Core,
    system: &str,
    assets: &HashMap<String, Asset>,
    result: Value,
    names: Vec<String>,
) -> Result<()> {
    if result.is_null() {
        return Ok(());
    }
    let mut payload =
        message_payload(result).map_err(|e| Error::outbound(system, "message payload", e))?;
    ensure_safe_allowed_mentions(&mut payload);
    let files = resolve_assets(system, assets, &names).await?;
    if !files.is_empty() {
        payload["attachments"] = attachment_metadata(&files);
    }
    core.reply_with_files(payload, &files)
        .await
        .map_err(|e| Error::outbound(system, "interaction reply", e))?;
    Ok(())
}

async fn respond_rendered(
    system: &crate::system::System,
    core: &Core,
    view_name: &str,
    rows: &[Value],
    params: &Value,
    owner: Option<&str>,
) -> Result<()> {
    match render_view(system, view_name, rows, params, owner).await? {
        Rendered::Modal { definition } => {
            core.modal(definition)
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "modal callback", error))?;
        }
        Rendered::Message {
            payload: out,
            assets,
        } => {
            let mut names = Vec::new();
            for name in assets {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            let mut out = message_payload(out)
                .map_err(|error| Error::outbound(system.name.clone(), "render payload", error))?;
            ensure_safe_allowed_mentions(&mut out);
            let files = resolve_assets(&system.name, &system.state.assets, &names).await?;
            if !files.is_empty() {
                out["attachments"] = attachment_metadata(&files);
            }
            core.reply_with_files(out, &files)
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "render reply", error))?;
        }
    }
    Ok(())
}

fn rows_from_data(value: &Value) -> Vec<Value> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(rows) => rows.clone(),
        other => vec![other.clone()],
    }
}

/// Apply the typed API response to an interaction. HTTP status does not choose
/// transaction commit/rollback and is retained for diagnostics only.
pub async fn respond_api(
    system: &crate::system::System,
    core: &Core,
    route_render: Option<&str>,
    outcome: Outcome,
    payload: &Value,
) -> Result<()> {
    tracing::debug!(
        system = %system.name,
        status = outcome.status,
        request_id = outcome.request_id.as_deref().unwrap_or("none"),
        "API route completed"
    );

    let owner = user_id_of(payload);
    match outcome.response {
        Response::None => {
            core.complete_deferred().await.map_err(|error| {
                Error::outbound(system.name.clone(), "empty interaction completion", error)
            })?;
        }
        Response::Data(data) => {
            if let Some(view) = route_render {
                let rows = rows_from_data(&data);
                respond_rendered(system, core, view, &rows, &Value::Null, owner.as_deref()).await?;
            } else if data.is_null() {
                core.complete_deferred().await.map_err(|error| {
                    Error::outbound(system.name.clone(), "empty interaction completion", error)
                })?;
            } else {
                let mut result = data;
                let names = take_attachment_names(&mut result)?;
                send_result(core, &system.name, &system.state.assets, result, names).await?;
            }
        }
        Response::Reply(mut result) => {
            if result.is_null() {
                core.complete_deferred().await.map_err(|error| {
                    Error::outbound(system.name.clone(), "empty interaction completion", error)
                })?;
            } else {
                let names = take_attachment_names(&mut result)?;
                send_result(core, &system.name, &system.state.assets, result, names).await?;
            }
        }
        Response::Render { view, rows, params } => {
            let rows = rows_from_data(&rows);
            respond_rendered(system, core, &view, &rows, &params, owner.as_deref()).await?;
        }
        Response::Deny { message } => {
            let mut reply = json!({ "content": message, "ephemeral": true });
            ensure_safe_allowed_mentions(&mut reply);
            core.reply(reply)
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "deny reply", error))?;
        }
    }
    Ok(())
}

/// Non-interaction lanes have no Discord interaction token. Their API result
/// may describe outbound channel messages, but cannot render a modal or deny a
/// user-facing interaction.
pub async fn dispatch_api_outcome(system: &crate::system::System, outcome: Outcome) -> Result<()> {
    tracing::debug!(
        system = %system.name,
        status = outcome.status,
        request_id = outcome.request_id.as_deref().unwrap_or("none"),
        "API route completed"
    );
    match outcome.response {
        Response::None => Ok(()),
        Response::Data(result) | Response::Reply(result) => {
            if result.is_null() {
                Ok(())
            } else {
                send_outbound(system, result, &Value::Null).await
            }
        }
        Response::Deny { message } => {
            tracing::warn!(system = %system.name, %message, "non-interaction API returned a deny response");
            Ok(())
        }
        Response::Render { .. } => Err(Error::outbound(
            system.name.clone(),
            "API render response",
            "a view render response requires an interaction; return outbound channel messages from events and jobs",
        )),
    }
}

/// Splits distime's `attachments: ["name", ...]` sugar off a message object.
pub fn take_attachment_names(value: &mut Value) -> Result<Vec<String>> {
    let Some(obj) = value.as_object_mut() else {
        return Ok(Vec::new());
    };
    let Some(raw) = obj.remove("attachments") else {
        return Ok(Vec::new());
    };
    let Some(list) = raw.as_array() else {
        return Err(Error::outbound(
            String::new(),
            "attachments",
            "attachments must be an array of asset names",
        ));
    };
    let mut names = Vec::new();
    for item in list {
        let Some(name) = item.as_str() else {
            return Err(Error::outbound(
                String::new(),
                "attachments",
                "every attachment must be an asset name string",
            ));
        };
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// Names → bytes, against the application's load-time asset whitelist. An unknown name
/// is an error, never a path lookup.
pub async fn resolve_assets(
    system: &str,
    assets: &HashMap<String, Asset>,
    names: &[String],
) -> Result<Vec<Upload>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut total = 0u64;
    let mut files = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if seen.contains(&name.as_str()) {
            continue;
        }
        seen.push(name);
        let asset = assets.get(name).ok_or_else(|| {
            Error::outbound(
                system,
                "asset lookup",
                format!("unknown asset '{name}' -- add assets/{name} or fix the name"),
            )
        })?;
        total += asset.size;
        if total > MAX_MESSAGE_BYTES {
            return Err(Error::outbound(
                system,
                "asset upload",
                format!("attachments exceed {MAX_MESSAGE_BYTES} bytes in one message"),
            ));
        }
        let bytes = tokio::fs::read(&asset.path).await.map_err(|e| {
            Error::outbound(
                system,
                "asset read",
                format!("failed to read '{name}': {e}"),
            )
        })?;
        files.push(Upload {
            name: asset.name.clone(),
            bytes,
            mime: asset.mime.clone(),
        });
    }
    Ok(files)
}

/// Discord's `attachments` metadata, matching the `files[n]` parts.
pub fn attachment_metadata(files: &[Upload]) -> Value {
    Value::Array(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| json!({ "id": i, "filename": f.name }))
            .collect(),
    )
}

/// Derive Discord's bounded nonce from a stable receipt key. Discord accepts
/// at most 25 nonce characters; UUID-backed keys retain ample uniqueness.
fn receipt_nonce(key: &str) -> Option<String> {
    let characters: Vec<char> = key.chars().filter(char::is_ascii_alphanumeric).collect();
    let start = characters.len().saturating_sub(25);
    let nonce: String = characters[start..].iter().collect();
    (!nonce.is_empty()).then_some(nonce)
}

fn is_discord_snowflake(value: &str) -> bool {
    (17..=20).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// Persist the id returned by Discord after a successful message creation.
async fn persist_message_receipt(
    db: &database::Connection,
    system_name: &str,
    key: &str,
    channel: &str,
    message: &str,
) -> Result<()> {
    db.query("UPSERT type::record('distime_message_receipts', $key) SET channel = $channel, message = $message, created_at = time::now()")
        .bind(("key", key.to_owned()))
        .bind(("channel", channel.to_owned()))
        .bind(("message", message.to_owned()))
        .await
        .map_err(|error| {
            Error::outbound(
                system_name,
                "message receipt",
                format!("could not persist the Discord message id: {error}"),
            )
        })?
        .check()
        .map_err(|error| {
            Error::outbound(
                system_name,
                "message receipt",
                format!("could not persist the Discord message id: {error}"),
            )
        })?;
    Ok(())
}

pub async fn send_outbound(
    system: &crate::system::System,
    result: Value,
    thread: &Value,
) -> Result<()> {
    let messages = match result {
        Value::Array(list) => list,
        single => vec![single],
    };
    for mut msg in messages {
        let Some(channel) = msg
            .get("channel")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(Error::outbound(
                system.name.clone(),
                "outbound message",
                "missing a 'channel' key",
            ));
        };

        // message targets an existing channel message; receipt_key records the
        // id from a newly-created message. They are mutually exclusive.
        let message_id = match msg.get("message") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if is_discord_snowflake(value) => Some(value.to_owned()),
            Some(_) => {
                return Err(Error::outbound(
                    system.name.clone(),
                    "outbound message",
                    "'message' must be a 17-20 digit Discord message id",
                ));
            }
        };
        let receipt_key = match msg.get("receipt_key") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if !value.trim().is_empty() => Some(value.to_owned()),
            Some(_) => {
                return Err(Error::outbound(
                    system.name.clone(),
                    "outbound message",
                    "'receipt_key' must be a non-empty string",
                ));
            }
        };
        if message_id.is_some() && receipt_key.is_some() {
            return Err(Error::outbound(
                system.name.clone(),
                "outbound message",
                "'message' and 'receipt_key' cannot be used together",
            ));
        }
        let nonce = receipt_key.as_deref().and_then(receipt_nonce);
        if receipt_key.is_some() && nonce.is_none() {
            return Err(Error::outbound(
                system.name.clone(),
                "outbound message",
                "'receipt_key' must contain at least one ASCII letter or digit",
            ));
        }

        let mut names = take_attachment_names(&mut msg)?;
        let mut payload = if let Some(view_name) = msg.get("render").and_then(Value::as_str) {
            let rows = rows_for(&msg, thread)?;
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            match render_view(system, view_name, &rows, &params, None).await? {
                Rendered::Modal { .. } => {
                    return Err(Error::outbound(
                        system.name.clone(),
                        "render",
                        "a modal cannot be posted to a channel — render a message view",
                    ));
                }
                Rendered::Message { payload, assets } => {
                    for name in assets {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                    payload
                }
            }
        } else {
            let mut raw = msg.clone();
            if let Some(object) = raw.as_object_mut() {
                for metadata in [
                    "channel",
                    "message",
                    "receipt_key",
                    "render",
                    "rows",
                    "params",
                ] {
                    object.remove(metadata);
                }
            }
            raw
        };
        apply_sugar(&mut payload, &msg);
        let mut payload = message_payload(payload)
            .map_err(|e| Error::outbound(system.name.clone(), "outbound payload", e))?;
        ensure_safe_allowed_mentions(&mut payload);
        if let Some(nonce) = nonce {
            payload["nonce"] = Value::String(nonce);
            payload["enforce_nonce"] = Value::Bool(true);
        }
        let files = resolve_assets(&system.name, &system.state.assets, &names).await?;
        if !files.is_empty() {
            payload["attachments"] = attachment_metadata(&files);
        }

        let method = if message_id.is_some() {
            Method::Patch
        } else {
            Method::Post
        };
        let path = match message_id.as_deref() {
            Some(message) => format!("/channels/{channel}/messages/{message}"),
            None => format!("/channels/{channel}/messages"),
        };
        let response = if files.is_empty() {
            system
                .services
                .client
                .call(method, &path, Some(&payload), true)
                .await
        } else {
            system
                .services
                .client
                .call_multipart(method, &path, &payload, &files, true)
                .await
        }
        .map_err(|error| {
            Error::outbound(
                system.name.clone(),
                format!(
                    "{} channel message in {channel}",
                    if message_id.is_some() { "edit" } else { "send" }
                ),
                error.to_string(),
            )
        })?;

        if let Some(key) = receipt_key.as_deref() {
            let returned_id = response
                .get("id")
                .and_then(Value::as_str)
                .filter(|value| is_discord_snowflake(value))
                .ok_or_else(|| {
                    Error::outbound(
                        system.name.clone(),
                        "message receipt",
                        "Discord created the message but did not return a valid message id",
                    )
                })?;
            persist_message_receipt(&system.db, &system.name, key, &channel, returned_id).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod outbound_tests {
    use super::{
        ensure_safe_allowed_mentions, is_discord_snowflake, persist_message_receipt, receipt_nonce,
    };
    use serde_json::{Value, json};

    #[test]
    fn outbound_messages_suppress_mentions_by_default() {
        let mut payload = json!({ "content": "hello @everyone <@123>" });
        ensure_safe_allowed_mentions(&mut payload);
        assert_eq!(payload["allowed_mentions"], json!({ "parse": [] }));
    }

    #[test]
    fn explicit_allowed_mentions_policy_is_preserved() {
        let policy = json!({ "parse": ["users"], "users": ["123"] });
        let mut payload = json!({ "content": "hello", "allowed_mentions": policy.clone() });
        ensure_safe_allowed_mentions(&mut payload);
        assert_eq!(payload["allowed_mentions"], policy);
    }

    #[test]
    fn receipt_nonce_is_stable_bounded_and_uses_the_key_suffix() {
        assert_eq!(
            receipt_nonce("spawn-session:1234567890"),
            Some("spawnsession1234567890".into())
        );
        assert_eq!(
            receipt_nonce("prefix-012345678901234567890123456789"),
            Some("5678901234567890123456789".into())
        );
        assert_eq!(receipt_nonce("---"), None);
    }

    #[test]
    fn outbound_message_ids_must_be_discord_snowflakes() {
        assert!(is_discord_snowflake("12345678901234567"));
        assert!(is_discord_snowflake("12345678901234567890"));
        assert!(!is_discord_snowflake("1234567890123456"));
        assert!(!is_discord_snowflake("123456789012345678901"));
        assert!(!is_discord_snowflake("1234567890123456x"));
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
        use tokio::io::AsyncReadExt;

        let mut request = Vec::new();
        loop {
            let mut chunk = [0_u8; 1024];
            let read = stream
                .read(&mut chunk)
                .await
                .expect("mock Discord should read the request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);

            let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
            else {
                continue;
            };
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if request.len() >= header_end + 4 + content_length {
                break;
            }
        }
        request
    }

    #[tokio::test]
    async fn outbound_receipt_message_can_be_updated_in_place() {
        use crate::{Services, system::System};
        use kernel::registry::{SystemHandle, SystemState, SystemsRegistry};
        use std::{collections::HashMap, sync::Arc};
        use tokio::{
            io::AsyncWriteExt,
            net::TcpListener,
            sync::{Mutex, RwLock, mpsc},
            time::Instant,
        };

        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock Discord listener should bind");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for body in [
                r#"{"id":"98765432109876543"}"#,
                r#"{"id":"98765432109876543"}"#,
            ] {
                let (mut stream, _) = listener
                    .accept()
                    .await
                    .expect("mock Discord should accept a request");
                let request = read_http_request(&mut stream).await;
                let header_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .expect("HTTP request should contain headers");
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let body_start = header_end + 4;
                let payload: Value = serde_json::from_slice(&request[body_start..])
                    .expect("Discord payload should be JSON");
                let request_line = headers.lines().next().unwrap_or_default().to_owned();
                requests.push((request_line, payload));

                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("mock Discord response should be written");
            }
            requests
        });

        let (scheduler, _scheduled) = mpsc::channel(8);
        let services = Arc::new(Services {
            database: database.clone(),
            client: Arc::new(
                discord::http::DiscordClient::with_base(
                    "test-token".into(),
                    format!("http://{address}"),
                )
                .expect("mock Discord client should be constructed"),
            ),
            scheduler,
            guild_id: "12345678901234567".into(),
        });
        let state = Arc::new(SystemState::default());
        let (handle, _receivers) = SystemHandle::channel(state.clone());
        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        let system = System {
            name: "test".into(),
            services,
            db: database.clone(),
            handle,
            state,
            cooldowns: Arc::new(Mutex::new(HashMap::new())),
            registry,
            last_component_cleanup: Arc::new(Mutex::new(Instant::now())),
        };

        super::send_outbound(
            &system,
            json!({
                "channel": "12345678901234567",
                "receipt_key": "spawn-session-01",
                "content": "Round 1"
            }),
            &Value::Null,
        )
        .await
        .expect("first round should be sent and its receipt stored");

        let mut receipt = database
            .query("RETURN fn::distime::discord::receipt('spawn-session-01')")
            .await
            .expect("receipt helper should be callable")
            .check()
            .expect("receipt helper query should succeed");
        let values: Vec<Value> = receipt
            .take(0)
            .expect("receipt helper result should decode");
        let message_id = values
            .first()
            .and_then(Value::as_str)
            .expect("receipt should contain the message id")
            .to_owned();

        super::send_outbound(
            &system,
            json!({
                "channel": "12345678901234567",
                "message": message_id,
                "content": "Round 2"
            }),
            &Value::Null,
        )
        .await
        .expect("second round should edit the existing message");

        let requests = server.await.expect("mock Discord server should finish");
        assert!(
            requests[0]
                .0
                .starts_with("POST /channels/12345678901234567/messages ")
        );
        assert_eq!(requests[0].1["nonce"], "spawnsession01");
        assert_eq!(requests[0].1["enforce_nonce"], true);
        assert!(
            requests[1]
                .0
                .starts_with("PATCH /channels/12345678901234567/messages/98765432109876543 ")
        );
        assert_eq!(requests[1].1["content"], "Round 2");
    }

    #[tokio::test]
    async fn persisted_message_receipts_can_be_read_from_surql() {
        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");

        persist_message_receipt(
            &database,
            "test-system",
            "spawn-session-test",
            "12345678901234567",
            "98765432109876543",
        )
        .await
        .expect("Discord message receipt should be persisted");

        let mut response = database
            .query("RETURN fn::distime::discord::receipt('spawn-session-test')")
            .await
            .expect("receipt helper should be callable")
            .check()
            .expect("receipt helper query should succeed");
        let values: Vec<Value> = response
            .take(0)
            .expect("receipt helper result should decode");
        assert_eq!(
            values.first().and_then(Value::as_str),
            Some("98765432109876543")
        );
    }
}
