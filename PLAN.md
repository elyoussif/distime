# Distime Development Plan

> Living source of truth for Distime's direction, accepted architecture decisions, planned work, and deferred ideas.
>
> **Status:** Working roadmap for the prototype. This is not a promise that every proposed item will ship. Update it when implementation or an explicit design decision changes the plan.

## 1. Product direction

Distime is a declarative Rust runtime and compiler/toolkit for building Discord applications, currently focused on **one application serving one guild**.

A Distime project describes features in self-contained SurrealQL feature files. Commands, views, Gateway observers, and jobs own their declarations and API endpoints. Shared schema and reusable application functions belong in migrations. Distime validates the project, resolves its routes and contracts, and runs it against one application database.

The goal is not to become a giant Discord abstraction that reimplements Discord. The goal is to make application behavior explicit, typed, inspectable, testable, and reliable.

### Product identity

Distime should:
- Make project structure and execution understandable.
- Catch mistakes before runtime wherever possible.
- Explain errors precisely and provide a useful path to fixing them.
- Keep declarations close to the feature that owns them.
- Make runtime behavior predictable under retries, concurrency, failures, and shutdown.
- Expose inspection and testing tools without hiding the underlying application model.

Distime is a prototype. Reliability and a coherent core come before claiming production readiness or adding a large feature surface.

## 2. Guiding principles

1. **Reliability before breadth.** Fix lifecycle, concurrency, state, and failure semantics before adding convenience features.
2. **Prefer existing language and database capabilities.** Use SurrealQL objects, functions, types, and native API middleware rather than inventing a parallel configuration language.
3. **Keep feature ownership local.** A command, view, event, or job declares the behavior it owns in its own feature source.
4. **Typed declarations over comment conventions.** Comments are documentation, not a hidden serialization or configuration channel.
5. **Make invalid states difficult to express.** Validate declarations and contracts at compile/load time when possible.
6. **Keep the runtime boring.** Avoid clever implicit behavior, hidden policy, and unnecessary framework layers.
7. **Keep boundaries explicit.** Compiler/manifest, database, Discord transport, kernel, runtime, and CLI have distinct responsibilities.
8. **Preserve inspectability.** Users should be able to inspect routes, declarations, dependencies, runtime status, and diagnostics.
9. **Test observable contracts.** Tests should exercise the same resolution and execution path that real projects use.
10. **Document decisions and trade-offs.** An accepted decision should explain why it exists and what would justify revisiting it.
11. **Fit the audience.** Optimize the default experience for server owners and operators, including people who do not think of themselves as programmers. Hide Discord payload/layout mechanics behind useful defaults; keep raw SurrealQL available without making it the normal path.
12. **Reject unjustified complexity.** Do not add abstractions, wrappers, or explicit configuration merely because they look sophisticated or preserve an older design. Prefer the simplest architecture that uses the capabilities already available.

## 3. Current architecture and contracts

### Project and feature model

- Feature sources live in the project's commands, views, events, and jobs directories.
- A feature file is self-contained: it owns its declaration, helpers, and API endpoint(s).
- Shared database schema and reusable application functions belong in migrations.
- File names remain human-readable feature names. They are not runtime identity.
- A feature's declaration supplies its stable execution ID.

### Declarations

The preferred extension mechanism is SurrealQL's own function and object model. Feature declarations remain ordinary values with a small tagged boundary that the manifest compiler validates.

Current implementation uses **fn::distime::declare** helpers. The target authoring API moves feature and object construction into **fn::distime::build** while preserving the existing tagged feature-declaration contract. This is an authoring migration, not a second compiler or declaration parser.

A feature-level builder such as `build::command`, `build::view`, `build::event`, or `build::job` returns the tagged declaration value consumed by the feature-source installer. Nested object builders return ordinary composable SurrealQL objects. The manifest/compiler remains authoritative for validation and Discord payload shaping.

Prefer this over:
- JSON embedded in COMMENT text;
- special comment formats that need a second parser;
- new language syntax for a feature that can be expressed as a SurrealQL declaration object.

### Builders and transformations

The target public API has two complementary namespaces:

- **`fn::distime::build::*`** constructs a new object from convenient arguments or a small specification.
- **`fn::distime::transform::*`** accepts an existing object and returns a modified object.

Builders should remove repetitive Discord structure from the default authoring experience. For example, text should be constructible with a simple call such as `build::text("...")`; a buttons builder should accept button objects and create the required action row; a select builder should wrap its select menu in its required action row. Authors should not need a general-purpose row builder for these common cases.

