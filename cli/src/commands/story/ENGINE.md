# Lantern Guild story engine

This document describes the bundled, first-party Lantern Guild story implementation and the boundaries between its content, graph, persistence, project-verification, simulation, and presentation layers.

For the authoring grammar and chapter catalogue, see [STORY_AUTHORING.md](STORY_AUTHORING.md).

## Product contract

The Lantern Guild is one canonical story shipped with Distime. It is a story-driven game and the first-party reference application for the toolkit, not a generic campaign platform or a feature tour. Its ultimate application is the Lantern Watch.

The story engine owns stable scene/choice identity, progression state, conditions, registered effects, objective gates, endings, and save invariants. It does not own Discord schemas, Gateway delivery, SurrealDB execution, filesystem operations, or Ratatui presentation.

## Module boundaries

| Module | Responsibility | Must not own |
| --- | --- | --- |
| `content.rs` | Parse bundled Markdown chapters and character catalogue into typed story data; report source path/line diagnostics | Save files, CLI interaction, project resolution |
| `engine.rs` | Story graph validation, conditions/effects, state transitions, objective gates, save-state invariants | Markdown parsing, Discord events, filesystem I/O, terminal UI |
| `simulation.rs` | Deterministic state-space exploration, route witnesses, choice/scene/ending coverage | Project objective interpretation, save writes, terminal UI |
| `verify.rs` | Project-backed checks against the real feature-source and route-resolution pipeline | Scene navigation, narrative presentation, save writes |
| `save.rs` | Active-run pointer, run files, filesystem safety, atomic persistence | Story authoring, content mutation, graph semantics |
| `mod.rs` | CLI orchestration and console/TUI presentation | Parsing source directives inside the TUI |

These are logical boundaries in the existing CLI crate, not a requirement to add more crates.

## Typed story model

The parser compiles Markdown directly into one in-memory `Story`:

- `Chapter` groups ordered scene IDs for narrative organization.
- `Scene` is a stable graph node and belongs to one chapter.
- `StoryBeat` is either `Narration` or `Dialogue`. Both retain Markdown source; dialogue additionally references a stable character ID and may carry a mood hint.
- `Character` provides a stable ID, display name, and authored description.
- `Choice` has a stable ID, target scene, optional flag condition, and a registered effect.
- `Objective` provides player-facing instructions, optional progressive `ObjectiveHint` entries, and an engine-neutral project-check descriptor.
- Hint levels are ordered, optional, and revealed one at a time; revealed progress belongs to the run save.
- `Condition` and `Effect` are deliberately small typed primitives. Do not turn chapter directives into an arbitrary scripting language.

Scene and choice IDs are save identities. Preserve them when prose, Markdown formatting, speaker metadata, or choice labels change. Do not repurpose an existing ID for a different decision. The single bundled story has an explicit content revision; bump it when changes make existing saves unsafe to resume.

## Graph validation and simulation

The story validator checks:

- chapter IDs, chapter-to-scene membership, and unique scene IDs;
- known character references for dialogue;
- non-empty narrative beats, titles, objectives, and choice labels;
- globally unique choice IDs and valid effect/condition flags;
- valid scene targets and objective references;
- every non-ending scene having choices and every ending having none;
- an acyclic scene graph, because a run records one decision per scene and cannot represent revisiting a scene;
- at least one ending, and structurally reachable content.

The deterministic breadth-first simulator explores scene and active-flag states. It records scene/choice/ending coverage, reachable dead ends, and shortest witness paths. States are marked discovered when enqueued, so converging branches are expanded only once. Shared predecessor nodes keep the report bounded by explored states and authored choices rather than the sum of every path length.

The default state limit is 100,000. Exceeding it fails explicitly rather than returning a partial report. A structurally parseable story with a reachable dead end or unreachable scene can still be simulated so the report can explain the problem; `distime story validate` rejects those issues.

Project objectives are not considered complete just because a player selected a choice. The simulator can model objective gates as potentially passable, but `distime story verify` runs the actual project adapter at the current objective scene. The Watchtower is the completed application capstone; the campaign then presents three successful narrative resolutions about public history, community-held testimony, and a distributed compact of signal lights. All three retain the same required Watch objectives and assemble the same fixed 23-file application. Story choices affect narrative state, not Watch module composition.

## Save and replay invariants

`StoryState` is serialized input and must be treated as untrusted. Before it is resumed, changed, or written, the engine validates:

- save schema and story content revision;
- run identity, player name, and timestamps;
- current and visited scene references;
- recorded decisions and destination history reconstructed from the start scene through the actual graph;
- choice-condition availability, objective gates, and effects replayed in route order;
- exact agreement between the reconstructed route and saved visited scenes, decisions, flags, and completed objectives;
- bounded hint progress for visited objective scenes;
- ending state and completion timestamp consistency.

The save layer stores only playthrough state:

```text
.distime/story/
  active.json
  runs/
    <run-id>.json
```

The Markdown chapters and character catalogue are compiled into the Distime binary. They are never copied into the project, seeded as editable JSON, or mutated by a playthrough. Each replay creates a new run while preserving previous runs. Atomic writes and symlink/special-file protections apply to the active pointer and run directory.

The save deserializer tolerates the prototype's old `campaign_version` field as an alias for `story_version` and ignores the retired campaign identifier. New saves write only the story content revision. Normal resume/status/verify paths strictly reject saves from another story revision. Replay is the deliberate exception: it may read only the previous run's validated identity (run ID and player name), create a fresh save at the current revision, and preserve the old run file unchanged. This is not permission to resume or mutate an incompatible save. Preserve explicit compatibility behavior when evolving the serialized state.

