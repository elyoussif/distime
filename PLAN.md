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

The current SurrealDB-centered design is the intended final whole-project rewrite, not an invitation to begin another rewrite whenever a different arrangement looks attractive. The project has already passed through several substantial implementation and interface iterations. Treat this architecture as the foundation to finish and prove through real use. Revisit it when actual projects, user feedback, defects, or a demonstrated maintenance problem justify an incremental change—not for novelty or aesthetic restlessness.

### Primary audience and experience promise

Distime is built for the person responsible for making a Discord community work: the server owner or operator who wants useful tools, memory, history, and room for the community to grow. The default user should not need to understand Gateway dispatches, outbox leases, interaction custom IDs, or worker recovery just to create something meaningful.

The principle is **technical complexity belongs inside Distime; the experience should feel simple**. Batteries-included defaults, actionable diagnostics, and story-led learning should let an owner make something useful without becoming a systems programmer. Keep SurrealQL and deeper inspection available for people who want them, but do not make framework internals the normal entry point.

Judge the product by what the community can accomplish and understand, not by how many abstractions Distime exposes. Optimize for server owners who want to make something work, not for maximal abstraction or architectural separation.

Distime has two related audiences. The application toolkit is for the people responsible for running a Discord community: server owners and community managers. The Lantern Guild story should also welcome people who arrive for games and interactive fiction, including readers and viewers drawn to games, films, series, manga, anime, and comics. Someone should be able to care about Hearthvale and finish the campaign without wanting to author a Discord bot. That story accessibility must not be confused with no-code application development: building a custom Distime application still involves programming and SurrealQL.

Simplicity is an experience outcome, not a code-size target. Evaluate it in three dimensions:

- **Authoring simplicity:** how few concepts, files, decisions, and Discord details a developer must manage to build a useful feature.
- **Operational simplicity:** how much routine work Distime absorbs when the application is deployed, observed, recovered, upgraded, and maintained.
- **Cognitive simplicity:** whether the project model, diagnostics, documentation, and runtime behavior are understandable without keeping framework internals in the author's head.

A small or elegant internal architecture is not sufficient if the public experience remains confusing. Do not claim that Distime is "as simple as possible" by inspection; keep testing the promise against real tasks a server owner wants to complete. Prefer removing recurring user chores over adding abstractions or optimizing line count.

The product's emotional ambition is larger than "easy to configure": make something that first appears complicated feel so approachable and rewarding that a person may discover a new hobby in building it. Distime should behave as though it believes the learner can understand the work. Assume capability; provide a clear next step, kind explanations, useful defaults, and a safe place to experiment. Do not talk down to people, shame mistakes, or make prior programming confidence a prerequisite for belonging.

An informal first-exposure check with approximately thirty people showed a useful early signal: without prior Distime instruction, participants were able to understand substantial parts of the current authoring surface, including the typed declaration/building model and explicit feature IDs. The unfamiliar DEFINE API mechanism was the main concept that needed explanation. This was an informal product conversation, not a controlled usability study or a statistical claim. Its lesson is to explain the genuinely unfamiliar concepts in context, not to remove the coherent underlying model or assume that newcomers cannot learn it. Confidence and reassurance affect whether a new learner is willing to engage; design the experience to invite that engagement.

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
13. **One source of truth per contract.** A route should not be shadowed by a parameter schema; a request object should not be shadowed by an input wrapper; a native Discord capability should not be shadowed by a partial Distime subsystem.

## 3. Current architecture and contracts

### Project and feature model

- Feature sources live in the project's commands, views, events, and jobs directories.
- A feature file is self-contained: it owns its declaration, helpers, and API endpoint(s).
- Shared database schema and reusable application functions belong in migrations. Versioned migrations express one-time database changes; R__ repeatable migrations express reusable SurrealQL modules that are re-applied when their source changes. A module can be shared as ordinary migration source without a separate plugin runtime or marketplace.
- File names remain human-readable feature names. They are not runtime identity.
- A feature's declaration supplies its stable execution ID.

### Project-managed data layout

Newly scaffolded projects should keep Distime-managed runtime state together under `.distime/`, including the default application database at `.distime/data`, private configuration, and story run state. The `DATABASE` environment variable and configured database-path override remain supported.

This is a default for new projects, not an implicit migration. Never silently move an existing project's `data/` directory or reinterpret an explicit database path. New scaffolds should ignore `.distime/`; a separate `data/` ignore entry is unnecessary when the default lives inside it. Implement this as a small, focused project-layout change rather than mixing it into the story work.

Treat `.distime/` as a **directory namespace**, not as one ever-growing JSON document. A possible shape is illustrative, not a requirement to create every directory immediately:

```text
.distime/
  data/                 # the application's SurrealDB database
  story/
    active.json         # active playthrough pointer/state
    runs/
      <run-id>.json     # independent playthrough records
  cache/                # disposable derived data, if needed
  logs/                 # Distime-owned diagnostics, if needed
  tmp/                  # temporary work, if needed
```

Keep data with different owners and lifecycles separate. Application records belong in the application database; story saves remain independently versioned playthrough state; caches and temporary files must be safely disposable; private configuration and secrets must not be treated as ordinary shareable project data; backups need an explicit, restorable format. Do not create a giant JSON file that couples unrelated subsystems or requires rewriting all project state for one small change. Do not turn `.distime/` into an unstructured junk drawer: every entry should have a documented owner, lifecycle, and backup/cleanup policy. A single project-opening API (for example, an internal `DistimeProject::open(path)`) may hide the layout from callers, but do not add a wrapper solely to mirror the directory tree.

### Declarations

The preferred extension mechanism is SurrealQL's own function and object model. Feature declarations remain ordinary values with a small tagged boundary that the manifest compiler validates.

The public authoring API is **fn::distime::build**. Feature-level builders such as `build::command`, `build::view`, `build::event`, and `build::job` return the tagged declaration value consumed by the feature-source installer. `build::middleware` returns the one typed route-middleware configuration. The older `fn::distime::declare` constructors remain compatibility aliases to the same tagged values during the migration; they do not create another compiler or declaration parser.

Nested builders return ordinary Discord component objects. `build::text` creates a text display, `build::buttons` wraps button objects in an action row, `build::select` wraps a select menu in its required row, and `build::raw` returns an object unchanged. `transform::each` adds the root component repetition marker to an existing object. The manifest/compiler remains authoritative for validation and Discord payload shaping. See `CORE_SYNTAX.md` for the accepted authoring contract.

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


### Accepted authoring decision — the API route is the input schema

**The API route defines handler inputs.** Typed route segments are the one source of truth for parameter names and types. Do not add a second Distime schema, middleware params object, or per-feature input definition that repeats what the route already says.

    DEFINE API "/cmd/:what<string>/:when<string>"
        FOR post
        PERMISSIONS NONE
        THEN {
            LET $what = $request.params.what;
            LET $when = $request.params.when;

            ...
        };

Apply the same input model across the application:

- **Commands:** map Discord option values into matching typed route segments. The command declaration still owns Discord-facing descriptions and option presentation; the route owns handler parameter names and types. Project resolution must reject option/route mismatches.
- **Views and components:** persist the concrete route values needed by an interaction in component_state. On interaction, reconstruct the route from those values and expose them through $request.params. Persist values, not another copy of a parameter schema.
- **Jobs:** use typed route segments for job arguments. Do not create a separate job-input schema.
- **Events:** use the event payload supplied in $request.body. Do not invent route parameters for event fields or wrap the payload in input.event. Distime may add explicit lifecycle metadata such as ctx.delivery_id when needed; that is not another event-input model.

The native SurrealDB request object is the handler contract: $request.params, $request.body, and $request.context. DEFINE API typed path segments and materialized $request.params values are SurrealDB features, not Distime syntax. Distime's own contract is the convention tying a feature ID and Discord-facing option declaration to that native route. Do not wrap native request values in parallel input.options, input.fields, or input.event hierarchies. Runtime-populated fields in $request.context can be exposed to language tooling through ordinary typed SurrealQL types/functions when that is useful; do not build a custom Distime type system for them.

There is one author-facing middleware concept aligned with SurrealDB's API middleware pipeline. Distime may lower it internally into Discord acknowledgement, database middleware, and component-state lifecycle phases, but authors should not need to learn separate middleware systems. Retire the old middleware params configuration as a parameter-definition mechanism; route segments own handler inputs.

Builders construct objects; transformers modify existing objects. High-level builders should hide repetitive Discord layout details such as action rows for buttons and selects, while build::raw(object) remains a transparent escape hatch. Keep compiler validation authoritative; do not preserve a duplicate abstraction merely because it already exists.

### Middleware execution boundary

There is one author-facing middleware model, aligned with SurrealDB's native API middleware pipeline. Internally, Distime still performs work at the phase where it belongs: Discord acknowledgement/defer before the handler, request/database middleware inside the API pipeline, and component-state limits/expiry where state is created and consumed.

Those internal phases are implementation details, not separate authoring systems. Keep the established cooldown and click-limit semantics documented and tested.

### Request-aware core helpers

Core helpers should receive the native request object when they genuinely need request context. For example, a reply helper may accept `$request` so it can make the appropriate response decision without requiring authors to manually reassemble request metadata.

Do not force a request argument into pure formatting, object-building, or data helpers that do not need it. Prefer a small, predictable API over a universal wrapper.

### Standard library

Keep the standard library curated around common, repeated work that application owners would otherwise have to rediscover. Improve existing helpers before adding parallel ones; for example, fn::distime::page already exists and should be extended if its pagination behavior needs improvement.

Evaluate additions against real features and repeated authoring friction. Useful candidate areas include:

- **Formatting:** currency with explicit currency/precision rules, dates, durations, numbers, and compact summaries.
- **Discord-facing text:** safe text/mention formatting, Discord timestamps, and common display helpers.
- **Data:** predictable collection helpers, validation, normalization, and conversions.
- **Components and interactions:** common component composition, pagination strategies, and small interaction helpers that remove repetitive lifecycle details.
- **Operations:** clear helpers around scheduling, durable effects, and audit/evidence workflows where the underlying semantics are already stable.