Keep `build::raw(object)` as a transparent escape hatch for people who want to supply the underlying object themselves. It must not silently rewrite the supplied object; normal compiler validation still applies.

A transformer such as `transform::each` should add repetition behavior to an existing component rather than forcing every object builder to carry extra arguments. Exact function signatures should be decided from real authoring examples, not designed in the abstract.

The builders are convenience constructors, not a second source of truth for Discord constraints. Keep the manifest/compiler validators authoritative.

### Identity and routing

Accepted identity contract:
- Every Distime declaration ID is exactly **three Unicode scalar values** (Rust char count, not bytes or grapheme clusters).
- IDs are unique across the entire application, not merely within a feature category.
- This includes commands, views, events, jobs, subcommands, autocomplete handlers, components, and modals.
- A feature ID remains the stable first segment of its API route: `/<id>`.
- Routes may add typed dynamic segments after that ID, for example `/cmd/:what<string>/:when<string>`.
- Human-readable file names and globally unique declaration IDs serve different purposes and should remain separate.

Do not weaken global uniqueness. Dynamic path segments extend the route contract; they do not replace or redefine Distime IDs.

### Route parameters and request input

The API route template is the source of truth for handler parameters. Use SurrealDB's native typed route parameters and expose their values directly through `$request.params`.

- Commands map matching Discord option values into the route's typed segments. The route determines the handler parameter names and types; do not introduce a second Distime parameter schema that repeats them.
- Views and interactive components may bind values into route segments. Persist the actual values needed to reconstruct the route in component state; do not persist another copy of a parameter schema.
- Jobs use the same route-parameter mechanism for their input values.
- Events already have their event payload and do not need artificial route parameters.

The compiler/runtime should verify that the declared Discord options and the route template agree. Keep Discord-facing labels and descriptions where Discord needs them, but do not duplicate parameter type definitions.

The native request object is the handler contract. Use its native path parameters and body rather than wrapping every execution lane in another `input.options`, `input.fields`, or `input.event` hierarchy. Distime may enrich request context where needed, but should not create redundant wrappers around information SurrealDB already provides.

### Middleware

Middleware should be one coherent author-facing concept, built around SurrealDB's native API middleware pipeline and request object. Do not make authors learn separate, competing configuration systems for Distime middleware and database middleware.

Distime still has work that happens outside the database pipeline. The compiler/runtime should lower the same author-facing configuration into the correct execution phase:

- Discord acknowledgement/defer runs before the API handler.
- Request/database middleware runs in SurrealDB's API pipeline and receives the native request.
- Component limits and expiry are enforced where component state is created and consumed.

This is one authoring model, not a requirement that every behavior literally execute inside one database middleware function. Keep lifecycle guarantees and the distinction between runtime preflight and database execution internal unless an advanced user needs to inspect them.

Do not preserve a separate Distime parameter-definition mechanism when the route already defines those parameters. Keep the accepted cooldown and click-limit semantics documented and tested.

### Request-aware core helpers

Core helpers should receive the native request object when they genuinely need request context. For example, a reply helper may accept `$request` so it can make the appropriate response decision without requiring authors to manually reassemble request metadata.

Do not force a request argument into pure formatting, object-building, or data helpers that do not need it. Prefer a small, predictable API over a universal wrapper.

### Standard library

Keep the standard library curated around common, repeated work that application owners would otherwise have to rediscover. Improve existing helpers before adding parallel ones; for example, `fn::distime::page` already exists and should be extended if its pagination behavior needs improvement.

Candidate additions include clear currency formatting (with explicit currency/precision behavior), date and duration formatting, collection helpers, safe Discord text formatting, and useful pagination strategies. Add a utility when its behavior can be specified simply and it is broadly reusable, not just because it is possible.

### Interaction lifecycle guarantees

The runtime lifecycle should preserve these invariants:

1. Resolve the route and perform configured Discord acknowledgement before state lookup or handler work.
2. Validate component/modal state and expiry before invoking application logic.
3. Admit or reject cooldowns atomically.
4. Claim limited component/modal uses atomically.
5. Execute the API handler inside its database transaction.
6. Use the Distime response verdict to decide transaction commit or rollback; HTTP delivery status is not the transaction verdict.
7. Release a click claim when API work rolls back or fails. Keep the claim after a commit, even if sending the Discord response subsequently fails.

