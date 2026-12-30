use std::collections::{BTreeMap, HashSet};

use pulldown_cmark::{Event, Options, Parser};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Condition {
    pub flag: String,
    pub value: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    SetFlag { flag: String, value: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceLocation {
    pub path: String,
    pub line: usize,
}

impl SourceLocation {
    pub fn new(path: &str, line: usize) -> Self {
        Self {
            path: path.to_owned(),
            line,
        }
    }
}

impl std::fmt::Display for SourceLocation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}", self.path, self.line)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StoryBeat {
    Narration {
        markdown: String,
        when: Option<Condition>,
        source: SourceLocation,
    },
    Dialogue {
        speaker: String,
        mood: Option<String>,
        markdown: String,
        when: Option<Condition>,
        source: SourceLocation,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub id: String,
    pub label: String,
    pub target: String,
    pub when: Option<Condition>,
    pub effect: Option<Effect>,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Objective {
    pub id: String,
    pub title: String,
    pub instructions: String,
    pub hints: Vec<ObjectiveHint>,
    pub check: ObjectiveCheck,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ObjectiveHint {
    pub level: u32,
    pub markdown: String,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ObjectiveCheck {
    pub kind: String,
    pub config: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Chapter {
    pub id: String,
    pub title: String,
    pub scene_ids: Vec<String>,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Character {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scene {
    pub id: String,
    pub title: String,
    pub chapter_id: String,
    pub beats: Vec<StoryBeat>,
    pub choices: Vec<Choice>,
    pub ending: bool,
    pub objective: Option<String>,
    pub source: SourceLocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Story {
    pub version: u32,
    pub start_scene: String,
    pub chapters: Vec<Chapter>,
    pub characters: Vec<Character>,
    pub objectives: Vec<Objective>,
    pub scenes: Vec<Scene>,
}

pub(super) const STORY_CONTENT_VERSION: u32 = 10;

const CHARACTER_SOURCE: &str = include_str!("characters.md");
const CHAPTER_SOURCES: &[(&str, &str)] = &[
    (
        "01-a-place-to-gather.md",
        include_str!("chapters/01-a-place-to-gather.md"),
    ),
    (
        "02-the-guild-ledger.md",
        include_str!("chapters/02-the-guild-ledger.md"),
    ),
    (
        "03-the-first-requests.md",
        include_str!("chapters/03-the-first-requests.md"),
    ),
    (
        "04-the-guilds-treasury.md",
        include_str!("chapters/04-the-guilds-treasury.md"),
    ),
    (
        "05-the-marketplace.md",
        include_str!("chapters/05-the-marketplace.md"),
    ),
    (
        "06-the-town-watch.md",
        include_str!("chapters/06-the-town-watch.md"),
    ),
    (
        "07-the-adventurers-desk.md",
        include_str!("chapters/07-the-adventurers-desk.md"),
    ),
    (
        "08-a-guild-that-remembers.md",
        include_str!("chapters/08-a-guild-that-remembers.md"),
    ),
    (
        "09-preparing-for-the-festival.md",
        include_str!("chapters/09-preparing-for-the-festival.md"),
    ),
    (
        "10-the-roads-remember.md",
        include_str!("chapters/10-the-roads-remember.md"),
    ),
    (
        "11-the-automod-observatory.md",
        include_str!("chapters/11-the-automod-observatory.md"),
    ),
    (
        "12-the-door-without-a-name.md",
        include_str!("chapters/12-the-door-without-a-name.md"),
    ),
    (
        "13-the-ledger-of-uncertain-things.md",
        include_str!("chapters/13-the-ledger-of-uncertain-things.md"),
    ),
    (
        "14-the-lamp-that-measures-the-dark.md",
        include_str!("chapters/14-the-lamp-that-measures-the-dark.md"),
    ),
];

pub(super) fn load_bundled_story() -> Result<Story, String> {
    let characters = parse_characters("characters.md", CHARACTER_SOURCE)?;
    let story = parse_chapter_sources(CHAPTER_SOURCES, characters)?;
    story.validate_structure()?;
    Ok(story)
}

pub(super) fn parse_chapter_sources(
    sources: &[(&str, &str)],
    characters: Vec<Character>,
) -> Result<Story, String> {
    if sources.is_empty() {
        return Err("story must contain at least one chapter".into());
    }

    let mut chapters = Vec::new();
    let mut scenes = Vec::new();
    let mut objectives = Vec::new();
    let mut seen_scene_ids = HashSet::new();

    for (path, source) in sources {
        let (chapter, chapter_scenes, chapter_objectives) = parse_chapter(path, source)?;
        for scene in &chapter_scenes {
            if !seen_scene_ids.insert(scene.id.clone()) {
                return Err(at(
                    path,
                    scene.source.line,
                    &format!("duplicate scene ID '{}'", scene.id),
                ));
            }
        }
        chapters.push(chapter);
        scenes.extend(chapter_scenes);
        objectives.extend(chapter_objectives);
    }

    let start_scene = scenes
        .first()
        .map(|scene| scene.id.clone())
        .ok_or_else(|| "story chapters do not contain any scenes".to_owned())?;

    Ok(Story {
        version: STORY_CONTENT_VERSION,
        start_scene,
        chapters,
        characters,
        objectives,
        scenes,
    })
}

fn parse_characters(path: &str, source: &str) -> Result<Vec<Character>, String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut characters = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        if line.is_empty() || line.starts_with('#') {
            index += 1;
            continue;
        }
        if !line.starts_with(":::character") {
            return Err(at(path, index + 1, "expected a :::character declaration"));
        }

        let (directive, attributes) = parse_header(path, index + 1, line)?;
        if directive != "character" {
            return Err(at(path, index + 1, "expected a character declaration"));
        }
        ensure_attributes(path, index + 1, &attributes, &["id", "name"], false)?;
        let id = required_attribute(path, index + 1, &attributes, "id")?;
        let name = required_attribute(path, index + 1, &attributes, "name")?;
        let (description, next) = read_control_body(path, &lines, index)?;
        characters.push(Character {
            id,
            name,
            description: description.trim().to_owned(),
            source: SourceLocation::new(path, index + 1),
        });
        index = next;
    }

    if characters.is_empty() {
        return Err(at(path, 1, "character catalogue is empty"));
    }
    Ok(characters)
}

fn parse_chapter(
    path: &str,
    source: &str,
) -> Result<(super::engine::Chapter, Vec<Scene>, Vec<Objective>), String> {
    let lines: Vec<&str> = source.lines().collect();
    let Some(header_index) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return Err(at(path, 1, "chapter source is empty"));
    };
    let header = lines[header_index]
        .trim()
        .strip_prefix("# Chapter ")
        .ok_or_else(|| at(path, header_index + 1, "expected '# Chapter NN — Title'"))?;
    let (number, title) = header
        .split_once(" — ")
        .or_else(|| header.split_once(" - "))
        .ok_or_else(|| {
            at(
                path,
                header_index + 1,
                "chapter heading must include a number and title",
            )
        })?;
    let number = number.trim();
    let title = title.trim();
    if number.is_empty() || title.is_empty() || !number.chars().all(|value| value.is_ascii_digit())
    {
        return Err(at(
            path,
            header_index + 1,
            "chapter heading has an invalid number or title",
        ));
    }
    let chapter_id = format!("chapter-{number}");

    let mut scenes = Vec::new();
    let mut objectives = Vec::new();
    let mut scene_ids = Vec::new();
    let mut seen_scene_ids = HashSet::new();
    let mut index = header_index + 1;

    while index < lines.len() {
        let line = lines[index].trim();
        if line.is_empty() {
            index += 1;
            continue;
        }
        if !line.starts_with(":::scene") {
            return Err(at(
                path,
                index + 1,
                "only :::scene blocks may appear at chapter level",
            ));
        }

        let (scene, scene_objectives, next) = parse_scene(path, &lines, index, &chapter_id)?;
        if !seen_scene_ids.insert(scene.id.clone()) {
            return Err(at(
                path,
                scene.source.line,
                &format!("duplicate scene ID '{}'", scene.id),
            ));
        }
        scene_ids.push(scene.id.clone());
        scenes.push(scene);
        objectives.extend(scene_objectives);
        index = next;
    }

    if scenes.is_empty() {
        return Err(at(
            path,
            header_index + 1,
            "chapter must contain at least one scene",
        ));
    }

    Ok((
        super::engine::Chapter {
            id: chapter_id,
            title: title.to_owned(),
            scene_ids,
            source: SourceLocation::new(path, header_index + 1),
        },
        scenes,
        objectives,
    ))
}

fn parse_scene(
    path: &str,
    lines: &[&str],
    start: usize,
    chapter_id: &str,
) -> Result<(Scene, Vec<Objective>, usize), String> {
    let (directive, attributes) = parse_header(path, start + 1, lines[start].trim())?;
    if directive != "scene" {
        return Err(at(path, start + 1, "expected a scene declaration"));
    }
    ensure_attributes(
        path,
        start + 1,
        &attributes,
        &["id", "title", "ending"],
        false,
    )?;

    let id = required_attribute(path, start + 1, &attributes, "id")?;
    let title = required_attribute(path, start + 1, &attributes, "title")?;
    let ending = attributes
        .get("ending")
        .map(|value| parse_bool(path, start + 1, "ending", value))
        .transpose()?
        .unwrap_or(false);

    let mut scene = Scene {
        id,
        title,
        chapter_id: chapter_id.to_owned(),
        beats: Vec::new(),
        choices: Vec::new(),
        ending,
        objective: None,
        source: SourceLocation::new(path, start + 1),
    };
    let mut objectives = Vec::new();
    let mut narration: Vec<(usize, String)> = Vec::new();
    let mut index = start + 1;
    let mut fence = None;
    let mut hint_sequence_open = false;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();

        if consume_fence_line(line, &mut fence) {
            if !trimmed.is_empty() {
                hint_sequence_open = false;
            }
            narration.push((index + 1, line.to_owned()));
            index += 1;
            continue;
        }
        if trimmed == ":::" {
            flush_narration(path, &mut narration, &mut scene.beats);
            return Ok((scene, objectives, index + 1));
        }
        if trimmed.starts_with(":::") {
            flush_narration(path, &mut narration, &mut scene.beats);
            let (kind, attributes) = parse_header(path, index + 1, trimmed)?;
            let (body, next) = read_control_body(path, lines, index)?;
            if kind != "hint" && kind != "objective" {
                hint_sequence_open = false;
            }

            match kind.as_str() {
                "dialogue" => {
                    ensure_attributes(
                        path,
                        index + 1,
                        &attributes,
                        &["speaker", "mood", "when"],
                        false,
                    )?;
                    let speaker = required_attribute(path, index + 1, &attributes, "speaker")?;
                    let mood = attributes.get("mood").cloned();
                    let when = parse_when_attribute(path, index + 1, &attributes)?;
                    let markdown = body.trim().to_owned();
                    if markdown.is_empty() {
                        return Err(at(path, index + 1, "dialogue must contain text"));
                    }
                    scene.beats.push(StoryBeat::Dialogue {
                        speaker,
                        mood,
                        markdown,
                        when,
                        source: SourceLocation::new(path, index + 1),
                    });
                }
                "when" => {
                    ensure_attributes(path, index + 1, &attributes, &["flag", "value"], false)?;
                    let flag = required_attribute(path, index + 1, &attributes, "flag")?;
                    let value = required_attribute(path, index + 1, &attributes, "value")?;
                    let condition = Condition {
                        flag,
                        value: parse_bool(path, index + 1, "value", &value)?,
                    };
                    let markdown = body.trim().to_owned();
                    if markdown.is_empty() {
                        return Err(at(path, index + 1, "conditional passage must contain text"));
                    }
                    scene.beats.push(StoryBeat::Narration {
                        markdown,
                        when: Some(condition),
                        source: SourceLocation::new(path, index + 1),
                    });
                }
                "choice" => {
                    ensure_attributes(
                        path,
                        index + 1,
                        &attributes,
                        &["id", "target", "when", "effect"],
                        false,
                    )?;
                    let id = required_attribute(path, index + 1, &attributes, "id")?;
                    let target = required_attribute(path, index + 1, &attributes, "target")?;
                    let when = parse_when_attribute(path, index + 1, &attributes)?;
                    let effect = attributes
                        .get("effect")
                        .map(|value| parse_effect(path, index + 1, value))
                        .transpose()?;
                    let label = markdown_plain_text(&body).trim().to_owned();
                    if label.is_empty() {
                        return Err(at(path, index + 1, "choice must contain a label"));
                    }
                    scene.choices.push(Choice {
                        id,
                        label,
                        target,
                        when,
                        effect,
                        source: SourceLocation::new(path, index + 1),
                    });
                }
                "objective" => {
                    ensure_attributes(
                        path,
                        index + 1,
                        &attributes,
                        &["id", "title", "kind"],
                        true,
                    )?;
                    if scene.objective.is_some() {
                        return Err(at(
                            path,
                            index + 1,
                            "a scene may declare only one objective",
                        ));
                    }
                    let id = required_attribute(path, index + 1, &attributes, "id")?;
                    let title = required_attribute(path, index + 1, &attributes, "title")?;
                    let kind = required_attribute(path, index + 1, &attributes, "kind")?;
                    let config = attributes
                        .iter()
                        .filter_map(|(key, value)| {
                            key.strip_prefix("config.").map(|name| {
                                (name.to_owned(), serde_json::Value::String(value.clone()))
                            })
                        })
                        .collect::<serde_json::Map<_, _>>();
                    let instructions = body.trim().to_owned();
                    if instructions.is_empty() {
                        return Err(at(path, index + 1, "objective must contain instructions"));
                    }
                    scene.objective = Some(id.clone());
                    objectives.push(Objective {
                        id,
                        title,
                        instructions,
                        hints: Vec::new(),
                        check: ObjectiveCheck {
                            kind,
                            config: serde_json::Value::Object(config),
                        },
                        source: SourceLocation::new(path, index + 1),
                    });
                    hint_sequence_open = true;
                }
                "hint" => {
                    if !hint_sequence_open {
                        return Err(at(
                            path,
                            index + 1,
                            "hints must immediately follow the objective or another hint",
                        ));
                    }
                    ensure_attributes(path, index + 1, &attributes, &["level"], false)?;
                    let level_text = required_attribute(path, index + 1, &attributes, "level")?;
                    let level = level_text
                        .parse::<u32>()
                        .ok()
                        .filter(|level| *level > 0)
                        .ok_or_else(|| {
                            at(path, index + 1, "hint level must be a positive integer")
                        })?;
                    let objective = objectives
                        .last_mut()
                        .filter(|objective| {
                            scene.objective.as_deref() == Some(objective.id.as_str())
                        })
                        .ok_or_else(|| {
                            at(
                                path,
                                index + 1,
                                "a hint requires an objective block earlier in the same scene",
                            )
                        })?;
                    let expected_level = match objective.hints.last() {
                        Some(hint) => hint
                            .level
                            .checked_add(1)
                            .ok_or_else(|| {
                                at(
                                    path,
                                    index + 1,
                                    "hint level exceeds the maximum supported level",
                                )
                            })?,
                        None => 1,
                    };
                    if level != expected_level {
                        return Err(at(
                            path,
                            index + 1,
                            &format!(
                                "hint levels must be authored in order starting at 1; expected level {expected_level}"
                            ),
                        ));
                    }
                    let markdown = body.trim().to_owned();
                    if markdown.is_empty() {
                        return Err(at(path, index + 1, "hint must contain text"));
                    }
                    objective.hints.push(ObjectiveHint {
                        level,
                        markdown,
                        source: SourceLocation::new(path, index + 1),
                    });
                }
                other => {
                    return Err(at(
                        path,
                        index + 1,
                        &format!("unknown scene control point '{other}'"),
                    ));
                }
            }

            index = next;
            continue;
        }

        if !trimmed.is_empty() {
            hint_sequence_open = false;
        }
        narration.push((index + 1, line.to_owned()));
        index += 1;
    }

    Err(at(
        path,
        start + 1,
        "scene block is missing its closing :::",
    ))
}

fn flush_narration(path: &str, lines: &mut Vec<(usize, String)>, beats: &mut Vec<StoryBeat>) {
    let source_line = lines
        .iter()
        .find(|(_, line)| !line.trim().is_empty())
        .map(|(line, _)| *line)
        .unwrap_or(1);
    let markdown = lines
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned();
    lines.clear();
    if !markdown.is_empty() {
        beats.push(StoryBeat::Narration {
            markdown,
            when: None,
            source: SourceLocation::new(path, source_line),
        });
    }
}

fn read_control_body(path: &str, lines: &[&str], start: usize) -> Result<(String, usize), String> {
    let mut body = Vec::new();
    let mut fence = None;

    for index in (start + 1)..lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if consume_fence_line(line, &mut fence) {
            body.push(line.to_owned());
            continue;
        }
        if trimmed == ":::" {
            return Ok((body.join("\n"), index + 1));
        }
        if trimmed.starts_with(":::") {
            return Err(at(
                path,
                index + 1,
                "nested control points are not supported inside this block",
            ));
        }
        body.push(line.to_owned());
    }
    Err(at(
        path,
        start + 1,
        "control point is missing its closing :::",
    ))
}

fn consume_fence_line(line: &str, fence: &mut Option<(char, usize)>) -> bool {
    let chars: Vec<char> = line.trim_start().chars().collect();
    if let Some((marker, minimum)) = *fence {
        let count = chars.iter().take_while(|value| **value == marker).count();
        if count >= minimum && chars[count..].iter().all(|value| value.is_whitespace()) {
            *fence = None;
        }
        return true;
    }

    let Some(marker) = chars.first().copied() else {
        return false;
    };
    if marker != '~' && marker != '\u{60}' {
        return false;
    }
    let count = chars.iter().take_while(|value| **value == marker).count();
    if count >= 3 {
        *fence = Some((marker, count));
        true
    } else {
        false
    }
}

fn parse_header(
    path: &str,
    line: usize,
    header: &str,
) -> Result<(String, BTreeMap<String, String>), String> {
    let header = header
        .strip_prefix(":::")
        .ok_or_else(|| at(path, line, "control point must begin with :::"))?;
    let chars: Vec<char> = header.chars().collect();
    let mut index = 0;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    let command_start = index;
    while index < chars.len() && !chars[index].is_whitespace() {
        index += 1;
    }
    if command_start == index {
        return Err(at(path, line, "control point is missing its name"));
    }
    let command: String = chars[command_start..index].iter().collect();
    let mut attributes = BTreeMap::new();

    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index == chars.len() {
            break;
        }
        let key_start = index;
        while index < chars.len()
            && (chars[index].is_ascii_alphanumeric() || matches!(chars[index], '_' | '-' | '.'))
        {
            index += 1;
        }
        if key_start == index || index >= chars.len() || chars[index] != '=' {
            return Err(at(path, line, "attributes must use key=value syntax"));
        }
        let key: String = chars[key_start..index].iter().collect();
        index += 1;

        let value = if index < chars.len() && chars[index] == '"' {
            index += 1;
            let mut value = String::new();
            let mut closed = false;
            while index < chars.len() {
                match chars[index] {
                    '"' => {
                        index += 1;
                        closed = true;
                        break;
                    }
                    '\\' => {
                        index += 1;
                        if index >= chars.len() || !matches!(chars[index], '"' | '\\') {
                            return Err(at(
                                path,
                                line,
                                "quoted attributes may escape only quote and backslash",
                            ));
                        }
                        value.push(chars[index]);
                        index += 1;
                    }
                    character => {
                        value.push(character);
                        index += 1;
                    }
                }
            }
            if !closed {
                return Err(at(
                    path,
                    line,
                    &format!("attribute '{key}' has an unterminated quote"),
                ));
            }
            if index < chars.len() && !chars[index].is_whitespace() {
                return Err(at(
                    path,
                    line,
                    "quoted attributes must be separated by whitespace",
                ));
            }
            value
        } else {
            let value_start = index;
            while index < chars.len() && !chars[index].is_whitespace() {
                index += 1;
            }
            chars[value_start..index].iter().collect()
        };

        if value.is_empty() {
            return Err(at(
                path,
                line,
                &format!("attribute '{key}' cannot be empty"),
            ));
        }
        if attributes.insert(key.clone(), value).is_some() {
            return Err(at(path, line, &format!("attribute '{key}' is repeated")));
        }
    }
    Ok((command, attributes))
}

fn ensure_attributes(
    path: &str,
    line: usize,
    attributes: &BTreeMap<String, String>,
    allowed: &[&str],
    allow_config: bool,
) -> Result<(), String> {
    for key in attributes.keys() {
        let known = allowed.contains(&key.as_str())
            || (allow_config && key.strip_prefix("config.").is_some_and(valid_config_key));
        if !known {
            return Err(at(path, line, &format!("unknown attribute '{key}'")));
        }
    }
    Ok(())
}

fn valid_config_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn required_attribute(
    path: &str,
    line: usize,
    attributes: &BTreeMap<String, String>,
    key: &str,
) -> Result<String, String> {
    attributes
        .get(key)
        .cloned()
        .ok_or_else(|| at(path, line, &format!("missing required attribute '{key}'")))
}

fn parse_bool(path: &str, line: usize, key: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(at(
            path,
            line,
            &format!("attribute '{key}' must be true or false"),
        )),
    }
}

fn parse_when_attribute(
    path: &str,
    line: usize,
    attributes: &BTreeMap<String, String>,
) -> Result<Option<Condition>, String> {
    attributes
        .get("when")
        .map(|value| {
            let (flag, expected) = value
                .split_once(':')
                .ok_or_else(|| at(path, line, "when must use flag:true or flag:false"))?;
            if flag.is_empty() {
                return Err(at(path, line, "when flag cannot be empty"));
            }
            Ok(Condition {
                flag: flag.to_owned(),
                value: parse_bool(path, line, "when", expected)?,
            })
        })
        .transpose()
}

fn parse_effect(path: &str, line: usize, value: &str) -> Result<Effect, String> {
    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        ["set_flag", flag, expected] if !flag.is_empty() => Ok(Effect::SetFlag {
            flag: (*flag).to_owned(),
            value: parse_bool(path, line, "effect", expected)?,
        }),
        _ => Err(at(
            path,
            line,
            "effect must use set_flag:flag:true or set_flag:flag:false",
        )),
    }
}

