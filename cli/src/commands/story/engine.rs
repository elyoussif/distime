pub(super) use super::content::{
    Chapter, Character, Choice, Condition, Effect, Objective, ObjectiveCheck, ObjectiveHint,
    STORY_CONTENT_VERSION, Scene, SourceLocation, Story, StoryBeat,
};
use super::{content, simulation::SimulationReport};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SAVE_SCHEMA_VERSION: u32 = 1;
const MAX_REACHABLE_STORY_STATES: usize = 100_000;
static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct StoryState {
    pub schema_version: u32,
    #[serde(alias = "campaign_version")]
    pub story_version: u32,
    pub run_id: String,
    pub player_name: String,
    pub current_scene: String,
    pub visited_scenes: BTreeSet<String>,
    pub decisions: BTreeMap<String, String>,
    pub flags: BTreeMap<String, bool>,
    #[serde(default)]
    pub completed_objectives: BTreeSet<String>,
    #[serde(default)]
    pub revealed_hints: BTreeMap<String, u32>,
    pub completed: bool,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl Condition {
    pub fn matches(&self, state: &StoryState) -> bool {
        state.flags.get(&self.flag).copied().unwrap_or(false) == self.value
    }
}

impl Effect {
    fn apply(&self, state: &mut StoryState) {
        match self {
            Self::SetFlag { flag, value } => {
                state.flags.insert(flag.clone(), *value);
            }
        }
    }
}

impl StoryBeat {
    pub fn visible(&self, state: &StoryState) -> bool {
        self.condition()
            .is_none_or(|condition| condition.matches(state))
    }

    pub fn condition(&self) -> Option<&Condition> {
        match self {
            Self::Narration { when, .. } | Self::Dialogue { when, .. } => when.as_ref(),
        }
    }

    pub fn markdown(&self) -> &str {
        match self {
            Self::Narration { markdown, .. } | Self::Dialogue { markdown, .. } => markdown,
        }
    }

    pub fn source(&self) -> &SourceLocation {
        match self {
            Self::Narration { source, .. } | Self::Dialogue { source, .. } => source,
        }
    }
}

impl Choice {
    pub fn available(&self, state: &StoryState) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.matches(state))
    }
}

impl Story {
    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn chapter(&self, id: &str) -> Option<&Chapter> {
        self.chapters.iter().find(|chapter| chapter.id == id)
    }

    pub fn character(&self, id: &str) -> Option<&Character> {
        self.characters.iter().find(|character| character.id == id)
    }

    pub fn bundled_with_simulation() -> Result<(Self, SimulationReport), String> {
        let story = content::load_bundled_story()?;
        story.validate_structure()?;
        let report = super::simulation::explore(&story, MAX_REACHABLE_STORY_STATES)?;
        Ok((story, report))
    }

