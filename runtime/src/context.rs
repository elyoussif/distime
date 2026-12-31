//! Runtime-owned common request context.
//!
//! Every API route receives the same identity and routing fields in
//! $request.context. Request bodies and typed route parameters remain in their
//! native $request.body and $request.params locations.

use serde_json::{Map, Value, json};

fn string_field(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| value.is_string() && !value.is_null())
        .cloned()
}

fn base(
    context: Value,
    system: &str,
    route: &str,
    request_id: Option<Value>,
    user_id: Option<Value>,
    guild_id: Option<Value>,
    channel_id: Option<Value>,
    roles: Option<Value>,
    permissions: Option<Value>,
    app_permissions: Option<Value>,
) -> Value {
    let mut fields: Map<String, Value> = context.as_object().cloned().unwrap_or_default();

    fields.insert("system".into(), Value::String(system.to_owned()));
    fields.insert("route".into(), Value::String(route.to_owned()));
    fields.insert("request_id".into(), request_id.unwrap_or(Value::Null));
    fields.insert("user_id".into(), user_id.unwrap_or(Value::Null));
    fields.insert("guild_id".into(), guild_id.unwrap_or(Value::Null));
    fields.insert("channel_id".into(), channel_id.unwrap_or(Value::Null));
    fields.insert("roles".into(), roles.unwrap_or_else(|| json!([])));
    fields.insert(
        "permissions".into(),
        permissions.unwrap_or_else(|| json!("0")),
    );
    fields.insert(
        "app_permissions".into(),
        app_permissions.unwrap_or_else(|| json!("0")),
    );

    Value::Object(fields)
}

/// Add the common context for a Discord interaction (command, component,
/// modal, or autocomplete). Guild member permissions and roles are optional
/// in DMs, so the helpers receive safe empty defaults there.
pub fn interaction(context: Value, system: &str, route: &str, payload: &Value) -> Value {
    let roles = payload
        .pointer("/member/roles")
        .filter(|value| value.is_array())
        .cloned();
    let permissions = string_field(payload.pointer("/member/permissions"));
    let app_permissions = string_field(payload.get("app_permissions"));

    base(
        context,
        system,
        route,
        string_field(payload.get("id")),
        string_field(
            payload
                .pointer("/member/user/id")
                .or_else(|| payload.pointer("/user/id")),
        ),
        string_field(payload.get("guild_id")),
        string_field(payload.get("channel_id")),
        roles,
        permissions,
        app_permissions,
    )
}

/// Add the common context for a Gateway event. Discord event payloads do not
/// provide a single globally unique request ID, so request_id remains null.
/// Durable inbox-managed events may carry Distime's receipt identity separately
/// in the context metadata as delivery_id.
pub fn event(context: Value, system: &str, route: &str, payload: &Value) -> Value {
    let roles = payload
        .pointer("/member/roles")
        .filter(|value| value.is_array())
        .cloned();
    let permissions = string_field(payload.pointer("/member/permissions"));

    base(
        context,
        system,
        route,
        None,
        string_field(
            payload
                .pointer("/author/id")
                .or_else(|| payload.pointer("/user/id"))
                .or_else(|| payload.pointer("/member/user/id")),
        ),
        string_field(payload.get("guild_id")),
        string_field(payload.get("channel_id")),
        roles,
        permissions,
        None,
    )
}

/// A scheduled job executes as the configured bot in its configured guild,
/// but has no initiating Discord user or interaction permission context.
pub fn job(context: Value, system: &str, route: &str, guild_id: &str) -> Value {
    base(
        context,
        system,
        route,
        None,
        None,
        Some(Value::String(guild_id.to_owned())),
        None,
        None,
        None,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::{event, interaction, job};
    use serde_json::{Value, json};

    #[test]
    fn interaction_context_preserves_route_data_and_adds_common_identity() {
        let context = interaction(
            json!({ "kind": "component", "values": ["yes"] }),
            "economy",
            "/economy/components/confirm",
            &json!({
                "id": "98765432101234567",
                "guild_id": "12345678901234567",
                "channel_id": "12345678901234568",
                "member": {
                    "user": { "id": "12345678901234569" },
                    "roles": ["12345678901234570"],
                    "permissions": "8"
                },
                "app_permissions": "2048"
            }),
        );

        assert_eq!(context["system"], "economy");
        assert_eq!(context["route"], "/economy/components/confirm");
        assert_eq!(context["request_id"], "98765432101234567");
        assert_eq!(context["user_id"], "12345678901234569");
        assert_eq!(context["roles"], json!(["12345678901234570"]));
        assert_eq!(context["permissions"], "8");
        assert_eq!(context["app_permissions"], "2048");
        assert!(context.get("params").is_none());
        assert_eq!(context["values"], json!(["yes"]));
    }

    #[test]
    fn direct_messages_receive_safe_empty_role_and_permission_defaults() {
        let context = interaction(
            json!({ "kind": "command" }),
            "general",
            "/general/commands/ping",
            &json!({
                "id": "98765432101234567",
                "user": { "id": "12345678901234567" },
                "channel_id": "12345678901234568"
            }),
        );

        assert_eq!(context["user_id"], "12345678901234567");
        assert!(context.get("options").is_none());
        assert!(context["guild_id"].is_null());
        assert_eq!(context["roles"], json!([]));
        assert_eq!(context["permissions"], "0");
        assert_eq!(context["app_permissions"], "0");
    }

    #[test]
    fn job_context_preserves_a_host_owned_discord_invite_snapshot() {
        let context = job(
            json!({
                "kind": "job",
                "job": "invitation_watch_snapshot",
                "discord": {
                    "guild_invites": {
                        "access_state": "metadata_partial",
                        "invite_count": 1,
                        "invites": [{ "code_fingerprint": "hmac-sha256-v1:private" }]
                    }
                }
            }),
            "app",
            "/ivs",
            "12345678901234567",
        );
        assert_eq!(
            context["discord"]["guild_invites"]["access_state"],
            "metadata_partial"
        );
        assert_eq!(
            context["discord"]["guild_invites"]["invites"][0]["code_fingerprint"],
            "hmac-sha256-v1:private"
        );
        assert!(
            context["discord"]["guild_invites"]["invites"][0]
                .get("code")
                .is_none()
        );
        assert_eq!(context["guild_id"], "12345678901234567");
    }

    #[test]
    fn event_and_job_contexts_share_the_same_base_fields() {
        let event = event(
            json!({ "kind": "event", "event": "message_create" }),
            "moderation",
            "/moderation/events/message_create",
            &json!({
                "author": { "id": "12345678901234567", "bot": false },
                "guild_id": "12345678901234568",
                "channel_id": "12345678901234569",
                "member": { "roles": ["12345678901234570"], "permissions": "16" }
            }),
        );
        assert_eq!(event["route"], "/moderation/events/message_create");
        assert_eq!(event["request_id"], Value::Null);
        assert_eq!(event["user_id"], "12345678901234567");
        assert_eq!(event["permissions"], "16");

        let job = job(
            json!({ "kind": "job", "job": "refresh", "params": { "page": 1 } }),
            "catalogue",
            "/catalogue/jobs/refresh",
            "12345678901234571",
        );
        assert_eq!(job["system"], "catalogue");
        assert_eq!(job["guild_id"], "12345678901234571");
        assert_eq!(job["user_id"], Value::Null);
        assert_eq!(job["permissions"], "0");
        assert_eq!(job["params"]["page"], 1);
    }
}
