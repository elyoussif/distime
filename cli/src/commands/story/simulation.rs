use super::engine::Story;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque, hash_map::Entry};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SimulationStep {
    pub from_scene: String,
    pub choice_id: String,
    pub to_scene: String,
}

/// A compact reference into the report's shared witness-node arena.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PathWitness {
    pub node_id: usize,
    pub transitions: usize,
}

/// One shared path fragment. Every non-root node points to an earlier node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WitnessNode {
    pub parent_node: Option<usize>,
    pub step: Option<SimulationStep>,
    pub transitions: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SceneCoverage {
    pub scene_id: String,
    pub reachable_states: usize,
    pub witness: Option<PathWitness>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChoiceCoverage {
    pub scene_id: String,
    pub choice_id: String,
    pub available_states: usize,
    pub locked_states: usize,
    /// A deterministic path from the start that traverses this choice.
    pub witness: Option<PathWitness>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EndingCoverage {
    pub scene_id: String,
    pub witness: PathWitness,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeadEndCoverage {
    pub scene_id: String,
    pub active_flags: Vec<String>,
    /// A deterministic path from the start to this trapped state.
    pub witness: PathWitness,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SimulationReport {
    pub state_limit: usize,
    pub explored_states: usize,
    pub explored_transitions: usize,
    /// Shared path fragments referenced by scene, choice, ending, and
    /// dead-end witnesses. This keeps large reports linear in graph size.
    pub witness_nodes: Vec<WitnessNode>,
    pub scenes: Vec<SceneCoverage>,
    pub choices: Vec<ChoiceCoverage>,
    pub endings: Vec<EndingCoverage>,
    pub dead_ends: Vec<DeadEndCoverage>,
    /// Every unique reachable scene/active-flag state. Kept test-only so
    /// exhaustive narrative callback checks do not enlarge production JSON.
    #[cfg(test)]
    pub scene_flag_states: Vec<(String, Vec<String>)>,
}

impl SimulationReport {
    /// Reconstruct one witness on demand from the shared path-node arena.
    pub fn witness_steps(&self, witness: &PathWitness) -> Result<Vec<SimulationStep>, String> {
        let terminal = self
            .witness_nodes
            .get(witness.node_id)
            .ok_or_else(|| format!("witness references missing path node {}", witness.node_id))?;
        if terminal.transitions != witness.transitions {
            return Err("witness transition count does not match its path node".into());
        }

        let mut steps = Vec::with_capacity(witness.transitions.min(self.witness_nodes.len()));
        let mut cursor = Some(witness.node_id);
        let mut visited_nodes = 0usize;
        while let Some(node_id) = cursor {
            let node = self
                .witness_nodes
                .get(node_id)
                .ok_or_else(|| format!("witness path references missing node {node_id}"))?;
            if let Some(step) = &node.step {
                steps.push(step.clone());
            }
            cursor = node.parent_node;
            visited_nodes += 1;
            if visited_nodes > self.witness_nodes.len() {
                return Err("witness path contains a cycle".into());
            }
        }
        steps.reverse();
        if steps.len() != witness.transitions {
            return Err("witness path length does not match its transition count".into());
        }
        Ok(steps)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StateKey {
    scene_id: String,
    active_flags: Vec<String>,
}

#[derive(Default)]
struct ChoiceStats {
    available_states: usize,
    locked_states: usize,
    witness: Option<PathWitness>,
}

/// Explore each reachable scene/flag state in deterministic breadth-first
/// order. States are marked discovered when enqueued. Each state and first
/// choice witness gets one node in a shared path arena, keeping report memory
/// linear in explored states plus authored choices. Objective gates are
/// modeled as eventually verified; project-specific checks are not interpreted.
pub(super) fn explore(story: &Story, state_limit: usize) -> Result<SimulationReport, String> {
    if state_limit == 0 {
        return Err("story simulation state limit must be positive".into());
    }

    let start = StateKey {
        scene_id: story.start_scene.clone(),
        active_flags: Vec::new(),
    };
    let mut state_paths = HashMap::from([(start.clone(), 0usize)]);
    let mut pending = VecDeque::from([start]);
    let mut witness_nodes = vec![WitnessNode {
        parent_node: None,
        step: None,
        transitions: 0,
    }];
    let mut scene_state_counts = BTreeMap::<String, usize>::new();
    let mut scene_witnesses = BTreeMap::<String, PathWitness>::new();
    let mut choice_stats = BTreeMap::<(String, String), ChoiceStats>::new();
    let mut ending_witnesses = BTreeMap::<String, PathWitness>::new();
    let mut dead_end_states = Vec::new();
    let mut explored_transitions = 0usize;
    #[cfg(test)]
    let mut scene_flag_states = Vec::new();

    while let Some(key) = pending.pop_front() {
        #[cfg(test)]
        scene_flag_states.push((key.scene_id.clone(), key.active_flags.clone()));
        let state_path_id = *state_paths
            .get(&key)
            .expect("every queued state has a path-node entry");
        let scene = story
            .scene(&key.scene_id)
            .expect("story structure validation checks all scene targets");
        let state_witness = PathWitness {
            node_id: state_path_id,
            transitions: witness_nodes[state_path_id].transitions,
        };
        *scene_state_counts.entry(scene.id.clone()).or_default() += 1;
        scene_witnesses
            .entry(scene.id.clone())
            .or_insert_with(|| state_witness.clone());

        if scene.ending {
            ending_witnesses
                .entry(scene.id.clone())
                .or_insert(state_witness);
            continue;
        }

        let active_flags: BTreeSet<String> = key.active_flags.iter().cloned().collect();
        let parent_transitions = witness_nodes[state_path_id].transitions;
        let mut available_choices = 0usize;

        for choice in &scene.choices {
            let stats = choice_stats
                .entry((scene.id.clone(), choice.id.clone()))
                .or_default();
            let available = choice
                .when
                .as_ref()
                .is_none_or(|condition| active_flags.contains(&condition.flag) == condition.value);

            if !available {
                stats.locked_states += 1;
                continue;
            }

            available_choices += 1;
            explored_transitions += 1;
            stats.available_states += 1;
            let step = SimulationStep {
                from_scene: scene.id.clone(),
                choice_id: choice.id.clone(),
                to_scene: choice.target.clone(),
            };

            let mut next_flags = active_flags.clone();
            if let Some(effect) = &choice.effect {
                match effect {
                    super::engine::Effect::SetFlag { flag, value } => {
                        if *value {
                            next_flags.insert(flag.clone());
                        } else {
                            next_flags.remove(flag);
                        }
                    }
                }
            }

            let next = StateKey {
                scene_id: choice.target.clone(),
                active_flags: next_flags.into_iter().collect(),
            };
            let next_path_id = match state_paths.entry(next) {
                Entry::Vacant(entry) => {
                    let next_key = entry.key().clone();
                    let node_id = witness_nodes.len();
                    witness_nodes.push(WitnessNode {
                        parent_node: Some(state_path_id),
                        step: Some(step.clone()),
                        transitions: parent_transitions + 1,
                    });
                    entry.insert(node_id);
                    if state_paths.len() > state_limit {
                        return Err(format!(
                            "story state-space exceeds the simulation limit of {state_limit} reachable states"
                        ));
                    }
                    pending.push_back(next_key);
                    Some(node_id)
                }
                Entry::Occupied(_) => None,
            };

            if stats.witness.is_none() {
                let node_id = next_path_id.unwrap_or_else(|| {
                    let node_id = witness_nodes.len();
                    witness_nodes.push(WitnessNode {
                        parent_node: Some(state_path_id),
                        step: Some(step),
                        transitions: parent_transitions + 1,
                    });
                    node_id
                });
                stats.witness = Some(PathWitness {
                    node_id,
                    transitions: parent_transitions + 1,
                });
            }
        }

        if available_choices == 0 {
            dead_end_states.push((key, state_witness));
        }
    }

    let scenes = story
        .scenes
        .iter()
        .map(|scene| SceneCoverage {
            scene_id: scene.id.clone(),
            reachable_states: scene_state_counts
                .get(&scene.id)
                .copied()
                .unwrap_or_default(),
            witness: scene_witnesses.get(&scene.id).cloned(),
        })
        .collect();

    let choices = story
        .scenes
        .iter()
        .flat_map(|scene| {
            scene.choices.iter().map(|choice| {
                let stats = choice_stats.get(&(scene.id.clone(), choice.id.clone()));
                ChoiceCoverage {
                    scene_id: scene.id.clone(),
                    choice_id: choice.id.clone(),
                    available_states: stats.map_or(0, |stats| stats.available_states),
                    locked_states: stats.map_or(0, |stats| stats.locked_states),
                    witness: stats.and_then(|stats| stats.witness.clone()),
                }
            })
        })
        .collect();

    let endings = story
        .scenes
        .iter()
        .filter_map(|scene| {
            ending_witnesses
                .get(&scene.id)
                .map(|witness| EndingCoverage {
                    scene_id: scene.id.clone(),
                    witness: witness.clone(),
                })
        })
        .collect();

    let dead_ends = dead_end_states
        .into_iter()
        .map(|(key, witness)| DeadEndCoverage {
            scene_id: key.scene_id,
            active_flags: key.active_flags,
            witness,
        })
        .collect();

    Ok(SimulationReport {
        state_limit,
        explored_states: state_paths.len(),
        explored_transitions,
        witness_nodes,
        scenes,
        choices,
        endings,
        dead_ends,
        #[cfg(test)]
        scene_flag_states,
    })
}

#[cfg(test)]
mod tests {
    use super::Story;

    fn parse_test_story(source: &str) -> Story {
        let story = super::super::content::parse_chapter_sources(
            &[("simulation-test.md", source)],
            Vec::new(),
        )
        .expect("test Markdown should parse");
        story
            .validate_structure()
            .expect("test story should be structurally valid");
        story
    }

    #[test]
    fn simulation_reports_choice_coverage_and_deterministic_witnesses() {
        let (story, report) = Story::bundled_with_simulation()
            .expect("bundled story structure should be simulatable");
        assert!(report.dead_ends.is_empty());
        assert!(!report.endings.is_empty());
        assert!(report.explored_states > 0);
        let unavailable: Vec<_> = report
            .choices
            .iter()
            .filter(|choice| choice.available_states == 0)
            .map(|choice| format!("{}:{}", choice.scene_id, choice.choice_id))
            .collect();
        assert!(
            unavailable.is_empty(),
            "every authored choice should have a reachable witness; unavailable: {unavailable:?}"
        );
        assert!(
            report.explored_transitions
                >= report
                    .choices
                    .iter()
                    .filter(|choice| choice.available_states > 0)
                    .count()
        );

        let first = report
            .choices
            .iter()
            .find(|choice| choice.choice_id == "walk-to-the-hall")
            .expect("opening choice should be reported");
        assert_eq!(first.available_states, 1);
        let first_steps = report
            .witness_steps(first.witness.as_ref().unwrap())
            .expect("choice witness should reconstruct");
        assert_eq!(first_steps[0].choice_id, "walk-to-the-hall");
        assert_eq!(story.simulate().unwrap(), report);
    }

    #[test]
    fn validation_rejects_a_choice_locked_in_every_reachable_state() {
        let story = parse_test_story(
            r#"# Chapter 01 — An Unreachable Choice

:::scene id=start title="Start"
There are two roads.
:::choice id=enter-middle target=middle
Take the road through the hall.
:::
:::choice id=finish-early target=ending effect=set_flag:ready:true
Take the road straight to the ending.
:::
:::

:::scene id=middle title="Middle"
The hall has one open door.
:::choice id=continue target=ending
Continue through the open door.
:::
:::choice id=never-open target=ending when=ready:true
Open the door that is never ready.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#,
        );

        let report = story
            .simulate()
            .expect("the structurally valid graph should be simulatable");
        let locked = report
            .choices
            .iter()
            .find(|choice| choice.choice_id == "never-open")
            .expect("the authored conditional choice should be reported");
        assert_eq!(locked.available_states, 0);
        assert_eq!(locked.locked_states, 1);

        let error = story
            .validate()
            .expect_err("a permanently inaccessible choice must fail validation");
        assert!(error.starts_with("simulation-test.md:"));
        assert!(
            error.contains(
                "choice 'never-open' in scene 'middle' is never available in any reachable story state"
            ),
            "unexpected validation diagnostic: {error}"
        );
    }

    #[test]
    fn simulation_preserves_a_witness_for_a_conditional_dead_end() {
        let story = parse_test_story(
            r#"# Chapter 01 — Conditional Path

:::scene id=start title="Start"
Choose a path.
:::choice id=take-locked-path target=locked
Take the locked path.
:::
:::choice id=set-the-flag target=locked effect=set_flag:ready:true
Set the flag.
:::
:::

:::scene id=locked title="Locked"
The door is closed.
:::choice id=open-door target=ending when=ready:true
Open the door.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#,
        );
        let report = story
            .simulate()
            .expect("structurally valid story should produce a report");
        assert_eq!(report.dead_ends.len(), 1);
        let dead_end = &report.dead_ends[0];
        assert_eq!(dead_end.scene_id, "locked");
        let dead_end_steps = report
            .witness_steps(&dead_end.witness)
            .expect("dead-end witness should reconstruct");
        assert_eq!(dead_end_steps.len(), 1);
        assert_eq!(dead_end_steps[0].choice_id, "take-locked-path");
        assert_eq!(dead_end.active_flags, Vec::<String>::new());

        let open_door = report
            .choices
            .iter()
            .find(|choice| choice.choice_id == "open-door")
            .expect("conditional choice should be reported");
        assert_eq!(open_door.available_states, 1);
        assert_eq!(open_door.locked_states, 1);
        let witness = report
            .witness_steps(open_door.witness.as_ref().unwrap())
            .expect("choice witness should reconstruct");
        assert_eq!(witness[0].choice_id, "set-the-flag");
        assert_eq!(witness[1].choice_id, "open-door");
    }

    #[test]
    fn converging_paths_discover_one_state_and_keep_the_first_shortest_witness() {
        let story = parse_test_story(
            r#"# Chapter 01 — Converging Paths

:::scene id=start title="Start"
Two roads, one destination.
:::choice id=take-first target=middle
Take first.
:::
:::choice id=take-second target=middle
Take second.
:::
:::

:::scene id=middle title="Middle"
The roads meet.
:::choice id=finish target=ending
Finish.
:::
:::

:::scene id=ending title="Ending" ending=true
The end.
:::
"#,
        );

        let report = story
            .simulate()
            .expect("converging story should be structurally simulatable");
        assert_eq!(report.explored_states, 3);
        assert_eq!(report.explored_transitions, 3);

        let middle = report
            .scenes
            .iter()
            .find(|scene| scene.scene_id == "middle")
            .expect("middle scene should be present");
        assert_eq!(middle.reachable_states, 1);
        let middle_steps = report
            .witness_steps(middle.witness.as_ref().unwrap())
            .expect("scene witness should reconstruct");
        assert_eq!(middle_steps[0].choice_id, "take-first");

        let ending = report.endings.first().expect("ending should be reachable");
        let ending_steps = report
            .witness_steps(&ending.witness)
            .expect("ending witness should reconstruct");
        assert_eq!(ending_steps[0].choice_id, "take-first");
        let finish = report
            .choices
            .iter()
            .find(|choice| choice.choice_id == "finish")
            .expect("middle choice should be covered");
        let finish_steps = report
            .witness_steps(finish.witness.as_ref().unwrap())
            .expect("choice witness should reconstruct");
        assert_eq!(finish_steps[0].choice_id, "take-first");
        assert!(
            report.witness_nodes.len() <= report.explored_states + report.choices.len(),
            "the shared witness arena should grow linearly with states and choices"
        );
    }

    #[test]
    fn simulation_stops_at_its_configured_state_limit() {
        let story = Story::bundled_with_simulation()
            .expect("bundled story should be valid")
            .0;
        let error = story
            .simulate_with_limit(1)
            .expect_err("simulation must enforce its state bound");
        assert!(error.contains("simulation limit of 1"));
    }

    #[test]
    fn simulation_rejects_a_zero_state_limit() {
        let story = Story::bundled_with_simulation()
            .expect("bundled story should be valid")
            .0;
        assert!(
            story.simulate_with_limit(0).is_err(),
            "zero cannot represent a usable state budget"
        );
    }
}
