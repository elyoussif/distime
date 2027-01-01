use reqwest::{Client, header};
use serde_json::Value;
use std::{collections::HashMap, fmt};
use tokio::{
    sync::RwLock,
    time::{Duration, Instant},
};

const API: &str = "https://discord.com/api/v10";
const USER_AGENT: &str = "DiscordBot (distime, 1.0)";

#[derive(Clone, Copy, Debug)]
pub enum Method {
    Get,
    Post,
    Patch,
    Put,
    Delete,
}

/// One file the engine is uploading. Bytes are read by the engine from a
/// whitelisted asset, never supplied by a handler.
pub struct Upload {
    pub name: String,
    pub bytes: Vec<u8>,
    pub mime: String,
}

#[derive(Debug)]
pub enum DiscordError {
    Transport(String),
    Api {
        status: u16,
        code: Option<i64>,
        message: String,
        errors: Option<Value>,
    },
}

impl fmt::Display for DiscordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiscordError::Transport(e) => write!(f, "discord request failed: {e}"),
            DiscordError::Api {
                status,
                code,
                message,
                errors,
            } => {
                write!(f, "discord rejected the request ({status}")?;
                if let Some(code) = code {
                    write!(f, ", code {code}")?;
                }
                write!(f, "): {message}")?;
                if let Some(errors) = errors {
                    write!(
                        f,
                        "\n{}",
                        serde_json::to_string_pretty(errors).unwrap_or_default()
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn transport(error: impl fmt::Display) -> DiscordError {
    DiscordError::Transport(error.to_string())
}

/// A server may have applied a non-idempotent request before returning 5xx.
/// Retrying it can duplicate messages or interaction callbacks.
fn retries_server_error(method: Method) -> bool {
    matches!(method, Method::Get | Method::Put | Method::Delete)
}

/// Parse only finite, non-negative delays. External headers must never be
/// allowed to reach Duration::from_secs_f64 with NaN, infinity, or negatives.
fn valid_delay_seconds(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn build_client(timeout: Duration) -> Result<Client, DiscordError> {
    let mut headers = header::HeaderMap::new();
    headers.insert("User-Agent", USER_AGENT.parse().unwrap());
    Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(3))
        .default_headers(headers)
        .build()
        .map_err(transport)
}

// ── Rate limiter ──────────────────────────────────────────────────────

#[derive(Debug)]
struct Bucket {
    remaining: u32,
    reset_at: Option<Instant>,
}

const UNKNOWN_BUCKET_RESET: Duration = Duration::from_secs(1);

/// Consume one local slot. Once a known reset expires, allow one probe so
/// Discord can publish the new bucket count; subsequent callers wait for that
/// response rather than all treating the expired deadline as unlimited quota.
fn consume_bucket(bucket: &mut Bucket, now: Instant) -> Option<Instant> {
    if bucket.remaining > 0 {
        bucket.remaining -= 1;
        return None;
    }

    match bucket.reset_at {
        Some(deadline) if deadline > now => Some(deadline),
        Some(_) => {
            bucket.remaining = 0;
            bucket.reset_at = None;
            None
        }
        None => {
            let deadline = now + UNKNOWN_BUCKET_RESET;
            bucket.reset_at = Some(deadline);
            Some(deadline)
        }
    }
}

#[derive(Default)]
pub struct RateLimiter {
    buckets: RwLock<HashMap<String, Bucket>>,
    /// Route key → Discord's bucket hash. Two routes can share a bucket;
    /// only the header tells us, so we adopt it the first time we see it.
    aliases: RwLock<HashMap<String, String>>,
    global_until: RwLock<Option<Instant>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            buckets: RwLock::new(HashMap::new()),
            aliases: RwLock::new(HashMap::new()),
            global_until: RwLock::new(None),
        }
    }

    /// Blocks until the bucket (and global) allow a request through.
    pub async fn acquire(&self, key: &str) {
        let key = self
            .aliases
            .read()
            .await
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string());

        loop {
            let until = *self.global_until.read().await;
            if let Some(t) = until.filter(|t| *t > Instant::now()) {
                tokio::time::sleep(t - Instant::now()).await;
                continue;
            }

            // Check and consume under ONE lock: two callers can never spend
            // the same remaining slot.
            let wait = {
                let mut buckets = self.buckets.write().await;
                let bucket = buckets.entry(key.to_string()).or_insert(Bucket {
                    remaining: u32::MAX,
                    reset_at: None,
                });
                consume_bucket(bucket, Instant::now())
            };
            match wait {
                Some(t) => tokio::time::sleep(t - Instant::now()).await,
                None => return,
            }
        }
    }

    /// After each response, reconcile the bucket from Discord's headers.
    pub async fn record(&self, key: &str, headers: &header::HeaderMap) {
        let hash = headers
            .get("x-ratelimit-bucket")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if let Some(h) = &hash {
            self.aliases
                .write()
                .await
                .insert(key.to_string(), h.clone());
        }
        let effective = hash.unwrap_or_else(|| key.to_string());

        let mut buckets = self.buckets.write().await;
        let bucket = buckets.entry(effective).or_insert(Bucket {
            remaining: u32::MAX,
            reset_at: None,
        });

        if let Some(remaining) = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok())
        {
            bucket.remaining = remaining;
        }

        if let Some(reset_after) = headers
            .get("x-ratelimit-reset-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|value| valid_delay_seconds(*value).is_some_and(|seconds| seconds <= 86_400.0))
        {
            bucket.reset_at = Some(Instant::now() + Duration::from_secs_f64(reset_after));
        }

        // Global rate limit flag
        if headers
            .get("x-ratelimit-global")
            .and_then(|v| v.to_str().ok())
            == Some("true")
            && let Some(retry) = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|value| {
                    valid_delay_seconds(*value).is_some_and(|seconds| seconds <= 86_400.0)
                })
        {
            *self.global_until.write().await =
                Some(Instant::now() + Duration::from_secs_f64(retry));
        }
    }
}

