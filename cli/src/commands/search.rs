//! `distime search` — one needle, every surface distime knows about.
//!
//! Four domains: the manual, the language, the command table, and the
//! operator's own project. It walks only application source folders, keeping
//! credentials, caches, and build output structurally out of reach.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::commands::{explain, guide};
use crate::components::ui;
use diagnostics::{Error, Result};
use manifest::spec;

const MAX_PER_DOMAIN: usize = 12;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    Guide,
    Spec,
    Cli,
    Explain,
    Project,
}

impl Domain {
    pub const ALL: [Domain; 5] = [
        Domain::Guide,
        Domain::Spec,
        Domain::Cli,
        Domain::Explain,
        Domain::Project,
    ];

    fn parse(s: &str) -> Option<Domain> {
        Some(match s {
            "guide" => Domain::Guide,
            "spec" => Domain::Spec,
            "cli" => Domain::Cli,
            "explain" => Domain::Explain,
            "project" => Domain::Project,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Domain::Guide => "guide",
            Domain::Spec => "spec",
            Domain::Cli => "cli",
            Domain::Explain => "explain",
            Domain::Project => "project",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Domain::Guide => "the manual",
            Domain::Spec => "the language",
            Domain::Cli => "the commands",
            Domain::Explain => "concepts and diagnostics",
            Domain::Project => "your project",
        }
    }
}

pub struct Hit {
    domain: Domain,
    at: String,
    tag: String,
    line: usize,
    text: String,
}

fn brief(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() > 68 {
        let cut: String = s.chars().take(65).collect();
        format!("{cut}…")
    } else {
        s.to_string()
    }
}

fn hit(
    domain: Domain,
    at: impl Into<String>,
    tag: impl Into<String>,
    line: usize,
    text: &str,
) -> Hit {
    Hit {
        domain,
        at: at.into(),
        tag: tag.into(),
        line,
        text: brief(text),
    }
}

fn guide_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for chapter in guide::CHAPTERS {
        for (i, line) in chapter.body.lines().enumerate() {
            if line.to_lowercase().contains(n) {
                out.push(hit(
                    Domain::Guide,
                    chapter.slug,
                    format!("L{}", i + 1),
                    i + 1,
                    line,
                ));
            }
        }
    }
    out
}

fn spec_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let has = |s: &str| s.to_lowercase().contains(n);
    for p in spec::PRIMITIVES {
        if has(p.title)
            || has(p.blurb)
            || has(p.purpose)
            || has(p.behavior)
            || has(p.constraints)
            || has(p.example)
            || p.related.iter().any(|topic| has(topic))
        {
            for (section, body) in [
                ("about", p.blurb),
                ("purpose", p.purpose),
                ("behavior", p.behavior),
                ("constraints", p.constraints),
                ("example", p.example),
            ] {
                if has(body) {
                    out.push(hit(Domain::Spec, p.topic, section, 0, body));
                }
            }
            for topic in p.related {
                if has(topic) {
                    out.push(hit(Domain::Spec, p.topic, "related", 0, topic));
                }
            }
        }
        for k in p.keys {
            if has(k.name) || has(k.summary) {
                out.push(hit(Domain::Spec, p.topic, k.name, 0, k.summary));
            }
        }
    }
    for f in spec::STEP_FIELDS {
        if has(f.name) || has(f.note) {
            out.push(hit(Domain::Spec, "ctx", f.name, 0, f.note));
        }
    }
    for c in spec::CTX {
        let at = format!("ctx {}", c.kind);
        if has(c.blurb) {
            out.push(hit(Domain::Spec, at.clone(), "about", 0, c.blurb));
        }
        for f in c.fields {
            if has(f.name) || has(f.note) {
                out.push(hit(Domain::Spec, at.clone(), f.name, 0, f.note));
            }
        }
    }
    for r in spec::RETURNS {
        if has(r.name) || has(r.effect) {
            out.push(hit(Domain::Spec, "returns", r.name, 0, r.effect));
        }
    }
    out
}

