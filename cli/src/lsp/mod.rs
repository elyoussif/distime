use dashmap::DashMap;
use database::schema::Schema;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tower_lsp_server::{Client, LanguageServer, LspService, Server, jsonrpc::Result, ls_types::*};

use crate::lsp::classify::{DocKind, classify_uri};

pub mod classify;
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
pub async fn run() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(|client| Backend {
        client,
        documents: DashMap::new(),
        schemas: DashMap::new(),
    });
    Server::new(stdin, stdout, socket).serve(service).await;
}

static NEXT_DOCUMENT_GENERATION: AtomicU64 = AtomicU64::new(0);

struct OpenDocument {
    version: i32,
    generation: u64,
    text: String,
}

fn document_snapshot_is_current(
    current: Option<(i32, u64)>,
    version: i32,
    generation: u64,
) -> bool {
    current == Some((version, generation))
}

pub struct Backend {
    client: Client,
    documents: DashMap<Uri, OpenDocument>,
    schemas: DashMap<String, Arc<Schema>>,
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
        let version = params.text_document.version;
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        let generation = NEXT_DOCUMENT_GENERATION.fetch_add(1, Ordering::Relaxed);
        self.documents.insert(
            uri.clone(),
            OpenDocument {
                version,
                generation,
                text: text.clone(),
            },
        );
        self.lint_document(uri, version, generation, &text).await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        let text = params
            .content_changes
            .pop()
            .map(|change| change.text)
            .unwrap_or_else(|| self.buffer(&uri));
        let generation = NEXT_DOCUMENT_GENERATION.fetch_add(1, Ordering::Relaxed);
        self.documents.insert(
            uri.clone(),
            OpenDocument {
                version,
                generation,
                text: text.clone(),
            },
        );
        self.lint_document(uri, version, generation, &text).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        self.documents.remove(&params.text_document.uri);
        self.client
            .publish_diagnostics(params.text_document.uri, Vec::new(), None)
            .await;
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let Some(DocKind::Surql) = classify_uri(uri) else {
            return Ok(None);
        };
        let text = self.buffer(uri);
        let offset = position_to_offset(&text, params.text_document_position.position);
        let chain = surql::chain_before(&text, offset);
        let statement = surql::statement_before(&text, offset);
        let schema = self.schema_for().await;
        let api_kind = surql::api_kind_for_uri(uri);
        let api_scope = surql::api_scope_at(&text, offset);
        let items = match surql::function_at(&text, offset) {
            Some(f) => {
                let mut items = surql::completions_with_scope(
                    &chain,
                    &statement,
                    schema.as_deref(),
                    None,
                    None,
                );
                items.extend(surql::param_completions(&chain, &f));
                items
            }
            None => surql::completions_with_scope(
                &chain,
                &statement,
                schema.as_deref(),
                api_kind,
                api_scope.as_ref(),
            ),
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

        let api_kind = surql::api_kind_for_uri(uri);
        let api_scope = surql::api_scope_at(&text, offset);
        let markdown = match &scope {
            Some(f) => surql::hover_param(&chain, f).or_else(|| {
                surql::hover_with_scope(&chain, &statement, schema.as_deref(), None, None)
            }),
            None => surql::hover_with_scope(
                &chain,
                &statement,
                schema.as_deref(),
                api_kind,
                api_scope.as_ref(),
            ),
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
        if matches!(
            classify_uri(&params.text_document.uri),
            Some(DocKind::Surql)
        ) {
            self.schemas.remove(manifest::project::APPLICATION_NAME);
        }
    }
}

impl Backend {
    async fn lint_document(&self, uri: Uri, version: i32, generation: u64, src: &str) {
        let Some(DocKind::Surql) = classify_uri(&uri) else {
            return;
        };
        let Some(api_kind) = surql::api_kind_for_uri(&uri) else {
            return;
        };
        let mut issues = surql::context_diagnostics(src, api_kind);
        issues.extend(surql::route_param_diagnostics(src));
        let diagnostics = issues
            .into_iter()
            .map(|(start, end, message)| Diagnostic {
                range: Range::new(offset_to_position(src, start), offset_to_position(src, end)),
                severity: Some(DiagnosticSeverity::WARNING),
                source: Some("distime".to_string()),
                message,
                ..Default::default()
            })
            .collect();
        let current = self
            .documents
            .get(&uri)
            .map(|document| (document.version, document.generation));
        if !document_snapshot_is_current(current, version, generation) {
            return;
        }

        self.client
            .publish_diagnostics(uri, diagnostics, Some(version))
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

    fn buffer(&self, uri: &Uri) -> String {
        self.documents
            .get(uri)
            .map(|document| document.text.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod document_version_tests {
    use super::{document_snapshot_is_current, offset_to_position, position_to_offset};
    use tower_lsp_server::ls_types::Position;

    #[test]
    fn stale_diagnostics_are_discarded_after_edits_close_and_reopen() {
        assert!(document_snapshot_is_current(Some((7, 10)), 7, 10));
        assert!(!document_snapshot_is_current(Some((8, 11)), 7, 10));
        assert!(!document_snapshot_is_current(None, 7, 10));
        // A client may reopen a document at a reused LSP version. The local
        // generation still distinguishes the new snapshot from old lint work.
        assert!(!document_snapshot_is_current(Some((7, 12)), 7, 10));
    }

    #[test]
    fn source_offsets_round_trip_using_lsp_utf16_columns() {
        let source = "a😀b\\nnext";
        let position = Position::new(0, 3);
        let offset = position_to_offset(source, position);
        assert_eq!(offset, 5);
        assert_eq!(offset_to_position(source, offset), position);
    }
}

