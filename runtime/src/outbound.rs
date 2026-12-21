use std::collections::HashMap;

use crate::{
    render::{self, commit_states},
    router::user_id_of,
};
use diagnostics::{Error, Result};
use discord::{
    http::{Method, Upload},
    interaction::{Core, message_payload},
};
use kernel::outcome::{Outcome, Response};
use manifest::{MAX_MESSAGE_BYTES, types::Asset};
use serde_json::{Value, json};

enum Rendered {
    Message { payload: Value, assets: Vec<String> },
    Modal { definition: Value },
}

/// Renders a view and commits its state BEFORE anything goes out: a button
/// whose token was never stored is a dead button.
async fn render_view(
    system: &crate::system::System,
    view_name: &str,
    rows: &[Value],
    params: &Value,
    owner: Option<&str>,
) -> Result<Rendered> {
    let view = system.state.routes.views.get(view_name).ok_or_else(|| {
        Error::render(
            system.name.clone(),
            view_name,
            format!("view '{view_name}' is missing"),
            format!("create views/{view_name}.json or fix the name"),
        )
    })?;
    if view.is_modal {
        let (id, _legacy_route) = view.modal_route.as_ref().ok_or_else(|| {
            Error::render(
                system.name.clone(),
                view_name,
                "not a modal",
                "add \"type\": \"modal\" and an \"id\"",
            )
        })?;
        let route = system.state.api_routes.modals.get(id).ok_or_else(|| {
            Error::render(
                system.name.clone(),
                view_name,
                format!("modal id '{id}' has no resolved API route"),
                format!("define its API under systems/{}/api/modals/{id}.surql", system.name),
            )
        })?;
        let bound = manifest::params::bind_declared_params(
            &system.name,
            &route.policy.params,
            params,
        )?;
        let token = render::mint_token();
        commit_states(
            &system.db,
            &[render::PendingState {
                token: token.clone(),
                params: bound,
                owner_only: route.policy.owner_only,
                limit: route.policy.limit,
                ttl_secs: route.policy.ttl_secs,
            }],
            owner,
        )
        .await?;
        let definition = render::render_modal(view, &format!("{id}:{token}"))?;
        return Ok(Rendered::Modal { definition });
    }
    let (payload, pending) =
        render::render_message(view, rows, &system.state.api_routes).await?;
    commit_states(&system.db, &pending, owner).await?;
    Ok(Rendered::Message {
        payload,
        assets: view.required_assets.clone(),
    })
}

/// Explicit `rows` win; otherwise the pipeline thread becomes the rows.
fn rows_for(directive: &Value, thread: &Value) -> Result<Vec<Value>> {
    let rows = directive.get("rows").unwrap_or(thread);
    match rows {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => Ok(items.clone()),
        value => Ok(vec![value.clone()]),
    }
}

/// Message sugar the author wrote on the directive, carried onto the payload.
fn apply_sugar(dst: &mut Value, src: &Value) {
    let Some(obj) = src.as_object() else { return };
    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "ephemeral" | "components_v2" | "flags" | "allowed_mentions"
        ) {
            dst[k] = v.clone();
        }
    }
}

pub async fn send_result(
    core: &Core,
    system: &str,
    assets: &HashMap<String, Asset>,
    result: Value,
    names: Vec<String>,
) -> Result<()> {
    if result.is_null() {
        return Ok(());
    }
    let mut payload =
        message_payload(result).map_err(|e| Error::outbound(system, "message payload", e))?;
    let files = resolve_assets(system, assets, &names).await?;
    if !files.is_empty() {
        payload["attachments"] = attachment_metadata(&files);
    }
    core.reply_with_files(payload, &files)
        .await
        .map_err(|e| Error::outbound(system, "interaction reply", e))?;
    Ok(())
}

async fn respond_rendered(
    system: &crate::system::System,
    core: &Core,
    view_name: &str,
    rows: &[Value],
    params: &Value,
    owner: Option<&str>,
) -> Result<()> {
    match render_view(system, view_name, rows, params, owner).await? {
        Rendered::Modal { definition } => {
            core.modal(definition)
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "modal callback", error))?;
        }
        Rendered::Message {
            payload: mut out,
            assets,
        } => {
            let mut names = Vec::new();
            for name in assets {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            let mut out = message_payload(out)
                .map_err(|error| Error::outbound(system.name.clone(), "render payload", error))?;
            let files = resolve_assets(&system.name, &system.state.assets, &names).await?;
            if !files.is_empty() {
                out["attachments"] = attachment_metadata(&files);
            }
            core.reply_with_files(out, &files)
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "render reply", error))?;
        }
    }
    Ok(())
}

fn rows_from_data(value: &Value) -> Vec<Value> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(rows) => rows.clone(),
        other => vec![other.clone()],
    }
}

