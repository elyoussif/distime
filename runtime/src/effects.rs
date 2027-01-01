//! Durable at-least-once delivery for effects emitted inside API transactions.
//!
//! The outbox row is committed with the handler's database writes. This worker
//! leases one row at a time, performs the external action, then records delivery.
//! A crash after the remote service accepts an action but before that final
//! update can cause redelivery; message creation uses Discord's nonce dedupe as
//! a best-effort mitigation, not as an exactly-once guarantee.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use chrono::{SecondsFormat, Utc};
use discord::http::{DiscordError, Method};
use kernel::{
    registry::SystemsRegistry,
    scheduler::{ScheduleMsg, Spec},
};
use serde_json::{Value, json};
use tokio::{
    sync::watch,
    time::{Instant, sleep},
};

use crate::{Services, outbound::ensure_safe_allowed_mentions};

const POLL_EVERY: Duration = Duration::from_secs(1);
const MAX_ATTEMPTS: u64 = 12;
const MAX_ERROR_CHARS: usize = 2048;

#[derive(Debug)]
enum DeliveryError {
    Permanent(String),
    Transient(String),
}

impl DeliveryError {
    fn permanent(message: impl Into<String>) -> Self {
        Self::Permanent(message.into())
    }

    fn transient(message: impl Into<String>) -> Self {
        Self::Transient(message.into())
    }

    fn retryable(&self) -> bool {
        matches!(self, Self::Transient(_))
    }

    fn message(&self) -> &str {
        match self {
            Self::Permanent(message) | Self::Transient(message) => message,
        }
    }
}

fn discord_failure(error: DiscordError) -> DeliveryError {
    match error {
        DiscordError::Transport(message) => DeliveryError::transient(message),
        DiscordError::Api {
            status,
            code,
            message,
            ..
        } if status == 429 || status >= 500 => {
            DeliveryError::transient(format!("Discord HTTP {status} ({code:?}): {message}"))
        }
        DiscordError::Api {
            status,
            code,
            message,
            ..
        } => DeliveryError::permanent(format!(
            "Discord rejected the effect with HTTP {status} ({code:?}): {message}"
        )),
    }
}

fn required_string<'a>(payload: &'a Value, field: &str) -> Result<&'a str, DeliveryError> {
    payload
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            DeliveryError::permanent(format!("effect payload requires string '{field}'"))
        })
}

fn checked_snowflake<'a>(value: &'a str, field: &str) -> Result<&'a str, DeliveryError> {
    if !(17..=20).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DeliveryError::permanent(format!(
            "'{field}' is not a Discord snowflake"
        )));
    }
    Ok(value)
}

fn snowflake<'a>(payload: &'a Value, field: &str) -> Result<&'a str, DeliveryError> {
    checked_snowflake(required_string(payload, field)?, field)
}

fn encode_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    encoded
}

fn reason_path(path: &str, payload: &Value) -> String {
    match payload.get("reason").and_then(Value::as_str) {
        Some(reason) if !reason.is_empty() => {
            format!("{path}?reason={}", encode_component(reason))
        }
        _ => path.to_owned(),
    }
}

fn message_nonce(id: &str) -> String {
    id.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(25)
        .collect()
}

fn retry_delay(attempt: u64) -> Duration {
    let exponent = attempt.saturating_sub(1).min(10) as u32;
    let seconds = 5_u64.saturating_mul(1_u64 << exponent).min(3_600);
    Duration::from_secs(seconds)
}

