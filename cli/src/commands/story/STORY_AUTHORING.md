# Lantern Guild story authoring

The Lantern Guild is the one canonical story bundled with Distime. Its source is Markdown under:

```text
cli/src/commands/story/
  characters.md
  chapters/
    01-a-place-to-gather.md
    02-the-guild-ledger.md
    03-the-first-requests.md
    04-the-guilds-treasury.md
    05-the-marketplace.md
    06-the-town-watch.md
    07-the-adventurers-desk.md
    08-a-guild-that-remembers.md
    09-preparing-for-the-festival.md
```

These files are compiled into the Distime binary. They are not copied into `.distime/`, and players do not maintain a mutable JSON story document. Project-local `.distime/story/` contains only active/run saves.

## Chapter structure

Each chapter starts with one Markdown heading. A chapter may contain multiple scenes:

```md
# Chapter 01 — A Place to Gather

:::scene id=old-road title="The Road Beneath the Lantern"

The old king's road descends into a quiet valley.

:::dialogue speaker=mira mood=uncertain

"We weren't expecting anyone today. Perhaps that's exactly what we needed."

:::

:::choice id=walk-to-the-hall target=the-guild-hall effect=set_flag:met_mira:true

Follow the lantern toward the Guild hall.

:::
:::
```

The scene block's final `:::` closes the scene. Individual dialogue, condition, choice, and objective blocks use their own closing `:::` before the scene closes.

## Supported control points

### `:::scene`

Required attributes:

- `id`: stable scene ID.
- `title`: display title, quoted when it contains spaces.
- `ending=true`: optional marker for an ending scene.

A non-ending scene must have at least one choice. An ending scene must have none. Scenes are graph nodes; chapters are editorial groupings and may contain multiple scenes.

### `:::dialogue`

Required: `speaker`, which must reference an ID in `characters.md`.

Optional: `mood`, a presentation hint; and `when=flag:true|false`, a story-state condition.

The body is Markdown and becomes a typed dialogue beat. The speaker is not inferred from prose.

### `:::when`

Required: `flag` and `value=true|false`.

The body is a conditional Markdown narration beat. The flag must be set by an authored choice effect somewhere in the story.

### `:::choice`

Required: `id`, `target`.

Optional: `when=flag:true|false` and `effect=set_flag:flag:true|false`.

The Markdown body becomes the player-facing choice label. Choice IDs are globally unique and stable; targets must name existing scenes.

Only registered effects are accepted. Do not add arbitrary expressions, file access, code evaluation, or general scripting to the authoring syntax.

### `:::objective`

Required: `id`, `title`, and `kind`. Additional `config.*` attributes are collected as string values in the opaque project-check configuration.

The Markdown body contains the player-facing objective instructions. Each objective must be assigned to exactly one non-ending scene. The project adapter interprets the check kind and verifies the actual project; the story engine does not infer success from a choice.

## Character catalogue

`characters.md` uses one `:::character` block per character:

```md
:::character id=mira name="Mira"
The Guild's keeper. Warm, perceptive, and determined to make the hall a place where people can rely on one another.
:::
```

Character IDs are stable references. Every dialogue speaker must exist in the catalogue. Names and descriptions are authored metadata; do not use display names as identity.

## Markdown and parser rules

- Narrative and dialogue bodies retain Markdown and are rendered by the presentation layer.
- Fenced code blocks using backticks or tildes are treated as ordinary Markdown; apparent `:::` lines inside them are not control points.
- Control blocks cannot nest. Use a separate `:::when` around a passage or dialogue instead of nesting directives.
- Attributes use `key=value`. Values containing whitespace must be double-quoted. Inside quoted values, only quote and backslash escapes are supported.
- Duplicate attributes, unknown attributes, empty values, malformed quotes, missing required attributes, unknown directive names, and missing closing markers are errors.
- Parser diagnostics include the bundled source path and 1-based line number.
- Graph validation then checks cross-file identities, targets, flags, objectives, and reachability.

Run `distime story validate` to validate the bundled story and `distime story simulate` to inspect reachable paths and coverage. These commands validate the source shipped with the binary; they do not load a project-authored story.

## Authoring discipline

Keep stable scene, choice, character, and objective IDs. Prose, Markdown formatting, and dialogue presentation may change without changing identity. A structural change that makes existing saves unsafe requires an explicit `STORY_CONTENT_VERSION` bump and a documented replay/compatibility decision.

The Lantern Guild is one substantial story, not a generic campaign registry. Keep the grammar small and typed, let chapters remain pleasant Markdown to write, and keep application verification in the project adapter.
