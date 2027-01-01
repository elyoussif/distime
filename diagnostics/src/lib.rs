pub use miette::GraphicalReportHandler;
use miette::{Diagnostic, SourceSpan};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error, Diagnostic)]
pub enum Error {
    #[error(transparent)]
    #[diagnostic(transparent)]
    Manifest(Box<manifest::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Engine(Box<engine::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Discord(Box<discord::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Project(Box<project::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Internal(Box<internal::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    CommitOutcomeUnknown(Box<internal::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    ApiResolution(Box<api_resolution::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    ApiSource(Box<api_source::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Contract(Box<contract::Error>),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Migration(Box<migration::Error>),

    #[error("{} problem(s) found", .0.len())]
    #[diagnostic(code(distime::DTM_1000))]
    Batch(#[related] Vec<Error>),
}

const _: () = assert!(std::mem::size_of::<Error>() <= 32);

impl Error {
    pub fn manifest(file: impl Into<String>, src: impl Into<String>) -> manifest::Builder {
        manifest::Builder::new(file, src)
    }

    pub fn render(
        system: impl Into<String>,
        view: impl Into<String>,
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::Discord(Box::new(discord::Error::Render {
            system: system.into(),
            view: view.into(),
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn outbound(
        system: impl Into<String>,
        what: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::Discord(Box::new(discord::Error::Outbound {
            system: system.into(),
            what: what.into(),
            reason: reason.into(),
        }))
    }

    pub fn handler(
        system: impl Into<String>,
        handler: impl Into<String>,
        source: Box<dyn std::error::Error + Send + Sync>,
        help: impl Into<String>,
    ) -> Self {
        Self::Engine(Box::new(engine::Error::Handler {
            system: system.into(),
            handler: handler.into(),
            source,
            help: help.into(),
        }))
    }

    pub fn endpoint(
        system: impl Into<String>,
        endpoint: impl Into<String>,
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::Engine(Box::new(engine::Error::Endpoint {
            system: system.into(),
            endpoint: endpoint.into(),
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn job(
        system: impl Into<String>,
        job: impl Into<String>,
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::Engine(Box::new(engine::Error::Job {
            system: system.into(),
            job: job.into(),
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn project(message: impl Into<String>, help: impl Into<String>) -> Self {
        Self::Project(Box::new(project::Error {
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn api_resolution(message: impl Into<String>, help: impl Into<String>) -> Self {
        Self::ApiResolution(Box::new(api_resolution::Error::Plain {
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn api_resolution_source(
        file: &std::path::Path,
        src: &str,
        span: (usize, usize),
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::ApiResolution(Box::new(api_resolution::Error::Source {
            src: miette::NamedSource::new(file.display().to_string(), src.to_owned()),
            span: miette::SourceSpan::new(span.0.into(), span.1),
            message: message.into(),
            label: "declaration".into(),
            help: help.into(),
        }))
    }

    pub fn api_source(message: impl Into<String>, help: impl Into<String>) -> Self {
        Self::ApiSource(Box::new(api_source::Error {
            message: message.into(),
            help: help.into(),
        }))
    }

    pub fn contract_source(
        file: &std::path::Path,
        src: &str,
        span: (usize, usize),
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::Contract(Box::new(contract::Error {
            src: miette::NamedSource::new(file.display().to_string(), src.to_owned()),
            span: miette::SourceSpan::new(span.0.into(), span.1),
            message: message.into(),
            label: "here".into(),
            help: help.into(),
        }))
    }

    pub fn migration(message: impl Into<String>, help: impl Into<String>) -> Self {
        let message = message.into();
        let help = help.into();
        let error = if message.contains("was edited after it ran") {
            migration::Error::Edited { message, help }
        } else {
            migration::Error::Failed { message, help }
        };
        Self::Migration(Box::new(error))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(Box::new(internal::Error {
            message: message.into(),
        }))
    }

    /// The database may have committed even though its acknowledgement was lost.
    /// Callers must fail closed and must not compensate or replay the operation.
    pub fn commit_outcome_unknown(message: impl Into<String>) -> Self {
        Self::CommitOutcomeUnknown(Box::new(internal::Error {
            message: message.into(),
        }))
    }

    pub fn is_commit_outcome_unknown(&self) -> bool {
        matches!(self, Self::CommitOutcomeUnknown(_))
    }

    pub fn batch(errors: Vec<Error>) -> Self {
        Self::Batch(errors)
    }

    pub fn source(
        file: &std::path::Path,
        src: &str,
        span: (usize, usize),
        message: impl Into<String>,
        help: impl Into<String>,
    ) -> Self {
        Self::Manifest(Box::new(manifest::Error {
            src: miette::NamedSource::new(file.display().to_string(), src.to_owned()),
            span: miette::SourceSpan::new(span.0.into(), span.1),
            message: message.into(),
            label: "here".into(),
            help: help.into(),
        }))
    }
}

pub mod manifest {
    use crate::Error as TopError;
    use miette::{NamedSource, SourceSpan};

    // honestly speaking, this can be a very good place to make this an enum
    // classes of errors inside the enum would be very good
    #[derive(thiserror::Error, Debug, miette::Diagnostic)]
    #[error("{message}")]
    #[diagnostic(code(distime::DTM_4001))]
    pub struct Error {
        #[source_code]
        pub src: NamedSource<String>,
        #[label("{label}")]
        pub span: SourceSpan,
        pub message: String,
        pub label: String,
        #[help]
        pub help: String,
    }

    // The Builder
    pub struct Builder {
        file: String,
        src: String,
        path: Vec<String>,
        message: Option<String>,
        label: Option<String>,
        help: Option<String>,
    }

    impl Builder {
        pub fn new(file: impl Into<String>, src: impl Into<String>) -> Self {
            Self {
                file: file.into(),
                src: src.into(),
                path: Vec::new(),
                message: None,
                label: None,
                help: None,
            }
        }

        pub fn at(mut self, path: &[&str]) -> Self {
            self.path = path.iter().map(|s| s.to_string()).collect();
            self
        }

        pub fn at_path(mut self, path: &[String]) -> Self {
            self.path = path.to_vec();
            self
        }

        pub fn message(mut self, msg: impl Into<String>) -> Self {
            self.message = Some(msg.into());
            self
        }

        pub fn label(mut self, lbl: impl Into<String>) -> Self {
            self.label = Some(lbl.into());
            self
        }

        pub fn help(mut self, hlp: impl Into<String>) -> Self {
            self.help = Some(hlp.into());
            self
        }

        pub fn build(self) -> TopError {
            let path_refs: Vec<&str> = self.path.iter().map(|s| s.as_str()).collect();
            let span = crate::locate(&self.src, &path_refs)
                .unwrap_or_else(|| SourceSpan::new(0.into(), 0));

            TopError::Manifest(Box::new(Error {
                src: NamedSource::new(self.file, self.src),
                span,
                message: self.message.unwrap_or_else(|| "invalid manifest".into()),
                label: self.label.unwrap_or_else(|| "here".into()),
                help: self
                    .help
                    .unwrap_or_else(|| "check the distime documentation".into()),
            }))
        }
    }
}

pub mod engine {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    pub enum Error {
        #[error("handler '{handler}' failed")]
        #[diagnostic(code(distime::DTM_7001))]
        Handler {
            system: String,
            handler: String,
            #[source]
            source: Box<dyn std::error::Error + Send + Sync>,
            #[help]
            help: String,
        },
        // `message` was previously never rendered.
        #[error("endpoint '{endpoint}' in system '{system}' failed: {message}")]
        #[diagnostic(code(distime::DTM_2001), help("{help}"))]
        Endpoint {
            system: String,
            endpoint: String,
            message: String,
            help: String,
        },
        #[error("job '{job}' in system '{system}' failed: {message}")]
        #[diagnostic(code(distime::DTM_7002), help("{help}"))]
        Job {
            system: String,
            job: String,
            message: String,
            help: String,
        },
    }
}

pub mod discord {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    pub enum Error {
        #[error("view '{view}' failed: {message}")]
        #[diagnostic(code(distime::DTM_4002), help("{help}"))]
        Render {
            system: String,
            view: String,
            message: String,
            help: String,
        },
        // `reason` was previously never rendered.
        #[error("outbound {what} failed in system '{system}': {reason}")]
        #[diagnostic(code(distime::DTM_7003))]
        Outbound {
            system: String,
            what: String,
            reason: String,
        },
    }
}

pub mod project {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    #[error("{message}")]
    #[diagnostic(code(distime::DTM_1024), help("{help}"))]
    pub struct Error {
        pub message: String,
        pub help: String,
    }
}

pub mod internal {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    #[error("{message}")]
    #[diagnostic(code(distime::DTM_7099))]
    pub struct Error {
        pub message: String,
    }
}

/// Points at the offending `key: value` pair.
///   - path resolves   → the whole pair, key quote through value end
///   - key is missing  → the deepest container that DOES exist
///   - not JSON at all → line search, then the first line
pub fn locate(source: &str, path: &[&str]) -> Option<SourceSpan> {
    if path.is_empty() {
        return first_line_span(source);
    }
    if let Ok(root) = json_spanned_value::from_str(source) {
        return Some(span_of_path(&root, path));
    }
    let target = path[path.len() - 1];
    for (i, line) in source.lines().enumerate() {
        if line.contains(&format!("\"{target}\"")) || line.contains(target) {
            return line_span_at_index(source, i);
        }
    }
    first_line_span(source)
}

fn span_of_path(root: &json_spanned_value::spanned::Value, path: &[&str]) -> SourceSpan {
    let mut current = root;
    let mut best = root.span();
    for seg in path {
        match current.get_ref() {
            json_spanned_value::Value::Object(map) => match map.get_key_value(*seg) {
                Some((k, v)) => {
                    best = (k.span().0, v.span().1);
                    current = v;
                }
                None => break,
            },
            json_spanned_value::Value::Array(arr) => {
                if let Ok(idx) = seg.parse::<usize>()
                    && let Some(item) = arr.get(idx)
                {
                    best = item.span();
                    current = item;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    SourceSpan::new(best.0.into(), best.1.saturating_sub(best.0))
}

fn line_span_at_index(source: &str, index: usize) -> Option<SourceSpan> {
    let mut offset = 0;
    for (i, text) in source.split_inclusive('\n').enumerate() {
        if i == index {
            return line_span_at(source, offset);
        }
        offset += text.len();
    }
    None
}

/// The trimmed source line containing byte offset `at`.
fn line_span_at(source: &str, at: usize) -> Option<SourceSpan> {
    let at = at.min(source.len());
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = source[at..].find('\n').map_or(source.len(), |i| at + i);
    let line = &source[start..end];
    let indent = line.len() - line.trim_start().len();
    let body = line.trim();
    if body.is_empty() {
        return None;
    }
    Some(SourceSpan::new((start + indent).into(), body.len()))
}

fn first_line_span(source: &str) -> Option<SourceSpan> {
    line_span_at(source, 0)
}

// ------------------------------------------------------------ "did you mean"

/// Closest candidate within a small edit distance, for `help` text.
pub fn suggest<'a>(input: &str, candidates: &[&'a str]) -> Option<&'a str> {
    candidates
        .iter()
        .map(|candidate| (edit_distance(input, candidate), *candidate))
        .filter(|(distance, candidate)| *distance <= (candidate.len() / 3).max(2))
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(up + 1);
            diagonal = up;
        }
    }
    row[b.len()]
}

pub mod api_resolution {
    use miette::{NamedSource, SourceSpan};

    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    pub enum Error {
        #[error("{message}")]
        #[diagnostic(code(distime::DTM_2024), help("{help}"))]
        Plain { message: String, help: String },

        #[error("{message}")]
        #[diagnostic(code(distime::DTM_2024), help("{help}"))]
        Source {
            #[source_code]
            src: NamedSource<String>,
            #[label("{label}")]
            span: SourceSpan,
            message: String,
            label: String,
            help: String,
        },
    }
}

pub mod api_source {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    #[error("{message}")]
    #[diagnostic(code(distime::DTM_2025), help("{help}"))]
    pub struct Error {
        pub message: String,
        pub help: String,
    }
}

pub mod contract {
    use miette::{NamedSource, SourceSpan};

    #[derive(thiserror::Error, Debug, miette::Diagnostic)]
    #[error("{message}")]
    #[diagnostic(code(distime::DTM_3001), help("{help}"))]
    pub struct Error {
        #[source_code]
        pub src: NamedSource<String>,
        #[label("{label}")]
        pub span: SourceSpan,
        pub message: String,
        pub label: String,
        pub help: String,
    }
}

pub mod migration {
    #[derive(Debug, thiserror::Error, miette::Diagnostic)]
    pub enum Error {
        #[error("{message}")]
        #[diagnostic(code(distime::DTM_5001), help("{help}"))]
        Failed { message: String, help: String },
        #[error("{message}")]
        #[diagnostic(code(distime::DTM_5012), help("{help}"))]
        Edited { message: String, help: String },
    }
}

#[cfg(test)]
mod diagnostic_code_tests {
    use super::{Diagnostic, Error};

    #[test]
    fn public_diagnostic_codes_are_stable() {
        let cases = [
            (
                Error::project("project check failed", "fix the project"),
                "distime::DTM_1024",
            ),
            (
                Error::api_resolution("route not found", "define an API"),
                "distime::DTM_2024",
            ),
            (
                Error::api_resolution_source(
                    std::path::Path::new("commands/buy.surql"),
                    "RETURN fn::distime::declare::command({ id: \"cmd\" });",
                    (7, 29),
                    "no API handler is defined at '/cmd'",
                    "define the matching API in this feature source",
                ),
                "distime::DTM_2024",
            ),
            (
                Error::api_source("API source failed", "check the API definition"),
                "distime::DTM_2025",
            ),
            (
                Error::contract_source(
                    std::path::Path::new("api.surql"),
                    "DEFINE API \"/x\" FOR get;",
                    (0, 10),
                    "invalid contract",
                    "use FOR post and PERMISSIONS NONE",
                ),
                "distime::DTM_3001",
            ),
            (
                Error::migration("migration failed", "inspect the migration"),
                "distime::DTM_5001",
            ),
            (
                Error::migration(
                    "migration 'V1.surql' was edited after it ran",
                    "write a new migration",
                ),
                "distime::DTM_5012",
            ),
            (
                Error::endpoint(
                    "system",
                    "/route",
                    "invocation failed",
                    "inspect the endpoint",
                ),
                "distime::DTM_2001",
            ),
            (
                Error::internal("unexpected runtime failure"),
                "distime::DTM_7099",
            ),
        ];

        for (error, expected) in cases {
            assert_eq!(
                error.code().map(|code| code.to_string()).as_deref(),
                Some(expected)
            );
        }
    }
}
