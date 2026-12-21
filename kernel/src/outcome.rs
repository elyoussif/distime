//! The typed contract between an API reply and Discord.
//!
//! Two rules, both learned from bugs:
//!   1. STATUS NEVER DECIDES THE TRANSACTION. A cooldown guard writes a
//!      bucket and returns 429; rolling back on >=400 would erase the bucket
//!      and the cooldown would never fire. The author states the verdict.
//!   2. Untagged bodies are DATA. No key-sniffing, so `{ error: null }` in a
//!      domain row can never hijack the response.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Commit,
    Rollback,
}

#[derive(Clone, Debug)]
pub enum Response {
    /// Nothing to send. A deferred interaction must still be completed.
    None,
    /// Route-level `render` applies ONLY here.
    Data(Value),
    Reply(Value),
    Render {
        view: String,
        rows: Value,
        params: Value,
    },
    Deny {
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub status: u16,
    pub verdict: Verdict,
    pub response: Response,
    pub request_id: Option<String>,
}

pub fn decode(reply: database::apis::Reply) -> Outcome {
    let request_id = reply.request_id();
    let body = reply.body.into_json_value();
    let tag = body.get("$distime").and_then(Value::as_str);

    let verdict = match body.get("tx").and_then(Value::as_str) {
        Some("rollback") => Verdict::Rollback,
        _ => Verdict::Commit,
    };

    let field = |k: &str| body.get(k).cloned().unwrap_or(Value::Null);
    let response = match tag {
        Some("reply") => Response::Reply(field("payload")),
        Some("render") => Response::Render {
            view: field("view").as_str().unwrap_or_default().to_owned(),
            rows: field("rows"),
            params: field("params"),
        },
        Some("deny") => Response::Deny {
            message: field("message").as_str().unwrap_or_default().to_owned(),
        },
        Some("none") => Response::None,
        _ => Response::Data(body),
    };

    Outcome {
        status: reply.status,
        verdict,
        response,
        request_id,
    }
}
