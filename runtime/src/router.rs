use database::Connection;
use diagnostics::{Error, Result};
use discord::interaction::Core;
use kernel::{
    outcome::{Outcome, Response, Verdict},
    registry::Lane,
};
use manifest::{params::bind_declared_params, types::CooldownMode};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

use tokio::{
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::{outbound::respond_api, system::System};

#[tracing::instrument(skip_all, fields(system = %system.name))]
pub async fn route(system: &System, payload: &Value) -> Result<()> {
    let interaction_type = payload["type"].as_i64().unwrap_or(0);
    let data = &payload["data"];
    let core = Core::new(system.services.client.clone(), payload)
        .map_err(|error| Error::outbound(system.name.clone(), "interaction construction", error))?;

    match interaction_type {
        2 => route_command(system, &core, payload, data).await,
        3 => route_component(system, &core, payload, data).await,
        4 => route_autocomplete(system, &core, payload, data).await,
        5 => route_modal(system, &core, payload, data).await,
        _ => Ok(()),
    }
}

async fn route_command(
    system: &System,
    core: &Core,
    payload: &Value,
    data: &Value,
) -> Result<()> {
    let (path, resolved_options) = resolve_command_path(data);
    let route = system.state.api_routes.commands.get(&path).ok_or_else(|| {
        Error::outbound(
            system.name.clone(),
            "command routing",
            format!("no API route registered for command '{path}'"),
        )
    })?;

    if let Some(cooldown) = route.policy.cooldown {
        let key = cooldown_key(&system.name, &path, cooldown.mode, payload);
        if let Some(remaining) =
            check_cooldown(&system.cooldowns, &key, cooldown.duration()).await
        {
            let seconds = remaining.as_secs();
            core.reply(json!({
                "content": format!("Slow down — try again in {seconds}s."),
                "ephemeral": true,
            }))
            .await
            .map_err(|error| Error::outbound(system.name.clone(), "cooldown reply", error))?;
            return Ok(());
        }
    }

    let (options, _) = convert_options_json(&resolved_options);
    core.apply_defer(&system.name, route.policy.defer).await?;
    let context = json!({
        "kind": "command",
        "user_id": payload.pointer("/member/user/id")
            .or_else(|| payload.pointer("/user/id")),
        "guild_id": payload.get("guild_id"),
        "channel_id": payload.get("channel_id"),
        "options": Value::Object(options),
        "resolved": resolved_of(payload),
    });

    let outcome = match route.api.as_deref() {
        Some(api) => invoke_api(system, Lane::Interaction, api, &context, payload).await?,
        // A render-only command is a first-class declaration: no DB request
        // is invented merely to supply empty view rows.
        None => Outcome {
            status: 200,
            verdict: Verdict::Commit,
            response: Response::Data(json!([{}])),
            request_id: None,
        },
    };
    respond_api(system, core, route.render.as_deref(), outcome, payload).await
}

async fn route_component(
    system: &System,
    core: &Core,
    payload: &Value,
    data: &Value,
) -> Result<()> {
    let custom_id = data["custom_id"].as_str().unwrap_or_default();
    let Some((id, token)) = custom_id.split_once(':') else {
        state_reply(
            core,
            &system.name,
            "This button is from an older version — re-run the command.",
        )
        .await?;
        return Ok(());
    };
    let Some(route) = system.state.api_routes.components.get(id) else {
        state_reply(
            core,
            &system.name,
            "This button is from an older version — re-run the command.",
        )
        .await?;
        return Ok(());
    };

    maybe_sweep_expired(system);
    let Some(state) = component_state(&system.db, token).await? else {
        state_reply(
            core,
            &system.name,
            "This button has expired — re-run the command.",
        )
        .await?;
        return Ok(());
    };

    if let Some(cooldown) = route.policy.cooldown {
        let key = cooldown_key(&system.name, id, cooldown.mode, payload);
        if let Some(remaining) =
            check_cooldown(&system.cooldowns, &key, cooldown.duration()).await
        {
            let seconds = remaining.as_secs();
            core.reply(json!({
                "content": format!("Slow down — try again in {seconds}s."),
                "ephemeral": true,
            }))
            .await
            .map_err(|error| Error::outbound(system.name.clone(), "cooldown reply", error))?;
            return Ok(());
        }
    }

    if state.get("owner_only").and_then(Value::as_bool) == Some(true) {
        let clicker = user_id_of(payload).unwrap_or_default();
        let owner = state
            .get("owner")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if clicker != owner {
            state_reply(
                core,
                &system.name,
                "Only the person who started this can use it.",
            )
            .await?;
            return Ok(());
        }
    }
    if !claim_click(&system.db, token).await? {
        state_reply(core, &system.name, "This button has reached its limit.").await?;
        return Ok(());
    }

    let result: Result<Outcome> = async {
        let stored = state.get("params").cloned().unwrap_or(json!({}));
        let params = bind_declared_params(&system.name, &route.policy.params, &stored)?;
        core.apply_defer(&system.name, route.policy.defer).await?;
        let context = json!({
            "kind": "component",
            "user_id": payload.pointer("/member/user/id")
                .or_else(|| payload.pointer("/user/id")),
            "guild_id": payload.get("guild_id"),
            "channel_id": payload.get("channel_id"),
            "params": params,
            "resolved": resolved_of(payload),
            "values": data.get("values").cloned().unwrap_or_else(|| json!([])),
        });
        let api = route.api.as_deref().ok_or_else(|| {
            Error::internal(format!("component route '{id}' has no API endpoint"))
        })?;
        invoke_api(system, Lane::Interaction, api, &context, payload).await
    }
    .await;

    match result {
        Ok(outcome) => {
            let consume_click = outcome.verdict == Verdict::Commit;
            let response = respond_api(system, core, None, outcome, payload).await;
            if !consume_click || response.is_err() {
                release_click(&system.db, token).await;
            }
            response
        }
        Err(error) => {
            release_click(&system.db, token).await;
            Err(error)
        }
    }
}

async fn route_modal(
    system: &System,
    core: &Core,
    payload: &Value,
    data: &Value,
) -> Result<()> {
    let custom_id = data["custom_id"].as_str().unwrap_or_default();
    let Some((id, token)) = custom_id.split_once(':') else {
        state_reply(
            core,
            &system.name,
            "This form is from an older version — re-run the command.",
        )
        .await?;
        return Ok(());
    };
    let Some(route) = system.state.api_routes.modals.get(id) else {
        state_reply(
            core,
            &system.name,
            "This form is from an older version — re-run the command.",
        )
        .await?;
        return Ok(());
    };

    maybe_sweep_expired(system);
    let Some(state) = component_state(&system.db, token).await? else {
        state_reply(
            core,
            &system.name,
            "This form has expired — re-run the command.",
        )
        .await?;
        return Ok(());
    };

    if let Some(cooldown) = route.policy.cooldown {
        let key = cooldown_key(&system.name, id, cooldown.mode, payload);
        if let Some(remaining) =
            check_cooldown(&system.cooldowns, &key, cooldown.duration()).await
        {
            let seconds = remaining.as_secs();
            core.reply(json!({
                "content": format!("Slow down — try again in {seconds}s."),
                "ephemeral": true,
            }))
            .await
            .map_err(|error| Error::outbound(system.name.clone(), "cooldown reply", error))?;
            return Ok(());
        }
    }

    if state.get("owner_only").and_then(Value::as_bool) == Some(true) {
        let clicker = user_id_of(payload).unwrap_or_default();
        let owner = state
            .get("owner")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if clicker != owner {
            state_reply(
                core,
                &system.name,
                "Only the person who started this can use it.",
            )
            .await?;
            return Ok(());
        }
    }
    if !claim_click(&system.db, token).await? {
        state_reply(core, &system.name, "This form has reached its limit.").await?;
        return Ok(());
    }

    let result: Result<Outcome> = async {
        let stored = state.get("params").cloned().unwrap_or(json!({}));
        let params = bind_declared_params(&system.name, &route.policy.params, &stored)?;
        core.apply_defer(&system.name, route.policy.defer).await?;
        let context = json!({
            "kind": "modal",
            "user_id": payload.pointer("/member/user/id")
                .or_else(|| payload.pointer("/user/id")),
            "guild_id": payload.get("guild_id"),
            "channel_id": payload.get("channel_id"),
            "params": params,
            "resolved": resolved_of(payload),
            "fields": modal_fields(data),
        });
        let api = route.api.as_deref().ok_or_else(|| {
            Error::internal(format!("modal route '{id}' has no API endpoint"))
        })?;
        invoke_api(system, Lane::Interaction, api, &context, payload).await
    }
    .await;

    match result {
        Ok(outcome) => {
            let consume_click = outcome.verdict == Verdict::Commit;
            let response = respond_api(system, core, None, outcome, payload).await;
            if !consume_click || response.is_err() {
                release_click(&system.db, token).await;
            }
            response
        }
        Err(error) => {
            release_click(&system.db, token).await;
            Err(error)
        }
    }
}

async fn route_autocomplete(
    system: &System,
    core: &Core,
    payload: &Value,
    data: &Value,
) -> Result<()> {
    let (path, resolved_options) = resolve_command_path(data);
    let (options, focused_name) = convert_options_json(&resolved_options);
    let Some(focused_name) = focused_name else {
        core.autocomplete(Vec::new())
            .await
            .map_err(|error| Error::outbound(system.name.clone(), "autocomplete callback", error))?;
        return Ok(());
    };
    let option_path = format!("{path}/{focused_name}");
    let choices = if let Some(api) = system.state.api_routes.autocomplete.get(&option_path) {
        let input = autocomplete_input(&resolved_options, &focused_name);
        let context = json!({
            "kind": "autocomplete",
            "input": input,
            "user_id": payload.pointer("/member/user/id")
                .or_else(|| payload.pointer("/user/id")),
            "guild_id": payload.get("guild_id"),
            "channel_id": payload.get("channel_id"),
            "options": Value::Object(options),
            "resolved": resolved_of(payload),
        });
        match invoke_api(system, Lane::Autocomplete, api, &context, payload).await {
            Ok(outcome) => autocomplete_choices(outcome),
            Err(error) => {
                tracing::warn!(system = %system.name, error = %error, "autocomplete API failed; returning no choices");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    core.autocomplete(choices)
        .await
        .map_err(|error| Error::outbound(system.name.clone(), "autocomplete callback", error))?;
    Ok(())
}

async fn invoke_api(
    system: &System,
    lane: Lane,
    path: &str,
    context: &Value,
    interaction: &Value,
) -> Result<Outcome> {
    let request = json!({
        "ctx": context,
        "interaction": interaction,
    });
    crate::invoke::run(&system.services, lane, path, request).await
}

fn autocomplete_choices(outcome: Outcome) -> Vec<Value> {
    let value = match outcome.response {
        Response::Data(value) | Response::Reply(value) => value,
        _ => return Vec::new(),
    };
    let rows = value
        .get("choices")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| value.as_array().cloned())
        .unwrap_or_default();
    rows.into_iter()
        .filter(|row| {
            row.get("name").and_then(Value::as_str).is_some()
                && row
                    .get("value")
                    .is_some_and(|value| value.is_string() || value.is_number())
        })
        .take(25)
        .collect()
}

fn convert_options_json(options: &[Value]) -> (Map<String, Value>, Option<String>) {
    let mut map = Map::new();
    let mut focused = None;
    for opt in options {
        let name = opt["name"].as_str().unwrap_or_default();
        if opt["focused"].as_bool().unwrap_or(false) {
            focused = Some(name.to_string());
        }
        if let Some(v) = opt.get("value") {
            map.insert(name.to_string(), v.clone());
        }
    }
    (map, focused)
}

/// A click is consumed only by a run that completed without error. The claim
/// is atomic (its WHERE enforces the limit); this is the compensating action,
/// so a transient failure cannot burn a `limit: 1` button forever.
async fn release_click(db: &Connection, token: &str) {
    let result = db
        .query(
            "UPDATE component_state SET clicks -= 1 \
             WHERE id = type::record('component_state', $tk) AND clicks > 0",
        )
        .bind(("tk", token.to_string()))
        .await
        .and_then(|r| r.check());
    if let Err(e) = result {
        tracing::error!(error = %e, "failed to release a component click -- its limit may be one short");
    }
}

fn modal_fields(data_json: &Value) -> Value {
    let mut map = Map::new();
    for row in data_json["components"].as_array().into_iter().flatten() {
        for comp in row["components"].as_array().into_iter().flatten() {
            if let (Some(id), Some(value)) = (comp["custom_id"].as_str(), comp.get("value")) {
                map.insert(id.to_string(), value.clone());
            }
        }
    }
    Value::Object(map)
}

fn match_custom_id<T: Clone>(map: &HashMap<String, T>, custom_id: &str) -> Option<T> {
    map.get(custom_id).cloned()
}

fn resolve_command_path(data_json: &Value) -> (String, Vec<Value>) {
    let name = data_json["name"].as_str().unwrap_or_default();
    let mut path = name.to_string();
    let mut options = data_json["options"].as_array().cloned().unwrap_or_default();
    while let Some(first) = options.first() {
        match first["type"].as_i64().unwrap_or(0) {
            1 | 2 => {
                let sub = first["name"].as_str().unwrap_or_default();
                path = format!("{path}/{sub}");
                options = first["options"].as_array().cloned().unwrap_or_default();
            }
            _ => break,
        }
    }
    (path, options)
}

fn autocomplete_input(options: &[Value], focused_name: &str) -> String {
    options
        .iter()
        .find(|o| o["name"].as_str() == Some(focused_name))
        .and_then(|o| o.get("value"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        })
        .unwrap_or_default()
}

/// Builds the cooldown key based on mode.
pub fn cooldown_key(
    system: &str,
    route_id: &str,
    mode: CooldownMode,
    interaction: &Value,
) -> String {
    match mode {
        CooldownMode::User => {
            let user_id = interaction
                .pointer("/member/user/id")
                .or_else(|| interaction.pointer("/user/id"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            format!("{system}:{route_id}:u:{user_id}")
        }
        CooldownMode::Channel => {
            let channel_id = interaction["channel_id"].as_str().unwrap_or("unknown");
            format!("{system}:{route_id}:c:{channel_id}")
        }
        CooldownMode::Guild => {
            format!("{system}:{route_id}:g")
        }
    }
}

pub async fn check_cooldown(
    cooldowns: &Mutex<HashMap<String, (Instant, Duration)>>,
    key: &str,
    duration: Duration,
) -> Option<Duration> {
    let mut map = cooldowns.lock().await;
    let now = Instant::now();
    // Opportunistic eviction: an entry whose window has fully elapsed
    // carries no information, and this map is the one thing in distime
    // that otherwise only ever grows.
    map.retain(|_, (at, window)| now.duration_since(*at) < *window);
    if let Some((last, _)) = map.get(key) {
        let elapsed = now.duration_since(*last);
        if elapsed < duration {
            return Some(duration - elapsed);
        }
    }
    map.insert(key.to_string(), (now, duration));
    None
}

/// How long expired-state cleanup is allowed to sleep between sweeps.
const CLEANUP_EVERY: Duration = Duration::from_secs(600);

/// The interaction's author: member in a guild, bare user in DM-shaped payloads.
pub fn user_id_of(payload: &Value) -> Option<String> {
    payload
        .pointer("/member/user/id")
        .or_else(|| payload.pointer("/user/id"))
        .and_then(Value::as_str)
        .map(String::from)
}

/// Discord puts the objects behind attachment/user/role/channel options in
/// `data.resolved`. Without it, an option's value is just an opaque id.
pub fn resolved_of(payload: &Value) -> Value {
    payload
        .pointer("/data/resolved")
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// The token store lookup: fresh state row, or None when the token is
/// unknown/expired. Router-level (not pipeline-level) because clicks on
/// dead buttons must never wake a handler.
async fn component_state(db: &Connection, token: &str) -> Result<Option<Value>> {
    let mut res = db
        .query("SELECT * FROM component_state WHERE id = type::record('component_state', $tk) AND expires_at > time::now() LIMIT 1")
        .bind(("tk", token.to_string()))
        .await
        .map_err(|e| Error::outbound(
            String::new(),
            "component state lookup",
            e.to_string(),
        ))?;
    let rows: Vec<Value> = res
        .take(0)
        .map_err(|e| Error::outbound(String::new(), "component state lookup", e.to_string()))?;
    Ok(rows.into_iter().next())
}

/// Claims one click against the state's limit. The WHERE carries the limit
/// check, so the claim itself is the enforcement -- no read-then-write gap.
async fn claim_click(db: &Connection, token: &str) -> Result<bool> {
    let mut res = db
        .query(
            "UPDATE component_state SET clicks += 1 \
             WHERE id = type::record('component_state', $tk) AND (limit IS NONE OR clicks < limit) \
             RETURN AFTER",
        )
        .bind(("tk", token.to_string()))
        .await
        .map_err(|e| Error::outbound(String::new(), "component state claim", e.to_string()))?;
    let rows: Vec<Value> = res
        .take(0)
        .map_err(|e| Error::outbound(String::new(), "component state claim", e.to_string()))?;
    Ok(!rows.is_empty())
}

async fn state_reply(core: &Core, system: &str, message: &str) -> Result<()> {
    core.reply(json!({ "content": message, "ephemeral": true }))
        .await
        .map_err(|e| Error::outbound(system, "component state reply", e))
}

/// Opportunistic expiry sweep: keeps component_state from growing forever.
/// Spawned, never awaited -- the click path must not pay for janitorial work.
fn maybe_sweep_expired(system: &System) {
    let Ok(mut last) = system.last_component_cleanup.try_lock() else {
        return;
    };
    if last.elapsed() < CLEANUP_EVERY {
        return;
    }
    *last = Instant::now();
    drop(last);
    let db = system.db.clone();
    tokio::task::spawn(async move {
        let _ = db
            .query("DELETE FROM component_state WHERE expires_at <= time::now() LIMIT 500")
            .await;
    });
}

/// Registers the pipeline's one-shot instances. On failure the user is told
/// and the interaction stops: a half-scheduled action is a failed action.
async fn commit_schedules(
    system: &System,
    core: &Core,
    schedules: Vec<manifest::types::ScheduleRequest>,
) -> Result<bool> {
    if schedules.is_empty() {
        return Ok(true);
    }
    if let Err(e) = crate::register_instances(
        &system.registry,
        &system.services.scheduler,
        &system.services.database,
        schedules,
    )
    .await
    {
        core.reply(json!({
            "content": format!("Could not schedule that: {e}"),
            "ephemeral": true,
        }))
        .await
        .map_err(|e| Error::outbound(system.name.clone(), "schedule failure reply", e))?;
        return Ok(false);
    }
    Ok(true)
}
