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

## 3. Current architecture and contracts

### Project and feature model

- Feature sources live in the project's commands, views, events, and jobs directories.
- A feature file is self-contained: it owns its declaration, helpers, and API endpoint(s).
- Shared database schema and reusable application functions belong in migrations.
- File names remain human-readable feature names. They are not runtime identity.
- A feature's declaration supplies its stable execution ID.

### Declarations

The preferred extension mechanism is the existing SurrealQL function/object model, using helpers in the **fn::distime::declare** namespace.

A declaration helper accepts one typed object and returns a tagged Distime declaration value. This keeps configuration in ordinary SurrealQL values and lets Distime validate a defined contract.

Prefer this over:
- JSON embedded in COMMENT text;
- special comment formats that need a second parser;
- new language syntax for a feature that can be expressed as a declaration object.

Add a new helper or type only when it represents a real stable contract. Keep declarations consistent across commands, views, events, jobs, and future feature kinds.

### Identity and routing

Accepted contract:
- Every Distime declaration ID is exactly **three Unicode scalar values** (Rust char count, not bytes or grapheme clusters).
- IDs are unique across the entire application, not merely within a feature category.
- This includes commands, views, events, jobs, subcommands, autocomplete handlers, components, and modals.
- API routes are flat: **/<id>**; do not add category prefixes.
- Human-readable file names and globally unique declaration IDs serve different purposes and should remain separate.

Do not weaken global uniqueness or the route contract casually. A future platform constraint would require a deliberate compatibility decision.

### Middleware and policy boundaries

There are two separate middleware layers.

**Distime route middleware**
- Declared through typed Distime declaration objects.
- Owns Discord interaction acknowledgement and route/stateful-interaction behavior.
- Applies to executable interaction routes, with validation based on route kind.

**SurrealDB native API middleware**
- Uses database-native DEFINE API / MIDDLEWARE behavior.
- Owns database/request concerns such as audit, idempotency, and durable rate/cooldown policies.
- Should not be replaced by a Distime-specific duplicate of capabilities the database already provides.

Do not turn these into one ambiguous policy system.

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

## 4. Recently completed foundations

These are established directions and implementation milestones, not work to redo:
- Reliability-first rearchitecture and cleanup of retired project layouts.
- Unified feature-source pipeline and typed event/job declarations.
- Pure SurrealQL declaration helpers and feature-source installer.
- Project-backed story objectives and stronger story-engine boundaries.
- Simulator harness compatibility with unified feature sources and fixture contracts.
- Global three-scalar IDs and flat API routes.
- Typed interaction middleware declarations.
- Explicit interaction lifecycle/transaction guarantees.
- Shared component/modal stateful-interaction routing.
- Guild-scoped cooldown isolation with a channel-scoped DM fallback, atomic admission, and periodic expiry cleanup.
- Deterministic story simulation with bounded state exploration, coverage reports, and shortest witness paths (PR #18).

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
- [x] Enforce exact tagged declaration envelopes and strict event/job metadata fields, including Discord channel snowflake validation and required job parameter objects.
- [ ] Audit declaration helpers and typed contracts across commands, views, events, and jobs for consistency.
- [ ] Ensure manifest loading, route resolution, compiler output, runtime registration, and diagnostics agree on one source of truth.
- [ ] Verify that every invalid declaration fails early with a precise source location and useful explanation.
- [ ] Keep overview, graph, disasm, and explain aligned with the real resolved project model.
- [ ] Identify missing DTM diagnostic coverage and add explanations for common failures.
- [ ] Keep generated artifacts deterministic and avoid rebuilding or rewriting unchanged outputs unnecessarily.

**Why:** Users should be able to build a bot against a stable core while Distime continues evolving. The compiler and runtime must agree on what a feature means.

### Phase D — Runtime and operational hardening

**Goal:** Make long-running behavior understandable and resilient.

- [ ] Audit scheduler/job execution for duplicate dispatch, retries, shutdown, and missed-run behavior.
- [ ] Audit Gateway reconnect and runtime reload behavior, including what state survives and what is intentionally reset.
- [ ] Verify graceful shutdown ordering: stop new work, drain or cancel in-flight work according to a documented policy, stop workers, and release resources.
- [ ] Verify runtime health/status metrics reflect actual Gateway, scheduler, queue, and database readiness.
- [ ] Exercise database disconnect/reconnect and transient Discord API failures.
- [ ] Keep database maintenance safe: explicit migration application, verified ledgers, backup/restore isolation, and process locking.
- [ ] Document which guarantees are process-local and which are database-backed.

**Why:** Correctness during normal operation is not enough. A toolkit needs explicit behavior during restarts, network failures, and maintenance.

### Phase E — Simulation and testing quality

**Goal:** Make application behavior reproducible without requiring a live Discord bot for every test.

- [ ] Keep simulator fixtures aligned with the real feature-source parser, manifest resolver, and runtime execution path.
- [ ] Ensure each test uses isolated application/database state and deterministic mock Discord responses.
- [ ] Cover commands, events, jobs, views, components, modals, and shared functions with representative fixtures.
- [ ] Test failure paths as carefully as success paths: invalid payloads, handler errors, transaction rollback, expired state, cooldown rejection, and Discord response errors.
- [ ] Keep test receipts and diagnostics useful enough to explain what failed.
- [ ] Avoid a second simplified implementation of routing or declaration parsing inside the test harness.

**Why:** The test system should prove the behavior users actually run, not a parallel approximation.

### Phase F — Release readiness and documentation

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
| Typed declaration objects via fn::distime::declare | Reuse SurrealQL's object/type/function model; avoid a second parser | The declaration model becomes demonstrably insufficient |
| No JSON-in-COMMENT configuration | Comments are documentation, not a reliable typed data channel | Not expected; use a real declaration contract instead |
| Three-Unicode-scalar globally unique IDs | Stable compact identity across all executable feature kinds | A hard platform/product constraint requires a migration |
| Flat /<id> API routes | One stable route identity without category prefixes | A concrete routing collision or platform constraint appears |
| Distime route middleware and DB-native API middleware remain separate | Keep Discord acknowledgement/state behavior distinct from database request policy | A real shared contract emerges without duplicating DB capabilities |
| Cooldowns are admission-based; click limits are transaction-based | Make retries and rollback behavior predictable | New interaction semantics require a different explicit guarantee |
| Discord response failure does not undo committed work | Delivery failure is not transaction rollback | Only if the transaction/delivery architecture changes |
| No Distime-owned permission/moderation system | Discord already owns native controls; avoid duplicate policy | A concrete capability cannot be represented by Discord/application code |
| Single-guild product scope for now | Keep configuration, identity, and runtime model focused | Multi-guild becomes an explicit product requirement |
| distime explain is an authoritative reference | Strict systems need excellent diagnostics and explanations | Not expected; improve the library rather than removing it |

## 10. How to maintain this file

- Treat **Current architecture and contracts** as accepted behavior.
- Treat **Roadmap** as ordered work, not a fixed release schedule.
- Treat **Feature ideas backlog** as unapproved until promoted.
- Treat **Explicit non-goals** as active constraints.
- When a decision changes, update the decision log and affected architecture section in the same PR as the implementation.
- Do not leave completed items marked as pending. Record important completed work in section 4 and keep the next actionable items at the top of section 5.
