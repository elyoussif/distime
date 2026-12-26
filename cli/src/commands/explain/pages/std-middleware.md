# Middleware

Distime has two middleware layers with different jobs.

## Distime-managed route middleware

Use `fn::distime::declare::middleware({ ... })` inside a command, executable subcommand, interactive component, or modal declaration. It configures behavior that Distime must apply around Discord interaction handling:

- `defer`: send the initial Discord acknowledgement before state lookups or execution.
- `cooldown`: apply an in-memory per-runtime cooldown scoped by user, channel, or guild. Guild scope is isolated per guild; in DMs, where no guild exists, it falls back to the interaction channel. If the required identity is missing, the route fails closed instead of sharing a placeholder `unknown` bucket. Each admitted attempt keeps the duration that was active when it started. A throttled background sweep prunes expired cooldown entries and component state from cooldown-enabled command and stateful-interaction traffic; admissions do not scan the map on every interaction.
- `limit`: maximum successful uses of a component/modal state.
- `ttl`: lifetime of component/modal state in seconds.
- `params`: named parameter schemas bound from component row/state values.

Commands and executable subcommands support `defer: "ephemeral"` or `defer: "public"`, plus `cooldown`. They cannot use `defer: "update"`; Discord's deferred message-update acknowledgement is for message-component interactions. A command group cannot own middleware; place it on each executable subcommand.

Interactive components can additionally use `defer: "update"`, `limit`, `ttl`, and `params`. Modal submissions support `defer: "ephemeral"` or `defer: "public"`, plus `limit`, `ttl`, and `params`, but reject `defer: "update"` because the modal may have been opened from a command rather than a message component. A regular view is a layout and cannot own middleware at its root; put it on each interactive component. A modal can own middleware on its modal declaration.

```surql
RETURN fn::distime::declare::command({
    id: "bal",
    description: "View your balance",
    middleware: fn::distime::declare::middleware({
        defer: "ephemeral",
        cooldown: { mode: "user", time: 5 }
    }),
    options: []
});
```

```surql
{
    type: "button",
    style: "primary",
    label: "Refresh",
    id: "rfr",
    middleware: fn::distime::declare::middleware({
        defer: "update",
        limit: 1,
        ttl: 3600,
        params: {
            page: { type: "integer", default: 1, min: 1 }
        }
    })
}
```

The helper takes a schema-checked `distime_middleware` object and returns a tagged declaration value. Distime validates the tag and all supported fields during project resolution. API COMMENT is documentation only; a JSON object comment is a compiler error.

### Interaction lifecycle guarantees

For an executable interaction route, the runtime follows this order:

1. Resolve the declared route and send its configured Discord acknowledgement before database lookups or API execution.
2. For components and modals, validate the state token and expiry.
3. Atomically admit or reject the route's cooldown bucket. A rejected interaction does not invoke the API.
4. For components and modals, atomically claim one use against the state's `limit`.
5. Invoke the API in a database transaction. The typed Distime response verdict decides commit or rollback; HTTP status alone does not.
6. Deliver the resulting Discord response.

Cooldowns are admission-based: an admitted attempt starts its cooldown even if the API later fails. Component/modal limits are transaction-based: committed work consumes the use, while rolled-back or failed invocations release it. Once the API transaction commits, a later Discord response-delivery failure does **not** restore the use; doing so could allow already-committed side effects to run again. A failed response is therefore a delivery failure, not a transaction rollback.

Route cooldowns are currently held in the runtime's in-memory cooldown map. They are not a durable, cross-process rate limit; use SurrealDB API middleware when the policy must participate in the database transaction or be shared durably.

## SurrealDB API middleware

Use SurrealDB's native `MIDDLEWARE` clause for composable database middleware. These functions receive the request and next handler, can run before/after the API body, and execute inside the same invocation transaction.

```surql
DEFINE API OVERWRITE "/aud"
    FOR post
    MIDDLEWARE fn::distime::audit()
    PERMISSIONS NONE
    THEN {
        fn::distime::none();
    };

RETURN fn::distime::declare::event({
    id: "aud",
    ignore_bots: false,
    channels: []
});
```

Distime's standard library includes:

- `fn::distime::audit()` records a transactional business audit row. The row commits or rolls back with the API invocation.
- `fn::distime::idempotency::once($key)` guards a state transition with a durable unique key.
- `fn::distime::rate::cooldown($scope, $window)` is a durable database cooldown primitive that can be composed into a custom API middleware chain.

These native middleware functions are independent of route middleware configuration. Use route middleware for Discord acknowledgement and component-state behavior; use API middleware for request/transaction behavior close to the database.

## Authorization

Neither layer is an authorization system. Distime does not interpret roles, member permissions, or ownership as application access-control policy. Use Discord-native controls where an action needs to be restricted.

See `distime explain api`, `distime explain std declare`, and `distime explain std audit`.
