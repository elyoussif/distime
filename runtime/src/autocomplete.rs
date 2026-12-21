use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub struct AutocompleteChoice {
    pub name: String,
    pub value: Value,
}

pub async fn run_autocomplete(
    system_name: &str,
    db: &database::Connection,
    handler_name: &str,
    interaction: &Value,
    input: &str,
) -> diagnostics::Result<Vec<AutocompleteChoice>> {
    let ctx = json!({
        "kind": "autocomplete",
        "input": input,
        "user_id": interaction
            .pointer("/member/user/id")
            .or_else(|| interaction.pointer("/user/id")),
        "guild_id": interaction.get("guild_id"),
        "channel_id": interaction.get("channel_id"),
    });
    let value = database::call_function(db, system_name, handler_name, ctx).await?;
    let rows: Vec<Value> = match value {
        Value::Array(list) => list,
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let mut choices = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(label) = row.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = row.get("value") else {
            continue;
        };
        if !(value.is_string() || value.is_number()) {
            continue;
        }
        choices.push(AutocompleteChoice {
            name: label.to_string(),
            value: value.clone(),
        });
    }
    Ok(choices.into_iter().take(25).collect())
}