/// Apply the typed API response to an interaction. HTTP status does not choose
/// transaction commit/rollback and is retained for diagnostics only.
pub async fn respond_api(
    system: &crate::system::System,
    core: &Core,
    route_render: Option<&str>,
    outcome: Outcome,
    payload: &Value,
) -> Result<()> {
    tracing::debug!(
        system = %system.name,
        status = outcome.status,
        request_id = outcome.request_id.as_deref().unwrap_or("none"),
        "API route completed"
    );

    let owner = user_id_of(payload);
    match outcome.response {
        Response::None => {
            core.complete_deferred()
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "empty interaction completion", error))?;
        }
        Response::Data(data) => {
            if let Some(view) = route_render {
                let rows = rows_from_data(&data);
                respond_rendered(system, core, view, &rows, &Value::Null, owner.as_deref()).await?;
            } else if data.is_null() {
                core.complete_deferred()
                    .await
                    .map_err(|error| Error::outbound(system.name.clone(), "empty interaction completion", error))?;
            } else {
                let mut result = data;
                let names = take_attachment_names(&mut result)?;
                send_result(core, &system.name, &system.state.assets, result, names).await?;
            }
        }
        Response::Reply(mut result) => {
            if result.is_null() {
                core.complete_deferred()
                    .await
                    .map_err(|error| Error::outbound(system.name.clone(), "empty interaction completion", error))?;
            } else {
                let names = take_attachment_names(&mut result)?;
                send_result(core, &system.name, &system.state.assets, result, names).await?;
            }
        }
        Response::Render { view, rows, params } => {
            let rows = rows_from_data(&rows);
            respond_rendered(system, core, &view, &rows, &params, owner.as_deref()).await?;
        }
        Response::Deny { message } => {
            core.reply(json!({ "content": message, "ephemeral": true }))
                .await
                .map_err(|error| Error::outbound(system.name.clone(), "deny reply", error))?;
        }
    }
    Ok(())
}

/// Non-interaction lanes have no Discord interaction token. Their API result
/// may describe outbound channel messages, but cannot render a modal or deny a
/// user-facing interaction.
pub async fn dispatch_api_outcome(
    system: &crate::system::System,
    outcome: Outcome,
) -> Result<()> {
    tracing::debug!(
        system = %system.name,
        status = outcome.status,
        request_id = outcome.request_id.as_deref().unwrap_or("none"),
        "API route completed"
    );
    match outcome.response {
        Response::None => Ok(()),
        Response::Data(result) | Response::Reply(result) => {
            if result.is_null() {
                Ok(())
            } else {
                send_outbound(system, result, &Value::Null).await
            }
        }
        Response::Deny { message } => {
            tracing::warn!(system = %system.name, %message, "non-interaction API returned a deny response");
            Ok(())
        }
        Response::Render { .. } => Err(Error::outbound(
            system.name.clone(),
            "API render response",
            "a view render response requires an interaction; return outbound channel messages from events and jobs",
        )),
    }
}

/// Splits distime's `attachments: ["name", ...]` sugar off a message object.
pub fn take_attachment_names(value: &mut Value) -> Result<Vec<String>> {
    let Some(obj) = value.as_object_mut() else {
        return Ok(Vec::new());
    };
    let Some(raw) = obj.remove("attachments") else {
        return Ok(Vec::new());
    };
    let Some(list) = raw.as_array() else {
        return Err(Error::outbound(
            String::new(),
            "attachments",
            "attachments must be an array of asset names",
        ));
    };
    let mut names = Vec::new();
    for item in list {
        let Some(name) = item.as_str() else {
            return Err(Error::outbound(
                String::new(),
                "attachments",
                "every attachment must be an asset name string",
            ));
        };
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// Names → bytes, against the system's load-time whitelist. An unknown name
/// is an error, never a path lookup.
pub async fn resolve_assets(
    system: &str,
    assets: &HashMap<String, Asset>,
    names: &[String],
) -> Result<Vec<Upload>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut total = 0u64;
    let mut files = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if seen.contains(&name.as_str()) {
            continue;
        }
        seen.push(name);
        let asset = assets.get(name).ok_or_else(|| {
            Error::outbound(
                system,
                "asset lookup",
                format!(
                    "unknown asset '{name}' -- add systems/{system}/assets/{name} or fix the name"
                ),
            )
        })?;
        total += asset.size;
        if total > MAX_MESSAGE_BYTES {
            return Err(Error::outbound(
                system,
                "asset upload",
                format!("attachments exceed {MAX_MESSAGE_BYTES} bytes in one message"),
            ));
        }
        let bytes = tokio::fs::read(&asset.path).await.map_err(|e| {
            Error::outbound(
                system,
                "asset read",
                format!("failed to read '{name}': {e}"),
            )
        })?;
        files.push(Upload {
            name: asset.name.clone(),
            bytes,
            mime: asset.mime.clone(),
        });
    }
    Ok(files)
}

