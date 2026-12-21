use serde_json::{Map, Value};
use std::collections::HashMap;

use crate::types::{ParamKind, ParamSchema};

pub fn validate_param(name: &str, schema: &ParamSchema, value: &Value) -> Result<(), String> {
    let ok = match schema.kind {
        ParamKind::String => value.is_string(),
        ParamKind::Integer => value.is_i64() || value.is_u64(),
        ParamKind::Number => value.is_number(),
        ParamKind::Boolean => value.is_boolean(),
    };
    if !ok {
        return Err(format!("param '{name}' has the wrong type"));
    }
    if let (Some(min), Some(n)) = (schema.min, value.as_f64())
        && n < min
    {
        return Err(format!("param '{name}' must be at least {min}"));
    }
    if let (Some(max), Some(n)) = (schema.max, value.as_f64())
        && n > max
    {
        return Err(format!("param '{name}' must be at most {max}"));
    }
    Ok(())
}

pub fn bind_declared_params(
    system: &str,
    schema: &HashMap<String, ParamSchema>,
    raw: &Value,
) -> diagnostics::Result<Value> {
    use diagnostics::Error;

    let payload = raw.as_object().cloned().unwrap_or_default();
    let mut bound = Map::new();
    for (name, param) in schema {
        match payload.get(name) {
            Some(value) => {
                validate_param(name, param, value).map_err(|e| {
                    Error::outbound(system, "param binding", format!("outdated params: {e}"))
                })?;
                bound.insert(name.clone(), value.clone());
            }
            None => match &param.default {
                Some(default) => {
                    validate_param(name, param, default).map_err(|e| {
                        Error::outbound(
                            system,
                            "param binding",
                            format!("invalid default for '{name}': {e}"),
                        )
                    })?;
                    bound.insert(name.clone(), default.clone());
                }
                None => {
                    return Err(Error::outbound(
                        system,
                        "param binding",
                        format!("missing param '{name}' — re-run the command"),
                    ));
                }
            },
        }
    }
    Ok(Value::Object(bound))
}
