use dashmap::DashMap;
use database::schema::Schema;
use serde_json::Value;
use std::{path::Path, sync::Arc};
use tower_lsp_server::{Client, LanguageServer, LspService, Server, jsonrpc::Result, ls_types::*};

use crate::lsp::classify::{DocKind, classify_uri};

pub mod classify;
pub mod diagnostics;
pub mod surql;

/// LSP Position (UTF-16 units) → byte offset.
fn position_to_offset(src: &str, pos: Position) -> usize {
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (i, ch) in src.char_indices() {
        if line == pos.line {
            break;
        }
        if ch == '\n' {
            line += 1;
            line_start = i + ch.len_utf8();
        }
    }
    if line != pos.line {
        return src.len();
    }
    let mut units = 0u32;
    for (j, c) in src[line_start..].char_indices() {
        if units >= pos.character {
            return line_start + j;
        }
        units += c.len_utf16() as u32;
    }
    src[line_start..]
        .find('\n')
        .map(|i| line_start + i)
        .unwrap_or(src.len())
}

/// Converts a UTF-8 byte offset into an LSP Position (0-based line, UTF-16 code units).
fn offset_to_position(src: &str, byte_offset: usize) -> Position {
    let clamped = byte_offset.min(src.len());
    let prefix = &src[..clamped];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let col_utf16 = src[line_start..clamped].encode_utf16().count() as u32;
    Position::new(line, col_utf16)
}
fn extract_serde_line_col(msg: &str) -> Option<(u32, u32)> {
    let (_, after_line) = msg.split_once("line ")?;
    let (line_str, after_col) = after_line.split_once(" column ")?;
    let col_str: String = after_col
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    Some((line_str.parse().ok()?, col_str.parse().ok()?))
}
pub async fn run() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(|client| Backend {
        client,
        documents: DashMap::new(),
        schemas: DashMap::new(),
        kinds: DashMap::new(),
    });
    Server::new(stdin, stdout, socket).serve(service).await;
}

pub struct Backend {
    client: Client,
    documents: DashMap<Uri, String>,
    schemas: DashMap<String, Arc<Schema>>,
    kinds: DashMap<String, Vec<&'static str>>,
}

impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::Supported(true)),
                        ..Default::default()
                    },
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![
                        "\"".to_string(),
                        ":".to_string(),
                        ".".to_string(),
                        "$".to_string(),
                    ]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "distime-lsp".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            offset_encoding: None,
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "distime LSP initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        self.documents.insert(uri.clone(), text.clone());
        self.lint_document(uri, &text).await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(change) = params.content_changes.pop() {
            self.documents.insert(uri.clone(), change.text.clone());
            self.lint_document(uri, &change.text).await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        self.documents.remove(&params.text_document.uri);
        self.client
            .publish_diagnostics(params.text_document.uri, Vec::new(), None)
            .await;
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let Some(text) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };

        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Ok(None);
        };

        let Ok(mut formatted) = serde_json::to_string_pretty(&value) else {
            return Ok(None);
        };
        formatted.push('\n');

        let end = offset_to_position(&text, text.len());
        Ok(Some(vec![TextEdit {
            range: Range::new(Position::new(0, 0), end),
            new_text: formatted,
        }]))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let Some(kind) = classify_uri(uri) else {
            return Ok(None);
        };
        let items = match &kind {
            DocKind::Surql => {
                let text = self.buffer(uri);
                let offset = position_to_offset(&text, params.text_document_position.position);
                let chain = surql::chain_before(&text, offset);
                let statement = surql::statement_before(&text, offset);
                let schema = self.schema_for().await;
                match surql::function_at(&text, offset) {
                    Some(f) if f.public => surql::param_completions(&chain, &f),
                    Some(f) => {
                        let kinds = self.kinds_for(&f.name);
                        surql::completions(&chain, &statement, schema.as_deref(), &kinds)
                    }
                    None => surql::completions(&chain, &statement, schema.as_deref(), &[]),
                }
            }
            other => declaration_completions(other),
        };
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let pos = params.text_document_position_params;
        let uri = &pos.text_document.uri;
        let Some(DocKind::Surql) = classify_uri(uri) else {
            return Ok(None);
        };
        let text = self.buffer(uri);
        let offset = position_to_offset(&text, pos.position);
        let chain = surql::chain_before(&text, offset);
        if chain.is_empty() {
            return Ok(None);
        }
        let statement = surql::statement_before(&text, offset);
        let schema = self.schema_for().await;
        let scope = surql::function_at(&text, offset);

        let markdown = match &scope {
            Some(f) if f.public => surql::hover_param(&chain, f)
                .or_else(|| surql::hover(&chain, &statement, schema.as_deref(), &[])),
            Some(f) => {
                let kinds = self.kinds_for(&f.name);
                surql::hover(&chain, &statement, schema.as_deref(), &kinds)
            }
            None => surql::hover(&chain, &statement, schema.as_deref(), &[]),
        };
        Ok(markdown.map(|value| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: None,
        }))
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        self.kinds.clear();
        if matches!(
            classify_uri(&params.text_document.uri),
            Some(DocKind::Surql)
        ) {
            self.schemas.remove(manifest::project::APPLICATION_NAME);
        }
    }
}

