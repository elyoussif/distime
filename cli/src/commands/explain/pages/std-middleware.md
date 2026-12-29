# Middleware

Distime has one author-facing route-middleware configuration, aligned with the feature that owns the route. Build it with `fn::distime::build::middleware({ ... })` and attach it to a command, executable subcommand, interactive component, or modal.

## Route middleware fields

- `defer`: the initial Discord acknowledgement. Supported values are `ephemeral`, `public`, and, for message components only, `update`.
- `cooldown`: an in-memory admission policy with `mode` (`user`, `channel`, or `guild`) and positive `time` in seconds.
- `limit`: the maximum number of successful uses of a component/modal state.
- `ttl`: the component/modal state lifetime in seconds.

Commands and executable subcommands support ephemeral/public defer and cooldown. They cannot use update defer, limit, or TTL. A command group cannot own middleware; put it on each executable subcommand.

Interactive components support update defer, cooldown, limit, and TTL. Modal submissions support ephemeral/public defer, cooldown, limit, and TTL, but reject update defer because a modal may have been opened from a command rather than a message component. A regular view is a layout and cannot own middleware at its root; attach the config to each interactive component. A modal can own middleware on its modal declaration.

~~~surql
RETURN fn::distime::build::command({
    id: "bal",
    description: "View your balance",
    middleware: fn::distime::build::middleware({
        defer: "ephemeral",
        cooldown: { mode: "user", time: 5 }
    }),
    options: []
});
~~~

~~~surql
{
    type: "button",
    style: "primary",
    label: "Refresh",
    id: "rfr",
    middleware: fn::distime::build::middleware({
        defer: "update",
        limit: 1,
        ttl: 3600
    })
}
~~~

Middleware is one typed declaration value. Distime lowers its fields into the runtime phase where they belong: initial acknowledgement before route work, cooldown admission around API invocation, and state expiry/use limits when component/modal state is created and consumed. These phases are implementation details, not separate authoring systems.

## Lifecycle guarantees

For an executable interaction route, Distime:

1. Resolves the declared route and sends its configured Discord acknowledgement before database lookups or API evaluation.
2. Validates component/modal state and expiry.
3. Atomically admits or rejects the configured cooldown.
4. Atomically claims a limited component/modal use.
5. Invokes the API in a database transaction.
6. Uses the Distime response verdict to commit or roll back, independent of HTTP status.
7. Delivers the Discord response.

Cooldowns are admission-based: an admitted attempt starts the cooldown even if the handler later fails. Component/modal limits are transaction-based: committed work consumes a use, while rolled-back or failed invocations release it. Once the API transaction commits, a later Discord response-delivery failure does not restore the use.

Route cooldowns are held in the runtime's in-memory cooldown map. They are not a durable cross-process policy. When a policy must participate in the database transaction or be shared durably, use SurrealDB's native API middleware.

## SurrealDB API middleware

SurrealDB's native `DEFINE API ... MIDDLEWARE` clause remains available for database middleware that belongs inside the API transaction, such as audit and durable idempotency:

~~~surql
DEFINE API OVERWRITE "/aud"
    FOR post
    MIDDLEWARE fn::distime::audit()
    PERMISSIONS NONE
    THEN {
        fn::distime::none();
    };
~~~

These functions receive the native API request object and the next handler. Read identity and routing metadata from `$request.context`, route values from `$request.params`, and payload data from `$request.body`. For example, the durable cooldown helper uses `$request.context.user_id`; it does not expect a context wrapper inside the body.

This native clause is SurrealDB's own middleware extension point. It does not create another Distime route-middleware configuration.

## Authorization

Neither route middleware nor database middleware is an authorization system. Distime does not interpret roles, member permissions, or ownership as application access policy. Use Discord-native controls where an action needs to be restricted.

See `distime explain api`, `distime explain std declare`, and `distime explain DTM-2024`.
