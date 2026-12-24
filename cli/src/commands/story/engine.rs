use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SAVE_SCHEMA_VERSION: u32 = 1;
static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct Condition {
    pub flag: &'static str,
    pub value: bool,
}

impl Condition {
    pub fn matches(self, state: &StoryState) -> bool {
        state.flags.get(self.flag).copied().unwrap_or(false) == self.value
    }
}

#[derive(Clone, Copy)]
pub enum Effect {
    SetFlag { flag: &'static str, value: bool },
}

impl Effect {
    fn apply(self, state: &mut StoryState) {
        match self {
            Self::SetFlag { flag, value } => {
                state.flags.insert(flag.to_owned(), value);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Paragraph {
    pub text: &'static str,
    pub when: Option<Condition>,
}

impl Paragraph {
    pub fn visible(self, state: &StoryState) -> bool {
        self.when.is_none_or(|condition| condition.matches(state))
    }
}

#[derive(Clone, Copy)]
pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
    pub target: &'static str,
    pub when: Option<Condition>,
    pub effect: Option<Effect>,
}

impl Choice {
    pub fn available(self, state: &StoryState) -> bool {
        self.when.is_none_or(|condition| condition.matches(state))
    }
}

#[derive(Clone, Copy)]
pub struct Scene {
    pub id: &'static str,
    pub title: &'static str,
    pub paragraphs: &'static [Paragraph],
    pub choices: &'static [Choice],
    pub ending: bool,
}

pub struct Campaign {
    pub id: &'static str,
    pub version: u32,
    pub start_scene: &'static str,
    pub scenes: &'static [Scene],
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
    pub completed: bool,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl Campaign {
    pub fn scene(&self, id: &str) -> Option<&'static Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut scene_ids = HashSet::new();
        let mut choice_ids = HashSet::new();
        let mut produced_flags = HashSet::new();

        if self.id.trim().is_empty() || self.version == 0 {
            return Err("campaign identity and version must be set".into());
        }

        for scene in self.scenes {
            if scene.id.trim().is_empty() || !scene_ids.insert(scene.id) {
                return Err(format!("empty or duplicate scene ID '{}'", scene.id));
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
            for choice in scene.choices {
                if choice.id.trim().is_empty() || !choice_ids.insert(choice.id) {
                    return Err(format!("empty or duplicate choice ID '{}'", choice.id));
                }
                if let Some(Effect::SetFlag { flag, .. }) = choice.effect {
                    produced_flags.insert(flag);
                }
            }
        }

        if !scene_ids.contains(self.start_scene) {
            return Err(format!(
                "start scene '{}' does not exist",
                self.start_scene
            ));
        }

        for scene in self.scenes {
            for paragraph in scene.paragraphs {
                if let Some(condition) = paragraph.when
                    && !produced_flags.contains(condition.flag)
                {
                    return Err(format!(
                        "scene '{}' references a flag that no choice sets: '{}'",
                        scene.id, condition.flag
                    ));
                }
            }
            for choice in scene.choices {
                if !scene_ids.contains(choice.target) {
                    return Err(format!(
                        "choice '{}' points to missing scene '{}'",
                        choice.id, choice.target
                    ));
                }
                if let Some(condition) = choice.when
                    && !produced_flags.contains(condition.flag)
                {
                    return Err(format!(
                        "choice '{}' references a flag that no choice sets: '{}'",
                        choice.id, condition.flag
                    ));
                }
            }
        }

        let mut reachable = HashSet::new();
        let mut pending = VecDeque::from([self.start_scene]);
        while let Some(id) = pending.pop_front() {
            if !reachable.insert(id) {
                continue;
            }
            if let Some(scene) = self.scene(id) {
                pending.extend(scene.choices.iter().map(|choice| choice.target));
            }
        }
        if reachable.len() != scene_ids.len() {
            let unreachable: Vec<_> = scene_ids.difference(&reachable).copied().collect();
            return Err(format!(
                "unreachable scene(s): {}",
                unreachable.join(", ")
            ));
        }

        Ok(())
    }

    pub fn new_state(&self, player_name: &str) -> StoryState {
        let now = unix_time_ms();
        let sequence = RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("run-{now}-{}-{sequence}", std::process::id());

        StoryState {
            schema_version: SAVE_SCHEMA_VERSION,
            campaign_id: self.id.to_owned(),
            campaign_version: self.version,
            run_id,
            player_name: player_name.to_owned(),
            current_scene: self.start_scene.to_owned(),
            visited_scenes: BTreeSet::from([self.start_scene.to_owned()]),
            decisions: BTreeMap::new(),
            flags: BTreeMap::new(),
            completed: false,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            completed_at_unix_ms: None,
        }
    }

    pub fn choose(&self, state: &mut StoryState, choice_id: &str) -> Result<(), String> {
        if state.campaign_id != self.id || state.campaign_version != self.version {
            return Err("this save belongs to a different campaign version".into());
        }
        if state.completed {
            return Err("this story run has already reached an ending".into());
        }

        let scene = self
            .scene(&state.current_scene)
            .ok_or_else(|| format!("saved scene '{}' no longer exists", state.current_scene))?;
        let choice = scene
            .choices
            .iter()
            .find(|choice| choice.id == choice_id)
            .copied()
            .ok_or_else(|| format!("choice '{choice_id}' is not part of this scene"))?;
        if !choice.available(state) {
            return Err(format!("choice '{choice_id}' is not currently available"));
        }

        state.decisions.insert(scene.id.to_owned(), choice.id.to_owned());
        if let Some(effect) = choice.effect {
            effect.apply(state);
        }
        state.current_scene = choice.target.to_owned();
        state.visited_scenes.insert(choice.target.to_owned());
        state.updated_at_unix_ms = unix_time_ms();

        let ending = self
            .scene(choice.target)
            .is_some_and(|target| target.ending);
        state.completed = ending;
        state.completed_at_unix_ms = ending.then_some(state.updated_at_unix_ms);
        Ok(())
    }
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

const MET_MIRA: Condition = Condition {
    flag: "met_mira",
    value: true,
};
const MET_ORIN: Condition = Condition {
    flag: "met_orin",
    value: true,
};
const ASKED_HISTORY: Condition = Condition {
    flag: "asked_about_history",
    value: true,
};
const TRUSTED_MIRA: Condition = Condition {
    flag: "trusted_mira",
    value: true,
};
const HELPED_ORIN: Condition = Condition {
    flag: "helped_orin",
    value: true,
};
const KEPT_CHRONICLE: Condition = Condition {
    flag: "kept_chronicle",
    value: true,
};
const TRACKED_INVITES: Condition = Condition {
    flag: "tracked_invites",
    value: true,
};

const CAMPAIGN: Campaign = Campaign {
    id: "lantern-guild",
    version: 1,
    start_scene: "the-old-road",
    scenes: &[
        Scene {
            id: "the-old-road",
            title: "The Road Beneath the Lantern",
            paragraphs: &[
                Paragraph {
                    text: "By late afternoon, the old king's road descends into a quiet valley. Weathered milestones still bear the crown that ruled here generations ago. At the end of the road sits a village of a few dozen houses, gathered around a hall with a single lantern burning in daylight.",
                    when: None,
                },
                Paragraph {
                    text: "A gatekeeper steps out from beneath the arch. \"We were told someone might come. What should we call you, {player}?\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "follow-the-lantern",
                    label: "Follow the lantern toward the guild hall.",
                    target: "the-guild-hall",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "met_mira",
                        value: true,
                    }),
                },
                Choice {
                    id: "climb-the-watchtower",
                    label: "Take the steep path to the old watchtower.",
                    target: "the-watchtower",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "met_orin",
                        value: true,
                    }),
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-guild-hall",
            title: "The Lantern Guild",
            paragraphs: &[
                Paragraph {
                    text: "The hall smells of rain-soaked timber and lamp oil. Mira, the guild's young keeper, is trying to organize three open ledgers while a dozen scraps of paper slide across the table.",
                    when: None,
                },
                Paragraph {
                    text: "\"A kingdom once kept its history here,\" she says, brushing dust from an empty shelf. \"Now we can barely remember who came through the gate yesterday.\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "offer-mira-help",
                    label: "Offer to help Mira bring order to the ledgers.",
                    target: "the-first-light",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "trusted_mira",
                        value: true,
                    }),
                },
                Choice {
                    id: "ask-mira-about-the-kingdom",
                    label: "Ask Mira what happened to the old kingdom.",
                    target: "the-first-light",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "asked_about_history",
                        value: true,
                    }),
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-watchtower",
            title: "The Watch Above the Village",
            paragraphs: &[
                Paragraph {
                    text: "The watchtower leans over the valley. Orin, its last keeper, is repairing a lantern whose glass has gone cloudy. He looks surprised to see anyone make the climb.",
                    when: None,
                },
                Paragraph {
                    text: "\"The watch used to see everything from up here,\" he says. \"These days, we notice trouble only after it has already passed through the village.\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "help-orin-repair-the-lantern",
                    label: "Help Orin repair the watchtower lantern.",
                    target: "the-first-light",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "helped_orin",
                        value: true,
                    }),
                },
                Choice {
                    id: "ask-orin-about-the-kingdom",
                    label: "Ask Orin why the old kingdom fell.",
                    target: "the-first-light",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "asked_about_history",
                        value: true,
                    }),
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-first-light",
            title: "A Village Waking Up",
            paragraphs: &[
                Paragraph {
                    text: "Morning finds the village under a pale gold sky. The people you met yesterday have begun to gather around a table outside the hall. Something has happened during the night: a cluster of unfamiliar invitations has appeared on the noticeboard.",
                    when: None,
                },
                Paragraph {
                    text: "Mira brings you a half-written ledger and asks you to help keep a careful record. She remembers that you offered to help.",
                    when: Some(TRUSTED_MIRA),
                },
                Paragraph {
                    text: "Orin leaves a small brass key beside your cup. It opens the watchtower's old record cabinet. He trusts you with it after you helped repair the lantern.",
                    when: Some(HELPED_ORIN),
                },
                Paragraph {
                    text: "The story of the old kingdom is not a simple tale of one battle. Its records were scattered during a long succession of wars, and the village was once a seat of power before the crown abandoned the valley.",
                    when: Some(ASKED_HISTORY),
                },
                Paragraph {
                    text: "Mira studies the invitations. \"We could guess at what they mean,\" she says, \"or we could start by noticing what is actually happening.\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "join-the-watch",
                    label: "Join the Watch and begin observing the village.",
                    target: "the-watchhouse",
                    when: None,
                    effect: None,
                },
                Choice {
                    id: "visit-the-market",
                    label: "Visit the market and learn where the invitations came from.",
                    target: "the-market",
                    when: None,
                    effect: None,
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-watchhouse",
            title: "The Watchhouse",
            paragraphs: &[
                Paragraph {
                    text: "The watchhouse is little more than a room beneath the tower. Mira places a blank ledger on the desk. \"We are not here to decide who is guilty,\" she says. \"First, we need to understand what is happening, and keep enough evidence to explain what we find.\"",
                    when: None,
                },
                Paragraph {
                    text: "Orin points to a shelf of old reports. \"A warning without a record is only a rumor. A record without context is only a pile of ink.\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "keep-the-chronicle",
                    label: "Start a careful chronicle of observed activity.",
                    target: "the-first-record",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "kept_chronicle",
                        value: true,
                    }),
                },
                Choice {
                    id: "sound-the-alarm",
                    label: "Sound the alarm before gathering more evidence.",
                    target: "the-false-alarm",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "raised_alarm",
                        value: true,
                    }),
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-market",
            title: "The Market of Stories",
            paragraphs: &[
                Paragraph {
                    text: "The market is already busy. Shopkeepers have seen invitations arrive in sudden bursts, disappear, and return under different names. Nobody agrees on what it means. The stories are useful clues, but none of them is evidence yet.",
                    when: None,
                },
                Paragraph {
                    text: "A trader offers you a bundle of yesterday's notices. \"Keep these,\" she says. \"If the same pattern returns, you'll have something to compare.\"",
                    when: None,
                },
            ],
            choices: &[
                Choice {
                    id: "record-invitation-patterns",
                    label: "Preserve the notices and record invitation patterns.",
                    target: "the-first-record",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "tracked_invites",
                        value: true,
                    }),
                },
                Choice {
                    id: "leave-the-rumors-alone",
                    label: "Leave the rumors alone and wait for clearer evidence.",
                    target: "the-quiet-ending",
                    when: None,
                    effect: Some(Effect::SetFlag {
                        flag: "ignored_rumor",
                        value: true,
                    }),
                },
            ],
            ending: false,
        },
        Scene {
            id: "the-first-record",
            title: "The First Record",
            paragraphs: &[
                Paragraph {
                    text: "By evening, the Watch has its first reliable record. No one has been accused, and no one has been punished. The village has something better than a guess: a memory it can revisit, question, and build upon.",
                    when: None,
                },
                Paragraph {
                    text: "Mira opens a fresh ledger. \"One day, this may become more than a village watch. It may help us understand the whole kingdom.\"",
                    when: None,
                },
                Paragraph {
                    text: "The chronicle begins with a careful account of the day's events.",
                    when: Some(KEPT_CHRONICLE),
                },
                Paragraph {
                    text: "The preserved invitations give the Watch its first comparison point. A pattern can now be tested instead of merely suspected.",
                    when: Some(TRACKED_INVITES),
                },
            ],
            choices: &[],
            ending: true,
        },
        Scene {
            id: "the-false-alarm",
            title: "The Alarm Without Evidence",
            paragraphs: &[
                Paragraph {
                    text: "The alarm sends the village running. Doors close, traders abandon their stalls, and the watchtower fills with frightened voices. But the Watch has no record to explain what happened, and the invitations turn out to be ordinary festival notices.",
                    when: None,
                },
                Paragraph {
                    text: "Orin does not scold you. He only asks that next time, the Watch should learn to observe before it warns. The village can recover, but trust will have to be rebuilt.",
                    when: None,
                },
            ],
            choices: &[],
            ending: true,
        },
        Scene {
            id: "the-quiet-ending",
            title: "A Rumor Left Unwritten",
            paragraphs: &[
                Paragraph {
                    text: "The market settles into its usual rhythm. The invitations are forgotten by the next morning, and nobody can say whether they were harmless or the beginning of something important.",
                    when: None,
                },
                Paragraph {
                    text: "The village is peaceful for now. Yet when the same pattern returns, the Watch will have nothing to compare it with. Some opportunities disappear simply because nobody thought to write them down.",
                    when: None,
                },
            ],
            choices: &[],
            ending: true,
        },
    ],
};

