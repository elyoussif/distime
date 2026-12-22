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