These are a curated backlog, not a promise to add a general utility for every category. Add a helper when real application code repeatedly reinvents the same behavior and the contract can be explained simply. Do not grow a large standard library merely to make it look comprehensive.

### Repeatable migrations as sharable modules

Distime already has a useful module distribution mechanism: top-level R__*.surql files in the project's migrations/ directory are repeatable migrations. The current migration runner sorts regular/versioned migrations first, then repeatable migrations, and sorts each group by filename. A repeatable file is skipped while its recorded SQL matches the source; changing the source causes the file to run again. This means a reusable SurrealQL module can be distributed as one or more ordinary migration files. It does not need a generic plugin loader, executable package format, or marketplace.

Important current semantics and constraints:

- The runner recognises the exact R__ filename prefix and .surql extension in the top-level migrations/ directory.
- All versioned migrations run before repeatable migrations. Repeatable files run in deterministic lexical filename order.
- A changed repeatable file is re-executed and its recorded SQL/timestamp is updated. It is not an immutable one-time migration.
- Removing a function/type/table definition from a repeatable file does not automatically remove the already-installed database object. Retirement must be explicit through the appropriate REMOVE statement or a deliberate cleanup migration.
- The runner can wrap a normal repeatable file and its ledger update in one transaction. Files that manage their own transaction are a special case: execution and ledger recording are separate operations and need their own failure/recovery scrutiny.
- Dependencies between repeatable modules must be understandable. Filename ordering is deterministic but should not become a hidden, sprawling package-resolution system.

### Proposed standard-library delivery direction

The preferred direction is to make the default Distime standard library project-owned SurrealQL source rather than a library that is only injected invisibly from the running binary:

1. distime new should generate a stock repeatable migration such as migrations/R__00_distime_std.surql from the first-party standard-library source shipped with that Distime release.
2. The generated file becomes inspectable, editable, commit-able, replaceable, and distributable like any other project migration. Distime should not silently overwrite a user's local changes.
3. Users should be able to add their own repeatable modules in separate R__*.surql files. They can extend the standard library, share those files, or replace the stock standard library with a compatible alternative.
4. Filename ordering should be explicit and documented. A conventional prefix can place the stock module before extension modules and allow intentional later overrides, without adding a second module manifest unless real dependency needs prove it necessary.
5. Standard-library releases should have an identity/version independent of the Distime CLI release. An explicit update workflow (for example, distime std update) should compare the installed stock source with the new source, safely update an unmodified stock file, and surface a diff/conflict instead of clobbering local edits.
6. The same project migration source must be used by lint, doctor, simulator setup, and runtime startup. Validation must not silently use a different embedded standard library from the one the project will actually run.
7. Resolve the standard-library ordering dependency before implementation: the current runner applies all versioned V migrations before ordinary R__ migrations, while application migrations can depend on Distime-defined custom types (the Lantern Watch is a concrete example). The stock standard library therefore cannot simply be treated as an ordinary late repeatable module. Choose and test either a narrowly defined stock-standard-library prelude applied before versioned migrations (with user extension R__ modules still applied afterward), or a small mandatory core ABI installed before migrations plus a fully replaceable userland standard library. Do not add a general module dependency manager unless a real project requires one.