Semantics:
- Cooldowns are **admission-based**: an admitted attempt starts the cooldown even if its handler later fails.
- Component/modal limits are **transaction-based**: committed work consumes a use; rolled-back/failed work releases it.
- Discord response delivery failure after a committed transaction must not make the committed action executable again.

Current route cooldown storage is in-memory and runtime-local. It is not a cross-process durable policy. Use database-native middleware when shared/durable enforcement is required. Cooldown keys preserve the system, route, scope, and identity as separate dimensions. A missing required identity fails admission rather than falling into a shared placeholder bucket. Each admitted attempt keeps the duration that was active when it started. A throttled background sweep prunes expired cooldown entries and component state from cooldown-enabled command and stateful-interaction traffic; admissions do not scan the map on every interaction.

### Authorization and moderation

Distime deliberately does **not** provide its own permissions, roles, ownership policy, or moderation framework.

Reason:
- Discord already provides native permission and moderation capabilities.
- A framework-owned authorization layer would duplicate platform policy and create a second source of truth.
- Application-specific authorization should remain explicit in the application and use Discord-native controls where appropriate.

Do not add a built-in permissions/moderation subsystem as a convenience feature. Revisit only if a concrete platform limitation cannot be handled cleanly by Discord or application code.

### Diagnostics and explanation

**distime explain** is intended to be a **rustc --explain**-style authoritative reference for concepts, standard-library topics, CLI commands, and stable diagnostic codes.

Diagnostic code families:

| Family | Domain |
| --- | --- |
| DTM-1xxx | Project and source structure |
| DTM-2xxx | API and function resolution |
| DTM-3xxx | Types and contracts |
| DTM-4xxx | Discord declarations |
| DTM-5xxx | Migrations and database |
| DTM-6xxx | Compilation and artifacts |
| DTM-7xxx | Runtime and interaction behavior |

Diagnostic codes are public interfaces. Keep them stable, document them, test them, and avoid reusing retired codes for unrelated meanings.

### The Lantern Guild story and the Lantern Watch

`distime story` is a first-party product experience, not merely a tutorial command. It should welcome people who are drawn to games, series, manga, comics, and branching fiction, while making Distime understandable through the needs of a community. The story must work as an actual adventure: characters, discoveries, choices with consequences, optional paths, and endings that remember what the player did. Technical learning belongs inside the narrative rather than being presented as a checklist wearing fantasy names.

**Lantern Guild is a deliberate model of a Discord guild/server community.** The setting is not interchangeable fantasy decoration:

- The Guild hall is the shared community space.
- The member ledger and treasury are persistent application data.
- The marketplace is a user-facing view of shared information.
- The Town Watch and watchtower are observer/operational surfaces.
- The Adventurers' Desk represents scheduled work.
- The Chronicle and courier represent durable records and effects.
- The Guild's people and factions are the community whose needs motivate the application.

The campaign's reward is a real Distime application that serves one Discord guild. The player should finish with a useful first version of the **Lantern Watch**, not merely a quiz score. The campaign is also Distime's first-party reference application and an integration acceptance test: each feature should exist because the story gives it a reason, and the finished application should exercise real declarations, migrations, API routes, commands, views, Gateway events, jobs, and durable effects.

#### The original nine-chapter progression

The legacy chapters are source material, not disposable CLI implementation. Their useful technical and narrative work is being re-authored into the branching campaign graph:

| Original chapter | Campaign purpose | Distime capability exercised |
| --- | --- | --- |
| A Place to Gather | Establish the Guild, its people, the player's identity, and the first working door | Project scaffold, one-guild project model, feature ownership, Discord setup, explain/lint/doctor/run |
| The Guild Ledger | Give the community durable and consistent memory | Versioned migrations, schema, typed identifiers, unique indexes |
| The First Requests | Let members answer common questions themselves | Self-contained command feature, typed declaration, internal API route |
| The Guild's Treasury | Stop copied business logic and inconsistent answers | Repeatable migrations, reusable SurrealQL functions, transaction/idempotency concepts |
| The Marketplace | Make shared information understandable | Typed views, component trees, render data |
| The Town Watch | Observe events and preserve evidence without becoming a moderator | Gateway event declarations, intents, audit context, observer boundaries |
| The Adventurers' Desk | Prepare recurring work without a human prompt | Typed jobs, cron schedules, scheduler inspection |
| A Guild That Remembers | Keep database changes and Discord effects honest across failures | Durable outbox, stable idempotency keys, at-least-once delivery, retry limits |
| Preparing for the Festival | Prove the application is operationally understandable | lint, test, doctor, overview, disasm, backup, status, jobs, tail, run |