async fn discord_call(
    services: &Services,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<(), DeliveryError> {
    services
        .client
        .call(method, path, body, true)
        .await
        .map(|_| ())
        .map_err(discord_failure)
}

/// DELETE-style effects are idempotent: a 404 means the desired
/// absence already holds, including when the first request succeeded but its
/// acknowledgement was lost.
async fn discord_delete_absent_is_success(
    services: &Services,
    path: &str,
) -> Result<(), DeliveryError> {
    match services.client.call(Method::Delete, path, None, true).await {
        Ok(_) => Ok(()),
        Err(DiscordError::Api { status: 404, .. }) => Ok(()),
        Err(error) => Err(discord_failure(error)),
    }
}

async fn dispatch(
    services: &Arc<Services>,
    registry: &SystemsRegistry,
    id: &str,
    kind: &str,
    payload: &Value,
) -> Result<(), DeliveryError> {
    match kind {
        "discord.message.create" => {
            let channel = snowflake(payload, "channel")?;
            let content = required_string(payload, "content")?;
            let mut body = json!({
                "content": content,
                "nonce": message_nonce(id),
                "enforce_nonce": true
            });
            ensure_safe_allowed_mentions(&mut body);
            discord_call(
                services,
                Method::Post,
                &format!("/channels/{channel}/messages"),
                Some(&body),
            )
            .await
        }
        "discord.message.edit" => {
            let channel = snowflake(payload, "channel")?;
            let message = snowflake(payload, "message")?;
            let content = required_string(payload, "content")?;
            let mut body = json!({ "content": content });
            ensure_safe_allowed_mentions(&mut body);
            discord_call(
                services,
                Method::Patch,
                &format!("/channels/{channel}/messages/{message}"),
                Some(&body),
            )
            .await
        }
        "discord.message.delete" => {
            let channel = snowflake(payload, "channel")?;
            let message = snowflake(payload, "message")?;
            discord_delete_absent_is_success(
                services,
                &format!("/channels/{channel}/messages/{message}"),
            )
            .await
        }
        "discord.reaction.add" => {
            let channel = snowflake(payload, "channel")?;
            let message = snowflake(payload, "message")?;
            let emoji = required_string(payload, "emoji")?;
            discord_call(
                services,
                Method::Put,
                &format!(
                    "/channels/{channel}/messages/{message}/reactions/{}/@me",
                    encode_component(emoji)
                ),
                None,
            )
            .await
        }
        "discord.member.role.add" | "discord.member.role.remove" => {
            let guild = checked_snowflake(&services.guild_id, "guild_id")?;
            let member = snowflake(payload, "member")?;
            let role = snowflake(payload, "role")?;
            let method = if kind.ends_with(".add") {
                Method::Put
            } else {
                Method::Delete
            };
            let path = reason_path(
                &format!("/guilds/{guild}/members/{member}/roles/{role}"),
                payload,
            );
            if matches!(method, Method::Delete) {
                discord_delete_absent_is_success(services, &path).await
            } else {
                discord_call(services, method, &path, None).await
            }
        }
        "discord.member.timeout" => {
            let guild = checked_snowflake(&services.guild_id, "guild_id")?;
            let member = snowflake(payload, "member")?;
            let until = payload
                .get("until")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    DeliveryError::permanent("timeout effect requires datetime 'until'")
                })?;
            let path = reason_path(&format!("/guilds/{guild}/members/{member}"), payload);
            discord_call(
                services,
                Method::Patch,
                &path,
                Some(&json!({ "communication_disabled_until": until })),
            )
            .await
        }
        "discord.member.kick" => {
            let guild = checked_snowflake(&services.guild_id, "guild_id")?;
            let member = snowflake(payload, "member")?;
            let path = reason_path(&format!("/guilds/{guild}/members/{member}"), payload);
            discord_delete_absent_is_success(services, &path).await
        }
        "discord.member.ban" => {
            let guild = checked_snowflake(&services.guild_id, "guild_id")?;
            let member = snowflake(payload, "member")?;
            let path = reason_path(&format!("/guilds/{guild}/bans/{member}"), payload);
            discord_call(services, Method::Put, &path, Some(&json!({}))).await
        }
        "distime.job.schedule" => schedule_job(services, registry, id, payload).await,
        other => Err(DeliveryError::permanent(format!(
            "unknown outbox effect kind '{other}'"
        ))),
    }
}

