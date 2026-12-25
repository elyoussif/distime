# SurrealDB APIs and feature sources

A Distime API is a SurrealDB API definition that the runtime invokes inside the application's single database transaction. It is the executable handler for a resolved Discord route.

In the unified project layout, an API is no longer separated from the resource it implements. A feature source contains its helper functions, its `DEFINE API OVERWRITE` statements, and one final typed declaration return value:

- `commands/balance.surql` returns `declare::command("balance", ...)`.
- `views/shop.surql` returns `declare::view("shop", ...)`.
- `events/message_create.surql` returns `declare::event("message_create", ...)`.
- `jobs/daily-report.surql` returns `declare::job("daily-report", ...)`.

The declaration's kind and identifier must match its folder and file name. Command and view specifications are checked by the same manifest validators used for Discord payloads. Event filters and job scheduling metadata are explicit typed inputs to the standard-library helpers.

## Route convention

The feature folder owns the route family:

- `commands/balance.surql` → `/commands/balance`
- `views/shop.surql` → `/components/<component-id>` and/or `/modals/<modal-id>`
- `events/message_create.surql` → `/events/message_create`
- `jobs/daily-report.surql` → `/jobs/daily-report`
- command autocomplete endpoints use `/autocomplete/<command>/<option>`

A command or view feature may define several related API endpoints in its one source file. An event or job feature defines exactly one endpoint at its conventional path.

## Invocation contract

Every executable Distime API route must accept POST and declare PERMISSIONS NONE. Distime invokes the API internally through the application's database transaction; it is not a public HTTP endpoint exposed to arbitrary callers.

~~~surql
DEFINE API OVERWRITE "/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "The guild ledger is open.",
            ephemeral: true
        });
    };

RETURN fn::distime::declare::command("balance", {
    description: "View your guild balance",
    options: []
});
~~~

OVERWRITE makes source installation repeatable. A route with no matching declaration or API definition is rejected during project resolution rather than silently becoming a no-op.

## Typed event declarations

Gateway observers declare their filters as a typed SurrealQL input instead of JSON hidden in API COMMENT:

~~~surql
DEFINE API OVERWRITE "/events/message_create"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::observe_message($request.body.event);
    };

RETURN fn::distime::declare::event("message_create", {
    ignore_bots: true,
    channels: ["12345678901234567"]
});
~~~

The input uses `distime_event_filters`. Its `channels` values use the `distime_snowflake` type. The manifest validates the Gateway event name and derives the required Gateway intents.

## Typed job declarations

Jobs declare their schedule and parameter schemas directly:

~~~surql
DEFINE API OVERWRITE "/jobs/daily-report"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::build_daily_report();
    };

RETURN fn::distime::declare::job("daily-report", {
    cron: "0 8 * * *",
    params: {
        channel: { type: "string", default: "general" }
    }
});
~~~

The input uses `distime_job_meta`. `cron` is typed as `option<distime_cron>`; Distime then validates the five-field expression and ensures recurring-job parameters have defaults. Use `cron: NONE` for a one-shot job.

## API COMMENT

COMMENT is documentation for Gateway event and job routes; their filters and schedules are not read from it. Command, component, and modal API COMMENT metadata may still carry interaction policy such as `defer`, `cooldown`, `limit`, `ttl`, and `params`.

## Retired project layouts

The old `commands/*.json` and `views/*.json` manifests, root-level `events.json` and `jobs.json` trigger files, and separate `api/` tree are no longer supported. Distime rejects them even when a project has no new feature sources; there is no legacy fallback.

Move each command, view, event, or job into its matching folder as a self-contained `.surql` source. Keep helper functions, API definitions, and the final typed declaration together in that file.

Run `distime lint` to validate migrations, feature sources, conventional route paths, and the invocation contract. Use `distime disasm` and `distime overview` to inspect the application's resolved routes.

Related: `distime explain execute`, `distime explain function`, and `distime explain DTM-2024`.
