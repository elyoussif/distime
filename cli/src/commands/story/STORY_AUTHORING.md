# Lantern Guild story authoring

The Lantern Guild is the one canonical story bundled with Distime. Its playable source is Markdown under:

- characters.md
- STORY_BIBLE.md
- chapters/

STORY_BIBLE.md is the continuity reference for canon, disputed historical accounts, open mysteries, character motivations, relationships, and route rules. It is not parsed into the game and does not replace the playable chapter text. When prose introduces a new historical claim or changes a character's motivation, update the bible and the affected scenes together.

The chapter files are compiled into the Distime binary. They are not copied into .distime/, and players do not maintain a mutable JSON story document. Project-local .distime/story/ contains only active/run saves.

## Chapter structure

Each chapter starts with one Markdown heading. A chapter may contain multiple scenes:

~~~md
# Chapter 01 — A Place to Gather

:::scene id=old-road title="The Road Beneath the Lantern"

The old king's road descends into a quiet valley.

:::dialogue speaker=mira mood=uncertain

We weren't expecting anyone today. Perhaps that's exactly what we needed.

:::

:::choice id=walk-to-the-hall target=the-guild-hall effect=set_flag:met_mira:true

Follow the lantern toward the Guild hall.

:::
:::
~~~

The scene block's final ::: closes the scene. Individual dialogue, condition, choice, and objective blocks use their own closing ::: before the scene closes.

## Supported control points

### :::scene

Required attributes:

- id: stable scene ID.
- title: display title, quoted when it contains spaces.
- ending=true: optional marker for an ending scene.

A non-ending scene must have at least one choice. An ending scene must have none. Scenes are graph nodes; chapters are editorial groupings and may contain multiple scenes.

### :::dialogue

Required: speaker, which must reference an ID in characters.md.

Optional: mood, a presentation hint; and when=flag:true|false, a story-state condition.

The body is Markdown and becomes a typed dialogue beat. The speaker is not inferred from prose.

### :::when

Required: flag and value=true|false.

The body is a conditional Markdown narration beat. The flag must be set by an authored choice effect somewhere in the story.

### :::choice

Required: id, target.

Optional: when=flag:true|false and effect=set_flag:flag:true|false.

The Markdown body becomes the player-facing choice label. Choice IDs are globally unique and stable; targets must name existing scenes.

Only registered effects are accepted. Do not add arbitrary expressions, file access, code evaluation, or general scripting to the authoring syntax.

### Objective check kinds

- `migration_file` can check that a migration exists, or apply it in an isolated database and verify a configured schema contract.
- `gateway_event` checks that an event declaration and API handler resolve.
- `observer_event` goes further: it installs the event handler, invokes a representative event twice, and verifies idempotent persistence and source provenance in the configured table.
- `observer_automod` installs an AutoMod Action Execution observer, passes the durable inbox receipt ID as `ctx.delivery_id`, invokes the handler twice with the same receipt, and verifies metadata-only persistence, idempotency, typed fields, and strict schema without message content.
- Command, view, and job checks confirm their resolved declarations and routes; they do not claim that live Discord delivery or external services have succeeded.
- The `observer_invites` check executes invite-create, invite-delete, and member-join project handlers against an isolated database; it enforces receipt idempotency and rejects raw invite/member identity fields, but does not verify live permissions or invite-use attribution.

### :::objective

Required: id, title, and kind. Additional config.* attributes are collected as string values in the opaque project-check configuration.

The body contains the player-facing objective instructions. A scene may contain at most one project objective, and each objective must be assigned to exactly one non-ending scene. When a feature needs several pieces of work, use separate connected scenes and explicit choices rather than stacking objectives in one scene. The project adapter interprets the check kind and verifies the actual project; the story engine does not infer success from a choice.

Verification produces one of three outcomes. `Verified` means the actual acceptance conditions passed and the story may advance. `NeedsWork` means the project was checked but does not yet satisfy those conditions; show the relevant diagnostic and keep the objective pending. `Blocked` means the verifier or an external dependency could not fairly perform the check; tell the player this is not their failure and allow retry. Only `Verified` is objective completion.