## Project verification

Objective descriptors identify a check kind plus opaque configuration. The engine validates the descriptor's shape but does not interpret provider-specific fields. The project adapter interprets the check against actual Distime project sources and the same declaration/route pipeline used by normal tooling.

A successful static project check proves only what that adapter actually examines. It must not claim to have verified live Discord delivery, Gateway availability, durable retry behavior, or exactly-once effects unless a dedicated test exercises those behaviors.

Observer project checks now include `observer_invites`, which installs the player's actual migrations and feature sources in an isolated database, invokes synthetic invite-create, invite-delete, and member-join events, and checks replay-safe minimal evidence. It cannot verify live Gateway delivery or Discord permission state.

Objective verification has one typed result contract: `Verified`, `NeedsWork(error)`, or `Blocked(error)`. Only `Verified` marks the objective complete and unlocks its scene. `NeedsWork` means the project was checked and did not meet the stated acceptance conditions; preserve the diagnostic and let the player correct the implementation. `Blocked` means Distime, the verifier, the database, Discord, or another external dependency prevented a fair check; preserve the diagnostic, leave the objective pending, and allow a retry. Never turn a blocked check into a narrative failure.

The current verifier classifies internal/runtime/Discord errors (including those nested in a batch) as `Blocked`; project/source/contract/migration diagnostics remain `NeedsWork`. This boundary should be refined only with explicit typed error information, not fragile string matching. External failures such as Discord outages, missing intents/access, rate limits, or unavailable APIs are blocked/indeterminate conditions, not player mistakes. Never convert them into narrative failure.

## Tests to preserve

- Markdown parser grammar, source diagnostics, fenced-code handling, unknown attributes, and malformed nesting.
- Story content integrity, unique IDs, known characters, chapter/scene membership, conditions, effects, objectives, graph continuity, and cycle rejection.
- Branch-specific state and conditional passage visibility.
- Simulation coverage, deterministic witnesses, conditional dead ends, convergence, and state limits.
- Save compatibility, objective gating, progressive hint reveal and bounds, corrupt-state rejection, atomic writes, replay preservation, and symlink/special-file rejection.
- Project-verification tests against real typed feature sources and route resolution.
- Fresh-project end-to-end story play, verification, resume, replay, and a real TTY smoke test.

Do not reintroduce campaign selection, an editable story copy, arbitrary script execution, or an alternate authoring/parser path.


## Full-campaign acceptance and closeout

The engine's structural tools and the campaign's product acceptance answer different questions. Keep the evidence distinct:

- `distime story validate` checks the bundled content grammar, typed references, and graph invariants.
- `distime story simulate` explores reachable scene/flag states and reports graph coverage, witness paths, dead ends, and unreachable content.
- `distime story verify` runs the current project's actual objective adapter. Only `Verified` advances; `NeedsWork` remains actionable; `Blocked` remains retryable and never becomes a player failure.
- A route-by-route campaign playthrough checks narrative quality, conditional visibility, consequences, all three successful finale choices, earned failure endings, and actual player-facing TUI behavior. All successful endings must pass the same Watch objective contract. None of the static tools replaces this.
- The assembly integration and fresh-project acceptance checks prove that the completed Watch can leave the story project and stand on its own.

Before closing the story initiative:

1. Walk every reachable route, including conditional branches, all successful endings, and earned failure endings. Record witness paths for important branches and verify that branch state remains meaningful after reconvergence.
2. Complete every objective on the successful route(s) using the real project verifiers. Exercise `NeedsWork` and `Blocked` intentionally so neither can be mistaken for success or punished as a player mistake.
3. Complete and replay runs while confirming previous run files remain unchanged and the new run begins from the current story revision.
4. Execute the successful assembly test on the exact candidate commit. The current assembly inventory is 23 files: six migrations, five events, five commands, five views, and two jobs. Reconcile stale 21-file or route-count assertions in tests/docs against the actual resolved project before treating the result as evidence.
5. Assemble into a genuinely fresh directory, independently resolve it with normal tooling, inspect the generated README and all exported feature files, and verify that secrets, source database files, playthrough saves, and unrelated project files are absent.
6. Run lint/doctor and the POSIX TTY smoke flow inside the assembled project, not only in the original story project. Confirm the plain-text fallback remains usable.
7. Obtain actual formatter, Clippy, and workspace test results on the same commit. A workflow setup failure or skipped test job must be reported as unvalidated, not green.

The assembler's filesystem guarantee must match its implementation and threat model. Checking path components for symlinks and then opening them later leaves a potential time-of-check/time-of-use window if another process can replace a path between those operations. If the contract must resist a concurrent filesystem actor, use no-follow or descriptor-relative operations; otherwise document the narrower local-project threat model honestly.

One canonical graph replay/validation routine now validates saved decision histories. Resume, status, verification, and assembly all rely on the same reconstructed route; no caller should implement a second interpretation of what constitutes a valid completed path. A save that is structurally parseable but does not replay to its claimed current/ending scene must not be accepted as a completed playthrough. Since saves key one choice by scene ID, the graph validator rejects cycles before they can produce an unrepresentable run.

After all acceptance criteria pass and PR #34 is merged by the repository owner, keep the story in a stable maintenance period. Fix defects, corrupt-save handling, fairness problems, and material narrative issues, but do not keep the campaign in an endless state of feature expansion before work can resume on Distime's core.
