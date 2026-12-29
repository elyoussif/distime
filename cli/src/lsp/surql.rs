use std::collections::BTreeSet;

use database::schema::Schema;
use tower_lsp_server::ls_types::*;

const KEYWORDS: &[(&str, &str)] = &[
    ("SELECT", "read rows"),
    ("CREATE", "insert a record"),
    ("UPDATE", "change matching records"),
    ("UPSERT", "insert or change"),
    ("DELETE", "remove records"),
    ("RELATE", "connect two records through a graph table"),
    ("RETURN", "the value distime takes from this handler"),
    ("LET", "bind a $variable"),
    ("IF", "conditional branch"),
    ("FOR", "loop over rows"),
    ("BEGIN TRANSACTION", "open a transaction"),
    ("COMMIT TRANSACTION", "commit"),
    ("CANCEL TRANSACTION", "roll back"),
    ("FROM", "source table"),
    ("WHERE", "filter"),
    ("SET", "assign fields"),
    ("ORDER BY", "sort"),
    ("GROUP BY", "aggregate"),
    ("LIMIT", "cap rows"),
    ("FETCH", "resolve record links"),
    ("time::now()", "current datetime"),
    ("type::record()", "build a record id"),
    ("count()", "row count"),
];

pub fn keywords() -> Vec<CompletionItem> {
    KEYWORDS
        .iter()
        .map(|(label, detail)| CompletionItem {
            label: (*label).to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            detail: Some((*detail).to_string()),
            ..Default::default()
        })
        .collect()
}

pub struct FnScope {
    pub name: String, // "greet" or "pub::get_balance"
    pub public: bool,
    pub args: Vec<(String, String)>, // (name, type) from the signature
    pub body_start: usize,
    pub body_end: usize,
}

fn skip_sql_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

fn skip_sql_comment(bytes: &[u8], start: usize) -> Option<usize> {
    let first = bytes.get(start).copied();
    let second = bytes.get(start + 1).copied();
    if (first == Some(b'-') && second == Some(b'-')) || first == Some(b'#') {
        let mut index = start;
        while index < bytes.len() && bytes[index] != b'\n' {
            index += 1;
        }
        return Some(index);
    }
    if first == Some(b'/') && second == Some(b'*') {
        let mut index = start + 2;
        while index + 1 < bytes.len() {
            if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                return Some(index + 2);
            }
            index += 1;
        }
        return Some(bytes.len());
    }
    None
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index);
            continue;
        }
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn matching_parenthesis(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index);
            continue;
        }
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn find_sql_sequence(text: &str, start: usize, sequence: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let needle = sequence.as_bytes();
    let mut index = start.min(bytes.len());
    while index + needle.len() <= bytes.len() {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index);
            continue;
        }
        if bytes[index..].starts_with(needle) {
            return Some(index);
        }
        index += 1;
    }
    None
}

pub fn functions(text: &str) -> Vec<FnScope> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut cursor = 0usize;

    while let Some(start) = find_sql_keyword(text, cursor, "DEFINE") {
        let after_define = skip_sql_trivia(bytes, start + "DEFINE".len());
        if !sql_keyword_at(bytes, after_define, "FUNCTION") {
            cursor = start + "DEFINE".len();
            continue;
        }

        let after_function = after_define + "FUNCTION".len();
        let Some(fn_start) = find_sql_sequence(text, after_function, "fn::") else {
            cursor = after_function;
            continue;
        };
        let name_start = fn_start + "fn::".len();
        let name: String = text[name_start..]
            .chars()
            .take_while(|character| {
                character.is_ascii_alphanumeric() || *character == '_' || *character == ':'
            })
            .collect();
        if name.is_empty() {
            cursor = name_start;
            continue;
        }
        let name_end = name_start + name.len();
        let Some(open) = find_sql_sequence(text, name_end, "(") else {
            cursor = name_end;
            continue;
        };
        let Some(close) = matching_parenthesis(text, open) else {
            cursor = open + 1;
            continue;
        };
        let args = text[open + 1..close]
            .split(',')
            .filter_map(|parameter| {
                let rest = parameter.trim().strip_prefix(char::from(36))?;
                let (name, kind) = rest.split_once(':').unwrap_or((rest, "any"));
                Some((name.trim().to_owned(), kind.trim().to_owned()))
            })
            .collect();
        let Some(body_start) = find_sql_sequence(text, close + 1, "{") else {
            cursor = close + 1;
            continue;
        };
        let body_end = matching_brace(text, body_start).unwrap_or(text.len());

        out.push(FnScope {
            public: name.starts_with("pub::"),
            name,
            args,
            body_start,
            body_end,
        });

        cursor = body_end.saturating_add(1);
    }
    out
}

pub fn function_at(text: &str, offset: usize) -> Option<FnScope> {
    functions(text)
        .into_iter()
        .rev()
        .find(|f| (f.body_start..=f.body_end).contains(&offset))
}

#[derive(Clone, Debug)]
pub struct ApiScope {
    pub path: String,
    pub params: Vec<database::apis::ApiPathParam>,
    pub body_start: usize,
    pub body_end: usize,
}

fn sql_keyword_at(bytes: &[u8], index: usize, keyword: &str) -> bool {
    let end = index + keyword.len();
    if end > bytes.len() || !bytes[index..end].eq_ignore_ascii_case(keyword.as_bytes()) {
        return false;
    }
    let before =
        index == 0 || !(bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
    let after = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
    before && after
}

fn find_sql_keyword(text: &str, start: usize, keyword: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index);
            continue;
        }
        if sql_keyword_at(bytes, index, keyword) {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn skip_sql_trivia(bytes: &[u8], mut index: usize) -> usize {
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
        } else {
            return index;
        }
    }
}

fn api_scopes(text: &str) -> Vec<ApiScope> {
    let mut scopes = Vec::new();
    for definition in database::surql_scan::api_definitions(text) {
        let after_path = definition.span.0 + definition.span.1;
        let Some(then) = find_sql_keyword(text, after_path, "THEN") else {
            continue;
        };
        let bytes = text.as_bytes();
        let body_start = skip_sql_trivia(bytes, then + "THEN".len());
        if bytes.get(body_start) != Some(&b'{') {
            continue;
        }
        let Some(body_end) = matching_brace(text, body_start) else {
            continue;
        };
        let Ok(template) = database::apis::parse_api_path(&definition.path) else {
            continue;
        };
        scopes.push(ApiScope {
            path: definition.path,
            params: template.params,
            body_start,
            body_end,
        });
    }
    scopes
}