fn markdown_plain_text(markdown: &str) -> String {
    let parser = Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let mut output = String::new();
    for event in parser {
        match event {
            Event::Text(value) | Event::Code(value) => output.push_str(&value),
            Event::SoftBreak | Event::HardBreak => output.push(' '),
            _ => {}
        }
    }
    output
}

fn at(path: &str, line: usize, message: &str) -> String {
    format!("{path}:{line}: {message}")
}

#[cfg(test)]
mod tests {
    use super::{load_bundled_story, parse_chapter_sources};
    use crate::commands::story::engine::{Character, StoryBeat};

    #[test]
    fn bundled_chapters_compile_into_one_story_with_typed_dialogue() {
        let story = load_bundled_story().expect("bundled Lantern Guild story should compile");
        assert_eq!(story.chapters.len(), 14);
        assert_eq!(story.scenes.len(), 54);
        assert!(story.characters.len() >= 8);
        assert!(
            story
                .scenes
                .iter()
                .flat_map(|scene| &scene.beats)
                .any(|beat| matches!(beat, StoryBeat::Dialogue { .. })),
            "dialogue should remain typed instead of becoming anonymous narration"
        );
    }

    #[test]
    fn objective_hints_are_typed_and_preserve_progressive_order() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
Build the ledger.
:::objective id=build-ledger title="Build the ledger" kind=project_valid
Create the ledger feature.
:::
:::hint level=1
Start with the table declaration.
:::
:::hint level=2
Then add the unique index.
:::
:::choice id=finish target=ending
Continue.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let story = parse_validated_story(source).expect("ordered objective hints should parse");
        let objective = story.objective("build-ledger").unwrap();
        assert_eq!(objective.hints.len(), 2);
        assert_eq!(objective.hints[0].level, 1);
        assert_eq!(objective.hints[1].level, 2);
        assert!(objective.hints[1].markdown.contains("unique index"));
    }

    #[test]
    fn objective_hints_must_follow_an_objective_and_start_at_level_one() {
        let before_objective = r#"# Chapter 01 — Parser Test
:::scene id=start title="Start"
:::hint level=1
A misplaced hint.
:::
:::choice id=finish target=ending
Continue.
:::
:::
:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(
            &[("parser-test.md", before_objective)],
            test_characters(),
        )
        .expect_err("a hint without an objective must be rejected");
        assert!(
            error.contains("hints must immediately follow the objective or another hint")
        );

        let out_of_order = r#"# Chapter 01 — Parser Test
:::scene id=start title="Start"
:::objective id=build-ledger title="Build the ledger" kind=project_valid
Create the ledger feature.
:::
:::hint level=2
This skips the first hint.
:::
:::choice id=finish target=ending
Continue.
:::
:::
:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(&[("parser-test.md", out_of_order)], test_characters())
            .expect_err("hint levels must be contiguous and ordered");
        assert!(error.contains("expected level 1"));

        let after_choice = r#"# Chapter 01 — Parser Test
:::scene id=start title="Start"
:::objective id=build-ledger title="Build the ledger" kind=project_valid
Create the ledger feature.
:::
:::choice id=finish target=ending
Continue.
:::
:::hint level=1
This hint is no longer adjacent to its objective.
:::
:::
:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(&[("parser-test.md", after_choice)], test_characters())
            .expect_err("hints must immediately follow their objective");
        assert!(error.contains("hints must immediately follow the objective or another hint"));
    }

    #[test]
    fn directives_inside_fenced_markdown_code_are_not_parsed() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
