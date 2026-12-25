use std::path::Path;

use tower_lsp_server::ls_types::Uri;

#[derive(Debug)]
pub enum DocKind {
    Command { name: String },
    View { name: String },
    Surql,
}

pub fn classify_uri(uri: &Uri) -> Option<DocKind> {
    let path = Path::new(uri.path().as_str());
    let components: Vec<&str> = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    let file = *components.last()?;

    if file.ends_with(".json") && components.len() >= 2 {
        let name = file.trim_end_matches(".json").to_owned();
        return match components[components.len() - 2] {
            "commands" => Some(DocKind::Command { name }),
            "views" => Some(DocKind::View { name }),
            _ => None,
        };
    }

    if file.ends_with(".surql")
        && components
            .iter()
            .any(|component| matches!(*component, "api" | "migrations"))
    {
        return Some(DocKind::Surql);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::{DocKind, classify_uri};
    use tower_lsp_server::ls_types::Uri;

    #[test]
    fn classifies_unified_feature_sources_as_surql_documents() {
        for path in [
            "file:///project/commands/hello.surql",
            "file:///project/views/shop.surql",
            "file:///project/events/message_create.surql",
            "file:///project/jobs/daily_report.surql",
        ] {
            let uri = path.parse::<Uri>().expect("URI should parse");
            assert!(
                matches!(classify_uri(&uri), Some(DocKind::Surql)),
                "{path} should be treated as a SurrealQL document"
            );
        }
    }

    #[test]
    fn preserves_legacy_api_and_migration_surql_classification() {
        for path in [
            "file:///project/api/commands/hello.surql",
            "file:///project/api/events/message_create.surql",
            "file:///project/migrations/R__functions.surql",
        ] {
            let uri = path.parse::<Uri>().expect("URI should parse");
            assert!(
                matches!(classify_uri(&uri), Some(DocKind::Surql)),
                "{path} should remain a SurrealQL document"
            );
        }
    }

    #[test]
    fn ignores_surql_files_outside_supported_source_folders() {
        for path in [
            "file:///project/assets/theme.surql",
            "file:///project/tests/fixture.surql",
            "file:///project/random.surql",
        ] {
            let uri = path.parse::<Uri>().expect("URI should parse");
            assert!(
                classify_uri(&uri).is_none(),
                "{path} should not be treated as an editor source"
            );
        }
    }

    #[test]
    fn keeps_legacy_json_declaration_classification() {
        let command = "file:///project/commands/hello.json"
            .parse::<Uri>()
            .unwrap();
        let view = "file:///project/views/shop.json"
            .parse::<Uri>()
            .unwrap();

        assert!(matches!(
            classify_uri(&command),
            Some(DocKind::Command { name }) if name == "hello"
        ));
        assert!(matches!(
            classify_uri(&view),
            Some(DocKind::View { name }) if name == "shop"
        ));
    }
}