pub fn api_scope_at(text: &str, offset: usize) -> Option<ApiScope> {
    api_scopes(text)
        .into_iter()
        .find(|scope| (scope.body_start..=scope.body_end).contains(&offset))
}

fn property_remainder<'a>(chain: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = chain.strip_prefix(prefix)?;
    if rest.is_empty() {
        Some("")
    } else {
        rest.strip_prefix('.')
    }
}

fn route_param_type(kind: database::apis::ApiPathParamType) -> &'static str {
    match kind {
        database::apis::ApiPathParamType::String => "string",
        database::apis::ApiPathParamType::Int => "int",
        database::apis::ApiPathParamType::Float => "float",
        database::apis::ApiPathParamType::Bool => "bool",
    }
}
/// A public function has no route request context; its parameters define its inputs.
pub fn param_completions(chain: &str, f: &FnScope) -> Vec<CompletionItem> {
    let prefix = chain.strip_prefix('$').unwrap_or("");
    f.args
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, kind)| {
            item(
                &format!("{}{}", "$", name),
                CompletionItemKind::VARIABLE,
                format!("{kind} · parameter of fn::{}", f.name),
            )
        })
        .collect()
}
/// A public function has no route request context — its parameters define its inputs.
pub fn hover_param(chain: &str, f: &FnScope) -> Option<String> {
    let name = chain.strip_prefix('$')?;
    let (n, ty) = f.args.iter().find(|(n, _)| n == name)?;
    Some(format!(
        "**${n}** — `{ty}`\n\nparameter of `fn::{}`",
        f.name
    ))
}

#[derive(Clone)]
pub struct CtxField {
    pub name: &'static str,
    pub kind: &'static str,
    pub note: &'static str,
}

const COMMON_CTX: &[CtxField] = &[
    CtxField {
        name: "kind",
        kind: "string",
        note: "route family",
    },
    CtxField {
        name: "system",
        kind: "string",
        note: "owning application name",
    },
    CtxField {
        name: "route",
        kind: "string",
        note: "resolved API route path",
    },
    CtxField {
        name: "request_id",
        kind: "option<string>",
        note: "Discord interaction ID; null for events and jobs",
    },
    CtxField {
        name: "user_id",
        kind: "option<distime_user_id>",
        note: "actor ID when present in the source payload",
    },
    CtxField {
        name: "guild_id",
        kind: "option<distime_guild_id>",
        note: "guild ID when present",
    },
    CtxField {
        name: "channel_id",
        kind: "option<distime_channel_id>",
        note: "channel ID when present",
    },
    CtxField {
        name: "roles",
        kind: "array<distime_role_id>",
        note: "member roles, or an empty array",
    },
    CtxField {
        name: "permissions",
        kind: "string",
        note: "member permission bitfield; defaults to 0",
    },
    CtxField {
        name: "app_permissions",
        kind: "string",
        note: "bot permission bitfield; defaults to 0",
    },
];
const COMMAND_CTX: &[CtxField] = &[CtxField {
    name: "resolved",
    kind: "object",
    note: "Discord resolved users, members, roles, channels, and attachments",
}];
const COMPONENT_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "values",
        kind: "array<any>",
        note: "selected values from a select component",
    },
];
const MODAL_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "fields",
        kind: "object",
        note: "submitted text-input values keyed by component ID",
    },
];
const VIEW_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "values",
        kind: "array<any>",
        note: "selected values from a select component",
    },
    CtxField {
        name: "fields",
        kind: "object",
        note: "submitted modal text-input values keyed by component ID",
    },
];
const AUTOCOMPLETE_CTX: &[CtxField] = &[
    CtxField {
        name: "input",
        kind: "string",
        note: "current focused option input",
    },
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
];
const EVENT_CTX: &[CtxField] = &[
    CtxField {
        name: "event",
        kind: "string",
        note: "Discord Gateway event name",
    },
    CtxField {
        name: "delivery_id",
        kind: "option<string>",
        note: "Distime receipt identity for durable inbox-managed deliveries",
    },
    CtxField {
        name: "payload",
        kind: "object",
        note: "raw Gateway event payload",
    },
];
const JOB_CTX: &[CtxField] = &[
    CtxField {
        name: "job",
        kind: "string",
        note: "local job route name",
    },
    CtxField {
        name: "fired_at",
        kind: "datetime",
        note: "time this job execution started",
    },
];

/// The feature source folder selects its request context. A view file may
/// define both component and modal APIs, so its completions include both shapes.
pub fn api_kind_for_uri(uri: &Uri) -> Option<&'static str> {
    let path = uri.to_string();
    [
        ("/commands/", "command"),
        ("/views/", "view"),
        ("/events/", "event"),
        ("/jobs/", "job"),
    ]
    .into_iter()
    .find_map(|(folder, kind)| path.contains(folder).then_some(kind))
}

pub fn context_fields(kind: &str) -> Vec<CtxField> {
    let specific = match kind {
        "command" => COMMAND_CTX,
        "component" => COMPONENT_CTX,
        "modal" => MODAL_CTX,
        "view" => VIEW_CTX,
        "autocomplete" => AUTOCOMPLETE_CTX,
        "event" => EVENT_CTX,
        "job" => JOB_CTX,
        _ => &[],
    };
    COMMON_CTX.iter().chain(specific).cloned().collect()
}

fn request_body_fields(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "event" => &[("event", "Discord Gateway event payload")],
        "job" => &[],
        _ => &[("interaction", "original Discord interaction payload")],
    }
}

/// The statement the cursor sits in: everything after the last `;`.
pub fn statement_before(text: &str, offset: usize) -> String {
    let upto = text.get(..offset).unwrap_or(text);
    upto.rsplit(';').next().unwrap_or("").to_string()
}

/// The identifier chain immediately left of the cursor (`t.sta`, `$request.params.page`, `$request.context.user_id`).
pub fn chain_before(text: &str, offset: usize) -> String {
    let upto = text.get(..offset).unwrap_or(text);
    let mut rev = Vec::new();
    for c in upto.chars().rev() {
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '$' {
            rev.push(c);
        } else {
            break;
        }
    }
    rev.into_iter().rev().collect()
}

fn is_clause(word: &str) -> bool {
    const CLAUSES: &[&str] = &[
        "WHERE", "SET", "ORDER", "GROUP", "LIMIT", "START", "FETCH", "SPLIT", "RETURN", "PARALLEL",
        "EXPLAIN", "AS", "WITH", "NOINDEX", "VERSION", "AND", "OR", "ON", "VALUE", "CONTENT",
    ];
    CLAUSES.iter().any(|c| word.eq_ignore_ascii_case(c))
}