async fn schedule_job(
    services: &Services,
    registry: &SystemsRegistry,
    instance: &str,
    payload: &Value,
) -> Result<(), DeliveryError> {
    let system = required_string(payload, "system")?;
    let job = required_string(payload, "job")?;
    let at = required_string(payload, "at")?;
    let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err(DeliveryError::permanent(
            "scheduled job effect field 'params' must be an object",
        ));
    }

    let table = registry.read().await;
    let handle = table.get(system).ok_or_else(|| {
        DeliveryError::permanent(format!(
            "cannot schedule '{system}/{job}': system is not loaded"
        ))
    })?;
    let state = handle.state.read().await;
    let route = state.api_routes.jobs.get(job).ok_or_else(|| {
        DeliveryError::permanent(format!(
            "cannot schedule '{system}/{job}': no such API job is declared"
        ))
    })?;
    database::apis::materialize_api_path(&route.api, &params).map_err(|error| {
        DeliveryError::permanent(format!(
            "scheduled values do not match the job API route: {error}"
        ))
    })?;
    drop(state);
    drop(table);

    let scheduled_at = chrono::DateTime::parse_from_rfc3339(at)
        .map_err(|error| DeliveryError::permanent(format!("invalid scheduled datetime: {error}")))?
        .to_utc();
    let scheduled_id = instance.to_owned();

    let mut existing = services
        .database
        .query("SELECT state, available_at, lease_until FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id) LIMIT 1")
        .bind(("id", scheduled_id.clone()))
        .await
        .map_err(|error| {
            DeliveryError::transient(format!("could not inspect scheduled job: {error}"))
        })?;
    let existing_rows: Vec<Value> = existing.take(0).map_err(|error| {
        DeliveryError::transient(format!("could not decode scheduled job: {error}"))
    })?;
    let existing_row = existing_rows.first();
    let existing_state = existing_row
        .and_then(|row| row.get("state"))
        .and_then(Value::as_str);
    if matches!(existing_state, Some("done" | "dead")) {
        return Ok(());
    }

    let available_at = existing_row
        .and_then(|row| row.get("available_at"))
        .and_then(Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.to_utc())
        .unwrap_or_else(Utc::now);
    let lease_until = existing_row
        .and_then(|row| row.get("lease_until"))
        .and_then(Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.to_utc())
        .unwrap_or(scheduled_at);
    let due_at = scheduled_at.max(available_at).max(lease_until);
    let delay = (due_at - Utc::now()).to_std().unwrap_or(Duration::ZERO);

    if existing_rows.is_empty() {
        services
            .database
            .query(
                "CREATE type::record('distime_scheduled', $id) SET system = $system, job = $job, at = type::datetime($at), params = $params, state = 'pending', attempts = 0, claim_generation = 0, available_at = time::now()",
            )
            .bind(("id", scheduled_id.clone()))
            .bind(("system", system.to_owned()))
            .bind(("job", job.to_owned()))
            .bind(("at", scheduled_at.to_rfc3339_opts(SecondsFormat::Millis, true)))
            .bind(("params", params.clone()))
            .await
            .map_err(|error| DeliveryError::transient(format!("could not persist scheduled job: {error}")))?
            .check()
            .map_err(|error| DeliveryError::transient(format!("could not persist scheduled job: {error}")))?;
    }

    services
        .scheduler
        .send(ScheduleMsg::Add {
            system: system.to_owned(),
            job: job.to_owned(),
            spec: Box::new(Spec::Once {
                at: Instant::now() + delay,
                params,
                id: Some(scheduled_id),
            }),
        })
        .await
        .map_err(|_| DeliveryError::transient("scheduler is unavailable"))?;
    Ok(())
}

fn record_id(row: &Value) -> Result<String, String> {
    row.get("id")
        .and_then(Value::as_str)
        .and_then(|value| value.split_once(':').map(|(_, id)| id.to_owned()))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "outbox row is missing a usable record id".to_owned())
}

async fn claim_next(db: &database::Connection, worker: &str) -> Result<Option<Value>, String> {
    let mut response = db
        .query(
            "SELECT * FROM distime_outbox              WHERE ((state IN ['pending', 'retry_wait'] AND (available_at IS NONE OR available_at <= time::now()))                  OR (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now())))              ORDER BY created_at LIMIT 1",
        )
        .await
        .map_err(|error| format!("could not read outbox: {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode outbox rows: {error}"))?;
    let Some(candidate) = rows.into_iter().next() else {
        return Ok(None);
    };
    let id = record_id(&candidate)?;

    let mut response = db
        .query(
            "UPDATE type::record('distime_outbox', $id)              SET state = 'running', attempts += 1, locked_by = $worker,                  lease_until = time::now() + 180s, last_error = NONE              WHERE ((state IN ['pending', 'retry_wait'] AND (available_at IS NONE OR available_at <= time::now()))                  OR (state = 'running' AND (lease_until IS NONE OR lease_until <= time::now())))              RETURN AFTER",
        )
        .bind(("id", id))
        .bind(("worker", worker.to_owned()))
        .await
        .map_err(|error| format!("could not claim outbox row: {error}"))?
        .check()
        .map_err(|error| format!("could not claim outbox row: {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode claimed outbox row: {error}"))?;
    Ok(rows.into_iter().next())
}