    pub(super) fn validate_structure(&self) -> Result<(), String> {
        let mut chapter_ids = HashSet::new();
        let mut character_ids = HashSet::new();
        let mut scene_ids = HashSet::new();
        let mut chapter_scene_ids = HashSet::new();
        let mut choice_ids = HashSet::new();
        let mut produced_flags = HashSet::new();

        if self.version != STORY_CONTENT_VERSION {
            return Err(format!(
                "unsupported Lantern Guild content revision {}; this runtime supports {}",
                self.version, STORY_CONTENT_VERSION
            ));
        }
        if self.chapters.is_empty() || self.scenes.is_empty() {
            return Err("story must contain at least one chapter and one scene".into());
        }

        for chapter in &self.chapters {
            if !valid_slug(&chapter.id) || !chapter_ids.insert(chapter.id.as_str()) {
                return Err(source_error(
                    &chapter.source,
                    format!("empty, invalid, or duplicate chapter ID '{}'", chapter.id),
                ));
            }
            if chapter.title.trim().is_empty() || chapter.scene_ids.is_empty() {
                return Err(source_error(
                    &chapter.source,
                    format!(
                        "chapter '{}' needs a title and at least one scene",
                        chapter.id
                    ),
                ));
            }
            for scene_id in &chapter.scene_ids {
                if !chapter_scene_ids.insert(scene_id.as_str()) {
                    return Err(source_error(
                        &chapter.source,
                        format!("scene '{scene_id}' appears in more than one chapter"),
                    ));
                }
                if !self
                    .scenes
                    .iter()
                    .any(|scene| scene.id.as_str() == scene_id.as_str())
                {
                    return Err(source_error(
                        &chapter.source,
                        format!(
                            "chapter '{}' lists a scene that does not exist: '{scene_id}'",
                            chapter.id
                        ),
                    ));
                }
            }
        }

        for character in &self.characters {
            if !valid_slug(&character.id) || !character_ids.insert(character.id.as_str()) {
                return Err(source_error(
                    &character.source,
                    format!(
                        "empty, invalid, or duplicate character ID '{}'",
                        character.id
                    ),
                ));
            }
            if character.name.trim().is_empty() {
                return Err(source_error(
                    &character.source,
                    format!("character '{}' needs a display name", character.id),
                ));
            }
        }

        for scene in &self.scenes {
            if !valid_slug(&scene.id) || !scene_ids.insert(scene.id.as_str()) {
                return Err(source_error(
                    &scene.source,
                    format!("empty, invalid, or duplicate scene ID '{}'", scene.id),
                ));
            }
            if !chapter_ids.contains(scene.chapter_id.as_str()) {
                return Err(source_error(
                    &scene.source,
                    format!(
                        "scene '{}' references unknown chapter '{}'",
                        scene.id, scene.chapter_id
                    ),
                ));
            }
            if !chapter_scene_ids.contains(scene.id.as_str()) {
                return Err(source_error(
                    &scene.source,
                    format!("scene '{}' is not listed by its chapter", scene.id),
                ));
            }
            if scene.title.trim().is_empty() || scene.beats.is_empty() {
                return Err(source_error(
                    &scene.source,
                    format!("scene '{}' needs a title and narrative beats", scene.id),
                ));
            }
            if scene.ending != scene.choices.is_empty() {
                return Err(source_error(
                    &scene.source,
                    format!(
                        "scene '{}' must either offer choices or be an ending",
                        scene.id
                    ),
                ));
            }

            for beat in &scene.beats {
                if beat.markdown().trim().is_empty() {
                    return Err(source_error(
                        beat.source(),
                        format!("scene '{}' contains an empty story beat", scene.id),
                    ));
                }
                if let StoryBeat::Dialogue { speaker, .. } = beat
                    && !character_ids.contains(speaker.as_str())
                {
                    return Err(source_error(
                        beat.source(),
                        format!(
                            "scene '{}' references unknown dialogue character '{speaker}'",
                            scene.id
                        ),
                    ));
                }
                if let Some(condition) = beat.condition()
                    && !valid_flag(&condition.flag)
                {
                    return Err(source_error(
                        beat.source(),
                        format!(
                            "scene '{}' uses an invalid story flag '{}'",
                            scene.id, condition.flag
                        ),
                    ));
                }
            }

            for choice in &scene.choices {
                if !valid_slug(&choice.id) || !choice_ids.insert(choice.id.as_str()) {
                    return Err(source_error(
                        &choice.source,
                        format!("empty, invalid, or duplicate choice ID '{}'", choice.id),
                    ));
                }
                if choice.label.trim().is_empty() {
                    return Err(source_error(
                        &choice.source,
                        format!("choice '{}' needs a label", choice.id),
                    ));
                }
                if let Some(condition) = &choice.when
                    && !valid_flag(&condition.flag)
                {
                    return Err(source_error(
                        &choice.source,
                        format!(
                            "choice '{}' uses an invalid condition flag '{}'",
                            choice.id, condition.flag
                        ),
                    ));
                }
                if let Some(Effect::SetFlag { flag, .. }) = &choice.effect {
                    if !valid_flag(flag) {
                        return Err(source_error(
                            &choice.source,
                            format!("choice '{}' sets an invalid flag '{flag}'", choice.id),
                        ));
                    }
                    produced_flags.insert(flag.as_str());
                }
            }
        }

        let mut objective_ids = HashSet::new();
        for objective in &self.objectives {
            if !valid_slug(&objective.id) || !objective_ids.insert(objective.id.as_str()) {
                return Err(source_error(
                    &objective.source,
                    format!(
                        "empty, invalid, or duplicate objective ID '{}'",
                        objective.id
                    ),
                ));
            }
            if objective.title.trim().is_empty() || objective.instructions.trim().is_empty() {
                return Err(source_error(
                    &objective.source,
                    format!(
                        "objective '{}' needs a title and instructions",
                        objective.id
                    ),
                ));
            }
            if !valid_identifier(&objective.check.kind) {
                return Err(source_error(
                    &objective.source,
                    format!(
                        "objective '{}' has an invalid check kind '{}'",
                        objective.id, objective.check.kind
                    ),
                ));
            }
            if !objective.check.config.is_object() {
                return Err(source_error(
                    &objective.source,
                    format!(
                        "objective '{}' check config must be an object",
                        objective.id
                    ),
                ));
            }
            for (index, hint) in objective.hints.iter().enumerate() {
                let expected_level = index as u32 + 1;
                if hint.level != expected_level {
                    return Err(source_error(
                        &hint.source,
                        format!(
                            "objective '{}' hint levels must be contiguous; expected level {expected_level}",
                            objective.id
                        ),
                    ));
                }
                if hint.markdown.trim().is_empty() {
                    return Err(source_error(
                        &hint.source,
                        format!("objective '{}' contains an empty hint", objective.id),
                    ));
                }
            }
        }

        let mut used_objectives = HashSet::new();
        for scene in &self.scenes {
            if let Some(objective_id) = scene.objective.as_deref() {
                if !objective_ids.contains(objective_id) {
                    return Err(source_error(
                        &scene.source,
                        format!(
                            "scene '{}' references missing objective '{objective_id}'",
                            scene.id
                        ),
                    ));
                }
                if scene.ending {
                    return Err(source_error(
                        &scene.source,
                        format!("ending scene '{}' cannot require an objective", scene.id),
                    ));
                }
                if !used_objectives.insert(objective_id) {
                    return Err(source_error(
                        &scene.source,
                        format!("objective '{objective_id}' is assigned to more than one scene"),
                    ));
                }
            }
        }
        if let Some(unused) = self
            .objectives
            .iter()
            .find(|objective| !used_objectives.contains(objective.id.as_str()))
        {
            return Err(source_error(
                &unused.source,
                format!("objective '{}' is not assigned to a scene", unused.id),
            ));
        }

        if !scene_ids.contains(self.start_scene.as_str()) {
            let source = &self.scenes[0].source;
            return Err(source_error(
                source,
                format!("start scene '{}' does not exist", self.start_scene),
            ));
        }

        for scene in &self.scenes {
            for beat in &scene.beats {
                if let Some(condition) = beat.condition()
                    && !produced_flags.contains(condition.flag.as_str())
                {
                    return Err(source_error(
                        beat.source(),
                        format!(
                            "scene '{}' references a flag that no choice sets: '{}'",
                            scene.id, condition.flag
                        ),
                    ));
                }
            }
            for choice in &scene.choices {
                if !scene_ids.contains(choice.target.as_str()) {
                    return Err(source_error(
                        &choice.source,
                        format!(
                            "choice '{}' points to missing scene '{}'",
                            choice.id, choice.target
                        ),
                    ));
                }
                if let Some(condition) = &choice.when
                    && !produced_flags.contains(condition.flag.as_str())
                {
                    return Err(source_error(
                        &choice.source,
                        format!(
                            "choice '{}' references a flag that no choice sets: '{}'",
                            choice.id, condition.flag
                        ),
                    ));
                }
            }
        }

        // Saves key one decision by scene ID, so a playable route must be
        // a simple path. Reject cycles before simulation or save handling.
        let mut incoming_edges: BTreeMap<&str, usize> = self
            .scenes
            .iter()
            .map(|scene| (scene.id.as_str(), 0))
            .collect();
        for scene in &self.scenes {
            for choice in &scene.choices {
                *incoming_edges
                    .get_mut(choice.target.as_str())
                    .expect("choice targets were validated above") += 1;
            }
        }

        let mut ready = VecDeque::new();
        for scene in &self.scenes {
            if incoming_edges.get(scene.id.as_str()) == Some(&0) {
                ready.push_back(scene.id.as_str());
            }
        }

        let mut visited_count = 0usize;
        while let Some(scene_id) = ready.pop_front() {
            visited_count += 1;
            let scene = self
                .scene(scene_id)
                .expect("queued scene IDs come from the validated scene list");
            for choice in &scene.choices {
                let incoming = incoming_edges
                    .get_mut(choice.target.as_str())
                    .expect("choice targets were validated above");
                *incoming -= 1;
                if *incoming == 0 {
                    ready.push_back(choice.target.as_str());
                }
            }
        }

        if visited_count != self.scenes.len() {
            let scene = self
                .scenes
                .iter()
                .find(|scene| incoming_edges.get(scene.id.as_str()).copied().unwrap_or(0) > 0)
                .expect("a graph with unprocessed nodes contains a cycle");
            return Err(source_error(
                &scene.source,
                format!(
                    "story graph contains a cycle through scene '{}'; a playthrough cannot visit a scene more than once",
                    scene.id
                ),
            ));
        }

        if !self.scenes.iter().any(|scene| scene.ending) {
            let source = &self.scenes[self.scenes.len() - 1].source;
            return Err(source_error(
                source,
                "story must contain at least one ending",
            ));
        }
        Ok(())
    }
    pub fn simulate(&self) -> Result<SimulationReport, String> {
        self.simulate_with_limit(MAX_REACHABLE_STORY_STATES)
    }