/// `FROM ticket AS t` or `FROM ticket t` → `t` resolves to `ticket`.
pub fn resolve_source(statement: &str, left: &str) -> Option<String> {
    let tokens: Vec<&str> = statement
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    for i in 0..tokens.len() {
        if !tokens[i].eq_ignore_ascii_case("from") || i + 1 >= tokens.len() {
            continue;
        }
        let table = tokens[i + 1].trim_matches(|c| c == '`' || c == '\'' || c == '"');
        if table.eq_ignore_ascii_case(left) {
            return Some(table.to_string());
        }
        if i + 3 < tokens.len()
            && tokens[i + 2].eq_ignore_ascii_case("as")
            && tokens[i + 3].eq_ignore_ascii_case(left)
        {
            return Some(table.to_string());
        }
        if i + 2 < tokens.len()
            && tokens[i + 2].eq_ignore_ascii_case(left)
            && !is_clause(tokens[i + 2])
        {
            return Some(table.to_string());
        }
    }
    None
}

fn item(label: &str, kind: CompletionItemKind, detail: String) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        detail: Some(detail),
        ..Default::default()
    }
}

pub fn completions(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
) -> Vec<CompletionItem> {
    completions_with_scope(chain, statement, schema, api_kind, None)
}

pub fn completions_with_scope(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
    api_scope: Option<&ApiScope>,
) -> Vec<CompletionItem> {
    if api_kind.is_some() && matches!(chain, "$request" | "$request.") {
        return vec![
            item(
                "body",
                CompletionItemKind::FIELD,
                "API payload in $request.body".to_owned(),
            ),
            item(
                "context",
                CompletionItemKind::FIELD,
                "runtime metadata in $request.context".to_owned(),
            ),
            item(
                "params",
                CompletionItemKind::FIELD,
                "typed route values in $request.params".to_owned(),
            ),
        ];
    }
    if let Some(scope) = api_scope
        && let Some(prefix) = property_remainder(chain, "$request.params")
    {
        return scope
            .params
            .iter()
            .filter(|parameter| prefix.is_empty() || parameter.name.starts_with(prefix))
            .map(|parameter| {
                item(
                    &parameter.name,
                    CompletionItemKind::FIELD,
                    format!(
                        "{} · typed parameter from {}",
                        route_param_type(parameter.kind),
                        scope.path
                    ),
                )
            })
            .collect();
    }
    if let Some(kind) = api_kind {
        if let Some(prefix) = property_remainder(chain, "$request.context") {
            return context_fields(kind)
                .into_iter()
                .filter(|field| prefix.is_empty() || field.name.starts_with(prefix))
                .map(|field| {
                    item(
                        field.name,
                        CompletionItemKind::FIELD,
                        format!("{} · {}", field.kind, field.note),
                    )
                })
                .collect();
        }
        if let Some(prefix) = property_remainder(chain, "$request.body") {
            return request_body_fields(kind)
                .iter()
                .filter(|(name, _)| prefix.is_empty() || name.starts_with(prefix))
                .map(|(name, detail)| item(name, CompletionItemKind::FIELD, (*detail).to_owned()))
                .collect();
        }
    }
    if let Some((left, _)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_owned());
        return schema
            .and_then(|schema| schema.table(&name))
            .map(|table| {
                table
                    .fields
                    .iter()
                    .map(|field| {
                        item(
                            &field.name,
                            CompletionItemKind::FIELD,
                            format!(
                                "{}{}",
                                field.kind.as_deref().unwrap_or("any"),
                                if field.readonly { " · readonly" } else { "" }
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    let mut out = Vec::new();
    if api_kind.is_some() {
        out.push(item(
            "$request",
            CompletionItemKind::VARIABLE,
            "current Distime API request".to_owned(),
        ));
    }
    if let Some(schema) = schema {
        for table in &schema.tables {
            out.push(item(
                &table.name,
                CompletionItemKind::STRUCT,
                format!("{} field(s)", table.fields.len()),
            ));
        }
    }
    out.extend(keywords());
    out
}

pub fn hover(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
) -> Option<String> {
    hover_with_scope(chain, statement, schema, api_kind, None)
}

pub fn hover_with_scope(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
    api_scope: Option<&ApiScope>,
) -> Option<String> {
    if api_kind.is_some() && chain == "$request" {
        return Some(
            "$request — native SurrealDB API request object.\n\n- body: caller-supplied payload\n- context: Distime runtime metadata\n- params: values captured from typed API route segments"
                .to_owned(),
        );
    }
    if let Some(scope) = api_scope
        && let Some(name) = property_remainder(chain, "$request.params")
    {
        if name.is_empty() {
            let details = scope
                .params
                .iter()
                .map(|parameter| {
                    format!(
                        "- {} — {}",
                        parameter.name,
                        route_param_type(parameter.kind)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let details = if details.is_empty() {
                "This route declares no parameters.".to_owned()
            } else {
                details
            };
            return Some(format!(
                "$request.params — typed values captured from {}\n\n{}",
                scope.path, details
            ));
        }
        let name = name.split('.').next().unwrap_or(name);
        let parameter = scope
            .params
            .iter()
            .find(|parameter| parameter.name == name)?;
        return Some(format!(
            "$request.params.{name} — {}\n\nTyped route parameter captured from {}.",
            route_param_type(parameter.kind),
            scope.path
        ));
    }
    if let Some(kind) = api_kind {
        if let Some(name) = property_remainder(chain, "$request.context") {
            if name.is_empty() {
                return Some(format!(
                    "$request.context — Distime {kind} request metadata."
                ));
            }
            let field = context_fields(kind)
                .into_iter()
                .find(|field| field.name == name)?;
            return Some(format!(
                "$request.context.{name} — {}\n\n{}",
                field.kind, field.note
            ));
        }
        if let Some(name) = property_remainder(chain, "$request.body") {
            if name.is_empty() {
                let fields = request_body_fields(kind)
                    .iter()
                    .map(|(name, note)| format!("- {name} — {note}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let details = if fields.is_empty() {
                    "This API family has no request-body fields; use $request.params for typed route inputs."
                        .to_owned()
                } else {
                    fields
                };
                return Some(format!(
                    "$request.body — Distime {kind} request body\n\n{details}"
                ));
            }
        }
    }
    if let Some((left, right)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_owned());
        let table = schema?.table(&name)?;
        let field = table.fields.iter().find(|field| field.name == right)?;
        let mut out = format!(
            "{}.{} — {}",
            table.name,
            right,
            field.kind.as_deref().unwrap_or("any")
        );
        if let Some(default) = &field.default {
            out.push_str(&format!("\n\ndefault: {default}"));
        }
        if field.readonly {
            out.push_str("\n\nreadonly");
        }
        return Some(out);
    }
    let table = schema?.table(chain)?;
    let mut out = format!("table {}\n", table.name);
    for field in &table.fields {
        out.push_str(&format!(
            "\n- {} — {}",
            field.name,
            field.kind.as_deref().unwrap_or("any")
        ));
    }
    Some(out)
}

fn request_property_references(
    src: &str,
    start: usize,
    end: usize,
    prefix: &str,
) -> Vec<(usize, usize, String)> {
    let bytes = src.as_bytes();
    let end = end.min(bytes.len());
    let mut index = start.min(end);
    let mut references = Vec::new();
    while index < end {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next.min(end);
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index).min(end);
            continue;
        }
        if bytes[index..end].starts_with(prefix.as_bytes()) {
            let reference_start = index;
            let name_start = index + prefix.len();
            let mut name_end = name_start;
            while name_end < end
                && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
            {
                name_end += 1;
            }
            if name_end > name_start {
                let name = src[name_start..name_end].to_owned();
                references.push((reference_start, name_end, name));
                index = name_end;
            } else {
                index += prefix.len();
            }
            continue;
        }
        index += 1;
    }
    references
}

pub fn route_param_diagnostics(src: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    for scope in api_scopes(src) {
        for (start, end, name) in
            request_property_references(src, scope.body_start, scope.body_end, "$request.params.")
        {
            if scope.params.iter().any(|parameter| parameter.name == name) {
                continue;
            }
            out.push((
                start,
                end,
                format!(
                    "$request.params.{name} is not declared by API route {}",
                    scope.path
                ),
            ));
        }
    }
    out
}

pub fn context_diagnostics(src: &str, kind: &'static str) -> Vec<(usize, usize, String)> {
    let known: BTreeSet<&str> = context_fields(kind)
        .into_iter()
        .map(|field| field.name)
        .collect();
    let mut out = Vec::new();
    for (start, end, name) in request_property_references(src, 0, src.len(), "$request.context.") {
        if known.contains(name.as_str()) {
            continue;
        }
        out.push((
            start,
            end,
            format!("$request.context.{name} is not available in {kind} API routes"),
        ));
    }
    out
}

#[cfg(test)]
mod function_scope_tests {
    use super::{function_at, functions};

    #[test]
    fn function_scopes_ignore_definitions_inside_sql_comments_and_strings() {
        let source = r#"
-- DEFINE FUNCTION fn::commented($fake: string) { RETURN $fake; };
LET $single = 'DEFINE FUNCTION fn::single_string($fake: string) { RETURN $fake; }';
LET $double = "DEFINE FUNCTION fn::double_string($fake: string) { RETURN $fake; }";
/* DEFINE FUNCTION fn::block_comment($fake: string) { RETURN $fake; }; */

DEFINE
    FUNCTION OVERWRITE fn::app::greet($name: string) -> string {
        -- This brace must not close the function: }
        LET $example = "}";
        RETURN $name;
    };
"#;
        let scopes = functions(source);
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].name, "app::greet");
        assert_eq!(scopes[0].args, vec![("name".into(), "string".into())]);

        let body = source.find("RETURN $name").expect("function body exists");
        assert!(
            function_at(source, body).is_some(),
            "the actual function body should be recognized"
        );
        let fake = source
            .find("fn::single_string")
            .expect("string fixture exists");
        assert!(
            function_at(source, fake).is_none(),
            "a function-like string must not create a scope"
        );
    }
}

#[cfg(test)]
mod current_context_tests {
    use super::{
        api_kind_for_uri, api_scope_at, completions_with_scope, context_diagnostics,
        context_fields, hover_with_scope, request_body_fields, route_param_diagnostics,
    };
    use tower_lsp_server::ls_types::Uri;

    #[test]
    fn feature_source_folders_select_the_runtime_context_family() {
        let cases = [
            ("file:///project/commands/hello.surql", "command"),
            ("file:///project/views/shop.surql", "view"),
            ("file:///project/events/message_create.surql", "event"),
            ("file:///project/jobs/daily.surql", "job"),
        ];
        for (value, expected) in cases {
            let uri = value.parse::<Uri>().expect("URI should parse");
            assert_eq!(api_kind_for_uri(&uri), Some(expected));
        }
        let migration = "file:///project/migrations/R__functions.surql"
            .parse::<Uri>()
            .unwrap();
        assert_eq!(api_kind_for_uri(&migration), None);
    }

    #[test]
    fn command_context_matches_the_runtime_request_contract() {
        let fields = context_fields("command");
        let names: Vec<_> = fields.iter().map(|field| field.name).collect();
        for name in [
            "kind",
            "system",
            "route",
            "request_id",
            "user_id",
            "guild_id",
            "channel_id",
            "roles",
            "permissions",
            "app_permissions",
            "resolved",
        ] {
            assert!(
                names.contains(&name),
                "missing command context field {name}"
            );
        }
        assert!(!names.contains(&"options"));
        assert!(!names.contains(&"values"));
        assert!(!names.contains(&"params"));
    }

    #[test]
    fn route_contexts_do_not_leak_fields_between_families() {
        let event: Vec<_> = context_fields("event")
            .iter()
            .map(|field| field.name)
            .collect();
        assert!(
            event.contains(&"event")
                && event.contains(&"payload")
                && event.contains(&"delivery_id")
        );
        assert!(!event.contains(&"options"));
        let job: Vec<_> = context_fields("job")
            .iter()
            .map(|field| field.name)
            .collect();
        assert!(job.contains(&"job") && job.contains(&"fired_at"));
        assert!(!job.contains(&"params"));
    }

    #[test]
    fn context_diagnostics_reject_wrong_family_and_unknown_fields() {
        let source = "$request.context.user_id; $request.context.options; \
            $request.context.values; $request.context.unknown;";
        let issues = context_diagnostics(source, "command");
        assert_eq!(issues.len(), 3);
        assert!(issues[0].2.contains("options"));
        assert!(issues[1].2.contains("values"));
        assert!(issues[2].2.contains("unknown"));
    }

    #[test]
    fn route_parameter_diagnostics_use_the_enclosing_api_path() {
        let source = r#"
DEFINE API OVERWRITE "/job/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        -- $request.params.comment_only is not code
        LET $literal = "$request.params.string_only";
        RETURN $request.params.page + $request.params.unknown;
    };
"#;
        let issues = route_param_diagnostics(source);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].2.contains("unknown"));
    }

    #[test]
    fn context_diagnostics_ignore_comments_and_string_literals() {
        let source = r#"
-- $request.context.comment_only is not code
LET $literal = "$request.context.string_only";
RETURN $request.context.unknown;
"#;
        let issues = context_diagnostics(source, "command");
        assert_eq!(issues.len(), 1);
        assert!(issues[0].2.contains("unknown"));
    }

    #[test]
    fn request_body_shapes_match_runtime_dispatch() {
        let event: Vec<_> = request_body_fields("event")
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(event, vec!["event"]);
        let job: Vec<_> = request_body_fields("job")
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert!(job.is_empty());
    }

    #[test]
    fn typed_api_route_parameters_are_available_in_the_handler_scope() {
        let source = r#"
DEFINE API OVERWRITE "/job/:market<string>/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        RETURN $request.params.page;
    };
"#;
        let cursor = source.find("$request.params.page").unwrap();
        let scope = api_scope_at(source, cursor).expect("handler should resolve its API scope");
        assert_eq!(scope.params.len(), 2);
        assert_eq!(scope.params[0].name, "market");
        assert_eq!(scope.params[1].name, "page");

        let completions =
            completions_with_scope("$request.params", "", None, Some("job"), Some(&scope));
        let labels: Vec<_> = completions.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["market", "page"]);

        let hover = hover_with_scope("$request.params.page", "", None, Some("job"), Some(&scope))
            .expect("typed route parameter should have hover documentation");
        assert!(hover.contains("int"));
        assert!(hover.contains("/job/:market<string>/:page<int>"));
    }

    #[test]
    fn request_root_completion_exposes_the_three_native_request_surfaces() {
        let items = completions_with_scope("$request.", "", None, Some("command"), None);
        let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["body", "context", "params"]);
    }

    #[test]
    fn api_scope_ignores_braces_inside_comments_and_string_literals() {
        let source = r#"
DEFINE API OVERWRITE "/job/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        -- this comment contains a brace: }
        LET $example = "another } brace";
        RETURN $request.params.page;
    };