async fn mark_done(services: &Services, id: &str, worker: &str) -> Result<(), String> {
    let mut response = services
        .database
        .query(
            "UPDATE type::record('distime_outbox', $id)              SET state = 'done', delivered_at = time::now(), lease_until = NONE,                  locked_by = NONE, last_error = NONE              WHERE state = 'running' AND locked_by = $worker RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("worker", worker.to_owned()))
        .await
        .map_err(|error| format!("could not mark outbox row delivered: {error}"))?
        .check()
        .map_err(|error| format!("could not mark outbox row delivered: {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode outbox completion: {error}"))?;
    if rows.is_empty() {
        return Err("outbox completion lost its worker lease".into());
    }
    Ok(())
}

async fn mark_failed(
    services: &Services,
    id: &str,
    worker: &str,
    attempt: u64,
    error: &DeliveryError,
) -> Result<(), String> {
    let dead = !error.retryable() || attempt >= MAX_ATTEMPTS;
    let state = if dead { "dead" } else { "retry_wait" };
    let delay = retry_delay(attempt);
    let available_at = (Utc::now()
        + chrono::Duration::from_std(delay).unwrap_or(chrono::Duration::MAX))
    .to_rfc3339_opts(SecondsFormat::Millis, true);
    let message: String = error.message().chars().take(MAX_ERROR_CHARS).collect();

    let mut response = services
        .database
        .query(
            "UPDATE type::record('distime_outbox', $id)              SET state = $state, available_at = type::datetime($available_at),                  lease_until = NONE, locked_by = NONE, last_error = $message              WHERE state = 'running' AND locked_by = $worker RETURN AFTER",
        )
        .bind(("id", id.to_owned()))
        .bind(("worker", worker.to_owned()))
        .bind(("state", state))
        .bind(("available_at", available_at))
        .bind(("message", message))
        .await
        .map_err(|error| format!("could not record outbox failure: {error}"))?
        .check()
        .map_err(|error| format!("could not record outbox failure: {error}"))?;
    let rows: Vec<Value> = response
        .take(0)
        .map_err(|error| format!("could not decode outbox failure update: {error}"))?;
    if rows.is_empty() {
        return Err("outbox failure update lost its worker lease".into());
    }

    if dead {
        tracing::error!(
            effect_id = %id,
            attempts = attempt,
            error = %error.message(),
            "outbox effect moved to dead state"
        );
    } else {
        tracing::warn!(
            effect_id = %id,
            attempts = attempt,
            retry_after_secs = delay.as_secs(),
            error = %error.message(),
            "outbox effect will be retried"
        );
    }
    Ok(())
}

async fn process_one(
    services: &Arc<Services>,
    registry: &SystemsRegistry,
    worker: &str,
) -> Result<bool, String> {
    let Some(row) = claim_next(&services.database, worker).await? else {
        return Ok(false);
    };
    let id = record_id(&row)?;
    let kind = row
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("outbox row '{id}' has no kind"))?;
    let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
    let payload = row.get("payload").cloned().unwrap_or_else(|| json!({}));
    let attempt = row.get("attempts").and_then(Value::as_u64).unwrap_or(1);

    match dispatch(services, registry, &id, kind, &payload).await {
        Ok(()) => {
            if let Err(error) = mark_done(services, &id, worker).await {
                tracing::error!(effect_id = %id, %error, "effect completed remotely but its outbox row could not be marked done");
            } else {
                tracing::debug!(effect_id = %id, effect_kind = %kind, effect_key = %key, "outbox effect delivered");
            }
        }
        Err(error) => {
            mark_failed(services, &id, worker, attempt, &error).await?;
        }
    }
    Ok(true)
}