    pub(crate) fn simulate_with_limit(
        &self,
        state_limit: usize,
    ) -> Result<SimulationReport, String> {
        self.validate_structure()?;
        super::simulation::explore(self, state_limit)
    }

    pub fn validate(&self) -> Result<(), String> {
        let report = self.simulate()?;
        self.validate_simulation_report(&report)
    }

    pub(crate) fn validate_simulation_report(
        &self,
        report: &SimulationReport,
    ) -> Result<(), String> {
        if let Some(dead_end) = report.dead_ends.first() {
            if let Some(scene) = self.scene(&dead_end.scene_id) {
                return Err(source_error(
                    &scene.source,
                    format!(
                        "scene '{}' has a reachable state with no available choices; its flag conditions can trap the player",
                        dead_end.scene_id
                    ),
                ));
            }
            return Err(format!(
                "simulation report references unknown dead-end scene '{}'",
                dead_end.scene_id
            ));
        }

        if let Some(unreachable) = report
            .scenes
            .iter()
            .find(|scene| scene.reachable_states == 0)
        {
            if let Some(scene) = self.scene(&unreachable.scene_id) {
                return Err(source_error(
                    &scene.source,
                    format!("scene '{}' is unreachable from the story's start", scene.id),
                ));
            }
            return Err(format!(
                "simulation report references unknown scene '{}'",
                unreachable.scene_id
            ));
        }
        if let Some(unavailable) = report
            .choices
            .iter()
            .find(|choice| choice.available_states == 0)
        {
            if let Some(scene) = self.scene(&unavailable.scene_id) {
                if let Some(choice) = scene
                    .choices
                    .iter()
                    .find(|choice| choice.id == unavailable.choice_id)
                {
                    return Err(source_error(
                        &choice.source,
                        format!(
                            "choice '{}' in scene '{}' is never available in any reachable story state",
                            choice.id, scene.id
                        ),
                    ));
                }
                return Err(source_error(
                    &scene.source,
                    format!(
                        "simulation report references unknown choice '{}' in scene '{}'",
                        unavailable.choice_id, scene.id
                    ),
                ));
            }
            return Err(format!(
                "simulation report references unknown scene '{}' for choice '{}'",
                unavailable.scene_id, unavailable.choice_id
            ));
        }

        if report.endings.is_empty() {
            if let Some(start) = self.scene(&self.start_scene) {
                return Err(source_error(
                    &start.source,
                    "no ending is reachable under the story's flag conditions",
                ));
            }
            return Err("no ending is reachable under the story's flag conditions".into());
        }
        Ok(())
    }

    pub fn new_state(&self, player_name: &str) -> StoryState {
        let now = unix_time_ms();
        let sequence = RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("run-{now}-{}-{sequence}", std::process::id());

        let starts_at_ending = self
            .scene(&self.start_scene)
            .is_some_and(|scene| scene.ending);

        StoryState {
            schema_version: SAVE_SCHEMA_VERSION,
            story_version: self.version,
            run_id,
            player_name: player_name.to_owned(),
            current_scene: self.start_scene.clone(),
            visited_scenes: BTreeSet::from([self.start_scene.clone()]),
            decisions: BTreeMap::new(),
            flags: BTreeMap::new(),
            completed_objectives: BTreeSet::new(),
            revealed_hints: BTreeMap::new(),
            completed: starts_at_ending,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            completed_at_unix_ms: starts_at_ending.then_some(now),
        }
    }

