# Operational middleware

Distime's standard library provides two operational safeguards for API handlers. They shape request lifecycle behavior; they do not implement Discord authorization or moderation policy.

## Cooldowns

`cooldown($scope: distime_cooldown_scope, $window: duration)` supports user, channel, and guild scopes and stores expiry in the database. The selected subject must exist on the current request; a DM interaction cannot use a guild-scoped cooldown.

A cooldown is a reliability/rate-shaping primitive. It does not decide whether a user is allowed to invoke a feature based on their Discord permissions or roles.

## One-time use

`once($key: string)` inserts a durable key protected by a unique index. Its keys are permanent in the current implementation: there is no automatic expiry or cleanup. A duplicate key fails the middleware and rolls back the handler's database writes.

Use it when a state transition must be idempotent, not as a user authorization check.

## Discord authorization belongs to Discord

Distime passes Discord context through to handlers as data. It does not interpret member permissions, role membership, or ownership as an application access-control policy. Use Discord-native controls where an action needs to be restricted.

Middleware belongs on the executable API route. See `distime explain api` and `distime explain std audit`.