A literal example:

~~~md
:::dialogue speaker=missing
This is code, not dialogue.
:::
~~~

:::choice id=finish target=ending
Finish.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let story = parse_chapter_sources(
            &[("parser-test.md", source)],
            vec![Character {
                id: "mira".into(),
                name: "Mira".into(),
                description: String::new(),
                source: super::SourceLocation::new("parser-test.md", 1),
            }],
        )
        .expect("fenced directives should remain ordinary Markdown");
        assert_eq!(story.scenes[0].beats.len(), 1);
    }

    #[test]
    fn unknown_attributes_report_the_chapter_and_line() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start" surprise=yes
Text.
:::choice id=finish target=ending
Finish.
:::
:::
:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(
            &[("parser-test.md", source)],
            vec![Character {
                id: "mira".into(),
                name: "Mira".into(),
                description: String::new(),
                source: super::SourceLocation::new("parser-test.md", 1),
            }],
        )
        .expect_err("unknown attributes must be rejected");
        assert!(error.contains("parser-test.md:3"));
        assert!(error.contains("unknown attribute 'surprise'"));
    }

    fn test_characters() -> Vec<Character> {
        vec![Character {
            id: "mira".into(),
            name: "Mira".into(),
            description: String::new(),
            source: super::SourceLocation::new("characters.md", 1),
        }]
    }

    fn parse_validated_story(source: &str) -> Result<super::Story, String> {
        let story = parse_chapter_sources(&[("parser-test.md", source)], test_characters())?;
        story.validate_structure()?;
        Ok(story)
    }

    #[test]
    fn nested_control_points_are_rejected_at_the_nested_declaration() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
