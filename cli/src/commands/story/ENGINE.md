# Story engine architecture

This document describes the implementation of `distime story` as it exists in the repository. It is aimed at contributors changing the engine, persistence layer, or project-verification integration.

For the editable campaign JSON and authoring rules, start with [CAMPAIGN_AUTHORING.md](CAMPAIGN_AUTHORING.md).

## Module boundaries

The story command is currently split into five responsibilities:

| Module | Responsibility | Must not own |
| --- | --- | --- |
| `engine.rs` | Campaign data, conditions, choice effects, structural validation, state transitions, save-state invariants | Discord event schemas, Gateway intents, SurrealDB, filesystem I/O, terminal UI |
| `simulation.rs` | Deterministic state-space exploration, path witnesses, and scene/choice/ending coverage | Project objective interpretation, save-file writes, terminal UI |
| `verify.rs` | Project-backed objective checks against the real feature-source and route-resolution pipeline | Scene navigation, narrative presentation, save-file writes |
| `save.rs` | Campaign seeding, active-run pointer, run files, filesystem safety, atomic persistence | Campaign-specific check semantics, choice selection |
| `mod.rs` | CLI command orchestration, TUI/console presentation, calls between engine, verifier, and store | Duplicating engine invariants or interpreting project check payloads |

The engine is a domain core. It should remain usable without knowing that the current project integration happens to involve Discord. The project adapter interprets external objective requests; it does not add project-specific knowledge to the engine.

## Campaign model

A campaign currently contains:

- **Scenes** with stable IDs, titles, ordered paragraphs, optional paragraph conditions, choices, ending markers, and optional objective references.
- **Choices** with stable IDs, target scene IDs, optional conditions, and optional effects.
- **Flags** as small persistent booleans used by conditions and conditional text.
- **Objectives** assigned to exactly one non-ending scene.
- **Objective checks** represented by a stable `kind` and opaque object-valued `config`.

The current effect is `set_flag`. Keep the effect system explicit and typed as new effect kinds are introduced. A new effect must define how it changes state and how validation explores its possible outcomes.

Campaign and save identities are different. `format_version` selects the campaign document schema understood by the binary. `version` identifies content compatibility for saved runs. Scene and choice IDs are durable references: changing the prose or a label should not require changing an ID, while repurposing an ID for a different decision is unsafe.

## Validation and state-space exploration

`Campaign::validate` performs static checks before exploring the campaign:

- IDs and slugs are valid and unique.
- Scenes contain non-empty narrative text.
- Choice targets, conditions, and objective references exist.
- Each objective is assigned exactly once to a non-ending scene.
- Every referenced flag has a producer.
- Ending scenes are terminal, and non-ending scenes have choices.

It then explores **reachable states**, represented by a scene ID and the currently true flags. For every reachable non-ending state, the validator evaluates choice conditions, applies each available choice's effect, and explores the resulting destination state. This is stronger than ordinary graph reachability: a scene can have an incoming graph edge and still be impossible to use, or a reachable flag combination can leave the player with no available choice.

The validator rejects:
- a reachable non-ending state with no available choices;
- any scene that cannot be reached under the campaign's actual flag conditions;
- a campaign with no reachable ending;
- a state space larger than the fixed 100,000-state safety limit.

The state-space limit bounds validation work for campaigns with many independent flags. Do not silently remove the limit. If the model grows to support richer state, revisit the state representation and its complexity limits as part of that feature.

The same traversal is exposed as `Campaign::simulate` and powers `distime story simulate`. The simulation report includes:
- the number of distinct reachable scene/flag states and available transitions explored;
- per-scene reachable-state counts and a shortest deterministic witness path to each reachable scene;
- per-choice counts for the reachable states where it is available or locked, plus a witness path that traverses each available choice;
- each reachable ending and a witness path to it;
- reachable dead-end states, including their active flags and the path that reaches them.

The traversal is breadth-first and follows authored choice order, so the first witness is deterministic and uses the fewest transitions for that state under the current model. States are marked discovered when enqueued, so converging branches are expanded only once. The simulator stores shared predecessor/path nodes and returns compact witness references; `SimulationReport::witness_steps` reconstructs an individual path on demand. The JSON report therefore grows with explored states and authored choices, not with the sum of every path length. The default state limit is 100,000. If it is exceeded, simulation fails explicitly instead of returning a partial report. `distime story simulate --json` emits the complete structured report. A structurally valid campaign with a reachable dead end or unreachable scene can still be simulated so the report can explain the problem; `distime story validate` continues to reject those campaigns.

Objective gates are modeled as eventually verified, matching the structural validator. The simulator does not run project adapters or claim that project objectives have passed.

Project objectives are treated as external gates that may eventually succeed for structural path analysis. This is not evidence that the project check passed. The separate `distime story verify` command performs the live project check when the player reaches that checkpoint.

