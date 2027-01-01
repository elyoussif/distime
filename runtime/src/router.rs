use database::Connection;
use diagnostics::{Error, Result};
use discord::interaction::Core;
use kernel::{
    outcome::{Outcome, Response},
    registry::Lane,
};
use manifest::types::CooldownMode;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

use tokio::{
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::{
    outbound::respond_api,
    system::{System, interaction_handler_deadline},
};

const INTERACTION_RECEIPT_TTL_DAYS: u64 = 7;

#[tracing::instrument(skip_all, fields(system = %system.name))]
pub async fn route(system: &System, payload: &Value) -> Result<()> {
    let interaction_type = payload["type"].as_i64().unwrap_or(0);
    let data = &payload["data"];
    let core = Core::new(system.services.client.clone(), payload)
        .map_err(|error| Error::outbound(system.name.clone(), "interaction construction", error))?;

    match interaction_type {
        2 => route_command(system, &core, payload, data).await,
        3 => route_component(system, &core, payload).await,
        4 => route_autocomplete(system, &core, payload, data).await,
        5 => route_modal(system, &core, payload).await,
        _ => Ok(()),
    }
}

async fn route_command(system: &System, core: &Core, payload: &Value, data: &Value) -> Result<()> {
    let (path, resolved_options) = resolve_command_path(data);
    let route = system.state.api_routes.commands.get(&path).ok_or_else(|| {
        Error::outbound(
            system.name.clone(),
            "command routing",
            format!("no API route registered for command '{path}'"),
        )
    })?;

    // Acknowledge before cooldown lookups, database work, or API evaluation.
    core.apply_defer(&system.name, route.middleware.defer)
        .await?;
    let deadline = route
        .middleware
        .defer
        .is_none()
        .then(|| interaction_handler_deadline(payload));

    if let Some(cooldown) = route.middleware.cooldown {
        let key = cooldown_key(&system.name, &path, cooldown.mode, payload)
            .ok_or_else(|| missing_cooldown_identity(system, &path, cooldown.mode))?;
        let remaining = check_cooldown(&system.cooldowns, &key, cooldown.duration()).await;
        if deadline.is_none() {
            maybe_sweep_expired(system);
        }
        if let Some(remaining) = remaining {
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
    let option_values = Value::Object(options);
    let context = json!({
        "kind": "command",
        "user_id": payload.pointer("/member/user/id")
            .or_else(|| payload.pointer("/user/id")),
        "guild_id": payload.get("guild_id"),
        "channel_id": payload.get("channel_id"),
        "resolved": resolved_of(payload),
    });

    let outcome = match route.api.as_deref() {
        Some(template) => {
            let parsed = database::apis::parse_api_path(template).map_err(|error| {
                Error::internal(format!(
                    "resolved command API path '{template}' is invalid: {error}"
                ))
            })?;
            let concrete = if parsed.params.is_empty() {
                template.to_owned()
            } else {
                database::apis::materialize_api_path(template, &option_values).map_err(|error| {
                    Error::outbound(
                        system.name.clone(),
                        "command route parameters",
                        format!("command '{path}' could not materialize its API route: {error}"),
                    )
                })?
            };
            invoke_api(
                system,
                Lane::Interaction,
                &concrete,
                &context,
                payload,
                deadline,
            )
            .await?
        }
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

async fn route_component(system: &System, core: &Core, payload: &Value) -> Result<()> {
    route_stateful_interaction(system, core, payload, StatefulInteractionKind::Component).await
}

async fn route_modal(system: &System, core: &Core, payload: &Value) -> Result<()> {
    route_stateful_interaction(system, core, payload, StatefulInteractionKind::Modal).await
}

#[derive(Clone, Copy)]
enum StatefulInteractionKind {
    Component,
    Modal,
}

impl StatefulInteractionKind {
    fn stale_message(self) -> &'static str {
        match self {
            Self::Component => "This button is from an older version — re-run the command.",
            Self::Modal => "This form is from an older version — re-run the command.",
        }
    }

    fn expired_message(self) -> &'static str {
        match self {
            Self::Component => "This button has expired — re-run the command.",
            Self::Modal => "This form has expired — re-run the command.",
        }
    }

    fn limited_message(self) -> &'static str {
        match self {
            Self::Component => "This button has reached its limit.",
            Self::Modal => "This form has reached its limit.",
        }
    }

    fn input_field(self) -> &'static str {
        match self {
            Self::Component => "values",
            Self::Modal => "fields",
        }
    }

    fn input_value(self, data: &Value) -> Value {
        match self {
            Self::Component => data.get("values").cloned().unwrap_or_else(|| json!([])),
            Self::Modal => modal_fields(data),
        }
    }

    fn context_kind(self) -> &'static str {
        match self {
            Self::Component => "component",
            Self::Modal => "modal",
        }
    }

    fn route<'a>(
        self,
        system: &'a System,
        id: &str,
    ) -> Option<&'a manifest::resolve::CommandRoute> {
        match self {
            Self::Component => system.state.api_routes.components.get(id),
            Self::Modal => system.state.api_routes.modals.get(id),
        }
    }

    fn route_label(self) -> &'static str {
        match self {
            Self::Component => "component",
            Self::Modal => "modal",
        }
    }
}