    /// Validate a persisted state before it is resumed, changed, or saved.
    ///
    /// Saves are untrusted input. Validate their references and invariants
    /// against the active story instead of trusting their serialized fields.
    pub fn validate_state(&self, state: &StoryState) -> Result<(), String> {
        if state.schema_version != SAVE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported story save schema {}; this runtime supports {}",
                state.schema_version, SAVE_SCHEMA_VERSION
            ));
        }
        if state.story_version != self.version {
            return Err("the save belongs to a different story content revision".into());
        }
        if !valid_run_id(&state.run_id) {
            return Err("the save has an invalid run ID".into());
        }

        let player_name_length = state.player_name.chars().count();
        if !(1..=32).contains(&player_name_length)
            || state.player_name.chars().any(char::is_control)
        {
            return Err("the save has an invalid player name".into());
        }
        if state.created_at_unix_ms > state.updated_at_unix_ms {
            return Err("the save update timestamp predates its creation timestamp".into());
        }

        if state.visited_scenes.is_empty()
            || !state.visited_scenes.contains(&self.start_scene)
            || !state.visited_scenes.contains(&state.current_scene)
        {
            return Err("the save's visited-scene history is incomplete".into());
        }
        for scene_id in &state.visited_scenes {
            if self.scene(scene_id).is_none() {
                return Err(format!(
                    "the save references unknown visited scene '{scene_id}'"
                ));
            }
        }

        let mut produced_flags = HashSet::new();
        for scene in &self.scenes {
            for choice in &scene.choices {
                if let Some(Effect::SetFlag { flag, .. }) = &choice.effect {
                    produced_flags.insert(flag.as_str());
                }
            }
        }
        for flag in state.flags.keys() {
            if !valid_flag(flag) || !produced_flags.contains(flag.as_str()) {
                return Err(format!("the save contains unknown story flag '{flag}'"));
            }
        }

        for (scene_id, choice_id) in &state.decisions {
            if !state.visited_scenes.contains(scene_id) {
                return Err(format!(
                    "the save records a decision for unvisited scene '{scene_id}'"
                ));
            }
            let scene = self.scene(scene_id).ok_or_else(|| {
                format!("the save records a decision for unknown scene '{scene_id}'")
            })?;
            let choice = scene
                .choices
                .iter()
                .find(|choice| choice.id == *choice_id)
                .ok_or_else(|| {
                    format!("the save records unknown choice '{choice_id}' for scene '{scene_id}'")
                })?;
            if !state.visited_scenes.contains(&choice.target) {
                return Err(format!(
                    "the save records choice '{choice_id}' but not its destination scene '{}'",
                    choice.target
                ));
            }
        }

        for objective_id in &state.completed_objectives {
            let objective = self.objective(objective_id).ok_or_else(|| {
                format!("the save references unknown completed objective '{objective_id}'")
            })?;
            let assigned_scene = self
                .scenes
                .iter()
                .find(|scene| scene.objective.as_deref() == Some(objective.id.as_str()));
            if !assigned_scene.is_some_and(|scene| state.visited_scenes.contains(&scene.id)) {
                return Err(format!(
                    "the save marks objective '{objective_id}' complete without visiting its scene"
                ));
            }
        }

        for (objective_id, revealed_count) in &state.revealed_hints {
            let objective = self.objective(objective_id).ok_or_else(|| {
                format!("the save references unknown hinted objective '{objective_id}'")
            })?;
            if *revealed_count == 0 || *revealed_count as usize > objective.hints.len() {
                return Err(format!(
                    "the save has invalid hint progress for objective '{objective_id}'"
                ));
            }
            let assigned_scene = self
                .scenes
                .iter()
                .find(|scene| scene.objective.as_deref() == Some(objective.id.as_str()));
            if !assigned_scene.is_some_and(|scene| state.visited_scenes.contains(&scene.id)) {
                return Err(format!(
                    "the save reveals a hint for objective '{objective_id}' without visiting its scene"
                ));
            }
        }

        let current_scene = self.scene(&state.current_scene).ok_or_else(|| {
            format!(
                "the save references unknown current scene '{}'",
                state.current_scene
            )
        })?;
        if state.completed != current_scene.ending {
            return Err("the save completion flag does not match its current scene".into());
        }
        match (state.completed, state.completed_at_unix_ms) {
            (true, Some(completed_at))
                if (state.created_at_unix_ms..=state.updated_at_unix_ms)
                    .contains(&completed_at) => {}
            (true, _) => {
                return Err("a completed save needs a valid completion timestamp".into());
            }
            (false, Some(_)) => {
                return Err("an unfinished save cannot have a completion timestamp".into());
            }
            (false, None) => {}
        }

        self.validate_recorded_path(state)?;

        Ok(())
    }

    /// Rebuild the saved route from the bundled story graph instead of trusting
    /// individually plausible scene, choice, and flag fields in the save.
    fn validate_recorded_path(&self, state: &StoryState) -> Result<(), String> {
        let mut current_scene = self.start_scene.clone();
        let mut visited_scenes = BTreeSet::from([current_scene.clone()]);
        let mut decisions = BTreeMap::new();
        let mut flags = BTreeMap::new();
        let mut completed_objectives = BTreeSet::new();

        while current_scene != state.current_scene {
            if decisions.len() >= state.decisions.len() {
                return Err(format!(
                    "the save's recorded path does not reach its claimed current scene '{}'",
                    state.current_scene
                ));
            }

            let scene = self.scene(&current_scene).ok_or_else(|| {
                format!("the recorded path reaches unknown scene '{current_scene}'")
            })?;
            if scene.ending {
                return Err(format!(
                    "the save's recorded path continues beyond ending scene '{}'",
                    scene.id
                ));
            }

            if let Some(objective_id) = scene.objective.as_deref() {
                if !state.completed_objectives.contains(objective_id) {
                    return Err(format!(
                        "the save leaves objective scene '{}' without verifying objective '{objective_id}'",
                        scene.id
                    ));
                }
                completed_objectives.insert(objective_id.to_owned());
            }

            let choice_id = state.decisions.get(&current_scene).ok_or_else(|| {
                format!(
                    "the save has no recorded choice for scene '{}' on the path to '{}'",
                    current_scene, state.current_scene
                )
            })?;
            let choice = scene
                .choices
                .iter()
                .find(|choice| choice.id == *choice_id)
                .ok_or_else(|| {
                    format!(
                        "the save records unknown choice '{choice_id}' for scene '{}'",
                        current_scene
                    )
                })?;

            if let Some(condition) = &choice.when
                && flags.get(&condition.flag).copied().unwrap_or(false) != condition.value
            {
                return Err(format!(
                    "the save records choice '{}' while its condition '{}' is not satisfied",
                    choice.id, condition.flag
                ));
            }

            decisions.insert(current_scene.clone(), choice.id.clone());
            if let Some(Effect::SetFlag { flag, value }) = &choice.effect {
                flags.insert(flag.clone(), *value);
            }

            current_scene = choice.target.clone();
            if !visited_scenes.insert(current_scene.clone()) {
                return Err(format!(
                    "the save's recorded path loops through scene '{}' more than once",
                    current_scene
                ));
            }
        }

        // The active scene may have a verified objective even though the player
        // has not selected the next choice yet.
        if let Some(objective_id) = self
            .scene(&current_scene)
            .and_then(|scene| scene.objective.as_deref())
            && state.completed_objectives.contains(objective_id)
        {
            completed_objectives.insert(objective_id.to_owned());
        }

        if decisions != state.decisions {
            return Err(
                "the save contains decisions that do not belong to its recorded route".into(),
            );
        }
        if visited_scenes != state.visited_scenes {
            return Err(
                "the save's visited-scene history does not match its recorded route".into(),
            );
        }
        if flags != state.flags {
            return Err(
                "the save's story flags do not match the effects of its recorded choices".into(),
            );
        }
        if completed_objectives != state.completed_objectives {
            return Err(
                "the save's completed objectives do not match the objectives on its recorded route"
                    .into(),
            );
        }

        Ok(())
    }

    pub fn is_compatible_with(&self, state: &StoryState) -> bool {
        self.validate_state(state).is_ok()
    }

    pub fn objective(&self, id: &str) -> Option<&Objective> {
        self.objectives.iter().find(|objective| objective.id == id)
    }

    pub fn current_objective<'a>(&'a self, state: &StoryState) -> Option<&'a Objective> {
        self.scene(&state.current_scene)
            .and_then(|scene| scene.objective.as_deref())
            .and_then(|id| self.objective(id))
    }

    pub(super) fn reveal_next_hint(
        &self,
        state: &mut StoryState,
    ) -> Result<Option<ObjectiveHint>, String> {
        if !self.is_compatible_with(state) {
            return Err("this save is not compatible with the active story".into());
        }
        if state.completed {
            return Err("this story run has already reached an ending".into());
        }
        let objective_id = self
            .current_objective(state)
            .map(|objective| objective.id.clone())
            .ok_or_else(|| "the current scene has no project objective".to_owned())?;
        if state.completed_objectives.contains(&objective_id) {
            return Err(format!(
                "objective '{objective_id}' has already been verified"
            ));
        }
        let objective = self
            .objective(&objective_id)
            .ok_or_else(|| format!("objective '{objective_id}' no longer exists"))?;
        let revealed_count = state
            .revealed_hints
            .get(&objective_id)
            .copied()
            .unwrap_or(0);
        let Some(hint) = objective.hints.get(revealed_count as usize).cloned() else {
            return Ok(None);
        };
        state.revealed_hints.insert(objective_id, hint.level);
        state.updated_at_unix_ms = unix_time_ms().max(state.updated_at_unix_ms);
        Ok(Some(hint))
    }

    pub(crate) fn mark_current_objective_complete(
        &self,
        state: &mut StoryState,
    ) -> Result<(), String> {
        if !self.is_compatible_with(state) {
            return Err("this save is not compatible with the active story".into());
        }
        let objective_id = self
            .scene(&state.current_scene)
            .and_then(|scene| scene.objective.as_deref())
            .ok_or_else(|| "the current scene has no project objective".to_owned())?
            .to_owned();
        if self.objective(&objective_id).is_none() {
            return Err(format!("objective '{objective_id}' no longer exists"));
        }
        state.completed_objectives.insert(objective_id);
        state.updated_at_unix_ms = unix_time_ms().max(state.updated_at_unix_ms);
        Ok(())
    }

    pub fn choose(&self, state: &mut StoryState, choice_id: &str) -> Result<(), String> {
        if !self.is_compatible_with(state) {
            return Err("this save belongs to a different story version".into());
        }
        if state.completed {
            return Err("this story run has already reached an ending".into());
        }

        let scene = self
            .scene(&state.current_scene)
            .ok_or_else(|| format!("saved scene '{}' no longer exists", state.current_scene))?;
        if let Some(objective_id) = scene.objective.as_deref()
            && !state.completed_objectives.contains(objective_id)
        {
            return Err(format!(
                "objective '{objective_id}' must be verified before this scene can continue"
            ));
        }

        let choice = scene
            .choices
            .iter()
            .find(|choice| choice.id == choice_id)
            .ok_or_else(|| format!("choice '{choice_id}' is not part of this scene"))?;
        if !choice.available(state) {
            return Err(format!("choice '{choice_id}' is not currently available"));
        }

        state.decisions.insert(scene.id.clone(), choice.id.clone());
        if let Some(effect) = &choice.effect {
            effect.apply(state);
        }
        state.current_scene = choice.target.clone();
        state.visited_scenes.insert(choice.target.clone());
        state.updated_at_unix_ms = unix_time_ms().max(state.updated_at_unix_ms);

        let ending = self
            .scene(&choice.target)
            .is_some_and(|target| target.ending);
        state.completed = ending;
        state.completed_at_unix_ms = ending.then_some(state.updated_at_unix_ms);
        Ok(())
    }
}