/// Discord buckets are per-route AND per major parameter. Channel, guild,
/// and webhook (id + token) identify a bucket on their own; every other
/// numeric segment is a resource inside it.
fn bucket_key(method: Method, path: &str) -> String {
    let path = path.split('?').next().unwrap_or(path);
    let segs: Vec<&str> = path.split('/').collect();
    let major: &[usize] = match segs.as_slice() {
        ["", "channels", ..] | ["", "guilds", ..] => &[2],
        ["", "webhooks", ..] => &[2, 3],
        _ => &[],
    };
    let templated = segs
        .iter()
        .enumerate()
        .map(|(i, seg)| {
            if major.contains(&i) {
                (*seg).to_string()
            } else if !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()) {
                ":id".into()
            } else {
                (*seg).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("{method:?}:{templated}")
}

/// Interaction callbacks are keyed by token, not by route.
/// They're exempt from bucket rate limits.
fn is_rate_limited_path(path: &str) -> bool {
    !path.starts_with("/interactions/")
}

// ── Client ────────────────────────────────────────────────────────────

pub struct DiscordClient {
    client: Client,
    token: String,
    base: String,
    limiter: RateLimiter,
}

impl DiscordClient {
    pub fn new(token: String) -> Result<Self, DiscordError> {
        Self::with_base(token, API.to_owned())
    }

    pub fn with_base(token: String, base: String) -> Result<Self, DiscordError> {
        Ok(Self {
            client: build_client(Duration::from_secs(30))?,
            token,
            base,
            limiter: RateLimiter::new(),
        })
    }

    /// Fingerprint an invite code without exposing the redeemable code to
    /// durable inbox storage or project event handlers.
    ///
    /// The bot token is a high-entropy HMAC key and remains private to this
    /// client. Rotating the token intentionally rotates the fingerprint
    /// namespace, so correlations do not span credential changes.
    pub fn fingerprint_invite_code(&self, guild_id: Option<&str>, code: &str) -> String {
        use hmac::{Hmac, Mac};
        use sha2::Sha256;

        let mut mac = Hmac::<Sha256>::new_from_slice(self.token.as_bytes())
            .expect("HMAC accepts keys of any length");
        mac.update(b"distime:discord-invite-code:v1");
        mac.update(&[0]);
        if let Some(guild_id) = guild_id {
            mac.update(guild_id.as_bytes());
        }
        mac.update(&[0]);
        mac.update(code.as_bytes());
        let digest = mac.finalize().into_bytes();
        let hex = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("hmac-sha256-v1:{hex}")
    }

    /// Read guild invite metadata through one fixed, host-owned REST endpoint.
    /// Raw invite codes exist only while this response is being sanitized; the
    /// returned value contains guild-scoped HMAC fingerprints, never codes,
    /// invite URLs, inviter identities, or member information.
    ///
    /// A 403 is data coverage, not a retryable transport failure: Discord
    /// requires MANAGE_GUILD or VIEW_AUDIT_LOG to list invites. When the
    /// response omits Invite Metadata (for example, VIEW_AUDIT_LOG without
    /// MANAGE_GUILD), each missing field remains absent and the status is
    /// metadata_partial rather than silently treating it as zero.
    pub async fn guild_invites_snapshot(&self, guild_id: &str) -> Result<Value, DiscordError> {
        if !(17..=20).contains(&guild_id.len())
            || !guild_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(DiscordError::Transport(
                "configured guild ID is not a valid Discord snowflake".into(),
            ));
        }

        let path = format!("/guilds/{guild_id}/invites");
        let response = match self.call(Method::Get, &path, None, true).await {
            Ok(response) => response,
            Err(error) => {
                if let DiscordError::Api { status, .. } = &error {
                    if let Some(snapshot) = guild_invites_access_error_snapshot(*status) {
                        return Ok(snapshot);
                    }
                }
                return Err(error);
            }
        };
        sanitize_guild_invites(self, guild_id, response)
    }

    fn request(&self, method: Method, path: &str, authed: bool) -> reqwest::RequestBuilder {
        let verb = match method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut req = self.client.request(verb, format!("{}{path}", self.base));
        if authed {
            req = req.header("Authorization", format!("Bot {}", self.token));
        }
        req
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        authed: bool,
    ) -> Result<Value, DiscordError> {
        let payload = match body {
            Some(body) => serde_json::to_vec(body).map_err(transport)?,
            None => Vec::new(),
        };
        self.execute(method, path, || {
            Ok(self
                .request(method, path, authed)
                .header("Content-Type", "application/json")
                .body(payload.clone()))
        })
        .await
    }

    /// Multipart sibling of `call`: same limiter, same retry, same errors.
    /// The form is rebuilt per attempt because a 429 may need a second send.
    pub async fn call_multipart(
        &self,
        method: Method,
        path: &str,
        payload: &Value,
        files: &[Upload],
        authed: bool,
    ) -> Result<Value, DiscordError> {
        let json = serde_json::to_string(payload).map_err(transport)?;
        self.execute(method, path, || {
            let mut form = reqwest::multipart::Form::new().text("payload_json", json.clone());
            for (i, file) in files.iter().enumerate() {
                let part = reqwest::multipart::Part::bytes(file.bytes.clone())
                    .file_name(file.name.clone())
                    .mime_str(&file.mime)
                    .map_err(transport)?;
                form = form.part(format!("files[{i}]"), part);
            }
            Ok(self.request(method, path, authed).multipart(form))
        })
        .await
    }

    async fn execute<F>(&self, method: Method, path: &str, build: F) -> Result<Value, DiscordError>
    where
        F: Fn() -> Result<reqwest::RequestBuilder, DiscordError>,
    {
        let key = bucket_key(method, path);
        let rate_limited = is_rate_limited_path(path);
        for attempt in 0..2 {
            if rate_limited {
                self.limiter.acquire(&key).await;
            }
            let response = build()?.send().await.map_err(transport)?;
            if rate_limited {
                self.limiter.record(&key, response.headers()).await;
            }

            let retry_header = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<f64>().ok())
                .and_then(valid_delay_seconds);

            let status = response.status().as_u16();
            let text = response.text().await.map_err(transport)?;

            let json: Value = if text.is_empty() {
                Value::Null
            } else {
                serde_json::from_str(&text).unwrap_or(Value::Null)
            };

            if (200..300).contains(&status) {
                return Ok(json);
            }

            if status == 429 && attempt == 0 {
                let wait = json["retry_after"]
                    .as_f64()
                    .and_then(valid_delay_seconds)
                    .or(retry_header)
                    .unwrap_or(1.0);
                if wait > 120.0 {
                    return Err(DiscordError::Api {
                        status,
                        code: json["code"].as_i64(),
                        message: format!("rate limited for {wait}s -- not waiting that long"),
                        errors: json.get("errors").cloned(),
                    });
                }
                tracing::warn!(retry_after_secs = wait, route = %key, "hit a 429 -- waiting the full delay");
                tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                continue;
            }

            if status >= 500 && attempt == 0 && retries_server_error(method) {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0);
                tokio::time::sleep(Duration::from_millis(250 + (nanos % 750) as u64)).await;
                continue;
            }

            return Err(DiscordError::Api {
                status,
                code: json["code"].as_i64(),
                message: json["message"].as_str().unwrap_or("no message").to_owned(),
                errors: json.get("errors").cloned(),
            });
        }
        unreachable!("the loop returns on its second attempt")
    }
}