/// Start the single-process outbox dispatcher. The project lock guarantees
/// one runtime owner; row leases still make crash recovery explicit and safe
/// if the worker is later sharded or the process is killed mid-delivery.
pub async fn run(
    services: Arc<Services>,
    registry: SystemsRegistry,
    mut stop: watch::Receiver<bool>,
) {
    let worker = format!(
        "{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    loop {
        if *stop.borrow() {
            break;
        }

        match process_one(&services, &registry, &worker).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, "outbox dispatcher encountered a database error");
            }
        }

        tokio::select! {
            _ = sleep(POLL_EVERY) => {}
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        claim_next, dispatch, encode_component, message_nonce, process_one, record_id, retry_delay,
    };
    use kernel::registry::SystemsRegistry;
    use serde_json::Value;
    use std::{collections::HashMap, sync::Arc, time::Duration};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        sync::{RwLock, mpsc},
        task::JoinHandle,
    };

    enum MockReply {
        Respond { status: u16, body: &'static str },
        DropConnection,
    }

    async fn mock_discord_server(replies: Vec<MockReply>) -> (String, JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock Discord listener should bind");
        let address = listener
            .local_addr()
            .expect("mock Discord listener should have an address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener
                    .accept()
                    .await
                    .expect("mock Discord should accept the request");
                let request = read_http_request(&mut stream).await;
                requests.push(request_json(&request));

                match reply {
                    MockReply::DropConnection => {
                        // The test server treats the request as accepted, then
                        // drops the response to model an ambiguous acknowledgement.
                        drop(stream);
                    }
                    MockReply::Respond { status, body } => {
                        let reason = match status {
                            200 => "OK",
                            429 => "Too Many Requests",
                            503 => "Service Unavailable",
                            _ => "Mock Response",
                        };
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        stream
                            .write_all(response.as_bytes())
                            .await
                            .expect("mock Discord response should be written");
                    }
                }
            }
            requests
        });
        (format!("http://{address}"), server)
    }

    async fn read_http_request(stream: &mut TcpStream) -> Vec<u8> {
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

    fn request_json(request: &[u8]) -> Value {
        let header_end = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("mock Discord request should contain HTTP headers");
        serde_json::from_slice(&request[header_end + 4..])
            .expect("mock Discord request body should be JSON")
    }

    async fn test_services(base: String) -> (Arc<crate::Services>, SystemsRegistry) {
        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");
        let (scheduler, _receiver) = mpsc::channel(8);
        let services = Arc::new(crate::Services {
            database,
            client: Arc::new(
                discord::http::DiscordClient::with_base("test-token".into(), base)
                    .expect("mock Discord client should be constructed"),
            ),
            scheduler,
            guild_id: "12345678901234567".into(),
        });
        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        (services, registry)
    }

    async fn emit_test_message(services: &crate::Services, key: &str) {
        services
            .database
            .query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: 'hello from outbox' }, $key)",
            )
            .bind(("key", key.to_owned()))
            .await
            .expect("outbox message should be emitted")
            .check()
            .expect("outbox message should persist");
    }

    async fn emit_with_key(
        database: &database::Connection,
        key: &str,
        content: &str,
    ) -> Result<(), String> {
        let mut response = database
            .query(
                "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: $content }, $key)",
            )
            .bind(("content", content.to_owned()))
            .bind(("key", key.to_owned()))
            .await
            .map_err(|error| error.to_string())?;
        response.check().map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn outbox_rows(database: &database::Connection) -> Vec<Value> {
        let mut response = database
            .query("SELECT * FROM distime_outbox ORDER BY created_at")
            .await
            .expect("outbox rows should be queryable")
            .check()
            .expect("outbox row query should succeed");
        response.take(0).expect("outbox rows should decode")
    }

    async fn outbox_row(database: &database::Connection) -> Value {
        let mut response = database
            .query("SELECT * FROM distime_outbox ORDER BY created_at LIMIT 1")
            .await
            .expect("outbox row should be queryable")
            .check()
            .expect("outbox row query should succeed");
        let rows: Vec<Value> = response.take(0).expect("outbox row should decode");
        rows.into_iter()
            .next()
            .expect("test should persist one outbox row")
    }

    #[test]
    fn configured_guild_ids_are_validated_before_url_construction() {
        assert!(super::checked_snowflake("12345678901234567", "guild_id").is_ok());
        assert!(super::checked_snowflake("123", "guild_id").is_err());
        assert!(super::checked_snowflake("1234567890123456/../x", "guild_id").is_err());
    }

    #[test]
    fn path_components_are_percent_encoded() {
        assert_eq!(encode_component("hello world"), "hello%20world");
        assert_eq!(encode_component("name:id"), "name%3Aid");
        assert_eq!(encode_component("✨"), "%E2%9C%A8");
    }

    #[test]
    fn message_nonce_is_stable_and_within_discord_limit() {
        assert_eq!(message_nonce("ab-cd-ef"), "abcdef");
        assert_eq!(
            message_nonce("012345678901234567890123456789"),
            "0123456789012345678901234"
        );
    }

    #[tokio::test]
    async fn emit_replays_a_stable_key_without_resetting_delivery_state() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard library should install");

        emit_with_key(&db, "stable-replay-key", "same payload")
            .await
            .expect("first effect should be emitted");
        db.query(
            "UPDATE distime_outbox SET state = 'done', attempts = 3, delivered_at = time::now() WHERE key = 'stable-replay-key'",
        )
        .await
        .expect("test outbox state should update")
        .check()
        .expect("test outbox state update should succeed");

        emit_with_key(&db, "stable-replay-key", "same payload")
            .await
            .expect("matching replay should return the original effect");

        let rows = outbox_rows(&db).await;
        assert_eq!(rows.len(), 1, "a replay must not create another effect");
        assert_eq!(rows[0]["state"], "done");
        assert_eq!(rows[0]["attempts"], 3);
        assert_eq!(rows[0]["payload"]["content"], "same payload");
    }

    #[tokio::test]
    async fn emit_rejects_reusing_a_stable_key_for_a_different_effect() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard library should install");

        emit_with_key(&db, "conflicting-key", "original payload")
            .await
            .expect("first effect should be emitted");

        let replay = emit_with_key(&db, "conflicting-key", "different payload").await;
        assert!(
            replay.is_err(),
            "a stable key must not silently identify a different effect"
        );

        let rows = outbox_rows(&db).await;
        assert_eq!(rows.len(), 1, "a conflicting replay must not add an effect");
        assert_eq!(rows[0]["payload"]["content"], "original payload");
    }

    #[tokio::test]
    async fn concurrent_matching_emit_calls_share_one_stable_effect() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard library should install");

        let (first, second) = tokio::join!(
            emit_with_key(&db, "concurrent-key", "same payload"),
            emit_with_key(&db, "concurrent-key", "same payload"),
        );
        first.expect("first concurrent effect should succeed");
        second.expect("second concurrent effect should reuse the first");

        let rows = outbox_rows(&db).await;
        assert_eq!(
            rows.len(),
            1,
            "concurrent calls with one stable key must persist one effect"
        );
        assert_eq!(rows[0]["key"], "concurrent-key");
        assert_eq!(rows[0]["payload"]["content"], "same payload");
    }

    #[tokio::test]
    async fn outbox_claims_are_exclusive_until_the_lease_expires() {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&db)
            .await
            .expect("standard library should install");
        db.query(
            "RETURN fn::distime::emit('discord.message.create', { channel: '12345678901234567', content: 'hello' }, 'lease-test')",
        )
        .await
        .expect("outbox effect should be emitted")
        .check()
        .expect("outbox effect should persist");

        let first = super::claim_next(&db, "worker-one")
            .await
            .expect("first worker should query the outbox")
            .expect("first worker should claim the pending row");
        assert_eq!(first["state"], "running");
        assert_eq!(first["attempts"], 1);
        assert_eq!(first["locked_by"], "worker-one");

        assert!(
            super::claim_next(&db, "worker-two")
                .await
                .expect("second worker should query the outbox")
                .is_none(),
            "a live lease must prevent a concurrent claim"
        );

        let id = super::record_id(&first).expect("claimed row should have an ID");
        db.query("UPDATE type::record('distime_outbox', $id) SET lease_until = time::now() - 1s")
            .bind(("id", id))
            .await
            .expect("test lease should expire")
            .check()
            .expect("test lease should update");

        let reclaimed = super::claim_next(&db, "worker-two")
            .await
            .expect("expired row should be queryable")
            .expect("second worker should reclaim the expired row");
        assert_eq!(reclaimed["attempts"], 2);
        assert_eq!(reclaimed["locked_by"], "worker-two");
    }

    #[test]
    fn retry_delay_is_exponential_and_capped() {
        assert_eq!(retry_delay(1), Duration::from_secs(5));
        assert_eq!(retry_delay(2), Duration::from_secs(10));
        assert_eq!(retry_delay(12), Duration::from_secs(3600));
    }

    #[tokio::test]
    async fn outbox_rate_limit_retry_stays_inside_one_delivery_attempt() {
        let (base, server) = mock_discord_server(vec![
            MockReply::Respond {
                status: 429,
                body: r#"{"retry_after":0.0,"message":"rate limited"}"#,
            },
            MockReply::Respond {
                status: 200,
                body: r#"{"id":"12345678901234567"}"#,
            },
        ])
        .await;
        let (services, registry) = test_services(base).await;
        emit_test_message(&services, "rate-limit-retry").await;

        assert!(
            process_one(&services, &registry, "worker-one")
                .await
                .expect("outbox worker should process the rate-limited effect")
        );
        let row = outbox_row(&services.database).await;
        assert_eq!(row["state"], "done");
        assert_eq!(
            row["attempts"], 1,
            "Discord's 429 retry is one outbox attempt"
        );

        let requests = server.await.expect("mock Discord server should finish");
        assert_eq!(requests.len(), 2, "the HTTP client should retry the 429");
        assert_eq!(requests[0]["nonce"], requests[1]["nonce"]);
        assert_eq!(requests[0]["enforce_nonce"], true);
    }

    #[tokio::test]
    async fn failed_message_send_returns_to_durable_retry_without_http_replay() {
        let (base, server) = mock_discord_server(vec![MockReply::Respond {
            status: 503,
            body: r#"{"message":"temporary Discord outage"}"#,
        }])
        .await;
        let (services, registry) = test_services(base).await;
        emit_test_message(&services, "temporary-send-failure").await;

        assert!(
            process_one(&services, &registry, "worker-one")
                .await
                .expect("outbox worker should record a failed send")
        );
        let row = outbox_row(&services.database).await;
        assert_eq!(row["state"], "retry_wait");
        assert_eq!(row["attempts"], 1);
        assert!(
            row["last_error"]
                .as_str()
                .is_some_and(|message| message.contains("HTTP 503")),
            "the retry state should retain a bounded diagnostic"
        );
        assert!(
            row.get("locked_by").and_then(Value::as_str).is_none(),
            "failed delivery must release its worker lease"
        );

        let requests = server.await.expect("mock Discord server should finish");
        assert_eq!(
            requests.len(),
            1,
            "message-create POST must not be blindly retried inside the HTTP client"
        );
    }

    #[tokio::test]
    async fn discord_delivery_retry_does_not_reinvoke_the_committed_api_handler() {
        use kernel::registry::Lane;

        let (base, server) = mock_discord_server(vec![
            MockReply::Respond {
                status: 503,
                body: r#"{"message":"temporary Discord outage"}"#,
            },
            MockReply::Respond {
                status: 200,
                body: r#"{"id":"12345678901234567"}"#,
            },
        ])
        .await;
        let (services, registry) = test_services(base).await;
        services
            .database
            .query(
                r#"
                DEFINE API "/outbox-once"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        CREATE outbox_invocation_runs SET marker = "committed-once";
                        fn::distime::emit(
                            'discord.message.create',
                            { channel: '12345678901234567', content: 'committed effect' },
                            'handler-once-key'
                        );
                        {
                            status: 200,
                            body: { "$distime": "none", "tx": "commit" }
                        }
                    };
                "#,
            )
            .await
            .expect("test API should be defined")
            .check()
            .expect("test API definition should succeed");

        let outcome = crate::invoke::run(
            &services,
            Lane::Interaction,
            "/outbox-once",
            serde_json::json!({}),
            serde_json::json!({}),
        )
        .await
        .expect("the API handler should commit its application write and outbox row");
        assert_eq!(outcome.verdict, kernel::outcome::Verdict::Commit);

        assert!(
            process_one(&services, &registry, "worker-one")
                .await
                .expect("the first outbox attempt should run")
        );
        let failed = outbox_row(&services.database).await;
        assert_eq!(failed["state"], "retry_wait");
        assert_eq!(failed["attempts"], 1);

        services
            .database
            .query("UPDATE distime_outbox SET available_at = time::now() - 1s WHERE key = $key")
            .bind(("key", "handler-once-key".to_owned()))
            .await
            .expect("test retry should be made due")
            .check()
            .expect("test retry should update");

        assert!(
            process_one(&services, &registry, "worker-two")
                .await
                .expect("the second outbox attempt should run")
        );
        let delivered = outbox_row(&services.database).await;
        assert_eq!(delivered["state"], "done");
        assert_eq!(delivered["attempts"], 2);

        let mut response = services
            .database
            .query("SELECT * FROM outbox_invocation_runs")
            .await
            .expect("application write should be queryable")
            .check()
            .expect("application write query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("application invocation rows should decode");
        assert_eq!(
            rows.len(),
            1,
            "Discord delivery retry must not re-run the committed API handler"
        );

        let requests = server.await.expect("mock Discord server should finish");
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0]["nonce"], requests[1]["nonce"],
            "the delivery retry should retain the same message identity"
        );
    }

    #[tokio::test]
    async fn ambiguous_message_acknowledgement_retries_with_the_same_nonce() {
        let (base, server) = mock_discord_server(vec![
            MockReply::DropConnection,
            MockReply::Respond {
                status: 200,
                body: r#"{"id":"12345678901234567"}"#,
            },
        ])
        .await;
        let (services, registry) = test_services(base).await;
        emit_test_message(&services, "ambiguous-message-ack").await;

        assert!(
            process_one(&services, &registry, "worker-one")
                .await
                .expect("first delivery should be recorded as attempted")
        );
        let failed = outbox_row(&services.database).await;
        assert_eq!(failed["state"], "retry_wait");
        assert_eq!(failed["attempts"], 1);

        services
            .database
            .query("UPDATE distime_outbox SET available_at = time::now() - 1s WHERE key = $key")
            .bind(("key", "ambiguous-message-ack".to_owned()))
            .await
            .expect("test retry should be made due")
            .check()
            .expect("test retry should update");

        assert!(
            process_one(&services, &registry, "worker-two")
                .await
                .expect("second delivery should recover after the ambiguous acknowledgement")
        );
        let delivered = outbox_row(&services.database).await;
        assert_eq!(delivered["state"], "done");
        assert_eq!(delivered["attempts"], 2);

        let requests = server.await.expect("mock Discord server should finish");
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0]["nonce"], requests[1]["nonce"],
            "a retry must carry the same nonce for Discord's bounded deduplication"
        );
        assert_eq!(requests[0]["enforce_nonce"], true);
        assert_eq!(requests[1]["enforce_nonce"], true);
    }

    #[tokio::test]
    async fn crash_after_remote_acceptance_replays_the_same_message_identity() {
        let (base, server) = mock_discord_server(vec![
            MockReply::Respond {
                status: 200,
                body: r#"{"id":"12345678901234567"}"#,
            },
            MockReply::Respond {
                status: 200,
                body: r#"{"id":"12345678901234567"}"#,
            },
        ])
        .await;
        let (services, registry) = test_services(base).await;
        emit_test_message(&services, "crash-after-acceptance").await;

        let claimed = claim_next(&services.database, "worker-before-crash")
            .await
            .expect("first worker should inspect the outbox")
            .expect("first worker should claim the message");
        let id = record_id(&claimed).expect("claimed row should have an ID");
        let payload = claimed["payload"].clone();
        dispatch(
            &services,
            &registry,
            &id,
            "discord.message.create",
            &payload,
        )
        .await
        .expect("mock Discord should accept the first message");

        // Simulate process death after Discord accepted the request but before
        // the outbox worker recorded the done state.
        services
            .database
            .query("UPDATE type::record('distime_outbox', $id) SET lease_until = time::now() - 1s")
            .bind(("id", id))
            .await
            .expect("test crash should expire the first worker lease")
            .check()
            .expect("test crash lease should be updated");

        assert!(
            process_one(&services, &registry, "worker-after-restart")
                .await
                .expect("restarted worker should recover the leased message")
        );
        let row = outbox_row(&services.database).await;
        assert_eq!(row["state"], "done");
        assert_eq!(row["attempts"], 2);

        let requests = server.await.expect("mock Discord server should finish");
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["nonce"], requests[1]["nonce"]);
        assert_eq!(requests[0]["content"], requests[1]["content"]);
        assert_eq!(requests[0]["enforce_nonce"], true);
        assert_eq!(requests[1]["enforce_nonce"], true);
    }

    #[tokio::test]
    async fn scheduling_effect_resolves_the_compiled_local_job_name() {
        use chrono::Utc;
        use kernel::{
            registry::{SystemHandle, SystemState, SystemsRegistry},
            scheduler::{ScheduleMsg, Spec},
        };
        use std::{
            collections::HashMap,
            fs,
            sync::Arc,
            time::{SystemTime, UNIX_EPOCH},
        };
        use tokio::sync::{RwLock, mpsc};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("distime-job-route-{nonce}"));
        fs::create_dir_all(root.join("jobs")).expect("job feature directory should exist");
        fs::write(
            root.join("jobs/reminder.surql"),
            r#"DEFINE API OVERWRITE "/job"
    FOR post
    PERMISSIONS NONE
    THEN { fn::distime::none() }
    COMMENT "One-shot reminder job.";

RETURN fn::distime::declare::job({
    id: "job",
    cron: NONE,
    capabilities: NONE
});"#,
        )
        .expect("job feature source should be written");

        let (mut units, mut errors) = manifest::project::inspect(&root);
        assert!(
            errors.is_empty(),
            "job feature should be discovered: {}",
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
        errors.extend(manifest::project::resolve_apis(&mut units, &root).await);
        assert!(
            errors.is_empty(),
            "job feature should resolve: {}",
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
        let routes = units
            .into_iter()
            .next()
            .expect("the job feature should create one application unit")
            .api_routes;

        let database = database::connect_memory()
            .await
            .expect("in-memory database should start");
        database::stdlib::bootstrap(&database)
            .await
            .expect("Distime standard library should install");

        let state = SystemState {
            api_routes: routes,
            ..SystemState::default()
        };
        let (handle, _receivers) = SystemHandle::channel(Arc::new(state));
        let registry: SystemsRegistry =
            Arc::new(RwLock::new(HashMap::from([("app".to_owned(), handle)])));
        let (scheduler, mut scheduled) = mpsc::channel(8);
        let services = crate::Services {
            database: database.clone(),
            client: Arc::new(
                discord::http::DiscordClient::with_base(
                    "test-token".into(),
                    "http://127.0.0.1:1".into(),
                )
                .expect("test HTTP client should be constructed"),
            ),
            scheduler,
            guild_id: "12345678901234567".into(),
        };
        let at = (Utc::now() + chrono::Duration::hours(1)).to_rfc3339();

        super::schedule_job(
            &services,
            &registry,
            "outbox-instance-1",
            &serde_json::json!({
                "system": "app",
                "job": "reminder",
                "at": at,
                "params": {}
            }),
        )
        .await
        .expect("the scheduling effect should resolve and persist the job");

        let mut response = database
            .query(
                "SELECT system, job FROM distime_scheduled WHERE id = type::record('distime_scheduled', $id)",
            )
            .bind(("id", "outbox-instance-1".to_owned()))
            .await
            .expect("scheduled record should be queryable")
            .check()
            .expect("scheduled record query should succeed");
        let rows: Vec<serde_json::Value> =
            response.take(0).expect("scheduled record should decode");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["system"], "app");
        assert_eq!(rows[0]["job"], "reminder");

        match scheduled
            .try_recv()
            .expect("scheduler should receive the job")
        {
            ScheduleMsg::Add { system, job, spec } => {
                assert_eq!(system, "app");
                assert_eq!(job, "reminder");
                assert!(matches!(
                    *spec,
                    Spec::Once {
                        id: Some(ref id),
                        ..
                    } if id == "outbox-instance-1"
                ));
            }
            _ => panic!("expected a one-shot scheduler registration"),
        }

        fs::remove_dir_all(root).expect("temporary job project should be removed");
    }
}
