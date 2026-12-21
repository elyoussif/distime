use database::Connection;
use diagnostics::{Error, Result};
use discord::interaction::Core;
use kernel::outcome::run_pipeline_traced;
use manifest::{params::bind_declared_params, types::CooldownMode};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

use tokio::{
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::{outbound::respond_pipeline, system::System};

#[tracing::instrument(skip_all, fields(system = %system.name))]
pub async fn route(system: &System, payload: &Value) -> Result<()> {
    let interaction_type = payload["type"].as_i64().unwrap_or(0);
    let data_json = &payload["data"];
    let core = Core::new(system.services.client.clone(), payload)
        .map_err(|e| Error::outbound(system.name.clone(), "interaction construction", e))?;

    match interaction_type {
        // ── APPLICATION_COMMAND ─────────────────────────────────────
        2 => {
            let (path, resolved_options) = resolve_command_path(data_json);
            let route = system.state.routes.commands.get(&path).ok_or_else(|| {
                Error::outbound(
                    system.name.clone(),
                    "command routing",
                    format!("no handler registered for command '{path}'"),
                )
            })?;

            // ── Cooldown gate ───────────────────────────────────────
            if let Some(cd) = route.cooldown {
                let key = cooldown_key(&system.name, &path, cd.mode, payload);
                if let Some(remaining) =
                    check_cooldown(&system.cooldowns, &key, cd.duration()).await
                {
                    let secs = remaining.as_secs();
                    core.reply(json!({
                        "content": format!("Slow down — try again in {secs}s."),
                        "ephemeral": true,
                    }))
                    .await
                    .map_err(|e| Error::outbound(system.name.clone(), "cooldown reply", e))?;
                    return Ok(());
                }
            }

            let (options_map, _) = convert_options_json(&resolved_options);
            core.apply_defer(&system.name, route.defer).await?;
            let base_ctx = json!({
                "kind": "command",
                "user_id": payload.pointer("/member/user/id")
                    .or_else(|| payload.pointer("/user/id")),
                "guild_id": payload.get("guild_id"),
                "channel_id": payload.get("channel_id"),
                "options": Value::Object(options_map.clone()),
                "resolved": resolved_of(payload),
            });
            let mut outcome = run_pipeline_traced(
                &system.name,
                "command",
                &route.steps,
                &base_ctx,
                payload,
                &options_map,
                &system.db,
                &system.registry,
                None,
            )
            .await?;
            let schedules = std::mem::take(&mut outcome.schedules);
            if !commit_schedules(system, &core, schedules).await? {
                return Ok(());
            }
            respond_pipeline(system, &core, route.render.as_deref(), outcome, payload).await?;
        }

        // ── MESSAGE_COMPONENT ───────────────────────────────────────
        3 => {
            let custom_id = data_json["custom_id"].as_str().unwrap_or_default();
            let Some((id, token)) = custom_id.split_once(':') else {
                // A bare id predates the token store -- its state was never
                // server-side, so there is nothing to trust.
                state_reply(
                    &core,
                    &system.name,
                    "This button is from an older version — re-run the command.",
                )
                .await?;
                return Ok(());
            };
            if let Some(route) = match_custom_id(&system.state.routes.components, id) {
                maybe_sweep_expired(system);
                // Cooldown gate for components (unchanged)
                let Some(state) = component_state(&system.db, token).await? else {
                    state_reply(
                        &core,
                        &system.name,
                        "This button has expired — re-run the command.",
                    )
                    .await?;
                    return Ok(());
                };

                if let Some(cd) = route.cooldown {
                    let key = cooldown_key(&system.name, id, cd.mode, payload);
                    if let Some(remaining) =
                        check_cooldown(&system.cooldowns, &key, cd.duration()).await
                    {
                        let secs = remaining.as_secs();
                        core.reply(json!({
                            "content": format!("Slow down — try again in {secs}s."),
                            "ephemeral": true,
                        }))
                        .await
                        .map_err(|e| Error::outbound(system.name.clone(), "cooldown reply", e))?;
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
                            &core,
                            &system.name,
                            "Only the person who started this can use it.",
                        )
                        .await?;
                        return Ok(());
                    }
                }
                if !claim_click(&system.db, token).await? {
                    state_reply(&core, &system.name, "This button has reached its limit.").await?;
                    return Ok(());
                }
                // Everything past the claim runs in one block so ANY failure
                // gives the click back.
                let ran: Result<bool> = async {
                    let stored = state.get("params").cloned().unwrap_or(json!({}));
                    let params = bind_declared_params(&system.name, &route.params, &stored)?;
                    core.apply_defer(&system.name, route.defer).await?;
                    let base_ctx = json!({
                        "kind": "component",
                        "user_id": payload.pointer("/member/user/id")
                            .or_else(|| payload.pointer("/user/id")),
                        "guild_id": payload.get("guild_id"),
                        "channel_id": payload.get("channel_id"),
                        "params": params,
                        "resolved": resolved_of(payload),
                        "values": data_json.get("values").cloned().unwrap_or_else(|| json!([])),
                    });
                    let mut outcome = run_pipeline_traced(
                        &system.name,
                        "component",
                        &route.steps,
                        &base_ctx,
                        payload,
                        &Map::new(),
                        &system.db,
                        &system.registry,
                        None,
                    )
                    .await?;
                    if outcome.error.is_some() {
                        respond_pipeline(system, &core, None, outcome, payload).await?;
                        return Ok(false);
                    }
                    let schedules = std::mem::take(&mut outcome.schedules);
                    if !commit_schedules(system, &core, schedules).await? {
                        return Ok(false);
                    }
                    respond_pipeline(system, &core, None, outcome, payload).await?;
                    Ok(true)
                }
                .await;

                if !matches!(ran, Ok(true)) {
                    release_click(&system.db, token).await;
                }
                let _ = ran?;
            } else {
                state_reply(
                    &core,
                    &system.name,
                    "This button is from an older version — re-run the command.",
                )
                .await?;
            }
        }

        // ── APPLICATION_COMMAND_AUTOCOMPLETE ────────────────────────
        4 => {
            // No cooldown on autocomplete — it fires on every keystroke
            let (path, resolved_options) = resolve_command_path(data_json);
            let (_, focused_name) = convert_options_json(&resolved_options);
            if let Some(focused_name) = focused_name {
                let option_path = format!("{path}/{focused_name}");
                if let Some(ac) = system.state.routes.autocomplete.get(&option_path) {
                    let input = autocomplete_input(&resolved_options, &focused_name);
                    let choices = match tokio::time::timeout(
                        Duration::from_millis(2500),
                        crate::autocomplete::run_autocomplete(
                            &system.name,
                            &system.db,
                            &ac.handler,
                            payload,
                            &input,
                        ),
                    )
                    .await
                    {
                        Ok(result) => result?,
                        Err(_elapsed) => {
                            tracing::warn!(
                                system = %system.name,
                                handler = %ac.handler,
                                "autocomplete missed Discord's 3s deadline -- sending no choices"
                            );
                            Vec::new()
                        }
                    };
                    let payload: Vec<Value> = choices
                        .into_iter()
                        .map(|c| json!({ "name": c.name, "value": c.value }))
                        .collect();
                    core.autocomplete(payload).await.map_err(|e| {
                        Error::outbound(system.name.clone(), "autocomplete callback", e)
                    })?;
                }
            }
        }

        // ── MODAL_SUBMIT ────────────────────────────────────────────
        5 => {
            let custom_id = data_json["custom_id"].as_str().unwrap_or_default();
            let Some((id, token)) = custom_id.split_once(':') else {
                // A bare id predates the token store -- its state was never
                // server-side, so there is nothing to trust.
                state_reply(
                    &core,
                    &system.name,
                    "This form is from an older version — re-run the command.",
                )
                .await?;
                return Ok(());
            };
            if let Some(route) = match_custom_id(&system.state.routes.modals, id) {
                maybe_sweep_expired(system);

                let Some(state) = component_state(&system.db, token).await? else {
                    state_reply(
                        &core,
                        &system.name,
                        "This button form expired — re-run the command.",
                    )
                    .await?;
                    return Ok(());
                };

                if let Some(cd) = route.cooldown {
                    let key = cooldown_key(&system.name, id, cd.mode, payload);
                    if let Some(remaining) =
                        check_cooldown(&system.cooldowns, &key, cd.duration()).await
                    {
                        let secs = remaining.as_secs();
                        core.reply(json!({
                            "content": format!("Slow down — try again in {secs}s."),
                            "ephemeral": true,
                        }))
                        .await
                        .map_err(|e| Error::outbound(system.name.clone(), "cooldown reply", e))?;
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
                            &core,
                            &system.name,
                            "Only the person who started this can use it.",
                        )
                        .await?;
                        return Ok(());
                    }
                }

                if !claim_click(&system.db, token).await? {
                    state_reply(&core, &system.name, "This form has reached its limit.").await?;
                    return Ok(());
                }

                // Everything past the claim runs in one block so ANY failure
                // gives the click back.
                let ran: Result<bool> = async {
                    let stored = state.get("params").cloned().unwrap_or(json!({}));
                    let params = bind_declared_params(&system.name, &route.params, &stored)?;
                    core.apply_defer(&system.name, route.defer).await?;
                    let base_ctx = json!({
                        "kind": "modal",
                        "user_id": payload.pointer("/member/user/id")
                            .or_else(|| payload.pointer("/user/id")),
                        "guild_id": payload.get("guild_id"),
                        "channel_id": payload.get("channel_id"),
                        "params": params,
                        "resolved": resolved_of(payload),
                        "fields": modal_fields(data_json)
                    });
                    let mut outcome = run_pipeline_traced(
                        &system.name,
                        "modal",
                        &route.steps,
                        &base_ctx,
                        payload,
                        &Map::new(),
                        &system.db,
                        &system.registry,
                        None,
                    )
                    .await?;
                    if outcome.error.is_some() {
                        respond_pipeline(system, &core, None, outcome, payload).await?;
                        return Ok(false);
                    }
                    let schedules = std::mem::take(&mut outcome.schedules);
                    if !commit_schedules(system, &core, schedules).await? {
                        return Ok(false);
                    }
                    respond_pipeline(system, &core, None, outcome, payload).await?;
                    Ok(true)
                }
                .await;

                if !matches!(ran, Ok(true)) {
                    release_click(&system.db, token).await;
                }
                let _ = ran?;
            } else {
                state_reply(
                    &core,
                    &system.name,
                    "This form is from an older version — re-run the command.",
                )
                .await?;
            }
        }

        _ => {}
    }
    Ok(())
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
