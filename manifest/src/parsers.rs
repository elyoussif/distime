use std::{collections::HashMap, str::FromStr};

use diagnostics::{Error, Result};
use serde_json::{Map, Value};

use crate::types::{ParamKind, ParamSchema};

/// Parse the tagged value produced by fn::distime::declare::middleware.
///
/// The tag distinguishes the helper's value shape; Rust still validates every
/// field so forged or malformed wrappers cannot bypass compile-time checks.
pub fn parse_route_middleware(
    value: Option<&Value>,
) -> std::result::Result<crate::types::RouteMiddleware, String> {
    let Some(value) = value else {
        return Ok(crate::types::RouteMiddleware::default());
    };
    let Some(wrapper) = value.as_object() else {
        return Err(
            "middleware must be created with fn::distime::declare::middleware({ ... })".into(),
        );
    };
    if wrapper.len() != 2
        || wrapper.get("$distime").and_then(Value::as_str) != Some("middleware")
        || !wrapper.contains_key("spec")
    {
        return Err(
            "middleware must be created with fn::distime::declare::middleware({ ... })".into(),
        );
    }
    let Some(spec) = wrapper.get("spec").and_then(Value::as_object) else {
        return Err("typed middleware helper returned a non-object spec".into());
    };
    const ALLOWED: &[&str] = &["defer", "cooldown", "limit", "ttl", "params"];
    for key in spec.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            return Err(format!("unknown middleware field '{key}'"));
        }
    }

    let defer = match spec.get("defer") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(match value.as_str() {
            "ephemeral" => crate::types::Defer::Ephemeral,
            "public" => crate::types::Defer::Public,
            "update" => crate::types::Defer::Update,
            _ => {
                return Err(format!(
                    "defer must be ephemeral, public, or update; got '{value}'"
                ));
            }
        }),
        Some(_) => return Err("defer must be a string".into()),
    };

    let cooldown = match spec.get("cooldown") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let parsed: crate::types::CooldownDef =
                serde_json::from_value(value.clone()).map_err(|error| {
                    format!("cooldown must contain mode and positive time: {error}")
                })?;
            if parsed.time == 0 {
                return Err("cooldown time must be positive".into());
            }
            Some(parsed)
        }
    };

    let limit = match spec.get("limit") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64() {
            Some(value) if value > 0 => Some(value),
            _ => return Err("limit must be a positive integer".into()),
        },
    };

    let ttl_secs = match spec.get("ttl") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_i64() {
            Some(value) if value > 0 => Some(value),
            _ => return Err("ttl must be a positive number of seconds".into()),
        },
    };

    let mut params = HashMap::new();
    if let Some(value) = spec.get("params") {
        let Some(values) = value.as_object() else {
            return Err("params must be an object of named parameter schemas".into());
        };
        for (name, value) in values {
            let Some(schema) = value.as_object() else {
                return Err(format!("param '{name}' must be an object"));
            };
            let schema =
                parse_param_schema(schema).map_err(|error| format!("param '{name}': {error}"))?;
            params.insert(name.clone(), schema);
        }
    }

    Ok(crate::types::RouteMiddleware {
        defer,
        cooldown,
        limit,
        ttl_secs,
        params,
    })
}