"#;
        let cursor = source.find("$request.params.page").unwrap();
        let scope = api_scope_at(source, cursor)
            .expect("the handler body should remain open through comments and strings");
        assert_eq!(scope.path, "/job/:page<int>");
        assert_eq!(scope.params.len(), 1);
        assert_eq!(scope.params[0].name, "page");
    }
}
)?;
                let (name, kind) = rest.split_once(':').unwrap_or((rest, "any"));
                Some((name.trim().to_owned(), kind.trim().to_owned()))
            })
            .collect();
        let Some(body_start) = find_sql_sequence(text, close + 1, "{") else {
            cursor = close + 1;
            continue;
        };
        let body_end = matching_brace(text, body_start).unwrap_or(text.len());

        out.push(FnScope {
            public: name.starts_with("pub::"),
            name,
            args,
            body_start,
            body_end,
        });

        cursor = body_end.saturating_add(1);
    }
    out
}

pub fn function_at(text: &str, offset: usize) -> Option<FnScope> {
    functions(text)
        .into_iter()
        .rev()
        .find(|f| (f.body_start..=f.body_end).contains(&offset))
}

#[derive(Clone, Debug)]
pub struct ApiScope {
    pub path: String,
    pub params: Vec<database::apis::ApiPathParam>,
    pub body_start: usize,
    pub body_end: usize,
}