fn source_error(source: &SourceLocation, message: impl std::fmt::Display) -> String {
    format!("{source}: {message}")
}

fn valid_run_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_lowercase()
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
        })
        && !value.ends_with('-')
        && !value.contains("--")
}

fn valid_slug(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.ends_with('-')
        && !value.contains("--")
}

fn valid_flag(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests {
    use super::{Story, StoryBeat};

    fn bundled() -> Story {
        Story::bundled_with_simulation()
            .expect("bundled Lantern Guild story should be valid")
            .0
    }

    #[test]
    fn bundled_story_has_a_valid_reachable_graph_and_multiple_chapters() {
        let story = bundled();
        story.validate().expect("story graph should be valid");
        assert_eq!(story.chapters.len(), 14);
        assert_eq!(story.scenes.len(), 59);
        assert!(story.characters.len() >= 8);
    }

    #[test]
    fn story_validation_rejects_cycles_that_saves_cannot_represent() {
        let source = r#"# Chapter 01 — Cyclic Story
:::scene id=start title="Start"
The path opens.
:::choice id=enter target=middle
Continue.
:::
:::
:::scene id=middle title="Middle"
The path bends back.
:::choice id=return target=start
Return.
:::
:::choice id=finish target=ending
Finish.
:::
:::
:::scene id=ending title="Ending" ending=true
The path ends.
:::
"#;
        let story =
            super::content::parse_chapter_sources(&[("cyclic-story.md", source)], Vec::new())
                .expect("the Markdown syntax should parse before graph validation");
        let error = story
            .validate_structure()
            .expect_err("a route must not revisit a scene");
        assert!(error.contains("story graph contains a cycle"));
        assert!(error.contains("playthrough cannot visit a scene more than once"));
    }

    #[test]
    fn incident_ledger_routes_preserve_distinct_investigation_approaches() {
        let story = bundled();
        let opening = story.scene("the-bellharbor-case").unwrap();
        assert_eq!(opening.choices.len(), 2);
        assert_eq!(opening.choices[0].target, "follow-the-provenance");
        assert_eq!(opening.choices[1].target, "name-the-question");

        let source_route = story.scene("follow-the-provenance").unwrap();
        let source_choice = source_route
            .choices
            .iter()
            .find(|choice| choice.id == "carry-the-source-labels")
            .unwrap();
        assert_eq!(source_choice.target, "design-the-incident-ledger");
        assert!(matches!(
            source_choice.effect,
            Some(super::Effect::SetFlag { ref flag, value: true }) if flag == "began_with_provenance"
        ));

        let question_route = story.scene("name-the-question").unwrap();
        let question_choice = question_route
            .choices
            .iter()
            .find(|choice| choice.id == "keep-the-question-open")
            .unwrap();
        assert_eq!(question_choice.target, "design-the-incident-ledger");
        assert!(matches!(
            question_choice.effect,
            Some(super::Effect::SetFlag { ref flag, value: true }) if flag == "began_with_hypothesis"
        ));

        let finale = story.scene("the-ledger-keeps-its-margins").unwrap();
        assert!(
            !finale.ending,
            "the case design must continue into the operator desk"
        );
        assert!(
            finale
                .choices
                .iter()
                .any(|choice| choice.target == "the-incident-desk"),
            "the case design should lead to the private incident desk"
        );
        assert!(
            finale
                .beats
                .iter()
                .any(|beat| beat.markdown().contains("case")),
            "the Incident Ledger should describe the open case-file boundary"
        );
    }

    #[test]
    fn observer_campaign_transitions_reach_the_three_ending_finale() {
        let story = bundled();
        for (from, to) in [
            ("the-observatory-ready", "the-unmarked-invitation"),
            ("invitation-watch-ready", "the-bellharbor-case"),
            ("the-incident-ledger-in-use", "the-unanswered-bell"),
        ] {
            let scene = story.scene(from).unwrap();
            assert!(
                !scene.ending,
                "{from} is a transition scene and must not complete the campaign"
            );
            assert!(
                scene.choices.iter().any(|choice| choice.target == to),
                "{from} must continue to {to}"
            );
        }
        let watchtower = story.scene("the-watchtower-ready").unwrap();
        assert!(
            !watchtower.ending,
            "the Watchtower completes the application before the narrative finale"
        );
        assert!(
            watchtower
                .choices
                .iter()
                .any(|choice| choice.target == "the-valley-remembers"),
            "the Watchtower should lead into the Guild's final council"
        );

        let council = story.scene("the-valley-remembers").unwrap();
        for ending_id in [
            "the-open-chronicle-ending",
            "the-quiet-archive-ending",
            "the-many-lamps-ending",
        ] {
            assert!(
                council
                    .choices
                    .iter()
                    .any(|choice| choice.target == ending_id),
                "the final council should offer the '{ending_id}' resolution"
            );
            assert!(
                story.scene(ending_id).unwrap().ending,
                "'{ending_id}' should be a completed campaign ending"
            );
        }
        story
            .validate()
            .expect("the complete story graph should be reachable");
    }

    #[test]
    fn early_guild_choices_are_remembered_after_branches_reconverge() {
        let story = bundled();
        for (scene_id, flag) in [
            ("the-first-light", "met_mira"),
            ("the-first-light", "met_orin"),
            ("the-first-record", "joined_watch"),
            ("the-first-record", "visited_market"),
            ("the-town-watch", "marketplace_open"),
            ("after-the-festival", "opened_carefully"),
        ] {
            let scene = story.scene(scene_id).unwrap();
            let passage = scene
                .beats
                .iter()
                .find(|beat| {
                    beat.condition()
                        .is_some_and(|condition| condition.flag == flag)
                })
                .unwrap_or_else(|| panic!("{scene_id} must remember '{flag}' after reconvergence"));
            let mut state = story.new_state("Ada");
            state.flags.insert(flag.to_owned(), true);
            assert!(
                passage.visible(&state),
                "the '{flag}' consequence should be visible in '{scene_id}'"
            );
        }
    }

    #[test]
    fn final_archive_choices_preserve_the_promised_story_themes() {
        let story = bundled();
        let council = story.scene("the-valley-remembers").unwrap();
        let targets: Vec<_> = council
            .choices
            .iter()
            .map(|choice| choice.target.as_str())
            .collect();
        assert_eq!(
            targets,
            [
                "the-open-chronicle-ending",
                "the-quiet-archive-ending",
                "the-many-lamps-ending"
            ]
        );

        let public_ending = story.scene("the-open-chronicle-ending").unwrap();
        let private_ending = story.scene("the-quiet-archive-ending").unwrap();
        let shared_ending = story.scene("the-many-lamps-ending").unwrap();
        assert!(
            public_ending
                .beats
                .iter()
                .any(|beat| beat.markdown().contains("challenge"))
        );
        assert!(
            private_ending
                .beats
                .iter()
                .any(|beat| beat.markdown().contains("entrusted"))
        );
        assert!(
            shared_ending
                .beats
                .iter()
                .any(|beat| beat.markdown().contains("many lights"))
        );
    }

    #[test]
    fn invitation_investigation_remembers_its_first_approach() {
        let story = bundled();
        let opening = story.scene("the-unmarked-invitation").unwrap();
        let public_choice = opening
            .choices
            .iter()
            .find(|choice| choice.id == "compare-the-ferry-postings")
            .unwrap();
        assert!(matches!(
            &public_choice.effect,
            Some(super::Effect::SetFlag { flag, value: true })
                if flag == "began_with_public_trail"
        ));

        let privacy_choice = opening
            .choices
            .iter()
            .find(|choice| choice.id == "review-the-privacy-ledger")
            .unwrap();
        assert!(matches!(
            &privacy_choice.effect,
            Some(super::Effect::SetFlag { flag, value: true })
                if flag == "began_with_privacy_boundary"
        ));

        let incident_opening = story.scene("the-bellharbor-case").unwrap();
        let public_passage = incident_opening
            .beats
            .iter()
            .find(|beat| {
                beat.condition()
                    .is_some_and(|condition| condition.flag == "began_with_public_trail")
            })
            .expect("the later investigation should remember the public-evidence route");
        let privacy_passage = incident_opening
            .beats
            .iter()
            .find(|beat| {
                beat.condition()
                    .is_some_and(|condition| condition.flag == "began_with_privacy_boundary")
            })
            .expect("the later investigation should remember the privacy-first route");

        let mut public_state = story.new_state("Ada");
        public_state
            .flags
            .insert("began_with_public_trail".into(), true);
        assert!(public_passage.visible(&public_state));
        assert!(!privacy_passage.visible(&public_state));

        let mut privacy_state = story.new_state("Ada");
        privacy_state
            .flags
            .insert("began_with_privacy_boundary".into(), true);
        assert!(privacy_passage.visible(&privacy_state));
        assert!(!public_passage.visible(&privacy_state));
    }

    #[test]
    fn opening_routes_reconverge_with_distinct_character_history() {
        let story = bundled();
        let mut hall = story.new_state("Ada");
        story.choose(&mut hall, "walk-to-the-hall").unwrap();
        story.choose(&mut hall, "offer-mira-help").unwrap();
        assert_eq!(hall.current_scene, "the-first-light");
        assert!(hall.flags["trusted_mira"]);

        let mut tower = story.new_state("Ada");
        story.choose(&mut tower, "climb-to-watchtower").unwrap();
        story
            .choose(&mut tower, "repair-watchtower-lantern")
            .unwrap();
        assert_eq!(tower.current_scene, "the-first-light");
        assert!(tower.flags["helped_orin"]);

        let first_light = story.scene("the-first-light").unwrap();
        assert!(
            first_light
                .beats
                .iter()
                .any(|beat| { beat.visible(&hall) && beat.markdown().contains("Mira brings") })
        );
        assert!(
            first_light
                .beats
                .iter()
                .any(|beat| { beat.visible(&tower) && beat.markdown().contains("Orin leaves") })
        );
    }

    #[test]
    fn sounding_the_alarm_without_evidence_is_an_explicit_earned_failure_ending() {
        let story = bundled();
        let mut state = story.new_state("Ada");

        for choice in ["walk-to-the-hall", "offer-mira-help", "join-the-watch"] {
            story.choose(&mut state, choice).unwrap_or_else(|error| {
                panic!("opening route choice '{choice}' should be valid: {error}")
            });
        }
        assert_eq!(state.current_scene, "the-watchhouse");
        assert!(!state.completed);

        story
            .choose(&mut state, "raise-alarm-too-soon")
            .expect("the player should be able to deliberately sound the warning bell");
        assert!(state.completed);
        assert_eq!(state.current_scene, "the-false-alarm");
        assert_eq!(
            state.decisions.get("the-watchhouse").map(String::as_str),
            Some("raise-alarm-too-soon")
        );
        story
            .validate_state(&state)
            .expect("the failure ending must be reconstructable from the player's choices");
    }

    #[test]
    fn successful_festival_routes_continue_but_rushing_remains_an_earned_ending() {
        let (story, report) =
            Story::bundled_with_simulation().expect("the story and its simulation should be valid");
        let witness = report
            .scenes
            .iter()
            .find(|scene| scene.scene_id == "preparing-for-the-festival")
            .and_then(|scene| scene.witness.as_ref())
            .expect("festival preparation should have a reachable witness")
            .clone();
        let mut festival = story.new_state("Ada");
        for step in report
            .witness_steps(&witness)
            .expect("the festival witness should reconstruct")
        {
            if story.current_objective(&festival).is_some() {
                story
                    .mark_current_objective_complete(&mut festival)
                    .expect("the route's project checkpoint should be verified");
            }
            assert_eq!(festival.current_scene, step.from_scene);
            story
                .choose(&mut festival, &step.choice_id)
                .expect("each witness choice should remain available");
        }
        assert_eq!(festival.current_scene, "preparing-for-the-festival");

        let mut careful = festival.clone();
        story
            .choose(&mut careful, "open-the-gates")
            .expect("the careful festival opening should be available");
        assert_eq!(careful.current_scene, "the-kingdom-remembers");
        assert!(!careful.completed);
        story
            .choose(&mut careful, "continue-to-the-roads")
            .expect("the act transition should continue the campaign");
        assert_eq!(careful.current_scene, "after-the-festival");
        assert!(!careful.completed);

        let mut staying = festival.clone();
        story
            .choose(&mut staying, "stay-after-the-festival")
            .expect("the stay-and-reconnect route should be available");
        assert_eq!(staying.current_scene, "after-the-festival");
        assert!(!staying.completed);

        let mut rushed = festival;
        story
            .choose(&mut rushed, "rush-the-festival")
            .expect("the rushed opening should remain an available choice");
        assert_eq!(rushed.current_scene, "the-festival-with-blind-spots");
        assert!(rushed.completed);
    }

    #[test]
    fn audit_chronicle_requires_a_view_then_a_bounded_command() {
        let story = bundled();

        let observer = story.scene("the-town-watch").unwrap();
        assert_eq!(
            observer.objective.as_deref(),
            Some("open-the-audit-chronicle")
        );
        assert!(
            observer
                .choices
                .iter()
                .any(|choice| choice.target == "the-chronicle-view")
        );

        let view = story.scene("the-chronicle-view").unwrap();
        assert_eq!(
            view.objective.as_deref(),
            Some("build-audit-chronicle-view")
        );
        assert!(
            view.choices
                .iter()
                .any(|choice| choice.target == "the-chronicle-command")
        );

        let command = story.scene("the-chronicle-command").unwrap();
        assert_eq!(
            command.objective.as_deref(),
            Some("add-audit-chronicle-command")
        );
        assert!(
            command
                .choices
                .iter()
                .any(|choice| choice.target == "the-adventurers-desk")
        );
    }

    #[test]
    fn second_arc_routes_preserve_evidence_and_reconverge() {
        let story = bundled();
        let start = story.scene("after-the-festival").unwrap();
        assert!(
            start
                .choices
                .iter()
                .any(|choice| choice.target == "the-granary-book")
        );
        assert!(
            start
                .choices
                .iter()
                .any(|choice| choice.target == "the-ferry-ledger")
        );

        let records = story.scene("the-road-ledger").unwrap();
        assert!(records.beats.iter().any(|beat| {
            beat.condition()
                .is_some_and(|condition| condition.flag == "preserved_morrowfen_totals")
        }));
        assert!(records.beats.iter().any(|beat| {
            beat.condition()
                .is_some_and(|condition| condition.flag == "preserved_bellharbor_tolls")
        }));

        let song = story.scene("the-lamp-song").unwrap();
        assert!(
            song.choices
                .iter()
                .all(|choice| choice.target == "the-watchtower-assembly")
        );
        assert!(
            story
                .scene("the-watchtower-assembly")
                .unwrap()
                .choices
                .iter()
                .any(|choice| choice.target == "the-automod-observatory")
        );
    }

    #[test]
    fn automod_observatory_is_an_observer_only_three_step_slice() {
        let story = bundled();
        let intake = story.scene("the-automod-observatory").unwrap();
        assert_eq!(
            intake.objective.as_deref(),
            Some("persist-automod-execution")
        );
        assert!(
            intake
                .choices
                .iter()
                .any(|choice| choice.target == "automod-observatory-view")
        );

        let view = story.scene("automod-observatory-view").unwrap();
        assert_eq!(
            view.objective.as_deref(),
            Some("build-automod-observatory-view")
        );
        assert!(
            view.choices
                .iter()
                .any(|choice| choice.target == "automod-observatory-command")
        );

        let command = story.scene("automod-observatory-command").unwrap();
        assert_eq!(
            command.objective.as_deref(),
            Some("add-automod-observatory-command")
        );
        assert!(
            command
                .choices
                .iter()
                .any(|choice| choice.target == "the-observatory-ready")
        );
        let ready = story.scene("the-observatory-ready").unwrap();
        assert!(
            !ready.ending,
            "the Observatory is an act transition, not a campaign ending"
        );
        assert!(
            ready
                .choices
                .iter()
                .any(|choice| choice.target == "the-unmarked-invitation"),
            "the Observatory should continue into Invitation Watch"
        );
    }

    #[test]
    fn dialogue_is_a_typed_beat_with_a_known_character() {
        let story = bundled();
        let hall = story.scene("the-guild-hall").unwrap();
        assert!(hall.beats.iter().any(|beat| {
            matches!(
                beat,
                StoryBeat::Dialogue { speaker, mood: Some(mood), .. }
                    if speaker == "mira" && mood == "earnest"
            )
        }));
    }

    #[test]
    fn progressive_hints_reveal_one_at_a_time_and_remain_in_the_state() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        story.choose(&mut state, "walk-to-the-hall").unwrap();
        story.choose(&mut state, "offer-mira-help").unwrap();
        story.choose(&mut state, "join-the-watch").unwrap();
        story.choose(&mut state, "keep-a-chronicle").unwrap();
        story.choose(&mut state, "begin-guild-ledger").unwrap();

        let first = story.reveal_next_hint(&mut state).unwrap().unwrap();
        assert_eq!(first.level, 1);
        assert_eq!(state.revealed_hints["create-guild-ledger"], 1);

        let second = story.reveal_next_hint(&mut state).unwrap().unwrap();
        assert_eq!(second.level, 2);
        assert_eq!(state.revealed_hints["create-guild-ledger"], 2);
        assert!(story.reveal_next_hint(&mut state).unwrap().is_none());

        let serialized = serde_json::to_value(&state).unwrap();
        let restored: super::StoryState = serde_json::from_value(serialized).unwrap();
        story.validate_state(&restored).unwrap();
        assert_eq!(restored.revealed_hints["create-guild-ledger"], 2);
    }

    #[test]
    fn save_rejects_hint_progress_for_unvisited_or_unknown_objectives() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        state.revealed_hints.insert("create-guild-ledger".into(), 1);
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("without visiting its scene"));

        state.revealed_hints.clear();
        state.revealed_hints.insert("missing-objective".into(), 1);
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("unknown hinted objective"));

        state.revealed_hints.clear();
        story.choose(&mut state, "walk-to-the-hall").unwrap();
        story.choose(&mut state, "offer-mira-help").unwrap();
        story.choose(&mut state, "join-the-watch").unwrap();
        story.choose(&mut state, "keep-a-chronicle").unwrap();
        story.choose(&mut state, "begin-guild-ledger").unwrap();

        state.revealed_hints.insert("create-guild-ledger".into(), 0);
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("invalid hint progress"));

        state.revealed_hints.insert("create-guild-ledger".into(), 3);
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("invalid hint progress"));
    }

    #[test]
    fn project_objective_must_be_completed_before_scene_choices_unlock() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        story.choose(&mut state, "walk-to-the-hall").unwrap();
        story.choose(&mut state, "offer-mira-help").unwrap();
        story.choose(&mut state, "join-the-watch").unwrap();
        story.choose(&mut state, "keep-a-chronicle").unwrap();
        story.choose(&mut state, "begin-guild-ledger").unwrap();

        let objective = story.current_objective(&state).unwrap();
        assert_eq!(objective.id, "create-guild-ledger");
        assert!(story.choose(&mut state, "protect-member-balances").is_err());

        state.completed_objectives.insert(objective.id.clone());
        story.choose(&mut state, "protect-member-balances").unwrap();
        assert_eq!(state.current_scene, "the-first-requests");
    }

    #[test]
    fn completed_runs_cannot_accept_additional_choices() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        story.choose(&mut state, "walk-to-the-hall").unwrap();
        story.choose(&mut state, "offer-mira-help").unwrap();
        story.choose(&mut state, "visit-the-market").unwrap();
        story.choose(&mut state, "leave-rumors-unwritten").unwrap();

        assert!(state.completed);
        assert_eq!(state.current_scene, "the-quiet-ending");
        assert!(
            story
                .choose(&mut state, "begin-guild-ledger")
                .unwrap_err()
                .contains("already reached an ending")
        );
    }

    #[test]
    fn persisted_state_rejects_unknown_history_references() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        state.visited_scenes.insert("missing-scene".into());
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("unknown visited scene"));
        assert!(!story.is_compatible_with(&state));
    }

    #[test]
    fn persisted_state_rejects_flags_and_scenes_not_produced_by_its_route() {
        let story = bundled();
        let mut forged_flag = story.new_state("Ada");
        forged_flag.flags.insert("trusted_mira".into(), true);
        let error = story.validate_state(&forged_flag).unwrap_err();
        assert!(error.contains("story flags do not match"));

        let mut disconnected_scene = story.new_state("Ada");
        disconnected_scene
            .visited_scenes
            .insert("the-watchtower-ready".into());
        let error = story.validate_state(&disconnected_scene).unwrap_err();
        assert!(error.contains("visited-scene history does not match"));
    }

    #[test]
    fn persisted_state_rejects_choices_that_were_locked_by_the_recorded_flags() {
        let story = bundled();
        let mut state = story.new_state("Ada");
        story.choose(&mut state, "walk-to-the-hall").unwrap();
        story.choose(&mut state, "offer-mira-help").unwrap();
        story.choose(&mut state, "join-the-watch").unwrap();
        story.choose(&mut state, "keep-a-chronicle").unwrap();
        story.choose(&mut state, "begin-guild-ledger").unwrap();

        state
            .completed_objectives
            .insert("create-guild-ledger".into());
        state
            .decisions
            .insert("the-guild-ledger".into(), "share-balance-openly".into());
        state.visited_scenes.insert("the-first-requests".into());

        // The recorded route is still valid up to the objective scene, but the
        // forged extra decision cannot be part of the current path.
        let error = story.validate_state(&state).unwrap_err();
        assert!(error.contains("decisions that do not belong"));
    }

    #[test]
    fn legacy_campaign_save_fields_remain_readable_as_story_state() {
        let story = bundled();
        let state = story.new_state("Ada");
        let mut value = serde_json::to_value(state).unwrap();
        value["campaign_id"] = serde_json::json!("lantern-guild");
        value["campaign_version"] = value["story_version"].clone();
        value.as_object_mut().unwrap().remove("story_version");
        let restored: super::StoryState =
            serde_json::from_value(value).expect("prototype saves should deserialize");
        assert_eq!(restored.story_version, story.version);
    }

    #[test]
    fn semantic_choice_diagnostics_report_the_authored_target_line() {
        let source = r#"# Chapter 01 — Broken Route
:::scene id=start title="Start"
The path splits.
:::choice id=take-bridge target=missing-destination
Cross the bridge.
:::
:::
:::scene id=ending title="Ending" ending=true
The path ends.
:::
"#;
        let story =
            super::content::parse_chapter_sources(&[("broken-route.md", source)], Vec::new())
                .expect("the Markdown syntax should parse before semantic validation");
        let error = story
            .validate_structure()
            .expect_err("a missing choice target must fail semantic validation");
        assert!(error.starts_with("broken-route.md:4:"));
        assert!(
            error.contains("choice 'take-bridge' points to missing scene 'missing-destination'")
        );
    }

    #[test]
    fn semantic_dialogue_diagnostics_report_the_authored_speaker_line() {
        let source = r#"# Chapter 01 — Unknown Speaker
:::scene id=start title="Start"
:::dialogue speaker=ghost
An unfamiliar voice answers.
:::
:::choice id=continue target=ending
Continue.
:::
:::
:::scene id=ending title="Ending" ending=true
The end.
:::
"#;
        let story =
            super::content::parse_chapter_sources(&[("unknown-speaker.md", source)], Vec::new())
                .expect("the Markdown syntax should parse before semantic validation");
        let error = story
            .validate_structure()
            .expect_err("an unknown dialogue speaker must fail semantic validation");
        assert!(error.starts_with("unknown-speaker.md:3:"));
        assert!(error.contains("references unknown dialogue character 'ghost'"));
    }
}