pub fn parse_job_meta(
    name: &str,
    meta: &Value,
    file: &std::path::Path,
    src: &str,
    span: (usize, usize),
) -> Result<(Option<cron::Schedule>, HashMap<String, ParamSchema>)> {
    let Some(object) = meta.as_object() else {
        if meta.is_null() {
            return Ok((None, HashMap::new()));
        }
        return Err(Error::source(
            file,
            src,
            span,
            format!("job '{name}' declaration spec must be an object"),
            r#"return declare::job({ id: "...", cron: NONE or a five-field expression, params: { ... } })"#,
        ));
    };

    if let Some(params) = object.get("params")
        && !params.is_object()
    {
        return Err(Error::source(
            file,
            src,
            span,
            format!("job '{name}' params must be an object"),
            "declare params as an object of named parameter schemas",
        ));
    }

    let schedule = match object.get("cron") {
        None | Some(Value::Null) => None,
        Some(Value::String(expression)) => {
            let fields = expression.split_whitespace().count();
            if fields != 5 {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!("job '{name}' cron has {fields} field(s); Distime expects exactly 5"),
                    "use minute hour day month weekday, for example */5 * * * *",
                ));
            }

            let normalized = format!("0 {expression}");
            let schedule = cron::Schedule::from_str(&normalized).map_err(|error| {
                Error::source(
                    file,
                    src,
                    span,
                    format!("job '{name}' cron is invalid: {error}"),
                    "use a valid 5-field cron expression",
                )
            })?;

            if schedule.upcoming(chrono::Utc).next().is_none() {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!("job '{name}' cron parses but will never fire"),
                    "check day/month combinations; for example, February 30 never exists",
                ));
            }
            Some(schedule)
        }
        Some(_) => {
            return Err(Error::source(
                file,
                src,
                span,
                format!("job '{name}' cron must be a string"),
                "use a valid 5-field cron expression or set cron: NONE for a one-shot job",
            ));
        }
    };

    let params = parse_params(object, "jobs".into(), name.to_string()).map_err(|error| {
        Error::source(
            file,
            src,
            span,
            format!("job '{name}' has an invalid params contract: {error}"),
            "each parameter needs a supported type and any default must satisfy its schema",
        )
    })?;

    if schedule.is_some() {
        for (param_name, schema) in &params {
            if schema.default.is_none() {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!(
                        "recurring job '{name}' declares param '{param_name}' without a default"
                    ),
                    "give the parameter a default, or remove cron to make this a one-shot job",
                ));
            }
        }
    }

    Ok((schedule, params))
}

pub fn parse_params(
    structure: &Map<String, Value>,
    section: String,
    holder: String,
) -> std::result::Result<HashMap<String, ParamSchema>, String> {
    let Some(Value::Object(params)) = structure.get("params") else {
        return Ok(HashMap::new());
    };
    let mut registry: HashMap<String, ParamSchema> = HashMap::new();
    for (name, entry) in params {
        let Value::Object(entry) = entry else {
            return Err(format!(
                "{section}.{holder}.params.{name} must be an object"
            ));
        };
        let schema = parse_param_schema(entry)
            .map_err(|e| format!("[{section}.{holder}.params.{name}] {e}"))?;
        registry.insert(name.clone(), schema);
    }
    Ok(registry)
}

pub fn parse_param_schema(entry: &Map<String, Value>) -> std::result::Result<ParamSchema, String> {
    let Some(kind) = entry.get("type").and_then(Value::as_str) else {
        return Err("is missing 'type'".into());
    };
    let kind = match kind {
        "string" => ParamKind::String,
        "integer" | "int" => ParamKind::Integer,
        "number" | "float" => ParamKind::Number,
        "boolean" | "bool" => ParamKind::Boolean,
        other => return Err(format!("has unknown type {other:?}")),
    };
    let min = entry.get("min").and_then(crate::json_f64);
    let max = entry.get("max").and_then(crate::json_f64);
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(format!("min ({min}) is greater than max ({max})"));
    }
    let schema = ParamSchema {
        kind,
        default: entry.get("default").cloned(),
        min,
        max,
    };
    if let Some(default) = &schema.default {
        crate::params::validate_param("default", &schema, default)
            .map_err(|e| format!("default {e}"))?;
    }
    Ok(schema)
}

#[cfg(test)]
mod route_middleware_tests {
    use super::parse_route_middleware;
    use serde_json::json;

    fn tagged(spec: serde_json::Value) -> serde_json::Value {
        json!({
            "$distime": "middleware",
            "spec": spec
        })
    }