fn sql_keyword_at(bytes: &[u8], index: usize, keyword: &str) -> bool {
    let end = index + keyword.len();
    if end > bytes.len() || !bytes[index..end].eq_ignore_ascii_case(keyword.as_bytes()) {
        return false;
    }
    let before =
        index == 0 || !(bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
    let after = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
    before && after
}

fn find_sql_keyword(text: &str, start: usize, keyword: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index);
            continue;
        }
        if sql_keyword_at(bytes, index, keyword) {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn skip_sql_trivia(bytes: &[u8], mut index: usize) -> usize {
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next;
        } else {
            return index;
        }
    }
}

fn api_scopes(text: &str) -> Vec<ApiScope> {
    let mut scopes = Vec::new();
    for definition in database::surql_scan::api_definitions(text) {
        let after_path = definition.span.0 + definition.span.1;
        let Some(then) = find_sql_keyword(text, after_path, "THEN") else {
            continue;
        };
        let bytes = text.as_bytes();
        let body_start = skip_sql_trivia(bytes, then + "THEN".len());
        if bytes.get(body_start) != Some(&b'{') {
            continue;
        }
        let Some(body_end) = matching_brace(text, body_start) else {
            continue;
        };
        let Ok(template) = database::apis::parse_api_path(&definition.path) else {
            continue;
        };
        scopes.push(ApiScope {
            path: definition.path,
            params: template.params,
            body_start,
            body_end,
        });
    }
    scopes
}

pub fn api_scope_at(text: &str, offset: usize) -> Option<ApiScope> {
    api_scopes(text)
        .into_iter()
        .find(|scope| (scope.body_start..=scope.body_end).contains(&offset))
}

fn property_remainder<'a>(chain: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = chain.strip_prefix(prefix)?;
    if rest.is_empty() {
        Some("")
    } else {
        rest.strip_prefix('.')
    }
}

fn route_param_type(kind: database::apis::ApiPathParamType) -> &'static str {
    match kind {
        database::apis::ApiPathParamType::String => "string",
        database::apis::ApiPathParamType::Int => "int",
        database::apis::ApiPathParamType::Float => "float",
        database::apis::ApiPathParamType::Bool => "bool",
    }
}
/// A public function has no route request context; its parameters define its inputs.
pub fn param_completions(chain: &str, f: &FnScope) -> Vec<CompletionItem> {
    let prefix = chain.strip_prefix('$').unwrap_or("");
    f.args
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, kind)| {
            item(
                &format!("{}{}", "$", name),
                CompletionItemKind::VARIABLE,
                format!("{kind} · parameter of fn::{}", f.name),
            )
        })
        .collect()
}
/// A public function has no route request context — its parameters define its inputs.
pub fn hover_param(chain: &str, f: &FnScope) -> Option<String> {
    let name = chain.strip_prefix('$')?;
    let (n, ty) = f.args.iter().find(|(n, _)| n == name)?;
    Some(format!(
        "**${n}** — `{ty}`\n\nparameter of `fn::{}`",
        f.name
    ))
}

