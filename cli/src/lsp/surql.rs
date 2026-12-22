use std::collections::BTreeSet;
use std::path::Path;

use database::schema::Schema;
use manifest::spec;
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

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    for i in open..bytes.len() {
        let c = bytes[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'\'' | b'"' => quote = Some(c),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn functions(text: &str) -> Vec<FnScope> {
    let mut out = Vec::new();
    let mut base = 0usize;
    while let Some(at) = text[base..].find("DEFINE FUNCTION") {
        let start = base + at;
        base = start + 1;
        let Some(f) = text[start..].find("fn::").map(|i| start + i + 4) else {
            continue;
        };
        let name: String = text[f..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        let Some(open) = text[f..].find('(').map(|i| f + i) else {
            continue;
        };
        let Some(close) = text[open..].find(')').map(|i| open + i) else {
            continue;
        };
        let args = text[open + 1..close]
            .split(',')
            .filter_map(|p| {
                let rest = p.trim().strip_prefix('$')?;
                let (n, t) = rest.split_once(':').unwrap_or((rest, "any"));
                Some((n.trim().to_string(), t.trim().to_string()))
            })
            .collect();
        let Some(body_start) = text[close..].find('{').map(|i| close + i) else {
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
    }
    out
}

pub fn function_at(text: &str, offset: usize) -> Option<FnScope> {
    functions(text)
        .into_iter()
        .rev()
        .find(|f| (f.body_start..=f.body_end).contains(&offset))
}

/// A pub function has no $ctx -- its parameters ARE its context.
pub fn param_completions(chain: &str, f: &FnScope) -> Vec<CompletionItem> {
    let prefix = chain.strip_prefix('$').unwrap_or("");
    let mut out: Vec<CompletionItem> = f
        .args
        .iter()
        .filter(|(n, _)| n.starts_with(prefix))
        .map(|(n, t)| {
            item(
                &format!("${n}"),
                CompletionItemKind::VARIABLE,
                format!("{t} · parameter of fn::{}", f.name),
            )
        })
        .collect();
    out.extend(keywords());
    out
}

/// A pub function has no $ctx — its parameters ARE its context.
pub fn hover_param(chain: &str, f: &FnScope) -> Option<String> {
    let name = chain.strip_prefix('$')?;
    let (n, ty) = f.args.iter().find(|(n, _)| n == name)?;
    Some(format!(
        "**${n}** — `{ty}`\n\nparameter of `fn::{}`",
        f.name
    ))
}

/// Which pipeline kinds can invoke this handler. A handler reached by both a
/// command and a job legitimately sees both shapes.
pub fn kinds_for(handler: &str) -> Vec<&'static str> {
    let (units, _) = manifest::project::inspect(Path::new("."));
    let Some(unit) = units
        .iter()
        .find(|unit| unit.name == manifest::project::APPLICATION_NAME)
    else {
        return Vec::new();
    };
    let mut kinds = BTreeSet::new();
    let mut scan = |steps: &[manifest::types::StepRef], kind: &'static str| {
        if steps
            .iter()
            .any(|s| s.system.is_none() && s.name == handler)
        {
            kinds.insert(kind);
        }
    };
    for r in unit.routes.commands.values() {
        scan(&r.steps, "command");
    }
    for r in unit.routes.components.values() {
        scan(&r.steps, "component");
    }
    for r in unit.routes.modals.values() {
        scan(&r.steps, "modal");
    }
    for r in &unit.routes.events {
        scan(&r.steps, "event");
    }
    for r in unit.routes.jobs.values() {
        scan(&r.steps, "job");
    }
    for a in unit.routes.autocomplete.values() {
        if a.handler == handler {
            kinds.insert("autocomplete");
        }
    }
    if unit.functions.get(handler).is_some_and(|h| h.public) {
        kinds.insert("endpoint");
    }
    kinds.into_iter().collect()
}

pub struct CtxField {
    pub name: String,
    pub kind: String,
    pub note: String,
}

pub fn ctx_fields(kinds: &[&'static str]) -> Vec<CtxField> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for f in spec::STEP_FIELDS {
        seen.insert(f.name.to_string());
        out.push(CtxField {
            name: f.name.into(),
            kind: f.kind.into(),
            note: f.note.into(),
        });
    }
    for kind in kinds {
        let Some(shape) = spec::ctx(kind) else {
            continue;
        };
        for f in shape.fields {
            if seen.insert(f.name.to_string()) {
                out.push(CtxField {
                    name: f.name.into(),
                    kind: f.kind.into(),
                    note: format!("[{kind}] {}", f.note),
                });
            }
        }
    }
    out
}

/// The statement the cursor sits in: everything after the last `;`.
pub fn statement_before(text: &str, offset: usize) -> String {
    let upto = text.get(..offset).unwrap_or(text);
    upto.rsplit(';').next().unwrap_or("").to_string()
}

/// The identifier chain immediately left of the cursor (`t.sta`, `$ctx.opt`).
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
    kinds: &[&'static str],
) -> Vec<CompletionItem> {
    // $ctx.<field>
    if let Some(rest) = chain.strip_prefix("$ctx") {
        let prefix = rest.strip_prefix('.').unwrap_or("");
        return ctx_fields(kinds)
            .into_iter()
            .filter(|f| prefix.is_empty() || f.name.starts_with(prefix))
            .map(|f| {
                item(
                    &f.name,
                    CompletionItemKind::FIELD,
                    format!("[{}] {}", f.kind, f.note),
                )
            })
            .collect();
    }

    // <table-or-alias>.<field>
    if let Some((left, _prefix)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_string());
        if let Some(table) = schema.and_then(|s| s.table(&name)) {
            return table
                .fields
                .iter()
                .map(|f| {
                    item(
                        &f.name,
                        CompletionItemKind::FIELD,
                        format!(
                            "{}{}",
                            f.kind.as_deref().unwrap_or("any"),
                            if f.readonly { " · readonly" } else { "" }
                        ),
                    )
                })
                .collect();
        }
        return Vec::new();
    }

    let mut out = vec![item(
        "$ctx",
        CompletionItemKind::VARIABLE,
        "the pipeline context".into(),
    )];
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
    kinds: &[&'static str],
) -> Option<String> {
    if let Some(rest) = chain.strip_prefix("$ctx") {
        let name = rest.strip_prefix('.')?;
        let field = ctx_fields(kinds).into_iter().find(|f| f.name == name)?;
        return Some(format!(
            "**$ctx.{name}** — `{}`\n\n{}",
            field.kind, field.note
        ));
    }
    if let Some((left, right)) = chain.rsplit_once('.') {
        let name = resolve_source(statement, left).unwrap_or_else(|| left.to_string());
        let table = schema?.table(&name)?;
        let field = table.fields.iter().find(|f| f.name == right)?;
        let mut out = format!(
            "**{}.{right}** — `{}`",
            table.name,
            field.kind.as_deref().unwrap_or("any")
        );
        if let Some(default) = &field.default {
            out.push_str(&format!("\n\ndefault: `{default}`"));
        }
        if field.readonly {
            out.push_str("\n\nreadonly");
        }
        return Some(out);
    }
    let table = schema?.table(chain)?;
    let mut out = format!("**table `{}`**\n", table.name);
    for f in &table.fields {
        out.push_str(&format!(
            "\n- `{}` — {}",
            f.name,
            f.kind.as_deref().unwrap_or("any")
        ));
    }
    Some(out)
}

/// A handler that only a command reaches cannot see `$ctx.payload`. The
/// manifest knows the kinds, so this typo is catchable while typing.
pub fn ctx_diagnostics(src: &str, kinds: &[&'static str]) -> Vec<(usize, usize, String)> {
    if kinds.is_empty() {
        return Vec::new();
    }
    let known: BTreeSet<String> = ctx_fields(kinds).into_iter().map(|f| f.name).collect();
    let mut out = Vec::new();
    for (at, _) in src.match_indices("$ctx.") {
        let start = at + "$ctx.".len();
        let name: String = src[start..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() || known.contains(&name) {
            continue;
        }
        out.push((
            at,
            start + name.len(),
            format!(
                "$ctx.{name} is not available in {} route(s)",
                kinds.join(", ")
            ),
        ));
    }
    out
}