/// Shared stateful-interaction lifecycle. Components and modal submissions
/// differ in Discord input shape and user-facing wording, but share the same
/// acknowledgement, state, cooldown, claim, transaction, and delivery rules.
async fn route_stateful_interaction(
    system: &System,
    core: &Core,
    payload: &Value,
    kind: StatefulInteractionKind,
) -> Result<()> {
    let data = &payload["data"];
    let custom_id = data["custom_id"].as_str().unwrap_or_default();
    let Some((id, token)) = custom_id.split_once(':') else {
        state_reply(core, &system.name, kind.stale_message()).await?;
        return Ok(());
    };
    let Some(route) = kind.route(system, id) else {
        state_reply(core, &system.name, kind.stale_message()).await?;
        return Ok(());
    };

    // Acknowledge first. Routes without an explicit defer reserve 500ms of
    // Discord's three-second window for their initial response callback.
    core.apply_defer(&system.name, route.middleware.defer)
        .await?;
    let deadline = route
        .middleware
        .defer
        .is_none()
        .then(|| interaction_handler_deadline(payload));
    if deadline.is_none() {
        maybe_sweep_expired(system);
    }
    let state_result = if let Some(deadline) = deadline {
        match tokio::time::timeout_at(deadline, component_state(&system.db, &system.name, token))
            .await
        {
            Ok(result) => result?,
            Err(_) => {
                state_reply(
                    core,
                    &system.name,
                    "This interaction took too long. Please run the command again.",
                )
                .await?;
                return Ok(());
            }
        }
    } else {
        component_state(&system.db, &system.name, token).await?
    };
    let Some(state) = state_result else {
        state_reply(core, &system.name, kind.expired_message()).await?;
        return Ok(());
    };

    if let Some(cooldown) = route.middleware.cooldown {
        let key = cooldown_key(&system.name, id, cooldown.mode, payload)
            .ok_or_else(|| missing_cooldown_identity(system, id, cooldown.mode))?;
        let remaining = check_cooldown(&system.cooldowns, &key, cooldown.duration()).await;
        if let Some(remaining) = remaining {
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

    let stored = state
        .get("route_values")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let template = route.api.as_deref().ok_or_else(|| {
        Error::internal(format!(
            "{} route '{id}' has no API endpoint",
            kind.route_label()
        ))
    })?;
    let api = database::apis::materialize_api_path(template, &stored).map_err(|error| {
        Error::project(
            format!("stored route values for '{id}' are invalid: {error}"),
            "the component state may be stale; re-render the view to create fresh state",
        )
    })?;
    let mut context = json!({
        "kind": kind.context_kind(),
        "user_id": payload.pointer("/member/user/id")
            .or_else(|| payload.pointer("/user/id")),
        "guild_id": payload.get("guild_id"),
        "channel_id": payload.get("channel_id"),
        "resolved": resolved_of(payload),
    });
    context[kind.input_field()] = kind.input_value(data);

    let interaction_id = payload.get("id").and_then(Value::as_str).ok_or_else(|| {
        Error::outbound(
            system.name.clone(),
            "interaction receipt",
            "Discord interaction payload is missing its ID",
        )
    })?;

    // The receipt is a durable replay fence and intentionally commits before
    // handler execution. The click/use counter is a separate claim inside the
    // handler transaction, so rollback restores the use but never the receipt.
    match claim_interaction_receipt(
        &system.db,
        &system.name,
        token,
        interaction_id,
        kind.context_kind(),
        deadline,
    )
    .await?
    {
        Some(true) => {}
        Some(false) => {
            state_reply(core, &system.name, kind.limited_message()).await?;
            return Ok(());
        }
        None => {
            state_reply(
                core,
                &system.name,
                "This interaction took too long. Please run the command again.",
            )
            .await?;
            return Ok(());
        }
    }

    match invoke_api_with_click_claim(
        system,
        &api,
        &context,
        payload,
        &system.name,
        token,
        deadline,
    )
    .await?
    {
        Some(outcome) => respond_api(system, core, None, outcome, payload).await,
        None => {
            state_reply(core, &system.name, kind.limited_message()).await?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod stateful_interaction_kind_tests {
    use super::StatefulInteractionKind;
    use serde_json::json;

    #[test]
    fn component_interactions_keep_discord_selected_values() {
        let data = json!({ "values": ["choice-a", "choice-b"] });
        assert_eq!(StatefulInteractionKind::Component.input_field(), "values");
        assert_eq!(
            StatefulInteractionKind::Component.input_value(&data),
            json!(["choice-a", "choice-b"])
        );
    }

    #[test]
    fn modal_interactions_flatten_submitted_fields() {
        let data = json!({
            "components": [{
                "components": [
                    { "custom_id": "name", "value": "Ada" },
                    { "custom_id": "email", "value": "ada@example.test" }
                ]
            }]
        });
        assert_eq!(StatefulInteractionKind::Modal.input_field(), "fields");
        assert_eq!(
            StatefulInteractionKind::Modal.input_value(&data),
            json!({ "name": "Ada", "email": "ada@example.test" })
        );
    }

    #[test]
    fn stateful_interaction_kinds_keep_distinct_context_names() {
        assert_eq!(
            StatefulInteractionKind::Component.context_kind(),
            "component"
        );
        assert_eq!(StatefulInteractionKind::Modal.context_kind(), "modal");
    }
}

async fn route_autocomplete(
    system: &System,
    core: &Core,
    payload: &Value,
    data: &Value,
) -> Result<()> {
    let (path, resolved_options) = resolve_command_path(data);
    let (_, focused_name) = convert_options_json(&resolved_options);
    let choices = if let Some(focused_name) = focused_name {
        let option_path = format!("{path}/{focused_name}");
        if let Some(api) = system.state.api_routes.autocomplete.get(&option_path) {
            match crate::autocomplete::run_autocomplete(
                &system.services,
                &system.name,
                api,
                payload,
                &autocomplete_input(&resolved_options, &focused_name),
            )
            .await
            {
                Ok(choices) => choices
                    .into_iter()
                    .map(|choice| json!({ "name": choice.name, "value": choice.value }))
                    .collect(),
                Err(error) => {
                    tracing::warn!(
                        system = %system.name,
                        error = %error,
                        "autocomplete API failed; returning no choices"
                    );
                    Vec::new()
                }
            }
        } else {
            Vec::new()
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
    deadline: Option<Instant>,
) -> Result<Outcome> {
    let context = crate::context::interaction(context.clone(), &system.name, path, interaction);
    let body = json!({ "interaction": interaction });
    match deadline {
        Some(deadline) => {
            crate::invoke::run_until(&system.services, lane, path, body, context, deadline).await
        }
        None => crate::invoke::run(&system.services, lane, path, body, context).await,
    }
}

async fn invoke_api_with_click_claim(
    system: &System,
    path: &str,
    context: &Value,
    interaction: &Value,
    claim_system: &str,
    token: &str,
    deadline: Option<Instant>,
) -> Result<Option<Outcome>> {
    let context = crate::context::interaction(context.clone(), &system.name, path, interaction);
    crate::invoke::run_click(
        &system.services,
        path,
        json!({ "interaction": interaction }),
        context,
        claim_system,
        token,
        deadline,
    )
    .await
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

#[cfg(test)]
async fn release_click(db: &Connection, system: &str, token: &str) -> Result<()> {
    let mut response = db
        .query(
            "UPDATE component_state SET clicks -= 1
             WHERE id = type::record('component_state', $tk) AND system = $system AND clicks > 0
             RETURN AFTER",
        )
        .bind(("tk", token.to_string()))
        .bind(("system", system.to_string()))
        .await
        .map_err(|error| {
            Error::internal(format!("failed to release component click claim: {error}"))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!("failed to release component click claim: {error}"))
        })?;
    let rows: Vec<Value> = response.take(0).map_err(|error| {
        Error::internal(format!("could not verify component click release: {error}"))
    })?;
    if rows.is_empty() {
        return Err(Error::internal(format!(
            "could not release component click claim for state '{token}' in system '{system}': no claim was updated"
        )));
    }
    Ok(())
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

pub(crate) fn resolve_command_path(data_json: &Value) -> (String, Vec<Value>) {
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

/// Builds an unambiguous cooldown key from the route and its configured identity.
pub fn cooldown_key(
    system: &str,
    route_id: &str,
    mode: CooldownMode,
    interaction: &Value,
) -> Option<String> {
    let (scope, identity) = match mode {
        CooldownMode::User => (
            "user",
            non_empty_id(
                interaction
                    .pointer("/member/user/id")
                    .or_else(|| interaction.pointer("/user/id")),
            )?,
        ),
        CooldownMode::Channel => ("channel", non_empty_id(interaction.get("channel_id"))?),
        CooldownMode::Guild => {
            if let Some(guild_id) = non_empty_id(interaction.get("guild_id")) {
                ("guild", guild_id)
            } else {
                // Guild-scoped DMs fall back to their channel, never a shared
                // placeholder that could make unrelated DMs block one another.
                (
                    "guild_dm_channel",
                    non_empty_id(interaction.get("channel_id"))?,
                )
            }
        }
    };

    // Serialize the tuple rather than joining identifiers with delimiters:
    // system names and route IDs must remain independent key dimensions.
    Some(
        serde_json::to_string(&(system, route_id, scope, identity))
            .expect("a tuple of string slices always serializes"),
    )
}

fn non_empty_id(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn missing_cooldown_identity(system: &System, route_id: &str, mode: CooldownMode) -> Error {
    let required = match mode {
        CooldownMode::User => "member.user.id or user.id",
        CooldownMode::Channel => "channel_id",
        CooldownMode::Guild => "guild_id or the DM fallback channel_id",
    };
    Error::outbound(
        system.name.clone(),
        "cooldown admission",
        format!(
            "cannot enforce {mode:?}-scoped cooldown for route '{route_id}': interaction is missing {required}"
        ),
    )
}

pub async fn check_cooldown(
    cooldowns: &Mutex<HashMap<String, (Instant, Duration)>>,
    key: &str,
    duration: Duration,
) -> Option<Duration> {
    let mut map = cooldowns.lock().await;
    admit_cooldown(&mut map, key, duration, Instant::now())
}

/// Admit one attempt under the map lock. An active admission keeps the window
/// that was in effect when it started, even if a route is hot-reloaded.
fn admit_cooldown(
    cooldowns: &mut HashMap<String, (Instant, Duration)>,
    key: &str,
    duration: Duration,
    now: Instant,
) -> Option<Duration> {
    if let Some((started_at, admitted_duration)) = cooldowns.get(key) {
        let elapsed = now.duration_since(*started_at);
        if elapsed < *admitted_duration {
            return Some(*admitted_duration - elapsed);
        }
    }

    cooldowns.insert(key.to_owned(), (now, duration));
    None
}

fn prune_expired_cooldowns(cooldowns: &mut HashMap<String, (Instant, Duration)>, now: Instant) {
    cooldowns.retain(|_, (started_at, duration)| now.duration_since(*started_at) < *duration);
}

/// How long runtime expiry cleanup is allowed to sleep between sweeps.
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
async fn component_state(db: &Connection, system: &str, token: &str) -> Result<Option<Value>> {
    let mut res = db
        .query("SELECT * FROM component_state WHERE id = type::record('component_state', $tk) AND system = $system AND expires_at > time::now() LIMIT 1")
        .bind(("tk", token.to_string()))
        .bind(("system", system.to_string()))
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

/// Returns whether a Discord interaction ID already has a durable receipt.
/// Persist the Discord interaction ID before handler execution. This survives
/// a handler rollback, so redelivery of the same Discord interaction cannot
/// replay the application route. The component use counter is claimed later,
/// in the handler transaction, by invoke::run_click.
async fn claim_interaction_receipt(
    db: &Connection,
    system: &str,
    token: &str,
    interaction_id: &str,
    kind: &str,
    deadline: Option<Instant>,
) -> Result<Option<bool>> {
    let begin = db.clone().begin();
    let mut tx = match deadline {
        Some(deadline) => match tokio::time::timeout_at(deadline, begin).await {
            Ok(result) => result.map_err(|error| {
                Error::internal(format!("could not begin interaction receipt: {error}"))
            })?,
            Err(_) => return Ok(None),
        },
        None => begin.await.map_err(|error| {
            Error::internal(format!("could not begin interaction receipt: {error}"))
        })?,
    };

    let create = async {
        tx.query(format!(
            "CREATE type::record('distime_interaction_receipts', $interaction_id)
             SET system = $system, state_token = $state_token, kind = $kind,
                 created_at = time::now(), expires_at = time::now() + {INTERACTION_RECEIPT_TTL_DAYS}d
             RETURN AFTER"
        ))
        .bind(("interaction_id", interaction_id.to_owned()))
        .bind(("system", system.to_owned()))
        .bind(("state_token", token.to_owned()))
        .bind(("kind", kind.to_owned()))
        .await
        .map_err(|error| error.to_string())?
        .check()
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let create_result = match deadline {
        Some(deadline) => match tokio::time::timeout_at(deadline, create).await {
            Ok(result) => result,
            Err(_) => {
                tx.cancel().await.map_err(|error| {
                    Error::internal(format!(
                        "receipt creation timed out and its transaction could not be cancelled: {error}"
                    ))
                })?;
                return Ok(None);
            }
        },
        None => create.await,
    };

    if let Err(error) = create_result {
        tx.cancel().await.map_err(|cancel_error| {
            Error::internal(format!(
                "receipt creation failed: {error}; transaction cancellation also failed: {cancel_error}"
            ))
        })?;
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Ok(None);
        }
        if interaction_receipt_exists(db, interaction_id).await? {
            return Ok(Some(false));
        }
        return Err(Error::internal(format!(
            "could not create receipt for interaction '{interaction_id}': {error}"
        )));
    }

    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        tx.cancel().await.map_err(|error| {
            Error::internal(format!(
                "interaction receipt deadline expired and its transaction could not be cancelled: {error}"
            ))
        })?;
        return Ok(None);
    }

    match tx.commit().await {
        Ok(_) => Ok(Some(true)),
        Err(error) if database::is_transaction_conflict(&error) => {
            if interaction_receipt_exists(db, interaction_id).await? {
                Ok(Some(false))
            } else {
                Err(Error::internal(format!(
                    "interaction receipt transaction conflicted before receipt '{interaction_id}' was committed: {error}"
                )))
            }
        }
        Err(error) => match interaction_receipt_exists(db, interaction_id).await {
            Ok(true) => Ok(Some(true)),
            Ok(false) => Err(Error::commit_outcome_unknown(format!(
                "interaction receipt commit outcome is unknown for '{interaction_id}': {error}"
            ))),
            Err(verification_error) => Err(Error::commit_outcome_unknown(format!(
                "interaction receipt commit outcome is unknown for '{interaction_id}': {error}; receipt verification also failed: {verification_error}"
            ))),
        },
    }
}

async fn interaction_receipt_exists(db: &Connection, interaction_id: &str) -> Result<bool> {
    let mut response = db
        .query(
            "SELECT * FROM type::record('distime_interaction_receipts', $interaction_id) LIMIT 1",
        )
        .bind(("interaction_id", interaction_id.to_owned()))
        .await
        .map_err(|error| {
            Error::internal(format!(
                "could not verify interaction receipt '{interaction_id}': {error}"
            ))
        })?
        .check()
        .map_err(|error| {
            Error::internal(format!(
                "could not verify interaction receipt '{interaction_id}': {error}"
            ))
        })?;
    let rows: Vec<Value> = response.take(0).map_err(|error| {
        Error::internal(format!(
            "could not decode interaction receipt '{interaction_id}': {error}"
        ))
    })?;
    Ok(!rows.is_empty())
}

/// Atomically records one Discord delivery and spends one state use. A repeated
/// interaction ID cannot spend another use, even when the view allows many clicks.
#[cfg(test)]
async fn claim_click(
    db: &Connection,
    system: &str,
    token: &str,
    interaction_id: &str,
    kind: &str,
) -> Result<bool> {
    let mut tx =
        db.clone().begin().await.map_err(|error| {
            Error::internal(format!("could not begin interaction claim: {error}"))
        })?;

    let create = tx
        .query(format!(
            "CREATE type::record('distime_interaction_receipts', $interaction_id)
             SET system = $system, state_token = $state_token, kind = $kind,
                 created_at = time::now(), expires_at = time::now() + {INTERACTION_RECEIPT_TTL_DAYS}d
             RETURN AFTER"
        ))
        .bind(("interaction_id", interaction_id.to_owned()))
        .bind(("system", system.to_owned()))
        .bind(("state_token", token.to_owned()))
        .bind(("kind", kind.to_owned()))
        .await;
    let create = match create {
        Ok(response) => response.check(),
        Err(error) => Err(error),
    };
    if let Err(error) = create {
        let _ = tx.cancel().await;
        if interaction_receipt_exists(db, interaction_id).await? {
            return Ok(false);
        }
        return Err(Error::internal(format!(
            "could not create receipt for interaction '{interaction_id}': {error}"
        )));
    }

    let update = tx
        .query(
            "UPDATE component_state SET clicks += 1
             WHERE id = type::record('component_state', $tk) AND system = $system
               AND expires_at > time::now() AND (limit IS NONE OR clicks < limit)
             RETURN AFTER",
        )
        .bind(("tk", token.to_owned()))
        .bind(("system", system.to_owned()))
        .await;
    let mut response = match update {
        Ok(response) => match response.check() {
            Ok(response) => response,
            Err(error) => {
                let _ = tx.cancel().await;
                return Err(Error::internal(format!(
                    "component state claim failed for interaction '{interaction_id}': {error}"
                )));
            }
        },
        Err(error) => {
            let _ = tx.cancel().await;
            return Err(Error::internal(format!(
                "component state claim failed for interaction '{interaction_id}': {error}"
            )));
        }
    };
    let rows: Vec<Value> = match response.take(0) {
        Ok(rows) => rows,
        Err(error) => {
            let _ = tx.cancel().await;
            return Err(Error::internal(format!(
                "could not decode component state claim for interaction '{interaction_id}': {error}"
            )));
        }
    };
    if rows.is_empty() {
        tx.cancel().await.map_err(|error| {
            Error::internal(format!(
                "could not roll back unused interaction receipt '{interaction_id}': {error}"
            ))
        })?;
        return Ok(false);
    }

    match tx.commit().await {
        Ok(_) => Ok(true),
        Err(error) if database::is_transaction_conflict(&error) => {
            if interaction_receipt_exists(db, interaction_id).await? {
                Ok(false)
            } else {
                Err(Error::internal(format!(
                    "interaction claim transaction conflicted before receipt '{interaction_id}' was committed: {error}"
                )))
            }
        }
        Err(error) => match interaction_receipt_exists(db, interaction_id).await {
            Ok(true) => Ok(true),
            Ok(false) => Err(Error::commit_outcome_unknown(format!(
                "interaction claim commit outcome is unknown for '{interaction_id}': {error}"
            ))),
            Err(verification_error) => Err(Error::commit_outcome_unknown(format!(
                "interaction claim commit outcome is unknown for '{interaction_id}': {error}; receipt verification also failed: {verification_error}"
            ))),
        },
    }
}

async fn state_reply(core: &Core, system: &str, message: &str) -> Result<()> {
    core.reply(json!({ "content": message, "ephemeral": true }))
        .await
        .map_err(|e| Error::outbound(system, "component state reply", e))
}

/// Opportunistic expiry sweep for cooldown entries and component state.
/// Spawned, never awaited -- interaction handlers do not perform janitorial work.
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
    let cooldowns = system.cooldowns.clone();
    tokio::task::spawn(async move {
        {
            let mut cooldowns = cooldowns.lock().await;
            prune_expired_cooldowns(&mut cooldowns, Instant::now());
        }
        let _ = db
            .query("DELETE FROM component_state WHERE expires_at <= time::now() LIMIT 500")
            .await;
        let _ = db
            .query("DELETE FROM distime_interaction_receipts WHERE expires_at <= time::now() LIMIT 500")
            .await;
    });
}

#[cfg(test)]
mod cooldown_key_tests {
    use super::cooldown_key;
    use manifest::types::CooldownMode;
    use serde_json::json;

    #[test]
    fn guild_cooldowns_are_isolated_between_guilds() {
        let first = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "guild_id": "guild-a" }),
        )
        .expect("a guild ID should produce a cooldown key");
        let second = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "guild_id": "guild-b" }),
        )
        .expect("a guild ID should produce a cooldown key");

        assert_ne!(first, second);
    }

    #[test]
    fn interactions_in_the_same_guild_share_a_guild_cooldown() {
        let first = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "guild_id": "guild-a", "channel_id": "channel-a" }),
        )
        .expect("a guild ID should produce a cooldown key");
        let second = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "guild_id": "guild-a", "channel_id": "channel-b" }),
        )
        .expect("a guild ID should produce a cooldown key");

        assert_eq!(first, second);
    }

    #[test]
    fn dm_guild_cooldowns_fall_back_to_channel_scope() {
        let first = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "channel_id": "dm-a" }),
        )
        .expect("a DM channel ID should produce a fallback cooldown key");
        let second = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "channel_id": "dm-b" }),
        )
        .expect("a DM channel ID should produce a fallback cooldown key");

        assert_ne!(first, second);
    }

    #[test]
    fn cooldown_keys_keep_route_and_scope_dimensions_distinct() {
        let user = cooldown_key(
            "app",
            "cmd",
            CooldownMode::User,
            &json!({ "user": { "id": "same" } }),
        )
        .expect("a user ID should produce a cooldown key");
        let channel = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Channel,
            &json!({ "channel_id": "same" }),
        )
        .expect("a channel ID should produce a cooldown key");
        let other_route = cooldown_key(
            "app",
            "other",
            CooldownMode::User,
            &json!({ "user": { "id": "same" } }),
        )
        .expect("a user ID should produce a cooldown key");
        let other_system = cooldown_key(
            "other",
            "cmd",
            CooldownMode::User,
            &json!({ "user": { "id": "same" } }),
        )
        .expect("a user ID should produce a cooldown key");

        assert_ne!(user, channel);
        assert_ne!(user, other_route);
        assert_ne!(user, other_system);
    }

    #[test]
    fn user_cooldowns_accept_both_discord_user_payload_shapes() {
        let member = cooldown_key(
            "app",
            "cmd",
            CooldownMode::User,
            &json!({ "member": { "user": { "id": "user-1" } } }),
        )
        .expect("a guild member user ID should produce a cooldown key");
        let direct = cooldown_key(
            "app",
            "cmd",
            CooldownMode::User,
            &json!({ "user": { "id": "user-1" } }),
        )
        .expect("a direct user ID should produce a cooldown key");

        assert_eq!(member, direct);
    }

    #[test]
    fn blank_guild_id_uses_the_non_empty_dm_channel_fallback() {
        let blank_guild = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "guild_id": " ", "channel_id": "dm-1" }),
        )
        .expect("a non-empty DM channel ID should produce a fallback key");
        let no_guild = cooldown_key(
            "app",
            "cmd",
            CooldownMode::Guild,
            &json!({ "channel_id": "dm-1" }),
        )
        .expect("a non-empty DM channel ID should produce a fallback key");

        assert_eq!(blank_guild, no_guild);
    }

    #[test]
    fn missing_cooldown_identities_are_not_put_in_a_shared_unknown_bucket() {
        assert!(cooldown_key("app", "cmd", CooldownMode::User, &json!({})).is_none());
        assert!(cooldown_key("app", "cmd", CooldownMode::Channel, &json!({})).is_none());
        assert!(
            cooldown_key(
                "app",
                "cmd",
                CooldownMode::Channel,
                &json!({ "channel_id": " " })
            )
            .is_none()
        );
        assert!(cooldown_key("app", "cmd", CooldownMode::Guild, &json!({})).is_none());
        assert!(
            cooldown_key(
                "app",
                "cmd",
                CooldownMode::User,
                &json!({ "user": { "id": " " } })
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod cooldown_admission_tests {
    use super::{admit_cooldown, check_cooldown, prune_expired_cooldowns};
    use std::{collections::HashMap, sync::Arc, time::Duration};
    use tokio::sync::Mutex;
    use tokio::time::Instant;

    #[test]
    fn an_admitted_attempt_keeps_the_duration_that_was_active_when_it_started() {
        let now = Instant::now();
        let mut cooldowns = HashMap::new();

        assert_eq!(
            admit_cooldown(&mut cooldowns, "key", Duration::from_secs(10), now),
            None
        );
        assert_eq!(
            admit_cooldown(
                &mut cooldowns,
                "key",
                Duration::from_secs(2),
                now + Duration::from_secs(4)
            ),
            Some(Duration::from_secs(6))
        );
        assert_eq!(
            admit_cooldown(
                &mut cooldowns,
                "key",
                Duration::from_secs(20),
                now + Duration::from_secs(9)
            ),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            admit_cooldown(
                &mut cooldowns,
                "key",
                Duration::from_secs(20),
                now + Duration::from_secs(10)
            ),
            None,
            "the next admission starts a fresh window using the current route configuration"
        );
    }

    #[test]
    fn expiry_pruning_removes_only_elapsed_windows() {
        let now = Instant::now();
        let mut cooldowns = HashMap::new();
        admit_cooldown(&mut cooldowns, "expired", Duration::from_secs(5), now);
        admit_cooldown(&mut cooldowns, "active", Duration::from_secs(20), now);

        prune_expired_cooldowns(&mut cooldowns, now + Duration::from_secs(5));

        assert!(!cooldowns.contains_key("expired"));
        assert!(cooldowns.contains_key("active"));
    }

    #[test]
    fn expiry_pruning_releases_high_cardinality_cooldown_entries() {
        let now = Instant::now();
        let mut cooldowns = HashMap::new();

        for index in 0..10_000 {
            admit_cooldown(
                &mut cooldowns,
                &format!("key-{index}"),
                Duration::from_secs(5),
                now,
            );
        }
        assert_eq!(cooldowns.len(), 10_000);

        prune_expired_cooldowns(&mut cooldowns, now + Duration::from_secs(5));

        assert!(cooldowns.is_empty());
    }

    #[tokio::test]
    async fn concurrent_attempts_for_one_key_admit_exactly_once() {
        const ATTEMPTS: usize = 32;
        let cooldowns = Arc::new(Mutex::new(HashMap::new()));
        let barrier = Arc::new(tokio::sync::Barrier::new(ATTEMPTS));
        let mut tasks = Vec::with_capacity(ATTEMPTS);

        for _ in 0..ATTEMPTS {
            let cooldowns = cooldowns.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                check_cooldown(&cooldowns, "shared-key", Duration::from_secs(60))
                    .await
                    .is_none()
            }));
        }

        let mut admitted = 0;
        for task in tasks {
            if task
                .await
                .expect("cooldown admission task should complete successfully")
            {
                admitted += 1;
            }
        }

        assert_eq!(admitted, 1);
    }
}

