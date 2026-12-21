use serde_json::{Map, Value, json};

pub async fn handle_event(
    system: &crate::system::System,
    event_name: &str,
    payload: &Value,
) -> diagnostics::Result<()> {
    let Some(route) = system
        .state
        .routes
        .events
        .iter()
        .find(|e| e.name == event_name)
    else {
        return Ok(());
    };
    let bindings = event_bindings(payload);
    let mut base_ctx = json!({
        "kind": "event",
        "event": event_name,
        "payload": payload,
    });
    if let Some(obj) = base_ctx.as_object_mut() {
        for (k, v) in bindings.iter() {
            obj.insert(k.clone(), v.clone());
        }
    }
    // Remote steps still want context bindings: synthesize the shape they
    // read, straight from the payload.
    let synthesized = json!({
        "guild_id": payload.get("guild_id"),
        "channel_id": payload.get("channel_id"),
        "member": { "user": { "id": bindings.get("user_id") } },
    });
    let empty = Map::new();
    let mut outcome = kernel::outcome::run_pipeline_traced(
        &system.name,
        "event",
        &route.steps,
        &base_ctx,
        &synthesized,
        &empty,
        &system.db,
        &system.registry,
        None,
    )
    .await?;
    if let Some(e) = &outcome.error {
        tracing::error!(system = %&system.name, event = %event_name, error = %e, "event pipeline halted with error");
        return Ok(());
    }
    let schedules = std::mem::take(&mut outcome.schedules);
    if !schedules.is_empty()
        && let Err(e) = crate::register_instances(
            &system.registry,
            &system.services.scheduler,
            &system.services.database,
            schedules,
        )
        .await
    {
        tracing::error!(system = %&system.name, event = %event_name, error = %e, "event failed to register scheduled instances");
    }
    if !outcome.result.is_null() {
        crate::outbound::send_outbound(system, outcome.result, &outcome.data).await?;
    }
    Ok(())
}

fn event_bindings(payload: &Value) -> Map<String, Value> {
    let mut bound = Map::new();
    if let Some(v) = payload.get("guild_id").and_then(Value::as_str) {
        bound.insert("guild_id".into(), Value::from(v));
    }
    if let Some(v) = payload.get("channel_id").and_then(Value::as_str) {
        bound.insert("channel_id".into(), Value::from(v));
    }
    if let Some(v) = payload
        .pointer("/author/id")
        .or_else(|| payload.pointer("/user/id"))
        .or_else(|| payload.pointer("/member/user/id"))
        .and_then(Value::as_str)
    {
        bound.insert("user_id".into(), Value::from(v));
    }
    bound
}
