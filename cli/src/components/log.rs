//! tracing wears the same palette as ui, so `run` reads like the CLI instead
//! of a log file. `--verbose` swaps this out for the stock formatter.

use std::{
    collections::VecDeque,
    fmt,
    io::{self, Write},
    sync::{Arc, Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tracing::{Event, Subscriber};
use tracing_subscriber::{
    fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter, format::Writer},
    registry::LookupSpan,
};

use super::theme::Theme;

#[derive(Default)]
struct Fields {
    message: Option<String>,
    pairs: Vec<(String, String)>,
}

impl Fields {
    fn put(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = Some(value);
        } else {
            self.pairs.push((name.to_owned(), value));
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        self.put(field.name(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.put(field.name(), value.to_owned());
    }
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.put(field.name(), value.to_string());
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.put(field.name(), value.to_string());
    }
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.put(field.name(), value.to_string());
    }
}

/// These render bare (`audit`, `event`, `240ms`); everything else keeps its
/// key so an unfamiliar field is never ambiguous.
const BARE: &[&str] = &["system", "lane", "route", "job", "event", "handler"];

pub struct DistimeFormat {
    pub theme: Theme,
}

impl<S, N> FormatEvent<S, N> for DistimeFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let t = self.theme;
        let mut fields = Fields::default();
        event.record(&mut fields);

        let (glyph, style) = match *event.metadata().level() {
            tracing::Level::ERROR => (t.glyphs.fail, t.fail),
            tracing::Level::WARN => (t.glyphs.warn, t.warn),
            tracing::Level::INFO => (t.glyphs.item, t.accent),
            _ => (t.glyphs.dot, t.muted),
        };

        write!(writer, "{} ", t.paint(style, glyph))?;
        if let Some(message) = &fields.message {
            write!(writer, "{message}")?;
        }

        // system first, then the rest in recorded order.
        let mut ordered: Vec<&(String, String)> = Vec::with_capacity(fields.pairs.len());
        ordered.extend(fields.pairs.iter().filter(|(k, _)| k == "system"));
        ordered.extend(fields.pairs.iter().filter(|(k, _)| k != "system"));

        for (key, value) in ordered {
            let rendered = match key.as_str() {
                "ms" => format!("{value}ms"),
                k if BARE.contains(&k) => value.clone(),
                k => format!("{k}={value}"),
            };
            write!(
                writer,
                " {} {}",
                t.paint(t.muted, t.glyphs.dot),
                t.paint(t.muted, &rendered)
            )?;
        }
        writeln!(writer)
    }
}

const LOG_CAPACITY: usize = 500;
const LOG_BYTES: usize = 128 * 1024;
const LOG_BROADCAST_CAPACITY: usize = 256;
const MAX_LOG_LINE_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LogEntry {
    pub sequence: u64,
    pub line: String,
}

#[derive(Default)]
struct LogState {
    next_sequence: u64,
    bytes: usize,
    entries: VecDeque<LogEntry>,
}

/// A bounded in-memory log history with a bounded live broadcast channel.
/// Entries are retained only for the lifetime of the runtime process.
#[derive(Clone)]
pub struct LogBuffer {
    state: Arc<Mutex<LogState>>,
    sender: broadcast::Sender<LogEntry>,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl LogBuffer {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(LOG_BROADCAST_CAPACITY);
        Self {
            state: Arc::new(Mutex::new(LogState::default())),
            sender,
        }
    }

    pub fn global() -> Self {
        static GLOBAL: OnceLock<LogBuffer> = OnceLock::new();
        GLOBAL.get_or_init(Self::new).clone()
    }

    pub fn snapshot(&self, limit: usize) -> Vec<LogEntry> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = limit.min(state.entries.len());
        state
            .entries
            .iter()
            .skip(state.entries.len().saturating_sub(count))
            .cloned()
            .collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.sender.subscribe()
    }

    pub(super) fn push_line(&self, line: String) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.next_sequence = state.next_sequence.saturating_add(1);
        let entry = LogEntry {
            sequence: state.next_sequence,
            line,
        };
        state.bytes = state.bytes.saturating_add(entry.line.len());
        state.entries.push_back(entry.clone());

        while state.entries.len() > LOG_CAPACITY || state.bytes > LOG_BYTES {
            if let Some(removed) = state.entries.pop_front() {
                state.bytes = state.bytes.saturating_sub(removed.line.len());
            } else {
                break;
            }
        }

        // Publish while holding the same lock that assigned the sequence.
        // Concurrent writers therefore cannot send sequence N+1 before N.
        let _ = self.sender.send(entry);
    }
}

/// Writes each formatted log line to stderr and into the bounded runtime ring.
pub struct LogBufferWriter {
    buffer: LogBuffer,
    stderr: io::Stderr,
    pending: Vec<u8>,
    discarding_line: bool,
}

impl LogBufferWriter {
    fn new(buffer: LogBuffer) -> Self {
        Self {
            buffer,
            stderr: io::stderr(),
            pending: Vec::with_capacity(256),
            discarding_line: false,
        }
    }