pub fn campaign() -> &'static Campaign {
    &CAMPAIGN
}

#[cfg(test)]
mod tests {
    use super::{CAMPAIGN, StoryState};

    #[test]
    fn built_in_campaign_has_a_valid_reachable_graph() {
        CAMPAIGN.validate().expect("campaign graph should be valid");
    }

    #[test]
    fn different_opening_choices_reconverge_with_distinct_history() {
        let mut hall = CAMPAIGN.new_state("Ada");
        CAMPAIGN
            .choose(&mut hall, "follow-the-lantern")
            .expect("hall route should be available");
        assert_eq!(hall.current_scene, "the-guild-hall");
        CAMPAIGN
            .choose(&mut hall, "offer-mira-help")
            .expect("Mira's choice should be available");
        assert_eq!(hall.current_scene, "the-first-light");
        assert!(hall.flags["trusted_mira"]);

        let mut tower = CAMPAIGN.new_state("Ada");
        CAMPAIGN
            .choose(&mut tower, "climb-the-watchtower")
            .expect("tower route should be available");
        assert_eq!(tower.current_scene, "the-watchtower");
        CAMPAIGN
            .choose(&mut tower, "help-orin-repair-the-lantern")
            .expect("Orin's choice should be available");
        assert_eq!(tower.current_scene, "the-first-light");
        assert!(tower.flags["helped_orin"]);

        let first_light = CAMPAIGN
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
    fn completed_runs_cannot_accept_additional_choices() {
        let mut state: StoryState = CAMPAIGN.new_state("Ada");
        CAMPAIGN.choose(&mut state, "follow-the-lantern").unwrap();
        CAMPAIGN.choose(&mut state, "offer-mira-help").unwrap();
        CAMPAIGN.choose(&mut state, "join-the-watch").unwrap();
        CAMPAIGN.choose(&mut state, "keep-the-chronicle").unwrap();
        assert!(state.completed);
        assert_eq!(state.current_scene, "the-first-record");
        assert!(
            CAMPAIGN.choose(&mut state, "follow-the-lantern").is_err(),
            "an ending should be terminal"
        );
    }
}
