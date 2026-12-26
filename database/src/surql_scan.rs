//! A minimal SurrealQL scanner: enough to find DEFINE API paths with exact
//! spans, without pretending to be a parser. Comments and string literals are
//! skipped, so `-- DEFINE API "/fake"` is never a definition.

#[derive(Clone, Debug)]
pub struct ApiDef {
    pub path: String,
    /// Whether the source uses DEFINE API OVERWRITE for safe reapplication.
    pub overwrite: bool,
    /// Span of the path literal, including quotes.
    pub span: (usize, usize),
}

fn at(src: &str, i: usize, needle: &str) -> bool {
    src.as_bytes()
        .get(i..i + needle.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(needle.as_bytes()))
}

fn boundary(src: &str, i: usize, len: usize) -> bool {
    let b = src.as_bytes();
    let before = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
    let after = i + len >= b.len() || !(b[i + len].is_ascii_alphanumeric() || b[i + len] == b'_');
    before && after
}

/// Skip a quoted string starting at `i`. Returns the index after the close.
fn skip_string(src: &str, i: usize) -> usize {
    let b = src.as_bytes();
    let quote = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            c if c == quote => return j + 1,
            _ => j += 1,
        }
    }
    b.len()
}

fn skip_trivia(src: &str, mut i: usize) -> usize {
    let b = src.as_bytes();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if at(src, i, "--") || b.get(i) == Some(&b'#') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if at(src, i, "/*") {
            i += 2;
            while i + 1 < b.len() && !at(src, i, "*/") {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            return i;
        }
    }
}

pub fn first_string(src: &str) -> Option<String> {
    let b = src.as_bytes();
    for i in 0..b.len() {
        if b[i] == b'\'' || b[i] == b'"' {
            let end = skip_string(src, i);
            return Some(src[i + 1..end.saturating_sub(1)].to_owned());
        }
    }
    None
}

/// Locate the declaration expression returned by a feature source.
///
/// This is deliberately a lexical location, not a SurrealQL parse: comments
/// and quoted strings are skipped, and the exact helper name is preferred.
/// The RETURN keyword is a useful fallback for valid custom declaration
/// expressions that return the tagged Distime declaration value indirectly.
pub fn declaration_span(src: &str, kind: &str) -> Option<(usize, usize)> {
    let b = src.as_bytes();
    let helper = format!("fn::distime::declare::{kind}");
    let mut helper_span = None;
    let mut return_span = None;
    let mut i = 0usize;

    while i < b.len() {
        if at(src, i, "--") || b[i] == b'#' || at(src, i, "/*") {
            i = skip_trivia(src, i);
            continue;
        }
        if b[i] == b'\\'' || b[i] == b'"' {
            i = skip_string(src, i);
            continue;
        }

        if boundary(src, i, "RETURN".len()) && at(src, i, "RETURN") {
            return_span = Some((i, "RETURN".len()));
        }
        if boundary(src, i, helper.len()) && at(src, i, &helper) {
            helper_span = Some((i, helper.len()));
            i += helper.len();
            continue;
        }
        i += 1;
    }

    match (helper_span, return_span) {
        (Some(helper), Some(returned)) if helper.0 >= returned.0 => Some(helper),
        (_, Some(returned)) => Some(returned),
        (Some(helper), None) => Some(helper),
        (None, None) => None,
    }
}

pub fn api_definitions(src: &str) -> Vec<ApiDef> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if at(src, i, "--") || b[i] == b'#' || at(src, i, "/*") {
            i = skip_trivia(src, i);
            continue;
        }
        if b[i] == b'\'' || b[i] == b'"' {
            i = skip_string(src, i);
            continue;
        }
        if boundary(src, i, 6) && at(src, i, "DEFINE") {
            let mut j = skip_trivia(src, i + 6);
            if boundary(src, j, 3) && at(src, j, "API") {
                j = skip_trivia(src, j + 3);
                let mut overwrite = false;
                if boundary(src, j, "OVERWRITE".len()) && at(src, j, "OVERWRITE") {
                    overwrite = true;
                    j = skip_trivia(src, j + "OVERWRITE".len());
                } else if at(src, j, "IF NOT EXISTS") {
                    j = skip_trivia(src, j + "IF NOT EXISTS".len());
                }
                if matches!(b.get(j), Some(b'\'' | b'"')) {
                    let end = skip_string(src, j);
                    out.push(ApiDef {
                        path: src[j + 1..end - 1].to_owned(),
                        overwrite,
                        span: (j, end - j),
                    });
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{api_definitions, declaration_span};

    #[test]
    fn locates_declaration_helper_but_ignores_comments_and_strings() {
        let source = r#"
            -- fn::distime::declare::command({ id: "bad" })
            LET $example = "fn::distime::declare::command";
            RETURN fn::distime::declare::command({ id: "cmd" });
        "#;
        let span = declaration_span(source, "command")
            .expect("the declaration helper should be found");
        assert_eq!(
            &source[span.0..span.0 + span.1],
            "fn::distime::declare::command"
        );
    }

    #[test]
    fn falls_back_to_the_final_return_keyword_for_custom_declarations() {
        let source = "-- fn::distime::declare::event({})\nRETURN custom::event_declaration();";
        let span = declaration_span(source, "event")
            .expect("the final RETURN expression should be located");
        assert_eq!(&source[span.0..span.0 + span.1], "RETURN");
    }

    #[test]
    fn prefers_the_final_return_over_a_helper_in_an_earlier_function() {
        let source = r#"
            fn::example() { RETURN fn::distime::declare::event({ id: "old" }); };
            RETURN custom::event_declaration();
        "#;
        let span = declaration_span(source, "event")
            .expect("the final declaration return should be located");
        assert_eq!(&source[span.0..span.0 + span.1], "RETURN");
    }

    #[test]
    fn reads_api_paths_and_overwrite_modifier() {
        let definitions = api_definitions(
            r#"
            -- DEFINE API "/ignored/path"
            DEFINE API OVERWRITE "/economy/commands/buy" FOR post;
            DEFINE API IF NOT EXISTS "/economy/events/ready" FOR post;
            "#,
        );
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[0].path, "/economy/commands/buy");
        assert!(definitions[0].overwrite);
        assert_eq!(definitions[1].path, "/economy/events/ready");
        assert!(!definitions[1].overwrite);
    }
}