    fn commit_pending(&mut self, truncated: bool) {
        if self.pending.is_empty() {
            return;
        }
        let mut line = String::from_utf8_lossy(&self.pending).into_owned();
        if truncated {
            line.push_str(" … [log line truncated]");
        }
        self.buffer
            .push_line(line.trim_end_matches('\r').to_owned());
        self.pending.clear();
    }

    /// Capture formatted bytes without retaining the remainder of an oversized
    /// logical line as a misleading second log entry.
    fn capture(&mut self, mut remaining: &[u8]) {
        while !remaining.is_empty() {
            if self.discarding_line {
                match remaining.iter().position(|byte| *byte == b'\n') {
                    Some(newline) => {
                        remaining = &remaining[newline + 1..];
                        self.discarding_line = false;
                        continue;
                    }
                    None => return,
                }
            }

            let available = MAX_LOG_LINE_BYTES.saturating_sub(self.pending.len());
            match remaining.iter().position(|byte| *byte == b'\n') {
                Some(newline) if newline <= available => {
                    self.pending.extend_from_slice(&remaining[..newline]);
                    self.commit_pending(false);
                    remaining = &remaining[newline + 1..];
                }
                Some(newline) => {
                    self.pending.extend_from_slice(&remaining[..available]);
                    self.commit_pending(true);
                    // Drop the rest of this oversized line, but preserve any
                    // subsequent complete lines in the same writer call.
                    remaining = &remaining[newline + 1..];
                }
                None if remaining.len() <= available => {
                    self.pending.extend_from_slice(remaining);
                    return;
                }
                None => {
                    self.pending.extend_from_slice(&remaining[..available]);
                    self.commit_pending(true);
                    self.discarding_line = true;
                    return;
                }
            }
        }
    }
}

impl Write for LogBufferWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.capture(bytes);
        self.stderr.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stderr.flush()
    }
}

impl Drop for LogBufferWriter {
    fn drop(&mut self) {
        self.commit_pending(false);
    }
}

impl<'a> MakeWriter<'a> for LogBuffer {
    type Writer = LogBufferWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogBufferWriter::new(self.clone())
    }
}

#[cfg(test)]
mod buffer_tests {
    use super::LogBuffer;

    #[test]
    fn log_history_is_bounded_and_returns_the_newest_entries() {
        let buffer = LogBuffer::new();
        for index in 0..510 {
            buffer.push_line(format!("entry {index}"));
        }

        let entries = buffer.snapshot(3);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].line, "entry 507");
        assert_eq!(entries[2].line, "entry 509");
        assert_eq!(entries[2].sequence, 510);
    }

    #[test]
    fn tracing_subscriber_writes_formatted_events_into_the_log_buffer() {
        let buffer = LogBuffer::new();
        let subscriber = tracing_subscriber::fmt()
            .event_format(super::DistimeFormat {
                theme: super::Theme::plain(),
            })
            .with_writer(buffer.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(system = "test", "captured runtime event");
        });

        let entries = buffer.snapshot(1);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].line.contains("captured runtime event"));
        assert!(entries[0].line.contains("test"));
    }

    #[test]
    fn concurrent_writers_publish_entries_in_sequence_order() {
        let buffer = LogBuffer::new();
        let mut receiver = buffer.subscribe();
        let mut writers = Vec::new();

        for writer in 0..4 {
            let buffer = buffer.clone();
            writers.push(std::thread::spawn(move || {
                for line in 0..25 {
                    buffer.push_line(format!("{writer}:{line}"));
                }
            }));
        }
        for writer in writers {
            writer.join().expect("log writer thread should finish");
        }

        let mut sequences = Vec::new();
        while let Ok(entry) = receiver.try_recv() {
            sequences.push(entry.sequence);
        }
        assert_eq!(sequences, (1..=100).collect::<Vec<_>>());
    }

    #[test]
    fn oversized_log_lines_are_truncated_without_emitting_fragments() {
        let buffer = LogBuffer::new();
        let mut writer = super::LogBufferWriter::new(buffer.clone());

        writer.capture(&vec![b'x'; super::MAX_LOG_LINE_BYTES + 10]);
        writer.capture(b"discarded continuation\nnext event\n");
        drop(writer);

        let entries = buffer.snapshot(10);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].line.starts_with("x"));
        assert!(entries[0].line.ends_with("[log line truncated]"));
        assert_eq!(entries[1].line, "next event");
    }

    #[test]
    fn log_history_is_also_bounded_by_retained_bytes() {
        let buffer = LogBuffer::new();
        let line = "x".repeat(32 * 1024);
        for _ in 0..10 {
            buffer.push_line(line.clone());
        }

        let entries = buffer.snapshot(super::LOG_CAPACITY);
        let retained_bytes: usize = entries.iter().map(|entry| entry.line.len()).sum();
        assert_eq!(entries.len(), 4);
        assert!(retained_bytes <= super::LOG_BYTES);
        assert_eq!(entries.first().map(|entry| entry.sequence), Some(7));
        assert_eq!(entries.last().map(|entry| entry.sequence), Some(10));
    }
}