This is a design direction to prototype, not an implemented behavior yet. Today, database/std/*.surql is compiled into the binary through include_str!, and database::stdlib::bootstrap installs those definitions directly. Its installed version is currently tied to CARGO_PKG_VERSION; release builds may skip bootstrap when that version matches, while debug builds reapply it. Moving to migration-owned source therefore requires retiring or carefully isolating the direct bootstrap path. Otherwise, the embedded library could reintroduce functions a project intentionally replaced.

Before supporting replacement standard libraries, define the minimum Distime runtime ABI separately from optional convenience helpers. The manifest/compiler expects specific tagged declaration values from functions such as fn::distime::build::command/view/event/job; any compatible replacement must preserve those required shapes and contracts, or make the incompatibility explicit. Review reserved namespace rules and legacy-project upgrade behavior as part of the migration design. Do not silently break existing projects that currently rely on embedded bootstrap.

The intended outcome is simple: the standard library is ordinary, inspectable SurrealQL; Distime ships a useful default, users can update it independently, and projects can extend or replace it without acquiring a second package system.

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

### Discord-native control plane and observer-first design

Distime deliberately does **not** provide its own permissions, roles, ownership policy, or moderation framework. This is an intentional product constraint, not a missing feature waiting for a later phase.

Discord is no longer a blank platform that every bot must rebuild around. It already owns the server's permission and role model, native moderation controls, AutoMod, audit history, integrations, and related administrative surfaces. Recreating partial versions of those systems inside Distime would duplicate platform policy, drift from Discord's behavior, create competing sources of truth, and encourage applications to ship weaker substitutes for capabilities Discord already maintains.

Distime should take a different path: **observe the signals Discord already exposes, preserve useful evidence, correlate it over time, explain patterns and uncertainty, and help people make informed decisions.** The platform remains the control plane. Distime supplies application behavior and durable operational context around it.

This does not mean Discord access requirements can be ignored:
- A bot still needs the Discord-native permissions required to read particular resources or audit information.
- Gateway events depend on the relevant Discord intents; some data also depends on privileged intents being enabled and, where applicable, approved.
- Distime should make those prerequisites clear, validate what it can validate, and report exactly which observation capabilities are unavailable or degraded.
- These are Discord-defined access requirements, not a reason to create a Distime permissions DSL, role hierarchy, authorization database, or shadow policy engine.

Do not add a built-in permissions/moderation subsystem as a convenience feature. Do not recreate AutoMod, ban/kick/timeout workflows, or role-based policy as Distime-owned equivalents. A concrete Discord limitation should lead to an explicit application-level decision or a documented observer limitation—not an automatic framework-owned replacement.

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

### SurrealQL language tooling

The preferred direction is to use SurrealDB's maintained surrealql-language-server crate as the foundation for SurrealQL language intelligence. The important boundary is that typed API routes, DEFINE API, $request.params, $request.body, $request.context, user-defined function signatures, and ordinary SurrealQL declarations are SurrealDB language semantics—not Distime-owned syntax or a parallel Distime request model.

SurrealDB's DEFINE API statement natively supports typed dynamic path segments. A segment such as :id<number> is converted to the declared type and made available through $request.params.id. The request object itself is also native and has body, headers, params, method, query, and context fields. Distime should not claim ownership of these constructs merely because it uses them. Its route-as-input-schema decision is built on SurrealDB's existing contract.

The boundaries should be:

- **Official SurrealQL language core:** grammar, parsing, native DEFINE/DEFINE API semantics, typed route parameters, request-object semantics, user-defined function/type analysis, schema inference, built-in functions/signatures, completions, hover, navigation, references, rename, and the ordinary language-service capabilities it supports.
- **Distime project/compiler contract:** its convention that the first API path segment identifies a three-scalar feature ID; the relationship between Discord-facing command/subcommand option declarations and the corresponding SurrealDB API route parameters; feature-file ownership; tagged return envelopes consumed by the manifest compiler; and any cross-feature or runtime-registration checks that are not general SurrealQL semantics.
- **Runtime-provided values:** Distime populates additional values in the native $request.context object. First try to make these understandable to the upstream analyzer through ordinary SurrealQL declarations: named object types and/or small, pure, typed helper functions that accept the runtime context and return a statically described object. This could give authors useful completion and hover without a custom LSP implementation. Prototype it before deciding whether the helper is worth the extra authoring step.
- **Narrow Distime LSP integration:** only add an adapter or diagnostics for information that genuinely exists outside the SurrealQL source/analyzer, such as project layout or a compiler cross-file contract. Do not re-implement DEFINE API, typed route segments, $request, or user-defined function typing inside Distime.

The integration spike should:

1. Build the official crate against a pinned surrealql-tree-sitter grammar revision and the SurrealDB version Distime actually supports.
2. Open real Distime feature files and verify diagnostics, completions, hover, and route-parameter inference for DEFINE API and $request.params.
3. Define a typed projection/helper for the Distime-supplied $request.context fields and test whether upstream function/type analysis provides the expected completions and hover.
4. Check upstream analysis of the actual fn::distime::build::* helper declarations and their tagged return contracts. Keep compiler validation authoritative; LSP feedback is assistance, not a substitute for distime lint.
5. Reuse the upstream crate's language core in Distime's existing host where practical. Avoid running two competing language servers over the same documents and avoid keeping a handwritten general SurrealQL parser as a second source of truth.
6. Keep the current LSP until the replacement passes the real project/editor acceptance suite. Report any genuine upstream gaps with minimal fixtures and prefer fixing or extending the upstream SurrealQL layer over relabelling native SurrealDB semantics as Distime-specific.

This is a compatibility and integration investigation, not permission to delete the current LSP implementation immediately. The upstream project pins a separate grammar checkout and has its own dependency/runtime surface; pinning, SurrealDB-version compatibility, editor launch behavior, startup cost, and build reproducibility are all part of the evaluation.

### Application testing contract

SurrealQL is the first-party language for application tests as well as application source. New projects use top-level `tests/*.surql` scripts; tests are not executable features and are never installed as production APIs.

The simulator owns execution and isolation, while each script owns its scenario:

- Discover top-level scripts in lexical filename order. Ordering makes output deterministic; it does not create shared state or dependencies between files.
- Run each script against a fresh in-memory application database, using the same project inspection, migration, feature-source installation, and runtime path as an application.
- Execute the script's top-level SurrealQL first for scenario setup, then ask `fn::distime::test::next($ctx)` for each runtime action. Returning `NONE` ends the action sequence; a script may perform at most 32 actions.
- Finish with `fn::distime::test::assert($ctx)`. The hook must explicitly return `true`; an error or any other value fails the script.
- Support real Discord interaction routing (including component and modal custom-ID round trips), event handlers, jobs, database functions, and view rendering. Capture runtime results/errors, replies, outbound messages, Discord HTTP requests, and scheduled work.
- Intercept Discord HTTP by default. Scripts can queue ordered mock responses between steps; tests never contact Discord unless a separately designed integration target explicitly opts in.
- Install `fn::distime::assert::*` and `fn::distime::expect::*` only in the simulator database. These helpers are test infrastructure, not production standard-library functions.

Keep the simulator as an execution engine, not a second implementation of the application. It must exercise the real resolver, database engine, route handlers, component state, and runtime. Multi-step behavior belongs in one script; tests do not share a mutable database by default.

Legacy JSON fixture directories remain readable during migration, but new tests and scaffolds use SurrealQL scripts. Retire legacy fixture support only after real projects have had a clear migration path. The script contract and examples live in [SIMULATOR.md](SIMULATOR.md).

### Execution surfaces and deployment model

Distime has one application/compiler/runtime core and multiple possible ways to interact with it. Terminal, desktop, MCP, and headless operation are frontends or operating modes over the same underlying project model—not separate implementations.

- The terminal remains the primary development experience. Running `distime` without a subcommand opens the interactive home/TUI; named commands such as `distime test`, `distime database`, `distime explain`, and `distime run` remain discoverable, human-oriented operations.
- `distime mcp` is a legitimate first-class command for starting the MCP interface. It should expose the same supported Distime capabilities through a tool protocol, not reimplement project loading, tests, database access, or runtime behavior.
- A future desktop GUI is an optional frontend for project inspection and operation. It must reuse the existing core APIs and presentation-independent application services; it must not fork the compiler, test runner, migration engine, runtime, or project format.
- A Linux server/VPS runs Distime headlessly as a normal process or service (for example under systemd or a container). It does not need a desktop session, X11, Wayland, or a GUI installed.
- A desktop client may work locally or connect to a remote Distime host through a deliberately secured management channel. An SSH tunnel is a reasonable initial remote-access boundary; any later management API must provide authentication and authorization rather than exposing an unauthenticated control port.
- Do not build a remote-control server or desktop application before a concrete workflow needs it. Keep the core boundaries ready for frontends without creating infrastructure speculatively.

The product is human-first, not flag-first. Good defaults and interactive guidance should make ordinary work possible without memorizing switches. Flags remain useful for explicit automation and advanced operation, and structured output such as `--json` may remain available for editors, scripts, and integrations; it is an optional interface, not the normal human workflow or a prerequisite for CI. Prefer clear commands, useful output, stable exit codes, and composable subcommands over adding flags to every operation.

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

#### The story must earn the player's attention

The Lantern Guild must be compelling enough that someone might install Distime because they want to experience the story. It is not a feature tour with fantasy names, a quiz, or a linear guide disguised as a game. The narrative is a first-class product with its own creative quality bar: memorable characters, mysteries, escalating stakes, discoveries, hard decisions, earned consequences, satisfying routes, and endings that reflect what the player did. A player does not need to arrive already interested in programming or Discord application development; the story should give them a reason to care about the Guild first. The campaign then guides that interest into real application-building rather than offering a separate no-code game mode.

Technical learning should emerge from situations the player wants to solve. A character should not exist merely to explain a Distime feature, and a chapter should not stop being a story whenever an objective appears. The player should gradually become part of the community, form friendships, disagree with people they care about, make mistakes, help rebuild, and see the world respond. The cast are companions with lives and convictions of their own, not tutorial presenters.

The intended mechanism is **learning by building**. Lantern Guild is not a standalone game bundled beside the toolkit, nor a no-code path that lets the player avoid making an application. The narrative draws the player into a real community problem and gradually has them create the tools that solve it. The player should feel that they are helping the Guild; in doing so, they learn Distime and build a working project. This is the story's central teaching design, not an optional technical appendix. It must be welcoming to people who do not yet identify as programmers, but it should not conceal that meaningful progress involves creating, testing, and understanding a real application.

A shared author epilogue should follow every one of the six route outcomes. After the narrative resolution—successful or earned failure—the story should make a brief, direct address to the player in the creator's own voice. It should recognise the effort of learning, the real application work completed, and the progress made along the way. The epilogue must be available regardless of which ending was reached; a failure ending is a fictional consequence, not a verdict on the learner or their worth. Keep the message sincere and specific rather than generic praise, and do not make encouragement conditional on technical perfection.

Lantern Watch is the one deliberate first-party shareable system: Distime may distribute this curated official application for everyone to use and study. This does **not** authorize a generic system-sharing feature, arbitrary system exports, a user-submitted system marketplace, or a platform for publishing other people's applications. The exception is the single official Lantern Watch, not a new extensibility model.

#### World bible: the kingdom, its fall, and its rebuilding

The present village sits where a much larger history used to converge. It was once the center or heart of a kingdom: old roads, watchtowers, archives, outlying settlements, trade routes, battlefields, and political institutions should leave visible traces in the current landscape. The kingdom's history should have real scale and depth, including its growth from a small settlement, its rise, wars, alliances, internal conflicts, decline, collapse, and the lives of ordinary people who experienced those events.

The fall must have causes and consequences, not simply a vague ancient catastrophe. Different characters, factions, documents, and surviving places may preserve conflicting accounts. Some sources can be incomplete, biased, or deliberately misleading. The story bible must distinguish established canon, disputed accounts, unanswered mysteries, and facts the player can discover. Do not settle every historical question through a single exposition dump.

The present-day story is about more than restoring buildings. The player and their friends help a small community rebuild its institutions, relationships, roads, records, and future. The old kingdom may inspire the village, but restoring its old political order is not automatically the correct ending. Characters should disagree about what deserves to be recovered, what should remain buried, and what kind of community should be built instead. The player's decisions help determine what the rebuilt kingdom—or successor community—becomes.

Reveal lore through conversations, ruins, letters, records, artifacts, local traditions, journeys, discoveries, and consequences. Historical exposition should answer questions the player has begun to care about and create new questions; avoid front-loading a complete history lecture.

#### Character bible and relationships

Expand the cast beyond the minimum number needed to explain the current technical progression. The initial character-role seeds include:
- A welcoming community-builder who wants the Guild to become a home for people willing to contribute.
- A watchkeeper who values preparation, observation, and evidence, but may struggle with trust or over-caution.
- A chronicler who cares about preserving the kingdom's history and notices contradictions in official accounts.
- A practical builder who wants plans converted into functioning infrastructure and can become impatient with debate.
- A scout who connects the village to neighboring settlements and brings opportunities, rumors, and trouble.
- A skeptic who remembers the harm caused when people in power could observe others without accountability.

These are prompts for a richer cast, not final locked character names or a requirement to force one character into each role. Continue developing established characters such as Mira and Orin where appropriate. Every major character needs an independent motivation, worldview, strengths, flaws, relationships, personal stakes, a recognizable dialogue voice, and an arc that can change in response to events. Characters should sometimes disagree with the player and with each other for understandable reasons. Friendship, trust, disappointment, loyalty, and reconciliation should be earned through actions rather than awarded as shallow affinity points.

#### Routes, choices, and endings

Choices should be difficult because they involve competing values, incomplete information, loyalty, risk, and consequences—not because the game hides the correct answer or presents arbitrary good/bad buttons. Decisions may change character relationships, the player's reputation, faction standing, discoveries, available scenes, later dialogue, the shape of rebuilding, and the resulting Lantern Watch. Some branches may reconverge while preserving state; others should meaningfully diverge or close routes.

Failure and bad endings are valid parts of the game. They must be earned: the player should have had a fair opportunity to understand the stakes, relevant instructions, and acceptance conditions. A mistake may end a mission, damage trust, close a route, or contribute to a bad ending. Do not punish experimentation or a player for a Distime defect, Discord outage, unavailable external data, or another failure outside their control. A bad ending is a narrative result, not a broken save or damaged project; checkpoints, replay, and recoverable progress remain available.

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
- **Invitation Watch:** preserve invite-create/delete observations, reconcile permission-aware invite-use snapshots through the opt-in `discord.guild_invites.read` job capability, and compare point-in-time invite metadata with aggregate joins without claiming per-join attribution.
- **Incident Ledger:** correlate observations into a durable incident history without assuming guilt.
- **Watchtower:** expose operational state, ingestion gaps, retries, failures, and summaries to the people responsible for the Guild.

The Watch observes, records, correlates, explains, and notifies. It does not autonomously punish, ban, kick, timeout, moderate, revoke invitations, delete content, or rewrite Discord configuration. Discord remains the authority for native permissions and moderation controls. For example, Invitation Watch may identify an invitation that looks exposed or unusually active and recommend review; it must not silently revoke that invitation. Any later human-invoked operation must be explicit, transparent, and governed by Discord's own access controls—not an autonomous moderation policy hidden inside the Watch.

#### Observer-first philosophy and initial signals

The purpose of Lantern Watch is not to compete with Discord's moderation surfaces. It is to make the platform's existing signals more useful when viewed together and over time. The initial observer surfaces should demonstrate this:

- **Audit Chronicle:** consume available audit-log entries and related administrative signals, preserve source context, and make changes easier to investigate over time. It complements Discord's audit log; it does not claim to replace or become the canonical record.
- **AutoMod Observatory:** observe AutoMod configuration changes and execution events. Show which native rules are firing, identify repeated false-positive patterns, and surface possible gaps or bypass patterns as hypotheses for human review. Never replace AutoMod or silently change its rules.
- **Invitation Watch:** observe invite creation/deletion and aggregate member-join activity, then correlate those signals as hypotheses rather than proof. Discord has no invite-used Gateway event: `INVITE_CREATE` reports `uses = 0` at creation, and `INVITE_DELETE` reports only the invite's channel, guild (when supplied), and code. The events require `GUILD_INVITES` plus `MANAGE_CHANNELS` on the invite channel. A separate `GET /guilds/{guild.id}/invites` snapshot can return invite metadata; the endpoint requires `MANAGE_GUILD` or `VIEW_AUDIT_LOG`, while use metadata is included with `MANAGE_GUILD`. `GUILD_MEMBER_ADD` can supply a join signal only when the privileged `GUILD_MEMBERS` intent is enabled, and it does not identify which invite caused the join. The first slice stores minimal lifecycle evidence and aggregate join counts; it must not infer a specific invite from a nearby join. Snapshot refresh is implemented as a narrow, opt-in first-party job capability, `discord.guild_invites.read`; project SurrealQL still has no generic request/response HTTP helper. The host sanitizes the fixed guild-invites response, fingerprints codes, and preserves permission/metadata coverage rather than exposing raw invite material. Do not invent an invite-used event or expose invite codes as clickable links. Distinguish observed facts from a suspected leak; recommend review rather than automatically purging or revoking invitations. See the official [Gateway invite event fields](https://github.com/discord/discord-api-docs/blob/main/developers/events/gateway-events.mdx#L1010-L1043), [Invite Metadata](https://github.com/discord/discord-api-docs/blob/main/developers/resources/invite.mdx), and [Get Guild Invites](https://github.com/discord/discord-api-docs/blob/main/developers/resources/guild.mdx).
- **Incident Ledger:** correlate evidence from multiple observers into a durable timeline. Preserve provenance, timestamps, confidence, and unresolved questions. An incident record is an investigative aid, not a verdict that a person is guilty.
- **Watchtower:** provide the operational picture: event coverage, last successful observations, ingestion backlog, retries, deduplication, recoverable failures, job health, and known data gaps.

For Invitation Watch, keep three distinct data classes: lifecycle dispatches (create/delete), permissioned REST snapshots (current invite metadata/use counts), and member-join observations. Snapshots are not a continuous event history; member joins contain no invite code; any correlation across them is a time-window hypothesis, not attribution. A missing intent, permission, or snapshot refresh is an explicit coverage gap.

These are the first coherent surfaces, not an exhaustive list of every signal Distime may eventually support. Other useful Discord-provided signals—such as relevant channel, role, integration, webhook, membership, or scheduled-event changes—may be incorporated when they serve a concrete investigative or operational use case. Do not collect everything merely because it is available.

An observer must preserve the distinction between:
- **Observed fact:** data directly supplied by Discord or retrieved through an available Discord API.
- **Correlation:** multiple observations that appear related under an explicit rule.
- **Hypothesis:** a possible explanation, such as a raid pattern, false-positive cluster, or leaked invitation.
- **Human decision:** what a server owner or moderator chooses to do next.

The Watch must never silently turn a correlation or hypothesis into an accusation or automated punishment.

#### Observer reliability contract

The Watch is the demanding reference application for Distime's reliability. Its internal correctness must be held to a very high bar, while external limits must be represented honestly. It cannot guarantee receipt of an event Discord never delivered, access to data the application is not permitted to see, or uninterrupted availability of Discord or the database.

For signals that the application is entitled to receive, the intended guarantees are:

1. **Durable intake:** persist an accepted observation before treating downstream processing as complete. A process crash must not turn acknowledged internal work into an invisible loss.
2. **Idempotent processing:** duplicate deliveries and retries must not create duplicate evidence, duplicate incidents, or duplicate external effects.
3. **Explicit delivery semantics:** prefer durable at-least-once processing with idempotent effects over an unprovable exactly-once claim.
4. **Recoverable failure:** transient failures use bounded retry behavior; exhausted work remains inspectable and recoverable rather than disappearing.
5. **Session continuity and honest gaps:** resume a Gateway session when Discord permits it. If a session cannot be resumed, record the possible observation gap and reconcile only through Discord APIs or snapshots that actually support it. Never claim complete history when coverage is unknown.
6. **Truthful capability and health reporting:** missing intents, missing Discord permissions, unavailable endpoints, rate limits, Gateway disconnects, database failures, and processing backlogs must be distinguishable. A system with missing coverage is degraded, not healthy.
7. **Evidence provenance:** retain the source, source timestamp when available, receive/process timestamps, relevant identifiers, and the reasoning behind correlations. Preserve uncertainty instead of manufacturing certainty from incomplete data.
8. **Data minimization:** collect and retain only the information needed for the observer's stated purpose. Do not expand into indiscriminate message surveillance or store sensitive payloads merely because an event makes them available.

The reliability contract applies to every successful story route and to the one official assembled Watch. Every successful ending produces the same complete 23-file baseline; no story choice can remove an observer surface or weaken durable intake, deduplication, idempotency, recovery, provenance, or truthful health reporting. The route changes the Guild's story and what its people choose to remember, not which parts of the operator's application are safe to run.

#### The Watch as Distime's capstone and reference application

Lantern Watch should exercise Distime's actual application model rather than simulate it in story-specific code:
- **Events** receive and normalize Discord-provided observations.
- **Migrations and database functions** preserve the evidence model, indexes, correlations, and durable processing state.
- **Commands** let an operator inspect observations, investigate an incident, and review system health.
- **Views** present timelines, AutoMod trends, invitation activity, and the overall Watchtower.
- **Jobs** perform appropriate reconciliation, scheduled summaries, retention work, and operational checks.
- **API routes, transactions, and durable effects** connect these features with explicit contracts and recoverable side effects.

The story's capstone must be a respectable application that someone could keep running in a real Discord guild after finishing the story. Do not add a Distime feature to the Watch solely to claim coverage; each capability must serve an actual observer need. Conversely, do not keep the Watch artificially small if a real use case exercises an important Distime capability.

#### Story consequences and replay

The story uses branches to create different memories, relationships, evidence, and endings. It does **not** use story choices to assemble different application modules in this iteration. Every successful ending yields the same complete, reliable Lantern Watch through the fixed 23-file first-party allowlist. This is deliberate: the player should never finish a successful route with a weaker or incomplete operator application.

The current narrative consequence map is:

| Choice or state | Remembered consequence |
| --- | --- |
| `met_mira` or `met_orin` | The first-light scene remembers whether the player entered the hall or climbed the tower first. |
| `joined_watch` or `visited_market` | The first shared record acknowledges the player's first approach to the Guild's observer work. |
| `marketplace_open` | The Town Watch recalls that the Guild now has a public board for useful notices. |
| `opened_carefully` | The post-festival road journey remembers that the Guild completed its available readiness checks before opening. |
| `trusted_mira` or `helped_orin` | The final council recognises the early bond; Mira or Orin may name the player their best friend. |
| `preserved_morrowfen_testimony` and `preserved_bellharbor_cargo` | The final council acknowledges consent boundaries around testimony and private merchant records. |
| `heard_kestrel_song` or `kept_kestrel_song_local` | The final council either preserves the shared verses as attributed testimony or respects Kestrel's decision to keep them local. |
| `began_with_public_trail` or `began_with_privacy_boundary` | Chapter 13 remembers whether the Invitation Watch investigation began with public evidence or with data-minimisation boundaries. |
| `began_with_provenance` or `began_with_hypothesis` | The Incident Ledger carries the distinction between starting from source records and starting from the question under investigation. |
| `watchtower_focused_inbox` or `watchtower_focused_outbox` | The Watchtower scenes remember whether the player began with incoming receipts or outgoing promises. |
| Final council choice | The ending determines whether the valley adopts an open provisional chronicle, a community-held quiet archive, or a compact of many independently maintained lights. |

These consequences should remain legible in later narration and dialogue. Branches may reconverge when the Guild needs to act together, but meaningful state must not disappear at convergence. Choices that are primarily personal, historical, or ethical do not need to unlock a technical feature to matter.

Replay preserves previous runs and creates a fresh run at the current story revision. Players can explore alternative narrative routes and endings without merging, overwriting, or mutating an existing application. The assembler is intentionally not a route-variant exporter: it assembles the same complete Watch from any successful ending.

Route-specific Watch modules, component-unlock collections, and cross-run application composition are **deferred product ideas**, not requirements for closing this story initiative. Reconsider them only with a concrete server-owner use case and a design that remains simpler than keeping one dependable first-party application. Do not leave the current story PR open waiting for a general variation/marketplace framework.

#### Objectives, independent tasks, and earned failure

Not every objective should be a step-by-step tutorial. Some objectives should state the Guild's need, provide the available tools and constraints, and ask the player to devise and verify a solution independently. This is where the story checks whether the player can apply what they have learned.

- State the objective's expected outcome and acceptance conditions clearly, even when the implementation path is open-ended.
- Allow optional hints or escalating guidance without making every task a recipe.
- A missed requirement may cause a failed round, close a route, damage a relationship, or contribute to a bad ending when that consequence was established and the player had a fair opportunity to understand the requirement.
- Distinguish a player's implementation failure from an external or infrastructure failure. Discord outages, missing external data, database unavailability, or a Distime defect must result in a blocked/indeterminate/retryable objective—not a narrative punishment.
- Preserve checkpoints and recoverable project state. Bad endings may be emotionally or narratively consequential, but must not corrupt the player's project or make the story save irrecoverable.

#### Current implementation versus the target experience

The current bundled story has fourteen Markdown chapters, 59 graph scenes, 78 choices, and 20 project objectives at content revision 13. Its connected graph includes the opening Guild and evidence branches, the festival act finale, the Roads Remember investigation, AutoMod Observatory, Invitation Watch, Incident Ledger, and the Watchtower capstone. All 59 graph scenes are reachable across the currently authored flag states; the six reachable endings include three earned failure routes and three successful final resolutions after the Watchtower. The deterministic simulator checks graph/state coverage. The POSIX route-acceptance workflow goes further: it plays all six endings and every authored choice through the actual keyboard-driven TTY reader, verifies objectives and persisted state, and checks replay preservation. The shared creator epilogue is a post-ending TUI page outside the graph, shown after every outcome. Chapter 12's public-evidence and privacy-first investigation choices persist into Chapter 13's later case-opening scene rather than disappearing at branch convergence. Human review of prose, fairness, and emotional quality remains distinct from automated interaction coverage. Project-local `.distime/story/` stores playthrough state only; story content is shipped with Distime and is not copied or edited inside player projects. The beat-driven Ratatui reader provides chapter/scene progress, styled Markdown, dialogue panels, sequential reveal, scrolling, and choice navigation. The save validator now reconstructs recorded choices, flags, objective completion, and visited-scene history from the bundled graph before accepting a run.

The Observer system is the reason this dedicated story experience is being developed. The Lantern Guild is a substantial, entertaining branching story whose ultimate achievement is a real Lantern Watch application. The story should be compelling enough to be a reason to install Distime, but its defining promise is that narrative engagement leads into genuine application-building. After completing it, players should understand enough of Distime to build their own applications and stories inside their own servers. Do not describe the campaign as a standalone game that can be completed while bypassing its project work.

The Guild's history should have genuine scale beyond the present village: its rise from a small settlement into a kingdom, its wars and alliances, the reasons for its collapse, the surviving records and competing accounts, and the difficult work of rebuilding. Characters should have independent motivations and relationships, and the player's decisions should shape routes, relationships, world state, and the Watch they ultimately assemble. Reveal lore through people, places, discoveries, documents, and consequences rather than front-loading it as exposition.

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
"We weren't expecting anyone today. But perhaps that's exactly what we needed."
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
- Established the first Lantern Guild story bible, gave the initial eleven characters distinct identities, and added optional evidence investigations that preserve their consequences across scenes.
- Added the Audit Chronicle observer verifier and its source-provenance/replay checks; expanded the story through the post-festival road-history arc and the metadata-only AutoMod Observatory.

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
- [x] Hardened validation for the legacy parameter declarations before accepting route templates as the single handler-input schema; the route-as-schema migration below supersedes those duplicate definitions.
- [x] Enforce exact tagged feature-declaration envelopes, strict event/job metadata fields, and Discord channel snowflake validation. Job input values remain defined by typed API path segments; no separate job params schema is accepted.
- [ ] Audit declaration helpers and typed contracts across commands, views, events, and jobs for consistency.
- [ ] Ensure manifest loading, route resolution, compiler output, runtime registration, and diagnostics agree on one source of truth.
- [ ] Verify that every invalid declaration fails early with a precise source location and useful explanation.
- [ ] Keep overview, graph, disasm, and explain aligned with the real resolved project model.
- [ ] Identify missing DTM diagnostic coverage and add explanations for common failures.
- [ ] Keep generated artifacts deterministic and avoid rebuilding or rewriting unchanged outputs unnecessarily.
- [x] Retire the old `distime guide` reader/parser and make `distime story` the single narrative CLI. Re-author the useful nine-chapter material inside the graph campaign instead of keeping a second linear guide surface.
- [x] Make typed API route templates the source of truth for command, view, and job handler parameters, with values available through SurrealDB's native `$request.params`.
- [x] Persist actual component route values in interaction state; remove the duplicate middleware parameter-schema mechanism.
- [x] Use one typed route-middleware configuration for acknowledgement, cooldown admission, and component/modal state lifecycle; keep SurrealDB's native API middleware as its own database extension point.
- [x] Introduce the `build::*` feature/component builders and `transform::*` object transformers, keeping raw object authoring and compiler validation intact.
- [x] Keep pure response constructors request-independent; handlers and any helper that needs request metadata use native `$request.params`, `$request.body`, and `$request.context`.
- [ ] Review the standard library for small, broadly useful utilities; improve existing pagination before adding competing helpers.

**Why:** Users should be able to build a bot against a stable core while Distime continues evolving. The compiler and runtime must agree on what a feature means.

### Phase D — Build the first-party Lantern Guild story and Lantern Watch

**Goal:** Build a genuinely entertaining, substantial branching adventure whose narrative consequences lead to a useful, reliable observer application. Treat the story system and Lantern Watch as major Distime products, not as a disposable tutorial or example bot.

- [x] Prototype the original nine-chapter progression as a connected, simulated graph with meaningful opening branches and project-backed objective descriptors.
- [x] Keep the old `distime guide` reader and its Markdown quiz parser retired.
- [x] Add project-backed objective checks for migration files, resolved commands, views, Gateway events, jobs, and whole-project resolution.
- [x] Keep the Watchhouse's core boundary explicit: observe and explain evidence; do not implement a Distime-owned moderation or permission system.
- [x] Replace the transitional JSON `Campaign` document with one typed `Story` definition parsed from bundled Markdown chapter files.
- [x] Remove the `campaigns/` content directory and `.distime/story/campaigns/lantern-guild.json` seeding/editing workflow; keep only active/run save state under `.distime/story/`.
- [x] Define and test the constrained `:::` grammar for scenes, dialogue, choices, conditions, objective checkpoints, and progressive hints. Reject malformed nesting, unknown attributes, duplicate IDs, invalid targets, and unknown character references with chapter/line diagnostics.
- [x] Organize the nine original story chapters as Markdown files, allowing multiple scenes and branching inside a chapter while preserving stable scene/choice IDs.
- [x] Introduce typed narration/dialogue beats and a character catalogue; do not flatten authored dialogue into anonymous paragraph text.
- [x] Build a dedicated, responsive Ratatui story display with Markdown-aware text, dialogue panels, beat progression, scrolling, chapter progress, choices, and a plain-text fallback.
- [x] Replace campaign-specific tests with chapter parser tests, stable-ID/continuity tests, graph simulation tests, save compatibility tests, and full story-content validation. The exact PR #34 head passed the full workspace suite and story acceptance workflow.
- [x] Add a CI smoke test that scaffolds a fresh project, begins and resumes the story through a real POSIX pseudo-terminal, and verifies the persisted run through `distime story status`.
- [ ] Extend fresh-project end-to-end coverage through project objective verification, replay preservation, lint, and simulator checks.
- [x] Add and execute the full successful-path assembly integration test using the same behavioral fixtures as the Watch slices. PR #34 exact-head CI assembled a fresh Watch, re-verified its required objectives, independently resolved the output, linted it, ran doctor, and exercised its TTY flow. The fixed 23-file allowlist is six migrations, five events, five commands, five views, and two jobs; source secrets, databases, story saves, and unrelated files are not copied.
- [x] Run formatter, workspace tests, lint/doctor, and the POSIX TTY smoke flow inside the assembled output. PR #34 exact-head workflows #1091 and #1090 passed every gate on the same story commit; the assembled-project and fresh-project TTY smoke tests both passed.
- [ ] Add stronger objective adapters for behavior static compilation cannot prove, especially durable-effect idempotency, retry/recovery behavior, and event-processing outcomes.
- [x] Establish the initial story bible with the kingdom's rise, wars, collapse, surviving history, present-day settlements, character motivations, and unresolved mysteries; keep it updated as the playable story expands.
- [x] Give the initial eleven-character cast distinct names, motivations, flaws, relationships, and dialogue voices; continue developing their arcs and conflicts through later chapters.
- [x] Restructure the festival so it is an act finale, not an early positive ending before the main Lantern Watch arc. The rushed-festival failure remains an earned ending; all successful routes continue toward the complete Watch. Bumped the story content revision because an existing ending scene became a continuing act-transition scene.
- [ ] Expand the evidence-led investigation and post-festival road-history routes into deeper choices whose consequences persist across chapters, relationships, world state, and endings.
- [ ] Add a small journal/codex for discoveries, conflicting source accounts, important decisions, and character/faction developments when the authored story needs it. Do not build a generic RPG inventory, affinity-score, or quest framework; reveal lore through play rather than exposition dumps.
- [x] Add optional progressive objective hints with typed Markdown content, contiguous authoring levels, persisted per-run reveal progress, CLI reveal flow, and plain-text/Ratatui presentation.
- [x] Give objective verification explicit `NeedsWork`, `Blocked`, and `Verified` outcomes. Infrastructure, external dependencies, and Distime defects must never be scored as player mistakes; only `Verified` completes an objective. The CLI advances only on `Verified`, and verifier-side database probe/introspection failures remain blocked rather than masquerading as successful rejection checks.
- [ ] Design independent objectives with clear acceptance conditions and fair opportunities to learn; keep hints optional and increasingly specific rather than turning every objective into a recipe. Support earned failed rounds and bad endings without punishing external or Distime failures.
- [x] Record the story-first quality bar, kingdom-history and character-bible direction, and the authored narrative-consequence map for important route choices in `PLAN.md`.
- [x] Replace the speculative route-to-Watch variation matrix with authored narrative consequences: persistent investigation choices, later character/evidence callbacks, and three successful final resolutions. Keep one complete baseline Watch for every successful ending; do not introduce route-specific application compositions.
- [x] Make replay preserve previous playthroughs and create a fresh run at the current story revision. Replay exposes alternate narrative routes and endings; every successful run assembles the same complete baseline Watch. Cross-run Watch component collection is deferred, not part of this story's acceptance contract.
- [x] Implement `distime story assemble <directory>` as a safe, inspectable first-party Watch assembler. It requires the completed Watch route and every core objective, reconstructs the saved choice path, re-runs the real objective verifiers, copies only a fixed 23-file Watch allowlist, creates fresh config/database boundaries, rejects existing destinations, and resolves the output project before success.
- [x] Grow the Lantern Watch through real vertical slices: Audit Chronicle, AutoMod Observatory, Invitation Watch, Incident Ledger, and Watchtower. The Watchtower adds a five-minute durable-work sample, private operator report, explicit stale/missing states, and named coverage gaps.
- [x] Implement Audit Chronicle using the audit-log information Discord makes available; preserve source context and distinguish incomplete access from an empty history. The observer objective verifies the real event handler's source-backed, idempotent persistence.
- [x] Implement the metadata-only AutoMod execution observer using Discord's native signal; retain source provenance and idempotency without message content or a replacement moderation policy.
- [x] Implement the privacy-safe Invitation Watch: invite create/delete lifecycle observations, guild-scoped keyed fingerprints, aggregate member-join receipts, the opt-in permission-aware snapshot job, replay-safe persistence, and a bounded private report that displays snapshot access/metadata status and a thirty-minute freshness state without fingerprints.
- [x] Verify the Invitation Watch operator command and rendered view behaviourally: bounded newest-first rows, 24-hour aggregate joins, private projection, summary row, explicit Discord-native default permissions, and ephemeral defer.
- [x] Add the permission-aware invite-use snapshot host capability for GET /guilds/{guild.id}/invites. Jobs must opt into the one typed `discord.guild_invites.read` capability; the host returns only guild-scoped HMAC fingerprints and allowlisted metadata. Persist 15-minute snapshots for 30 days, distinguish available/metadata_partial/empty/permission_missing/guild_unavailable, mark samples older than 30 minutes as stale, keep missing counts unknown rather than zero, and never claim a complete use history.
- [ ] Grow Invitation Watch into a human-review aid for suspicious patterns and potentially exposed invitations; never revoke or purge automatically.
- [x] Implement Incident Ledger as a provenance-preserving correlation and investigation timeline, not an automated guilt or punishment engine. The schema and private operator command support opening cases, attaching source references, reviewing the timeline, and changing case status without copying observer payloads.
- [x] Build and behaviorally verify the Incident Ledger operator workflow: open cases, attach existing observer records by source reference, review the timeline, change case status, reject cross-guild access, preserve first-write assessments on duplicate links, and keep source payloads in their authoritative observer tables.
- [x] Add the Incident Ledger story chapter and a strict case/source-reference schema objective. The V5 schema separates case state from source links, scopes cases to their guild, constrains relationship/confidence labels, makes source references unique per case, and rejects raw event/member/invite data fields. The story verifier applies and probes the actual schema.
- [x] Add a typed, four-action /incident operator command (open/link/review/status) with Discord Manage Server default permissions and ephemeral defers, plus a provenance-only case timeline view. Its verifier executes all routes against synthetic observer records and checks duplicate/cross-guild behavior.
- [x] Implement Watchtower views and jobs for durable inbox/outbox/one-shot backlog, retries, dead letters, last-success timestamps, sample freshness, and known external data gaps. The sample job retains seven days of aggregate snapshots only; it does not expose payloads or last_error strings and cannot claim live Gateway or in-memory recurring-scheduler health.
- [ ] Exercise the real Distime feature surface in the capstone: Gateway events, migrations, database functions, API routes, commands, views, jobs, and durable effects, with each feature justified by an observer use case.
- [x] Let story choices influence later narration, relationships, investigation context, and the final community decision. Keep the assembled Watch identical and complete across all successful endings.
- [x] Treat every playable path and ending as an acceptance target; PR #34's real TTY acceptance selected all 78 authored choices and all six endings, verified objectives, preserved route state/replay, and passed the canonical Watch assembly/operator checks.
- [x] Keep the story engine, content/parser, project adapter, UI, simulation, and Watch assembly as logical module boundaries; the implemented modules preserve these responsibilities without introducing unnecessary new crates.

**Why:** The story is both Distime's audience bridge and its first-party reference application. It should teach by giving the player a reason to build useful systems, then prove that those systems work.

### Active development order

**Current initiative: Phase E — runtime and operational reliability.** PR #34 is merged. The Lantern Guild is now in a stable maintenance period; story work is limited to genuine defects, fairness issues, or material quality improvements, not feature expansion as a prerequisite to other work.

1. [x] Investigate and fence durable event inbox lease/claim ownership. PR #35 is merged at 65f15b8c3642dea8e200f1efe3090b8a81f0ab3e; exact-head CI passed the queue/TTY acceptance and Watch checks.
2. **In progress:** Harden outbox idempotency and ambiguous Discord delivery behavior without repeating already-committed application transactions.
3. Audit scheduled jobs and scheduler recovery: duplicate dispatch, retry state, overlap, missed runs, and shutdown.
4. Extend interaction lifecycle tests around click claims, cooldown admission, state expiry, transaction rollback, and failed response delivery while preserving the guarantees already established in PRs #28 and #29.
5. Correct the hot-reload watcher/source-layout mismatch and verify Gateway reconnect/resume, worker supervision, reload during work, and graceful shutdown.
6. Exercise database disconnect/reconnect, migrations, backup/restore, retention, and process locking in isolated environments.
7. Add honest operational status and fault-injection coverage for degraded Gateway, database, Discord permission/intent, queue, scheduler, and worker states.
8. After the critical runtime contracts are established, begin the official SurrealQL LSP integration spike and prototype project-owned R__ standard-library delivery as separate, reviewable work.
9. Keep the bounded codebase detox as a separate, behavior-preserving maintainability pass after reliability. It is not another architecture rewrite and must not be combined with semantic reliability changes.

The first concrete task is the event inbox claim/lease investigation. Do not start by changing lease duration or moving claims speculatively; establish the failure invariant, reproduce it under a saturated queue and reconciliation, and then choose the smallest safe design.

PR #34 was merged into main at merge commit cee94635e77a519c3055f9ff04c7428fd496b267. Its final PR-head commit was 0e2c18fb99ff1c2aa6c89e472711b1d0737faf0d; both PR workflow #1091 and push workflow #1090 passed. The route acceptance exercised all six endings and all 78 authored choices through the real TTY, including the shared creator epilogue. The same exact-head workflow passed formatting, Clippy, workspace tests, Watch assembly, lint, doctor, assembled-project TTY, and fresh-project TTY. Post-merge main CI is tracked separately and must also be allowed to finish.

### Story delivery record — PR #34

PR #34 — Build the Lantern Guild story and retire the legacy guide — is merged into main at cee94635e77a519c3055f9ff04c7428fd496b267. The final PR head was 0e2c18fb99ff1c2aa6c89e472711b1d0737faf0d.

The shipped story contains fourteen Markdown chapters, 59 graph scenes, 78 authored choices, 20 project objectives, and six reachable endings (three successful and three earned failures). A shared creator-authored epilogue appears after every ending. It distinguishes a fully verified Watch from an unfinished failure route and never treats fictional loss as a judgment of the learner.

Exact-head CI passed in both PR workflow #1091 and push workflow #1090. The successful acceptance included:

- Formatting, Clippy, and the full workspace test suite.
- Real keyboard-driven TTY walkthroughs selecting all six endings and all 78 authored choices.
- Objective verification, persisted route state, and replay preservation.
- Fresh Lantern Watch assembly, lint, doctor, and TTY execution inside the assembled project.
- A fresh-project interactive story TTY smoke test.

See PR #34, PR workflow #1091, and push workflow #1090 in the repository's GitHub history.

Automated route/assembly acceptance is not a substitute for continued human review of prose, fairness, and emotional quality. Those remain maintenance concerns rather than blockers to reopening or expanding the story now. Keep the campaign stable and fix material defects when they are found.

The post-merge push workflow on main (run #1092) is a separate validation of the merge commit. Do not confuse successful PR-head checks with the result of that post-merge run.

### Post-story codebase detox — separate from PR #34

The codebase deserves a deliberate maintainability pass after the story behavior is complete, but not a mass rewrite and not a line-count exercise.

- Review module responsibility, naming, stale/legacy concepts, duplicated logic, test discoverability, and crate boundaries.
- Split a large file only when a cohesive responsibility or dependency boundary is clear. Do not split files just because they are long.
- Start by auditing the story verifier, whose current concentration of objective adapters and tests makes it the clearest candidate for responsibility-based extraction. Review the Markdown content parser and TUI story presentation for cohesion, but do not assume either must be split.
- Prefer readable control flow and obvious ownership over clever abstractions. Remove obsolete compatibility paths only when their compatibility contract is understood and tested.
- Keep behavior changes out of a cleanup-only PR wherever possible. Preserve the exact behavior with focused tests before and after extraction.
- Do not combine this with performance or memory optimization.
- The current architecture is the accepted foundation. Detox means clearer ownership and navigation within it, not reopening the completed whole-project rewrite. First make the code easier to understand and safely change; optimize only against measured problems later.

### First-project readiness gate

Distime should feel like a good idea for a real server-owner project when the following are true together:

1. The developer-facing syntax and project model are stable enough to build against: declarations, typed routes, request contracts, diagnostics, migrations, and generated artifacts agree.
2. The Lantern Guild can be completed and its Watch can be assembled, independently resolved, inspected, and kept as a useful starting application.
3. Runtime behavior has documented, tested failure semantics for durable inbox processing, transactional outbox effects, scheduling, duplicate delivery, restart, reconnect, shutdown, and recovery. Do not promise exactly-once delivery where an external Discord response can be ambiguous; define honest at-least-once/idempotent behavior.
4. Operators can tell whether the project is ready and healthy, investigate failures, and safely maintain it. Review the usefulness of doctor/status/preflight plus backup/restore and upgrade/migration guidance rather than assuming command existence equals operational clarity.
5. Documentation and `distime explain` answer the questions that appear while building and operating an application. Examples should exercise real feature paths instead of introducing a parallel toy model.
6. The first real personal bot is built and operated through normal development, deployment, restart, and maintenance—not just compiled once in a clean test.

This is a practical readiness gate, not a demand for a giant framework or a promise of production guarantees that Discord cannot provide. The aim is to remove enough avoidable work and uncertainty that a server owner can confidently build and operate one useful guild application.

### Color and terminal presentation direction

The current Radix-derived color registry is useful as structured palette data, but terminal presentation and Discord application presentation are different design problems and should not be forced into one visual identity.

- The Distime CLI should default to the terminal's own colors and contrast rather than assuming that every terminal is dark or light. Prefer terminal-native defaults and semantic ANSI colors for ordinary output; explicit Distime themes can remain an opt-in customization.
- Application authors should have a first-party color vocabulary suitable for Discord surfaces and views: a considered set of brand, neutral, red, green, blue, yellow, orange, pink, and other useful families, with dark/light steps and readable foreground/background pairings.
- Expose application color helpers through the embedded Distime standard library so SurrealQL view authors can use them directly. Keep the color data/resolver shared with the manifest compiler where that is useful; do not turn the project manifest into an unrelated general-purpose color configuration language.
- Decide whether Radix remains an optional palette family or is replaced for application use after comparing actual Discord-context contrast and authoring ergonomics. Do not keep Radix as the CLI's defining appearance merely because it is already implemented.

### Phase E — Runtime and operational hardening

**Goal:** Prove the behavior of the long-running runtime during queue pressure, duplicate work, crashes, network failures, reloads, and maintenance. This is the active development phase and precedes codebase detox or feature expansion.

#### E1 — Durable event inbox and claim/lease ownership (first task)

The current implementation has a concrete invariant to investigate before changing it:

- queue_delivery atomically changes an eligible inbox row to running and sets a 60-second lease before it attempts to enqueue the work.
- The Event lane is bounded (capacity 16) and has one sequential worker. The durable reconciler scans every five seconds.
- A full/closed lane releases the row to pending without spending an attempt. The worker increments attempts and extends the lease only after it starts handling the event.
- The worker-side start, completion, and failure updates currently identify a claim by delivery ID plus state = running; there is no distinct claim-generation/owner token tying an update to the exact lease that produced that work item.

A delivery can therefore remain queued while its lease ages. Reconciliation may enqueue another copy after the lease expires. The current worker-side state check and sequential lane reduce some duplicate-execution risks, so this is a race hypothesis to reproduce and reason about, not a claim that duplicate handler execution has already been demonstrated. The absence of an ownership token also deserves scrutiny if more than one process can run the same application.

Before fixing it, add focused tests for:

- A delivery waiting behind a saturated Event lane for longer than its lease.
- Reconciliation while an earlier copy is still queued.
- Two workers/processes racing to claim or recover one delivery.
- Worker start, timeout, panic, transaction commit, failure persistence, and process crash at each relevant boundary.
- A stale worker attempting to extend, complete, or fail a newer claim.
- Queue backpressure proving that merely waiting or failing to enqueue does not consume an execution attempt.

Define the desired contract explicitly: one current owner per lease generation; attempts count handler starts; stale owners cannot mutate newer work; retries and dead letters are bounded; terminal payload scrubbing remains correct. Evaluate worker-start claiming, a durable claim-generation/token, and in-process queue deduplication as implementation options. Do not choose a lease duration increase as a substitute for ownership semantics.

#### E2 — Transactional outbox and external delivery

- [x] Make fn::distime::emit() idempotent for stable keys. Repeated/concurrent matching calls reuse one row; conflicting reuse is rejected, and replay must not reset delivery state. Regression tests cover concurrent duplicate calls, matching replay after delivery, and conflicting payload reuse.
- Test outbox worker claims, send failures, rate limits, timeouts, process crashes, and ambiguous Discord acknowledgements.
- Preserve the boundary that a committed application transaction is not rerun merely because Discord response delivery failed. Durable external effects belong in the outbox.
- State honestly which guarantees are at-least-once/idempotent and which outcomes remain ambiguous because Discord is external.

#### E3 — Jobs and scheduler

- Audit durable one-shot dispatch, duplicate scheduling, overlap, attempts, retry deadlines, dead letters, missed runs, restart recovery, and scheduler in-flight-key release.
- Test failures before handler start, during the handler, after transaction commit, and while persisting retry metadata.
- Specify recurring-job behavior separately from durable one-shot job behavior.
- Durable one-shot claims set `state = 'running'`, increment `attempts` when the handler starts, and advance a `claim_generation` under a 60-second lease. Handler completion and failure updates are fenced by that generation; the 30-second job watchdog leaves lease headroom.
- Startup and periodic reconciliation recover expired running claims. If retry metadata cannot be persisted, release only the in-process scheduler marker and let the durable lease expire; do not make the record pending without a recorded retry deadline.
- The twelfth started attempt is terminal. Recovery must dead-letter an exhausted expired claim rather than start attempt thirteen.
- Recurring cron occurrences remain process-local: missed ticks are skipped, while durable one-shots survive downtime and are reconciled.

#### E4 — Interaction lifecycle

- Extend tests for component/modal claims, use limits, expiry, duplicate interactions, handler errors, transaction rollback, and failed Discord delivery.
- Stateful interactions persist a receipt keyed by Discord interaction ID atomically with the use counter. Receipts are retained for seven days; a duplicate delivery cannot spend a second use.
- A non-conflict API transaction commit error is an unknown outcome, not a normal handler failure. Keep the interaction use claim reserved rather than compensating it and risking replay of committed work.
- Preserve the already-established admission-based cooldown semantics and transaction-based click/use claims from PRs #28 and #29; do not redo or weaken them.
- Verify acknowledgement/defer deadlines and ensure failed response delivery never makes committed application work executable again.
- Keep every lane's transaction-invocation budget shorter than its outer worker watchdog so timeout cancellation is awaited inside the transaction scope. Autocomplete must reserve explicit time for its choices callback.
- For command/component/modal routes without an explicit defer, enforce an absolute deadline derived from the interaction snowflake, reserve time for the initial Discord callback, and never let an outer worker timeout cancel an in-flight database transaction. Stateful click-claim compensation and ambiguous commit outcomes must be covered before declaring this complete.

#### E5 — Gateway, workers, hot reload, and graceful shutdown

- Test Gateway reconnect/resume and identify which in-memory state is restored, reset, or reconciled. Record an explicit observation gap when replay is unavailable; reconcile only through supported Discord APIs.
- [x] Fix the hot-reload watcher/source-layout mismatch: fingerprint SurrealQL feature sources in commands/, views/, events/, and jobs/, plus migrations; keep retired layouts observable so reload reports errors instead of silently retaining stale routes. Empty project snapshots remain fingerprintable so deleting the last feature source also triggers reload.
- Test worker panic/restart, repeated restart backoff, queue retention during supervisor replacement, and reload while work is queued or executing.
- Fence hot reload with a per-system generation barrier: active work holds a shared read guard through completion; reload holds the exclusive guard while changing database feature definitions and publishing the matching in-memory route state. Work that starts after publication must snapshot the new generation.
- Specify shutdown order: stop admission, then drain/cancel accepted work according to its durability contract, stop workers/reconcilers, and release resources. Test each boundary.

#### E6 — Database and operational recovery

- Exercise database disconnect/reconnect, process restarts, migration failures, backup/restore, and maintenance while work is pending or leased.
- Verify migration ledgers and transaction boundaries. Test process locking and prevent two runtimes from applying unsafe overlapping maintenance.
- Define retention for event inbox, outbox, and scheduled-work records. Never delete pending, leased, retryable, dead-letter evidence still required for operator action, or records needed for recovery without an explicit retention contract.
- Keep observer retention purpose-limited and avoid storing raw or sensitive payloads without a concrete need.

#### E7 — Status, coverage, provenance, and guarantees

- Make health/status reflect actual Gateway, worker, scheduler, queue, and database readiness rather than treating process liveness as application health.
- Expose per-signal coverage/capability so missing intents, Discord permissions, privileged-intent access, rate limits, and unavailable endpoints are not mistaken for an absence of activity.
- Preserve source provenance and distinguish source timestamps, receive times, processing times, correlations, and hypotheses.
- Document which guarantees are process-local, database-backed, Discord-dependent, or impossible to promise when the external platform does not deliver data.

#### Accepted direction — SurrealQL-native simulator test scripts

The proposal is now the accepted test format and is being implemented in the simulator.

- [x] Use top-level `tests/*.surql` scripts as the preferred format, discovered in lexical file-name order.
- [x] Isolate each script in a fresh in-memory application database while keeping multi-step interactions together inside one script.
- [x] Reuse the production project loader, migrations, feature sources, SurrealDB engine, and runtime invocation paths.
- [x] Provide simulator-only `fn::distime::test::next` and `fn::distime::test::assert` hooks plus `fn::distime::assert::*` / `fn::distime::expect::*` helpers.
- [x] Support interaction, event, job, function, and view steps, with ordered mock Discord responses and observable effect capture.
- [x] Prove a real select-menu round trip: render a view, use its generated custom ID in a Discord component interaction, and verify user and selected-value context in the handler.
- [ ] Add representative real-runtime regression coverage for modal submissions, error expectations, external-effect failures, and longer multi-step scenarios.
- [ ] Remove legacy JSON fixtures only after the migration path and real project usage justify doing so.

The first implementation is tracked in PR #60. Keep it a draft until formatting, Clippy, workspace tests, CLI acceptance, and cross-platform builds all pass on the exact latest head. The detailed script contract is in [SIMULATOR.md](SIMULATOR.md).

### Phase F — Simulation, fault injection, and testing quality

**Goal:** Make application behavior reproducible without requiring a live Discord bot for every test.

- [ ] Keep simulator fixtures aligned with the real feature-source parser, manifest resolver, and runtime execution path.
- [x] Make `distime new` create the top-level `tests/` directory used by SurrealQL scripts, not the legacy `tests/commands/` fixture layout.
- [ ] Ensure each test uses isolated application/database state and deterministic mock Discord responses.
- [ ] Cover commands, events, jobs, views, components, modals, and shared functions with representative fixtures.
- [ ] Test failure paths as carefully as success paths: invalid payloads, handler errors, transaction rollback, expired state, cooldown rejection, and Discord response errors.
- [ ] Exercise observer pipelines with duplicate, delayed, out-of-order, replayed, malformed, and unsupported events; verify evidence and external effects remain idempotent.
- [ ] Inject Gateway disconnects, failed resumes, database outages, rate limits, transient API failures, missing intents, and insufficient Discord-native access; verify honest gaps and degraded health.
- [ ] Test that correlations preserve provenance and uncertainty, and that suspected raids, AutoMod bypasses, false positives, or leaked invitations are never presented as proven facts without evidence.
- [x] Run end-to-end acceptance for the three successful narrative endings against the same canonical 23-file Watch, plus the earned failure endings and replay preservation. Exact-head PR #34 CI also exercised all six endings and every authored choice through the real TTY.
- [ ] Keep test receipts and diagnostics useful enough to explain what failed.
- [ ] Avoid a second simplified implementation of routing or declaration parsing inside the test harness.

**Why:** The test system should prove the behavior users actually run, not a parallel approximation.

### Phase G — Official SurrealQL language tooling and migration-delivered modules

**Goal:** Stop maintaining a parallel general SurrealQL language service and make reusable SurrealQL libraries—including the first-party standard library—ordinary, independently updatable project source.

#### G1 — Integrate the official SurrealQL language core

- [ ] Build a small in-process integration spike using the SurrealDB-maintained surrealql-language-server crate.
- [ ] Pin the official crate revision and its matching surrealql-tree-sitter grammar revision. Record the SurrealDB version compatibility matrix; do not assume an upstream release automatically matches Distime's supported engine.
- [ ] Test real Distime files for DEFINE API, typed path segments, $request.params, user-defined functions, custom types, and function return-type inference.
- [ ] Prototype a pure typed projection of Distime's runtime-provided $request.context into a named SurrealQL object type. Keep this helper only if upstream inference provides useful hover/completion without making every handler noisier.
- [ ] Make the project's actual migration/standard-library/schema definitions available to the upstream analyzer so it analyzes what the runtime will execute.
- [ ] Keep Distime's existing compiler/manifest validation authoritative for the feature-ID/path convention, Discord command-option-to-route mapping, tagged declaration envelopes, feature ownership, and cross-file application contracts.
- [ ] Reuse the official crate's language core in Distime's existing host where practical. Do not run two competing language servers over the same documents.
- [ ] Remove handwritten general SurrealQL parsing only after the official implementation passes the real project/editor acceptance suite. When an upstream feature is missing, produce a minimal reproducer and prefer an upstream fix or a narrow adapter over a second parser.

#### G2 — Distribute the standard library through repeatable migrations

- [ ] Extract a deterministic default standard-library source artifact from the current database/std/*.surql modules.
- [ ] Have distime new generate the stock source as a repeatable migration (proposed name: migrations/R__00_distime_std.surql).
- [ ] Add tests proving that a newly scaffolded project installs the exact generated source through the ordinary migration runner and that lint, doctor, simulator, and runtime all use the same project-owned source.
- [ ] Define independent standard-library release/version metadata and an explicit update workflow. Never silently overwrite locally modified standard-library source.
- [ ] Support user modules as additional R__*.surql files with deterministic ordering, namespaced functions/types, and ordinary migration validation. Keep sharing source-based; do not introduce a package marketplace or a new executable plugin system.
- [ ] Define the minimum Distime runtime ABI separately from optional helpers. A replacement standard library must satisfy the required compiler/runtime contracts or fail with a clear compatibility diagnostic.
- [ ] Design safe replacement and retirement behavior. Removing a repeatable file or omitting a definition does not remove the installed database object; explicit REMOVE/cleanup behavior is required.
- [ ] Preserve existing-project compatibility while migrating away from direct embedded database::stdlib::bootstrap. The embedded bootstrap must not silently reapply stock definitions over a project that intentionally replaced its standard library.
- [ ] Test stock installation, user extension, deliberate override, complete compatible replacement, update conflict, rollback, and removal/retirement behavior.

**Why:** SurrealQL already provides the module language and Distime already has repeatable migration semantics. Reuse that existing mechanism instead of building a second package system.

### Phase H — Release readiness and documentation

**Goal:** Decide what Distime can honestly promise before calling it production-ready.

- [ ] Define supported Rust/toolchain and SurrealDB versions.
- [ ] Document supported Discord interaction/event behavior and known platform limitations.
- [ ] Define compatibility rules for project format, declaration IDs, database schema, migrations, standard-library ABI, and generated artifacts.
- [ ] Review migration, backup, restore, and rollback procedures.
- [ ] Add end-to-end example projects that exercise the intended feature model.
- [ ] Document operational limits and guarantees, including single-guild scope and process-local state.
- [ ] Establish a release checklist and a policy for breaking changes while the project is still a prototype.

**Why:** Production readiness is a set of explicit, tested guarantees—not a label applied because the feature list is long.

The first-project readiness gate in Phase D is the practical go/no-go test for beginning and comfortably operating the first real personal bot. Do not use a growing feature list as a substitute for that evidence.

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
- A moderation-bot replacement for Discord's native AutoMod, audit history, permissions, or moderation controls.
- Autonomous punitive or destructive observer actions, including automatic bans, kicks, timeouts, invite revocation, or Discord configuration changes.
- Claims of complete event history when Discord access, Gateway delivery, session resumption, or external APIs cannot provide it.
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
| No Distime-owned permission/moderation system | Discord's native control plane is stronger and authoritative; a partial duplicate would drift and create a competing policy source | A concrete capability cannot be represented by Discord-native controls or explicit application code |
| Observer-first Lantern Watch | Turn Discord-provided signals into durable, correlated, explainable evidence instead of rebuilding moderation; keep humans responsible for decisions | A concrete observer use case requires an explicit, human-directed operation |
| Honest observer coverage | Gateway delivery, intents, native access, and external APIs impose limits; expose gaps instead of claiming complete history | Discord provides a stronger, documented delivery/reconciliation contract |
| One complete Watch for every successful ending | Keep the assembly contract predictable and ensure every successful player receives the same useful observer baseline; use narrative branches for different memories and endings | A concrete server-owner use case proves that curated application composition is worth the additional complexity |
| One useful Watch baseline per playthrough | A player should keep a respectable observer application after a single ending; replay adds curated enhancements and alternate views rather than withholding essential functionality | The baseline becomes too large to build or explain without compromising the story's pacing |
| Lantern Watch is the sole curated shareable system | Share one first-party application as a deliberate product reward without introducing generic sharing/export or marketplace infrastructure | Distime explicitly adopts a general system-sharing product direction |
| Single-guild product scope for now | Keep configuration, identity, and runtime model focused | Multi-guild becomes an explicit product requirement |
| distime explain is an authoritative reference | Strict systems need excellent diagnostics and explanations | Not expected; improve the library rather than removing it |
| Route templates define handler parameter names and types | Avoid repeating one input contract in the API route and a separate Distime schema | A concrete Discord/runtime limitation requires a small additional mapping |
| Repeatable migrations are the module distribution mechanism | Reuse ordinary SurrealQL source and the existing R__ content-change runner; avoid a second plugin/package system | Real module dependency or distribution needs cannot be expressed clearly through migration files |
| Native request object is the handler contract | Use $request.params, $request.body, and $request.context; avoid parallel input wrappers | A demonstrated SurrealDB limitation requires a narrow enrichment |
| No middleware parameter schema | Middleware is not a second definition of handler inputs; typed API paths own those inputs | Not expected; use route segments instead |
| Persist concrete component route values | Restore the route from actual state at click time; do not persist a duplicate schema | A real state-lifecycle constraint requires a different representation |
| One middleware authoring concept | Let SurrealDB's native pipeline define middleware while Distime handles acknowledgement and component lifecycle internally | A simpler native capability removes the lowering step |
| Build and transform are separate authoring operations | Keep object construction simple and make modifiers reusable across objects | A demonstrated authoring pattern makes the split confusing |
| One canonical Lantern Guild story, authored as Markdown chapters | Make the game memorable and pleasant to author; avoid a generic campaign platform and keep `:::` directives constrained to typed story controls | The product explicitly needs more than one official story |
| Server-owner-first product experience | Put framework complexity behind batteries-included defaults, clear diagnostics, and useful community outcomes; do not optimize for abstraction for its own sake | The default audience or one-guild product scope changes |
| New projects store generated database state under `.distime/data` | Keep Distime-managed state together while preserving `DATABASE` and config overrides; never silently migrate existing explicit paths | A concrete deployment or storage constraint justifies another default |
| Official SurrealQL language core with only a narrow Distime project adapter | SurrealDB owns DEFINE API, typed route segments, $request.params/body/context, SurrealQL declarations, functions, and ordinary language semantics; Distime owns its feature-ID convention, Discord-to-route cross-checks, tagged application ABI, and project-level contracts | A pinned upstream integration spike proves a genuinely unsupported contract needs a narrow extension |
| Objective verification has NeedsWork, Blocked, and Verified outcomes | Do not punish players for Distime defects, external dependencies, or infrastructure failures; only a verified acceptance check advances the story | Verification semantics or objective contracts change |
| Invitation Watch treats lifecycle events, REST snapshots, and joins as separate evidence | Do not invent an invite-used Gateway event or attribute a join to a specific invite without evidence; snapshot access needs narrow first-party REST support | Discord adds a documented invite attribution signal or Distime gains a permission-aware snapshot capability |
| Top-level `tests/*.surql` scripts are the preferred test format | Keep tests in the same language and real execution path as the application while isolating every file and intercepting external effects by default | A demonstrated test-authoring or execution limitation justifies a narrowly scoped alternative |
| One Distime core, multiple frontends | Terminal/TUI, MCP, a future desktop GUI, and headless service operation should share project loading, compilation, database, and runtime behavior | A concrete frontend requirement proves a small adapter or host service is necessary |
| Human-first command surface; flags are secondary | Server owners should discover and complete ordinary work through clear commands and interactive defaults; flags and structured output support automation | A concrete automation or integration use case requires an additional stable interface |
| Headless deployment is a first-class operating mode | Linux servers must run the runtime without a graphical session; desktop interfaces are optional clients, not server dependencies | A real deployment constraint requires another service boundary |
| Invitation Watch operator output is behaviourally verified | Do not award the operator objectives for declarations alone; execute the command and real renderer against private sentinel data | The command is proven private, bounded, correctly aggregated, and ephemerally deferred |

## 10. How to maintain this file

- Treat **Current architecture and contracts** as accepted behavior.
- Treat **Roadmap** as ordered work, not a fixed release schedule.
- Treat **Feature ideas backlog** as unapproved until promoted.
- Treat **Explicit non-goals** as active constraints.
- When a decision changes, update the decision log and affected architecture section in the same PR as the implementation.
- Do not leave completed items marked as pending. Record important completed work in section 4 and keep the next actionable items at the top of section 5.


The Watchtower samples durable work every five minutes and prunes its own aggregate samples after seven days. It reads event inbox counts by application, one-shot schedule counts by application, and application-wide outbox counts. It does not expose payloads or internal error strings. A snapshot older than fifteen minutes is stale; no prior sample is unknown, not zero. Live Gateway connectivity, Discord intent/permission delivery, and recurring scheduler next-run state remain explicit coverage gaps.

The first Invitation Watch implementation removes raw invite codes at Gateway ingestion and supplies a guild-scoped HMAC-SHA256 fingerprint before durable inbox persistence. Terminal inbox receipts discard their original Gateway payload after success, intentional skip, or dead-letter transition; retryable receipts retain only the sanitised payload required for retry. This reduces durable retention of member-join identity but does not change the event's transient in-memory contents.
