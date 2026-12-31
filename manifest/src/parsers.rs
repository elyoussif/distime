use std::str::FromStr;

use diagnostics::{Error, Result};
use serde_json::Value;

/// Parse the tagged value produced by fn::distime::build::middleware.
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
            "middleware must be created with fn::distime::build::middleware({ ... })".into(),
        );
    };
    if wrapper.len() != 2
        || wrapper.get("$distime").and_then(Value::as_str) != Some("middleware")
        || !wrapper.contains_key("spec")
    {
        return Err(
            "middleware must be created with fn::distime::build::middleware({ ... })".into(),
        );
    }
    let Some(spec) = wrapper.get("spec").and_then(Value::as_object) else {
        return Err("typed middleware helper returned a non-object spec".into());
    };
    if spec.contains_key("params") {
        return Err(
            "middleware.params is no longer supported; define handler inputs with typed API path segments"
                .into(),
        );
    }
    const ALLOWED: &[&str] = &["defer", "cooldown", "limit", "ttl"];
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

    Ok(crate::types::RouteMiddleware {
        defer,
        cooldown,
        limit,
        ttl_secs,
    })
}

pub fn parse_job_meta(
    name: &str,
    meta: &Value,
    file: &std::path::Path,
    src: &str,
    span: (usize, usize),
) -> Result<(Option<cron::Schedule>, Vec<crate::types::JobCapability>)> {
    let Some(object) = meta.as_object() else {
        if meta.is_null() {
            return Ok((None, Vec::new()));
        }
        return Err(Error::source(
            file,
            src,
            span,
            format!("job '{name}' declaration spec must be an object"),
            r#"return build::job({ id: "...", cron: NONE or a five-field expression, capabilities: [...] })"#,
        ));
    };

    if object.contains_key("params") {
        return Err(Error::source(
            file,
            src,
            span,
            format!("job '{name}' still declares a duplicate params schema"),
            "remove params from build::job and define typed API path segments; supply concrete values when scheduling one-shot jobs",
        ));
    }
    for key in object.keys() {
        if !matches!(key.as_str(), "cron" | "capabilities") {
            return Err(Error::source(
                file,
                src,
                span,
                format!("job '{name}' has unknown declaration field '{key}'"),
                "job handler inputs come from typed API paths; host integrations must be named in the job's typed capabilities array",
            ));
        }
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

    let mut capabilities = Vec::new();
    if let Some(value) = object.get("capabilities") {
        let Some(values) = value.as_array() else {
            return Err(Error::source(
                file,
                src,
                span,
                format!("job '{name}' capabilities must be an array of supported capability names"),
                "use capabilities: ['discord.guild_invites.read'] or omit the field",
            ));
        };
        for capability in values {
            let Some(capability_name) = capability.as_str() else {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!("job '{name}' capability entries must be strings"),
                    "use the exact capability name 'discord.guild_invites.read'",
                ));
            };
            let Some(capability) = crate::types::JobCapability::parse(capability_name) else {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!(
                        "job '{name}' requests unsupported host capability '{capability_name}'"
                    ),
                    "only explicitly documented first-party capabilities are accepted; arbitrary HTTP access is not available",
                ));
            };
            if capabilities.contains(&capability) {
                return Err(Error::source(
                    file,
                    src,
                    span,
                    format!(
                        "job '{name}' declares host capability '{}' more than once",
                        capability.as_str()
                    ),
                    "declare each host capability once",
                ));
            }
            capabilities.push(capability);
        }
    }

    Ok((schedule, capabilities))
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
    fn parses_only_runtime_middleware_behaviour() {
        let middleware = tagged(json!({
            "defer": "ephemeral",
            "cooldown": { "mode": "user", "time": 15 },
            "limit": 2,
            "ttl": 3600
        }));
        let parsed =
            parse_route_middleware(Some(&middleware)).expect("valid typed middleware should parse");
        assert_eq!(parsed.defer, Some(crate::types::Defer::Ephemeral));
        assert_eq!(parsed.cooldown.expect("cooldown should exist").time, 15);
        assert_eq!(parsed.limit, Some(2));
        assert_eq!(parsed.ttl_secs, Some(3600));
    }

    #[test]
    fn defaults_missing_middleware_and_optional_fields() {
        assert!(parse_route_middleware(None).unwrap().defer.is_none());
        let parsed = parse_route_middleware(Some(&tagged(json!({}))))
            .expect("an empty typed middleware block is valid");
        assert!(parsed.cooldown.is_none());
    }

    #[test]
    fn rejects_untyped_unknown_invalid_and_legacy_parameter_fields() {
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
        let error = parse_route_middleware(Some(&tagged(json!({
            "params": { "page": { "type": "integer" } }
        }))))
        .expect_err("middleware must not define a second input schema");
        assert!(error.contains("typed API path segments"));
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
    fn recurring_job_metadata_parses_its_schedule_without_input_schema() {
        let meta = metadata(r#"{ "cron": "*/5 * * * *" }"#);
        let (schedule, capabilities) = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            "RETURN fn::distime::build::job({ id: 'job', cron: '*/5 * * * *' });",
            (0, 1),
        )
        .expect("valid recurring job metadata should parse");
        assert!(schedule.is_some());
        assert!(capabilities.is_empty());
    }

    #[test]
    fn invite_snapshot_capability_is_explicitly_parsed() {
        let meta = metadata(
            r#"{ "cron": "*/5 * * * *", "capabilities": ["discord.guild_invites.read"] }"#,
        );
        let (schedule, capabilities) = parse_job_meta(
            "invitation_watch_snapshot",
            &meta,
            std::path::Path::new("jobs/invitation_watch_snapshot.surql"),
            "RETURN fn::distime::build::job({ id: 'ivs', cron: '*/5 * * * *', capabilities: ['discord.guild_invites.read'] });",
            (0, 1),
        ).expect("the documented invitation snapshot capability should parse");
        assert!(schedule.is_some());
        assert_eq!(
            capabilities,
            vec![crate::types::JobCapability::DiscordGuildInvitesRead]
        );
    }

    #[test]
    fn unsupported_duplicate_and_malformed_job_capabilities_are_rejected() {
        for source in [
            r#"{ "capabilities": ["http.get"] }"#,
            r#"{ "capabilities": ["discord.guild_invites.read", "discord.guild_invites.read"] }"#,
            r#"{ "capabilities": "discord.guild_invites.read" }"#,
            r#"{ "capabilities": [42] }"#,
        ] {
            let meta = metadata(source);
            assert!(
                parse_job_meta(
                    "invitation_watch_snapshot",
                    &meta,
                    std::path::Path::new("jobs/invitation_watch_snapshot.surql"),
                    "RETURN fn::distime::build::job({ id: 'ivs' });",
                    (0, 1),
                )
                .is_err(),
                "invalid capability declaration should be rejected: {source}"
            );
        }
    }

    #[test]
    fn one_shot_job_has_no_cron_and_takes_values_when_scheduled() {
        let meta = metadata("{}");
        let (schedule, capabilities) = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            "RETURN fn::distime::build::job({ id: 'job' });",
            (0, 1),
        )
        .expect("one-shot job metadata should parse");
        assert!(schedule.is_none());
        assert!(capabilities.is_empty());
    }

    #[test]
    fn rejects_legacy_job_parameter_schemas_at_the_declaration() {
        let meta = metadata(r#"{ "params": { "market": { "type": "string" } } }"#);
        let error = parse_job_meta(
            "schedule_date",
            &meta,
            std::path::Path::new("jobs/schedule_date.surql"),
            "RETURN fn::distime::build::job({ id: 'job', params: { market: {} } });",
            (7, 27),
        )
        .expect_err("job parameters must come from typed API routes");
        assert!(error.to_string().contains("duplicate params schema"));
    }

    #[test]
    fn invalid_job_metadata_uses_the_supplied_declaration_span() {
        let meta = metadata(r#"{ "cron": "not-a-cron" }"#);
        let source = "RETURN fn::distime::build::job({ id: 'job' });";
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
}
