use serde_json::{Value, json};

use kernel::outcome::Response;
use kernel::registry::Lane;

#[derive(Debug, PartialEq)]
pub struct AutocompleteChoice {
    pub name: String,
    pub value: Value,
}

/// Invoke a declared autocomplete API inside its own bounded transaction.
/// The API can return either a direct array or { choices: [...] }.
pub async fn run_autocomplete(
    services: &crate::Services,
    system: &str,
    api_path: &str,
    interaction: &Value,
    input: &str,
) -> diagnostics::Result<Vec<AutocompleteChoice>> {
    let context = crate::context::interaction(
        json!({
            "kind": "autocomplete",
            "input": input,
            "resolved": interaction
                .pointer("/data/resolved")
                .cloned()
                .unwrap_or_else(|| json!({})),
        }),
        system,
        api_path,
        interaction,
    );
    let outcome = crate::invoke::run(
        services,
        Lane::Autocomplete,
        api_path,
        json!({ "interaction": interaction }),
        context,
    )
    .await?;

    let value = match outcome.response {
        Response::Data(value) | Response::Reply(value) => value,
        _ => return Ok(Vec::new()),
    };
    let rows = value
        .get("choices")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| value.as_array().cloned())
        .unwrap_or_default();

    let mut choices = Vec::with_capacity(rows.len().min(25));
    for row in rows {
        let Some(name) = row.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = row.get("value") else {
            continue;
        };
        if !(value.is_string() || value.is_number()) {
            continue;
        }
        choices.push(AutocompleteChoice {
            name: name.to_owned(),
            value: value.clone(),
        });
        if choices.len() == 25 {
            break;
        }
    }
    Ok(choices)
}
