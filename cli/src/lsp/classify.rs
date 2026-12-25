use std::path::Path;

use tower_lsp_server::ls_types::Uri;

#[derive(Debug)]
pub enum DocKind {
    Surql,
}

pub fn classify_uri(uri: &Uri) -> Option<DocKind> {
    let path = Path::new(uri.path().as_str());
    let components: Vec<&str> = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    let file = *components.last()?;

    if file.ends_with(".json") || !file.ends_with(".surql") {
        return None;
    }
    // The separate api/ directory is retired. A legacy API path must not be
    // accidentally recognized just because its last directory is "commands".
    if components.contains(&"api") {
        return None;
    }

    let parent = components.iter().rev().nth(1).copied()?;
    matches!(
        parent,
        "commands" | "views" | "events" | "jobs" | "migrations"
    )
    .then_some(DocKind::Surql)
}

#[cfg(test)]
mod tests {
    use super::{DocKind, classify_uri};
    use tower_lsp_server::ls_types::Uri;

    fn is_surql(path: &str) -> bool {
        let uri = path.parse::<Uri>().expect("URI should parse");
        matches!(classify_uri(&uri), Some(DocKind::Surql))
    }

    #[test]
    fn classifies_all_unified_feature_sources_and_migrations() {
        for path in [
            "file:///project/commands/hello.surql",
            "file:///project/views/shop.surql",
            "file:///project/events/message_create.surql",
            "file:///project/jobs/daily_report.surql",
            "file:///project/migrations/V1__schema.surql",
        ] {
            assert!(is_surql(path), "{path} should be a SurrealQL document");
        }
    }

    #[test]
    fn rejects_retired_json_and_separate_api_sources() {
        for path in [
            "file:///project/commands/hello.json",
            "file:///project/views/shop.json",
            "file:///project/api/commands/hello.surql",
            "file:///project/api/events/message_create.surql",
        ] {
            assert!(!is_surql(path), "{path} belongs to a retired layout");
        }
    }

    #[test]
    fn ignores_surql_files_outside_supported_source_folders() {
        for path in [
            "file:///project/assets/theme.surql",
            "file:///project/tests/fixture.surql",
            "file:///project/random.surql",
        ] {
            assert!(!is_surql(path), "{path} is not an editor source");
        }
    }
}