/// Discord's `attachments` metadata, matching the `files[n]` parts.
pub fn attachment_metadata(files: &[Upload]) -> Value {
    Value::Array(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| json!({ "id": i, "filename": f.name }))
            .collect(),
    )
}

pub async fn send_outbound(
    system: &crate::system::System,
    result: Value,
    thread: &Value,
) -> Result<()> {
    let messages = match result {
        Value::Array(list) => list,
        single => vec![single],
    };
    for mut msg in messages {
        let Some(channel) = msg
            .get("channel")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(Error::outbound(
                system.name.clone(),
                "outbound message",
                "missing a 'channel' key",
            ));
        };
        let mut names = take_attachment_names(&mut msg)?;
        let mut payload = if let Some(view_name) = msg.get("render").and_then(Value::as_str) {
            let rows = rows_for(&msg, thread)?;
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            match render_view(system, view_name, &rows, &params, None).await? {
                Rendered::Modal { .. } => {
                    return Err(Error::outbound(
                        system.name.clone(),
                        "render",
                        "a modal cannot be posted to a channel — render a message view",
                    ));
                }
                Rendered::Message { payload, assets } => {
                    for name in assets {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                    payload
                }
            }
        } else {
            if let Some(o) = msg.as_object_mut() {
                o.remove("channel");
            }
            msg.clone()
        };
        apply_sugar(&mut payload, &msg);
        let mut payload = message_payload(payload)
            .map_err(|e| Error::outbound(system.name.clone(), "outbound payload", e))?;
        let files = resolve_assets(&system.name, &system.state.assets, &names).await?;
        if !files.is_empty() {
            payload["attachments"] = attachment_metadata(&files);
        }
        let path = format!("/channels/{channel}/messages");
        let sent = if files.is_empty() {
            system
                .services
                .client
                .call(Method::Post, &path, Some(&payload), true)
                .await
        } else {
            system
                .services
                .client
                .call_multipart(Method::Post, &path, &payload, &files, true)
                .await
        };
        sent.map_err(|e| {
            Error::outbound(
                system.name.clone(),
                format!("post to channel {channel}"),
                e.to_string(),
            )
        })?;
    }
    Ok(())
}

pub async fn respond_pipeline(
    system: &crate::system::System,
    core: &Core,
    render: Option<&str>,
    outcome: kernel::outcome::PipelineOutcome,
    payload: &Value,
) -> Result<()> {
    if let Some(msg) = outcome.error {
        core.reply(json!({ "content": msg, "ephemeral": true }))
            .await
            .map_err(|e| Error::outbound(system.name.clone(), "error reply", e))?;
        return Ok(());
    }
    let owner = user_id_of(payload);
    let mut result = outcome.result;
    if result.get("modal").is_some() {
        return Err(Error::outbound(
            system.name.clone(),
            "render",
            "the `modal` return key was replaced by `render` — return { render: \"view_name\" }",
        ));
    }
    let mut names = take_attachment_names(&mut result)?;

    let (view_name, directive) = match (result.get("render").and_then(Value::as_str), render) {
        (Some(name), _) => (name.to_string(), result.clone()),
        (None, Some(name)) => (name.to_string(), json!({})),
        (None, None) => {
            return send_result(core, &system.name, &system.state.assets, result, names).await;
        }
    };

    let rows = rows_for(&directive, &outcome.data)?;
    let params = directive.get("params").cloned().unwrap_or(json!({}));
    match render_view(system, &view_name, &rows, &params, owner.as_deref()).await? {
        Rendered::Modal { definition } => {
            if !names.is_empty() {
                return Err(Error::outbound(
                    system.name.clone(),
                    "render",
                    "a modal cannot carry attachments",
                ));
            }
            core.modal(definition)
                .await
                .map_err(|e| Error::outbound(system.name.clone(), "modal callback", e))?;
        }
        Rendered::Message {
            payload: mut out,
            assets,
        } => {
            for name in assets {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            apply_sugar(&mut out, &directive);
            let mut out = message_payload(out).map_err(|e| {
                Error::render(
                    system.name.clone(),
                    view_name.clone(),
                    format!("message payload: {e}"),
                    "check the view output",
                )
            })?;
            let files = resolve_assets(&system.name, &system.state.assets, &names).await?;
            if !files.is_empty() {
                out["attachments"] = attachment_metadata(&files);
            }
            core.reply_with_files(out, &files)
                .await
                .map_err(|e| Error::outbound(system.name.clone(), "render reply", e))?;
        }
    }
    Ok(())
}
