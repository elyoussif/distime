//! tracing wears the same palette as ui, so `run` reads like the CLI instead
//! of a log file. `--verbose` swaps this out for the stock formatter.

use std::fmt;

use tracing::{Event, Subscriber};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, format::Writer};
use tracing_subscriber::registry::LookupSpan;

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