#[derive(Clone)]
pub struct CtxField {
    pub name: &'static str,
    pub kind: &'static str,
    pub note: &'static str,
}

const COMMON_CTX: &[CtxField] = &[
    CtxField {
        name: "kind",
        kind: "string",
        note: "route family",
    },
    CtxField {
        name: "system",
        kind: "string",
        note: "owning application name",
    },
    CtxField {
        name: "route",
        kind: "string",
        note: "resolved API route path",
    },
    CtxField {
        name: "request_id",
        kind: "option<string>",
        note: "Discord interaction ID; null for events and jobs",
    },
    CtxField {
        name: "user_id",
        kind: "option<distime_user_id>",
        note: "actor ID when present in the source payload",
    },
    CtxField {
        name: "guild_id",
        kind: "option<distime_guild_id>",
        note: "guild ID when present",
    },
    CtxField {
        name: "channel_id",
        kind: "option<distime_channel_id>",
        note: "channel ID when present",
    },
    CtxField {
        name: "roles",
        kind: "array<distime_role_id>",
        note: "member roles, or an empty array",
    },
    CtxField {
        name: "permissions",
        kind: "string",
        note: "member permission bitfield; defaults to 0",
    },
    CtxField {
        name: "app_permissions",
        kind: "string",
        note: "bot permission bitfield; defaults to 0",
    },
];
const COMMAND_CTX: &[CtxField] = &[CtxField {
    name: "resolved",
    kind: "object",
    note: "Discord resolved users, members, roles, channels, and attachments",
}];
const COMPONENT_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "values",
        kind: "array<any>",
        note: "selected values from a select component",
    },
];
const MODAL_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "fields",
        kind: "object",
        note: "submitted text-input values keyed by component ID",
    },
];
const VIEW_CTX: &[CtxField] = &[
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
    CtxField {
        name: "values",
        kind: "array<any>",
        note: "selected values from a select component",
    },
    CtxField {
        name: "fields",
        kind: "object",
        note: "submitted modal text-input values keyed by component ID",
    },
];
const AUTOCOMPLETE_CTX: &[CtxField] = &[
    CtxField {
        name: "input",
        kind: "string",
        note: "current focused option input",
    },
    CtxField {
        name: "resolved",
        kind: "object",
        note: "Discord resolved interaction data",
    },
];
const EVENT_CTX: &[CtxField] = &[
    CtxField {
        name: "event",
        kind: "string",
        note: "Discord Gateway event name",
    },
    CtxField {
        name: "delivery_id",
        kind: "option<string>",
        note: "Distime receipt identity for durable inbox-managed deliveries",
    },
    CtxField {
        name: "payload",
        kind: "object",
        note: "raw Gateway event payload",
    },
];
const JOB_CTX: &[CtxField] = &[
    CtxField {
        name: "job",
        kind: "string",
        note: "local job route name",
    },
    CtxField {
        name: "fired_at",
        kind: "datetime",
        note: "time this job execution started",
    },
];

/// The feature source folder selects its request context. A view file may
/// define both component and modal APIs, so its completions include both shapes.
pub fn api_kind_for_uri(uri: &Uri) -> Option<&'static str> {
    let path = uri.to_string();
    [
        ("/commands/", "command"),
        ("/views/", "view"),
        ("/events/", "event"),
        ("/jobs/", "job"),
    ]
    .into_iter()
    .find_map(|(folder, kind)| path.contains(folder).then_some(kind))
}

pub fn context_fields(kind: &str) -> Vec<CtxField> {
    let specific = match kind {
        "command" => COMMAND_CTX,
        "component" => COMPONENT_CTX,
        "modal" => MODAL_CTX,
        "view" => VIEW_CTX,
        "autocomplete" => AUTOCOMPLETE_CTX,
        "event" => EVENT_CTX,
        "job" => JOB_CTX,
        _ => &[],
    };
    COMMON_CTX.iter().chain(specific).cloned().collect()
}

fn request_body_fields(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "event" => &[("event", "Discord Gateway event payload")],
        "job" => &[],
        _ => &[("interaction", "original Discord interaction payload")],
    }
}

/// The statement the cursor sits in: everything after the last `;`.
pub fn statement_before(text: &str, offset: usize) -> String {
    let upto = text.get(..offset).unwrap_or(text);
    upto.rsplit(';').next().unwrap_or("").to_string()
}

/// The identifier chain immediately left of the cursor (`t.sta`, `$request.params.page`, `$request.context.user_id`).
pub fn chain_before(text: &str, offset: usize) -> String {
    let upto = text.get(..offset).unwrap_or(text);
    let mut rev = Vec::new();
    for c in upto.chars().rev() {
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '$' {
            rev.push(c);
        } else {
            break;
        }
    }
    rev.into_iter().rev().collect()
}

fn is_clause(word: &str) -> bool {
    const CLAUSES: &[&str] = &[
        "WHERE", "SET", "ORDER", "GROUP", "LIMIT", "START", "FETCH", "SPLIT", "RETURN", "PARALLEL",
        "EXPLAIN", "AS", "WITH", "NOINDEX", "VERSION", "AND", "OR", "ON", "VALUE", "CONTENT",
    ];
    CLAUSES.iter().any(|c| word.eq_ignore_ascii_case(c))
}

/// `FROM ticket AS t` or `FROM ticket t` → `t` resolves to `ticket`.
pub fn resolve_source(statement: &str, left: &str) -> Option<String> {
    let tokens: Vec<&str> = statement
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    for i in 0..tokens.len() {
        if !tokens[i].eq_ignore_ascii_case("from") || i + 1 >= tokens.len() {
            continue;
        }
        let table = tokens[i + 1].trim_matches(|c| c == '`' || c == '\'' || c == '"');
        if table.eq_ignore_ascii_case(left) {
            return Some(table.to_string());
        }
        if i + 3 < tokens.len()
            && tokens[i + 2].eq_ignore_ascii_case("as")
            && tokens[i + 3].eq_ignore_ascii_case(left)
        {
            return Some(table.to_string());
        }
        if i + 2 < tokens.len()
            && tokens[i + 2].eq_ignore_ascii_case(left)
            && !is_clause(tokens[i + 2])
        {
            return Some(table.to_string());
        }
    }
    None
}

fn item(label: &str, kind: CompletionItemKind, detail: String) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        detail: Some(detail),
        ..Default::default()
    }
}

pub fn completions(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
) -> Vec<CompletionItem> {
    completions_with_scope(chain, statement, schema, api_kind, None)
}

