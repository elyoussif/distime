use crate::components::ui;
use diagnostics::{Error, Result};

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
    match chapter {
        None => index(json),
        Some(slug) => show(slug, json),
    }
}

fn index(json: bool) -> Result<()> {
    if json {
        let body = serde_json::json!({
            "chapters": CHAPTERS.iter().map(|c| serde_json::json!({
                "slug": c.slug, "title": c.title, "summary": c.summary,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    if CHAPTERS.is_empty() {
        ui::header(
            "manual",
            "Distime guide",
            "A practical guide to building and operating a Distime application.",
        );
        ui::callout(
            "note",
            "No chapters have been bundled. Add Markdown files under cli/src/commands/guide/chapters/ and rebuild.",
        );
        return Ok(());
    }

    ui::header(
        "manual",
        "The Lantern Guild",
        "A nine-chapter story that guides you through building a real Distime application.",
    );

    let groups: &[(&str, &[&str])] = &[
        (
            "The Lantern Guild · build the application",
            &[
                "lantern-01-place-to-gather",
                "lantern-02-the-guild-ledger",
                "lantern-03-the-first-requests",
                "lantern-04-the-guilds-treasury",
                "lantern-05-the-marketplace",
                "lantern-06-the-town-watch",
                "lantern-07-the-adventurers-desk",
                "lantern-08-a-guild-that-remembers",
                "lantern-09-preparing-for-the-festival",
            ],
        ),
        (
            "Reference notes",
            &[
                "cross-system",
                "data-and-assets",
                "testing-and-debugging",
                "cli-and-editor",
                "operational-checklist",
                "troubleshooting",
            ],
        ),
    ];

    for (heading, slugs) in groups {
        let rows: Vec<(&str, &str, &str)> = CHAPTERS
            .iter()
            .filter(|chapter| slugs.contains(&chapter.slug))
            .map(|chapter| (chapter.slug, "chapter", chapter.summary))
            .collect();
        if !rows.is_empty() {
            ui::section(heading);
            ui::rows(&rows);
        }
    }

    ui::blank();
    ui::callout(
        "info",
        "Read a chapter with distime guide <slug>. Search the manual with distime search guide <phrase>.",
    );
    ui::note(
        "Concepts and diagnostics: distime explain · Language reference: distime spec · Project inspection: distime overview",
    );
    Ok(())
}

fn show(slug: &str, json: bool) -> Result<()> {
    let Some(chapter) = CHAPTERS.iter().find(|c| c.slug == slug) else {
        let names: Vec<&str> = CHAPTERS.iter().map(|c| c.slug).collect();
        let hint = diagnostics::suggest(slug, &names)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown guide chapter '{slug}'{hint}"),
            "run distime guide to list every chapter",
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

    if chapter.body.trim().is_empty() {
        ui::rule(chapter.title);
        ui::note("this chapter has not been written yet");
        return Ok(());
    }

    render::markdown(chapter.body);
    ui::blank();
    ui::note(
        "Concepts and diagnostic codes: distime explain · language reference: distime spec · other chapters: distime guide",
    );
    Ok(())
}

fn find(needle: &str, json: bool) -> Result<()> {
    let needle = needle.to_lowercase();
    let mut hits: Vec<(&Chapter, &str)> = Vec::new();
    for chapter in CHAPTERS {
        if let Some(line) = chapter
            .body
            .lines()
            .find(|l| l.to_lowercase().contains(&needle))
        {
            hits.push((chapter, line.trim()));
        }
    }

    if json {
        let body = serde_json::json!({
            "query": needle,
            "hits": hits.iter().map(|(c, line)| serde_json::json!({
                "slug": c.slug, "title": c.title, "line": line,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    ui::rule(&format!("guide · search '{needle}'"));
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

#[cfg(test)]
mod lantern_guild_tests {
    use super::CHAPTERS;

    const STORY: &[&str] = &[
        "lantern-01-place-to-gather",
        "lantern-02-the-guild-ledger",
        "lantern-03-the-first-requests",
        "lantern-04-the-guilds-treasury",
        "lantern-05-the-marketplace",
        "lantern-06-the-town-watch",
        "lantern-07-the-adventurers-desk",
        "lantern-08-a-guild-that-remembers",
        "lantern-09-preparing-for-the-festival",
    ];

    #[test]
    fn lantern_guild_has_nine_chapters_with_a_shared_learning_arc() {
        assert_eq!(STORY.len(), 9);
        for slug in STORY {
            let chapter = CHAPTERS
                .iter()
                .find(|chapter| chapter.slug == *slug)
                .unwrap_or_else(|| panic!("missing Lantern Guild chapter: {slug}"));
            for section in [
                "## The story",
                "## Objective",
                "## Workshop",
                "## Working result",
                "## Challenge",
                "## Next chapter",
            ] {
                assert!(
                    chapter.body.contains(section),
                    "{slug} is missing '{section}'"
                );
            }
        }
    }
}
