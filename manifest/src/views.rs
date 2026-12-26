use diagnostics::{Error, Result};

use serde_json::{Map, Value, json};
use std::collections::HashMap;

use crate::types::{
    Asset, ComponentRoute, TransformedView, accent_color_to_int, button_style_to_int,
    component_type_to_int, input_style_to_int, spacing_to_int,
};

// ── Type mappings (Rule 1) ──────────────────────────────────────────

// ── The transformation ──────────────────────────────────────────────

/// Validates and transforms the view object returned by `declare::view`.
/// This is the single entry point called from build_routes.
pub fn transform_view(
    view_name: &str,
    view_id: &str,
    file: &str,
    src: &str,
    _system_name: &str,
    assets: &HashMap<String, Asset>,
) -> Result<TransformedView> {
    database::apis::validate_identifier(view_id).map_err(|message| {
        Error::manifest(file, src)
            .at(&[])
            .message(format!(
                "view '{view_name}' has an invalid Distime ID: {message}"
            ))
            .label("invalid id")
            .help("every Distime ID contains exactly 3 Unicode scalar values")
            .build()
    })?;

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
                        "modal view '{view_name}' needs an id (exactly 3 Unicode scalar values)"
                    ))
                    .label("missing id")
                    .help("pick 3 creative characters: \"tkt\", \"🎫\", \"bän\" — anything goes")
                    .build());
            }
        };
        let middleware_value = obj.remove("middleware");
        let middleware = crate::parsers::parse_route_middleware(middleware_value.as_ref())
            .map_err(|message| {
                Error::manifest(file, src)
                    .at(&["middleware"])
                    .message(format!(
                        "modal view '{view_name}' has invalid middleware: {message}"
                    ))
                    .label("invalid middleware")
                    .help("wrap the configuration with fn::distime::declare::middleware({ ... })")
                    .build()
            })?;
        if middleware.defer == Some(crate::types::Defer::Update) {
            return Err(Error::manifest(file, src)
                .at(&["middleware", "defer"])
                .message("modal middleware cannot use defer: update")
                .label("invalid defer mode")
                .help("a modal submission must use ephemeral or public defer; update defer is only valid for message-component handlers")
                .build());
        }
        reject_retired_execution_fields(obj, file, src, &[])?;
        modal_route = Some((modal_id.clone(), ComponentRoute { middleware }));
        // Remove `id` from payload for modals (it's in modal_route now)
        obj.remove("id");
        // Remove `type` for modals (it's not a Discord component type)
        obj.remove("type");
    } else {
        // A normal view is a layout; attach middleware to each interactive
        // component rather than to the view as a whole.
        reject_retired_execution_fields(obj, file, src, &[])?;
    }

    // Walk the component tree: harvest routes, replace types
    let mut component_routes = HashMap::new();
    if let Some(components) = obj.get_mut("components") {
        walk_and_transform(
            components,
            &mut component_routes,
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
                    "view '{view_name}' references asset '{name}' but assets/{name} does not exist"
                ))
                .label("missing asset")
                .help("add the file to assets/, or fix the name")
                .build());
        }
        required_assets.push(name);
    }

    Ok(TransformedView {
        id: view_id.to_owned(),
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
                            .help("every button and select needs a routing id of exactly 3 Unicode scalar values")
                            .build());
                    }
                }

                let middleware_value = obj.remove("middleware");
                let middleware = crate::parsers::parse_route_middleware(middleware_value.as_ref())
                    .map_err(|message| {
                        Error::manifest(file, src)
                            .at_path(&crate::sub(path, "middleware"))
                            .message(format!("component middleware is invalid: {message}"))
                            .label("invalid middleware")
                            .help("wrap the configuration with fn::distime::declare::middleware({ ... })")
                            .build()
                    })?;
                reject_retired_execution_fields(obj, file, src, path)?;

                // Register the route
                if let Some(id) = obj.get("id").and_then(Value::as_str).map(String::from) {
                    if routes.contains_key(&id) {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(path, "id"))
                            .message(format!(
                                "component id '{id}' is used twice in view '{view_name}'"
                            ))
                            .label("duplicate id")
                            .help("pick a different 3-scalar ID")
                            .build());
                    }
                    routes.insert(id, ComponentRoute { middleware });
                }
            } else {
                reject_retired_execution_fields(obj, file, src, path)?;
            }

            if let Some(components) = obj.get_mut("components") {
                walk_and_transform(
                    components,
                    routes,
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

// ── Execution syntax guard ─────────────────────────────────────────

fn reject_retired_execution_fields(
    obj: &Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<()> {
    for key in [
        "steps",
        "params",
        "defer",
        "cooldown",
        "owner_only",
        "limit",
        "ttl",
        "middleware",
    ] {
        if obj.contains_key(key) {
            return Err(Error::manifest(file, src)
                .at_path(&crate::sub(path, key))
                .message(format!("'{key}' is no longer view execution syntax"))
                .label("retired pipeline syntax")
                .help("put route behavior inside a typed middleware value on the interactive component or modal declaration")
                .build());
        }
    }
    Ok(())
}

/// Validates a globally unique three-scalar Distime ID used by a component or modal.
fn validate_component_id(
    id: &str,
    what: &str,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<()> {
    let loc = &crate::sub(path, "id");
    database::apis::validate_identifier(id).map_err(|message| {
        Error::manifest(file, src)
            .at_path(loc)
            .message(format!("{what}: {message}"))
            .label("invalid id")
            .help("use exactly 3 Unicode scalar values; do not count UTF-8 bytes or visible grapheme clusters")
            .build()
    })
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
    fn counts_unicode_scalar_values_not_grapheme_clusters() {
        assert!(validate_component_id("🦊a!", "component", "views/shop.surql", "{}", &[]).is_ok());
        assert!(
            validate_component_id("e\u{301}x", "component", "views/shop.surql", "{}", &[]).is_ok()
        );
        assert!(
            validate_component_id("🎟️💰✨", "component", "views/shop.surql", "{}", &[]).is_err()
        );
        assert!(validate_component_id("👨‍👩‍👧‍👦", "component", "views/shop.surql", "{}", &[]).is_err());
    }

    #[test]
    fn reserved_characters_and_wrong_scalar_counts_are_rejected() {
        for id in ["ab", "abcd", "a/b", "a:b", "a\nb"] {
            assert!(validate_component_id(id, "component", "views/shop.surql", "{}", &[]).is_err());
        }
    }
}

#[cfg(test)]
mod route_middleware_tests {
    use super::transform_view;
    use serde_json::{Value, json};
    use std::collections::HashMap;

    fn middleware(spec: Value) -> Value {
        json!({ "$distime": "middleware", "spec": spec })
    }

    #[test]
    fn component_middleware_is_typed_and_removed_from_discord_payload() {
        let transformed = transform_view(
            "shop",
            "vw1",
            "views/shop.surql",
            &json!({
                "type": "container",
                "components": [{
                    "type": "button",
                    "style": "primary",
                    "label": "Refresh",
                    "id": "rfr",
                    "middleware": middleware(json!({
                        "defer": "update",
                        "limit": 2,
                        "ttl": 300,
                        "params": {
                            "page": { "type": "integer", "default": 1, "min": 1 }
                        }
                    }))
                }]
            })
            .to_string(),
            "app",
            &HashMap::new(),
        )
        .expect("component middleware should transform");

        let route = &transformed.component_routes["rfr"];
        assert_eq!(route.middleware.defer, Some(crate::types::Defer::Update));
        assert_eq!(route.middleware.limit, Some(2));
        assert_eq!(route.middleware.ttl_secs, Some(300));
        assert_eq!(route.middleware.params.len(), 1);
        assert!(
            transformed.payload["components"][0]
                .get("middleware")
                .is_none(),
            "Distime middleware must not leak into the Discord payload"
        );
    }

    #[test]
    fn modal_middleware_is_attached_to_the_modal_route() {
        let transformed = transform_view(
            "confirm",
            "vw1",
            "views/confirm.surql",
            &json!({
                "type": "modal",
                "id": "mdl",
                "title": "Confirm",
                "middleware": middleware(json!({
                    "defer": "ephemeral",
                    "limit": 1,
                    "ttl": 600
                })),
                "components": []
            })
            .to_string(),
            "app",
            &HashMap::new(),
        )
        .expect("modal middleware should transform");

        let (_, route) = transformed.modal_route.expect("modal route should exist");
        assert_eq!(route.middleware.defer, Some(crate::types::Defer::Ephemeral));
        assert_eq!(route.middleware.limit, Some(1));
        assert_eq!(route.middleware.ttl_secs, Some(600));
    }

    #[test]
    fn modal_middleware_rejects_update_defer() {
        let error = transform_view(
            "confirm",
            "vw1",
            "views/confirm.surql",
            &json!({
                "type": "modal",
                "id": "mdl",
                "title": "Confirm",
                "middleware": middleware(json!({ "defer": "update" })),
                "components": []
            })
            .to_string(),
            "app",
            &HashMap::new(),
        )
        .expect_err("modal submissions cannot use message-update defer");
        assert!(error.to_string().contains("cannot use defer: update"));
    }

    #[test]
    fn regular_view_cannot_own_route_middleware() {
        let error = transform_view(
            "shop",
            "vw1",
            "views/shop.surql",
            &json!({
                "type": "container",
                "middleware": middleware(json!({ "defer": "ephemeral" })),
                "components": []
            })
            .to_string(),
            "app",
            &HashMap::new(),
        )
        .expect_err("layout-only view root cannot own interaction middleware");
        assert!(
            error
                .to_string()
                .contains("no longer view execution syntax")
        );
    }
}