fn guild_invites_access_error_snapshot(status: u16) -> Option<Value> {
    let access_state = match status {
        403 => "permission_missing",
        404 => "guild_unavailable",
        _ => return None,
    };
    Some(serde_json::json!({
        "access_state": access_state,
        "invite_count": null,
        "metadata_complete": false,
        "invites": []
    }))
}

fn sanitize_guild_invites(
    client: &DiscordClient,
    guild_id: &str,
    response: Value,
) -> Result<Value, DiscordError> {
    let Some(invites) = response.as_array() else {
        return Err(DiscordError::Transport(
            "Discord returned an invalid guild invite list".into(),
        ));
    };

    let mut safe_invites = Vec::with_capacity(invites.len());
    let mut complete_metadata = true;
    for invite in invites {
        let Some(code) = invite
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
        else {
            return Err(DiscordError::Transport(
                "Discord returned a guild invite without a code".into(),
            ));
        };
        let mut safe = serde_json::Map::new();
        safe.insert(
            "code_fingerprint".into(),
            Value::String(client.fingerprint_invite_code(Some(guild_id), code)),
        );

        if let Some(channel_id) = invite.pointer("/channel/id").and_then(Value::as_str) {
            if (17..=20).contains(&channel_id.len())
                && channel_id.bytes().all(|byte| byte.is_ascii_digit())
            {
                safe.insert("channel_id".into(), Value::String(channel_id.to_owned()));
            }
        }

        for field in ["uses", "max_uses", "max_age"] {
            if let Some(value) = invite.get(field).and_then(Value::as_u64) {
                safe.insert(field.into(), Value::Number(value.into()));
            }
        }
        if let Some(value) = invite.get("temporary").and_then(Value::as_bool) {
            safe.insert("temporary".into(), Value::Bool(value));
        }
        for field in ["created_at", "expires_at"] {
            if let Some(value) = invite.get(field).and_then(Value::as_str) {
                if !value.is_empty() {
                    safe.insert(field.into(), Value::String(value.to_owned()));
                }
            }
        }

        let has_metadata = ["uses", "max_uses", "max_age", "temporary", "created_at"]
            .iter()
            .all(|field| safe.contains_key(*field));
        complete_metadata &= has_metadata;
        safe_invites.push(Value::Object(safe));
    }

    let access_state = if invites.is_empty() {
        "empty"
    } else if complete_metadata {
        "available"
    } else {
        "metadata_partial"
    };
    Ok(serde_json::json!({
        "access_state": access_state,
        "invite_count": safe_invites.len(),
        "metadata_complete": if invites.is_empty() { Value::Null } else { Value::Bool(complete_metadata) },
        "invites": safe_invites
    }))
}