impl Backend {
    async fn lint_document(&self, uri: Uri, src: &str) {
        let Some(kind) = classify_uri(&uri) else {
            return;
        };
        let diagnostics = match &kind {
            DocKind::Surql => {
                let mut out = Vec::new();
                for scope in surql::functions(src) {
                    if scope.public {
                        continue;
                    }
                    let kinds = self.kinds_for(&scope.name);
                    let body = &src[scope.body_start..scope.body_end.min(src.len())];
                    for (start, end, message) in surql::ctx_diagnostics(body, &kinds) {
                        out.push(Diagnostic {
                            range: Range::new(
                                offset_to_position(src, scope.body_start + start),
                                offset_to_position(src, scope.body_start + end),
                            ),
                            severity: Some(DiagnosticSeverity::WARNING),
                            source: Some("distime".to_string()),
                            message,
                            ..Default::default()
                        });
                    }
                }
                out
            }
            other => match diagnostics::validate_source(other, src) {
                Ok(()) => Vec::new(),
                Err(report) => vec![diagnostics::error_to_diagnostic(&report, src)],
            },
        };
        self.client
            .publish_diagnostics(uri, diagnostics, None)
            .await;
    }

    async fn schema_for(&self) -> Option<Arc<Schema>> {
        let application = manifest::project::APPLICATION_NAME;
        if let Some(hit) = self.schemas.get(application) {
            return Some(hit.clone());
        }
        let schema = database::schema::for_application(Path::new("."))
            .await
            .ok()?;
        let schema = Arc::new(schema);
        self.schemas.insert(application.to_owned(), schema.clone());
        Some(schema)
    }

    fn kinds_for(&self, handler: &str) -> Vec<&'static str> {
        if let Some(hit) = self.kinds.get(handler) {
            return hit.clone();
        }
        let kinds = surql::kinds_for(handler);
        self.kinds.insert(handler.to_owned(), kinds.clone());
        kinds
    }

    fn buffer(&self, uri: &Uri) -> String {
        self.documents
            .get(uri)
            .map(|d| d.clone())
            .unwrap_or_default()
    }
}

/// Top-level JSON declaration hints. Validation still comes from the
/// same transformation functions used when the application is loaded.
fn declaration_completions(kind: &DocKind) -> Vec<CompletionItem> {
    let fields: &[(&str, &str)] = match kind {
        DocKind::Command { .. } => &[
            ("description", "Required Discord slash-command description"),
            ("options", "Discord slash-command options or subcommands"),
            ("render", "Optional view rendered from the API response"),
            ("nsfw", "Discord-native age-restricted command flag"),
            ("default_member_permissions", "Discord permission bitfield"),
            (
                "default_permission",
                "Discord-native legacy permission flag",
            ),
            ("dm_permission", "Discord-native legacy DM permission flag"),
            ("contexts", "Discord-native command contexts"),
            ("integration_types", "Discord-native installation contexts"),
        ],
        DocKind::View { .. } => &[
            (
                "type",
                "Root component type; defaults to container; modal is also supported",
            ),
            ("components", "Discord component tree"),
            ("accent_color", "Container accent color"),
            (
                "empty",
                "Optional fallback when the rendered row set is empty",
            ),
            ("title", "Required title for a modal view"),
            ("id", "Required three-grapheme identifier for a modal view"),
        ],
        DocKind::Surql => return Vec::new(),
    };

    fields
        .iter()
        .map(|(name, description)| CompletionItem {
            label: (*name).to_string(),
            kind: Some(CompletionItemKind::PROPERTY),
            detail: Some((*description).to_string()),
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::declaration_completions;
    use crate::lsp::classify::DocKind;

    fn labels(kind: DocKind) -> Vec<String> {
        declaration_completions(&kind)
            .into_iter()
            .map(|item| item.label)
            .collect()
    }

    #[test]
    fn command_completions_use_current_declaration_fields() {
        let fields = labels(DocKind::Command {
            name: "hello".to_owned(),
        });
        assert!(fields.contains(&"description".to_owned()));
        assert!(fields.contains(&"options".to_owned()));
        assert!(fields.contains(&"render".to_owned()));
        for retired in ["steps", "defer", "cooldown"] {
            assert!(!fields.contains(&retired.to_owned()));
        }
    }

    #[test]
    fn view_completions_use_current_declaration_fields() {
        let fields = labels(DocKind::View {
            name: "board".to_owned(),
        });
        assert!(fields.contains(&"type".to_owned()));
        assert!(fields.contains(&"components".to_owned()));
        assert!(fields.contains(&"empty".to_owned()));
        for retired in [
            "steps",
            "params",
            "defer",
            "cooldown",
            "owner_only",
            "limit",
            "ttl",
        ] {
            assert!(!fields.contains(&retired.to_owned()));
        }
    }
}