#[cfg(test)]
mod click_claim_database_tests {
    use super::{StatefulInteractionKind, claim_click, release_click, route_stateful_interaction};
    use crate::{
        Services,
        render::{PendingState, commit_states},
        system::System,
    };
    use database::Connection;
    use discord::interaction::Core;
    use kernel::registry::{SystemHandle, SystemState, SystemsRegistry};
    use manifest::{
        resolve::{CommandRoute, RouteTable},
        types::RouteMiddleware,
    };
    use serde_json::{Value, json};
    use std::{collections::HashMap, sync::Arc};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::{Mutex, RwLock, mpsc},
        task::JoinHandle,
        time::Instant,
    };

    const TOKEN: &str = "claim-token";

    fn fresh_interaction_id() -> String {
        const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_millis() as u64;
        ((now.saturating_sub(DISCORD_EPOCH_MS)) << 22).to_string()
    }

    async fn database(limit: u64) -> Connection {
        let db = database::connect_memory()
            .await
            .expect("in-memory database should start");
        // These handlers use native api::invoke and plain SQL; installing the
        // full Distime stdlib here would repeat ten unrelated module bootstraps
        // for every test.
        db.query("DEFINE TABLE component_state SCHEMALESS; DEFINE TABLE click_effect SCHEMALESS; DEFINE TABLE distime_interaction_receipts SCHEMALESS;")
            .await
            .expect("test tables should be defined")
            .check()
            .expect("test table definitions should succeed");
        commit_states(
            &db,
            &[PendingState {
                system: "app".into(),
                token: TOKEN.into(),
                route_values: json!({}),
                limit: Some(limit),
                ttl_secs: Some(3600),
            }],
            None,
        )
        .await
        .expect("component state should be stored");
        db
    }

    async fn click_count(db: &Connection) -> u64 {
        let mut response = db
            .query("SELECT * FROM type::record('component_state', $state_token)")
            .bind(("state_token", TOKEN.to_owned()))
            .await
            .expect("component state should be readable")
            .check()
            .expect("component state query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("component state rows should decode");
        rows.first()
            .and_then(|row| row.get("clicks"))
            .and_then(Value::as_u64)
            .expect("component state should contain an unsigned click count")
    }

    async fn effect_count(db: &Connection) -> usize {
        let mut response = db
            .query("SELECT * FROM click_effect")
            .await
            .expect("click side effects should be queryable")
            .check()
            .expect("click side effect query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("click side effect rows should decode");
        rows.len()
    }

    async fn define_click_api(db: &Connection, body: &str) {
        let query = format!(
            "DEFINE API OVERWRITE \"/tst/clc\" FOR post PERMISSIONS NONE THEN {{\n{body}\n}};"
        );
        db.query(query)
            .await
            .expect("test click API should be defined")
            .check()
            .expect("test click API definition should succeed");
    }

    async fn callback_server(
        response_status: u16,
    ) -> (Arc<discord::http::DiscordClient>, JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock Discord server should bind");
        let address = listener
            .local_addr()
            .expect("mock Discord server should have an address");

        let task = tokio::spawn(async move {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let (mut stream, _) = listener
                    .accept()
                    .await
                    .expect("Discord callback should connect");
                let mut request = Vec::new();
                let (body_start, body_length) = loop {
                    let mut buffer = [0u8; 4096];
                    let read = stream
                        .read(&mut buffer)
                        .await
                        .expect("mock Discord server should read the request");
                    assert_ne!(read, 0, "callback request ended before its body arrived");
                    request.extend_from_slice(&buffer[..read]);

                    if let Some(header_end) =
                        request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&request[..header_end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .expect("callback request should include Content-Length");
                        let body_start = header_end + 4;
                        if request.len() >= body_start + length {
                            break (body_start, length);
                        }
                    }
                };

                let callback: Value =
                    serde_json::from_slice(&request[body_start..body_start + body_length])
                        .expect("callback request should contain JSON");
                let (reason, response_body) = match response_status {
                    204 => ("No Content", ""),
                    500 => (
                        "Internal Server Error",
                        r#"{"message":"temporary failure"}"#,
                    ),
                    _ => ("Test Response", ""),
                };
                let response = format!(
                    "HTTP/1.1 {response_status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len()
                );
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("mock Discord server should reply");

                callback
            })
            .await
            .expect("mock Discord callback should arrive within five seconds")
        });

        let client = Arc::new(
            discord::http::DiscordClient::with_base(
                "test-token".into(),
                format!("http://{address}"),
            )
            .expect("mock Discord client should be constructed"),
        );
        (client, task)
    }

    fn system(db: &Connection, client: Arc<discord::http::DiscordClient>) -> System {
        let route = CommandRoute {
            system: "app".into(),
            id: "btn".into(),
            api: Some("/tst/clc".into()),
            render: None,
            pinned: Default::default(),
            middleware: RouteMiddleware::default(),
        };
        let modal_route = CommandRoute {
            system: "app".into(),
            id: "mdl".into(),
            api: Some("/tst/clc".into()),
            render: None,
            pinned: Default::default(),
            middleware: RouteMiddleware::default(),
        };
        let mut api_routes = RouteTable::default();
        api_routes.components.insert("btn".into(), route);
        api_routes.modals.insert("mdl".into(), modal_route);
        let state = Arc::new(SystemState {
            api_routes,
            ..SystemState::default()
        });
        let (handle, _receivers) = SystemHandle::channel(state.clone());
        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        let (scheduler, _scheduler_receiver) = mpsc::channel(4);
        let services = Arc::new(Services {
            database: db.clone(),
            client,
            scheduler,
            guild_id: "12345678901234567".into(),
        });

        System {
            name: "app".into(),
            services,
            db: db.clone(),
            handle,
            state,
            cooldowns: Arc::new(Mutex::new(HashMap::new())),
            registry,
            last_component_cleanup: Arc::new(Mutex::new(Instant::now())),
        }
    }

    fn modal_system(db: &Connection, client: Arc<discord::http::DiscordClient>) -> System {
        let route = CommandRoute {
            system: "app".into(),
            id: "mdl".into(),
            api: Some("/tst/clc".into()),
            render: None,
            pinned: Default::default(),
            middleware: RouteMiddleware::default(),
        };
        let mut api_routes = RouteTable::default();
        api_routes.modals.insert("mdl".into(), route);
        let state = Arc::new(SystemState {
            api_routes,
            ..SystemState::default()
        });
        let (handle, _receivers) = SystemHandle::channel(state.clone());
        let registry: SystemsRegistry = Arc::new(RwLock::new(HashMap::new()));
        let (scheduler, _scheduler_receiver) = mpsc::channel(4);
        let services = Arc::new(Services {
            database: db.clone(),
            client,
            scheduler,
            guild_id: "12345678901234567".into(),
        });

        System {
            name: "app".into(),
            services,
            db: db.clone(),
            handle,
            state,
            cooldowns: Arc::new(Mutex::new(HashMap::new())),
            registry,
            last_component_cleanup: Arc::new(Mutex::new(Instant::now())),
        }
    }

    fn modal_payload() -> Value {
        json!({
            "id": fresh_interaction_id(),
            "application_id": "222222222222222222",
            "token": "interaction-token",
            "type": 5,
            "guild_id": "333333333333333333",
            "channel_id": "444444444444444444",
            "member": { "user": { "id": "555555555555555555" } },
            "data": {
                "custom_id": format!("mdl:{TOKEN}"),
                "components": [{
                    "type": 1,
                    "components": [{
                        "type": 4,
                        "custom_id": "reason",
                        "value": "because"
                    }]
                }]
            }
        })
    }

    async fn route_modal(system: &System) -> diagnostics::Result<()> {
        let payload = modal_payload();
        let core = Core::new(system.services.client.clone(), &payload)
            .expect("modal interaction should construct");
        route_stateful_interaction(system, &core, &payload, StatefulInteractionKind::Modal).await
    }

    fn component_payload() -> Value {
        json!({
            "id": fresh_interaction_id(),
            "application_id": "222222222222222222",
            "token": "interaction-token",
            "type": 3,
            "guild_id": "333333333333333333",
            "channel_id": "444444444444444444",
            "member": { "user": { "id": "555555555555555555" } },
            "data": {
                "custom_id": format!("btn:{TOKEN}"),
                "values": ["selected"]
            }
        })
    }

    async fn route_component_with_payload(
        system: &System,
        payload: &Value,
    ) -> diagnostics::Result<()> {
        let core = Core::new(system.services.client.clone(), payload)
            .expect("component interaction should construct");
        route_stateful_interaction(system, &core, payload, StatefulInteractionKind::Component).await
    }

    async fn route_component(system: &System) -> diagnostics::Result<()> {
        let payload = component_payload();
        route_component_with_payload(system, &payload).await
    }

    fn unavailable_client() -> Arc<discord::http::DiscordClient> {
        Arc::new(
            discord::http::DiscordClient::with_base(
                "test-token".into(),
                "http://127.0.0.1:1".into(),
            )
            .expect("unavailable test client should construct"),
        )
    }

    #[tokio::test]
    async fn concurrent_claims_never_exceed_the_state_limit_and_can_be_released() {
        const ATTEMPTS: usize = 32;
        let db = database(1).await;
        let barrier = Arc::new(tokio::sync::Barrier::new(ATTEMPTS));
        let mut tasks = Vec::with_capacity(ATTEMPTS);

        for index in 0..ATTEMPTS {
            let db = db.clone();
            let barrier = barrier.clone();
            let interaction_id = format!("interaction-{index}");
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                claim_click(&db, "app", TOKEN, &interaction_id, "component")
                    .await
                    .expect("click claim transaction should succeed")
            }));
        }

        let mut admitted = 0;
        for task in tasks {
            admitted += usize::from(task.await.expect("concurrent click claim should finish"));
        }

        assert_eq!(admitted, 1);
        assert_eq!(click_count(&db).await, 1);

        release_click(&db, "app", TOKEN)
            .await
            .expect("the released claim should be updated");
        assert_eq!(click_count(&db).await, 0);
        assert!(
            claim_click(&db, "app", TOKEN, "fresh-after-release", "component")
                .await
                .expect("a released claim should be available"),
            "rollback compensation should make the remaining use available"
        );
        assert_eq!(click_count(&db).await, 1);
    }

    #[tokio::test]
    async fn expired_component_state_cannot_win_a_click_claim() {
        let db = database(1).await;
        db.query("UPDATE type::record('component_state', $tk) SET expires_at = time::now() - 1s")
            .bind(("tk", TOKEN.to_owned()))
            .await
            .expect("component state should be expired")
            .check()
            .expect("component state expiry should persist");

        assert!(
            !claim_click(&db, "app", TOKEN, "expired-interaction", "component")
                .await
                .expect("expired click claim should be rejected"),
            "expiry must be part of the atomic claim, not only the earlier lookup"
        );
        assert_eq!(click_count(&db).await, 0);
    }

    #[tokio::test]
    async fn duplicate_interaction_id_cannot_spend_another_use_even_after_release() {
        let db = database(3).await;
        assert!(
            claim_click(&db, "app", TOKEN, "same-discord-interaction", "component")
                .await
                .expect("first interaction claim should succeed")
        );
        assert_eq!(click_count(&db).await, 1);

        assert!(
            !claim_click(&db, "app", TOKEN, "same-discord-interaction", "component")
                .await
                .expect("duplicate interaction should be recognized")
        );
        assert_eq!(click_count(&db).await, 1);

        release_click(&db, "app", TOKEN)
            .await
            .expect("rollback should compensate the use counter");
        assert_eq!(click_count(&db).await, 0);

        assert!(
            !claim_click(&db, "app", TOKEN, "same-discord-interaction", "component")
                .await
                .expect("the receipt should continue fencing the same Discord delivery")
        );
        assert!(
            claim_click(&db, "app", TOKEN, "new-discord-interaction", "component")
                .await
                .expect("a fresh user action should remain eligible")
        );
        assert_eq!(click_count(&db).await, 1);
    }

    #[tokio::test]
    async fn invalid_api_response_releases_the_click_claim_and_rolls_back_handler_writes() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "must-roll-back";
            {
                status: 200,
                body: { "$distime": "invalid", "tx": "commit" }
            }
            "#,
        )
        .await;
        let system = system(&db, unavailable_client());

        let route_error = route_component(&system)
            .await
            .expect_err("an invalid Distime response should fail the invocation");
        assert!(
            route_error
                .to_string()
                .contains("unknown Distime response kind"),
            "the invocation should fail during response decoding, not Discord delivery: {route_error}"
        );
        assert_eq!(click_count(&db).await, 0);
        assert_eq!(effect_count(&db).await, 0);
    }

    #[tokio::test]
    async fn explicit_transaction_rollback_releases_the_click_claim() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "must-roll-back";
            {
                status: 409,
                body: {
                    "$distime": "deny",
                    "tx": "rollback",
                    "message": "the action was not applied"
                }
            }
            "#,
        )
        .await;
        let (client, callback) = callback_server(204).await;
        let system = system(&db, client);

        route_component(&system)
            .await
            .expect("a deliberate rollback is a completed interaction");
        let callback = callback.await.expect("Discord callback should complete");

        assert_eq!(callback["type"], 4);
        assert_eq!(click_count(&db).await, 0);
        assert_eq!(effect_count(&db).await, 0);
    }

    #[tokio::test]
    async fn durable_receipt_blocks_duplicate_delivery_after_handler_rollback() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "must-roll-back";
            {
                status: 409,
                body: {
                    "$distime": "deny",
                    "tx": "rollback",
                    "message": "the handler deliberately rolled back"
                }
            }
            "#,
        )
        .await;
        let payload = component_payload();
        let (client, first_callback) = callback_server(204).await;
        let first_system = system(&db, client);

        route_component_with_payload(&first_system, &payload)
            .await
            .expect("the first delivery should roll back its handler transaction");
        let first_reply = first_callback
            .await
            .expect("Discord should receive the first rollback response");
        assert_eq!(first_reply["type"], 4);
        assert_eq!(
            first_reply["data"]["content"],
            "the handler deliberately rolled back"
        );
        assert_eq!(click_count(&db).await, 0);
        assert_eq!(effect_count(&db).await, 0);

        let (client, duplicate_callback) = callback_server(204).await;
        let duplicate_system = system(&db, client);
        route_component_with_payload(&duplicate_system, &payload)
            .await
            .expect("a duplicate delivery should be rejected without invoking the handler");
        let duplicate_reply = duplicate_callback
            .await
            .expect("Discord should receive the duplicate-delivery notice");

        assert_eq!(duplicate_reply["type"], 4);
        assert_ne!(
            duplicate_reply["data"]["content"],
            "the handler deliberately rolled back",
            "a duplicate delivery must be rejected by its durable receipt"
        );
        assert_eq!(click_count(&db).await, 0);
        assert_eq!(effect_count(&db).await, 0);
    }

    #[tokio::test]
    async fn committed_work_keeps_the_click_claim() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "committed";
            {
                status: 200,
                body: { "$distime": "none", "tx": "commit" }
            }
            "#,
        )
        .await;
        let (client, callback) = callback_server(204).await;
        let system = system(&db, client);

        route_component(&system)
            .await
            .expect("committed component invocation should finish");
        let callback = callback.await.expect("Discord callback should complete");

        assert_eq!(callback["type"], 6);
        assert_eq!(click_count(&db).await, 1);
        assert_eq!(effect_count(&db).await, 1);
    }

    #[tokio::test]
    async fn modal_submission_uses_the_shared_database_claim_lifecycle() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "modal-committed";
            {
                status: 200,
                body: {
                    "$distime": "reply",
                    "tx": "commit",
                    "payload": { "content": "the modal action completed" }
                }
            }
            "#,
        )
        .await;
        let (client, callback) = callback_server(204).await;
        let system = modal_system(&db, client);

        route_modal(&system)
            .await
            .expect("modal submission should commit through the shared lifecycle");
        let callback = callback
            .await
            .expect("modal acknowledgement should complete");

        assert!(callback["type"].as_u64().is_some());
        assert_eq!(click_count(&db).await, 1);
        assert_eq!(effect_count(&db).await, 1);
    }

    #[tokio::test]
    async fn failed_discord_delivery_does_not_release_a_committed_click_claim() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "committed";
            {
                status: 200,
                body: {
                    "$distime": "reply",
                    "tx": "commit",
                    "payload": { "content": "the action completed" }
                }
            }
            "#,
        )
        .await;
        let (client, callback) = callback_server(500).await;
        let system = system(&db, client);

        assert!(
            route_component(&system).await.is_err(),
            "Discord response delivery should report its transport failure"
        );
        let callback = callback
            .await
            .expect("mock Discord should capture the callback");

        assert_eq!(callback["type"], 4);
        assert_eq!(click_count(&db).await, 1);
        assert_eq!(effect_count(&db).await, 1);
    }

    #[tokio::test]
    async fn modal_submission_commits_fields_once_and_rejects_duplicate_submissions() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET fields = $request.context.fields;
            {
                status: 200,
                body: {
                    "$distime": "reply",
                    "tx": "commit",
                    "payload": { "content": "the form was accepted" }
                }
            }
            "#,
        )
        .await;

        let (client, first_callback) = callback_server(204).await;
        let first_system = modal_system(&db, client);
        route_modal(&first_system)
            .await
            .expect("the first modal submission should execute and commit");
        let first_reply = first_callback
            .await
            .expect("Discord should receive the first modal reply");
        assert_eq!(first_reply["type"], 4);

        assert_eq!(click_count(&db).await, 1);
        assert_eq!(effect_count(&db).await, 1);
        let mut response = db
            .query("SELECT fields FROM click_effect")
            .await
            .expect("the accepted modal fields should be queryable")
            .check()
            .expect("the accepted modal fields query should succeed");
        let rows: Vec<Value> = response
            .take(0)
            .expect("the accepted modal fields should decode");
        assert_eq!(rows[0]["fields"], json!({ "reason": "because" }));

        let (client, duplicate_callback) = callback_server(204).await;
        let duplicate_system = modal_system(&db, client);
        route_modal(&duplicate_system)
            .await
            .expect("a duplicate modal submission should be rejected cleanly");
        let duplicate_reply = duplicate_callback
            .await
            .expect("Discord should receive the duplicate-submission notice");
        assert_eq!(duplicate_reply["type"], 4);
        assert_eq!(click_count(&db).await, 1);
        assert_eq!(
            effect_count(&db).await,
            1,
            "a duplicate modal submission must not execute application work again"
        );
    }

    #[tokio::test]
    async fn expired_modal_state_is_rejected_before_handler_execution() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET value = "must-not-run";
            {
                status: 200,
                body: { "$distime": "none", "tx": "commit" }
            }
            "#,
        )
        .await;
        db.query("UPDATE type::record('component_state', $tk) SET expires_at = time::now() - 1s")
            .bind(("tk", TOKEN.to_owned()))
            .await
            .expect("modal state should be expired")
            .check()
            .expect("modal state expiry should persist");

        let (client, callback) = callback_server(204).await;
        let system = modal_system(&db, client);
        route_modal(&system)
            .await
            .expect("an expired modal submission should be rejected cleanly");
        let reply = callback
            .await
            .expect("Discord should receive the expired-modal notice");

        assert_eq!(reply["type"], 4);
        assert_eq!(click_count(&db).await, 0);
        assert_eq!(effect_count(&db).await, 0);
    }

    #[tokio::test]
    async fn failed_discord_delivery_keeps_a_committed_modal_submission_consumed() {
        let db = database(1).await;
        define_click_api(
            &db,
            r#"
            CREATE click_effect:effect SET fields = $request.context.fields;
            {
                status: 200,
                body: {
                    "$distime": "reply",
                    "tx": "commit",
                    "payload": { "content": "the form was accepted" }
                }
            }
            "#,
        )
        .await;
        let (client, callback) = callback_server(500).await;
        let system = modal_system(&db, client);

        assert!(
            route_modal(&system).await.is_err(),
            "a failed Discord reply should report delivery failure"
        );
        let reply = callback
            .await
            .expect("the mock Discord server should capture the failed reply");
        assert_eq!(reply["type"], 4);
        assert_eq!(click_count(&db).await, 1);
        assert_eq!(
            effect_count(&db).await,
            1,
            "failed delivery must not release a committed modal submission"
        );
    }
}
