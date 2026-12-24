use crate::components::{
    tui::{self, GuideEntry, GuideIndexPage, StoryPage},
    ui,
};
use diagnostics::{Error, Result};
use std::collections::HashSet;

pub(crate) mod render;

pub struct Chapter {
    pub slug: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub body: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/guide_chapters.rs"));

pub fn run(chapter: Option<&str>, search: Option<&str>, json: bool) -> Result<()> {
    if let Some(needle) = search {
        return find(needle, json);
    }
    if chapter == Some("validate") {
        return validate();
    }
    match chapter {
        None => index(json),
        Some(slug) => show(slug, json),
    }
}

fn index(json: bool) -> Result<()> {
    let chapters: Vec<&Chapter> = CHAPTERS.iter().collect();

    if json {
        let body = serde_json::json!({
            "title": "The Lantern Guild",
            "chapters": chapters.iter().map(|chapter| serde_json::json!({
                "slug": chapter.slug,
                "title": chapter.title,
                "summary": chapter.summary,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    if tui::available() {
        let entries = chapters
            .iter()
            .map(|chapter| GuideEntry {
                slug: chapter.slug.to_owned(),
                title: chapter.title.to_owned(),
                summary: chapter.summary.to_owned(),
            })
            .collect();
        let mut page = GuideIndexPage::new(entries);
        tui::run(&mut page)
            .map_err(|error| Error::internal(format!("guide terminal UI failed: {error}")))?;
        if let Some(slug) = page.selected_slug().map(str::to_owned) {
            return show(&slug, false);
        }
        return Ok(());
    }

    ui::header(
        "manual",
        "The Lantern Guild",
        "A connected story. Follow Mira and the Lantern Guild as one application grows from its first hello into a reliable bot.",
    );
    let rows: Vec<(&str, &str, &str)> = chapters
        .iter()
        .map(|chapter| (chapter.slug, "chapter", chapter.summary))
        .collect();
    ui::rows(&rows);
    ui::blank();
    ui::callout(
        "info",
        "Read a chapter with distime guide <slug>. Validate chapters with distime guide validate.",
    );
    ui::note(
        "Concepts, standard-library topics, and diagnostics: distime explain · application inspection: distime overview",
    );
    Ok(())
}

fn show(slug: &str, json: bool) -> Result<()> {
    let Some(chapter) = CHAPTERS.iter().find(|chapter| chapter.slug == slug) else {
        let names: Vec<&str> = CHAPTERS.iter().map(|chapter| chapter.slug).collect();
        let hint = diagnostics::suggest(slug, &names)
            .map(|suggestion| format!(" — did you mean '{suggestion}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown Lantern Guild chapter '{slug}'{hint}"),
            "run distime guide to list chapters, or distime guide validate to check the chapter set",
        ));
    };
    if json {
        let body = serde_json::json!({
            "slug": chapter.slug,
            "title": chapter.title,
            "body": chapter.body,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }
    if tui::available() {
        let mut page = StoryPage::new(chapter.title, chapter.body).map_err(|error| {
            Error::project(
                format!(
                    "chapter '{}' has an invalid story objective: {error}",
                    chapter.slug
                ),
                "edit the chapter Markdown, then run distime guide validate",
            )
        })?;
        tui::run(&mut page)
            .map_err(|error| Error::internal(format!("story terminal UI failed: {error}")))?;
    } else {
        let body = StoryPage::plain_markdown(chapter.body);
        render::markdown(&body);
        ui::blank();
        ui::note(
            "Concepts, standard-library topics, and diagnostic codes: distime explain · other chapters: distime guide",
        );
    }
    Ok(())
}

fn find(needle: &str, json: bool) -> Result<()> {
    let needle = needle.to_lowercase();
    let mut hits: Vec<(&Chapter, &str)> = Vec::new();
    for chapter in CHAPTERS {
        if let Some(line) = chapter
            .body
            .lines()
            .find(|line| line.to_lowercase().contains(&needle))
        {
            hits.push((chapter, line.trim()));
        }
    }

    if json {
        let body = serde_json::json!({
            "query": needle,
            "hits": hits.iter().map(|(chapter, line)| serde_json::json!({
                "slug": chapter.slug,
                "title": chapter.title,
                "line": line,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule(&format!("Lantern Guild · search '{needle}'"));
    if hits.is_empty() {
        ui::note("no chapter mentions that");
        return Ok(());
    }
    for (chapter, line) in hits {
        ui::item(&ui::value(chapter.slug));
        ui::note(line);
    }
    Ok(())
}

fn validate() -> Result<()> {
    let mut errors = Vec::new();
    let mut slugs = HashSet::new();
    if CHAPTERS.is_empty() {
        errors.push("no chapters were discovered".to_owned());
    }
    for chapter in CHAPTERS {
        if chapter.slug.trim().is_empty() || !slugs.insert(chapter.slug) {
            errors.push(format!(
                "empty or duplicate chapter slug '{}'",
                chapter.slug
            ));
        }
        if !chapter.body.starts_with("# ") || chapter.title.trim().is_empty() {
            errors.push(format!("'{}' needs a top-level title", chapter.slug));
        }
        if chapter.summary.trim().is_empty() {
            errors.push(format!(
                "'{}' needs an opening prose paragraph",
                chapter.slug
            ));
        }
        if let Err(error) = StoryPage::validate(chapter.body) {
            errors.push(format!("'{}': {error}", chapter.slug));
        }
        if !balanced_code_fences(chapter.body) {
            errors.push(format!(
                "'{}' has an unclosed or mismatched code fence",
                chapter.slug
            ));
        }
    }
    if errors.is_empty() {
        ui::callout(
            "success",
            &format!("Validated {} guide chapter(s).", CHAPTERS.len()),
        );
        return Ok(());
    }
    Err(Error::project(
        format!(
            "guide validation found {} issue(s): {}",
            errors.len(),
            errors.join("; ")
        ),
        "edit the chapter Markdown, then rerun distime guide validate",
    ))
}

fn balanced_code_fences(markdown: &str) -> bool {
    let mut fence: Option<(u8, usize)> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        let Some(marker) = trimmed.as_bytes().first().copied() else {
            continue;
        };
        if marker != 96 && marker != 126 {
            continue;
        }
        let count = trimmed
            .as_bytes()
            .iter()
            .take_while(|byte| **byte == marker)
            .count();
        if count < 3 {
            continue;
        }
        match fence {
            None => fence = Some((marker, count)),
            Some((open, width)) if open == marker && count >= width => fence = None,
            Some(_) => {}
        }
    }
    fence.is_none()
}

#[cfg(test)]
mod tests {
    use super::{CHAPTERS, balanced_code_fences};
    use crate::components::tui::StoryPage;
    use std::collections::HashSet;

    #[test]
    fn code_fence_validation_requires_a_matching_closer() {
        assert!(balanced_code_fences("~~~sh\ncargo check\n~~~"));
        assert!(!balanced_code_fences("~~~sh\ncargo check"));
    }

    #[test]
    fn guide_chapters_are_discovered_and_validated_from_markdown() {
        assert!(!CHAPTERS.is_empty());
        let mut slugs = HashSet::new();
        for chapter in CHAPTERS {
            assert!(!chapter.slug.trim().is_empty());
            assert!(
                slugs.insert(chapter.slug),
                "duplicate chapter slug: {}",
                chapter.slug
            );
            assert!(
                chapter.body.starts_with("# "),
                "{} needs a title",
                chapter.slug
            );
            assert!(
                !chapter.summary.trim().is_empty(),
                "{} needs an opening summary",
                chapter.slug
            );
            assert!(
                !chapter.body.contains("distime spec"),
                "{} references retired spec",
                chapter.slug
            );
            assert!(
                !chapter.body.contains("systems/"),
                "{} teaches retired system layout",
                chapter.slug
            );
            assert!(
                chapter.body.contains("distime"),
                "{} needs a Distime action",
                chapter.slug
            );
            StoryPage::validate(chapter.body).unwrap_or_else(|error| {
                panic!("invalid story objective in {}: {error}", chapter.slug)
            });
            assert!(
                balanced_code_fences(chapter.body),
                "{} needs balanced code fences",
                chapter.slug
            );
        }
    }
}
