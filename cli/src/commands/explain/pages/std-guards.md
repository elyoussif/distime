# Guard and middleware helpers

The standard library includes API middleware for common authorization and request-shaping rules. A guard either calls the next middleware/handler or returns a Distime denial envelope.

## Permission and role checks

- permissions_any(bits) allows a request when at least one requested permission bit is present.
- permissions_all(bits) requires every requested bit.
- permissions(bits) is a compatibility alias for permissions_any.
- roles_any(ids) requires at least one matching role.
- roles_all(ids) requires every listed role.
- roles(ids) is a compatibility alias for roles_any.

Permission bitfields are passed as strings because Discord serializes them that way. Do not confuse the any-bit and all-bits variants.

## Ownership, cooldown, and one-time use

owner_only() compares the actor in the request context with an explicit owner in ctx.params.owner or ctx.options.owner. It fails closed if either value is missing.

cooldown(scope, window) supports user, channel, and guild scopes and stores expiry in the database. The requested scope must exist on the current route; for example, a DM interaction cannot use a guild-scoped cooldown.

once(key) uses a unique database index to reject a duplicate key. Its keys are permanent in the current implementation: there is no automatic expiry or cleanup. Choose keys that represent a one-time business operation, not a temporary rate limit.

Middleware definitions belong on the executable API route. See distime explain api and distime explain DTM-3001.
