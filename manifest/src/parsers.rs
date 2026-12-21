use std::{collections::HashMap, str::FromStr};

use diagnostics::{Error, Result, suggest};
use serde_json::{Map, Value};

use crate::{
    intents::event_intents,
    types::{
        CooldownDef, CooldownMode, Defer, EventRoute, JobRoute, ParamKind, ParamSchema, StepRef,
    },
};

pub fn parse_defer_mode(
    value: &Value,
    allow_update: bool,
    file: &str,
    src: &str,
    seg: &[&str],
) -> Result<Option<Defer>> {
    let Value::String(mode) = value else {
        return Err(Error::manifest(file, src)
            .at(seg)
            .message("defer must be a string")
            .label("invalid defer")
            .help("one of: \"ephemeral\", \"public\", \"update\" (components only)")
            .build());
    };
    match (mode.as_str(), allow_update) {
        ("ephemeral", _) => Ok(Some(Defer::Ephemeral)),
        ("public", _) => Ok(Some(Defer::Public)),
        ("update", true) => Ok(Some(Defer::Update)),
        ("update", false) => Err(Error::manifest(file, src)
            .at(seg)
            .message("modals cannot use \"defer\": \"update\"")
            .label("invalid defer")
            .help(
                "use \"ephemeral\" or \"public\"; \
            if the modal came from a component, \
            return a message from the modal's handler instead",
            )
            .build()),
        (other, _) => Err(Error::manifest(file, src)
            .at(seg)
            .message(format!("defer '{other}' is not a mode"))
            .label("invalid defer")
            .help("one of: \"ephemeral\", \"public\", \"update\" (components only)")
            .build()),
    }
}

