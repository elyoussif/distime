use serde_json::{Value, json};

use kernel::registry::Lane;
use crate::{invoke, outbound::dispatch_api_outcome};

pub async fn handle_event(
    system: &crate::system::System,
    event_name: &str,
    payload: &Value,
) -> diagnostics::Result<()> {
    let Some(route) = system
        .state
        .api_routes
        .events
        .iter()
        .find(|route| route.name == event_name)
    else {
        return Ok(());
    };

    if route.ignore_bots {
        let is_bot = payload
            .pointer("/author/bot")
            .or_else(|| payload.pointer("/user/bot"))
            .or_else(|| payload.pointer("/member/user/bot"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if is_bot {
            return Ok(());
        }
    }
    if !route.channels.is_empty() {
        let channel = payload["channel_id"].as_str().unwrap_or_default();
        if !route.channels.iter().any(|allowed| allowed == channel) {
            return Ok(());
        }
    }

    let context = json!({
        "kind": "event",
        "event": event_name,
        "user_id": payload.pointer("/author/id")
            .or_else(|| payload.pointer("/user/id"))
            .or_else(|| payload.pointer("/member/user/id")),
        "guild_id": payload.get("guild_id"),
        "channel_id": payload.get("channel_id"),
        "payload": payload,
    });
    let outcome = invoke::run(
        &system.services,
        Lane::Event,
        &route.api,
        json!({ "ctx": context, "event": payload }),
    )
    .await?;
    dispatch_api_outcome(system, outcome).await
}
