//! `distime search` — one needle, every surface distime knows about.
//!
//! Four domains: the guide, the explain library, the CLI command table, and
//! the operator's own project. It walks only application source folders,
//! keeping credentials, caches, and build output structurally out of reach.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::commands::{explain, guide};
use crate::components::ui;
use diagnostics::{Error, Result};

const MAX_PER_DOMAIN: usize = 12;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    Guide,
    Cli,
    Explain,
    Project,
}

impl Domain {
    pub const ALL: [Domain; 4] = [
        Domain::Guide,
        Domain::Cli,
        Domain::Explain,
        Domain::Project,
    ];

    fn parse(s: &str) -> Option<Domain> {
        Some(match s {
            "guide" => Domain::Guide,
            "cli" => Domain::Cli,
            "explain" => Domain::Explain,
            "project" => Domain::Project,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Domain::Guide => "guide",
            Domain::Cli => "cli",
            Domain::Explain => "explain",
            Domain::Project => "project",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Domain::Guide => "the manual",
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
    source: String,
}

impl Hit {
    fn relevance(&self, needle: &str) -> u16 {
        u16::from(match_score(needle, &self.at)) * 4
            + u16::from(match_score(needle, &self.tag)) * 2
            + u16::from(match_score(needle, &self.source))
    }
}

fn match_score(needle: &str, candidate: &str) -> u8 {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return 0;
    }
    let candidate = candidate.to_lowercase();
    if candidate == needle {
        return 100;
    }
    if candidate.contains(&needle) {
        return 80;
    }
    let terms: Vec<&str> = needle.split_whitespace().collect();
    if !terms.is_empty() && terms.iter().all(|term| candidate.contains(term)) {
        return 60;
    }
    0
}

fn matches_query(needle: &str, candidate: &str) -> bool {
    match_score(needle, candidate) > 0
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
        source: text.to_string(),
    }
}

fn guide_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for chapter in guide::CHAPTERS {
        if matches_query(n, chapter.title) {
            out.push(hit(
                Domain::Guide,
                chapter.slug,
                "title",
                0,
                chapter.title,
            ));
        }
        if matches_query(n, chapter.summary) {
            out.push(hit(
                Domain::Guide,
                chapter.slug,
                "summary",
                0,
                chapter.summary,
            ));
        }
        for (i, line) in chapter.body.lines().enumerate() {
            if matches_query(n, line) {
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

fn cli_hits(n: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for c in explain::COMMANDS {
        if matches_query(n, c.name) {
            out.push(hit(Domain::Cli, c.name, "name", 0, c.name));
        }
        if matches_query(n, c.summary) {
            out.push(hit(Domain::Cli, c.name, "summary", 0, c.summary));
        }
        for (i, line) in c.detail.lines().enumerate() {
            if matches_query(n, line) {
                out.push(hit(Domain::Cli, c.name, format!("L{}", i + 1), i + 1, line));
            }
        }
        for example in c.examples {
            if matches_query(n, example) {
                out.push(hit(Domain::Cli, c.name, "example", 0, example));
            }
        }
        for related in c.related {
            if matches_query(n, related) {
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
        if matches_query(n, &topic.title) {
            out.push(hit(
                Domain::Explain,
                heading.clone(),
                "title",
                0,
                topic.title,
            ));
        }
        if matches_query(n, &topic.summary) {
            out.push(hit(
                Domain::Explain,
                heading.clone(),
                "summary",
                0,
                topic.summary,
            ));
        }
        for (i, line) in topic.body.lines().enumerate() {
            if matches_query(n, line) {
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
        if matches_query(n, diagnostic.code) {
            out.push(hit(
                Domain::Explain,
                diagnostic.code,
                "code",
                0,
                diagnostic.code,
            ));
        }
        if matches_query(n, diagnostic.title) {
            out.push(hit(
                Domain::Explain,
                diagnostic.code,
                "title",
                0,
                diagnostic.title,
            ));
        }
        if matches_query(n, diagnostic.summary) {
            out.push(hit(
                Domain::Explain,
                diagnostic.code,
                "summary",
                0,
                diagnostic.summary,
            ));
        }
        if matches_query(n, diagnostic.family) {
            out.push(hit(
                Domain::Explain,
                diagnostic.code,
                "family",
                0,
                diagnostic.family,
            ));
        }
        for (i, line) in diagnostic.body.lines().enumerate() {
            if matches_query(n, line) {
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
        if matches_query(n, &at) {
            out.push(hit(Domain::Project, at.clone(), "path", 0, &at));
        }
        for (i, line) in src.lines().enumerate() {
            if matches_query(n, line) {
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
            Domain::Cli => cli_hits(&needle),
            Domain::Explain => explain_hits(&needle),
            Domain::Project => project_hits(&needle),
        };
        found.sort_by(|a, b| {
            b.relevance(&needle)
                .cmp(&a.relevance(&needle))
                .then(a.at.cmp(&b.at))
                .then(a.line.cmp(&b.line))
        });
        let total = found.len();
        found.truncate(MAX_PER_DOMAIN);
        groups.push((d, found, total));
    }
    let count: usize = groups.iter().map(|(_, _, total)| *total).sum();

    if json {
        let body = serde_json::json!({
            "query": phrase,
            "count": count,
            "domains": groups.iter().map(|(d, hits, total)| serde_json::json!({
                "domain": d.name(),
                "matches": total,
                "returned": hits.len(),
                "truncated": total > &hits.len(),
            })).collect::<Vec<_>>(),
            "hits": groups.iter().flat_map(|(_, hits, _)| hits.iter().map(|h| serde_json::json!({
                "domain": h.domain.name(),
                "at": h.at,
                "tag": h.tag,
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

#[cfg(test)]
mod tests {
    use super::{Hit, Domain, match_score, matches_query};

    #[test]
    fn phrase_matches_rank_above_token_matches() {
        assert_eq!(match_score("guild balance", "guild balance"), 100);
        assert_eq!(match_score("guild balance", "The guild balance is ready"), 80);
        assert_eq!(match_score("guild balance", "balance in the guild"), 60);
        assert_eq!(match_score("guild balance", "guild roster"), 0);
    }

    #[test]
    fn search_is_case_insensitive_and_supports_all_query_terms() {
        assert!(matches_query("Guild BALANCE", "Your guild balance"));
        assert!(matches_query("balance guild", "the guild has a balance"));
        assert!(!matches_query("balance guild", "the guild has a roster"));
    }


    #[test]
    fn ranking_uses_the_full_source_line_not_the_shortened_snippet() {
        let source = format!("{} guild balance", "context ".repeat(16));
        let hit = Hit {
            domain: Domain::Guide,
            at: "chapter".to_string(),
            tag: "L12".to_string(),
            line: 12,
            text: "context context context …".to_string(),
            source,
        };
        assert!(hit.relevance("guild balance") > 0);
    }

    #[test]
    fn resource_identity_outweighs_a_body_line_match() {
        let title = Hit {
            domain: Domain::Explain,
            at: "api".to_string(),
            tag: "title".to_string(),
            line: 0,
            text: "API routes".to_string(),
            source: "API routes".to_string(),
        };
        let body = Hit {
            domain: Domain::Explain,
            at: "migration".to_string(),
            tag: "L8".to_string(),
            line: 8,
            text: "The API returns a response".to_string(),
            source: "The API returns a response".to_string(),
        };
        assert!(title.relevance("api") > body.relevance("api"));
    }
}