The new campaign may split, reorder, or revisit these beats when the story needs it. Do not recreate the old linear guide reader or its Markdown objective parser. Preserve what the chapters teach and the characters/world details that make them memorable; retire only the old presentation and authoring machinery.

#### The Lantern Watch

The long-term observer application is composed of several connected surfaces:

- **Audit Chronicle:** preserve audit and administrative evidence with enough context to revisit it.
- **AutoMod Observatory:** observe and explain Discord AutoMod executions; do not replace AutoMod or invent a Distime moderation policy.
- **Invitation Watch:** record invitation creation/use patterns so activity can be compared over time.
- **Incident Ledger:** correlate observations into a durable incident history without assuming guilt.
- **Watchtower:** expose operational state, ingestion gaps, retries, failures, and summaries to the people responsible for the Guild.

The Watch observes, records, correlates, explains, and notifies. It does not autonomously punish, ban, or moderate. Discord remains the authority for native permissions and moderation controls. Do not add a Distime-owned permission/role/ownership framework to make the story work.

**Reliability is never a player choice.** Every route and ending keeps the same runtime guarantees: accepted events must not disappear silently; duplicates must not create duplicate observations; failures must be retried or made visible; dead letters must be inspectable and recoverable; Gateway session loss must expose an ingestion gap; and database/Discord outages must not be reported as healthy operation. Choices can change story state, evidence priorities, views, jobs, or which optional Watch modules the player builds. They cannot disable deduplication, recovery, durability, or truthful health reporting.

#### Current implementation versus the target experience

The current implementation is an early prototype of the story graph, not the final authoring or presentation architecture. It already demonstrates stable scene/choice identities, conditional routes, typed effects, project-backed objective descriptors, versioned saves, resume/replay, deterministic state-space simulation, and campaign validation. The present JSON format and project-local editable campaign copy are transitional and should be retired.

#### One story, authored in chapters

Distime has exactly one canonical story: **The Lantern Guild**. Do not build campaign selection, a campaign registry, multiple bundled campaigns, third-party campaign loading, or campaign-specific compatibility machinery. The user-facing command and domain model should speak about `distime story`, not a generic campaign platform.

The canonical story source should be Markdown chapter files under `cli/src/commands/story/chapters/`. Markdown owns narrative prose, headings, emphasis, lists, code examples, and dialogue text. Small typed `:::` control points provide the game structure:

- `:::scene` declares a stable scene ID and title. A chapter may contain multiple scenes; a scene may span multiple narrative and dialogue beats.
- `:::dialogue` declares a character speaking, with optional presentation hints such as mood. Dialogue is a first-class beat, not flattened into anonymous prose.
- `:::choice` declares a stable choice ID, destination scene, optional condition, and a small registered state effect.
- `:::objective` declares a project-backed checkpoint and its typed verification request.
- `:::when` (or an equivalent narrowly scoped condition directive) conditionally includes a passage or dialogue beat based on story state.

Illustrative shape (the exact grammar should be kept small and validated, not treated as arbitrary scripting):

```md
# Chapter 01 — A Place to Gather

:::scene id=old-road title="The Road Beneath the Lantern"

The rain has finally stopped over the old road.

:::dialogue speaker=mira mood=uncertain
\"We weren't expecting anyone today. But perhaps that's exactly what we needed.\"
:::

:::choice id=walk-to-hall target=guild-hall effect=met_mira
Follow the lantern toward the Guild hall.
:::

:::choice id=climb-to-watchtower target=watchtower effect=met_orin
Take the steep path toward the old watchtower.
:::
:::
```

The parser should turn these files directly into a typed in-memory `Story` definition: ordered chapters, scenes, beats, choices, and objective descriptors. Do not use JSON as the authoring layer or as an unnecessary intermediate representation. The graph engine remains responsible for transitions and state; the Markdown parser is responsible for producing typed content and precise source diagnostics.

A chapter is an editorial/narrative grouping, not necessarily a single graph node. A scene is the graph node the player visits. A beat is one displayed unit of narration or dialogue. Stable scene and choice IDs remain save identities. The nine original chapters provide the backbone, while the opening can use multiple scenes and branches inside the relevant chapter.

