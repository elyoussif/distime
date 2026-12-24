//! The typed contract between an API reply and Discord.
//!
//! 1. HTTP status never decides the transaction. A cooldown guard writes a
//!    bucket and returns 429; rolling back on >=400 would erase the bucket.
//! 2. Untagged bodies are data. Their fields are never interpreted as
//!    framework control data (including a domain field named tx).
//! 3. Tagged Distime envelopes must carry an explicit, valid transaction
//!    verdict. A malformed framework response is never silently committed.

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
    /// Route-level render applies ONLY here.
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

pub fn decode(reply: database::apis::Reply) -> Result<Outcome, String> {
    decode_body(
        reply.status,
        reply.request_id(),
        reply.body.into_json_value(),
    )
}

fn decode_body(status: u16, request_id: Option<String>, body: Value) -> Result<Outcome, String> {
    let tag = match body.get("$distime") {
        None => None,
        Some(Value::String(tag)) => Some(tag.as_str()),
        Some(_) => return Err("Distime response marker '$distime' must be a string".into()),
    };

    // Raw, untagged API data is committed by definition. Do not inspect a
    // business object's tx field; only Distime envelopes own that field.
    let verdict = match tag {
        None => Verdict::Commit,
        Some(_) => match body.get("tx").and_then(Value::as_str) {
            Some("commit") => Verdict::Commit,
            Some("rollback") => Verdict::Rollback,
            Some(value) => {
                return Err(format!(
                    "invalid Distime transaction verdict '{value}'; expected 'commit' or 'rollback'"
                ));
            }
            None => {
                return Err("tagged Distime response is missing a valid 'tx' verdict".into());
            }
        },
    };

    let field = |key: &str| body.get(key).cloned().unwrap_or(Value::Null);
    let response = match tag {
        None => Response::Data(body.clone()),
        Some("reply") => Response::Reply(field("payload")),
        Some("render") => {
            let view = body
                .get("view")
                .and_then(Value::as_str)
                .filter(|view| !view.is_empty())
                .ok_or_else(|| "Distime render response requires a non-empty 'view'".to_owned())?;
            Response::Render {
                view: view.to_owned(),
                rows: field("rows"),
                params: field("params"),
            }
        }
        Some("deny") => {
            let message = body
                .get("message")
                .and_then(Value::as_str)
                .ok_or_else(|| "Distime deny response requires a string 'message'".to_owned())?;
            Response::Deny {
                message: message.to_owned(),
            }
        }
        Some("none") => Response::None,
        // Autocomplete owns the choices payload shape. Keep its envelope
        // available to that specialized decoder for now.
        Some("choices") => Response::Data(body.clone()),
        Some(other) => return Err(format!("unknown Distime response kind '{other}'")),
    };

    Ok(Outcome {
        status,
        verdict,
        response,
        request_id,
    })
}

#[cfg(test)]
mod tests {
    use super::{Response, Verdict, decode_body};
    use serde_json::json;

    #[test]
    fn untagged_body_is_data_even_when_it_contains_a_tx_field() {
        let outcome = decode_body(
            200,
            None,
            json!({ "id": "order:one", "tx": "rollback", "error": null }),
        )
        .expect("ordinary API data should decode");
        assert_eq!(outcome.verdict, Verdict::Commit);
        assert!(matches!(outcome.response, Response::Data(value) if value["tx"] == "rollback"));
    }

    #[test]
    fn tagged_responses_require_an_explicit_verdict() {
        let missing = decode_body(200, None, json!({ "$distime": "none" }));
        assert!(missing.unwrap_err().contains("missing a valid 'tx'"));
        let invalid = decode_body(200, None, json!({ "$distime": "none", "tx": "commited" }));
        assert!(
            invalid
                .unwrap_err()
                .contains("invalid Distime transaction verdict")
        );
    }

    #[test]
    fn tagged_responses_decode_both_transaction_verdicts() {
        let commit = decode_body(
            200,
            Some("request-1".into()),
            json!({ "$distime": "none", "tx": "commit" }),
        )
        .expect("valid commit envelope should decode");
        assert_eq!(commit.verdict, Verdict::Commit);
        assert_eq!(commit.request_id.as_deref(), Some("request-1"));

        let rollback = decode_body(
            429,
            None,
            json!({ "$distime": "deny", "tx": "rollback", "message": "slow down" }),
        )
        .expect("valid rollback envelope should decode");
        assert_eq!(rollback.verdict, Verdict::Rollback);
        assert!(matches!(rollback.response, Response::Deny { message } if message == "slow down"));
    }

    #[test]
    fn unknown_or_malformed_distime_markers_are_rejected() {
        assert!(decode_body(200, None, json!({ "$distime": 7, "tx": "commit" })).is_err());
        assert!(decode_body(200, None, json!({ "$distime": "replly", "tx": "commit" })).is_err());
    }

    #[test]
    fn render_and_deny_envelopes_validate_required_fields() {
        assert!(
            decode_body(
                200,
                None,
                json!({ "$distime": "render", "tx": "commit", "rows": [] })
            )
            .is_err()
        );
        assert!(
            decode_body(
                403,
                None,
                json!({ "$distime": "deny", "tx": "rollback", "message": 42 })
            )
            .is_err()
        );
    }
}
