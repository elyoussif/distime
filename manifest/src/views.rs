use diagnostics::{Error, Result};

use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;
use std::collections::HashMap;

use crate::{
    parsers::{harvest_cooldown, harvest_defer, parse_steps},
    types::{
        Asset, ComponentRoute, ParamSchema, TransformedView, accent_color_to_int,
        button_style_to_int, component_type_to_int, input_style_to_int, spacing_to_int,
    },
};

// ── Type mappings (Rule 1) ──────────────────────────────────────────

/// Keys that are distime sugar and get harvested (Rule 2).
/// These are removed from the payload after extraction.
const HARVEST_KEYS: &[&str] = &[
    "steps",
    "params",
    "cooldown",
    "defer",
    "owner_only",
    "limit",
    "ttl",
];

// ── The transformation ──────────────────────────────────────────────

/// Transforms a view JSON file into a TransformedView.
/// This is the single entry point called from build_routes.
pub fn transform_view(
    view_name: &str,
    file: &str,
    src: &str,
    system_name: &str,
    assets: &HashMap<String, Asset>,
) -> Result<TransformedView> {
    let mut payload: Value = serde_json::from_str(src).map_err(|e| {
        Error::manifest(file, src)
            .at(&[])
            .message(e.to_string())
            .label("parsing error")
            .build()
    })?;

    let obj = payload.as_object_mut().ok_or_else(|| {
        Error::manifest(file, src)
            .at(&[])
            .message("a view must be a JSON object")
            .label("invalid view")
            .build()
    })?;

    // Determine root type
    let root_type = obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("container")
        .to_string();
    let is_modal = root_type == "modal";

    // Harvest top-level `empty`
    let empty = obj
        .remove("empty")
        .and_then(|v| v.as_str().map(String::from));

    // Harvest top-level modal fields
    let mut modal_route = None;
    if is_modal {
        let title = obj.get("title").and_then(Value::as_str);
        if title.is_none() {
            return Err(Error::manifest(file, src)
                .at(&[("title")])
                .message(format!("modal view '{view_name}' is missing 'title'"))
                .label("missing")
                .build());
        }
        let modal_id = obj.get("id").and_then(Value::as_str).map(String::from);
        let modal_id = match modal_id {
            Some(id) => {
                validate_component_id(&id, &format!("modal view '{view_name}'"), file, src, &[])?;
                id
            }
            None => {
                return Err(Error::manifest(file, src)
                    .at(&[("id")])
                    .message(format!(
                        "modal view '{view_name}' needs an id (exactly 3 grapheme clusters)"
                    ))
                    .label("missing id")
                    .help("pick 3 creative characters: \"tkt\", \"🎫\", \"bän\" — anything goes")
                    .build());
            }
        };
        // Harvest modal steps
        let steps_val = obj.remove("steps");
        let steps = parse_steps(system_name, steps_val.as_ref(), file, src, &[])?;
        if steps.is_empty() {
            return Err(Error::manifest(file, src)
                .at(&[("steps")])
                .message(format!(
                    "modal view '{view_name}' needs steps to run on submit"
                ))
                .label("missing steps")
                .build());
        }
        let params = harvest_params(obj.remove("params"), file, src, &[])?;
        let defer = harvest_defer(obj, !is_modal, file, src, &[])?;
        let cooldown = harvest_cooldown(obj, file, src, &[])?;
        let owner_only = harvest_owner_only(obj, file, src, &[])?;
        let limit = harvest_limit(obj, file, src, &[])?;
        let ttl_secs = harvest_ttl(obj, file, src, &[])?;

        modal_route = Some((
            modal_id.clone(),
            ComponentRoute {
                defer,
                steps,
                params,
                cooldown,
                owner_only,
                limit,
                ttl_secs,
            },
        ));
        // Remove `id` from payload for modals (it's in modal_route now)
        obj.remove("id");
        // Remove `type` for modals (it's not a Discord component type)
        obj.remove("type");
    }

    // Walk the component tree: harvest routes, replace types
    let mut component_routes = HashMap::new();
    if let Some(components) = obj.get_mut("components") {
        walk_and_transform(
            components,
            &mut component_routes,
            system_name,
            file,
            src,
            view_name,
            &["components".to_string()],
        )?;
    }

    // Apply Rule 1 to the root type (for non-modal views)
    if !is_modal {
        if let Some(t) = obj.get("type")
            && let Some(type_str) = t.as_str()
        {
            if let Some(type_int) = component_type_to_int(type_str) {
                obj.insert("type".into(), json!(type_int));
            } else {
                return Err(Error::manifest(file, src)
                    .at(&[("type")])
                    .message(format!("unknown component type '{type_str}'"))
                    .label("unknown type")
                    .help(
                        "expected: container, section, row, \
                            button, text_display, separator, \
                            thumbnail, string_select, user_select, \
                            role_select, mentionable_select, channel_select, text_input",
                    )
                    .build());
            }
            // If it's already a number, leave it (raw Discord payload)
        }

        if let Some(accent) = obj
            .get("accent_color")
            .and_then(|v| v.as_str().map(String::from))
        {
            let color = accent_color_to_int(&accent).ok_or_else(|| {
                Error::manifest(file, src)
                    .at(&["accent_color"])
                    .message(format!("accent '{accent}' is not a color name or #hex"))
                    .label("invalid color")
                    .help("try a built-in family such as violet, a step such as violet.9, or a solid #RRGGBB value; run `distime colors` to browse the palette")
                    .build()
            })?;
            obj.insert("accent_color".into(), json!(color));
        }
    }

    let mut refs = Vec::new();
    collect_attachment_refs(&payload, &[], &mut refs);
    let mut required_assets = Vec::new();
    for (name, loc) in refs {
        if name.contains('{') || name.contains('}') {
            return Err(Error::manifest(file, src)
                .at_path(&loc)
                .message(format!(
                    "view '{view_name}': asset references must be literal names"
                ))
                .label("interpolated asset")
                .help("assets are resolved at load time -- {field} interpolation is not allowed in attachment://")
                .build());
        }
        if !assets.contains_key(&name) {
            return Err(Error::manifest(file, src)
                .at_path(&loc)
                .message(format!(
                    "view '{view_name}' references asset '{name}' but systems/{system_name}/assets/{name} does not exist"
                ))
                .label("missing asset")
                .help("add the file to assets/, or fix the name")
                .build());
        }
        required_assets.push(name);
    }

    Ok(TransformedView {
        payload,
        is_modal,
        component_routes,
        modal_route,
        empty,
        name: view_name.to_string(),
        required_assets,
    })
}