#[cfg(test)]
mod bucket_key_tests {
    use super::{
        Bucket, Method, UNKNOWN_BUCKET_RESET, bucket_key, consume_bucket, retries_server_error,
        valid_delay_seconds,
    };
    use tokio::time::{Duration, Instant};

    #[tokio::test]
    async fn request_timeout_is_reported_as_a_transient_transport_error() {
        use super::{DiscordClient, DiscordError, RateLimiter, build_client};
        use tokio::{
            io::AsyncReadExt,
            net::TcpListener,
            time::sleep,
        };

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("timeout test listener should bind");
        let address = listener
            .local_addr()
            .expect("timeout test listener should have an address");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener
                .accept()
                .await
                .expect("timeout test should receive a request");
            let mut request = [0_u8; 1024];
            let _ = stream
                .read(&mut request)
                .await
                .expect("timeout test should read request headers");
            sleep(Duration::from_millis(150)).await;
        });

        let client = DiscordClient {
            client: build_client(Duration::from_millis(25))
                .expect("short-timeout HTTP client should build"),
            token: "test-token".into(),
            base: format!("http://{address}"),
            limiter: RateLimiter::new(),
        };
        let error = client
            .call(Method::Get, "/guilds/12345678901234567", None, true)
            .await
            .expect_err("the stalled response should time out");
        assert!(
            matches!(error, DiscordError::Transport(_)),
            "timeouts must remain distinguishable as retryable transport failures: {error}"
        );
        server.await.expect("timeout mock server should finish");
    }

    #[test]
    fn expired_bucket_reset_allows_one_probe_then_waits_for_a_fresh_header() {
        let now = Instant::now();
        let mut bucket = Bucket {
            remaining: 0,
            reset_at: Some(now - Duration::from_secs(1)),
        };

        assert_eq!(consume_bucket(&mut bucket, now), None);
        assert_eq!(bucket.remaining, 0);
        assert_eq!(bucket.reset_at, None);

        let next = consume_bucket(&mut bucket, now);
        assert_eq!(next, Some(now + UNKNOWN_BUCKET_RESET));
        assert_eq!(bucket.remaining, 0);
        assert_eq!(bucket.reset_at, next);
    }

    #[test]
    fn exhausted_bucket_waits_for_its_known_reset_deadline() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(3);
        let mut bucket = Bucket {
            remaining: 0,
            reset_at: Some(deadline),
        };

        assert_eq!(consume_bucket(&mut bucket, now), Some(deadline));
        assert_eq!(bucket.remaining, 0);
        assert_eq!(bucket.reset_at, Some(deadline));
    }

    #[test]
    fn server_error_retries_are_limited_to_idempotent_methods() {
        assert!(retries_server_error(Method::Get));
        assert!(retries_server_error(Method::Put));
        assert!(retries_server_error(Method::Delete));
        assert!(!retries_server_error(Method::Post));
        assert!(!retries_server_error(Method::Patch));
    }

    #[test]
    fn invalid_rate_limit_delays_are_ignored_instead_of_panicking() {
        assert_eq!(valid_delay_seconds(0.0), Some(0.0));
        assert_eq!(valid_delay_seconds(1.25), Some(1.25));
        assert_eq!(valid_delay_seconds(-1.0), None);
        assert_eq!(valid_delay_seconds(f64::NAN), None);
        assert_eq!(valid_delay_seconds(f64::INFINITY), None);
        assert_eq!(valid_delay_seconds(f64::NEG_INFINITY), None);
    }

    #[test]
    fn audit_reason_query_does_not_change_the_rate_limit_bucket() {
        assert_eq!(
            bucket_key(
                Method::Delete,
                "/guilds/12345678901234567/members/23456789012345678"
            ),
            bucket_key(
                Method::Delete,
                "/guilds/12345678901234567/members/23456789012345678?reason=moderation"
            )
        );
    }
}