The bundled Markdown files are the source shipped with Distime. Do not copy a mutable campaign document into `.distime/` or make users maintain their own campaign file. `.distime/story/` should contain playthrough state only (active pointer and preserved run saves). Keep the story content version as an explicit compatibility value for saves, not as a multi-campaign identity/version framework.

#### Dialogue and TUI presentation

Story content and the terminal UI must be separate. The parser produces typed beats and character references; the UI renders them. The TUI must not parse `:::` directives or infer who is speaking from prose.

The presentation target is a dedicated, responsive Ratatui story interface with:

- A chapter header and unobtrusive progress indicator.
- A readable Markdown-aware narrative panel that preserves emphasis, paragraphs, lists, and code formatting.
- Distinct dialogue presentation with a visible speaker identity, character-specific visual treatment, and room for portraits/assets later.
- Beat-by-beat progression, scrolling, and a clear transition from story beats into available choices.
- Keyboard navigation that remains usable in smaller terminals and a useful plain-text fallback when no TTY is available.

Build the dialogue model and TUI around the same typed `StoryBeat` representation (`Narration`, `Dialogue`, and any later explicit beat kinds). Begin with names and presentation metadata; add portraits, expressions, animation, and richer character state only when the basic experience is solid.

#### Logical boundaries

| Boundary | Responsibility |
| --- | --- |
| Story engine | Story state, graph transitions, conditions, registered effects, save invariants |
| Story content/parser | Bundled Markdown chapters, directive grammar, characters, places, lore, source diagnostics |
| Story project adapter | Validate real Distime projects and objective evidence |
| Story UI | Dialogue, Markdown rendering, chapter/scene presentation, choices, progress |
| Story simulation | Deterministic path exploration, witnesses, chapter/scene/choice coverage, acceptance checks |

These are module boundaries, not a demand for new crates. The story engine must not know Discord event schemas or Ratatui; the TUI must not parse source files; and the runtime must not know which character the player trusted. Build one excellent official story. Do not build a public campaign marketplace or generic third-party story plugin system.

## 4. Recently completed foundations

