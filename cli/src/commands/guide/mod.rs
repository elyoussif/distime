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
    let chapters: Vec<&Chapter> = STORY
        .iter()
        .filter_map(|slug| CHAPTERS.iter().find(|chapter| chapter.slug == *slug))
        .collect();

    if json {
        let body = serde_json::json!({
            "title": "The Lantern Guild",
            "chapters": chapters.iter().map(|chapter| serde_json::json!({
                "slug": chapter.slug,
                "title": chapter.title,
                "summary": chapter.summary,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
        return Ok(());
    }

    ui::header(
        "manual",
        "The Lantern Guild",
        "Nine connected story episodes. Follow Mira and the Lantern Guild as one application grows from its first hello into a reliable bot.",
    );
    let rows: Vec<(&str, &str, &str)> = chapters
        .iter()
        .map(|chapter| (chapter.slug, "chapter", chapter.summary))
        .collect();
    ui::rows(&rows);
    ui::blank();
    ui::callout(
        "info",
        "Read a chapter with distime guide <slug>. Search the story with distime search guide <phrase>.",
    );
    ui::note("Concepts, standard-library topics, and diagnostics: distime explain · application inspection: distime overview");
    Ok(())
}

fn show(slug: &str, json: bool) -> Result<()> {
    if !STORY.contains(&slug) {
        let names: Vec<&str> = STORY.to_vec();
        let hint = diagnostics::suggest(slug, &names)
            .map(|suggestion| format!(" — did you mean '{suggestion}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown Lantern Guild chapter '{slug}'{hint}"),
            "run distime guide to list the nine chapters",
        ));
    }
    let Some(chapter) = CHAPTERS.iter().find(|chapter| chapter.slug == slug) else {
        return Err(Error::internal(format!(
            "guide chapter '{slug}' is missing from the compiled manual"
        )));
    };
    if json {
        let body = serde_json::json!({
            "slug": chapter.slug,
            "title": chapter.title,
            "body": chapter.body,
        });
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
        return Ok(());
    }
    render::markdown(chapter.body);
    ui::blank();
    ui::note("Concepts, standard-library topics, and diagnostic codes: distime explain · other chapters: distime guide");
    Ok(())
}

fn find(needle: &str, json: bool) -> Result<()> {
    let needle = needle.to_lowercase();
    let mut hits: Vec<(&Chapter, &str)> = Vec::new();
    for slug in STORY {
        let Some(chapter) = CHAPTERS.iter().find(|chapter| chapter.slug == *slug) else {
            continue;
        };
        if let Some(line) = chapter.body.lines().find(|line| line.to_lowercase().contains(&needle)) {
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
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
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

#[cfg(test)]
mod tests {
    use super::{CHAPTERS, STORY};

    #[test]
    fn the_lantern_guild_is_nine_continuous_story_episodes() {
        assert_eq!(CHAPTERS.len(), 9);
        assert_eq!(STORY.len(), 9);

        for slug in STORY {
            let chapter = CHAPTERS
                .iter()
                .find(|chapter| chapter.slug == *slug)
                .unwrap_or_else(|| panic!("missing Lantern Guild chapter: {slug}"));

            assert!(chapter.body.starts_with("# Chapter "), "{slug} needs a chapter title");
            assert!(
                !chapter.body.lines().any(|line| line.starts_with("## ")),
                "{slug} should tell the episode continuously instead of splitting into lesson sections"
            );
            assert!(
                !chapter.body.contains("distime spec"),
                "{slug} references the retired spec command"
            );
            assert!(
                !chapter.body.contains("systems/"),
                "{slug} must teach the single root application layout"
            );
            assert!(
                chapter.body.contains("distime"),
                "{slug} needs at least one runnable Distime action"
            );

            let fences = chapter
                .body
                .lines()
                .filter(|line| line.starts_with("~~~"))
                .count();
            assert!(fences >= 2 && fences % 2 == 0, "{slug} needs balanced runnable examples");
        }
    }
}