fn cli_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for c in explain::COMMANDS {
        if c.name.contains(n) || c.summary.to_lowercase().contains(n) {
            out.push(hit(Domain::Cli, c.name, c.args, 0, c.summary));
        }
        for (i, line) in c.detail.lines().enumerate() {
            if line.to_lowercase().contains(n) {
                out.push(hit(Domain::Cli, c.name, format!("L{}", i + 1), i + 1, line));
            }
        }
        for example in c.examples {
            if example.to_lowercase().contains(n) {
                out.push(hit(Domain::Cli, c.name, "example", 0, example));
            }
        }
        for related in c.related {
            if related.to_lowercase().contains(n) {
                out.push(hit(Domain::Cli, c.name, "related", 0, related));
            }
        }
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            // Binary uploads are not text; nothing to grep.
            if path.file_name().and_then(|n| n.to_str()) == Some("assets") {
                continue;
            }
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn explain_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for topic in explain::library::TOPICS {
        let heading = format!("{} {}", topic.namespace, topic.slug);
        if topic.title.to_lowercase().contains(n) || topic.summary.to_lowercase().contains(n) {
            out.push(hit(
                Domain::Explain,
                heading.clone(),
                "summary",
                0,
                topic.summary,
            ));
        }
        for (i, line) in topic.body.lines().enumerate() {
            if line.to_lowercase().contains(n) {
                out.push(hit(
                    Domain::Explain,
                    heading.clone(),
                    format!("L{}", i + 1),
                    i + 1,
                    line,
                ));
            }
        }
    }
    for diagnostic in explain::library::DIAGNOSTICS {
        if diagnostic.code.to_lowercase().contains(n)
            || diagnostic.title.to_lowercase().contains(n)
            || diagnostic.summary.to_lowercase().contains(n)
            || diagnostic.family.to_lowercase().contains(n)
        {
            out.push(hit(
                Domain::Explain,
                diagnostic.code,
                diagnostic.family,
                0,
                diagnostic.summary,
            ));
        }
        for (i, line) in diagnostic.body.lines().enumerate() {
            if line.to_lowercase().contains(n) {
                out.push(hit(
                    Domain::Explain,
                    diagnostic.code,
                    format!("L{}", i + 1),
                    i + 1,
                    line,
                ));
            }
        }
    }
    out
}

fn project_hits(n: &str) -> Vec<Hit> {
    let mut files = Vec::new();
    for directory in ["commands", "views", "api", "migrations"] {
        walk(Path::new(directory), &mut files);
    }
    let mut out = Vec::new();
    for path in files {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "json" | "surql") {
            continue;
        }
        if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX_FILE_BYTES {
            continue;
        }
        let Ok(src) = fs::read_to_string(&path) else {
            continue;
        };
        let at = path.display().to_string().replace('\\', "/");
        for (i, line) in src.lines().enumerate() {
            if line.to_lowercase().contains(n) {
                out.push(hit(
                    Domain::Project,
                    at.clone(),
                    format!("L{}", i + 1),
                    i + 1,
                    line,
                ));
            }
        }
    }
    out
}

pub fn run(args: &[String], json: bool) -> Result<()> {
    let (only, phrase) = match args {
        [] => {
            return Err(Error::project(
                "search needs a phrase",
                "distime search <phrase>  ·  distime search guide <phrase>",
            ));
        }
        [one] => (None, one.clone()),
        [first, rest @ ..] => match Domain::parse(first) {
            Some(d) => (Some(d), rest.join(" ")),
            None => (None, args.join(" ")),
        },
    };
    if phrase.trim().is_empty() {
        return Err(Error::project(
            "search needs a phrase",
            "distime search <phrase>",
        ));
    }
    let needle = phrase.to_lowercase();
    let domains: Vec<Domain> = match only {
        Some(d) => vec![d],
        None => Domain::ALL.to_vec(),
    };

    let mut groups: Vec<(Domain, Vec<Hit>, usize)> = Vec::new();
    for d in domains {
        let mut found = match d {
            Domain::Guide => guide_hits(&needle),
            Domain::Spec => spec_hits(&needle),
            Domain::Cli => cli_hits(&needle),
            Domain::Explain => explain_hits(&needle),
            Domain::Project => project_hits(&needle),
        };
        found.sort_by(|a, b| a.at.cmp(&b.at).then(a.line.cmp(&b.line)));
        let total = found.len();
        found.truncate(MAX_PER_DOMAIN);
        groups.push((d, found, total));
    }
    let count: usize = groups.iter().map(|(_, _, total)| *total).sum();

    if json {
        let body = serde_json::json!({
            "query": phrase,
            "count": count,
            "hits": groups.iter().flat_map(|(d, hits, _)| hits.iter().map(move |h| serde_json::json!({
                "domain": d.name(),
                "at": h.at,
                "line": h.line,
                "text": h.text,
            }))).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule(&format!("search · {phrase}"));
    if count == 0 {
        ui::note("nothing matched — try a shorter phrase, or a different domain");
        return Ok(());
    }
    let mut first = true;
    for (d, hits, total) in &groups {
        if hits.is_empty() {
            continue;
        }
        if !first {
            ui::blank();
        }
        first = false;
        ui::section(d.title());
        let rows: Vec<(&str, &str, &str)> = hits
            .iter()
            .map(|h| (h.at.as_str(), h.tag.as_str(), h.text.as_str()))
            .collect();
        ui::rows(&rows);
        if total > &hits.len() {
            ui::note(&format!(
                "…{} more in {} — narrow with: distime search {} {phrase}",
                total - hits.len(),
                d.name(),
                d.name()
            ));
        }
    }
    ui::blank();
    ui::note(&format!("{count} match(es)"));
    Ok(())
}