:::choice id=finish target=ending
Finish.
:::dialogue speaker=mira
This nested dialogue is not part of the choice grammar.
:::
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(&[("parser-test.md", source)], test_characters())
            .expect_err("nested control points must be rejected");
        assert!(error.starts_with("parser-test.md:6:"));
        assert!(error.contains("nested control points are not supported"));
    }

    #[test]
    fn duplicate_scene_ids_report_the_second_scene_declaration() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
Opening.
:::choice id=first target=ending
Continue.
:::
:::

:::scene id=start title="Duplicate"
Another opening.
:::choice id=second target=ending
Continue.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_chapter_sources(&[("parser-test.md", source)], test_characters())
            .expect_err("a chapter cannot reuse a scene ID");
        assert!(error.starts_with("parser-test.md:10:"));
        assert!(error.contains("duplicate scene ID 'start'"));
    }

    #[test]
    fn duplicate_scene_ids_across_chapters_report_the_second_source_location() {
        let first = r#"# Chapter 01 — First

:::scene id=shared title="First"
First scene.
:::
"#;
        let second = r#"# Chapter 02 — Second

:::scene id=shared title="Duplicate"
Second scene.
:::
"#;
        let error = parse_chapter_sources(
            &[("chapter-one.md", first), ("chapter-two.md", second)],
            test_characters(),
        )
        .expect_err("scene IDs must be unique across all chapters");
        assert!(error.starts_with("chapter-two.md:3:"));
        assert!(error.contains("duplicate scene ID 'shared'"));
    }

    #[test]
    fn duplicate_choice_ids_report_the_second_choice_declaration() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