    #[test]
    fn parses_typed_route_middleware() {
        let middleware = tagged(json!({
            "defer": "ephemeral",
            "cooldown": { "mode": "user", "time": 15 },
            "limit": 2,
            "ttl": 3600,
            "params": {
                "page": { "type": "integer", "default": 1, "min": 1 }
            }
        }));
        let parsed =
            parse_route_middleware(Some(&middleware)).expect("valid typed middleware should parse");
        assert_eq!(parsed.defer, Some(crate::types::Defer::Ephemeral));
        assert_eq!(parsed.cooldown.expect("cooldown should exist").time, 15);
        assert_eq!(parsed.limit, Some(2));
        assert_eq!(parsed.ttl_secs, Some(3600));
        assert_eq!(parsed.params.len(), 1);
    }

    #[test]
    fn defaults_missing_middleware_and_optional_fields() {
        assert!(parse_route_middleware(None).unwrap().defer.is_none());
        let parsed = parse_route_middleware(Some(&tagged(json!({}))))
            .expect("an empty typed middleware block is valid");
        assert!(parsed.cooldown.is_none());
        assert!(parsed.params.is_empty());
    }

    #[test]
    fn rejects_untyped_unknown_and_invalid_middleware_values() {
        assert!(parse_route_middleware(Some(&json!({ "defer": "ephemeral" }))).is_err());
        assert!(parse_route_middleware(Some(&tagged(json!({ "unknown": true })))).is_err());
        assert!(parse_route_middleware(Some(&tagged(json!({ "limit": 0 })))).is_err());
        assert!(parse_route_middleware(Some(&tagged(json!({ "ttl": -1 })))).is_err());
        assert!(
            parse_route_middleware(Some(&tagged(json!({
                "cooldown": { "mode": "user", "time": 0 }
            }))))
            .is_err()
        );
        assert!(
            parse_route_middleware(Some(&tagged(json!({
                "params": { "page": { "type": "integer", "default": "one" } }
            }))))
            .is_err()
        );
    }
}

#[cfg(test)]
mod api_job_meta_tests {
    use super::parse_job_meta;
    use serde_json::Value;

    fn metadata(source: &str) -> Value {
        serde_json::from_str(source).expect("test metadata should be valid JSON")
    }

    #[test]
    fn recurring_job_metadata_parses_schedule_and_params() {
        let meta = metadata(
            r#"{
                "cron": "*/5 * * * *",
                "params": {
                    "market": { "type": "string", "default": "general" }
                }
            }"#,
        );
        let result = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            "DEFINE API \"/job\";",
            (0, 1),
        );
        let (schedule, params) = result.expect("valid recurring job metadata should parse");
        assert!(schedule.is_some());
        assert_eq!(params.len(), 1);
        assert_eq!(
            params["market"].default,
            Some(Value::String("general".into()))
        );
    }

    #[test]
    fn one_shot_job_can_require_parameters() {
        let meta = metadata(
            r#"{
                "params": {
                    "market": { "type": "string" }
                }
            }"#,
        );
        let result = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            "DEFINE API \"/job\";",
            (0, 1),
        );
        let (schedule, params) = result.expect("one-shot job metadata should parse");
        assert!(schedule.is_none());
        assert!(params["market"].default.is_none());
    }

    #[test]
    fn invalid_job_metadata_uses_the_supplied_declaration_span() {
        let meta = metadata(r#"{ "cron": "not-a-cron" }"#);
        let source = "RETURN fn::distime::declare::job({ id: 'job' });";
        let error = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            source,
            (7, 27),
        )
        .expect_err("an invalid cron expression should fail validation");

        match error {
            diagnostics::Error::Manifest(source_error) => {
                assert_eq!(source_error.span.offset(), 7);
            }
            other => panic!("expected a source-backed job diagnostic, got {other:?}"),
        }
    }

    #[test]
    fn recurring_job_rejects_parameters_without_defaults() {
        let meta = metadata(
            r#"{
                "cron": "0 * * * *",
                "params": { "market": { "type": "string" } }
            }"#,
        );
        assert!(
            parse_job_meta(
                "schedule_date",
                &meta,
                std::path::Path::new("jobs/schedule_date.surql"),
                "DEFINE API \"/job\";",
                (0, 1),
            )
            .is_err()
        );
    }
}
