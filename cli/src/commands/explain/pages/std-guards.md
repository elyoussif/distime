# Guard and middleware helpers

The standard library includes API middleware for authorization and request shaping. A guard either calls the next middleware/handler or returns a Distime denial envelope.

## Permission and role checks

| Helper | Behavior |
|---|---|
| permissions_any($bits: string) | Requires at least one requested permission bit. |
| permissions_all($bits: string) | Requires every requested permission bit. |
| permissions($bits: string) | Compatibility alias for permissions_any. |
| roles_any($ids: array<string>) | Requires at least one matching role. |
| roles_all($ids: array<string>) | Requires every listed role. |
| roles($ids: array<string>) | Compatibility alias for roles_any. |

Each API middleware function receives $req and $next before its configured arguments. Permission bitfields are passed as strings because Discord serializes them that way. Do not confuse the any-bit and all-bits variants.

## Ownership, cooldown, and one-time use

owner_only() compares the actor in the request context with an explicit owner in ctx.params.owner or ctx.options.owner. It fails closed if either value is missing.

cooldown($scope: distime_cooldown_scope, $window: duration) supports user, channel, and guild scopes and stores expiry in the database. The selected subject must exist on the current request; a DM interaction cannot use a guild-scoped cooldown.

once($key: string) inserts a durable key protected by a unique index. Its keys are permanent in the current implementation: there is no automatic expiry or cleanup. A duplicate key fails the middleware and rolls back the handler's database writes.

Middleware belongs on the executable API route. See distime explain api and distime explain std audit.
