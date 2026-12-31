use diagnostics::{Error, Result};
use manifest::{
    resolve::{CommandRoute, RouteTable},
    types::TransformedView,
};
use serde_json::{Map, Value, json};

const ROW: u64 = 1;
const TEXT_DISPLAY: u64 = 10;

/// How long a component state lives by default. Buttons on old messages
/// quietly expire with this window; the view can override it per component
/// with the `ttl` sugar.
pub const DEFAULT_TOKEN_TTL_SECS: i64 = 30 * 86_400;

/// One component's server-side state, waiting to be committed. The Discord
/// payload carries only `id:token`; everything else lives in the database.
#[derive(Clone, Debug)]
pub struct PendingState {
    pub system: String,
    pub token: String,
    pub route_values: Value,
    pub limit: Option<u64>,
    pub ttl_secs: Option<i64>,
}

const TOKEN_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// 20 random chars from a 62-symbol alphabet (~119 bits). ':' never appears,
/// so the `id:token` split stays unambiguous.
pub fn mint_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 20];
    rand::rng().fill_bytes(&mut bytes);
    bytes
        .iter()
        .map(|b| TOKEN_ALPHABET[*b as usize % TOKEN_ALPHABET.len()] as char)
        .collect()
}

/// Renders a message view: rows in, Discord payload + pending states out.
pub async fn render_message(
    system: &str,
    view: &TransformedView,
    rows: &[Value],
    routes: &RouteTable,
) -> Result<(Value, Vec<PendingState>)> {
    if view.is_modal {
        return Err(Error::render(
            String::new(),
            view.name.clone(),
            "modal views are shown via a handler return, not rendered",
            "return { modal: \"view_name\" } from a handler instead",
        ));
    }
    let mut pending = Vec::new();
    let root = if rows.is_empty() {
        let empty = view.empty.as_deref().ok_or_else(|| {
            Error::render(
                String::new(),
                view.name.clone(),
                "this view rendered zero rows and declares no 'empty' text",
                "add \"empty\": \"...\" to the view file",
            )
        })?;
        json!({ "type": TEXT_DISPLAY, "content": empty })
    } else {
        let mut payload = view.payload.clone();
        if let Some(components) = payload.get_mut("components") {
            render_node(components, rows, system, routes, &mut pending)?;
        }
        payload
    };
    Ok((json!({ "components": [root], "flags": 1 << 15 }), pending))
}

/// Expansion happens at array level; every stamped copy is then interpolated
/// and stamped exactly once. Nested `each` is a load error, so children never
/// need a second expansion pass.
fn render_node(
    node: &mut Value,
    rows: &[Value],
    system: &str,
    routes: &RouteTable,
    pending: &mut Vec<PendingState>,
) -> Result<()> {
    match node {
        Value::Array(items) => {
            let mut expanded = Vec::new();
            for item in items.iter() {
                if item.get("each").and_then(Value::as_bool) == Some(true) {
                    for (i, row) in rows.iter().enumerate() {
                        let mut stamped = item.clone();
                        if let Some(obj) = stamped.as_object_mut() {
                            obj.remove("each");
                        }
                        interpolate_node(&mut stamped, row, Some(i + 1));
                        stamp_ids(&mut stamped, row, system, routes, pending)?;
                        expanded.push(stamped);
                    }
                } else {
                    let row = rows.first().unwrap_or(&Value::Null);
                    let mut cloned = item.clone();
                    interpolate_node(&mut cloned, row, None);
                    stamp_ids(&mut cloned, row, system, routes, pending)?;
                    expanded.push(cloned);
                }
            }
            *items = expanded;
        }
        Value::Object(_) => {
            let row = rows.first().unwrap_or(&Value::Null);
            interpolate_node(node, row, None);
            stamp_ids(node, row, system, routes, pending)?;
        }
        _ => {}
    }
    Ok(())
}

