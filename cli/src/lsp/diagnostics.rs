use diagnostics::Error;
use manifest::{
    commands::transform_command,
    views::transform_view,
};
use std::path::Path;
use tower_lsp_server::ls_types::*;

use crate::lsp::{classify::DocKind, offset_to_position};

pub fn validate_source(kind: &DocKind, src: &str) -> diagnostics::Result<()> {
    match kind {
        DocKind::Command { name } => {
            let file = format!("commands/{name}.json");
            transform_command(
                name,
                &file,
                src,
                manifest::project::APPLICATION_NAME,
            )
            .map(|_| ())
        }
        DocKind::View { name } => {
            let file = format!("views/{name}.json");
            let application = manifest::project::APPLICATION_NAME;
            let assets = manifest::build::scan_assets(Path::new("."), application)
                .unwrap_or_default();
            transform_view(name, &file, src, application, &assets).map(|_| ())
        }
        DocKind::Surql => Ok(()),
    }
}

pub fn error_to_diagnostic(error: &diagnostics::Error, src: &str) -> Diagnostic {
    match error {
        Error::Manifest(m) => {
            let diagnostics::manifest::Error {
                span,
                message,
                help,
                ..
            } = &**m;

            let start = offset_to_position(src, span.offset());
            let end = offset_to_position(src, span.offset() + span.len());
            let full_msg = if help.is_empty() {
                message.clone()
            } else {
                format!("{message}\nhelp: {help}")
            };

            Diagnostic {
                range: Range::new(start, end),
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("distime".to_string()),
                message: full_msg,
                ..Default::default()
            }
        }
        _ => {
            let msg = error.to_string();
            let range = super::extract_serde_line_col(&msg)
                .map(|(line, col)| {
                    let pos = Position::new(line.saturating_sub(1), col.saturating_sub(1));
                    Range::new(pos, pos)
                })
                .unwrap_or_else(|| Range::new(Position::new(0, 0), Position::new(0, 1)));

            Diagnostic {
                range,
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("distime".to_string()),
                message: msg,
                ..Default::default()
            }
        }
    }
}