#[cfg(test)]
mod guild_invite_snapshot_tests {
    use super::{DiscordClient, sanitize_guild_invites};
    use serde_json::json;

    fn client() -> DiscordClient {
        DiscordClient::with_base(
            "test-bot-token".to_owned(),
            "https://discord.invalid/api/v10".to_owned(),
        )
        .expect("test client should construct")
    }

    #[test]
    fn snapshot_sanitizes_codes_and_keeps_complete_usage_metadata() {
        let client = client();
        let snapshot = sanitize_guild_invites(
            &client,
            "10000000000000001",
            json!([{
                "code": "raw-invite-code",
                "channel": { "id": "10000000000000002" },
                "inviter": { "id": "10000000000000003", "username": "private-user" },
                "uses": 7,
                "max_uses": 25,
                "max_age": 3600,
                "temporary": false,
                "created_at": "2026-12-30T00:00:00Z",
                "expires_at": "2026-12-30T01:00:00Z"
            }]),
        )
        .expect("well-formed guild invite response should sanitize");

        assert_eq!(snapshot["access_state"], "available");
        assert_eq!(snapshot["invite_count"], 1);
        assert_eq!(snapshot["metadata_complete"], true);
        assert_eq!(snapshot["invites"][0]["uses"], 7);
        assert_eq!(snapshot["invites"][0]["max_uses"], 25);
        assert_eq!(snapshot["invites"][0]["channel_id"], "10000000000000002");
        let serialized = serde_json::to_string(&snapshot).unwrap();
        for private in [
            "raw-invite-code",
            "private-user",
            "10000000000000003",
            "discord.gg/",
        ] {
            assert!(!serialized.contains(private), "snapshot leaked {private}");
        }
        assert!(
            snapshot["invites"][0]["code_fingerprint"]
                .as_str()
                .unwrap()
                .starts_with("hmac-sha256-v1:")
        );
    }