pub fn completions_with_scope(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
    api_scope: Option<&ApiScope>,
) -> Vec<CompletionItem> {
    if api_kind.is_some() && matches!(chain, "$request" | "$request.") {
        return vec![
            item(
                "body",
                CompletionItemKind::FIELD,
                "API payload in $request.body".to_owned(),
            ),
            item(
                "context",
                CompletionItemKind::FIELD,
                "runtime metadata in $request.context".to_owned(),
            ),
            item(
                "params",
                CompletionItemKind::FIELD,
                "typed route values in $request.params".to_owned(),
            ),
        ];
    }
    if let Some(scope) = api_scope
        && let Some(prefix) = property_remainder(chain, "$request.params")
    {
        return scope
            .params
            .iter()
            .filter(|parameter| prefix.is_empty() || parameter.name.starts_with(prefix))
            .map(|parameter| {
                item(
                    &parameter.name,
                    CompletionItemKind::FIELD,
                    format!(
                        "{} · typed parameter from {}",
                        route_param_type(parameter.kind),
                        scope.path
                    ),
                )
            })
            .collect();
    }
    if let Some(kind) = api_kind {
        if let Some(prefix) = property_remainder(chain, "$request.context") {
            return context_fields(kind)
                .into_iter()
                .filter(|field| prefix.is_empty() || field.name.starts_with(prefix))
                .map(|field| {
                    item(
                        field.name,
                        CompletionItemKind::FIELD,
                        format!("{} · {}", field.kind, field.note),
                    )
                })
                .collect();
        }
        if let Some(prefix) = property_remainder(chain, "$request.body") {
            return request_body_fields(kind)
                .iter()
                .filter(|(name, _)| prefix.is_empty() || name.starts_with(prefix))
                .map(|(name, detail)| item(name, CompletionItemKind::FIELD, (*detail).to_owned()))
                .collect();
        }
    }
    if let Some((left, _)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_owned());
        return schema
            .and_then(|schema| schema.table(&name))
            .map(|table| {
                table
                    .fields
                    .iter()
                    .map(|field| {
                        item(
                            &field.name,
                            CompletionItemKind::FIELD,
                            format!(
                                "{}{}",
                                field.kind.as_deref().unwrap_or("any"),
                                if field.readonly { " · readonly" } else { "" }
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    let mut out = Vec::new();
    if api_kind.is_some() {
        out.push(item(
            "$request",
            CompletionItemKind::VARIABLE,
            "current Distime API request".to_owned(),
        ));
    }
    if let Some(schema) = schema {
        for table in &schema.tables {
            out.push(item(
                &table.name,
                CompletionItemKind::STRUCT,
                format!("{} field(s)", table.fields.len()),
            ));
        }
    }
    out.extend(keywords());
    out
}

pub fn hover(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
) -> Option<String> {
    hover_with_scope(chain, statement, schema, api_kind, None)
}

pub fn hover_with_scope(
    chain: &str,
    statement: &str,
    schema: Option<&Schema>,
    api_kind: Option<&'static str>,
    api_scope: Option<&ApiScope>,
) -> Option<String> {
    if api_kind.is_some() && chain == "$request" {
        return Some(
            "$request — native SurrealDB API request object.\n\n- body: caller-supplied payload\n- context: Distime runtime metadata\n- params: values captured from typed API route segments"
                .to_owned(),
        );
    }
    if let Some(scope) = api_scope
        && let Some(name) = property_remainder(chain, "$request.params")
    {
        if name.is_empty() {
            let details = scope
                .params
                .iter()
                .map(|parameter| {
                    format!(
                        "- {} — {}",
                        parameter.name,
                        route_param_type(parameter.kind)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let details = if details.is_empty() {
                "This route declares no parameters.".to_owned()
            } else {
                details
            };
            return Some(format!(
                "$request.params — typed values captured from {}\n\n{}",
                scope.path, details
            ));
        }
        let name = name.split('.').next().unwrap_or(name);
        let parameter = scope
            .params
            .iter()
            .find(|parameter| parameter.name == name)?;
        return Some(format!(
            "$request.params.{name} — {}\n\nTyped route parameter captured from {}.",
            route_param_type(parameter.kind),
            scope.path
        ));
    }
    if let Some(kind) = api_kind {
        if let Some(name) = property_remainder(chain, "$request.context") {
            if name.is_empty() {
                return Some(format!(
                    "$request.context — Distime {kind} request metadata."
                ));
            }
            let field = context_fields(kind)
                .into_iter()
                .find(|field| field.name == name)?;
            return Some(format!(
                "$request.context.{name} — {}\n\n{}",
                field.kind, field.note
            ));
        }
        if let Some(name) = property_remainder(chain, "$request.body") {
            if name.is_empty() {
                let fields = request_body_fields(kind)
                    .iter()
                    .map(|(name, note)| format!("- {name} — {note}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let details = if fields.is_empty() {
                    "This API family has no request-body fields; use $request.params for typed route inputs."
                        .to_owned()
                } else {
                    fields
                };
                return Some(format!(
                    "$request.body — Distime {kind} request body\n\n{details}"
                ));
            }
        }
    }
    if let Some((left, right)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_owned());
        let table = schema?.table(&name)?;
        let field = table.fields.iter().find(|field| field.name == right)?;
        let mut out = format!(
            "{}.{} — {}",
            table.name,
            right,
            field.kind.as_deref().unwrap_or("any")
        );
        if let Some(default) = &field.default {
            out.push_str(&format!("\n\ndefault: {default}"));
        }
        if field.readonly {
            out.push_str("\n\nreadonly");
        }
        return Some(out);
    }
    let table = schema?.table(chain)?;
    let mut out = format!("table {}\n", table.name);
    for field in &table.fields {
        out.push_str(&format!(
            "\n- {} — {}",
            field.name,
            field.kind.as_deref().unwrap_or("any")
        ));
    }
    Some(out)
}

fn request_property_references(
    src: &str,
    start: usize,
    end: usize,
    prefix: &str,
) -> Vec<(usize, usize, String)> {
    let bytes = src.as_bytes();
    let end = end.min(bytes.len());
    let mut index = start.min(end);
    let mut references = Vec::new();
    while index < end {
        if let Some(next) = skip_sql_comment(bytes, index) {
            index = next.min(end);
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"') {
            index = skip_sql_string(bytes, index).min(end);
            continue;
        }
        if bytes[index..end].starts_with(prefix.as_bytes()) {
            let reference_start = index;
            let name_start = index + prefix.len();
            let mut name_end = name_start;
            while name_end < end
                && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
            {
                name_end += 1;
            }
            if name_end > name_start {
                let name = src[name_start..name_end].to_owned();
                references.push((reference_start, name_end, name));
                index = name_end;
            } else {
                index += prefix.len();
            }
            continue;
        }
        index += 1;
    }
    references
}

pub fn route_param_diagnostics(src: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    for scope in api_scopes(src) {
        for (start, end, name) in
            request_property_references(src, scope.body_start, scope.body_end, "$request.params.")
        {
            if scope.params.iter().any(|parameter| parameter.name == name) {
                continue;
            }
            out.push((
                start,
                end,
                format!(
                    "$request.params.{name} is not declared by API route {}",
                    scope.path
                ),
            ));
        }
    }
    out
}

pub fn context_diagnostics(src: &str, kind: &'static str) -> Vec<(usize, usize, String)> {
    let known: BTreeSet<&str> = context_fields(kind)
        .into_iter()
        .map(|field| field.name)
        .collect();
    let mut out = Vec::new();
    for (start, end, name) in request_property_references(src, 0, src.len(), "$request.context.") {
        if known.contains(name.as_str()) {
            continue;
        }
        out.push((
            start,
            end,
            format!("$request.context.{name} is not available in {kind} API routes"),
        ));
    }
    out
}

#[cfg(test)]
mod current_context_tests {
    use super::{
        api_kind_for_uri, api_scope_at, completions_with_scope, context_diagnostics,
        context_fields, hover_with_scope, request_body_fields, route_param_diagnostics,
    };
    use tower_lsp_server::ls_types::Uri;

    #[test]
    fn feature_source_folders_select_the_runtime_context_family() {
        let cases = [
            ("file:///project/commands/hello.surql", "command"),
            ("file:///project/views/shop.surql", "view"),
            ("file:///project/events/message_create.surql", "event"),
            ("file:///project/jobs/daily.surql", "job"),
        ];
        for (value, expected) in cases {
            let uri = value.parse::<Uri>().expect("URI should parse");
            assert_eq!(api_kind_for_uri(&uri), Some(expected));
        }
        let migration = "file:///project/migrations/R__functions.surql"
            .parse::<Uri>()
            .unwrap();
        assert_eq!(api_kind_for_uri(&migration), None);
    }

    #[test]
    fn command_context_matches_the_runtime_request_contract() {
        let fields = context_fields("command");
        let names: Vec<_> = fields.iter().map(|field| field.name).collect();
        for name in [
            "kind",
            "system",
            "route",
            "request_id",
            "user_id",
            "guild_id",
            "channel_id",
            "roles",
            "permissions",
            "app_permissions",
            "resolved",
        ] {
            assert!(
                names.contains(&name),
                "missing command context field {name}"
            );
        }
        assert!(!names.contains(&"options"));
        assert!(!names.contains(&"values"));
        assert!(!names.contains(&"params"));
    }

    #[test]
    fn route_contexts_do_not_leak_fields_between_families() {
        let event: Vec<_> = context_fields("event")
            .iter()
            .map(|field| field.name)
            .collect();
        assert!(
            event.contains(&"event")
                && event.contains(&"payload")
                && event.contains(&"delivery_id")
        );
        assert!(!event.contains(&"options"));
        let job: Vec<_> = context_fields("job")
            .iter()
            .map(|field| field.name)
            .collect();
        assert!(job.contains(&"job") && job.contains(&"fired_at"));
        assert!(!job.contains(&"params"));
    }

    #[test]
    fn context_diagnostics_reject_wrong_family_and_unknown_fields() {
        let source = "$request.context.user_id; $request.context.options; \
            $request.context.values; $request.context.unknown;";
        let issues = context_diagnostics(source, "command");
        assert_eq!(issues.len(), 3);
        assert!(issues[0].2.contains("options"));
        assert!(issues[1].2.contains("values"));
        assert!(issues[2].2.contains("unknown"));
    }

    #[test]
    fn route_parameter_diagnostics_use_the_enclosing_api_path() {
        let source = r#"
DEFINE API OVERWRITE "/job/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        -- $request.params.comment_only is not code
        LET $literal = "$request.params.string_only";
        RETURN $request.params.page + $request.params.unknown;
    };
"#;
        let issues = route_param_diagnostics(source);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].2.contains("unknown"));
    }

    #[test]
    fn context_diagnostics_ignore_comments_and_string_literals() {
        let source = r#"
-- $request.context.comment_only is not code
LET $literal = "$request.context.string_only";
RETURN $request.context.unknown;
"#;
        let issues = context_diagnostics(source, "command");
        assert_eq!(issues.len(), 1);
        assert!(issues[0].2.contains("unknown"));
    }

    #[test]
    fn request_body_shapes_match_runtime_dispatch() {
        let event: Vec<_> = request_body_fields("event")
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(event, vec!["event"]);
        let job: Vec<_> = request_body_fields("job")
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert!(job.is_empty());
    }

    #[test]
    fn typed_api_route_parameters_are_available_in_the_handler_scope() {
        let source = r#"
DEFINE API OVERWRITE "/job/:market<string>/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        RETURN $request.params.page;
    };
"#;
        let cursor = source.find("$request.params.page").unwrap();
        let scope = api_scope_at(source, cursor).expect("handler should resolve its API scope");
        assert_eq!(scope.params.len(), 2);
        assert_eq!(scope.params[0].name, "market");
        assert_eq!(scope.params[1].name, "page");

        let completions =
            completions_with_scope("$request.params", "", None, Some("job"), Some(&scope));
        let labels: Vec<_> = completions.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["market", "page"]);

        let hover = hover_with_scope("$request.params.page", "", None, Some("job"), Some(&scope))
            .expect("typed route parameter should have hover documentation");
        assert!(hover.contains("int"));
        assert!(hover.contains("/job/:market<string>/:page<int>"));
    }

    #[test]
    fn request_root_completion_exposes_the_three_native_request_surfaces() {
        let items = completions_with_scope("$request.", "", None, Some("command"), None);
        let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["body", "context", "params"]);
    }

    #[test]
    fn api_scope_ignores_braces_inside_comments_and_string_literals() {
        let source = r#"
DEFINE API OVERWRITE "/job/:page<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        -- this comment contains a brace: }
        LET $example = "another } brace";
        RETURN $request.params.page;
    };
"#;
        let cursor = source.find("$request.params.page").unwrap();
        let scope = api_scope_at(source, cursor)
            .expect("the handler body should remain open through comments and strings");
        assert_eq!(scope.path, "/job/:page<int>");
        assert_eq!(scope.params.len(), 1);
        assert_eq!(scope.params[0].name, "page");
    }
}
