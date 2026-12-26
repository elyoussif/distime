# SurrealDB APIs and feature sources

A Distime API is a SurrealDB API definition that the runtime invokes inside the application's single database transaction. It is the executable handler for a resolved Distime ID.

In the unified project layout, an API is no longer separated from the resource it implements. A feature source contains its helper functions, its `DEFINE API OVERWRITE` statements, and one final typed declaration return value:

- `commands/balance.surql` returns `declare::command({ id: ..., ... })`.
- `views/shop.surql` returns `declare::view({ id: ..., ... })`.
- `events/message_create.surql` returns `declare::event({ id: ..., ... })`.
- `jobs/daily-report.surql` returns `declare::job({ id: ..., ... })`.

The file name supplies the human-facing name; the declaration's ID supplies its global identity. Every ID is exactly three Unicode scalar values and is unique across the application.

## Route convention

Every Distime API path consists of the required leading slash followed by exactly one ID. There are no feature-kind prefixes:

- command and subcommand handlers: `/<command-id>` or `/<subcommand-id>`
- autocomplete handlers: `/<autocomplete-id>`
- component and modal handlers: `/<component-id>` or `/<modal-id>`
- event handlers: `/<event-id>`
- job handlers: `/<job-id>`

A command or view feature may define several related API endpoints in its one source file. An event or job feature defines exactly one endpoint whose ID matches the declaration.

## Invocation contract

Every executable Distime API route must accept POST and declare PERMISSIONS NONE. Distime invokes the API internally through the application's database transaction; it is not a public HTTP endpoint exposed to arbitrary callers.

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

RETURN fn::distime::declare::command({
    id: "bal",
    description: "View your guild balance",
    options: []
});
~~~

OVERWRITE makes source installation repeatable. A route with no matching declaration or API definition is rejected during project resolution rather than silently becoming a no-op.

## Typed event declarations

Gateway observers declare their filters as a typed SurrealQL input:

~~~surql
DEFINE API OVERWRITE "/evt"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::observe_message($request.body.event);
    };

RETURN fn::distime::declare::event({
    id: "evt",
    ignore_bots: true,
    channels: ["12345678901234567"]
});
~~~

The input uses `distime_event_declaration`. Its `channels` values use the `distime_snowflake` type. The manifest validates the Gateway event name from the file name and derives the required Gateway intents.

## Typed job declarations

Jobs declare their schedule and parameter schemas directly:

~~~surql
DEFINE API OVERWRITE "/job"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::app::build_daily_report();
    };

RETURN fn::distime::declare::job({
    id: "job",
    cron: "0 8 * * *",
    params: {
        channel: { type: "string", default: "general" }
    }
});
~~~

The input uses `distime_job_declaration`. Distime validates the five-field expression and ensures recurring-job parameters have defaults. Use `cron: NONE` for a one-shot job.

## API COMMENT

API comments are human documentation only. A JSON object in an API comment is a compile error; Distime no longer reads execution policy from comments.

Use `fn::distime::declare::middleware({ ... })` on the executable command, subcommand, component, or modal declaration for Distime-managed interaction behavior. Use SurrealDB's native `MIDDLEWARE` clause on `DEFINE API` for database middleware functions such as audit and idempotency. These are separate layers with separate responsibilities.

## Retired project layouts

The old `commands/*.json` and `views/*.json` manifests, root-level `events.json` and `jobs.json` trigger files, and separate `api/` tree are no longer supported. Distime rejects them even when a project has no new feature sources; there is no legacy fallback.

Move each command, view, event, or job into its matching folder as a self-contained `.surql` source. Keep helper functions, API definitions, and the final typed declaration together in that file.

Run `distime lint` to validate migrations, feature sources, flat API IDs, and the invocation contract. Use `distime disasm` and `distime overview` to inspect the application's resolved routes.

Related: `distime explain execute`, `distime explain function`, and `distime explain DTM-2024`.