## Campaign format migrations

The current campaign format is version 2. Version 1 stored objective check fields beside `kind`; version 2 stores them under `config`. `Campaign::parse` performs a read-only in-memory migration of version-1 descriptors by moving the remaining check fields into the opaque config object. It does not interpret Gateway names or other provider-specific values, and it never rewrites the source campaign file.

Keep campaign document format versioning separate from the campaign content `version` used by run saves. A schema-envelope migration that preserves scene identities and objective meaning does not by itself require invalidating a run. A change that alters the meaning of existing choices or objectives may require a content-version bump.

## Objective integration contract

The engine validates that each objective has a valid `check.kind` identifier (lowercase initial, followed by lowercase letters, digits, underscores, or hyphens) and an object-valued `check.config`. It does not validate provider-specific fields.

The project adapter in `verify.rs` owns a registry-by-match of supported checks. The current project adapter supports `project_valid`, `migration_file`, `command`, `view`, `gateway_event`, and `job` checks. Examples:

```json
{ "kind": "migration_file", "config": { "path": "V1__guild_ledger.surql" } }
{ "kind": "command", "config": { "id": "bal" } }
{ "kind": "view", "config": { "name": "marketplace" } }
{ "kind": "gateway_event", "config": { "event": "guild_audit_log_entry_create" } }
{ "kind": "job", "config": { "name": "daily-report" } }
{ "kind": "project_valid", "config": {} }
```

Every check first inspects the project, applies migrations to the validation database, resolves feature sources and API routes, and checks collisions. The adapter then verifies the requested artifact against that resolved project. `migration_file` additionally constrains its path to a relative `.surql` file under `migrations/`.

These checks establish static project facts: a declaration exists and resolves, a migration file is present and applies, or the project can be resolved as a whole. They do not establish handler business behavior, live Gateway connectivity, Discord-side permission grants, scheduled execution, outbox delivery, or exactly-once effects. Those require runtime and integration tests against the behavior being claimed.

When adding another objective kind:

1. Keep the campaign descriptor generic: a stable kind plus serializable configuration.
2. Implement interpretation in a project or other integration adapter, not in `engine.rs`.
3. Validate configuration carefully and return actionable diagnostics for missing or malformed fields.
4. Add adapter tests for missing, malformed, and successful project states.
5. Keep the distinction between a successful static/project check and a live runtime guarantee explicit.

## Save and transition invariants

`StoryState` is serialized input and must be treated as untrusted. `Campaign::validate_state` checks it against the active campaign before it is resumed, changed, or written. It validates the campaign/schema identity, run identity, player name, timestamps, scene references, flag names, decisions, objective completion references, and ending metadata.

A choice transition must:
- reject an incompatible or malformed save;
- reject completed runs;
- reject continuation while the current scene's objective is incomplete;
- reject choices that do not belong to the current scene or whose conditions are false;
- apply the selected effect, record the decision, move to the destination, update visit history, and update completion metadata.

Timestamps are kept monotonic relative to the prior saved state so a backwards wall-clock adjustment does not make a later state appear older than its predecessor.

Persistence is separate from transition logic. The store writes each run under `.distime/story/runs/` and points to the active run using `.distime/story/active.json`. Writes use a temporary file and atomic replacement. A replay creates a new run and keeps earlier run files; it does not overwrite the prior run. Campaign files are seeded once and are never silently replaced after the user edits them.

The save schema has its own version, separate from the campaign content version. If a future engine change alters the serialized state shape or its invariants, plan a deliberate save migration or explicit incompatibility behavior. Do not silently reinterpret existing state.

## Useful commands and tests

From a Distime application:

```sh
distime story validate
distime story simulate
distime story simulate --json
distime story status
distime story status --json
distime story verify
distime story resume
distime story replay
```

For development from the repository root:

```sh
cargo test -p cli story
cargo clippy --workspace --all-targets
cargo fmt --all -- --check
```

The engine tests should cover both accepted and rejected campaigns, branch-specific state, conditional dead ends, unknown objective kinds remaining opaque to the core, malformed saved state, and completed-run behavior. The verifier tests should exercise real typed feature sources, not mock JSON or a retired API directory. Store tests should cover interrupted writes, symlinks/special files, run preservation, corrupt pointers, and schema compatibility.

## Extension rules

Prefer small, explicit engine primitives over embedding Discord, filesystem, or terminal behavior inside campaign logic. For every new state field or effect, update:

- validation and state transitions;
- state serialization and compatibility rules;
- deterministic path simulation;
- save and campaign tests;
- authoring documentation and this architecture guide.

When a feature depends on the actual application, put its checks in an integration adapter and test it against the same project-resolution pipeline used by the CLI. A campaign can explain a task, but it must never mark that task complete simply because the player selected a choice.
