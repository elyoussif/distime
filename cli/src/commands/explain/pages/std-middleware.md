# Operational middleware

Distime's standard library provides two durable middleware primitives. They shape request lifecycle behavior; they do not interpret Discord permissions, role membership, or moderation policy.

## Rate shaping

`fn::distime::rate::cooldown($scope: distime_cooldown_scope, $window: duration)` stores an expiry for the current route and selected subject. It supports user, channel, and guild scopes. The selected subject must exist in the request context; for example, a DM interaction cannot use a guild-scoped cooldown.

A cooldown is a rate-shaping and reliability primitive. It does not decide whether a user is authorized to invoke a feature.

## Idempotency

`fn::distime::idempotency::once($key: string)` inserts a durable key protected by a unique index. Its keys are permanent in the current implementation: there is no automatic expiry or cleanup. A duplicate key fails the middleware and rolls back the handler's database writes.

Use a stable key when a state transition must happen at most once. This is an execution-safety guarantee, not a user access-control check.

## Discord authorization belongs to Discord

Distime passes Discord context through to handlers as data. It does not interpret member permissions, role membership, or ownership as an application access-control policy. Use Discord-native controls where an action needs to be restricted.

These helpers are available as middleware on executable API routes. See `distime explain api` and `distime explain std audit`.