/// Mint state for every interactive node in an already-interpolated subtree.
/// No interpolation here — it ran once, on the whole copy.
fn stamp_ids(
    node: &mut Value,
    row: &Value,
    system: &str,
    routes: &RouteTable,
    pending: &mut Vec<PendingState>,
) -> Result<()> {
    match node {
        Value::Object(obj) => {
            if obj.contains_key("id") {
                let route = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| routes.components.get(id));
                create_pending(obj, row, system, route, pending)?;
            }
            if let Some(components) = obj.get_mut("components") {
                stamp_ids(components, row, system, routes, pending)?;
            }
            if let Some(accessory) = obj.get_mut("accessory") {
                stamp_ids(accessory, row, system, routes, pending)?;
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                stamp_ids(item, row, system, routes, pending)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Interpolates `{field}` markers in all string values of a node.
fn interpolate_node(node: &mut Value, row: &Value, index: Option<usize>) {
    match node {
        Value::String(s) => {
            *s = interpolate(s, row, index);
        }
        Value::Object(obj) => {
            for (_, v) in obj.iter_mut() {
                interpolate_node(v, row, index);
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                interpolate_node(item, row, index);
            }
        }
        _ => {}
    }
}

/// `{field}` from the row, `{index}` inside an `each` stamp.
fn interpolate(tpl: &str, row: &Value, index: Option<usize>) -> String {
    let mut out = String::new();
    let mut rest = tpl;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|i| open + i) else {
            break;
        };
        out.push_str(&rest[..open]);
        match &rest[open + 1..close] {
            "index" => out.push_str(&index.map(|i| i.to_string()).unwrap_or_default()),
            key => match row.get(key) {
                Some(Value::String(s)) => out.push_str(s),
                Some(Value::Null) | None => {}
                Some(n) => out.push_str(n.to_string().trim_matches('"')),
            },
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Mints the token, binds this row's params against the route's schema,
/// and rewrites `id` into `custom_id = "id:token"`.
fn create_pending(
    obj: &mut Map<String, Value>,
    row: &Value,
    system: &str,
    route: Option<&CommandRoute>,
    pending: &mut Vec<PendingState>,
) -> Result<()> {
    let Some(route_id) = obj.remove("id").and_then(|v| v.as_str().map(String::from)) else {
        return Ok(());
    };
    let token = mint_token();
    let route = route.ok_or_else(|| {
        Error::render(
            "render",
            "interactive component",
            format!("component id '{route_id}' has no resolved API route"),
            format!(
                "define API OVERWRITE \"/{route_id}\" in the owning views/*.surql feature source"
            ),
        )
    })?;
    let route_values =
        database::apis::extract_api_path_values(route.api.as_deref().unwrap_or_default(), row)
            .map_err(|error| {
                Error::render(
                    "render",
                    "interactive component",
                    format!("component '{route_id}' could not capture its route values: {error}"),
                    "make the view row contain the fields named by the component API path",
                )
            })?;
    let limit = route.middleware.limit;
    let ttl_secs = route.middleware.ttl_secs;
    obj.insert("custom_id".into(), json!(format!("{route_id}:{token}")));
    pending.push(PendingState {
        system: system.to_owned(),
        token,
        route_values,
        limit,
        ttl_secs,
    });
    Ok(())
}

pub fn render_modal(view: &TransformedView, custom_id: &str) -> Result<Value> {
    if !view.is_modal {
        return Err(Error::render(
            String::new(),
            view.name.clone(),
            "not a modal view",
            "only modal views can be shown as modals",
        ));
    }
    let payload = &view.payload;
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let components = payload.get("components").cloned().unwrap_or(json!([]));

    // Wrap each text_input in a row (Discord requires it)
    let wrapped = match components {
        Value::Array(items) => {
            let rows: Vec<Value> = items
                .into_iter()
                .map(|item| {
                    if item.get("type").and_then(Value::as_u64) == Some(ROW) {
                        item
                    } else {
                        json!({ "type": ROW, "components": [item] })
                    }
                })
                .collect();
            Value::Array(rows)
        }
        other => other,
    };

    Ok(json!({
        "title": title,
        "custom_id": custom_id,
        "components": wrapped,
    }))
}

/// Commits every pending state in ONE query. Must land before the payload
/// goes out -- a button whose token was never stored is a dead button.
pub async fn commit_states(
    db: &database::Connection,
    states: &[PendingState],
    owner: Option<&str>,
) -> Result<()> {
    if states.is_empty() {
        return Ok(());
    }
    let mut sql = String::new();
    let mut binds: Vec<(String, Value)> = vec![("owner".into(), json!(owner.unwrap_or_default()))];
    for (i, state) in states.iter().enumerate() {
        let limit = state
            .limit
            .map(|n| n.to_string())
            .unwrap_or_else(|| "NONE".into());
        let ttl = state.ttl_secs.unwrap_or(DEFAULT_TOKEN_TTL_SECS);
        sql.push_str(&format!(
            "CREATE type::record('component_state', $t{i}) SET system = $s{i}, route_values = $p{i}, owner = $owner, \
             clicks = 0, limit = {limit}, \
             created_at = time::now(), expires_at = time::now() + {ttl}s;\n"
        ));
        binds.push((format!("t{i}"), json!(state.token)));
        binds.push((format!("s{i}"), json!(state.system)));
        binds.push((format!("p{i}"), state.route_values.clone()));
    }
    let mut query = db.query(&sql);
    for (k, v) in binds {
        query = query.bind((k, v));
    }
    query
        .await
        .map_err(|e| {
            Error::render(
                String::new(),
                String::new(),
                format!("failed to store component state: {e}"),
                "check the database logs",
            )
        })?
        .check()
        .map_err(|e| {
            Error::render(
                String::new(),
                String::new(),
                format!("failed to store component state: {e}"),
                "check the database logs",
            )
        })?;

    Ok(())
}