    #[test]
    fn missing_invite_metadata_is_unknown_not_zero() {
        let snapshot = sanitize_guild_invites(
            &client(),
            "10000000000000001",
            json!([{
                "code": "limited-metadata-code",
                "channel": { "id": "10000000000000002" }
            }]),
        )
        .expect("limited invite response should still be reportable");
        assert_eq!(snapshot["access_state"], "metadata_partial");
        assert_eq!(snapshot["metadata_complete"], false);
        assert!(snapshot["invites"][0].get("uses").is_none());
        assert!(snapshot["invites"][0].get("max_uses").is_none());
    }

    #[test]
    fn empty_invite_list_does_not_claim_metadata_permissions() {
        let snapshot = sanitize_guild_invites(&client(), "10000000000000001", json!([]))
            .expect("an empty invite list is a valid response");
        assert_eq!(snapshot["access_state"], "empty");
        assert_eq!(snapshot["invite_count"], 0);
        assert!(snapshot["metadata_complete"].is_null());
    }

    #[test]
    fn forbidden_and_missing_guild_responses_keep_invite_count_unknown() {
        let forbidden = super::guild_invites_access_error_snapshot(403)
            .expect("403 should map to a permission coverage result");
        assert_eq!(forbidden["access_state"], "permission_missing");
        assert!(forbidden["invite_count"].is_null());
        assert_eq!(forbidden["metadata_complete"], false);

        let missing = super::guild_invites_access_error_snapshot(404)
            .expect("404 should map to an unavailable guild result");
        assert_eq!(missing["access_state"], "guild_unavailable");
        assert!(missing["invite_count"].is_null());
        assert_eq!(missing["metadata_complete"], false);

        assert!(super::guild_invites_access_error_snapshot(500).is_none());
    }

    #[test]
    fn malformed_invite_response_is_rejected_without_exposing_raw_data() {
        assert!(
            sanitize_guild_invites(&client(), "10000000000000001", json!({"code":"x"})).is_err()
        );
        assert!(
            sanitize_guild_invites(&client(), "10000000000000001", json!([{"uses": 1}])).is_err()
        );
    }
}

#[cfg(test)]
mod invite_fingerprint_tests {
    use super::DiscordClient;

    #[test]
    fn invite_fingerprints_are_stable_keyed_and_guild_scoped() {
        let client = DiscordClient::with_base(
            "test-bot-token".to_owned(),
            "https://discord.invalid/api/v10".to_owned(),
        )
        .expect("test client should construct");
        let same = DiscordClient::with_base(
            "test-bot-token".to_owned(),
            "https://discord.invalid/api/v10".to_owned(),
        )
        .expect("second test client should construct");
        let rotated = DiscordClient::with_base(
            "rotated-bot-token".to_owned(),
            "https://discord.invalid/api/v10".to_owned(),
        )
        .expect("rotated test client should construct");

        let fingerprint =
            client.fingerprint_invite_code(Some("10000000000000001"), "raw-invite-code");
        assert_eq!(
            fingerprint,
            same.fingerprint_invite_code(Some("10000000000000001"), "raw-invite-code")
        );
        assert_ne!(
            fingerprint,
            client.fingerprint_invite_code(Some("10000000000000002"), "raw-invite-code")
        );
        assert_ne!(
            fingerprint,
            rotated.fingerprint_invite_code(Some("10000000000000001"), "raw-invite-code")
        );
        assert!(!fingerprint.contains("raw-invite-code"));
    }
}