/// Recursively walks the component tree, harvesting distime fields (Rule 2)
/// and replacing type strings with ints (Rule 1).
fn walk_and_transform(
    node: &mut Value,
    routes: &mut HashMap<String, ComponentRoute>,
    system_name: &str,
    file: &str,
    src: &str,
    view_name: &str,
    path: &[String],
) -> Result<()> {
    match node {
        Value::Object(obj) => {
            let is_each = match obj.get("each") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(path, "each"))
                        .message("each must be a boolean")
                        .label("invalid each")
                        .build());
                }
            };

            if is_each {
                let at_root =
                    path.len() == 2 && path.first().map(String::as_str) == Some("components");
                if !at_root {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(path, "each"))
                        .message(format!(
                            "view '{view_name}': 'each' only works on direct children of the root \"components\" array"
                        ))
                        .label("unsupported each")
                        .help("move the repeating component to the top level, or flatten the rows in your function")
                        .build());
                }
            }

            // Rule 1: replace type string with int
            if let Some(t) = obj.get("type")
                && let Some(type_str) = t.as_str()
            {
                if let Some(type_int) = component_type_to_int(type_str) {
                    obj.insert("type".into(), json!(type_int));
                } else {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(path, "type"))
                        .message(format!(
                            "unknown component type '{type_str}' in view '{view_name}'"
                        ))
                        .label("unknown type")
                        .build());
                }
            }

            // Rule 1: replace style string with int
            if let Some(s) = obj.get("style").and_then(|v| v.as_str().map(String::from)) {
                let style_int = button_style_to_int(&s).or_else(|| input_style_to_int(&s));
                if let Some(si) = style_int {
                    obj.insert("style".into(), json!(si));
                }
            }

            // Rule 1: replace spacing
            if let Some(s) = obj
                .get("spacing")
                .and_then(|v| v.as_str().map(String::from))
                && let Some(si) = spacing_to_int(&s)
            {
                obj.insert("spacing".into(), json!(si));
            }

            if let Some(accent) = obj
                .get("accent_color")
                .and_then(|v| v.as_str().map(String::from))
            {
                let color = accent_color_to_int(&accent).ok_or_else(|| {
                    Error::manifest(file, src)
                        .at_path(&crate::sub(path, "accent_color"))
                        .message(format!("accent '{accent}' is not a color name or #hex"))
                        .label("invalid color")
                        .help("try a built-in family such as violet, a step such as violet.9, or a solid #RRGGBB value; run `distime colors` to browse the palette")
                        .build()
                })?;
                obj.insert("accent_color".into(), json!(color));
            }

            let type_val = obj.get("type").and_then(Value::as_i64).unwrap_or(0);

            rewrite_asset_sugar(obj, type_val, file, src, view_name, path)?;
            if matches!(type_val, 2 | 3 | 5 | 6 | 7 | 8) {
                match obj.get("id").and_then(Value::as_str) {
                    Some(id) => validate_component_id(
                        id,
                        &format!("component in view '{view_name}'"),
                        file,
                        src,
                        path,
                    )?,
                    None => {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(path, "id"))
                            .message(format!(
                                "interactive component in view '{view_name}' is missing 'id'"
                            ))
                            .label("missing id")
                            .help("every button and select needs a routing id of exactly 3 grapheme clusters")
                            .build());
                    }
                }

                let steps_val = obj.remove("steps");
                let steps = parse_steps(system_name, steps_val.as_ref(), file, src, path)?;
                let params = harvest_params(obj.remove("params"), file, src, path)?;
                let defer = harvest_defer(obj, true, file, src, path)?;
                let cooldown = harvest_cooldown(obj, file, src, path)?;
                let owner_only = harvest_owner_only(obj, file, src, path)?;
                let limit = harvest_limit(obj, file, src, path)?;
                let ttl_secs = harvest_ttl(obj, file, src, path)?;

                // Register the route
                if let Some(id) = obj.get("id").and_then(Value::as_str).map(String::from) {
                    if routes.contains_key(&id) {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(path, "id"))
                            .message(format!(
                                "component id '{id}' is used twice in view '{view_name}'"
                            ))
                            .label("duplicate id")
                            .help("pick a different 3-grapheme id")
                            .build());
                    }
                    routes.insert(
                        id,
                        ComponentRoute {
                            defer,
                            steps,
                            params,
                            cooldown,
                            owner_only,
                            limit,
                            ttl_secs,
                        },
                    );
                }
            } else {
                // Non-interactive: just remove distime keys if present
                for key in HARVEST_KEYS {
                    obj.remove(*key);
                }
            }

            if let Some(components) = obj.get_mut("components") {
                walk_and_transform(
                    components,
                    routes,
                    system_name,
                    file,
                    src,
                    view_name,
                    &crate::sub(path, "components"),
                )?;
            }
            if let Some(accessory) = obj.get_mut("accessory") {
                walk_and_transform(
                    accessory,
                    routes,
                    system_name,
                    file,
                    src,
                    view_name,
                    &crate::sub(path, "accessory"),
                )?;
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter_mut().enumerate() {
                walk_and_transform(
                    item,
                    routes,
                    system_name,
                    file,
                    src,
                    view_name,
                    &crate::sub(path, i.to_string()),
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

// ── Harvest helpers ─────────────────────────────────────────────────

fn harvest_params(
    value: Option<Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<HashMap<String, ParamSchema>> {
    let Some(Value::Object(params)) = value else {
        return Ok(HashMap::new());
    };
    let mut out = HashMap::new();
    for (name, entry) in &params {
        let loc = &crate::sub(path, "params");
        let Value::Object(entry) = entry else {
            return Err(Error::manifest(file, src)
                .at_path(&crate::sub(loc, name))
                .message(format!("param '{name}' must be an object"))
                .label("invalid param")
                .build());
        };
        let schema = crate::parsers::parse_param_schema(entry).map_err(|e| {
            Error::manifest(file, src)
                .at_path(&crate::sub(loc, name))
                .message(format!("param '{name}': {e}"))
                .label("invalid param")
                .build()
        })?;
        out.insert(name.clone(), schema);
    }
    Ok(out)
}

fn harvest_owner_only(
    obj: &mut Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<bool> {
    let Some(v) = obj.remove("owner_only") else {
        return Ok(false);
    };
    v.as_bool().ok_or_else(|| {
        Error::manifest(file, src)
            .at_path(&crate::sub(path, "owner_only"))
            .message("owner_only must be a boolean")
            .label("invalid owner_only")
            .help("use true or false")
            .build()
    })
}

fn harvest_limit(
    obj: &mut Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<Option<u64>> {
    let Some(v) = obj.remove("limit") else {
        return Ok(None);
    };
    match v.as_u64() {
        Some(n) if n > 0 => Ok(Some(n)),
        _ => Err(Error::manifest(file, src)
            .at_path(&crate::sub(path, "limit"))
            .message("limit must be a positive integer")
            .label("invalid limit")
            .help("total number of times this component can be used")
            .build()),
    }
}

fn harvest_ttl(
    obj: &mut Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<Option<i64>> {
    let Some(v) = obj.remove("ttl") else {
        return Ok(None);
    };
    match v.as_i64() {
        Some(n) if n > 0 => Ok(Some(n)),
        _ => Err(Error::manifest(file, src)
            .at_path(&crate::sub(path, "ttl"))
            .message("ttl must be a positive number of seconds")
            .label("invalid ttl")
            .help("how long the state lives before the button expires")
            .build()),
    }
}

/// Validates a three-grapheme component routing ID.
fn validate_component_id(
    id: &str,
    what: &str,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<()> {
    let loc = &crate::sub(path, "id");
    let len = id.graphemes(true).count();
    if len != 3 {
        return Err(Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: id '{id}' is {len} chars — only 3 allowed"))
            .label("invalid id")
            .help("use exactly 3 user-perceived characters (grapheme clusters); emoji sequences count as one character")
            .build());
    }
    // The stored token contributes `:token` (21 characters) to Discord's
    // custom_id. Keep the entire value within Discord's 100-code-unit limit.
    if id.encode_utf16().count() > 79 {
        return Err(Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: id '{id}' is too long once Distime's routing token is appended"))
            .label("invalid id")
            .help("use three grapheme clusters whose UTF-16 representation is at most 79 code units")
            .build());
    }
    if id.chars().any(char::is_control) {
        return Err(Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: id contains a control character"))
            .label("invalid id")
            .help("use printable characters or emoji; control characters are not valid route IDs")
            .build());
    }
    if id.contains(':') {
        return Err(Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: id '{id}' contains ':'"))
            .label("invalid id")
            .help("':' is exclusive to distime, pick 3 characters without ':'")
            .build());
    }
    if id.contains('{') || id.contains('}') {
        return Err(Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: id '{id}' contains interpolation markers"))
            .label("invalid id")
            .help("ids are literal routes; {field} interpolation is not allowed here")
            .build());
    }
    Ok(())
}

/// `"asset": "banner.png"` → Discord's `attachment://` form. Authors write a
/// name; the engine writes the URL. Raw `attachment://` payloads pass through
/// untouched and are collected by the same scan.
fn rewrite_asset_sugar(
    obj: &mut Map<String, Value>,
    type_val: i64,
    file: &str,
    src: &str,
    view_name: &str,
    path: &[String],
) -> Result<()> {
    if let Some(asset) = obj.remove("asset") {
        let loc = &crate::sub(path, "asset");
        let Some(name) = asset.as_str() else {
            return Err(Error::manifest(file, src)
                .at_path(loc)
                .message(format!(
                    "view '{view_name}': asset must be a file name string"
                ))
                .label("invalid asset")
                .build());
        };
        let url = json!({ "url": format!("attachment://{name}") });
        match type_val {
            13 => {
                obj.insert("file".into(), url);
            }
            11 => {
                obj.insert("media".into(), url);
            }
            _ => {
                return Err(Error::manifest(file, src)
                    .at_path(loc)
                    .message(format!(
                        "view '{view_name}': 'asset' belongs on a file or thumbnail component"
                    ))
                    .label("misplaced")
                    .help("media_gallery takes 'asset' on each item instead")
                    .build());
            }
        }
    }
    if type_val == 12
        && let Some(Value::Array(items)) = obj.get_mut("items")
    {
        for (i, item) in items.iter_mut().enumerate() {
            let Some(io) = item.as_object_mut() else {
                continue;
            };
            if let Some(asset) = io.remove("asset") {
                let Some(name) = asset.as_str() else {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&crate::sub(path, "items"), i.to_string()))
                        .message(format!(
                            "view '{view_name}': gallery asset must be a string"
                        ))
                        .label("invalid asset")
                        .build());
                };
                io.insert(
                    "media".into(),
                    json!({ "url": format!("attachment://{name}") }),
                );
            }
        }
    }
    Ok(())
}

/// Every `attachment://name` in the tree, sugar or raw, in first-seen order.
fn collect_attachment_refs(node: &Value, path: &[String], out: &mut Vec<(String, Vec<String>)>) {
    const MARK: &str = "attachment://";
    match node {
        Value::String(s) => {
            let mut rest = s.as_str();
            while let Some(at) = rest.find(MARK) {
                rest = &rest[at + MARK.len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| !c.is_whitespace() && *c != '"' && *c != ')')
                    .collect();
                if !name.is_empty() && !out.iter().any(|(n, _)| n == &name) {
                    out.push((name, path.to_vec()));
                }
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                collect_attachment_refs(v, &crate::sub(path, k.clone()), out)
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                collect_attachment_refs(v, &crate::sub(path, i.to_string()), out)
            }
        }
        _ => {}
    }
}


#[cfg(test)]
mod unicode_id_tests {
    use super::validate_component_id;

    #[test]
    fn emoji_sequences_are_single_identifier_characters() {
        assert!(validate_component_id("🎟️💰✨", "component", "view.json", "{}", &[]).is_ok());
        assert!(validate_component_id("👨‍👩‍👧‍👦ab", "component", "view.json", "{}", &[]).is_ok());
    }

    #[test]
    fn control_characters_and_wrong_grapheme_counts_are_rejected() {
        assert!(validate_component_id("ab", "component", "view.json", "{}", &[]).is_err());
        assert!(validate_component_id("a\nb", "component", "view.json", "{}", &[]).is_err());
    }
}