Optional `:::hint level=N` blocks may follow the objective block in the same scene. Levels must start at 1 and be contiguous in authored order. Hint bodies retain Markdown; players reveal them one at a time with `distime story hint`, and each reveal is saved with the current run. Keep early hints directional and later hints more concrete rather than repeating the entire objective.

## Character catalogue

characters.md uses one :::character block per character:

~~~md
:::character id=mira name="Mira Vale"
The Guild's keeper. Warm, perceptive, and determined to make the hall a place where people can rely on one another.
:::
~~~

Character IDs are stable references. Every dialogue speaker must exist in the catalogue. Names and descriptions are authored metadata; do not use display names as identity.

## Markdown and parser rules

- Narrative and dialogue bodies retain Markdown and are rendered by the presentation layer.
- Fenced code blocks using backticks or tildes are treated as ordinary Markdown; apparent ::: lines inside them are not control points.
- Control blocks cannot nest. Use a separate :::when around a passage or dialogue instead of nesting directives. Objective hints are sibling blocks placed after their objective, not nested inside it.
- Attributes use key=value. Values containing whitespace must be double-quoted. Inside quoted values, only quote and backslash escapes are supported.
- Duplicate attributes, unknown attributes, empty values, malformed quotes, missing required attributes, unknown directive names, and missing closing markers are errors.
- Parser diagnostics include the bundled source path and 1-based line number.
- Graph validation then checks cross-file identities, targets, flags, objectives, and reachability.

Run distime story validate to validate the bundled story and distime story simulate to inspect reachable paths and coverage. These commands validate the source shipped with the binary; they do not load a project-authored story.

## Authoring discipline

Keep stable scene, choice, character, and objective IDs. Prose, Markdown formatting, and dialogue presentation may change without changing identity. A structural change that makes existing saves unsafe requires an explicit STORY_CONTENT_VERSION bump and a documented replay/compatibility decision.

The Lantern Guild is one substantial story, not a generic campaign registry. Keep the grammar small and typed, let chapters remain pleasant Markdown to write, and keep application verification in the project adapter.


## Narrative quality bar

Author scenes as parts of a living story, not as steps in a technical workbook.

- Give each scene a narrative purpose: advance a relationship, reveal or complicate evidence, change the Guild's situation, put a meaningful decision in front of the player, or show a consequence.
- Give characters their own motives, limitations, voices, and stakes. Do not make dialogue a disguised API reference or a sequence of feature explanations.
- Introduce technical objectives only when a character or community need makes the work matter. State the in-world reason and the acceptance conditions clearly, then let the player choose an implementation.
- Make choices reflect competing values, risk, trust, incomplete information, or commitments. Avoid cosmetic branches that promise consequences but never affect later scenes, relationships, discoveries, or endings. All successful endings produce the same complete baseline Watch; do not imply that a narrative choice unlocks an application module unless the implementation actually does so.
- Reconverge branches when the community needs to move forward, but preserve state that should matter. A later scene should acknowledge important promises, disagreements, records, and relationships.
- Make failure earned and legible. The player must have had a fair chance to understand the stakes. A `Blocked` verifier result or external failure is never a narrative failure; it is a retryable interruption.
- Give successful endings emotional and thematic resolution. Completing the technical capstone is necessary, but it is not itself the ending's emotional payoff.

Write for people who enjoy games and interactive stories, including audiences familiar with films, series, manga, anime, and comics. Do not assume the player wants to become a Distime developer. The story can teach by doing without making the player read documentation as dialogue.

## Full-campaign authoring review

Before calling the campaign ready, review every reachable route in context rather than judging chapters independently. Check that:

1. Every scene has a purpose and every choice has understandable stakes.
2. All conditional passages and state-dependent choices can be reached under a documented route.
3. Character and settlement consequences persist across chapter boundaries and branch convergence.
4. The evidence mystery remains understandable while preserving legitimate uncertainty and conflicting accounts.
5. All successful routes reach a satisfying final council and yield the same complete baseline Lantern Watch.
6. Failure endings are earned, clearly signposted by prior stakes, safe to replay, and unrelated to blocked technical checks.
7. The player can understand the ending's emotional meaning even if they are not interested in the Distime implementation details.

Use `distime story validate` and `distime story simulate` for structural checks, but do not treat them as substitutes for actually playing every route and reading the resulting scenes.
