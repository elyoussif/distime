use std::path::Path;

use tower_lsp_server::ls_types::Uri;

#[derive(Debug)]
pub enum DocKind {
    Command { system: String, name: String },
    View { system: String, name: String },
    Events { system: String },
    Jobs { system: String },
    Migration { system: String },
}

pub fn classify_uri(uri: &Uri) -> Option<DocKind> {
    let path = Path::new(uri.path().as_str());
    let components: Vec<&str> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();

    let sys_idx = components.iter().position(|&c| c == "systems")?;
    let system = (*components.get(sys_idx + 1)?).to_string();
    let rest = &components[sys_idx + 2..];

    match rest {
        ["commands", file] if file.ends_with(".json") => Some(DocKind::Command {
            system,
            name: file.trim_end_matches(".json").to_string(),
        }),
        ["views", file] if file.ends_with(".json") => Some(DocKind::View {
            system,
            name: file.trim_end_matches(".json").to_string(),
        }),
        ["events.json"] => Some(DocKind::Events { system }),
        ["jobs.json"] => Some(DocKind::Jobs { system }),
        ["migrations", file] if file.ends_with(".surql") => Some(DocKind::Migration { system }),
        _ => None,
    }
}
