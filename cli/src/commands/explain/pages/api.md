# SurrealDB APIs and feature sources

A Distime API is a SurrealDB API definition invoked inside the application's database transaction. It is the executable handler for a resolved Distime ID.

Each feature source is self-contained: it owns its helper functions, `DEFINE API OVERWRITE` statements, and one final typed declaration. The file name supplies the human-facing feature name; its declaration ID supplies global execution identity.

## Route convention

Every Distime API path begins with the required leading slash and the declaration ID. There are no feature-kind prefixes. Later path segments may be static or typed dynamic values:

~~~surql
DEFINE API OVERWRITE "/cmd/:what<string>/:when<string>"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $what = $request.params.what;
        LET $when = $request.params.when;
        fn::distime::reply({ content: "The request has been received." });
    };
~~~

Supported dynamic types are `string`, `int`, `float`, and `bool`. Names are unique, lowercase ASCII identifiers. Route values are validated and materialized before API invocation.

Typed API path segments, their conversion rules, and the native $request object are SurrealDB DEFINE API semantics. Distime does not define a second route language or own $request.params. Distime's additional contract is that the first path segment identifies its three-scalar feature ID and that Discord-facing command/subcommand options are checked against the native route parameters. The manifest/compiler performs those application-level cross-checks; the language service should obtain ordinary route/request intelligence from SurrealDB's SurrealQL tooling. See the [SurrealDB `DEFINE API` reference](https://surrealdb.com/docs/reference/query-language/statements/define/api) and the [SurrealQL `$request` parameter reference](https://surrealdb.com/docs/reference/query-language/language-primitives/parameters) for the authoritative route and request contracts.

The native request has body, headers, params, method, query, and context fields. Distime adds runtime context values such as the owning system/route identity and lifecycle metadata. A future typed helper or named SurrealQL object type may project those runtime-provided context values into a statically described object for editor completion and hover; it must not introduce a competing request wrapper.

## The route is the input schema

Typed route segments are the one source of truth for handler inputs. Do not define a duplicate input schema in command declarations, middleware, job declarations, or component state.

- Command/subcommand leaf options must match route segment names, compatible types, and requiredness. Discord values are materialized into the typed route.
- View components capture concrete route values from the rendered row. Distime persists those values in component state and restores them to `$request.params` on interaction. It does not persist another parameter schema.
- Job route segments receive concrete values when a one-shot job is scheduled. The `params` argument to `fn::distime::schedule` is a values object, not a schema. Recurring cron jobs have no invocation payload and cannot require route values.
- Gateway event fields remain in the event body, not in route segments.

## Native API request object

Handlers and native API middleware use SurrealDB's request contract:

- `$request.params`: route values materialized from typed segments.
- `$request.body`: the native payload wrapper. Gateway observers receive the event at `$request.body.event`; interaction handlers receive the original Discord interaction at `$request.body.interaction`.
- `$request.context`: runtime identity and lifecycle metadata, including `system`, `route`, `request_id`, `user_id`, `guild_id`, `channel_id`, roles, permission snapshots, and durable `delivery_id` where applicable. Modal submissions expose parsed text-input fields as `$request.context.fields`; autocomplete exposes the focused value as `$request.context.input`.

Distime does not merge these into `body.ctx`, `body.params`, `body.options`, or an `input.*` hierarchy.

## Commands

~~~surql
DEFINE API OVERWRITE "/bal"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "The guild ledger is open.",
            ephemeral: true
        });
    };

RETURN fn::distime::build::command({
    id: "bal",
    description: "View your guild balance",
    options: []
});
~~~

A command with no route values must not declare plain executable options. A render-only command may omit its API when its declaration includes a render target. Every executable API must accept POST and declare `PERMISSIONS NONE`.

## Gateway events

~~~surql
DEFINE API OVERWRITE "/evt"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::observe_message($request.body.event);
        fn::distime::none();
    };

RETURN fn::distime::build::event({
    id: "evt",
    ignore_bots: true,
    channels: ["12345678901234567"]
});
~~~

The event declaration uses `distime_event_declaration`. The manifest validates the Gateway event name from the file name and derives the required intents. Event API paths may contain a static suffix but cannot have typed dynamic segments: event payload fields are supplied in `$request.body.event`, not URL parameters. Durable deliveries expose Distime's receipt identity as `$request.context.delivery_id`; it is not a Discord event ID.

## Jobs

A job declaration contains only an ID and optional five-field UTC cron expression:

~~~surql
DEFINE API OVERWRITE "/job/:channel<string>"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::refresh_channel($request.params.channel);
        fn::distime::none();
    };

RETURN fn::distime::build::job({
    id: "job"
});
~~~

Use a static API route for recurring jobs. A one-shot job can take typed values at scheduling time:

~~~surql
fn::distime::schedule(
    "my-system",
    "daily-report",
    time::now() + 1h,
    { channel: "general" },
    "daily-report:2026-12-29"
);
~~~

The values object must match the job's typed route. There is no job parameter schema in the declaration.

## Middleware and response helpers

Use `fn::distime::build::middleware({ ... })` on the owning executable declaration or interactive component. It is the single Distime route-middleware configuration. Use SurrealDB's native `DEFINE API ... MIDDLEWARE` clause for database middleware such as transactional audit/idempotency. Both use the native request object.

Core response helpers such as `fn::distime::reply($payload)` and `fn::distime::render($view, $rows)` are pure response constructors; they do not require a request argument unless a helper actually needs request context.

## API COMMENT

API comments are human documentation only. A JSON object in an API comment is a compile error; Distime no longer reads execution policy from comments.

## Retired project layouts

The old `commands/*.json` and `views/*.json` manifests, root-level `events.json` and `jobs.json` trigger files, and separate `api/` tree are unsupported. There is no legacy fallback.

Move each command, view, event, or job into its matching folder as a self-contained `.surql` source. Keep helper functions, API definitions, and the final typed declaration together.

Run `distime lint` to validate migrations, feature sources, route templates, and invocation contracts. Use `distime disasm` and `distime overview` to inspect the resolved application.

Related: `distime explain execute`, `distime explain function`, and `distime explain DTM-2024`.
