use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SAVE_SCHEMA_VERSION: u32 = 1;
const CAMPAIGN_FORMAT_VERSION: u32 = 2;
const MAX_REACHABLE_CAMPAIGN_STATES: usize = 100_000;
const BUNDLED_CAMPAIGN: &str = include_str!("campaigns/lantern-guild.json");
static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub flag: String,
    pub value: bool,
}

impl Condition {
    pub fn matches(&self, state: &StoryState) -> bool {
        state.flags.get(&self.flag).copied().unwrap_or(false) == self.value
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    SetFlag { flag: String, value: bool },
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

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Paragraph {
    pub text: String,
    pub when: Option<Condition>,
}

impl Paragraph {
    pub fn visible(&self, state: &StoryState) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.matches(state))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub target: String,
    pub when: Option<Condition>,
    pub effect: Option<Effect>,
}

impl Choice {
    pub fn available(&self, state: &StoryState) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.matches(state))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    pub id: String,
    pub title: String,
    pub instructions: String,
    pub check: ObjectiveCheck,
}

/// An engine-neutral validation request. The engine validates its shape and
/// stable kind identifier, while project integrations interpret the opaque
/// configuration and decide whether the objective has actually been met.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObjectiveCheck {
    pub kind: String,
    #[serde(default)]
    pub config: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub id: String,
    pub title: String,
    pub paragraphs: Vec<Paragraph>,
    pub choices: Vec<Choice>,
    pub ending: bool,
    pub objective: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Campaign {
    pub format_version: u32,
    pub id: String,
    pub version: u32,
    pub start_scene: String,
    #[serde(default)]
    pub objectives: Vec<Objective>,
    pub scenes: Vec<Scene>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoryState {
    pub schema_version: u32,
    pub campaign_id: String,
    pub campaign_version: u32,
    pub run_id: String,
    pub player_name: String,
    pub current_scene: String,
    pub visited_scenes: BTreeSet<String>,
    pub decisions: BTreeMap<String, String>,
    pub flags: BTreeMap<String, bool>,
    #[serde(default)]
    pub completed_objectives: BTreeSet<String>,
    pub completed: bool,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl Campaign {
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut document: serde_json::Value = serde_json::from_str(source)
            .map_err(|error| format!("campaign JSON is invalid: {error}"))?;
        let format_version = document
            .get("format_version")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "campaign format_version must be an integer".to_owned())?;

        match format_version {
            1 => migrate_campaign_v1(&mut document)?,
            current if current == u64::from(CAMPAIGN_FORMAT_VERSION) => {}
            other => {
                return Err(format!(
                    "unsupported campaign format version {other}; this runtime supports {CAMPAIGN_FORMAT_VERSION}"
                ));
            }
        }

        let campaign: Self = serde_json::from_value(document)
            .map_err(|error| format!("campaign JSON is invalid: {error}"))?;
        campaign.validate()?;
        Ok(campaign)
    }

    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut scene_ids = HashSet::new();
        let mut choice_ids = HashSet::new();
        let mut produced_flags = HashSet::new();

        if self.format_version != CAMPAIGN_FORMAT_VERSION {
            return Err(format!(
                "unsupported campaign format version {}; this runtime supports {}",
                self.format_version, CAMPAIGN_FORMAT_VERSION
            ));
        }
        if !valid_slug(&self.id) || self.version == 0 {
            return Err(
                "campaign identity must be a stable slug and version must be positive".into(),
            );
        }
        if self.scenes.is_empty() {
            return Err("campaign must contain at least one scene".into());
        }

        for scene in &self.scenes {
            if !valid_slug(&scene.id) || !scene_ids.insert(scene.id.as_str()) {
                return Err(format!(
                    "empty, invalid, or duplicate scene ID '{}'",
                    scene.id
                ));
            }
            if scene.title.trim().is_empty() || scene.paragraphs.is_empty() {
                return Err(format!("scene '{}' needs a title and narrative", scene.id));
            }
            if scene.ending != scene.choices.is_empty() {
                return Err(format!(
                    "scene '{}' must either offer choices or be an ending",
                    scene.id
                ));
            }
            for paragraph in &scene.paragraphs {
                if paragraph.text.trim().is_empty() {
                    return Err(format!("scene '{}' contains an empty paragraph", scene.id));
                }
                if let Some(condition) = &paragraph.when
                    && !valid_flag(&condition.flag)
                {
                    return Err(format!(
                        "scene '{}' uses an invalid paragraph flag '{}'",
                        scene.id, condition.flag
                    ));
                }
            }
            for choice in &scene.choices {
                if !valid_slug(&choice.id) || !choice_ids.insert(choice.id.as_str()) {
                    return Err(format!(
                        "empty, invalid, or duplicate choice ID '{}'",
                        choice.id
                    ));
                }
                if choice.label.trim().is_empty() {
                    return Err(format!("choice '{}' needs a label", choice.id));
                }
                if let Some(condition) = &choice.when
                    && !valid_flag(&condition.flag)
                {
                    return Err(format!(
                        "choice '{}' uses an invalid condition flag '{}'",
                        choice.id, condition.flag
                    ));
                }
                if let Some(Effect::SetFlag { flag, .. }) = &choice.effect {
                    if !valid_flag(flag) {
                        return Err(format!(
                            "choice '{}' sets an invalid flag '{}'",
                            choice.id, flag
                        ));
                    }
                    produced_flags.insert(flag.as_str());
                }
            }
        }

        let mut objective_ids = HashSet::new();
        for objective in &self.objectives {
            if !valid_slug(&objective.id) || !objective_ids.insert(objective.id.as_str()) {
                return Err(format!(
                    "empty, invalid, or duplicate objective ID '{}'",
                    objective.id
                ));
            }
            if objective.title.trim().is_empty() || objective.instructions.trim().is_empty() {
                return Err(format!(
                    "objective '{}' needs a title and instructions",
                    objective.id
                ));
            }
            if !valid_identifier(&objective.check.kind) {
                return Err(format!(
                    "objective '{}' has an invalid check kind '{}'",
                    objective.id, objective.check.kind
                ));
            }
            if !objective.check.config.is_object() {
                return Err(format!(
                    "objective '{}' check config must be an object",
                    objective.id
                ));
            }
        }

        let mut used_objectives = HashSet::new();
        for scene in &self.scenes {
            if let Some(objective_id) = scene.objective.as_deref() {
                if !objective_ids.contains(objective_id) {
                    return Err(format!(
                        "scene '{}' references missing objective '{}'",
                        scene.id, objective_id
                    ));
                }
                if scene.ending {
                    return Err(format!(
                        "ending scene '{}' cannot require an objective",
                        scene.id
                    ));
                }
                if !used_objectives.insert(objective_id) {
                    return Err(format!(
                        "objective '{}' is assigned to more than one scene",
                        objective_id
                    ));
                }
            }
        }
        if used_objectives.len() != objective_ids.len() {
            let unused: Vec<_> = objective_ids
                .difference(&used_objectives)
                .copied()
                .collect();
            return Err(format!("unassigned objective(s): {}", unused.join(", ")));
        }

        if !scene_ids.contains(self.start_scene.as_str()) {
            return Err(format!("start scene '{}' does not exist", self.start_scene));
        }

        for scene in &self.scenes {
            for paragraph in &scene.paragraphs {
                if let Some(condition) = &paragraph.when
                    && !produced_flags.contains(condition.flag.as_str())
                {
                    return Err(format!(
                        "scene '{}' references a flag that no choice sets: '{}'",
                        scene.id, condition.flag
                    ));
                }
            }
            for choice in &scene.choices {
                if !scene_ids.contains(choice.target.as_str()) {
                    return Err(format!(
                        "choice '{}' points to missing scene '{}'",
                        choice.id, choice.target
                    ));
                }
                if let Some(condition) = &choice.when
                    && !produced_flags.contains(condition.flag.as_str())
                {
                    return Err(format!(
                        "choice '{}' references a flag that no choice sets: '{}'",
                        choice.id, condition.flag
                    ));
                }
            }
        }

        if !self.scenes.iter().any(|scene| scene.ending) {
            return Err("campaign must contain at least one ending".into());
        }

        // Explore the actual state graph, not just the scene adjacency graph.
        // Each node includes the currently true flags, so a conditionally
        // reachable scene can still be diagnosed when its choices are locked.
        // Project objectives are external gates: for structural validation we
        // model their eventual successful verification and keep their checks
        // out of the engine.
        let mut reachable_scenes = HashSet::new();
        let mut reachable_states = HashSet::new();
        let mut pending = VecDeque::from([(self.start_scene.clone(), Vec::<String>::new())]);
        let mut reachable_ending = false;

        while let Some((scene_id, active_flag_ids)) = pending.pop_front() {
            if !reachable_states.insert((scene_id.clone(), active_flag_ids.clone())) {
                continue;
            }
            if reachable_states.len() > MAX_REACHABLE_CAMPAIGN_STATES {
                return Err(format!(
                    "campaign state-space exceeds the validation limit of {MAX_REACHABLE_CAMPAIGN_STATES} reachable states"
                ));
            }

            let scene = self
                .scene(&scene_id)
                .expect("validated campaign edges always target existing scenes");
            reachable_scenes.insert(scene.id.as_str());
            if scene.ending {
                reachable_ending = true;
                continue;
            }

            let active_flags: BTreeSet<String> = active_flag_ids.into_iter().collect();
            let mut available_choices = 0;
            for choice in scene.choices.iter().filter(|choice| {
                choice.when.as_ref().is_none_or(|condition| {
                    active_flags.contains(&condition.flag) == condition.value
                })
            }) {
                available_choices += 1;
                let mut next_flags = active_flags.clone();
                if let Some(Effect::SetFlag { flag, value }) = &choice.effect {
                    if *value {
                        next_flags.insert(flag.clone());
                    } else {
                        next_flags.remove(flag);
                    }
                }
                pending.push_back((choice.target.clone(), next_flags.into_iter().collect()));
            }

            if available_choices == 0 {
                return Err(format!(
                    "scene '{}' has a reachable state with no available choices; its flag conditions can trap the player",
                    scene.id
                ));
            }
        }

        if reachable_scenes.len() != scene_ids.len() {
            let unreachable: Vec<_> = scene_ids.difference(&reachable_scenes).copied().collect();
            return Err(format!("unreachable scene(s): {}", unreachable.join(", ")));
        }
        if !reachable_ending {
            return Err("no ending is reachable under the campaign's flag conditions".into());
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
            campaign_id: self.id.clone(),
            campaign_version: self.version,
            run_id,
            player_name: player_name.to_owned(),
            current_scene: self.start_scene.clone(),
            visited_scenes: BTreeSet::from([self.start_scene.clone()]),
            decisions: BTreeMap::new(),
            flags: BTreeMap::new(),
            completed_objectives: BTreeSet::new(),
            completed: starts_at_ending,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            completed_at_unix_ms: starts_at_ending.then_some(now),
        }
    }

    /// Validate a persisted state before it is resumed, changed, or saved.
    ///
    /// Saves are untrusted input. Validate their references and invariants
    /// against the active campaign instead of trusting their serialized fields.
    pub fn validate_state(&self, state: &StoryState) -> Result<(), String> {
        if state.schema_version != SAVE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported story save schema {}; this runtime supports {}",
                state.schema_version, SAVE_SCHEMA_VERSION
            ));
        }
        if state.campaign_id != self.id || state.campaign_version != self.version {
            return Err("the save belongs to a different campaign or campaign version".into());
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

    pub(crate) fn mark_current_objective_complete(
        &self,
        state: &mut StoryState,
    ) -> Result<(), String> {
        if !self.is_compatible_with(state) {
            return Err("this save is not compatible with the active campaign".into());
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
            return Err("this save belongs to a different campaign version".into());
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

/// Upgrade the version-1 objective-check envelope without interpreting its
/// provider-specific fields. Version 1 stored the check payload beside `kind`;
/// version 2 groups that same opaque payload under `config`.
fn migrate_campaign_v1(document: &mut serde_json::Value) -> Result<(), String> {
    if let Some(objectives) = document
        .get_mut("objectives")
        .and_then(serde_json::Value::as_array_mut)
    {
        for objective in objectives {
            let Some(check_value) = objective.get_mut("check") else {
                continue;
            };
            let Some(check) = check_value.as_object_mut() else {
                continue;
            };
            if check.contains_key("config") {
                continue;
            }

            let mut legacy_fields = std::mem::take(check);
            let kind = legacy_fields
                .remove("kind")
                .ok_or_else(|| "version-1 objective check is missing its kind".to_owned())?;
            let config = serde_json::Value::Object(legacy_fields);
            let mut migrated = serde_json::Map::new();
            migrated.insert("kind".into(), kind);
            migrated.insert("config".into(), config);
            *check_value = serde_json::Value::Object(migrated);
        }
    }

    let root = document
        .as_object_mut()
        .ok_or_else(|| "campaign document must be a JSON object".to_owned())?;
    root.insert(
        "format_version".into(),
        serde_json::Value::from(CAMPAIGN_FORMAT_VERSION),
    );
    Ok(())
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
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-')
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

pub fn bundled_campaign_source() -> &'static str {
    BUNDLED_CAMPAIGN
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
    use super::{Campaign, bundled_campaign_source};

    fn bundled() -> Campaign {
        Campaign::parse(bundled_campaign_source()).expect("bundled campaign should be valid")
    }

    #[test]
    fn bundled_campaign_has_a_valid_reachable_graph() {
        bundled()
            .validate()
            .expect("campaign graph should be valid");
    }

    #[test]
    fn different_opening_choices_reconverge_with_distinct_history() {
        let campaign = bundled();
        let mut hall = campaign.new_state("Ada");
        campaign
            .choose(&mut hall, "follow-the-lantern")
            .expect("hall route should be available");
        assert_eq!(hall.current_scene, "the-guild-hall");
        campaign
            .choose(&mut hall, "offer-mira-help")
            .expect("Mira's choice should be available");
        assert_eq!(hall.current_scene, "the-first-light");
        assert!(hall.flags["trusted_mira"]);

        let mut tower = campaign.new_state("Ada");
        campaign
            .choose(&mut tower, "climb-the-watchtower")
            .expect("tower route should be available");
        assert_eq!(tower.current_scene, "the-watchtower");
        campaign
            .choose(&mut tower, "help-orin-repair-the-lantern")
            .expect("Orin's choice should be available");
        assert_eq!(tower.current_scene, "the-first-light");
        assert!(tower.flags["helped_orin"]);

        let first_light = campaign
            .scene("the-first-light")
            .expect("shared scene should exist");
        assert!(first_light.paragraphs.iter().any(|paragraph| {
            paragraph.visible(&hall) && paragraph.text.contains("Mira brings")
        }));
        assert!(first_light.paragraphs.iter().any(|paragraph| {
            paragraph.visible(&tower) && paragraph.text.contains("Orin leaves")
        }));
    }

    #[test]
    fn project_objective_must_be_completed_before_scene_choices_unlock() {
        let campaign = bundled();
        let mut state = campaign.new_state("Ada");
        campaign.choose(&mut state, "follow-the-lantern").unwrap();
        campaign.choose(&mut state, "offer-mira-help").unwrap();
        campaign.choose(&mut state, "join-the-watch").unwrap();

        let objective = campaign
            .current_objective(&state)
            .expect("watchhouse should assign a project objective");
        assert_eq!(objective.id, "open-audit-listening-post");
        assert!(
            campaign.choose(&mut state, "keep-the-chronicle").is_err(),
            "the story must not advance before the project check is recorded"
        );

        state.completed_objectives.insert(objective.id.clone());
        campaign
            .choose(&mut state, "keep-the-chronicle")
            .expect("the verified objective should unlock story choices");
        assert_eq!(state.current_scene, "the-first-record");
    }

    #[test]
    fn completed_runs_cannot_accept_additional_choices() {
        let campaign = bundled();
        let mut state = campaign.new_state("Ada");
        campaign.choose(&mut state, "follow-the-lantern").unwrap();
        campaign.choose(&mut state, "offer-mira-help").unwrap();
        campaign.choose(&mut state, "join-the-watch").unwrap();
        state
            .completed_objectives
            .insert("open-audit-listening-post".into());
        campaign.choose(&mut state, "keep-the-chronicle").unwrap();
        assert!(state.completed);
        assert_eq!(state.current_scene, "the-first-record");
        assert!(campaign.choose(&mut state, "follow-the-lantern").is_err());
    }

    #[test]
    fn campaign_parser_rejects_unknown_fields_and_dangling_scene_targets() {
        let unknown = r#"{"format_version":2,"id":"test","version":1,"start_scene":"start","scenes":[],"surprise":true}"#;
        assert!(Campaign::parse(unknown).is_err());

        let dangling = r#"{"format_version":2,"id":"test","version":1,"start_scene":"start","scenes":[{"id":"start","title":"Start","ending":false,"paragraphs":[{"text":"Hello"}],"choices":[{"id":"go","label":"Go","target":"missing"}]}]}"#;
        assert!(
            Campaign::parse(dangling)
                .unwrap_err()
                .contains("points to missing scene")
        );
    }

    #[test]
    fn campaign_parser_rejects_unknown_condition_flags() {
        let source = r#"{"format_version":2,"id":"test","version":1,"start_scene":"start","scenes":[{"id":"start","title":"Start","ending":true,"paragraphs":[{"text":"Hello","when":{"flag":"not_set","value":true}}],"choices":[]}]}"#;
        assert!(
            Campaign::parse(source)
                .unwrap_err()
                .contains("references a flag that no choice sets")
        );
    }
    #[test]
    fn conditional_reachability_rejects_a_flag_locked_dead_end() {
        let source = r#"{
            "format_version": 2,
            "id": "conditional-path",
            "version": 1,
            "start_scene": "start",
            "scenes": [
                {
                    "id": "start",
                    "title": "Start",
                    "ending": false,
                    "paragraphs": [{"text": "Choose a path."}],
                    "choices": [
                        {"id": "take-locked-path", "label": "Take the locked path", "target": "locked"},
                        {
                            "id": "set-the-flag",
                            "label": "Set the flag",
                            "target": "safe",
                            "effect": {"kind": "set_flag", "flag": "ready", "value": true}
                        }
                    ]
                },
                {
                    "id": "locked",
                    "title": "Locked",
                    "ending": false,
                    "paragraphs": [{"text": "The door is closed."}],
                    "choices": [
                        {
                            "id": "open-door",
                            "label": "Open the door",
                            "target": "ending",
                            "when": {"flag": "ready", "value": true}
                        }
                    ]
                },
                {
                    "id": "safe",
                    "title": "Safe",
                    "ending": false,
                    "paragraphs": [{"text": "The safe road."}],
                    "choices": [{"id": "finish", "label": "Finish", "target": "ending"}]
                },
                {
                    "id": "ending",
                    "title": "Ending",
                    "ending": true,
                    "paragraphs": [{"text": "The end."}],
                    "choices": []
                }
            ]
        }"#;

        let error = Campaign::parse(source)
            .expect_err("the locked branch must be rejected")
            .to_string();
        assert!(
            error.contains("reachable state with no available choices"),
            "unexpected validation error: {error}"
        );
    }

    #[test]
    fn objective_check_kinds_accept_snake_case_and_reject_invalid_identifiers() {
        let mut source: serde_json::Value =
            serde_json::from_str(bundled_campaign_source()).expect("bundled JSON should parse");
        source["objectives"][0]["check"]["kind"] = serde_json::json!("external_project_check");
        Campaign::parse(&source.to_string())
            .expect("integration check kinds may use snake_case identifiers");

        source["objectives"][0]["check"]["kind"] = serde_json::json!("Invalid Kind");
        let error = Campaign::parse(&source.to_string())
            .expect_err("check kinds must still be stable identifiers");
        assert!(error.contains("invalid check kind"));
    }

    #[test]
    fn objective_check_kind_and_config_are_opaque_to_the_engine() {
        let mut source: serde_json::Value =
            serde_json::from_str(bundled_campaign_source()).expect("bundled JSON should parse");
        source["objectives"][0]["check"] = serde_json::json!({
            "kind": "external_project_check",
            "config": {"task": "verify-the-adapter"}
        });

        Campaign::parse(&source.to_string())
            .expect("the engine should accept a valid, unknown project check kind");
    }

    #[test]
    fn persisted_state_rejects_unknown_history_references() {
        let campaign = bundled();
        let mut state = campaign.new_state("Ada");
        state.visited_scenes.insert("missing-scene".into());

        let error = campaign
            .validate_state(&state)
            .expect_err("unknown saved scene references must be rejected");
        assert!(error.contains("unknown visited scene"));
        assert!(!campaign.is_compatible_with(&state));
    }

    #[test]
    fn version_one_objective_checks_migrate_without_engine_specific_knowledge() {
        let mut source: serde_json::Value =
            serde_json::from_str(bundled_campaign_source()).expect("bundled campaign should parse");
        source["format_version"] = serde_json::json!(1);
        source["objectives"][0]["check"] = serde_json::json!({
            "kind": "gateway_event",
            "event": "guild_audit_log_entry_create"
        });

        let campaign = Campaign::parse(&source.to_string())
            .expect("version-one objective descriptors should migrate");
        assert_eq!(campaign.format_version, 2);
        assert_eq!(campaign.objectives[0].check.kind, "gateway_event");
        assert_eq!(
            campaign.objectives[0].check.config["event"],
            "guild_audit_log_entry_create"
        );
    }
}
