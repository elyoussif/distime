# Lantern Guild campaign authoring

The story engine loads its campaign from:

```text
.distime/story/campaigns/lantern-guild.json
```

On first use, Distime copies the bundled campaign into this location. You can edit the JSON while Distime is running; the next `distime story` invocation loads and validates the file again. A malformed or incompatible file is never silently replaced.

## Versioning

- `format_version` identifies the JSON schema understood by the installed Distime binary. It is currently `2`; version-1 objective-check descriptors are migrated in memory when loaded.
- `version` identifies the campaign content. Increase it when a content change would make an existing save unsafe to resume.
- Scene IDs and choice IDs are stable save identities. Keep them stable when only changing prose or labels. Do not repurpose an old ID for a different decision.

## Scene structure

A scene has a stable `id`, a display `title`, ordered `paragraphs`, ordered `choices`, and an `ending` flag.

A paragraph may include a `when` condition. A choice may include a `when` condition and an `effect`. The current effect format is:

```json
{
  "kind": "set_flag",
  "flag": "helped_mira",
  "value": true
}
```

A condition uses the same flag and a required boolean value. Flags are produced only by choice effects, and the validator rejects a condition that references a flag no choice can set.

## Graph rules

`distime story validate` checks the campaign before play:

- Campaign, scene, and choice IDs must be stable slugs and unique.
- The start scene and every choice destination must exist.
- Every scene must be reachable from the start scene through choices that can actually be selected.
- Every scene must have narrative content.
- A non-ending scene must offer choices; an ending must not.
- Conditional flags must be set by at least one choice.
- Every reachable non-ending state must have at least one available choice.
- At least one ending must be reachable under the campaign's conditions.

The validator simulates reachable combinations of scene and active flags. It applies each choice's flag effect before exploring the destination, so it can find a dead end hidden behind a conditional choice even when the scene graph looks connected. Validation stops with a clear error if the campaign exceeds 100,000 reachable states; this keeps a pathological campaign from consuming unbounded validation time or memory.

Use `distime story simulate` to inspect this exploration before validating. The command reports reachable-state counts for every scene, the states where each choice is available or locked, reachable endings, and any trapped states. It also prints deterministic witness paths from the start scene. Add `--json` for the complete machine-readable report. The simulator uses breadth-first exploration in authored choice order and stops explicitly at the 100,000-state limit; it never returns a partial report as if exploration were complete.

Project objectives are treated as gates that may eventually pass during this structural simulation. The campaign validator does not pretend to know whether the project work is complete; `distime story verify` performs that external check at the objective scene.

For the engine's module boundaries, save invariants, test strategy, and extension rules, see [ENGINE.md](ENGINE.md).

## Project objectives

The optional top-level `objectives` array defines project work that must be verified before a linked scene can continue. Each objective has a stable `id`, a `title`, instructions for the player, and a typed check:

```json
{
  "id": "open-audit-listening-post",
  "title": "Open the audit listening post",
  "instructions": "Declare the guild audit log event route.",
  "check": {
    "kind": "gateway_event",
    "config": {
      "event": "guild_audit_log_entry_create"
    }
  }
}
```

A scene may refer to one objective with its optional `objective` field. Every objective must be assigned to exactly one non-ending scene. The engine rejects duplicate IDs, missing references, unassigned objectives, invalid check-kind identifiers, and non-object check configuration. Check kinds use lowercase identifier names and may contain underscores, for example `gateway_event`.

The engine treats `check.kind` and `check.config` as an opaque integration request. This separation is intentional: the story engine does not import Discord event names, Gateway intents, or the project manifest. The project-verification adapter owns the meanings of check kinds.

When a player reaches an objective scene, its choices remain locked until `distime story verify` succeeds. The command runs the same project inspection and feature-resolution pipeline used by `distime lint`, then the project adapter interprets the check.

The current project adapter supports these check kinds:

| Kind | Required config | What success establishes |
| --- | --- | --- |
| `project_valid` | `{}` | Project inspection succeeds, migrations apply to the validation database, and feature/API declarations resolve. |
| `migration_file` | `{ "path": "V1__guild_ledger.surql" }` | The relative `.surql` file exists inside `migrations/`; the shared pipeline also applies project migrations successfully. |
| `command` | `{ "id": "bal" }` | A resolved command route with the requested three-scalar Distime ID exists. |
| `view` | `{ "name": "marketplace" }` | The named view is present in the resolved project manifest. |
| `gateway_event` | `{ "event": "guild_audit_log_entry_create" }` | The requested typed Gateway event route resolves. |
| `job` | `{ "name": "daily-report" }` | The named scheduled-job declaration and API route resolve. |

All checks use the real project pipeline, not a mock declaration parser. The adapter validates required config fields and rejects migration paths that are absolute, contain parent-directory components, or do not end in `.surql`.

A project objective is intentionally not a runtime or Discord-configuration test. A successful command, view, or job check proves that its declaration resolves, not that its business logic is correct. A Gateway event check does not prove the Gateway is connected or that Discord will deliver the event; the audit-log objective still requires the bot to have `VIEW_AUDIT_LOG` in Discord. Distime derives the `GUILD_MODERATION` intent from the event declaration; it does not manage the bot's Discord permissions. The `project_valid` check also does not prove outbox delivery, retry safety, or exactly-once effects. Those guarantees need explicit tests against the actual execution path.

The completed-objective set is stored in the story save. Saves created before this field existed remain readable and start with no objectives marked complete.

Campaign format version 1 is accepted through a read-only in-memory migration: fields stored beside an objective check's `kind` are moved under `check.config`. The engine does not interpret those provider-specific fields during migration, and Distime does not rewrite your campaign file. Newly bundled objectives are not injected into an existing campaign; merge their objective definitions and scene references manually when adopting new content. The separate campaign `version` field continues to control whether an existing run is safe to resume.