pub fn parse_event(name: &str, steps: Vec<StepRef>, file: &str, src: &str) -> Result<EventRoute> {
    if event_intents(name).is_none() {
        return Err(Error::manifest(file, src)
            .at(&[(name)])
            .message(format!("unknown gateway event '{name}'"))
            .label("unknown event")
            .help("expected a Discord gateway event name, e.g. message_create, guild_member_add")
            .build());
    }
    if steps.is_empty() {
        return Err(Error::manifest(file, src)
            .at(&[(name)])
            .message(format!("event '{name}' declares no steps"))
            .label("missing steps")
            .help(r#"declare "steps": [{ "name": "..." }]"#)
            .build());
    }
    Ok(EventRoute {
        name: name.to_string(),
        steps,
    })
}

pub fn parse_job(
    name: &str,
    steps: Vec<StepRef>,
    file: &str,
    src: &str,
    object: &Map<String, Value>,
) -> Result<JobRoute> {
    for key in object.keys() {
        if !matches!(key.as_str(), "cron" | "steps" | "params") {
            let help = suggest(key.as_str(), &["cron", "steps", "params"])
                .map(|s| format!("did you mean '{s}'?"))
                .unwrap_or_else(|| "check the spelling".into());
            return Err(Error::manifest(file, src)
                .at(&[(name), (key)])
                .message(format!("unknown job option '{key}'"))
                .label("unknown key")
                .help(help)
                .build());
        }
    }
    // No cron = one-shot template: it never fires on its own; instances
    // get registered at runtime via `RETURN { schedule: ... }`.
    let schedule = match object.get("cron") {
        None => None,
        Some(Value::String(text)) => Some(parse_cron(name, text, file, src)?),
        Some(_) => {
            return Err(Error::manifest(file, src)
                .at(&[(name), ("cron")])
                .message("cron must be a string")
                .label("invalid cron")
                .build());
        }
    };
    let params = parse_params(object, "jobs".into(), name.to_string()).map_err(|e| {
        Error::manifest(file, src)
            .at(&[(name), ("params")])
            .message(format!("job '{name}': {e}"))
            .label("invalid params")
            .build()
    })?;
    // A recurring fire has no caller to provide params: anything without a
    // default could never be satisfied, so reject it at load time.
    if schedule.is_some() {
        for (pname, schema) in &params {
            if schema.default.is_none() {
                return Err(Error::manifest(file, src)
                    .at(&[(name), ("params"), (pname)])
                    .message(format!(
                        "recurring job '{name}' declares param '{pname}' without a default"
                    ))
                    .label("missing default")
                    .help("give it a default, or drop \"cron\" to make this a one-shot template")
                    .build());
            }
        }
    }
    Ok(JobRoute {
        steps,
        schedule,
        params,
    })
}

/// distime speaks 5-field cron (minute granularity): it normalizes to the
/// 6-field form the parser wants and validates at LOAD time, so a bad
/// schedule is a boot error with a span, never a silent first-tick failure.
fn parse_cron(name: &str, text: &str, file: &str, src: &str) -> Result<cron::Schedule> {
    let fields = text.split_whitespace().count();
    if fields != 5 {
        return Err(Error::manifest(file, src)
            .at(&[(name), ("cron")])
            .message(format!(
                "job '{name}' cron has {fields} field(s) -- distime speaks exactly 5"
            ))
            .label("invalid cron")
            .help("\"minute hour day month weekday\", e.g. \"*/5 * * * *\"")
            .build());
    }
    let normalized = format!("0 {text}");

    let schedule = cron::Schedule::from_str(&normalized).map_err(|e| {
        Error::manifest(file, src)
            .at(&[name, "cron"])
            .message(format!("job '{name}' cron is invalid: {e}"))
            .label("invalid cron")
            .help("standard 5-field cron, e.g. \"0 9 * * *\" for daily at 9:00")
            .build()
    })?;

    if schedule.upcoming(chrono::Utc).next().is_none() {
        return Err(Error::manifest(file, src)
            .at(&[name, "cron"])
            .message(format!("job '{name}' cron parses but will never fire"))
            .label("impossible schedule")
            .help("check day/month combinations, e.g. Feb 30 never exists")
            .build());
    }
    Ok(schedule)
}

/// Parse scheduler metadata stored in an API's JSON COMMENT.
///
/// This is intentionally separate from `parse_job`: jobs.json is the legacy
/// route declaration, while API-backed jobs keep their schedule and parameter
/// contract beside the DEFINE API that they invoke.
pub fn parse_job_meta(
    name: &str,
    meta: &Value,
    file: &str,
    src: &str,
    span: (usize, usize),
) -> Result<(Option<cron::Schedule>, HashMap<String, ParamSchema>)> {
    let Some(object) = meta.as_object() else {
        if meta.is_null() {
            return Ok((None, HashMap::new()));
        }
        return Err(Error::source(
            std::path::Path::new(file),
            src,
            span,
            format!("job '{name}' metadata must be a JSON object"),
            "put scheduler metadata in a JSON object inside the API COMMENT",
        ));
    };

    if let Some(params) = object.get("params")
        && !params.is_object()
    {
        return Err(Error::source(
            std::path::Path::new(file),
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
                    std::path::Path::new(file),
                    src,
                    span,
                    format!(
                        "job '{name}' cron has {fields} field(s); Distime expects exactly 5"
                    ),
                    "use minute hour day month weekday, for example */5 * * * *",
                ));
            }

            let normalized = format!("0 {expression}");
            let schedule = cron::Schedule::from_str(&normalized).map_err(|error| {
                Error::source(
                    std::path::Path::new(file),
                    src,
                    span,
                    format!("job '{name}' cron is invalid: {error}"),
                    "use a valid 5-field cron expression",
                )
            })?;

            if schedule.upcoming(chrono::Utc).next().is_none() {
                return Err(Error::source(
                    std::path::Path::new(file),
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
                std::path::Path::new(file),
                src,
                span,
                format!("job '{name}' cron must be a string"),
                "use a valid 5-field cron expression or omit cron for a one-shot job",
            ));
        }
    };

    let params = parse_params(object, "jobs".into(), name.to_string()).map_err(|error| {
        Error::source(
            std::path::Path::new(file),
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
                    std::path::Path::new(file),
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

pub fn parse_steps(
    system_name: &str,
    value: Option<&Value>,
    file: &str,
    src: &str,
    base: &[String],
) -> Result<Vec<StepRef>> {
    let Some(Value::Array(list)) = value else {
        return Ok(Vec::new());
    };
    let steps_path = crate::sub(base, "steps");
    let mut out = Vec::new();
    for (i, entry) in list.iter().enumerate() {
        let here = crate::sub(&steps_path, i.to_string());
        let at = |seg: &str| -> Vec<String> { crate::sub(&here, seg) };
        let Value::Object(step) = entry else {
            return Err(Error::manifest(file, src)
                .at_path(&here)
                .message("each step entry must be an object")
                .label("invalid step")
                .build());
        };
        for key in step.keys() {
            if !matches!(key.as_str(), "name" | "system" | "params" | "finally") {
                let help = suggest(key.as_str(), &["name", "system", "params", "finally"])
                    .map(|s| format!("did you mean '{s}'?"))
                    .unwrap_or_else(|| "check the spelling".into());

                return Err(Error::manifest(file, src)
                    .at_path(&at(key))
                    .message(format!("unknown step option '{key}'"))
                    .label("unknown key")
                    .help(help)
                    .build());
            }
        }
        let name = step.get("name").and_then(Value::as_str).ok_or_else(|| {
            Error::manifest(file, src)
                .at_path(&at("name"))
                .message("a step needs a 'name' pointing at a handler")
                .label("missing name")
                .build()
        })?;
        if !database::functions::is_fn_name(name) || name.contains("::") {
            return Err(Error::manifest(file, src)
                .at_path(&at("name"))
                .message(format!("step name '{name}' is not a function name"))
                .label("invalid name")
                .help("lowercase letters, numbers and '_' — no hyphens; the pub:: prefix is implied by the \"system\" key")
                .build());
        }
        let target = match step.get("system") {
            None => None,
            Some(Value::String(s)) => {
                if s == system_name {
                    return Err(Error::manifest(file, src)
                        .at_path(&at("system"))
                        .message(format!(
                            "step '{name}' targets its own system -- drop the 'system' key"
                        ))
                        .label("redundant")
                        .build());
                }
                Some(s.clone())
            }
            Some(_) => {
                return Err(Error::manifest(file, src)
                    .at_path(&at("system"))
                    .message("system must be a string naming the serving system")
                    .label("invalid system")
                    .build());
            }
        };

        let params = match step.get("params") {
            None => serde_json::Map::new(),
            Some(Value::Object(p)) => p.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Some(_) => {
                return Err(Error::manifest(file, src)
                    .at_path(&at("params"))
                    .message("params must be an object of static values")
                    .label("invalid params")
                    .build());
            }
        };

        let finally = match step.get("finally") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(Error::manifest(file, src)
                .at_path(&at("finally"))
                .message("finally must be a boolean (true/false)")
                .label("invalid finally")
                .help(
                    "mark a step \"finally\": true to run it after the normal flow, even on error",
                )
                .build()),
        };

        out.push(StepRef {
            name: name.to_string(),
            system: target,
            params,
            finally,
        });
    }
    Ok(out)
}

pub fn parse_cooldown_value(
    value: &Value,
    file: &str,
    src: &str,
    path: &[&str],
) -> Result<CooldownDef> {
    let Value::Object(cd) = value else {
        return Err(Error::manifest(file, src)
            .at(path)
            .message("cooldown must be an object")
            .label("invalid cooldown")
            .help("write it in this shape, { \"mode\": \"...\", \"time\": ... }")
            .build());
    };
    for key in cd.keys() {
        if !matches!(key.as_str(), "mode" | "time") {
            let help = suggest(key.as_str(), &["mode", "time"])
                .map(|s| format!("did you mean '{s}'?"))
                .unwrap_or_else(|| "check the spelling".into());

            return Err(Error::manifest(file, src)
                .at(&[path, &[key]].concat())
                .message(format!("unknown cooldown option '{key}'"))
                .label("unknown key")
                .help(help)
                .build());
        }
    }
    let mode_str = cd.get("mode").and_then(Value::as_str).ok_or_else(|| {
        Error::manifest(file, src)
            .at(&[path, &[("mode")]].concat())
            .message("cooldown is missing 'mode'")
            .label("missing")
            .help("one of: user, channel, guild")
            .build()
    })?;
    let mode = match mode_str {
        "user" => CooldownMode::User,
        "channel" => CooldownMode::Channel,
        "guild" => CooldownMode::Guild,
        other => {
            return Err(Error::manifest(file, src)
                .at(&[path, &[("mode")]].concat())
                .message(format!("unknown cooldown mode '{other}'"))
                .label("invalid mode")
                .help("one of: user, channel, guild")
                .build());
        }
    };
    let time = cd.get("time").and_then(Value::as_i64).ok_or_else(|| {
        Error::manifest(file, src)
            .at(&[path, &[("time")]].concat())
            .message("cooldown is missing 'time' (seconds)")
            .label("missing")
            .help("add something like \"time\": 120")
            .build()
    })?;
    if time <= 0 {
        return Err(Error::manifest(file, src)
            .at(&[path, &[("time")]].concat())
            .message(format!("cooldown time must be positive, got {time}"))
            .label("invalid time")
            .build());
    }
    Ok(CooldownDef {
        mode,
        time: time as u64,
    })
}

pub fn harvest_steps(
    system_name: &str,
    obj: &mut Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<Vec<StepRef>> {
    match obj.remove("steps") {
        None => Ok(Vec::new()),
        Some(v) => parse_steps(system_name, Some(&v), file, src, path),
    }
}

pub fn harvest_defer(
    obj: &mut Map<String, Value>,
    allow_update: bool,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<Option<Defer>> {
    let Some(v) = obj.remove("defer") else {
        return Ok(None);
    };
    let here = crate::sub(path, "defer");
    let refs: Vec<&str> = here.iter().map(String::as_str).collect();
    parse_defer_mode(&v, allow_update, file, src, &refs)
}

pub fn harvest_cooldown(
    obj: &mut Map<String, Value>,
    file: &str,
    src: &str,
    path: &[String],
) -> Result<Option<CooldownDef>> {
    let Some(v) = obj.remove("cooldown") else {
        return Ok(None);
    };
    let here = crate::sub(path, "cooldown");
    let refs: Vec<&str> = here.iter().map(String::as_str).collect();
    parse_cooldown_value(&v, file, src, &refs).map(Some)
}

/// One param descriptor: { type = "int", default = ..., min = ..., max = ... }.
/// The schema — no spans, every caller wraps errors with its own path.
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
            "refresh_prices",
            &meta,
            "systems/economy/api/jobs/refresh_prices.surql",
            "DEFINE API \"/economy/jobs/refresh_prices\";",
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
            "refresh_prices",
            &meta,
            "systems/economy/api/jobs/refresh_prices.surql",
            "DEFINE API \"/economy/jobs/refresh_prices\";",
            (0, 1),
        );
        let (schedule, params) = result.expect("one-shot job metadata should parse");
        assert!(schedule.is_none());
        assert!(params["market"].default.is_none());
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
                "refresh_prices",
                &meta,
                "systems/economy/api/jobs/refresh_prices.surql",
                "DEFINE API \"/economy/jobs/refresh_prices\";",
                (0, 1),
            )
            .is_err()
        );
    }
}