Choose.
:::choice id=finish target=ending
First.
:::
:::choice id=finish target=ending
Second.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_validated_story(source).expect_err("choice IDs must be globally unique");
        assert!(error.starts_with("parser-test.md:8:"));
        assert!(error.contains("duplicate choice ID 'finish'"));
    }

    #[test]
    fn missing_choice_targets_report_the_authored_choice_line() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
Choose.
:::choice id=go-now target=missing
Go.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error =
            parse_validated_story(source).expect_err("every choice target must name a scene");
        assert!(error.starts_with("parser-test.md:5:"));
        assert!(error.contains("choice 'go-now' points to missing scene 'missing'"));
    }

    #[test]
    fn unknown_dialogue_characters_report_the_dialogue_line() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start"
:::dialogue speaker=unknown
Hello.
:::
:::choice id=finish target=ending
Continue.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let error = parse_validated_story(source)
            .expect_err("dialogue must reference a character in the catalogue");
        assert!(error.starts_with("parser-test.md:4:"));
        assert!(error.contains("references unknown dialogue character 'unknown'"));
    }

    #[test]
    fn malformed_control_point_headers_are_rejected() {
        let source = r#"# Chapter 01 — Parser Test

:::scene id=start title="Start
Text.
:::
"#;
        let error = parse_chapter_sources(&[("broken.md", source)], test_characters())
            .expect_err("unterminated quoted attributes must be rejected");
        assert!(error.contains("broken.md:3"));
        assert!(error.contains("unterminated quote"));
    }
}
