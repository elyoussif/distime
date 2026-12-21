use diagnostics::Error;
use manifest::{
    commands::transform_command,
    parsers::{parse_event, parse_job, parse_steps},
    views::transform_view,
};
use serde_json::{Map, Value};
use tower_lsp_server::ls_types::*;

use crate::lsp::{classify::DocKind, offset_to_position};

pub fn validate_source(kind: &DocKind, src: &str) -> diagnostics::Result<()> {
    match kind {
        DocKind::Command { system, name } => {
            let file = format!("systems/{system}/commands/{name}.json");
            transform_command(name, &file, src, system).map(|_| ())
        }
        DocKind::View { system, name } => {
            let file = format!("systems/{system}/views/{name}.json");
            let dir = std::path::Path::new("systems").join(system);
            let assets = manifest::build::scan_assets(&dir, system).unwrap_or_default();
            transform_view(name, &file, src, system, &assets).map(|_| ())
        }
        DocKind::Events { system } => {
            let file = format!("systems/{system}/events.json");

            let events: Map<String, Value> = serde_json::from_str(src).map_err(|e| {
                Error::manifest(&file, src)
                    .at(&[])
                    .message(format!("failed to read events.json for '{system}': {e}"))
                    .label("parsing error")
                    .build()
            })?;

            for (event_name, val) in events {
                let steps = parse_steps(
                    system,
                    val.get("steps"),
                    &file,
                    src,
                    std::slice::from_ref(&event_name),
                )?;
                parse_event(&event_name, steps, &file, src)?;
            }
            Ok(())
        }
        DocKind::Jobs { system } => {
            let file = format!("systems/{system}/jobs.json");
            let jobs: Map<String, Value> = serde_json::from_str(src).map_err(|e| {
                Error::manifest(&file, src)
                    .at(&[])
                    .message(format!("failed to read jobs.json for '{system}': {e}"))
                    .label("parsing error")
                    .build()
            })?;

            for (job_name, val) in jobs {
                let steps = parse_steps(
                    system,
                    val.get("steps"),
                    &file,
                    src,
                    std::slice::from_ref(&job_name),
                )?;
                let obj = val.as_object().ok_or_else(|| {
                    Error::manifest(&file, src)
                        .at(&[&job_name])
                        .message("job entry must be an object")
                        .build()
                })?;
                parse_job(&job_name, steps, &file, src, obj)?;
            }
            Ok(())
        }
        DocKind::Migration { .. } => Ok(()),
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
            // Fallback for raw serde_json syntax errors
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
