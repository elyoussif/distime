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
                if bucket.remaining == 0 {
                    bucket.reset_at.filter(|t| *t > Instant::now())
                } else {
                    bucket.remaining -= 1;
                    None
                }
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
                .and_then(|v| v.parse::<f64>().ok());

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
                let wait = json["retry_after"].as_f64().or(retry_header).unwrap_or(1.0);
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

            if status >= 500 && attempt == 0 {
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


#[cfg(test)]
mod bucket_key_tests {
    use super::{Method, bucket_key};

    #[test]
    fn audit_reason_query_does_not_change_the_rate_limit_bucket() {
        assert_eq!(
            bucket_key(Method::Delete, "/guilds/12345678901234567/members/23456789012345678"),
            bucket_key(
                Method::Delete,
                "/guilds/12345678901234567/members/23456789012345678?reason=moderation"
            )
        );
    }
}