These are established directions and implementation milestones, not work to redo:
- Reliability-first rearchitecture and cleanup of retired project layouts.
- Unified feature-source pipeline and typed event/job declarations.
- Pure SurrealQL declaration helpers and feature-source installer.
- Project-backed story objectives and stronger story-engine boundaries.
- Simulator harness compatibility with unified feature sources and fixture contracts.
- Global three-scalar IDs and ID-prefixed API routes.
- Typed interaction middleware declarations.
- Explicit interaction lifecycle/transaction guarantees.
- Shared component/modal stateful-interaction routing.
- Guild-scoped cooldown isolation with a channel-scoped DM fallback, atomic admission, and periodic expiry cleanup.
- Deterministic story simulation with bounded state exploration, coverage reports, and shortest witness paths (PR #18).
- Re-authored the original Lantern Guild chapter progression into the graph campaign and added real project-backed objective checks.

When changing these areas, extend their contracts rather than reintroducing older parallel paths.

## 5. Roadmap

Priorities are ordered by dependency and risk. Each item should become a small, reviewable PR with focused tests and documentation.

### Phase A — Close the current reliability loop

**Goal:** Ensure recently introduced runtime contracts are correct on the actual main branch.

- [x] Verify the guild cooldown scope fix is present on main. A guild-scoped key must include the guild ID; one guild must not block another.
- [x] Define and test the fallback for interactions without a guild (DMs). Intended behavior: channel-scoped fallback.
- [x] Audit user, channel, and guild cooldown key construction for missing identifiers and accidental cross-scope collisions.
- [x] Review cooldown map concurrency, expiry cleanup, and memory behavior under sustained interaction volume.
- [x] Confirm click-claim release behavior for handler errors, transaction rollback, commit, and Discord response-delivery failure with database-backed route tests.
- [x] Keep tests for component and modal input differences so shared routing does not erase their distinct contracts.

**Why first:** These are correctness and isolation properties. A bot should not leak one user's/server's state into another's or replay committed actions because a response failed.

### Phase B — Reconcile and land story simulation PR #18

**Goal:** Add deterministic story coverage analysis without coupling it to core runtime work.

- [x] Update/rebase PR #18 against current main.
- [x] Re-run formatting, Clippy, and the full workspace test suite on the updated tree.
- [x] Review state deduplication, state-budget enforcement, witness reconstruction, and report-size bounds.
- [x] Confirm the simulator reports structural reachability without pretending to execute project objective checks.
- [x] Keep story simulate and its JSON output documented and deterministic.
- [x] Mark ready only after current-main CI is green; merge as an independent story-engine feature.

**Why:** The feature is valuable and well-scoped, but its last recorded green CI predates substantial main-branch changes. Old green CI is not validation of the current combined tree.

### Phase C — Stabilize the developer-facing core

**Goal:** Make the project model predictable enough for real application development.

- [x] Align the CLI overview's ID explanation with the validator's three-Unicode-scalar contract.
- [x] Attach missing-handler DTM-2024 diagnostics to the owning feature declaration across command, subcommand, autocomplete, component, modal, event, and job routes.
- [x] Anchor command/view validation and event/job metadata diagnostics to the owning feature declaration rather than synthetic JSON or API path spans.
- [x] Reject unknown parameter-schema fields and malformed or unsupported numeric bounds in middleware and job declarations.
- [ ] Audit declaration helpers and typed contracts across commands, views, events, and jobs for consistency.
- [ ] Ensure manifest loading, route resolution, compiler output, runtime registration, and diagnostics agree on one source of truth.
- [ ] Verify that every invalid declaration fails early with a precise source location and useful explanation.
- [ ] Keep overview, graph, disasm, and explain aligned with the real resolved project model.
- [ ] Identify missing DTM diagnostic coverage and add explanations for common failures.
- [ ] Keep generated artifacts deterministic and avoid rebuilding or rewriting unchanged outputs unnecessarily.
- [x] Retire the old `distime guide` reader/parser and make `distime story` the single narrative CLI. Re-author the useful nine-chapter material inside the graph campaign instead of keeping a second linear guide surface.
- [ ] Make typed API route templates the source of truth for command, view, and job handler parameters, with values available through SurrealDB's native `$request.params`.
- [ ] Persist actual component route values in interaction state; remove the duplicate middleware parameter-schema mechanism.
- [ ] Replace separate middleware authoring concepts with one coherent configuration that Distime lowers into runtime preflight, SurrealDB middleware, and component-state lifecycle work.
- [ ] Introduce the `build::*` object/declaration builders and `transform::*` object transformers, keeping raw object authoring and compiler validation intact.
- [ ] Align request-aware core response helpers with the native SurrealDB request object.
- [ ] Review the standard library for small, broadly useful utilities; improve existing pagination before adding competing helpers.

**Why:** Users should be able to build a bot against a stable core while Distime continues evolving. The compiler and runtime must agree on what a feature means.

### Phase D — Build the first-party Lantern Guild campaign

**Goal:** Turn the existing branching story foundation into a memorable, project-backed adventure whose result is a real observer application.

- [x] Prototype the original nine-chapter progression as a connected, simulated graph with meaningful opening branches and project-backed objective descriptors.
- [x] Keep the old `distime guide` reader and its Markdown quiz parser retired.
- [x] Add project-backed objective checks for migration files, resolved commands, views, Gateway events, jobs, and whole-project resolution.
- [x] Keep the Watchhouse's core boundary explicit: observe and explain evidence; do not implement a Distime-owned moderation or permission system.
- [ ] Replace the transitional JSON `Campaign` document with one typed `Story` definition parsed from bundled Markdown chapter files.
- [ ] Remove the `campaigns/` content directory and `.distime/story/campaigns/lantern-guild.json` seeding/editing workflow; keep only active/run save state under `.distime/story/`.
- [ ] Define and test the constrained `:::` grammar for scenes, dialogue, choices, conditions, and objective checkpoints. Reject malformed nesting, unknown attributes, duplicate IDs, invalid targets, and unknown character references with chapter/line diagnostics.
- [ ] Organize the nine original story chapters as Markdown files, allowing multiple scenes and branching inside a chapter while preserving stable scene/choice IDs.
- [ ] Introduce typed narration/dialogue beats and a character catalogue; do not flatten authored dialogue into anonymous paragraph text.
- [ ] Build a dedicated, responsive Ratatui story display with Markdown-aware text, dialogue panels, beat progression, scrolling, chapter progress, choices, and a plain-text fallback.
- [ ] Replace campaign-specific tests with chapter parser tests, stable-ID/continuity tests, graph simulation tests, save compatibility tests, and full story-content validation.
- [ ] Run a fresh-project end-to-end smoke test from `distime new` through story play, project objective verification, save/resume/replay, lint, and simulator checks. Include an interactive TTY smoke test for the TUI.
- [ ] Add stronger objective adapters for behavior static compilation cannot prove, especially durable-effect idempotency, retry/recovery behavior, and event-processing outcomes.
- [ ] Add discoveries, codex, journal, and character/faction/world state only when real scenes need those primitives.
- [ ] Grow the Lantern Watch through vertical slices: Audit Chronicle, AutoMod Observatory, Invitation Watch, Incident Ledger, and Watchtower.
- [ ] Let story choices influence optional application modules or presentation without making foundational reliability guarantees optional.
- [ ] Treat every playable path and ending as a story acceptance test; verify the resulting project with Distime's real compiler and simulator.
- [ ] Keep the story engine, content/parser, project adapter, UI, and simulation as logical module boundaries; split crates only when dependencies justify it.

**Why:** The story is both Distime's audience bridge and its first-party reference application. It should teach by giving the player a reason to build useful systems, then prove that those systems work.

### Phase E — Runtime and operational hardening

**Goal:** Make long-running behavior understandable and resilient.

- [ ] Audit scheduler/job execution for duplicate dispatch, retries, shutdown, and missed-run behavior.
- [ ] Audit Gateway reconnect and runtime reload behavior, including what state survives and what is intentionally reset.
- [ ] Verify graceful shutdown ordering: stop new work, drain or cancel in-flight work according to a documented policy, stop workers, and release resources.
- [ ] Verify runtime health/status metrics reflect actual Gateway, scheduler, queue, and database readiness.
- [ ] Exercise database disconnect/reconnect and transient Discord API failures.
- [ ] Keep database maintenance safe: explicit migration application, verified ledgers, backup/restore isolation, and process locking.
- [ ] Document which guarantees are process-local and which are database-backed.

**Why:** Correctness during normal operation is not enough. A toolkit needs explicit behavior during restarts, network failures, and maintenance.

### Phase F — Simulation and testing quality

**Goal:** Make application behavior reproducible without requiring a live Discord bot for every test.

- [ ] Keep simulator fixtures aligned with the real feature-source parser, manifest resolver, and runtime execution path.
- [ ] Ensure each test uses isolated application/database state and deterministic mock Discord responses.
- [ ] Cover commands, events, jobs, views, components, modals, and shared functions with representative fixtures.
- [ ] Test failure paths as carefully as success paths: invalid payloads, handler errors, transaction rollback, expired state, cooldown rejection, and Discord response errors.
- [ ] Keep test receipts and diagnostics useful enough to explain what failed.
- [ ] Avoid a second simplified implementation of routing or declaration parsing inside the test harness.

**Why:** The test system should prove the behavior users actually run, not a parallel approximation.

### Phase G — Release readiness and documentation

**Goal:** Decide what Distime can honestly promise before calling it production-ready.

- [ ] Define supported Rust/toolchain and SurrealDB versions.
- [ ] Document supported Discord interaction/event behavior and known platform limitations.
- [ ] Define compatibility rules for project format, declaration IDs, database schema, and generated artifacts.
- [ ] Review migration, backup, restore, and rollback procedures.
- [ ] Add end-to-end example projects that exercise the intended feature model.
- [ ] Document operational limits and guarantees, including single-guild scope and process-local state.
- [ ] Establish a release checklist and a policy for breaking changes while the project is still a prototype.

**Why:** Production readiness is a set of explicit, tested guarantees—not a label applied because the feature list is long.

## 6. Feature ideas backlog

These are candidates, not commitments. Promote an item into the roadmap only when there is a concrete use case and a clear contract.

### High-value candidates

- **Richer explain diagnostics:** Better explanations for common compiler, route, declaration, migration, and runtime errors. This reinforces Distime's teaching/debugging identity.
- **Project consistency checks:** Detect declarations that resolve but are unused, ambiguous, or inconsistent across feature and API boundaries.
- **Runtime observability:** Structured events and useful counters for route invocation, job execution, cooldown rejection, state expiry, and failures. Keep output script-friendly and avoid logging secrets or interaction tokens.
- **Deterministic replay/testing:** Reproduce a recorded logical interaction or job input against an isolated test environment, with sensitive values redacted and no accidental live side effects.
- **Better route/dependency inspection:** Make it easy to understand which feature owns a route, what functions it calls, and what declarations it depends on.

### Conditional candidates

- **Durable/shared cooldowns:** Only needed when a policy must be shared across processes or survive restarts. Prefer SurrealDB-native middleware or database primitives rather than expanding the in-memory route cooldown system into a distributed subsystem.
- **Richer job retry policies:** Add only after retry, idempotency, overlap, and shutdown semantics can be specified together.
- **Additional interaction-state lifecycle controls:** Consider only where real applications need them; preserve atomic claims and transaction semantics.
- **Multi-guild support:** A major product/architecture decision, not a small feature. The current product model is one application serving one guild. Do not introduce partial multi-guild assumptions into IDs, storage, routing, or configuration.

## 7. Explicit non-goals for now

- A Distime-owned permissions, roles, ownership, or moderation framework.
- A generic plugin framework for every runtime behavior.
- A second declarative syntax when a typed SurrealQL object/helper can express the contract.
- JSON-in-COMMENT or comment-parsed configuration.
- Premature distributed coordination for policies that can remain process-local or use native database middleware.
- Broad multi-guild abstractions before the single-guild model is stable.
- Feature expansion that makes the compiler/runtime harder to explain or validate.

These are not claims that such features could never exist. They are intentional constraints that protect the current product identity and keep the core manageable.

## 8. Engineering workflow

For each development milestone:

1. Inspect the current implementation and relevant tests before proposing a change.
2. State the invariant or user-visible problem being fixed.
3. Prefer one cohesive change per PR; avoid unrelated cleanup.
4. Add regression tests for the failure mode and intended behavior.
5. Update explain, architecture docs, or this plan when a public contract changes.
6. Run formatting, Clippy, and the full workspace tests.
7. Keep the PR draft while checks are running or failing.
8. Mark it ready only when the exact head commit has green checks.
9. Never merge without the repository owner's explicit instruction.
10. After merge, update this plan's completed/current sections and remove obsolete temporary validation PRs.

## 9. Decision log

| Decision | Reason | Revisit when |
| --- | --- | --- |
| Self-contained SurrealQL feature files | Local ownership and one understandable project model | A concrete feature cannot be expressed cleanly |
| Tagged feature declaration values | Reuse SurrealQL's object/type/function model and preserve one compiler boundary; the target public constructors live under `fn::distime::build` | The tagged contract itself becomes demonstrably insufficient |
| No JSON-in-COMMENT configuration | Comments are documentation, not a reliable typed data channel | Not expected; use a real declaration contract instead |
| Three-Unicode-scalar globally unique IDs | Stable compact identity across all executable feature kinds | A hard platform/product constraint requires a migration |
| ID-prefixed API route templates | Keep a globally unique three-scalar ID as the first route segment; allow typed suffix parameters to supply handler inputs through `$request.params` | A concrete routing collision or platform constraint appears |
| One author-facing middleware model | Let SurrealDB's native request/middleware pipeline handle database work while Distime lowers acknowledgement and component-state behavior into their required runtime phases | A simpler native capability removes the need for a Distime lowering step |
| Cooldowns are admission-based; click limits are transaction-based | Make retries and rollback behavior predictable | New interaction semantics require a different explicit guarantee |
| Discord response failure does not undo committed work | Delivery failure is not transaction rollback | Only if the transaction/delivery architecture changes |
| No Distime-owned permission/moderation system | Discord already owns native controls; avoid duplicate policy | A concrete capability cannot be represented by Discord/application code |
| Single-guild product scope for now | Keep configuration, identity, and runtime model focused | Multi-guild becomes an explicit product requirement |
| distime explain is an authoritative reference | Strict systems need excellent diagnostics and explanations | Not expected; improve the library rather than removing it |
| Route templates define handler parameter names and types | Avoid repeating one input contract in the API route and a separate Distime schema | A concrete Discord/runtime limitation requires a small additional mapping |
| Build and transform are separate authoring operations | Keep object construction simple and make modifiers reusable across objects | A demonstrated authoring pattern makes the split confusing |
| One canonical Lantern Guild story, authored as Markdown chapters | Make the game memorable and pleasant to author; avoid a generic campaign platform and keep `:::` directives constrained to typed story controls | The product explicitly needs more than one official story |

## 10. How to maintain this file

- Treat **Current architecture and contracts** as accepted behavior.
- Treat **Roadmap** as ordered work, not a fixed release schedule.
- Treat **Feature ideas backlog** as unapproved until promoted.
- Treat **Explicit non-goals** as active constraints.
- When a decision changes, update the decision log and affected architecture section in the same PR as the implementation.
- Do not leave completed items marked as pending. Record important completed work in section 4 and keep the next actionable items at the top of section 5.
